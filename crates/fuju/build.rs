#[cfg(feature = "native")]
#[path = "src/apple/build.rs"]
mod apple;
fn main() {
    #[cfg(feature = "native")]
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str(),
        "macos" | "ios"
    ) {
        apple::build()
    }
}
