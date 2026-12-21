use crate::ui_prelude::*;

use gpui::Role;

use super::RailView;

type Named = (String, Option<String>);

#[derive(Clone)]
struct ShownCondition {
    id: String,
    label: String,
    detail: Option<String>,
    paused: bool,
}

#[derive(Clone)]
struct Shown {
    source: Option<Named>,
    watched: Vec<(String, Named)>,
    conditions: Vec<ShownCondition>,
}

fn shown(rail: &RailView, cx: &App) -> Option<Shown> {
    let session_id = rail.session_id.as_deref()?;
    let store = rail.workspace_store.read(cx);
    let watched: Vec<_> = store
        .watched_threads(session_id)
        .into_iter()
        .map(|id| {
            let named = match store.thread_meta(&id) {
                Some(meta) => (meta.title.clone(), Some(id.clone())),
                None => (id.clone(), None),
            };
            (id, named)
        })
        .collect();
    let thread_paused = store
        .thread_meta(session_id)
        .is_some_and(|meta| meta.condition_watches_paused);
    let conditions: Vec<ShownCondition> = store
        .condition_watches(session_id)
        .iter()
        .filter(|watch| watch.active())
        .map(|watch| ShownCondition {
            id: watch.id.clone(),
            label: crate::chat::model::one_line(watch.display_label()),
            detail: watch.last_summary.clone(),
            paused: watch.paused || thread_paused,
        })
        .collect();
    let source = store.fork_source(session_id);
    (source.is_some() || !watched.is_empty() || !conditions.is_empty()).then_some(Shown {
        source,
        watched,
        conditions,
    })
}

pub(super) fn present(rail: &RailView, cx: &App) -> bool {
    shown(rail, cx).is_some()
}

pub(super) fn body(
    rail: &RailView,
    _window: &mut Window,
    cx: &mut Context<RailView>,
) -> Option<AnyElement> {
    let Shown {
        source,
        watched,
        conditions,
    } = rail
        .motion
        .keep_last("rail-thread-shown", shown(rail, cx))?;
    let fork = source.map(|(title, thread_id)| {
        let label = tr_s!("fork.forked_from", title = title.as_str());
        row(
            "rail-fork-origin".into(),
            IconName::GitBranch,
            label,
            thread_id,
            cx,
        )
        .dbg("fork-origin")
        .into_any_element()
    });
    let session_id = rail.session_id.clone();
    let can_change = !rail.workspace_store.read(cx).view_only();
    let watches: Vec<_> = watched
        .into_iter()
        .map(|(watched_id, (title, thread_id))| {
            let label = tr_s!("chat.rail_watching", title = title.as_str());
            let row_id = ss!("rail-watching-{watched_id}");
            let stop = session_id.clone().filter(|_| can_change).map(|session_id| {
                Button::new(ss!("rail-stop-watching-{watched_id}"))
                    .motion(&rail.motion)
                    .ghost_xs()
                    .icon(IconName::EyeOff)
                    .aria_tooltip(tr!("chat.rail_stop_watching"))
                    .on_click(cx.listener(move |rail, _, _, cx| {
                        let (session_id, watched_id) = (session_id.clone(), watched_id.clone());
                        rail.workspace_store.update(cx, |store, _| {
                            store.stop_watching_threads(session_id, vec![watched_id])
                        });
                    }))
            });
            kids!(
                h_flex().full_min().gap_1().items_center(),
                div()
                    .grow_min()
                    .child(row(row_id, IconName::Eye, label, thread_id, cx)),
                ..stop
            )
            .into_any_element()
        })
        .collect();
    let condition_rows: Vec<_> = conditions
        .into_iter()
        .map(|condition| {
            let label = if condition.paused {
                tr_s!(
                    "chat.rail_watching_condition_paused",
                    label = condition.label.as_str()
                )
            } else {
                tr_s!(
                    "chat.rail_watching_condition",
                    label = condition.label.as_str()
                )
            };
            let label = match condition.detail {
                Some(detail) if !detail.is_empty() => format!("{label} · {detail}"),
                _ => label,
            };
            let icon = if condition.paused {
                IconName::Pause
            } else {
                IconName::Eye
            };
            let watch_id = condition.id;
            let row_id = ss!("rail-condition-{watch_id}");
            let toggle = session_id.clone().filter(|_| can_change).map(|session_id| {
                let watch_id = watch_id.clone();
                let paused = condition.paused;
                Button::new(ss!("rail-toggle-condition-{watch_id}"))
                    .motion(&rail.motion)
                    .ghost_xs()
                    .icon(if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    })
                    .aria_tooltip(tr!(if paused {
                        "chat.rail_resume_condition"
                    } else {
                        "chat.rail_pause_condition"
                    }))
                    .on_click(cx.listener(move |rail, _, _, cx| {
                        let (session_id, watch_id) = (session_id.clone(), watch_id.clone());
                        rail.workspace_store.update(cx, |store, _| {
                            store.set_condition_watches_paused(session_id, Some(watch_id), !paused)
                        });
                    }))
            });
            let cancel = session_id.clone().filter(|_| can_change).map(|session_id| {
                Button::new(ss!("rail-cancel-condition-{watch_id}"))
                    .motion(&rail.motion)
                    .ghost_xs()
                    .icon(IconName::EyeOff)
                    .aria_tooltip(tr!("chat.rail_stop_watching"))
                    .on_click(cx.listener(move |rail, _, _, cx| {
                        let (session_id, watch_id) = (session_id.clone(), watch_id.clone());
                        rail.workspace_store.update(cx, |store, _| {
                            store.cancel_condition_watches(session_id, vec![watch_id])
                        });
                    }))
            });
            kids!(
                h_flex().full_min().gap_1().items_center(),
                div().grow_min().child(row(row_id, icon, label, None, cx)),
                ..toggle,
                ..cancel
            )
            .into_any_element()
        })
        .collect();
    Some(kids!(v_flex().full_min(), ..fork, ..watches, ..condition_rows).into_any_element())
}

fn row(
    id: SharedString,
    icon: IconName,
    label: String,
    thread_id: Option<String>,
    cx: &mut Context<RailView>,
) -> crate::material::Clickable<gpui::Div> {
    let radius = crate::material::radius_card(cx);
    let opens = thread_id.is_some();
    kids!(
        crate::material::accessible_clickable(h_flex(), id, Role::Button, label.clone(), cx)
            .relative()
            .full_min()
            .px_1()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded(radius)
            .text_body(false, cx)
            .when(!opens, |row| row.muted_fg(cx))
            .when(opens, |row| {
                row.cursor_pointer()
                    .child(crate::material::row_hover(radius, cx))
            }),
        div()
            .flex_none()
            .muted_fg(cx)
            .child(crate::icon::Icon::new(icon).xsmall()),
        fade_flex(SharedString::from(label))
    )
    .when_some(thread_id, |row, thread_id| {
        row.on_click(cx.listener(move |rail, _, _, cx| {
            let thread_id = thread_id.clone();
            rail.workspace_store
                .update(cx, |store, cx| store.show_thread(thread_id, cx));
        }))
    })
}
