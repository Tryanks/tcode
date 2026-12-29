use std::{env, fs, path::PathBuf};

fn main() {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    println!("cargo:rustc-check-cfg=cfg(linked_engine)");
    println!("cargo:rustc-check-cfg=cfg(tinyasr_recognizer)");
    let recognizer = match (target_os.as_str(), target_arch.as_str()) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("windows", "aarch64") => Some("windows-arm64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        _ => None,
    };
    if let Some(recognizer) = recognizer {
        println!("cargo:rustc-cfg=tinyasr_recognizer");
        println!("cargo:rustc-env=TINYASR_RECOGNIZER={recognizer}");
    }
    if target_os == "android" || (target_os == "windows" && target_arch == "aarch64") {
        println!("cargo:rustc-cfg=linked_engine");
    }
    if target_os == "android" {
        let libraries = out_dir.join("android");
        fs::create_dir_all(&libraries).expect("create the Android link directory");
        fs::write(libraries.join("libpthread.a"), b"!<arch>\n").expect("write libpthread.a");
        println!("cargo:rustc-link-search=native={}", libraries.display());
        println!("cargo:rustc-link-lib=static:-bundle=c++_static");
        println!("cargo:rustc-link-lib=static:-bundle=c++abi");
    }
}
