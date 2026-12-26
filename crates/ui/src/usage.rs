use crate::material::StatusTone;
use crate::ui_prelude::*;
use tcode_core::usage::{UsagePace, UsageWindow, UsageWindowKind};

crate::tr_scope!("usage.");

pub(crate) fn window_label(window: &UsageWindow) -> String {
    let base = match window.kind {
        UsageWindowKind::FiveHour => ts!("window.five_hour"),
        UsageWindowKind::Weekly => ts!("window.weekly"),
        UsageWindowKind::Other { minutes } => {
            ts!("window.minutes", count = minutes)
        }
    };
    match &window.scope {
        Some(scope) => ts!("window.scoped", window = base, scope = scope),
        None => base,
    }
}

fn resets_label(resets_at: Option<u64>, now: u64) -> Option<String> {
    let resets_at = resets_at?;
    if resets_at <= now {
        return Some(ts!("resets_now"));
    }
    let duration = crate::time::format_span(resets_at - now);
    Some(ts!("resets_in", duration = duration))
}

fn spent_before_reset(window: &UsageWindow, cx: &App) -> u64 {
    let hours = crate::device::DevicePreferences::usage_spent_before_reset_hours(window.kind, cx);
    u64::from(hours) * 3600
}

pub(crate) fn timing_label(window: &UsageWindow, now: u64, cx: &App) -> Option<String> {
    let resets = resets_label(window.resets_at, now)?;
    let Some(pace) = window.pace(now, spent_before_reset(window, cx)) else {
        return Some(resets);
    };
    let pace = match pace {
        UsagePace::Ahead => ts!("pace.ahead"),
        UsagePace::Even => ts!("pace.even"),
        UsagePace::Under => ts!("pace.under"),
    };
    Some(format!("{resets} · {pace}"))
}

pub(crate) fn window_bar(
    id: impl Into<ElementId>,
    window: &UsageWindow,
    now: u64,
    cx: &App,
) -> AnyElement {
    let id = id.into();
    let shown = shown_percent(window.used_percent, cx);
    let target = window
        .target_percent(now, spent_before_reset(window, cx))
        .map(|target| shown_percent(target, cx));
    let remaining = crate::device::DevicePreferences::usage_shows_remaining(cx);
    let bar = crate::widgets::progress::Progress::new(id.clone())
        .small()
        .map(|bar| match bar_tone(window.used_percent) {
            Some(tone) => bar.color(tone.solid(cx)).track(tone.subtle(cx)),
            None if remaining => bar
                .color(StatusTone::Success.solid(cx))
                .track(cx.theme().muted_foreground.opacity(0.2)),
            None => bar,
        })
        .value(shown)
        .mark(target);
    let Some(target) = target else {
        return bar.into_any_element();
    };
    let percent = percent_label(target);
    let explained = SharedString::from(if remaining {
        ts!(
            "recommended_remaining",
            remaining = percent_label(shown),
            percent = percent
        )
    } else {
        ts!(
            "recommended",
            used = percent_label(shown),
            percent = percent
        )
    });
    let mark = div()
        .absolute()
        .top(px(-6.))
        .bottom(px(-6.))
        .left(gpui::relative(target / 100.))
        .ml(px(-8.))
        .w(px(16.));
    div()
        .relative()
        .w_full()
        .child(bar)
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(3.))
                .right(px(3.))
                .child(crate::widgets::tooltip::tooltip_area(
                    (id, "mark"),
                    mark,
                    move |_, _| crate::widgets::tooltip::Tooltip::new(explained.clone()),
                )),
        )
        .into_any_element()
}

fn shown_percent(used: f32, cx: &App) -> f32 {
    if crate::device::DevicePreferences::usage_shows_remaining(cx) {
        100.0 - used
    } else {
        used
    }
}

pub(crate) fn amount_label(window: &UsageWindow, cx: &App) -> String {
    let percent = percent_label(shown_percent(window.used_percent, cx));
    if crate::device::DevicePreferences::usage_shows_remaining(cx) {
        ts!("remaining", percent = percent)
    } else {
        percent
    }
}

fn percent_label(pct: f32) -> String {
    format!("{}%", pct.clamp(0.0, 100.0).round() as u32)
}

fn bar_tone(pct: f32) -> Option<StatusTone> {
    if pct >= 90.0 {
        Some(StatusTone::Danger)
    } else if pct >= 75.0 {
        Some(StatusTone::Warning)
    } else {
        None
    }
}

pub(crate) fn plan_label(plan: &str) -> String {
    let mut chars = plan.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
