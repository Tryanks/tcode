use std::sync::OnceLock;

type Callback = extern "C" fn(u8);
static CALLBACK: OnceLock<Callback> = OnceLock::new();

#[unsafe(no_mangle)]
pub extern "C" fn tcode_mobile_multicast_callback(callback: Callback) {
    let _ = CALLBACK.set(callback);
}

pub(super) fn multicast(acquire: bool) {
    if let Some(callback) = CALLBACK.get() {
        callback(u8::from(acquire));
    }
}
