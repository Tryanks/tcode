use std::io::{Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

pub const MANIFEST: &str = "tcode-release.json";
pub const SIGNATURE: &str = "tcode-release.json.sig";

const DOWNLOADS: &str = "https://github.com/Tryanks/tcode/releases/download";
const LATEST: &str = "https://api.github.com/repos/Tryanks/tcode/releases/latest";

const PUBLISHER_KEYS: [&str; 2] = [
    "7VoX9nWA6R3JazhcPboWb+Ph2EpqA2y44Frjwkuw498=",
    "1P5UPG50Sdghk6dW62ohAHll26OH3H8lz10cKuYiroE=",
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

impl Manifest {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

pub fn verify(version: &str, manifest: &[u8], signature: &[u8]) -> Result<Manifest, String> {
    verify_with(&PUBLISHER_KEYS, version, manifest, signature)
}

fn verify_with(
    keys: &[&str],
    version: &str,
    manifest: &[u8],
    signature: &[u8],
) -> Result<Manifest, String> {
    let signature = <[u8; 64]>::try_from(signature)
        .map(|bytes| ed25519_dalek::Signature::from_bytes(&bytes))
        .map_err(|_| format!("{SIGNATURE} is not an Ed25519 signature"))?;
    let signed = keys.iter().any(|key| {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(key)
            .ok()
            .and_then(|key| <[u8; 32]>::try_from(key).ok())
            .and_then(|key| ed25519_dalek::VerifyingKey::from_bytes(&key).ok())
            .is_some_and(|key| key.verify_strict(manifest, &signature).is_ok())
    });
    if !signed {
        return Err(format!(
            "{MANIFEST} for {version} is not signed by the Tcode publisher"
        ));
    }
    let parsed: Manifest = serde_json::from_slice(manifest)
        .map_err(|error| format!("could not read {MANIFEST}: {error}"))?;
    if parsed.version != version {
        return Err(format!(
            "{MANIFEST} describes {} where {version} was asked for",
            parsed.version
        ));
    }
    Ok(parsed)
}

pub fn asset_url(version: &str, name: &str) -> String {
    format!("{DOWNLOADS}/v{version}/{name}")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn get(agent: &ureq::Agent, url: &str, timeout: Duration) -> Result<ureq::Body, String> {
    let response = agent
        .get(url)
        .header("User-Agent", "tcode")
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()
        .map_err(|error| format!("could not fetch {url}: {error}"))?;
    match response.status().as_u16() {
        200 => Ok(response.into_body()),
        status => Err(format!("{url} answered {status}")),
    }
}

pub fn fetch_manifest(version: &str) -> Result<Manifest, String> {
    let agent = agent();
    let small = |name: &str| {
        let mut bytes = Vec::new();
        get(&agent, &asset_url(version, name), Duration::from_secs(30))?
            .into_reader()
            .take(1 << 20)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("could not read {name}: {error}"))?;
        Ok::<_, String>(bytes)
    };
    let manifest = small(MANIFEST)?;
    let signature = small(SIGNATURE)?;
    verify(version, &manifest, &signature)
}

pub fn latest_json() -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    get(&agent(), LATEST, Duration::from_secs(30))?
        .into_reader()
        .take(1 << 20)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read GitHub's latest release: {error}"))?;
    Ok(bytes)
}

pub fn fetch_asset(
    version: &str,
    name: &str,
    dir: &Path,
    progress: impl FnMut(u64, u64),
) -> Result<std::path::PathBuf, String> {
    let manifest = fetch_manifest(version)?;
    let asset = manifest
        .asset(name)
        .ok_or_else(|| format!("Tcode {version} has no {name}"))?;
    let to = dir.join(&asset.name);
    if !already_fetched(&to, asset) {
        download(version, asset, &to, progress)?;
    }
    Ok(to)
}

fn already_fetched(path: &Path, asset: &Asset) -> bool {
    std::fs::read(path).is_ok_and(|bytes| {
        bytes.len() as u64 == asset.size
            && hex(&Sha256::digest(&bytes)).eq_ignore_ascii_case(&asset.sha256)
    })
}

pub fn download(
    version: &str,
    asset: &Asset,
    to: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let url = asset_url(version, &asset.name);
    let mut body = get(&agent(), &url, Duration::from_secs(60 * 60))?.into_reader();
    let mut file = std::fs::File::create(to)
        .map_err(|error| format!("could not create {}: {error}", to.display()))?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = body
            .read(&mut buffer)
            .map_err(|error| format!("download of {} stopped: {error}", asset.name))?;
        if read == 0 {
            break;
        }
        done += read as u64;
        if done > asset.size {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|error| format!("could not write {}: {error}", to.display()))?;
        progress(done, asset.size);
    }
    file.sync_all()
        .map_err(|error| format!("could not write {}: {error}", to.display()))?;
    let digest = hex(&hasher.finalize());
    if done != asset.size || !digest.eq_ignore_ascii_case(&asset.sha256) {
        let _ = std::fs::remove_file(to);
        return Err(format!(
            "{} does not match the signed release (size {done} of {}, sha256 {digest})",
            asset.name, asset.size
        ));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_JSON: &str = r#"{"version":"0.6.1","assets":[{"name":"tcode-0.6.1-linux-x64.tar.gz","sha256":"00","size":1}]}"#;
    const FIXTURE_KEY: &str = "LHlt2xaQPJ9ahzMr22zCn0U1+QdzAWOYWNxO6ESifeg=";
    const FIXTURE_SIGNATURE: &[u8] = include_bytes!("release_fixture.sig");

    #[test]
    fn a_manifest_is_read_only_when_a_publisher_key_signed_it_for_the_asked_version() {
        let manifest = verify_with(
            &[FIXTURE_KEY],
            "0.6.1",
            MANIFEST_JSON.as_bytes(),
            FIXTURE_SIGNATURE,
        )
        .unwrap();
        assert_eq!(
            manifest
                .asset("tcode-0.6.1-linux-x64.tar.gz")
                .map(|a| a.size),
            Some(1)
        );

        let tampered = MANIFEST_JSON.replace("\"size\":1", "\"size\":2");
        for (keys, version, manifest, signature) in [
            (
                &[FIXTURE_KEY][..],
                "0.6.1",
                tampered.as_bytes(),
                FIXTURE_SIGNATURE,
            ),
            (
                &PUBLISHER_KEYS[..],
                "0.6.1",
                MANIFEST_JSON.as_bytes(),
                FIXTURE_SIGNATURE,
            ),
            (
                &[FIXTURE_KEY][..],
                "0.6.2",
                MANIFEST_JSON.as_bytes(),
                FIXTURE_SIGNATURE,
            ),
            (
                &[FIXTURE_KEY][..],
                "0.6.1",
                MANIFEST_JSON.as_bytes(),
                &FIXTURE_SIGNATURE[..63],
            ),
        ] {
            assert!(verify_with(keys, version, manifest, signature).is_err());
        }
    }
}
