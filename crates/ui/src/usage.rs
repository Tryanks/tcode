use crate::ui_prelude::*;
use gpui::Hsla;
use tcode_core::usage::{UsageWindow, UsageWindowKind};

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

pub(crate) fn resets_label(resets_at: Option<u64>, now: u64) -> Option<String> {
    let resets_at = resets_at?;
    if resets_at <= now {
        return Some(ts!("resets_now"));
    }
    let duration = crate::time::format_span(resets_at - now);
    Some(ts!("resets_in", duration = duration))
}

pub(crate) fn percent_label(pct: f32) -> String {
    format!("{}%", pct.clamp(0.0, 100.0).round() as u32)
}

pub(crate) fn bar_color(pct: f32, cx: &App) -> Hsla {
    let theme = cx.theme();
    if pct >= 90.0 {
        theme.danger
    } else if pct >= 75.0 {
        theme.warning
    } else {
        theme.primary
    }
}

pub(crate) fn plan_label(plan: &str) -> String {
    let mut chars = plan.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
