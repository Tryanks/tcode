mod shared;

#[cfg(not(target_os = "android"))]
fn main() -> Result<(), String> {
    fuju::native::run("Field notes", shared::notes)
}
#[cfg(target_os = "android")]
fn main() {
    // An Android host passes its AndroidApp to native::run_android.
    let _ = shared::notes;
}
