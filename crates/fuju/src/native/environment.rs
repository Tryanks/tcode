//! The native window and its accessibility preferences can change independently.
use super::*;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub(super) use android::content_area;
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_vendor = "apple")]
pub(super) use apple::Observer;
#[cfg(target_os = "ios")]
pub(super) use apple::attach_scene;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(super) use linux::{Desktop, Portal};
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(super) use windows::observe;

impl Surface {
    pub(super) fn preferences(&mut self) {
        let app = &mut self.spec.app;
        #[cfg(target_vendor = "apple")]
        apple::refresh(app, &self.window);
        #[cfg(target_os = "windows")]
        windows::refresh(app);
        #[cfg(target_os = "android")]
        android::refresh(
            app,
            &self.window,
            self.keyboard.as_ref().and_then(|k| k.mirror.safe_area),
        );
        #[cfg(target_os = "linux")]
        linux::language(app);
    }
}

#[cfg(any(target_vendor = "apple", target_os = "windows"))]
struct Notifier {
    proxy: EventLoopProxy<HostEvent>,
    id: WindowId,
}
#[cfg(any(target_vendor = "apple", target_os = "windows"))]
impl Notifier {
    fn changed(&self) {
        // A settings notification can be inside an OS call. Only enqueue work.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = self
                .proxy
                .send_event(HostEvent(Message::Environment(self.id)));
        }));
    }
}
