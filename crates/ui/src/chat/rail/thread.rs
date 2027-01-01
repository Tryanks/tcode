use crate::ui_prelude::*;

use fuju::Role;

use super::RailView;

type Named = (String, Option<String>);

#[derive(Clone)]
struct Shown {
    source: Option<Named>,
    watched: Vec<(String, Named)>,
}

fn shown(rail: &RailView, cx: &ClientUi) -> Option<Shown> {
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
    let source = store.fork_source(session_id);
    (source.is_some() || !watched.is_empty()).then_some(Shown { source, watched })
}

pub(super) fn present(rail: &RailView, cx: &ClientUi) -> bool {
    shown(rail, cx).is_some()
}

pub(super) fn body(
    rail: &RailView,
    _window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Option<Widget> {
    let Shown { source, watched } = rail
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
        .widget()
    });
    let session_id = rail.session_id.clone();
    let watches = watched.into_iter().map(|(watched_id, (title, thread_id))| {
        let label = tr_s!("chat.rail_watching", title = title.as_str());
        let row_id = ss!("rail-watching-{watched_id}");
        let stop = session_id.clone().map(|session_id| {
            Button::new(ss!("rail-stop-watching-{watched_id}"))
                .motion(&rail.motion)
                .ghost_xs()
                .icon(IconName::EyeOff)
                .aria_tooltip(tr!("chat.rail_stop_watching"))
                .on_activate(cx.handler(move |rail, _, _, cx| {
                    let (session_id, watched_id) = (session_id.clone(), watched_id.clone());
                    rail.workspace_store.update(cx, |store, _| {
                        store.stop_watching_threads(session_id, vec![watched_id])
                    });
                }))
        });
        kids!(
            hstack().full_min().gap(4.0).items_center(),
            block()
                .grow_min()
                .child(row(row_id, IconName::Eye, label, thread_id, cx)),
            ..stop
        )
        .widget()
    });
    Some(kids!(vstack().full_min(), ..fork, ..watches).widget())
}

fn row(
    id: SmolStr,
    icon: IconName,
    label: String,
    thread_id: Option<String>,
    cx: &mut ModelCx<RailView>,
) -> crate::scene::Block {
    let radius = crate::material::radius_card(cx);
    let opens = thread_id.is_some();
    kids!(
        crate::material::accessible_clickable(hstack(), id, Role::Button, label.clone(), cx)
            .full_min()
            .pad_x(4.0)
            .pad_y(4.0)
            .gap(6.0)
            .items_center()
            .round(radius)
            .text_body(false, cx)
            .when(!opens, |row| row.muted_fg(cx))
            .when(opens, |row| {
                row.pointer().child(crate::material::row_hover(radius, cx))
            }),
        block()
            .fixed()
            .muted_fg(cx)
            .child(crate::icon::Icon::new(icon).xsmall()),
        fade_flex(SmolStr::from(label))
    )
    .when_some(thread_id, |row, thread_id| {
        row.on_activate(cx.handler(move |rail, _, _, cx| {
            let thread_id = thread_id.clone();
            rail.workspace_store
                .update(cx, |store, cx| store.show_thread(thread_id, cx));
        }))
    })
}
