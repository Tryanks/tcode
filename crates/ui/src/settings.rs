pub use crate::{LANGUAGE_ENGLISH, LANGUAGE_JAPANESE, LANGUAGE_SIMPLIFIED_CHINESE, apply_locale};

#[cfg(test)]
static TEST_LOCALE_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) struct TestLocaleGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl TestLocaleGuard {
    pub(crate) fn acquire() -> Self {
        let lock = TEST_LOCALE_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::set_locale(crate::LANGUAGE_ENGLISH);
        Self { _lock: lock }
    }
}

#[cfg(test)]
impl Drop for TestLocaleGuard {
    fn drop(&mut self) {
        crate::set_locale(crate::LANGUAGE_ENGLISH);
    }
}

#[cfg(test)]
pub(crate) fn assert_follows_language_switch(
    cx: &mut crate::test_frames::Driver,
    key: &str,
    shown: impl Fn(&mut crate::test_frames::Driver) -> String,
) {
    cx.update(|window, _cx| {
        apply_locale(Some(LANGUAGE_SIMPLIFIED_CHINESE));
        window.refresh();
    });
    crate::test_frames::draw(cx);
    let chinese = crate::tr!(key).into_owned();
    assert_eq!(shown(cx), chinese, "{key} before the switch");

    cx.update(|window, _cx| {
        apply_locale(Some(LANGUAGE_ENGLISH));
        window.refresh();
    });
    crate::test_frames::draw(cx);
    let english = crate::tr!(key).into_owned();
    assert_ne!(english, chinese, "{key} has its own Chinese text");
    assert_eq!(shown(cx), english, "{key} after the switch");
}

pub use tcode_core::settings::{
    BrowserSettings, ChildApprovalMode, EnvVar, ImageMode, ProjectSort, ProviderSettings, Settings,
    ThemeMode, provider_label,
};
pub const ACCENT_PRESETS: [&str; 6] = [
    "#2563eb", "#16a34a", "#ea580c", "#dc2626", "#7c3aed", "#0891b2",
];

pub fn project_sort_label(sort: ProjectSort) -> String {
    match sort {
        ProjectSort::RecentActivity => crate::tr!("sidebar.sort_recent").into_owned(),
        ProjectSort::NameAsc => crate::tr!("sidebar.sort_name").into_owned(),
    }
}
