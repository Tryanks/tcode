mod shared;

#[cfg(not(target_os = "android"))]
fn main() -> Result<(), String> {
    fuju::native::run("Field notes", shared::notes)
}
#[cfg(target_os = "android")]
fn main() {
    let _ = shared::notes;
}
