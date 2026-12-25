use std::collections::HashSet;

use tcode_core::project::{CutOff, CutOffCause, CutOffWaiting};
use tcode_core::session::cut_off_prompt;

use crate::overlay::{Notification, NotificationType};
use crate::store::{HostKey, WorkspaceStore};
use crate::ui_prelude::*;

crate::tr_scope!("cut_off.");

const ROWS: usize = 3;
const LIST_MAX_HEIGHT: f32 = 280.;

pub(crate) struct CutOffNotice;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CutOffThread {
    pub(crate) id: String,
    pub(crate) cut_off: CutOff,
    title: SharedString,
    project: Option<SharedString>,
    harness: String,
    held: u32,
}

impl WorkspaceStore {
    fn cut_off_thread(&self, meta: &tcode_core::project::SessionMeta) -> Option<CutOffThread> {
        let cut_off = meta.cut_off.clone()?;
        let activity = self.activity(&meta.id);
        if meta.archived_at.is_some() || activity.is_some_and(|activity| activity.working) {
            return None;
        }
        Some(CutOffThread {
            id: meta.id.clone(),
            cut_off,
            title: meta.title.clone().into(),
            project: meta
                .project_id
                .as_deref()
                .and_then(|id| self.project(id))
                .map(|project| crate::project_icon::label(project).into()),
            harness: self.harness_name_of(meta),
            held: activity.map_or(0, |activity| activity.held_messages),
        })
    }

    pub(crate) fn cut_off_threads(&self) -> Vec<CutOffThread> {
        if self.view_only() {
            return Vec::new();
        }
        self.sidebar_sessions()
            .iter()
            .filter_map(|meta| self.cut_off_thread(meta))
            .filter(|thread| !thread.cut_off.continues_on_restart)
            .collect()
    }

    pub(crate) fn cut_off_for(&self, session_id: Option<&str>) -> Option<CutOffThread> {
        self.cut_off_thread(self.thread_meta(session_id?)?)
    }
}

impl CutOffThread {
    pub(crate) fn sends(&self) -> String {
        if self.cut_off.unsent && self.held > 0 {
            ts!("sends_unsent")
        } else if self.cut_off.continues_natively {
            ts!("sends_natively", harness = self.harness)
        } else {
            cut_off_prompt(&self.cut_off)
        }
    }

    fn was_doing(&self) -> Option<String> {
        match self.cut_off.waiting {
            Some(CutOffWaiting::Approval) => Some(ts!("waiting_approval")),
            Some(CutOffWaiting::Question) => Some(ts!("waiting_answer")),
            None if self.cut_off.background_only => Some(ts!("background_only")),
            None if self.cut_off.unsent => Some(ts!("unsent")),
            None => None,
        }
    }

    pub(crate) fn details(&self) -> Vec<String> {
        self.was_doing()
            .into_iter()
            .chain((self.held > 0).then(|| {
                crate::i18n::counted("cut_off.held_one", "cut_off.held", self.held as usize)
            }))
            .collect()
    }

    pub(crate) fn headline(&self) -> String {
        match self.cut_off.cause {
            CutOffCause::Quit => ts!("thread_quit"),
            CutOffCause::Restart => ts!("thread_restart"),
            CutOffCause::Unclean => ts!("thread_unclean"),
        }
    }
}

fn title(threads: &[CutOffThread]) -> String {
    let count = threads.len();
    let cause = threads.first().map(|thread| thread.cut_off.cause);
    let (one, many) =
        match cause.filter(|cause| threads.iter().all(|thread| thread.cut_off.cause == *cause)) {
            Some(CutOffCause::Quit) => ("cut_off.title_quit_one", "cut_off.title_quit"),
            Some(CutOffCause::Restart) => ("cut_off.title_restart_one", "cut_off.title_restart"),
            Some(CutOffCause::Unclean) => ("cut_off.title_unclean_one", "cut_off.title_unclean"),
            None => ("cut_off.title_one", "cut_off.title"),
        };
    crate::i18n::counted(one, many, count)
}

fn ids(threads: &[CutOffThread]) -> Vec<String> {
    threads.iter().map(|thread| thread.id.clone()).collect()
}

fn sends(threads: &[CutOffThread]) -> String {
    let mut texts: Vec<String> = Vec::new();
    for thread in threads {
        let text = thread.sends();
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
    texts.join("\n\n")
}

pub(crate) fn sends_disclosure(
    key: &str,
    text: String,
    window: &mut Window,
    cx: &mut App,
) -> (Button, Option<AnyElement>) {
    let expanded = window.use_keyed_state(ss!("cut-off-sends-{key}"), cx, |_, _| false);
    let open = *expanded.read(cx);
    let toggle = Button::new(ss!("cut-off-sends-toggle-{key}"))
        .dbg("cut-off-sends")
        .ghost_xs()
        .label(ts!("sends"))
        .on_click(window.listener_for(&expanded, |expanded, _, _, cx| {
            *expanded = !*expanded;
            cx.notify();
        }));
    let body = crate::motion::shown_if(
        gpui::ElementId::from(ss!("cut-off-sends-fold-{key}")),
        open,
        window,
        cx,
    )
    .map(|reveal| {
        reveal.fold(crate::chat::components::disclosure::disclosure_body(
            &format!("cut-off-{key}"),
            &text,
            cx,
        ))
    });
    (toggle, body)
}

#[derive(Default)]
pub(crate) struct CutOffPrompt {
    shown: Vec<CutOffThread>,
    compact: bool,
    closed: HashSet<String>,
}

impl CutOffPrompt {
    pub(crate) fn update(
        &mut self,
        store: &Entity<WorkspaceStore>,
        said: impl FnOnce(String, &App) -> String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let threads = store.read(cx).cut_off_threads();
        if threads.is_empty() && self.shown.is_empty() {
            self.closed.clear();
            return;
        }
        let host = store.read(cx).host_key();
        let slot = host.name().to_string();
        let open = window.has_notification1::<CutOffNotice>(slot.clone(), cx);
        if !open {
            self.closed
                .extend(self.shown.drain(..).map(|thread| thread.id));
        }
        self.closed
            .retain(|id| threads.iter().any(|thread| thread.id == *id));
        if threads
            .iter()
            .all(|thread| self.closed.contains(&thread.id))
        {
            self.shown.clear();
            if open {
                window.remove_notification1::<CutOffNotice>(slot, cx);
            }
            return;
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        if open && self.shown == threads && self.compact == compact {
            return;
        }
        let title = said(title(&threads), cx);
        window.push_notification(notice(slot, title, &threads, store, compact), cx);
        self.shown = threads;
        self.compact = compact;
    }
}

pub(crate) fn withdraw(host: &HostKey, cx: &mut App) {
    let slot = host.name().to_string();
    cx.defer(move |cx| {
        if let Some((window, _)) = crate::shell::current_window_shell(cx) {
            let _ = window.update(cx, |_, window, cx| {
                window.remove_notification1::<CutOffNotice>(slot, cx)
            });
        }
    });
}

fn notice(
    slot: String,
    title: String,
    threads: &[CutOffThread],
    store: &Entity<WorkspaceStore>,
    compact: bool,
) -> Notification {
    let note = Notification::new()
        .id1::<CutOffNotice>(slot.clone())
        .title(title)
        .with_type(NotificationType::Warning)
        .autohide(false);
    if compact {
        let store = store.clone();
        let ids = ids(threads);
        return note.action(move |_, _, _| restore_button(&store, ids.clone()));
    }
    let store = store.clone();
    let threads = threads.to_vec();
    note.content(move |_, window, cx| {
        let all = window.use_keyed_state(ss!("cut-off-all-{slot}"), cx, |_, _| false);
        let shows_all = *all.read(cx);
        let rows = threads
            .iter()
            .take(if shows_all { threads.len() } else { ROWS })
            .map(|thread| row(thread, threads.len() > 1, &store, cx))
            .collect::<Vec<_>>();
        let toggle = (threads.len() > ROWS).then(|| {
            Button::new("cut-off-show-all")
                .ghost_xs()
                .label(if shows_all {
                    ts!("show_fewer")
                } else {
                    ts!("show_all", count = threads.len())
                })
                .on_click(window.listener_for(&all, |all, _, _, cx| {
                    *all = !*all;
                    cx.notify();
                }))
        });
        let (sends_toggle, sends_body) = sends_disclosure(&slot, sends(&threads), window, cx);
        let spacing = &cx.theme().tokens.spacing;
        let dismissed = ids(&threads);
        let dismiss_store = store.clone();
        kids!(
            v_flex().w_full().mt(spacing.xs).gap(spacing.sm),
            div()
                .id("cut-off-threads")
                .w_full()
                .max_h(px(LIST_MAX_HEIGHT))
                .overflow_y_scroll_area()
                .child(v_flex().w_full().gap(spacing.sm).children(rows)),
            ..toggle.map(|toggle| h_flex().child(toggle)),
            h_flex()
                .gap(spacing.sm)
                .child(restore_button(&store, ids(&threads)).small())
                .child(
                    Button::new("cut-off-dismiss")
                        .dbg("cut-off-dismiss")
                        .ghost_sm()
                        .label(ts!("dismiss"))
                        .on_click(move |_, _, cx| {
                            dismiss_store
                                .update(cx, |store, _| store.dismiss_cut_off(dismissed.clone()));
                        }),
                )
                .child(sends_toggle),
            ..sends_body
        )
        .into_any_element()
    })
}

fn restore_button(store: &Entity<WorkspaceStore>, ids: Vec<String>) -> Button {
    let store = store.clone();
    Button::new("cut-off-restore")
        .dbg("cut-off-restore")
        .primary()
        .label(if ids.len() == 1 {
            ts!("continue")
        } else {
            ts!("restore_all")
        })
        .on_click(move |_, _, cx| {
            store.update(cx, |store, _| store.restore_cut_off(ids.clone()));
        })
}

fn row(
    thread: &CutOffThread,
    continues_alone: bool,
    store: &Entity<WorkspaceStore>,
    cx: &App,
) -> AnyElement {
    let details = thread
        .project
        .iter()
        .map(ToString::to_string)
        .chain(thread.details())
        .collect::<Vec<_>>()
        .join(" · ");
    let (opens, continues) = (store.clone(), store.clone());
    let (opened, continued) = (thread.id.clone(), vec![thread.id.clone()]);
    kids!(
        h_flex()
            .w_full()
            .gap(cx.theme().tokens.spacing.xs)
            .items_center(),
        v_flex()
            .grow_min()
            .child(div().w_full().child(fade_text(thread.title.clone())))
            .when(!details.is_empty(), |text| {
                text.child(
                    div()
                        .w_full()
                        .text_xs_tok(cx)
                        .muted_fg(cx)
                        .child(fade_text(details)),
                )
            }),
        Button::new(ss!("cut-off-open-{}", thread.id))
            .ghost_xs()
            .label(ts!("open"))
            .on_click(move |_, _, cx| {
                opens.update(cx, |store, cx| store.show_thread(opened.clone(), cx));
            }),
        ..continues_alone.then(|| {
            Button::new(ss!("cut-off-continue-{}", thread.id))
                .outline_xs()
                .label(ts!("continue"))
                .on_click(move |_, _, cx| {
                    continues.update(cx, |store, _| store.restore_cut_off(continued.clone()));
                })
        })
    )
    .into_any_element()
}
