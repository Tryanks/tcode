use std::path::{Path, PathBuf};

use tcode_protocol::DictationUpdate;
use tcode_services::download;
use tcode_services::version_check::release;

use crate::engine::written;
use crate::model::HOSTS;

pub(crate) const RECOGNIZER: Option<&str> = option_env!("TINYASR_RECOGNIZER");
const WIRE: u32 = 1;
const REPOSITORY: &str = "TelegramMessenger/TinyASR";
const REVISION: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";

struct Model {
    file: &'static str,
    size: u64,
    sha256: &'static str,
    languages: &'static [&'static str],
}

const SPEECH_DETECTOR: Model = Model {
    file: "silero_vad.onnx",
    size: 1_936_861,
    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    languages: &[],
};

#[rustfmt::skip]
const MODELS: [Model; 37] = [
    Model { file: "am.tzf", size: 36_730_123, sha256: "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827", languages: &["am"] },
    Model { file: "ar.tzf", size: 31_288_180, sha256: "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3", languages: &["ar"] },
    Model { file: "be.tzf", size: 36_771_925, sha256: "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744", languages: &["be"] },
    Model { file: "bg-sr-hr-bs-sl-mk.tzf", size: 36_792_910, sha256: "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189", languages: &["bg", "sr", "sr_latn", "hr", "bs", "sl", "mk"] },
    Model { file: "bn.tzf", size: 35_834_382, sha256: "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791", languages: &["bn"] },
    Model { file: "el.tzf", size: 35_845_004, sha256: "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361", languages: &["el"] },
    Model { file: "en-es-it-pt.tzf", size: 32_201_841, sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20", languages: &["en", "es", "it", "pt"] },
    Model { file: "en-km.tzf", size: 30_127_841, sha256: "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590", languages: &["km"] },
    Model { file: "en-ru-uk.tzf", size: 33_400_935, sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53", languages: &["ru", "uk"] },
    Model { file: "fa.tzf", size: 35_815_690, sha256: "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f", languages: &["fa"] },
    Model { file: "fr-de.tzf", size: 32_274_593, sha256: "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226", languages: &["fr", "de"] },
    Model { file: "gu-bn-pa-si-or-as.tzf", size: 38_290_793, sha256: "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d", languages: &["gu", "pa", "si", "or", "as"] },
    Model { file: "he.tzf", size: 37_799_563, sha256: "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365", languages: &["he"] },
    Model { file: "hi-mr-ur.tzf", size: 31_845_582, sha256: "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed", languages: &["hi", "mr", "ur"] },
    Model { file: "hu-fi-et.tzf", size: 37_774_766, sha256: "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353", languages: &["hu", "fi", "et"] },
    Model { file: "id-ms.tzf", size: 31_307_736, sha256: "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac", languages: &["id", "ms"] },
    Model { file: "ja.tzf", size: 38_764_152, sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7", languages: &["ja"] },
    Model { file: "ka-hy.tzf", size: 36_813_389, sha256: "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b", languages: &["ka", "hy"] },
    Model { file: "kk-ky.tzf", size: 37_766_858, sha256: "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12", languages: &["kk", "ky"] },
    Model { file: "ko.tzf", size: 37_771_646, sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0", languages: &["ko"] },
    Model { file: "ku.tzf", size: 36_787_158, sha256: "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8", languages: &["ku-Kurmanji", "ku-Sorani"] },
    Model { file: "lt-lv.tzf", size: 36_807_639, sha256: "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991", languages: &["lt", "lv"] },
    Model { file: "mn.tzf", size: 36_715_471, sha256: "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295", languages: &["mn"] },
    Model { file: "my.tzf", size: 35_838_550, sha256: "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce", languages: &["my"] },
    Model { file: "nl-sv-no-da-is-af.tzf", size: 38_278_216, sha256: "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234", languages: &["nl", "sv", "no-Bokmål", "no-Nynorsk", "da", "is", "af"] },
    Model { file: "pl-cs-sk.tzf", size: 31_813_763, sha256: "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd", languages: &["pl", "cs", "sk"] },
    Model { file: "ro-sq.tzf", size: 36_809_390, sha256: "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91", languages: &["ro", "sq"] },
    Model { file: "ta-te-kn-ml.tzf", size: 38_749_394, sha256: "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853", languages: &["ta", "te", "kn", "ml"] },
    Model { file: "tg.tzf", size: 36_742_394, sha256: "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69", languages: &["tg"] },
    Model { file: "th-lo.tzf", size: 36_804_870, sha256: "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8", languages: &["th", "lo"] },
    Model { file: "tk.tzf", size: 36_778_359, sha256: "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967", languages: &["tk"] },
    Model { file: "tr-az.tzf", size: 31_313_496, sha256: "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78", languages: &["tr", "az"] },
    Model { file: "tt-ba.tzf", size: 37_754_681, sha256: "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052", languages: &["tt", "ba"] },
    Model { file: "uz.tzf", size: 34_192_838, sha256: "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546", languages: &["uz-Latn", "uz-Cyrl"] },
    Model { file: "vi.tzf", size: 36_794_068, sha256: "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe", languages: &["vi"] },
    Model { file: "yue.tzf", size: 39_728_127, sha256: "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e", languages: &["yue"] },
    Model { file: "zh.tzf", size: 37_248_428, sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59", languages: &["zh-Hans", "zh-Hant"] },
];

fn model(language: &str) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|model| model.languages.contains(&language))
}

pub(crate) fn knows(language: &str) -> bool {
    model(language).is_some()
}

pub(crate) fn language_for(locale: &str) -> &'static str {
    let locale = locale.to_ascii_lowercase().replace('_', "-");
    let traditional = ["hant", "tw", "hk", "mo"];
    if locale.starts_with("zh") {
        return match locale.split('-').any(|part| traditional.contains(&part)) {
            true => "zh-Hant",
            false => "zh-Hans",
        };
    }
    let language = locale.split('-').next().unwrap_or_default();
    MODELS
        .iter()
        .flat_map(|model| model.languages)
        .find(|code| code.eq_ignore_ascii_case(language))
        .copied()
        .unwrap_or("en")
}

pub(crate) struct Files(PathBuf);

impl Files {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.0
    }

    fn file(&self, model: &Model) -> PathBuf {
        self.0.join(model.file)
    }

    fn recognizer(&self) -> PathBuf {
        self.0
            .join(format!("recognizer-{WIRE}"))
            .join(format!("tcode-tinyasr{}", std::env::consts::EXE_SUFFIX))
    }

    fn needed(&self, language: &str) -> Vec<&'static Model> {
        model(language)
            .into_iter()
            .chain([&SPEECH_DETECTOR])
            .filter(|model| !self.file(model).exists())
            .collect()
    }

    pub(crate) fn missing(&self, language: &str) -> u64 {
        self.needed(language).iter().map(|model| model.size).sum()
    }

    pub(crate) fn installed(&self, language: &str) -> bool {
        self.needed(language).is_empty() && self.recognizer().exists()
    }

    pub(crate) fn on_disk(&self) -> u64 {
        fn size(path: &Path) -> u64 {
            match std::fs::symlink_metadata(path) {
                Ok(metadata) if metadata.is_dir() => std::fs::read_dir(path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| size(&entry.path()))
                    .sum(),
                Ok(metadata) => metadata.len(),
                Err(_) => 0,
            }
        }
        size(&self.0)
    }

    pub(crate) fn remove_partial(&self) {
        for entry in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".part") || name.ends_with(".gz") || name.starts_with("recognizer.") {
                let path = entry.path();
                let _ = std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path));
            }
        }
    }

    pub(crate) fn command(&self, language: &str) -> Option<(PathBuf, [PathBuf; 2])> {
        let model = self.file(model(language)?);
        Some((self.recognizer(), [model, self.file(&SPEECH_DETECTOR)]))
    }

    pub(crate) fn fetch(
        &self,
        language: &str,
        mut grow: impl FnMut(u64),
        mut progress: impl FnMut(u64) -> bool,
        keep: impl Fn(&dyn Fn() -> std::io::Result<()>) -> Result<(), String>,
    ) -> Result<(), String> {
        let unwritable = |error| format!("could not write {}: {error}", self.0.display());
        std::fs::create_dir_all(&self.0).map_err(unwritable)?;
        let recognizer = match (self.recognizer().exists(), RECOGNIZER) {
            (true, _) => None,
            (false, None) => return Err("this platform has no TinyASR recognizer".into()),
            (false, Some(build)) => {
                let version = release_version()?;
                let manifest = release::fetch_manifest(&version)?;
                let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
                let name = format!("tcode-tinyasr-{version}-{build}.{extension}");
                let asset = manifest
                    .asset(&name)
                    .ok_or_else(|| format!("Tcode {version} has no {name}"))?
                    .clone();
                grow(asset.size);
                Some((version, asset))
            }
        };
        let mut before = 0;
        for model in self.needed(language) {
            let gz = self.0.join(format!("{}.gz", model.file));
            let urls = HOSTS.map(|host| {
                format!(
                    "{host}/{REPOSITORY}/resolve/{REVISION}/models/{}.gz",
                    model.file
                )
            });
            download::fetch(&urls, model.size, model.sha256, &gz, |done| {
                progress(before + done)
            })?;
            let to = self.file(model);
            let part = to.with_extension("part");
            download::gunzip(&gz, &part)?;
            keep(&|| {
                std::fs::rename(&part, &to)?;
                std::fs::remove_file(&gz)
            })?;
            before += model.size;
        }
        if let Some((version, asset)) = recognizer {
            let archive = self.0.join(format!("recognizer.{}", asset.name));
            download::fetch(
                &[release::asset_url(&version, &asset.name)],
                asset.size,
                &asset.sha256,
                &archive,
                |done| progress(before + done),
            )?;
            let unpacked = self.0.join("recognizer.part");
            if unpacked.exists() {
                std::fs::remove_dir_all(&unpacked).map_err(unwritable)?;
            }
            download::unpack(&archive, "tcode-tinyasr", &unpacked)?;
            let program = unpacked.join(self.recognizer().file_name().unwrap_or_default());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
                    .map_err(unwritable)?;
            }
            if !program.exists() {
                return Err(format!("{} has no recognizer", asset.name));
            }
            let installed = self.recognizer();
            keep(&|| {
                let dir = installed.parent().unwrap_or(&self.0);
                if dir.exists() {
                    std::fs::remove_dir_all(dir)?;
                }
                std::fs::rename(&unpacked, dir)?;
                std::fs::remove_file(&archive)
            })?;
        }
        Ok(())
    }
}

fn release_version() -> Result<String, String> {
    if let Some(version) = option_env!("TCODE_BUILD_VERSION") {
        return Ok(version.to_owned());
    }
    let latest: serde_json::Value = serde_json::from_slice(&release::latest_json()?)
        .map_err(|error| format!("could not read GitHub's latest release: {error}"))?;
    latest["tag_name"]
        .as_str()
        .map(|tag| tag.trim_start_matches('v').to_owned())
        .ok_or_else(|| "GitHub's latest release has no tag".into())
}

#[derive(Default)]
pub(crate) struct Heard {
    before: Option<char>,
}

impl Heard {
    pub(crate) fn line(&mut self, line: &str) -> Option<DictationUpdate> {
        let line: serde_json::Value = serde_json::from_str(line).ok()?;
        if let Some(text) = line["commit"].as_str() {
            let text = written(self.before, text);
            if !text.contains(char::is_alphanumeric) {
                return None;
            }
            self.before = text.chars().last().or(self.before);
            return Some(DictationUpdate::Phrase(text));
        }
        if let Some(text) = line["partial"].as_str() {
            return Some(DictationUpdate::Hypothesis(written(self.before, text)));
        }
        line["failed"]
            .as_str()
            .map(|error| DictationUpdate::Failed(error.to_owned()))
    }
}
