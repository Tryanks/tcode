use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use agent::{ChangeCompleteness, FileChange};
use gpui::{AnyElement, App, Context, SharedString, Window};

use super::RailView;
use crate::chat::components::changed_files::{ClickHandler, changed_file_rows};
use crate::chat::model::ChangeTotals;

const CHANGE: Duration = Duration::from_millis(200);

fn latest(rail: &RailView, cx: &App) -> Option<usize> {
    rail.workspace_store
        .read(cx)
        .with_entries_for(
            rail.session_id.as_deref(),
            |timeline| {
                timeline.turns.iter().rposition(|turn| {
                    !turn.running
                        && turn
                            .changes
                            .as_ref()
                            .is_some_and(|changes| !changes.changes.is_empty())
                })
            },
            cx,
        )
        .flatten()
}

pub(super) fn present(rail: &RailView, cx: &App) -> bool {
    latest(rail, cx).is_some()
}

type HeldChanges = Rc<RefCell<Option<(usize, Rc<[FileChange]>)>>>;

type Totals = Rc<RefCell<Option<(usize, ChangeTotals)>>>;

const HELD: &str = "rail-changes-held";
const TOTALS: &str = "rail-changes-totals";

pub(super) fn forget(rail: &RailView) {
    rail.motion.forget(HELD);
    rail.motion.forget(TOTALS);
}

pub(super) fn summary(rail: &RailView, cx: &App) -> Option<SharedString> {
    let turn = latest(rail, cx)?;
    let totals = rail.motion.keep::<Totals>(TOTALS);
    let store = rail.workspace_store.read(cx);
    let session = rail.session_id.as_deref();
    let (files, partial, ended, sums) = store
        .with_entries_for(
            session,
            |timeline| {
                let at = timeline.turns.get(turn)?;
                let changes = at.changes.as_ref()?;
                let mut totals = totals.borrow_mut();
                let sums = match *totals {
                    Some((at, sums)) if at == turn => sums,
                    _ => {
                        let sums = ChangeTotals::of(&changes.changes);
                        *totals = Some((turn, sums));
                        sums
                    }
                };
                Some((
                    changes.changes.len(),
                    changes.completeness == ChangeCompleteness::Partial,
                    at.end_ts,
                    sums,
                ))
            },
            cx,
        )
        .flatten()?;
    let mut parts = vec![
        crate::tr!(
            "diff.turn",
            count = store.absolute_turn_for(session, turn) + 1
        )
        .into_owned(),
    ];
    parts
        .extend(ended.map(|ms| {
            crate::time::humanize_ago(store.host_now_secs(cx).saturating_sub(ms / 1000))
        }));
    let mut files = match files {
        1 => crate::tr!("diff.files_changed_one"),
        count => crate::tr!("diff.files_changed", count = count),
    }
    .into_owned();
    if partial {
        files = format!("{files} {}", crate::tr!("chat.changed_files_partial"));
    }
    parts.push(files);
    parts.push(format!("+{} −{}", sums.added, sums.deleted));
    parts.extend(sums.uncounted_label());
    Some(parts.join(" · ").into())
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Window,
    cx: &mut Context<RailView>,
) -> Option<AnyElement> {
    let last = rail
        .motion
        .keep::<Rc<Cell<Option<usize>>>>("rail-changes-turn");
    if let Some(turn) = latest(rail, cx) {
        last.set(Some(turn));
    }
    let turn = last.get()?;
    let motion = rail.motion.scope("rail-changes");
    Some(
        rail.motion
            .cross_fade("rail-changes", turn, CHANGE, window, cx, |&turn, _, cx| {
                let (changes, cwd) = {
                    let store = rail.workspace_store.read(cx);
                    let session = rail.session_id.as_deref();
                    // The card is drawn every frame, so the turn's changes,
                    // diffs and all, are copied out only when they change.
                    let held = rail.motion.keep::<HeldChanges>(HELD);
                    let changes = store
                        .with_entries_for(
                            session,
                            |timeline| {
                                let changes = &timeline.turns.get(turn)?.changes.as_ref()?.changes;
                                let mut held = held.borrow_mut();
                                match &*held {
                                    Some((at, kept)) if *at == turn => Some(kept.clone()),
                                    _ => {
                                        let kept: Rc<[FileChange]> = changes.clone().into();
                                        *held = Some((turn, kept.clone()));
                                        Some(kept)
                                    }
                                }
                            },
                            cx,
                        )
                        .flatten()
                        .unwrap_or_else(|| Rc::from([]));
                    let cwd = store
                        .session_status_for(session, cx)
                        .map(|status| status.cwd.clone())
                        .unwrap_or_default();
                    (changes, cwd)
                };
                let more_key = "rail:changes-more";
                let toggle_more: ClickHandler = Box::new(cx.listener(move |this, _, _, cx| {
                    if !this.expanded.remove(more_key) {
                        this.expanded.insert(more_key.to_owned());
                    }
                    cx.notify();
                }));
                let open_files = changes
                    .iter()
                    .map(|change| {
                        let path = change.path.clone();
                        Box::new(cx.listener(move |this, _, _, cx| {
                            this.timeline.update(cx, |timeline, cx| {
                                timeline.open_diff(turn, Some(path.clone()), cx)
                            });
                        })) as ClickHandler
                    })
                    .collect();
                changed_file_rows(
                    turn,
                    &cwd,
                    &changes,
                    rail.expanded.contains(more_key),
                    open_files,
                    toggle_more,
                    &motion,
                    cx,
                )
            }),
    )
}
