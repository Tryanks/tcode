use std::{borrow::Cow, cell::RefCell};

rust_i18n::i18n!("../../locales", fallback = "en");

const _: &str = include_str!("../../../locales/en.yml");
const _: &str = include_str!("../../../locales/zh-CN.yml");
const _: &str = include_str!("../../../locales/ja.yml");

pub const LANGUAGE_ENGLISH: &str = "en";
pub const LANGUAGE_SIMPLIFIED_CHINESE: &str = "zh-CN";
pub const LANGUAGE_JAPANESE: &str = "ja";

thread_local! {
    static LANGUAGE: std::cell::Cell<&'static str> = const { std::cell::Cell::new(LANGUAGE_ENGLISH) };
    static PLATFORM_SYSTEM_LOCALE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn resolve_locale(override_locale: Option<&str>, system_locale: Option<&str>) -> &'static str {
    match override_locale {
        Some(LANGUAGE_ENGLISH) => LANGUAGE_ENGLISH,
        Some(LANGUAGE_SIMPLIFIED_CHINESE) => LANGUAGE_SIMPLIFIED_CHINESE,
        Some(LANGUAGE_JAPANESE) => LANGUAGE_JAPANESE,
        _ => match system_locale.map(str::to_ascii_lowercase) {
            Some(locale) if locale.starts_with("zh") => LANGUAGE_SIMPLIFIED_CHINESE,
            Some(locale) if locale.starts_with("ja") => LANGUAGE_JAPANESE,
            _ => LANGUAGE_ENGLISH,
        },
    }
}

pub fn apply_locale(override_locale: Option<&str>) -> &'static str {
    let system_locale = system_locale();
    let locale = resolve_locale(override_locale, system_locale.as_deref());
    set_locale(locale);
    locale
}

pub(crate) fn set_platform_system_locale(locale: Option<&str>) {
    PLATFORM_SYSTEM_LOCALE.with(|system_locale| {
        *system_locale.borrow_mut() = locale.map(str::to_owned);
    });
}

fn system_locale() -> Option<String> {
    PLATFORM_SYSTEM_LOCALE
        .with(|locale| locale.borrow().clone())
        .or_else(sys_locale::get_locale)
}

pub(crate) fn cjk_fallback_families() -> &'static [&'static str] {
    let locale = locale();
    if locale == LANGUAGE_JAPANESE {
        cjk_families::JAPANESE
    } else if locale == LANGUAGE_SIMPLIFIED_CHINESE
        || cfg!(any(target_os = "android", target_family = "wasm"))
    {
        cjk_families::CHINESE
    } else {
        &[]
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod cjk_families {
    pub(super) const JAPANESE: &[&str] = &["Hiragino Sans"];
    pub(super) const CHINESE: &[&str] = &["PingFang SC"];
}

#[cfg(target_os = "windows")]
mod cjk_families {
    pub(super) const JAPANESE: &[&str] = &["Yu Gothic UI", "Meiryo UI"];
    pub(super) const CHINESE: &[&str] = &["Microsoft YaHei UI"];
}

#[cfg(target_family = "wasm")]
mod cjk_families {
    pub(super) const JAPANESE: &[&str] = &[
        "Hiragino Sans",
        "Yu Gothic UI",
        "Meiryo UI",
        "Noto Sans CJK JP",
        "Noto Sans JP",
    ];
    pub(super) const CHINESE: &[&str] = &["Noto Sans SC"];
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    target_family = "wasm"
)))]
mod cjk_families {
    pub(super) const JAPANESE: &[&str] =
        &["Noto Sans CJK JP", "Noto Sans JP", "Source Han Sans JP"];
    pub(super) const CHINESE: &[&str] = &["Noto Sans CJK SC", "Noto Sans SC", "Source Han Sans SC"];
}

pub(crate) fn cjk_font_fallbacks() -> std::sync::Arc<[std::sync::Arc<str>]> {
    cjk_fallback_families()
        .iter()
        .copied()
        .map(Into::into)
        .collect()
}

pub(crate) fn join_list<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let separator = crate::tr!("list.separator");
    let mut list = String::new();
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            list.push_str(&separator);
        }
        list.push_str(item.as_ref());
    }
    list
}

pub(crate) fn device_failure(failure: &tcode_client::host::DeviceFailure) -> String {
    use tcode_client::host::DeviceFailure;
    match failure {
        DeviceFailure::Unsupported => crate::tr!("device.failure.unsupported"),
        DeviceFailure::NoCamera => crate::tr!("device.failure.no_camera"),
        DeviceFailure::CameraDenied => crate::tr!("device.failure.camera_denied"),
        DeviceFailure::Busy => crate::tr!("device.failure.busy"),
        DeviceFailure::CannotOpen => crate::tr!("device.failure.cannot_open"),
        DeviceFailure::Unreadable => crate::tr!("device.failure.unreadable"),
        DeviceFailure::PhotosDenied => crate::tr!("device.failure.photos_denied"),
        DeviceFailure::Platform(text) => return text.clone(),
    }
    .into_owned()
}

pub fn set_locale(locale: &str) {
    LANGUAGE.set(resolve_locale(Some(locale), None));
}

pub(crate) fn locale() -> &'static str {
    LANGUAGE.get()
}

#[doc(hidden)]
pub fn translate(key: impl AsRef<str>) -> Cow<'static, str> {
    let key = key.as_ref();
    let locale = locale();
    _rust_i18n_try_translate(locale, key).unwrap_or_else(|| Cow::Owned(key.to_owned()))
}

#[doc(hidden)]
pub fn translate_with_args(
    key: impl AsRef<str>,
    names: &[&str],
    values: &[String],
) -> Cow<'static, str> {
    let translated = translate(key);
    Cow::Owned(rust_i18n::replace_patterns(&translated, names, values))
}

pub(crate) fn translate_english(key: &str, english: &str) -> Cow<'static, str> {
    let locale = locale();
    std::iter::once(key.to_owned())
        .chain((1..).map(|variant| format!("{key}.{variant}")))
        .enumerate()
        .map_while(|(index, key)| {
            let source = _rust_i18n_try_translate(LANGUAGE_ENGLISH, &key);
            (index == 0 || source.is_some()).then_some((key, source))
        })
        .find(|(_, source)| source.as_deref() == Some(english))
        .and_then(|(key, _)| _rust_i18n_try_translate(locale, &key))
        .unwrap_or_else(|| Cow::Owned(english.to_owned()))
}

pub(crate) fn variant_key(key: &str, seed: u64) -> String {
    let count = (1..)
        .take_while(|n| _rust_i18n_try_translate(LANGUAGE_ENGLISH, format!("{key}.{n}")).is_some())
        .count()
        .max(1) as u64;
    format!("{key}.{}", seed % count + 1)
}

pub(crate) fn translate_option_name(english: &str) -> String {
    let slug: String = english
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    translate_english(&format!("harness_options.{slug}"), english).into_owned()
}

pub(crate) fn permission_option(
    id: &str,
    option: &agent::SelectOption,
) -> (String, Option<String>) {
    let Some(summary) = &option.summary else {
        let description = option.description.as_ref().map(|description| {
            translate_english(
                &format!("permission.values.{id}.{}", option.value),
                description,
            )
            .into_owned()
        });
        return (option.label.clone(), description);
    };
    let label = summary
        .profile
        .clone()
        .unwrap_or_else(|| crate::tr!("permission.current.label").into_owned());
    (label, Some(permission_summary(summary)))
}

fn permission_summary(summary: &agent::PermissionSummary) -> String {
    use agent::{ApprovalPolicy, ApprovalReviewer, PermissionSandbox};
    let sandbox = crate::tr!(match summary.sandbox {
        Some(PermissionSandbox::ReadOnly) => "permission.current.sandbox.read_only",
        Some(PermissionSandbox::WorkspaceWrite) => "permission.current.sandbox.workspace_write",
        Some(PermissionSandbox::FullAccess) => "permission.current.sandbox.full_access",
        Some(PermissionSandbox::External) => "permission.current.sandbox.external",
        None => "permission.current.sandbox.unspecified",
    });
    let approval = crate::tr!(match summary.approval {
        Some(ApprovalPolicy::OnRequest) => "permission.current.approval.on_request",
        Some(ApprovalPolicy::Never) => "permission.current.approval.never",
        Some(ApprovalPolicy::Untrusted) => "permission.current.approval.untrusted",
        Some(ApprovalPolicy::Granular) => "permission.current.approval.granular",
        None => "permission.current.approval.unspecified",
    });
    let reviewer = crate::tr!(match summary.reviewer {
        Some(ApprovalReviewer::User) => "permission.current.reviewer.user",
        Some(ApprovalReviewer::AutoReview) => "permission.current.reviewer.auto_review",
        None => "permission.current.reviewer.unspecified",
    });
    match &summary.profile {
        Some(profile) => crate::tr!(
            "permission.current.profile",
            profile = profile,
            sandbox = sandbox,
            approval = approval,
            reviewer = reviewer
        ),
        None => crate::tr!(
            "permission.current.summary",
            sandbox = sandbox,
            approval = approval,
            reviewer = reviewer
        ),
    }
    .into_owned()
}

#[macro_export]
macro_rules! tr {
    ($key:expr $(,)?) => {{
        $crate::translate($key)
    }};
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {{
        $crate::translate_with_args(
            $key,
            &[$(stringify!($name)),+],
            &[$(format!("{}", $value)),+],
        )
    }};
}

#[macro_export]
macro_rules! tr_s {
    ($($tt:tt)*) => {{
        $crate::tr!($($tt)*).into_owned()
    }};
}

#[allow(unused_macros)]
macro_rules! tr_scope {
    ($prefix:literal) => {
        $crate::i18n::tr_scope!(@emit $prefix, $);
    };
    (@emit $prefix:literal, $d:tt) => {
        #[allow(unused_macros)]
        macro_rules! t {
            ($d key:literal $d(, $d name:ident = $d value:expr)* $d(,)?) => {
                $crate::tr!(concat!($prefix, $d key) $d(, $d name = $d value)*)
            };
        }
        #[allow(unused_macros)]
        macro_rules! ts {
            ($d key:literal $d(, $d name:ident = $d value:expr)* $d(,)?) => {
                $crate::tr_s!(concat!($prefix, $d key) $d(, $d name = $d value)*)
            };
        }
        #[allow(unused_macros)]
        macro_rules! t_if {
            ($d cond:expr, $d yes:literal, $d no:literal) => {
                $crate::tr!(if $d cond { concat!($prefix, $d yes) } else { concat!($prefix, $d no) })
            };
        }
    };
}
pub(crate) use tr_scope;

pub(crate) fn counted(one_key: &str, many_key: &str, count: usize) -> String {
    let key = if count == 1 { one_key } else { many_key };
    translate_with_args(key, &["count"], &[count.to_string()]).into_owned()
}

#[cfg(test)]
mod tests {

    use std::collections::BTreeSet;

    use super::*;

    fn keys(yaml: &str) -> BTreeSet<String> {
        let mut stack: Vec<(usize, String)> = Vec::new();
        let mut keys = BTreeSet::new();
        for line in yaml
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        {
            let indent = line.len() - line.trim_start().len();
            let Some((name, value)) = line.trim().split_once(':') else {
                continue;
            };
            while stack.last().is_some_and(|(level, _)| *level >= indent) {
                stack.pop();
            }
            let mut path = stack
                .iter()
                .map(|(_, key)| key.as_str())
                .collect::<Vec<_>>();
            path.push(name.trim());
            if value.trim().is_empty() {
                stack.push((indent, name.trim().to_owned()));
            } else {
                keys.insert(path.join("."));
            }
        }
        keys
    }

    #[test]
    fn a_language_font_is_fetched_once_when_its_language_shows() {
        let cx = &mut crate::test_frames::TestPage::new();
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        let fetched = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let client = crate::store::images::Download(std::rc::Rc::new({
            let fetched = fetched.clone();
            move |url| {
                fetched.lock().unwrap().push(url);
                Box::pin(async move { Ok(b"font".to_vec()) })
            }
        }));
        cx.update(|cx| {
            cx.set_global(client);
            crate::test_client::init(cx);
            set_locale_fonts(
                vec![(LANGUAGE_JAPANESE, "https://host/ja.otf".to_owned())],
                cx,
            );
        });
        struct Empty;
        impl crate::scene::Component for Empty {
            fn view(
                &mut self,
                _: &mut crate::session::Surface,
                _: &mut crate::session::ModelCx<Self>,
            ) -> impl crate::scene::IntoWidget {
                crate::scene::block()
            }
        }
        let (_, cx) = cx.mount(|window, cx| {
            let view = cx.model(|_| Empty);
            crate::overlay::Root::new(view, window, cx)
        });
        let frame = |locale: &str, cx: &mut crate::test_frames::Driver| {
            set_locale(locale);
            crate::test_frames::draw(cx);
            cx.flush();
            fetched.lock().unwrap().len()
        };
        assert_eq!(frame(LANGUAGE_ENGLISH, cx), 0);
        assert_eq!(frame(LANGUAGE_SIMPLIFIED_CHINESE, cx), 0);
        assert_eq!(frame(LANGUAGE_JAPANESE, cx), 1);
        assert_eq!(frame(LANGUAGE_ENGLISH, cx), 1);
        assert_eq!(frame(LANGUAGE_JAPANESE, cx), 1);
    }

    #[test]
    fn locale_keys_match() {
        let en = keys(include_str!("../../../locales/en.yml"));
        let zh = keys(include_str!("../../../locales/zh-CN.yml"));
        let ja = keys(include_str!("../../../locales/ja.yml"));
        assert_eq!(en, zh, "English and zh-CN locale keys differ");
        assert_eq!(en, ja, "English and ja locale keys differ");
    }

    #[test]
    fn published_permission_text_is_translated_by_its_english() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        set_locale(LANGUAGE_SIMPLIFIED_CHINESE);
        let mut sources = std::collections::BTreeMap::new();
        for provider in agent::ProviderKind::NATIVE {
            if let Some(notice) = agent::permission_notice(provider) {
                assert_ne!(translate_english("permission.notice", notice), notice);
            }
            let Some(agent::OptionDescriptor::Select {
                id, label, options, ..
            }) = agent::permission_control(provider)
            else {
                continue;
            };
            assert_ne!(
                translate_english(&format!("permission.controls.{id}"), &label),
                label
            );
            for option in options {
                let description = option.description.unwrap();
                let key = format!("permission.values.{id}.{}", option.value);
                let translated = translate_english(&key, &description).into_owned();
                assert_ne!(translated, description, "{provider:?} {}", option.value);
                let source = sources.entry(translated).or_insert(description.clone());
                assert_eq!(*source, description, "{provider:?} {}", option.value);
            }
        }
        for (key, english) in [
            ("permission.values.permissions.profile:team", "Team sandbox"),
            ("permission.values.permissions.ask", "Reworded upstream."),
            ("permission.unavailable", "Claude started in plan instead"),
        ] {
            assert_eq!(translate_english(key, english), english);
        }
        set_locale(LANGUAGE_ENGLISH);
    }

    #[test]
    fn explicit_overrides_win() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        for (platform, requested, expected) in [
            ("zh-TW", Some(LANGUAGE_ENGLISH), LANGUAGE_ENGLISH),
            (
                "en-US",
                Some(LANGUAGE_SIMPLIFIED_CHINESE),
                LANGUAGE_SIMPLIFIED_CHINESE,
            ),
            ("zh-Hans-CN", None, LANGUAGE_SIMPLIFIED_CHINESE),
            ("ja-JP", None, LANGUAGE_JAPANESE),
            ("ja-JP", Some(LANGUAGE_ENGLISH), LANGUAGE_ENGLISH),
            ("en-US", Some(LANGUAGE_JAPANESE), LANGUAGE_JAPANESE),
            ("en-US", Some("unsupported"), LANGUAGE_ENGLISH),
        ] {
            set_platform_system_locale(Some(platform));
            assert_eq!(
                apply_locale(requested),
                expected,
                "{platform} / {requested:?}"
            );
            set_platform_system_locale(None);
        }
        set_locale(LANGUAGE_ENGLISH);
    }
}

#[test]
fn parallel_ui_threads_keep_their_own_language() {
    let ready = std::sync::Barrier::new(3);
    std::thread::scope(|s| {
        for language in [
            LANGUAGE_ENGLISH,
            LANGUAGE_JAPANESE,
            LANGUAGE_SIMPLIFIED_CHINESE,
        ] {
            let ready = &ready;
            s.spawn(move || {
                set_locale(language);
                ready.wait();
                assert_eq!(locale(), language);
                assert_eq!(
                    translate("mobile.cancel"),
                    _rust_i18n_try_translate(language, "mobile.cancel").unwrap()
                );
            });
        }
    });
}
