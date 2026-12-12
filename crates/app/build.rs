fn main() {
    if std::env::var_os("CARGO_FEATURE_GPUI_COMPARISON").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let manifest_dir =
            std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        let plist = std::path::Path::new(&manifest_dir).join("Info.plist");
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            plist.display()
        );
    }

    println!("cargo:rerun-if-changed=../../assets/icons/app/tcode.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/app/tcode.ico");
    println!("cargo:rerun-if-changed=../../assets/icons/app/tcode.manifest.xml");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
        }
        embed_resource::compile_for(
            "../../assets/icons/app/tcode.rc",
            ["tcode-gpui"],
            embed_resource::NONE,
        )
        .manifest_required()
        .expect("failed to embed the Tcode application icon and manifest");
    }
}
