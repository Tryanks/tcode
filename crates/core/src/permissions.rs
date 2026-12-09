crate::serde_types! {
    pub enum PermissionKind @copy @eq @snake { Accessibility, ScreenRecording }
    pub struct PermissionStatus @copy @default @eq { accessibility: bool, screen_recording: bool }
    pub enum ComputerUsePermissions @copy @eq @tag("platform", "status") {
        MacOs(PermissionStatus),
        NotRequired,
        Unsupported,
    }
}

impl PermissionStatus {
    pub fn granted(&self, kind: PermissionKind) -> bool {
        match kind {
            PermissionKind::Accessibility => self.accessibility,
            PermissionKind::ScreenRecording => self.screen_recording,
        }
    }
}
