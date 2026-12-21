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
    let target = window.target_percent(now, spent_before_reset(window, cx));
    let bar = crate::widgets::progress::Progress::new(id.clone())
        .small()
        .when_some(bar_tone(window.used_percent), |bar, tone| {
            bar.color(tone.solid(cx)).track(tone.subtle(cx))
        })
        .value(window.used_percent)
        .mark(target);
    let Some(target) = target else {
        return bar.into_any_element();
    };
    let explained = SharedString::from(ts!(
        "recommended",
        used = percent_label(window.used_percent),
        percent = percent_label(target)
    ));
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

pub(crate) fn percent_label(pct: f32) -> String {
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
