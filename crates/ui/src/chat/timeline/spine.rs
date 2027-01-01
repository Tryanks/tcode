//! The thread's spine: a column of short marks at the left edge of the
//! conversation, one for each turn the user opened, by which the reader
//! finds a turn and goes to it.
//!
//! A mark's length says how long its turn worked, and the marks from the
//! turn the reader is at down to the last stand out. Under the pointer the messages unfold beside
//! the column, each with what its turn came to, the one the pointer's mark
//! stands for level with that mark and after a stroke like it; they slide
//! against the pointer as it goes from mark to mark, and a press goes to the
//! message it is on.
//!
//! Gap: gpui-base has no list that keeps the item a pointer stands for level
//! with it, so the spine places its messages itself; how far they are out
//! still glides on the view's [`Owned`], and the running turn's mark
//! breathes on gpui-base's keyframes.
use crate::ui_prelude::*;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use crate::scene::Build as _;
use crate::scene::{Activation, Pointer, Wheel};
use crate::session::Task;
use agent::TurnStatus;
use fuju::Rect;

use tcode_core::turn_marks::{TurnMark, turn_marks};

use crate::store::WorkspaceStore;

const UNFOLD: Duration = Duration::from_millis(180);
const SLIDE: Duration = Duration::from_millis(140);
const REST: Duration = Duration::from_millis(120);

pub(super) const SLOT: f32 = 28.;
const INSET: f32 = 6.;
const PITCH: f32 = 10.;
const LINE: f32 = 26.;
const AROUND: f32 = 4.;

const LENGTHS: [f32; 3] = [6., 10., 14.];
const POINTED_LENGTH: f32 = 18.;

const LONGER: [u64; 2] = [30_000, 300_000];

const LABEL: f32 = 380.;
const EDGE: f32 = 4.;
const MARGIN: f32 = 56.;

struct Row {
    turn: usize,
    last_turn: usize,
    text: SmolStr,
    length: f32,
    status: Option<TurnStatus>,
    running: bool,
    summary: SmolStr,
}

pub(in crate::chat) struct SpineView {
    workspace_store: Model<WorkspaceStore>,
    session_id: Option<String>,
    motion: crate::motion::owned::Owned,
    held: BTreeMap<usize, TurnMark>,
    revision: Option<u64>,
    asked: bool,
    asking: Option<Task<()>>,
    bounds: Rc<Cell<Rect>>,
    reading: Option<usize>,
    pointer: Option<f32>,
    last_pointer: f32,
    rested: bool,
    resting: Option<Task<()>>,
    first: usize,
    wheel: f32,
}

impl SpineView {
    pub(super) fn new(
        workspace_store: Model<WorkspaceStore>,
        session_id: Option<String>,
        scene: &crate::motion::Epoch,
    ) -> Self {
        Self {
            workspace_store,
            session_id,
            motion: crate::motion::owned::Owned::in_scene(scene),
            held: BTreeMap::new(),
            revision: None,
            asked: false,
            asking: None,
            bounds: Rc::default(),
            reading: None,
            pointer: None,
            last_pointer: 0.,
            rested: false,
            resting: None,
            first: 0,
            wheel: 0.,
        }
    }

    pub(super) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        self.session_id = session_id;
        self.held.clear();
        self.revision = None;
        self.asked = false;
        self.asking = None;
        self.reading = None;
        self.leave();
        self.first = 0;
        cx.changed();
    }

    fn sync(&mut self, cx: &mut ModelCx<Self>) {
        let store = self.workspace_store.read(cx);
        let session_id = self.session_id.as_deref();
        let revision = store.entries_revision_for(session_id, cx);
        if revision == self.revision {
            return;
        }
        self.revision = revision;
        let offset = store.absolute_turn_for(session_id, 0);
        let above = store.history_available_for(session_id);
        let (local, turns) = store
            .with_entries_for(
                session_id,
                |timeline| (turn_marks(timeline), timeline.turns.len()),
                cx,
            )
            .unwrap_or_default();
        let whole_from = offset + usize::from(above);
        self.held
            .retain(|turn, _| *turn < whole_from && *turn < offset + turns);
        for mut mark in local {
            mark.turn += offset;
            if mark.turn >= whole_from || !self.held.contains_key(&mark.turn) {
                self.held.insert(mark.turn, mark);
            }
        }
        if above && !self.asked {
            self.asked = true;
            self.ask(cx);
        }
    }

    fn ask(&mut self, cx: &mut ModelCx<Self>) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let marks = self
            .workspace_store
            .update(cx, |store, cx| store.thread_turn_marks(&session_id, cx));
        self.asking = Some(cx.spawn(async move |this, cx| {
            let marks = marks.await;
            _ = this.update(cx, |this, cx| {
                this.asking = None;
                if this.session_id.as_deref() != Some(session_id.as_str()) {
                    return;
                }
                let marks = match marks {
                    Ok(marks) => marks,
                    Err(message) => {
                        this.workspace_store.update(cx, |_, cx| {
                            cx.emit(tcode_protocol::RuntimeNotification::Error(
                                tcode_protocol::RuntimeError::External(message),
                            ))
                        });
                        return;
                    }
                };
                let store = this.workspace_store.read(cx);
                let offset = store.absolute_turn_for(Some(&session_id), 0);
                let whole_from =
                    offset + usize::from(store.history_available_for(Some(&session_id)));
                for mark in marks {
                    if mark.turn < whole_from {
                        this.held.insert(mark.turn, mark);
                    }
                }
                cx.changed();
            });
        }));
    }

    fn rows(&self) -> Vec<Row> {
        let handed_over = |mark: &TurnMark| tcode_core::dual::opens_hand_over(&mark.message);
        self.held
            .values()
            .skip_while(|mark| handed_over(mark))
            .collect::<Vec<_>>()
            .chunk_by(|_, next| handed_over(next))
            .map(|marks| {
                let (first, last) = (marks[0], marks[marks.len() - 1]);
                let elapsed = marks.iter().filter_map(|mark| mark.elapsed_ms());
                let elapsed = elapsed.reduce(|sum, elapsed| sum + elapsed);
                let mut clauses = Vec::new();
                match marks.iter().map(|mark| mark.work).sum::<u32>() {
                    0 => {}
                    1 => clauses.push(tr_s!("chat.work_log_tool_one")),
                    work => clauses.push(tr_s!("chat.work_log_tools", count = work)),
                }
                if let Some(elapsed) = elapsed {
                    clauses.push(crate::chat::model::format_elapsed_seconds(elapsed));
                }
                match last.status {
                    Some(TurnStatus::Failed) => clauses.push(tr_s!("chat.work_log_failed")),
                    Some(TurnStatus::Interrupted) => {
                        clauses.push(tr_s!("chat.work_log_interrupted"))
                    }
                    Some(TurnStatus::Completed) | None => {}
                }
                Row {
                    turn: first.turn,
                    last_turn: last.turn,
                    text: first.message.clone().into(),
                    length: match elapsed {
                        Some(elapsed) if elapsed >= LONGER[1] => LENGTHS[2],
                        Some(elapsed) if elapsed >= LONGER[0] => LENGTHS[1],
                        _ => LENGTHS[0],
                    },
                    status: last.status,
                    running: marks.iter().any(|mark| mark.running),
                    summary: clauses.join(" · ").into(),
                }
            })
            .collect()
    }

    pub(super) fn set_reading(&mut self, turn: usize, cx: &mut ModelCx<Self>) {
        if self.reading != Some(turn) {
            self.reading = Some(turn);
            cx.changed();
        }
    }

    fn go(&mut self, turn: usize, cx: &mut ModelCx<Self>) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        self.workspace_store.update(cx, |store, cx| {
            store.show_thread_at_turn(session_id, turn, cx);
        });
    }

    fn point(&mut self, y: f32, cx: &mut ModelCx<Self>) {
        if self.pointer == Some(y) {
            return;
        }
        self.pointer = Some(y);
        self.last_pointer = y;
        if !self.rested && self.resting.is_none() {
            self.resting = Some(cx.spawn_after(REST, |this, cx| {
                this.resting = None;
                this.rested = this.pointer.is_some();
                cx.changed();
            }));
        }
        cx.changed();
    }

    fn leave(&mut self) {
        self.pointer = None;
        self.rested = false;
        self.resting = None;
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn column_top(count: usize, height: f32) -> f32 {
    ((height - count as f32 * PITCH) / 2.).max(0.)
}

fn pointed(count: usize, height: f32, pointer: f32) -> (f32, usize) {
    let at = ((pointer - column_top(count, height)) / PITCH).clamp(0., count as f32);
    (at, (at as usize).min(count.saturating_sub(1)))
}

impl Component for SpineView {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.sync(cx);
        let rows = self.rows();
        let bounds = self.bounds.clone();
        let root = block().fill().child(
            block()
                .absolute()
                .fill()
                .on_layout(move |measured, _, _| bounds.set(measured)),
        );
        if rows.len() < 2 {
            return root;
        }
        let offset = self
            .workspace_store
            .read(cx)
            .absolute_turn_for(self.session_id.as_deref(), 0);
        let reading = self.reading.map(|turn| turn + offset);
        let height = f32::from(self.bounds.get().height);
        let fit = (((height - 2. * MARGIN) / PITCH).max(1.) as usize).min(rows.len());
        let last_first = rows.len() - fit;
        if self.pointer.is_none() {
            let read = reading.map_or(rows.len(), |turn| {
                rows.partition_point(|row| row.turn <= turn)
            });
            self.first = read.saturating_sub(fit.div_ceil(2));
        }
        self.first = self.first.min(last_first);
        let rows = &rows[self.first..self.first + fit];
        let count = rows.len();

        let unfolded = self.rested && self.pointer.is_some();
        let presence = self.motion.transition_with(
            "unfold",
            if unfolded { 1f32 } else { 0. },
            UNFOLD,
            window,
            cx,
        );
        let pointer = self.pointer.unwrap_or(self.last_pointer);
        let (_, mark) = pointed(count, height, pointer);
        let at = self
            .motion
            .transition_with("at", mark as f32 + 0.5, SLIDE, window, cx);
        let away = |index: usize| index as f32 + 0.5 - at;
        let on = |index: usize| presence * smooth(1. - away(index).abs());
        let breath = rows.iter().any(|row| row.running).then(|| {
            let start = window
                .remember::<std::rc::Rc<std::cell::OnceCell<crate::motion::Instant>>>(
                    "spine-breath",
                );
            let now = cx.clock().now();
            let elapsed = now.saturating_duration_since(*start.get_or_init(|| now));
            let phase = (elapsed.as_secs_f32() / 1.8).fract();
            if cx.reduce_motion() {
                1.
            } else {
                window.request_animation_frame();
                1. - 0.65 * fuju::Easing::EaseInOut.sample(1. - (phase * 2. - 1.).abs())
            }
        });

        let theme = cx.theme();
        let (border, muted, foreground, danger, warning, popover, list_hover) = (
            theme.border,
            theme.muted_foreground,
            theme.foreground,
            crate::material::StatusTone::Danger.mark(cx),
            crate::material::StatusTone::Warning.mark(cx),
            theme.popover,
            theme.list_hover,
        );
        let quiet = crate::motion::blend(border, muted, 0.6);
        let column_top = column_top(count, height);

        let stroke = |row: &Row, on: f32| {
            let viewed = reading.is_some_and(|turn| row.last_turn >= turn);
            block()
                .fixed()
                .width(row.length + on * (POINTED_LENGTH - row.length))
                .height(if viewed { 2. } else { 1. + on })
                .pill()
                .background(match row.status {
                    Some(TurnStatus::Failed) => danger,
                    Some(TurnStatus::Interrupted) => warning,
                    _ => crate::motion::blend(
                        if viewed { foreground } else { quiet },
                        foreground,
                        on,
                    ),
                })
                .when_some(breath.filter(|_| row.running), |stroke, breath| {
                    stroke.opacity(breath)
                })
        };

        let mut marks: Vec<Widget> = Vec::with_capacity(count);
        for (index, row) in rows.iter().enumerate() {
            let selector = format!("chat-spine-mark-{}", row.turn);
            marks.push(
                block()
                    .dbg(selector)
                    .absolute()
                    .left(0.0)
                    .top(column_top + index as f32 * PITCH)
                    .width(SLOT)
                    .height(PITCH)
                    .pad_left(INSET)
                    .horizontal()
                    .items_center()
                    .child(stroke(row, on(index)))
                    .widget(),
            );
        }

        let level = column_top + at * PITCH;
        let (above, below) = (at.min(AROUND), (count as f32 - at).min(AROUND));
        let (top, bottom) = (level - above * LINE, level + below * LINE);
        let panel = (presence > 0.).then(|| {
            let mut panel = block()
                .absolute()
                .left(SLOT - (1. - presence) * 6.)
                .top(top - EDGE)
                .height(bottom - top + 2. * EDGE)
                .width(LABEL)
                .opacity(presence)
                .clip()
                .round(crate::material::radius_chip(cx))
                .background(popover)
                .border(1.)
                .border_color(border)
                .shadow_medium();
            for (index, row) in rows.iter().enumerate() {
                let away = away(index);
                let shown = smooth(AROUND + 0.5 - away.abs());
                if shown <= 0. {
                    continue;
                }
                let on = smooth(1. - away.abs());
                panel = panel.child(kids!(hstack()
                        .absolute()
                        .left(EDGE)
                        .right(EDGE)
                        .top(EDGE + (above + away - 0.5) * LINE)
                        .height(LINE)
                        .pad_right(8.0)
                        .gap(8.0)
                        .opacity(shown)
                        .round(crate::material::radius_chip(cx))
                        .background(list_hover.opacity(on)), block()
                                .fixed()
                                .width(POINTED_LENGTH)
                                .child(stroke(row, on)), block()
                                .grow_min()
                                .truncate()
                                .text_secondary(false, cx)
                                .ink(crate::motion::blend(muted, foreground, on))
                                .child(row.text.clone()), if !row.summary.is_empty() => block()
                                    .fixed()
                                    .text_caption(cx)
                                    .ink(muted)
                                    .child(row.summary.clone())));
            }
            panel
        });

        let column_bottom = column_top + count as f32 * PITCH;
        let (strip_top, strip_bottom) = if unfolded {
            (top.min(column_top), bottom.max(column_bottom))
        } else {
            (column_top, column_bottom)
        };
        let strip = block()
            .id("chat-spine")
            .absolute()
            .left(0.0)
            .top(strip_top - 12.)
            .height(strip_bottom - strip_top + 24.)
            .width(if unfolded { SLOT + LABEL } else { SLOT })
            .pointer()
            .on_move_pointer(cx.handler(|this, event: &Pointer, window, cx| {
                if !window.last_input_was_touch() {
                    let y = f32::from(event.position.y - this.bounds.get().y);
                    this.point(y, cx);
                }
            }))
            .on_hover(crate::motion::pointer_hover(cx.handler(
                |this, hovered: &bool, _, cx| {
                    if !hovered {
                        this.leave();
                        cx.changed();
                    }
                },
            )))
            .when(last_first > 0, |strip| {
                strip.on_wheel(cx.handler(move |this, event: &Wheel, _, cx| {
                    this.wheel += event.delta.y / PITCH;
                    let steps = this.wheel.trunc();
                    this.wheel -= steps;
                    let first = (this.first as f32 + steps).clamp(0., last_first as f32);
                    this.first = first as usize;
                    cx.stop_propagation();
                    cx.changed();
                }))
            })
            .on_activate(cx.handler(move |this, event: &Activation, _, cx| {
                let spine = this.bounds.get();
                let y = f32::from(event.position.y - spine.y);
                let (_, mark) = pointed(count, f32::from(spine.height), y);
                if let Some(row) = this.rows().get(this.first + mark) {
                    this.go(row.turn, cx);
                }
            }));

        kids!(root, ..marks, ..panel, strip)
    }
}

#[cfg(test)]
mod tests {
    use crate::test_frames::TestPage;
    use fuju::Modifiers;

    use agent::test_support::{ev, item};
    use agent::{DualRole, TurnStatus};
    use tcode_core::dual::hand_over_message;

    use crate::chat::tests::{ScriptedThread, THREAD, qa_turns};
    use crate::test_frames::{draw, draw_settled};

    #[test]
    fn the_turns_a_message_was_handed_through_are_told_by_its_mark() {
        let cx = &mut crate::test_frames::TestPage::new();
        let _locale = crate::settings::TestLocaleGuard::acquire();
        let turn = |id: &str, text: &str| {
            vec![
                ev::turn_started(id),
                ev::user(&format!("user-{id}"), text),
                ev::completed(item::cmd_done(&format!("cmd-{id}"), "ls", "", Some(0))),
            ]
        };
        let events = [
            qa_turns(1, 1),
            turn("lead", "Write the table"),
            vec![ev::turn_done("lead")],
            turn(
                "executor",
                &hand_over_message(DualRole::Executor, Some("Go")),
            ),
            vec![ev::turn_end("executor", TurnStatus::Failed)],
            turn("check", &hand_over_message(DualRole::Lead, None)),
        ];
        let thread = ScriptedThread::new(cx, events.concat(), 0, true);
        let (view, cx) = thread.open(cx);
        draw(cx);

        let timeline = view.read_with(cx, |chat, _| chat.timeline());
        let rows = timeline.read_with(cx, |timeline, cx| timeline.spine.read(cx).rows());
        let [_, asked] = &rows[..] else {
            panic!("{} marks for two messages", rows.len());
        };
        assert_eq!(asked.text, "Write the table");
        assert!(asked.running, "the turn that runs was handed on from it");
        assert_eq!(asked.last_turn, 3, "read to the end, it stands out");
        assert_eq!(
            asked.summary,
            crate::tr_s!("chat.work_log_tools", count = 3)
        );
    }

    #[test]
    fn a_press_on_the_mark_of_a_turn_above_the_held_window_goes_to_it() {
        let cx = &mut crate::test_frames::TestPage::new();
        let mut thread = ScriptedThread::new(cx, qa_turns(20, 8), 4 * 16, false);
        let store = thread.store.clone();
        let (view, cx) = thread.open(cx);
        thread.settle_pages(cx);
        draw_settled(cx);
        assert!(
            store.read_with(cx, |store, _| store.absolute_turn_for(Some(THREAD), 0)) > 0,
            "the window holds the whole thread"
        );

        let first = cx
            .bounds("chat-spine-mark-0")
            .expect("the first turn, above the held window, has its mark");
        cx.click_at(first.center(), Modifiers::default());
        thread.settle_pages(cx);
        draw_settled(cx);

        let marked = view
            .read_with(cx, |chat, _| chat.timeline())
            .read_with(cx, |timeline, _| timeline.highlighted_turn);
        assert_eq!(marked, Some(0), "the first turn was not the one gone to");
        assert_eq!(
            store.read_with(cx, |store, _| store.absolute_turn_for(Some(THREAD), 0)),
            0,
            "the first turn was not read in"
        );
    }
}
