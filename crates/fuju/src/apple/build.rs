// Apple frameworks are linked only when this target is selected.
pub fn build() {
    println!("cargo:rerun-if-changed=src/apple");
    let mut native = cc::Build::new();
    if std::env::var_os("CARGO_FEATURE_COMPOSITION").is_some() {
        native.define("FUJU_COMPOSITION", None);
    }
    if std::env::var_os("CARGO_FEATURE_WEBVIEW").is_some() {
        native.file("src/apple/webview.m");
        println!("cargo:rustc-link-lib=framework=WebKit");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        native.file("src/apple/keyboard.m");
    } else {
        native.file("src/apple/input.m");
    }
    native
        .files([
            "src/apple/platform.m",
            "src/apple/clipboard.m",
            "src/apple/environment.m",
            "src/apple/metal.m",
        ])
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("fuju_apple");
    let views = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        "UIKit"
    } else {
        "AppKit"
    };
    for framework in [
        "Foundation",
        "CoreFoundation",
        "CoreGraphics",
        "CoreText",
        "ImageIO",
        "QuartzCore",
        "Metal",
        views,
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
