/// The haptic a phone plays when a long press is recognized, before the
/// finger lifts: the moment the press has done its work and can be released.
pub(crate) fn long_press() {
    #[cfg(target_os = "ios")]
    gpui_ios::haptic_long_press();
    #[cfg(all(feature = "native-preview", target_os = "android"))]
    gpui_android::haptic_long_press();
}

pub(crate) fn threshold() {
    #[cfg(target_os = "ios")]
    gpui_ios::haptic_threshold();
    #[cfg(all(feature = "native-preview", target_os = "android"))]
    gpui_android::haptic_threshold();
}

pub(crate) fn selection() {
    #[cfg(target_os = "ios")]
    gpui_ios::haptic_selection();
    #[cfg(all(feature = "native-preview", target_os = "android"))]
    gpui_android::haptic_selection();
}
