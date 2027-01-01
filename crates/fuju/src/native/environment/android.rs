use super::*;
use winit::platform::android::{WindowExtAndroid, activity::ndk::configuration::UiModeNight};

pub(super) fn refresh(app: &mut App, window: &Window, bars: Option<[i32; 4]>) {
    let config = window.config();
    if let Some(mut language) = config.language() {
        if let Some(country) = config.country() {
            language.push('-');
            language.push_str(&country);
        }
        app.set_language(language);
    }
    let reduced = crate::native::android::with_context(|env, _| {
        Ok(!env
            .call_static_method(
                "android/animation/ValueAnimator",
                "areAnimatorsEnabled",
                "()Z",
                &[],
            )?
            .z()?)
    });
    app.update_window(|info| {
        if let Some(reduced) = reduced {
            info.preferences.reduce_motion = reduced;
        }
        match config.ui_mode_night() {
            UiModeNight::Yes => info.preferences.colors = ColorScheme::Dark,
            UiModeNight::No => info.preferences.colors = ColorScheme::Light,
            _ => {}
        }
    });
    content_area(app, window, bars);
}

pub(in crate::native) fn content_area(app: &mut App, window: &Window, bars: Option<[i32; 4]>) {
    if let Some([left, top, right, bottom]) = bars {
        app.update_window(|info| {
            let px = |edge: i32| (edge as f32 / info.scale).max(0.);
            info.safe_area = Edges {
                left: px(left),
                top: px(top),
                right: px(right),
                bottom: px(bottom),
            };
        });
        return;
    }
    let r = window.content_rect();
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    app.update_window(|info| {
        let k = info.scale;
        info.safe_area = Edges {
            left: (r.left as f32 / k).max(0.),
            top: (r.top as f32 / k).max(0.),
            right: (info.size.width - r.right as f32 / k).max(0.),
            bottom: (info.size.height - r.bottom as f32 / k).max(0.),
        };
    });
}
