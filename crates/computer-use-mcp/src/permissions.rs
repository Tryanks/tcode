pub use tcode_core::permissions::{
    ComputerUsePermissions, PermissionGrant, PermissionKind, PermissionStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionGrantAction {
    Request,
    OpenSettings,
}

#[derive(Debug, Default)]
pub struct PermissionGrantFlow {
    attempted: PermissionStatus,
}

impl PermissionGrantFlow {
    pub fn action(&self, kind: PermissionKind) -> PermissionGrantAction {
        if self.attempted.granted(kind) {
            PermissionGrantAction::OpenSettings
        } else {
            PermissionGrantAction::Request
        }
    }

    pub fn advance(&mut self, kind: PermissionKind) -> PermissionGrantAction {
        let action = self.action(kind);
        if action == PermissionGrantAction::Request {
            match kind {
                PermissionKind::Accessibility => self.attempted.accessibility = true,
                PermissionKind::ScreenRecording => self.attempted.screen_recording = true,
            }
        }
        action
    }
}

pub fn check() -> PermissionStatus {
    imp::check()
}

pub fn code_changed_on_disk() -> bool {
    imp::code_changed_on_disk()
}

pub fn has_protection_override() -> bool {
    imp::has_protection_override()
}

pub fn host_status() -> ComputerUsePermissions {
    if cfg!(target_os = "macos") {
        ComputerUsePermissions::MacOs(check())
    } else if cfg!(target_os = "windows") {
        ComputerUsePermissions::NotRequired
    } else {
        ComputerUsePermissions::Unsupported
    }
}

pub fn request(kind: PermissionKind) -> bool {
    if kind == PermissionKind::Accessibility && has_protection_override() {
        open_settings_pane(kind);
        return check().granted(kind);
    }
    imp::request(kind)
}

pub fn open_settings_pane(kind: PermissionKind) {
    if kind == PermissionKind::Accessibility && has_protection_override() {
        imp::request(kind);
    }
    imp::open_settings_pane(kind)
}

pub fn relaunch_app() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(std::path::Path::to_path_buf);
    match bundle {
        Some(app) => {
            tcode_services::process::command("open")
                .arg("-n")
                .arg(app)
                .spawn()?;
        }
        None => {
            tcode_services::process::command(exe).spawn()?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn may_control(bundle_id: &str) -> bool {
    imp::may_control(bundle_id)
}

#[cfg(target_os = "macos")]
pub(crate) fn ask_to_control(bundle_id: &str) {
    imp::ask_to_control(bundle_id);
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{PermissionKind, PermissionStatus};
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::OnceLock;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct TrustTarget {
        option: CFString,
        all_applications: CFString,
    }

    // SAFETY: both are immutable CFString constants of a system framework.
    unsafe impl Send for TrustTarget {}
    // SAFETY: as above.
    unsafe impl Sync for TrustTarget {}

    fn trust_target() -> Option<&'static TrustTarget> {
        static TARGET: OnceLock<Option<TrustTarget>> = OnceLock::new();
        TARGET
            .get_or_init(|| {
                Some(TrustTarget {
                    option: string_constant(c"kAXTrustedCheckOptionTargetBundleIdentifier")?,
                    all_applications: string_constant(c"kAXTrustedCheckTargetAllApplications")?,
                })
            })
            .as_ref()
    }

    fn string_constant(name: &CStr) -> Option<CFString> {
        const RTLD_DEFAULT: isize = -2;
        // SAFETY: the name is NUL-terminated; a symbol this macOS lacks is null.
        let address = unsafe { dlsym(RTLD_DEFAULT as *mut c_void, name.as_ptr()) };
        if address.is_null() {
            return None;
        }
        // SAFETY: both names are `CFStringRef const` in the 27.3 SDK's
        // AXUIElement.h, so the address holds a live CFStringRef.
        Some(unsafe { CFString::wrap_under_get_rule(*address.cast::<CFStringRef>()) })
    }

    fn trusted_for(target: &TrustTarget, application: &CFString, ask: bool) -> bool {
        // SAFETY: the prompt key is an immutable CFString constant and the
        // dictionary is live for the call.
        unsafe {
            let prompt = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
            let options = CFDictionary::from_CFType_pairs(&[
                (target.option.as_CFType(), application.as_CFType()),
                (prompt.as_CFType(), CFBoolean::from(ask).as_CFType()),
            ]);
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
        }
    }

    pub(super) fn has_protection_override() -> bool {
        trust_target().is_some()
    }

    pub(super) fn may_control(bundle_id: &str) -> bool {
        trust_target().is_none_or(|target| {
            bundle_id.is_empty() || trusted_for(target, &CFString::new(bundle_id), false)
        })
    }

    pub(super) fn ask_to_control(bundle_id: &str) {
        if let Some(target) = trust_target() {
            trusted_for(target, &CFString::new(bundle_id), true);
        }
    }

    type SecCodeRef = *const std::ffi::c_void;
    type OSStatus = i32;
    const SEC_CS_DEFAULT_FLAGS: u32 = 0;
    const ERR_SEC_CS_STATIC_CODE_CHANGED: OSStatus = -67034;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecCodeCopySelf(flags: u32, out: *mut SecCodeRef) -> OSStatus;
        fn SecCodeCheckValidity(
            code: SecCodeRef,
            flags: u32,
            requirement: *const std::ffi::c_void,
        ) -> OSStatus;
    }

    pub(super) fn check() -> PermissionStatus {
        let accessibility = unsafe { AXIsProcessTrusted() };
        PermissionStatus {
            accessibility,
            accessibility_selected_apps: accessibility
                && trust_target()
                    .is_some_and(|target| !trusted_for(target, &target.all_applications, false)),
            screen_recording: unsafe { CGPreflightScreenCaptureAccess() },
        }
    }

    pub(super) fn code_changed_on_disk() -> bool {
        let mut code: SecCodeRef = std::ptr::null();
        // SAFETY: SecCodeCopySelf follows the create rule; the reference is
        // released below after the validity check.
        let status = unsafe { SecCodeCopySelf(SEC_CS_DEFAULT_FLAGS, &mut code) };
        if status != 0 || code.is_null() {
            return false;
        }
        let validity =
            unsafe { SecCodeCheckValidity(code, SEC_CS_DEFAULT_FLAGS, std::ptr::null()) };
        unsafe { core_foundation::base::CFRelease(code) };
        validity == ERR_SEC_CS_STATIC_CODE_CHANGED
    }

    pub(super) fn request(kind: PermissionKind) -> bool {
        match kind {
            PermissionKind::Accessibility => unsafe {
                let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
                let options = CFDictionary::from_CFType_pairs(&[(
                    key.as_CFType(),
                    CFBoolean::true_value().as_CFType(),
                )]);
                AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
            },
            PermissionKind::ScreenRecording => unsafe { CGRequestScreenCaptureAccess() },
        }
    }

    pub(super) fn open_settings_pane(kind: PermissionKind) {
        let pane = match kind {
            PermissionKind::Accessibility => "Privacy_Accessibility",
            PermissionKind::ScreenRecording => "Privacy_ScreenCapture",
        };
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
        let _ = tcode_services::process::command("open").arg(url).spawn();
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{PermissionKind, PermissionStatus};

    pub(super) fn check() -> PermissionStatus {
        PermissionStatus {
            accessibility: true,
            screen_recording: true,
            accessibility_selected_apps: false,
        }
    }

    pub(super) fn code_changed_on_disk() -> bool {
        false
    }

    pub(super) fn has_protection_override() -> bool {
        false
    }

    pub(super) fn request(_kind: PermissionKind) -> bool {
        true
    }

    pub(super) fn open_settings_pane(_kind: PermissionKind) {}
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use super::{PermissionKind, PermissionStatus};

    pub(super) fn check() -> PermissionStatus {
        PermissionStatus::default()
    }

    pub(super) fn code_changed_on_disk() -> bool {
        false
    }

    pub(super) fn has_protection_override() -> bool {
        false
    }

    pub(super) fn request(_kind: PermissionKind) -> bool {
        false
    }

    pub(super) fn open_settings_pane(_kind: PermissionKind) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_permission_requests_once_before_offering_settings() {
        let mut flow = PermissionGrantFlow::default();
        for kind in [
            PermissionKind::Accessibility,
            PermissionKind::ScreenRecording,
        ] {
            assert_eq!(flow.action(kind), PermissionGrantAction::Request);
            assert_eq!(flow.advance(kind), PermissionGrantAction::Request);
            assert_eq!(flow.action(kind), PermissionGrantAction::OpenSettings);
            assert_eq!(flow.advance(kind), PermissionGrantAction::OpenSettings);
        }
    }
}
