use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use tcode_traverse::lan::SystemBrowser;

unsafe extern "C" {
    fn tcode_ios_host_browse_start(request: u64);
    fn tcode_ios_host_browse_stop(request: u64);
}

pub(crate) fn browser() -> Arc<SystemBrowser> {
    static BROWSER: OnceLock<Arc<SystemBrowser>> = OnceLock::new();
    BROWSER
        .get_or_init(|| {
            Arc::new(SystemBrowser::new(
                // SAFETY: the Swift adapter schedules the request on the main queue.
                |id| unsafe { tcode_ios_host_browse_start(id) },
                // SAFETY: Swift ignores requests that already ended.
                |id| unsafe { tcode_ios_host_browse_stop(id) },
            ))
        })
        .clone()
}

/// # Safety
/// Both buffers must contain the stated number of bytes and stay alive until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_ios_browse_found(
    request: u64,
    id: *const u8,
    id_len: usize,
    address: *const u8,
    address_len: usize,
) {
    if id.is_null() || address.is_null() || id_len > 64 || address_len > 64 {
        return;
    }
    // SAFETY: Swift keeps both borrowed UTF-8 buffers alive through this call.
    let (id, address) = unsafe {
        (
            std::slice::from_raw_parts(id, id_len),
            std::slice::from_raw_parts(address, address_len),
        )
    };
    if let (Ok(id), Some(address)) = (
        std::str::from_utf8(id),
        std::str::from_utf8(address)
            .ok()
            .and_then(|s| s.parse::<SocketAddr>().ok()),
    ) {
        browser().found(request, id, [address]);
    }
}
