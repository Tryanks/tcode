crate::serde_types! {
    pub enum PermissionKind @copy @eq @snake { Accessibility, ScreenRecording }
    pub struct PermissionStatus @copy @default @eq { accessibility: bool, screen_recording: bool, ? accessibility_selected_apps: bool }
    pub enum ComputerUsePermissions @copy @eq @tag("platform", "status") {
        MacOs(PermissionStatus),
        NotRequired,
        Unsupported,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionGrant {
    Missing,
    SelectedApps,
    Full,
}

impl PermissionStatus {
    pub fn grant(&self, kind: PermissionKind) -> PermissionGrant {
        if !self.granted(kind) {
            PermissionGrant::Missing
        } else if kind == PermissionKind::Accessibility && self.accessibility_selected_apps {
            PermissionGrant::SelectedApps
        } else {
            PermissionGrant::Full
        }
    }

    pub fn granted(&self, kind: PermissionKind) -> bool {
        match kind {
            PermissionKind::Accessibility => self.accessibility,
            PermissionKind::ScreenRecording => self.screen_recording,
        }
    }
}
