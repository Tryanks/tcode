use crate::ui_prelude::*;

use fuju::{Color, Role};
use tcode_core::pull_request::{
    PullRequestBadgeState, PullRequestKey, PullRequestState, ThreadPullRequestLink,
};

use super::RailView;
use crate::sizing::Size;
use crate::widgets::tooltip::TooltipTrigger as _;

fn links<'a>(rail: &RailView, cx: &'a ClientUi) -> impl Iterator<Item = &'a ThreadPullRequestLink> {
    rail.session_id
        .as_deref()
        .map(|id| rail.workspace_store.read(cx).pull_requests(id))
        .unwrap_or_default()
        .iter()
        .filter(|link| link.visible())
}

pub(super) fn present(rail: &RailView, cx: &ClientUi) -> bool {
    links(rail, cx).next().is_some()
}

#[derive(Clone)]
struct Line {
    key: PullRequestKey,
    title: Option<String>,
    state: PullRequestBadgeState,
    checks: Option<tcode_core::pull_request::ChecksState>,
    review: Option<tcode_core::pull_request::ReviewDecision>,
    watched: bool,
}

impl Line {
    fn of(link: &ThreadPullRequestLink, watched: &[PullRequestKey]) -> Self {
        let snapshot = link.snapshot.as_ref();
        let open = snapshot.filter(|snapshot| snapshot.state == PullRequestState::Open);
        Self {
            key: link.key.clone(),
            title: snapshot
                .map(|snapshot| snapshot.title.trim().to_owned())
                .filter(|title| !title.is_empty()),
            state: PullRequestBadgeState::of(snapshot),
            checks: open.and_then(|snapshot| snapshot.checks_state),
            review: open.and_then(|snapshot| snapshot.review_decision),
            watched: watched.contains(&link.key),
        }
    }

    fn id(&self) -> String {
        format!(
            "{}/{}#{}",
            self.key.host, self.key.repository, self.key.number
        )
    }
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Option<Widget> {
    let watched = rail
        .session_id
        .as_deref()
        .and_then(|id| rail.workspace_store.read(cx).activity(id))
        .map(|activity| activity.wakes.pull_requests.clone())
        .unwrap_or_default();
    let lines: Vec<Line> = links(rail, cx)
        .map(|link| Line::of(link, &watched))
        .collect();
    let lines = rail
        .motion
        .keep_last(
            "rail-pull-request-lines",
            (!lines.is_empty()).then_some(lines),
        )
        .unwrap_or_default();
    if lines.is_empty() {
        return None;
    }
    let session = rail.session_id.clone()?;
    let rows = lines
        .into_iter()
        .map(|line| (SmolStr::from(line.id()), line));
    Some(
        crate::motion::keyed(
            "rail-pull-requests",
            rows,
            window,
            cx,
            |id, line, window, cx| row(id, line, &session, window, cx),
        )
        .render(vstack().full_min())
        .widget(),
    )
}

fn row(
    id: &SmolStr,
    line: &Line,
    session: &str,
    window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Widget {
    let number = format!("#{}", line.key.number);
    let title = line
        .title
        .clone()
        .unwrap_or_else(|| line.key.repository.clone());
    let state = glyph(
        format!("rail-pr-state-{id}"),
        crate::pull_requests::appearance(line.state, cx),
        window,
        cx,
    );
    let checks = signal(
        format!("rail-pr-checks-{id}"),
        line.checks,
        crate::pull_requests::checks_appearance,
        window,
        cx,
    );
    let review = signal(
        format!("rail-pr-review-{id}"),
        line.review,
        crate::pull_requests::review_appearance,
        window,
        cx,
    );
    let watch = crate::motion::shown(
        ss!("rail-pr-watch-{id}"),
        line.watched.then_some(line.key.number),
        window,
        cx,
    )
    .map(|shown| {
        let number = shown.value;
        shown.fold_across(
            block()
                .id(ss!("rail-pr-watch-{id}-tip"))
                .pad_left(4.0)
                .muted_fg(cx)
                .child(crate::icon::Icon::new(IconName::Eye).xsmall())
                .with_text_tooltip(tr!("background.keeps_watch", number = number))
                .widget(),
        )
    });
    let detail = std::iter::once(crate::pull_requests::appearance(line.state, cx).2)
        .chain(
            line.checks
                .map(|checks| crate::pull_requests::checks_appearance(checks, cx).2),
        )
        .chain(
            line.review
                .map(|review| crate::pull_requests::review_appearance(review, cx).2),
        )
        .map(|key| tr_s!(key))
        .collect::<Vec<_>>()
        .join(" · ");
    let radius = crate::material::radius_card(cx);
    let key = line.key.clone();
    let session = session.to_owned();
    let selector = id.clone();
    kids!(
        crate::material::accessible_clickable(
            hstack(),
            ss!("rail-pr-{id}"),
            Role::Button,
            format!("{number} {title} · {detail}"),
            cx,
        )
        .dbg(format!("rail-pr-{selector}"))
        .full_min()
        .pad_x(4.0)
        .pad_y(4.0)
        .gap(4.0)
        .items_center()
        .round(radius)
        .pointer()
        .text_body(false, cx),
        crate::material::row_hover(radius, cx),
        block().fixed().muted_fg(cx).child(number),
        fade_flex(title),
        state,
        ..checks,
        ..review,
        ..watch
    )
    .on_press(
        crate::scene::PointerButton::Primary,
        crate::chat::header::stop_press,
    )
    .on_activate(cx.handler(move |rail, _, _, cx| {
        let key = key.clone();
        let session = session.clone();
        rail.workspace_store.update(cx, |store, cx| {
            crate::pull_requests::open_in_thread(store, &session, key, cx)
        });
    }))
    .widget()
}

fn signal<T: Copy + PartialEq + 'static>(
    id: String,
    value: Option<T>,
    appearance: fn(T, &ClientUi) -> (IconName, Color, &'static str),
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let shown = crate::motion::shown(SmolStr::from(id.clone()), value, window, cx)?;
    let appearance = appearance(shown.value, cx);
    Some(shown.fold_across(glyph(id, appearance, window, cx)))
}

fn glyph(
    id: String,
    (icon, color, word): (IconName, Color, &'static str),
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    block()
        .id(ss!("{id}-tip"))
        .pad_left(4.0)
        .child(crate::motion::status_icon_sized(
            ss!("{id}-icon"),
            icon,
            color,
            Size::XSmall,
            window,
            cx,
        ))
        .with_text_tooltip(tr!(word))
        .widget()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_core::pull_request::{PullRequestSource, PullRequestStackState};

    #[test]
    fn a_watch_marks_only_the_pull_request_it_follows() {
        let link = |repository: &str| ThreadPullRequestLink {
            key: PullRequestKey::new("example.test", repository, 7),
            source: PullRequestSource::Manual,
            url: String::new(),
            linked_at: None,
            snapshot: None,
            stack: PullRequestStackState::Unknown,
            sync_error: None,
            watch: None,
        };
        let (watched, other) = (link("team/app"), link("team/docs"));
        let watches = [watched.key.clone()];
        assert!(Line::of(&watched, &watches).watched);
        assert!(!Line::of(&other, &watches).watched);
    }
}
