use objc2_core_services::{kAEOpenApplication, keyAELaunchedAsLogInItem, keyAEPropData};
use objc2_foundation::NSAppleEventManager;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use tcode_client::host::LaunchAtLogin;

pub(crate) fn launched() -> bool {
    NSAppleEventManager::sharedAppleEventManager()
        .currentAppleEvent()
        .is_some_and(|event| {
            event.eventID() == kAEOpenApplication
                && event
                    .paramDescriptorForKeyword(keyAEPropData)
                    .is_some_and(|data| data.enumCodeValue() == keyAELaunchedAsLogInItem)
        })
}

pub(crate) struct Registration;

impl Registration {
    pub(crate) fn new() -> Self {
        Self
    }
}

fn status(service: &SMAppService) -> SMAppServiceStatus {
    // SAFETY: `status` takes no arguments and only reads the service's state.
    unsafe { service.status() }
}

impl LaunchAtLogin for Registration {
    fn enabled(&self) -> bool {
        // SAFETY: `mainAppService` takes no arguments and returns a retained object.
        let service = unsafe { SMAppService::mainAppService() };
        status(&service) == SMAppServiceStatus::Enabled
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        // SAFETY: `mainAppService` takes no arguments and returns a retained object.
        let service = unsafe { SMAppService::mainAppService() };
        // SAFETY: both calls take no arguments and report failure as an `NSError`.
        let changed = unsafe {
            if enabled {
                service.registerAndReturnError()
            } else {
                service.unregisterAndReturnError()
            }
        };
        changed.map_err(|error| error.localizedDescription().to_string())?;
        if enabled && status(&service) == SMAppServiceStatus::RequiresApproval {
            // SAFETY: the call takes no arguments and opens System Settings.
            unsafe { SMAppService::openSystemSettingsLoginItems() };
        }
        Ok(())
    }
}
