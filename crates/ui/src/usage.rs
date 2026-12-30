use crate::material::StatusTone;
use crate::ui_prelude::*;
use tcode_core::usage::{UsageCredit, UsageCreditKind, UsagePace, UsageWindow, UsageWindowKind};

crate::tr_scope!("usage.");

pub(crate) fn window_label(window: &UsageWindow) -> String {
    let base = match window.kind {
        UsageWindowKind::FiveHour => ts!("window.five_hour"),
        UsageWindowKind::Weekly => ts!("window.weekly"),
        UsageWindowKind::Other { minutes } if minutes % 1440 == 0 => {
            ts!("days", count = minutes / 1440)
        }
        UsageWindowKind::Other { minutes } => {
            ts!("window.minutes", count = minutes)
        }
    };
    match &window.scope {
        Some(scope) => ts!("window.scoped", window = base, scope = scope),
        None => base,
    }
}

pub(crate) fn credit_label(credit: &UsageCredit) -> String {
    let base = match credit.kind {
        UsageCreditKind::Credits => ts!("credit.credits"),
        UsageCreditKind::Prepaid => ts!("credit.prepaid"),
        UsageCreditKind::ExtraUsage => ts!("credit.extra_usage"),
        UsageCreditKind::OnDemand => ts!("credit.on_demand"),
        UsageCreditKind::Budget => ts!("credit.budget"),
    };
    match &credit.scope {
        Some(scope) => ts!("window.scoped", window = base, scope = scope),
        None => base,
    }
}

pub(crate) fn credit_amount(credit: &UsageCredit) -> String {
    let money = |amount: f64| money_label(amount, credit.currency.as_deref());
    if credit.unlimited && credit.used.is_none() {
        return ts!("credit.unlimited");
    }
    match (credit.balance, credit.used, credit.limit) {
        (Some(balance), _, _) => money(balance),
        (None, Some(used), Some(limit)) => {
            ts!("credit.of", used = money(used), limit = money(limit))
        }
        (None, Some(used), None) if credit.unlimited => ts!("credit.no_cap", used = money(used)),
        (None, Some(used), None) => ts!("credit.used", used = money(used)),
        (None, None, Some(limit)) => ts!("credit.limit", limit = money(limit)),
        (None, None, None) => ts!("credit.on"),
    }
}

pub(crate) fn credit_timing(credit: &UsageCredit, now: u64) -> Option<String> {
    resets_label(credit.resets_at, now)
}

pub(crate) fn expires_label(expires_at: Option<u64>, now: u64) -> Option<String> {
    let expires_at = expires_at.filter(|at| *at > now)?;
    Some(ts!(
        "resets.expires_in",
        duration = crate::time::format_span(expires_at - now)
    ))
}

fn money_label(amount: f64, currency: Option<&str>) -> String {
    match currency {
        Some(code) if code.eq_ignore_ascii_case("usd") => {
            let sign = if amount < 0.0 { "-" } else { "" };
            format!("{sign}${}", grouped(amount.abs(), 2))
        }
        Some(code) => format!("{} {code}", grouped(amount, 2)),
        None => grouped(amount, if amount.fract() == 0.0 { 0 } else { 2 }),
    }
}

fn grouped(amount: f64, decimals: usize) -> String {
    let text = format!("{amount:.decimals$}");
    let (whole, fraction) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(w, f)| (w, Some(f)));
    let (sign, digits) = whole
        .strip_prefix('-')
        .map_or(("", whole), |digits| ("-", digits));
    let mut out = String::from(sign);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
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

pub(crate) fn window_ring(window: &UsageWindow, stale: bool, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let color = if stale {
        muted
    } else {
        bar_tone(window.used_percent).map_or(cx.theme().primary, |tone| tone.solid(cx))
    };
    crate::widgets::ring::ring_canvas(
        shown_percent(window.used_percent, cx),
        color,
        muted.opacity(0.35),
    )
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
