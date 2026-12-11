use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_WEB");
    if std::env::var_os("CARGO_FEATURE_WEB").is_none() {
        return;
    }
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let site = root.join("../../target/fuju-web/wwwroot");
    assert!(
        site.join("index.html").is_file()
            && site.join("auth.mjs").is_file()
            && site.join("tcode-markup.wasm").is_file()
            && site.join("_framework").is_dir(),
        "missing browser bundle: run crates/web/build.sh before building tcode-headless --features web"
    );
    let mut manifest = String::from("&[\n");
    embed_directory(&site, &site, &mut manifest);
    manifest.push_str("]\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("fuju_web.rs"), manifest).unwrap();
}

fn embed_directory(root: &Path, directory: &Path, manifest: &mut String) {
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let kind = path.symlink_metadata().unwrap().file_type();
        if kind.is_dir() {
            embed_directory(root, &path, manifest);
        } else if kind.is_file()
            && !matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("br" | "gz" | "map" | "pdb")
            )
        {
            let route = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            writeln!(
                manifest,
                "({:?}, include_bytes!({path:?})),",
                format!("/{route}")
            )
            .unwrap();
        }
    }
}
