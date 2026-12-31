use crate::ui_prelude::*;
use gpui::{Div, Stateful};
use tcode_core::mention::{AgentTarget, MentionRef};

use std::path::{Path, PathBuf};

use crate::icon::{Icon, IconName};
use crate::store::WorkspaceStore;
use crate::widgets::menu::{CopyText, PopupMenu};
use tcode_core::settings::Settings;

pub(crate) const MAX_WIDTH: f32 = 320.;
pub(crate) const BESIDE_THE_LABEL: f32 = 26.;

pub(crate) fn icon(
    target: &MentionRef,
    conversation: Option<&Entity<WorkspaceStore>>,
    cx: &App,
) -> Icon {
    let muted = cx.theme().muted_foreground;

    match target {
        MentionRef::Thread {
            position: Some(_), ..
        } => Icon::new(IconName::MessageSquareMore).text_color(muted),
        MentionRef::Thread { .. } => Icon::new(IconName::MessageSquare).text_color(muted),
        MentionRef::Project { .. } => Icon::new(IconName::Folder).text_color(muted),
        MentionRef::DecodedPath(path) => {
            if path.ends_with('/') || path.ends_with('\\') {
                Icon::empty()
                    .path("icons/folder-closed.svg")
                    .text_color(muted)
            } else {
                Icon::empty().path("icons/file.svg").text_color(muted)
            }
        }
        MentionRef::Agent { target: agent, .. } => match agent {
            AgentTarget::Collaboration(_) => Icon::new(IconName::Users).text_color(muted),
            agent => crate::address::resolve(target, conversation, cx)
                .store
                .map(|store| {
                    crate::provider_card::profile_glyph(
                        store.read(cx),
                        agent.provider(),
                        agent.profile_id(),
                    )
                })
                .unwrap_or_else(|| crate::provider_card::provider_glyph(agent.provider())),
        },
    }
}

pub(crate) fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    target: &MentionRef,
    conversation: Option<&Entity<WorkspaceStore>>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let accent = theme.accent;
    let label = label.into();
    let detail = detail(target, conversation, cx);
    let machine = match target {
        MentionRef::Thread { .. } | MentionRef::Project { .. } => {
            elsewhere(target, conversation, cx)
        }
        MentionRef::Agent { .. } | MentionRef::DecodedPath(_) => None,
    };
    let shown = match &machine {
        Some(machine) => format!("{label} · {machine}"),
        None => label.to_string(),
    };
    h_flex()
        .id(id.into())
        .flex_none()
        .items_center()
        .gap_1()
        .px_1()
        .max_w(px(MAX_WIDTH))
        .overflow_hidden()
        .rounded(crate::material::radius_chip(cx))
        .cursor_pointer()
        .text_color(theme.link)
        .when(selected, |chip| chip.bg(theme.primary.opacity(0.2)))
        .when(!selected, |chip| chip.hover(move |chip| chip.bg(accent)))
        .child(icon(target, conversation, cx).small())
        .child(div().clip_min().child(fade_text(label.clone())))
        .when_some(machine, |chip, machine| {
            chip.child(
                div()
                    .dbg("mention-machine")
                    .flex_none()
                    .child(format!("· {machine}")),
            )
        })
        .when(detail != shown, move |chip| chip.with_text_tooltip(detail))
}

fn elsewhere(
    target: &MentionRef,
    conversation: Option<&Entity<WorkspaceStore>>,
    cx: &App,
) -> Option<String> {
    let place = crate::address::resolve(target, conversation, cx);
    place
        .machine
        .filter(|machine| {
            conversation
                .and_then(|store| crate::address::machine_of(store, cx))
                .as_ref()
                != Some(machine)
        })
        .filter(|_| place.store.as_ref() != conversation)
        .map(|machine| crate::machines::machine(&machine, cx).name)
}

pub(crate) fn detail(
    target: &MentionRef,
    conversation: Option<&Entity<WorkspaceStore>>,
    cx: &App,
) -> String {
    let place = crate::address::resolve(target, conversation, cx);
    let store = place.store.as_ref().map(|store| store.read(cx));
    let elsewhere = elsewhere(target, conversation, cx);
    let on_machine = |text: String| match &elsewhere {
        Some(machine) => format!("{text} · {machine}"),
        None => text,
    };
    match target {
        MentionRef::Thread { id, position, .. } => {
            let title = store
                .and_then(|store| store.thread_meta(id))
                .map(|meta| meta.title.clone())
                .unwrap_or_else(|| id.clone());
            on_machine(match position {
                Some(position) => format!("{title} #{position}"),
                None => title,
            })
        }
        MentionRef::Project { id, .. } => on_machine(
            store
                .and_then(|store| store.mentioned_project(id))
                .map(|project| project.name.clone())
                .unwrap_or_else(|| id.clone()),
        ),
        MentionRef::DecodedPath(path) => path.clone(),
        MentionRef::Agent { target, .. } => on_machine(agent_detail(target, store)),
    }
}

fn agent_detail(target: &AgentTarget, store: Option<&WorkspaceStore>) -> String {
    let account = |profile_id: Option<&str>| {
        let profile_id =
            profile_id.unwrap_or_else(|| Settings::builtin_profile_id(target.provider()));
        store
            .map(|store| store.provider_profile_display_name(profile_id))
            .unwrap_or_else(|| tcode_core::settings::provider_label(target.provider()).to_owned())
    };
    match target {
        AgentTarget::Model(model) => {
            format!("{} · {}", account(model.profile_id.as_deref()), model.model)
        }
        AgentTarget::HarnessDefault { profile_id, .. } => account(profile_id.as_deref()),
        AgentTarget::Acp { agent_id, model } => {
            let name = store
                .and_then(|store| {
                    store
                        .settings_installed_acp_agents()
                        .into_iter()
                        .find(|agent| &agent.id == agent_id)
                        .map(|agent| agent.name)
                })
                .unwrap_or_else(|| agent_id.clone());
            match model {
                Some(model) => format!("{name} · {model}"),
                None => name,
            }
        }
        AgentTarget::Collaboration(id) => store
            .and_then(|store| store.settings_ref().collaboration(id).cloned())
            .map(|collaboration| collaboration.name)
            .unwrap_or_else(|| id.clone()),
    }
}

pub(crate) fn menu(
    target: MentionRef,
    label: SharedString,
    base_dir: Option<PathBuf>,
    conversation: Option<Entity<WorkspaceStore>>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _, cx| {
        if let MentionRef::DecodedPath(path) = &target {
            let full = absolute(path, base_dir.as_deref());
            return menu.path_items(&full, base_dir.as_deref());
        }
        let conversation = conversation.as_ref();
        let detail = detail(&target, conversation, cx);
        let menu = match detail == label.as_ref() {
            true => menu,
            false => menu.label(detail),
        };
        let menu = match &target {
            MentionRef::Thread { .. } => {
                match crate::address::open_action(&target, conversation, cx) {
                    Some(open) => menu.menu_boxed(crate::tr_s!("mention.open"), open),
                    None => menu,
                }
            }
            MentionRef::Project { id, .. } => {
                let of_host = crate::address::resolve(&target, conversation, cx).store;
                let project = of_host.as_ref().and_then(|store| {
                    let store = store.read(cx);
                    Some((store.host_key(), store.mentioned_project(id)?.clone()))
                });
                let zed = of_host
                    .as_ref()
                    .and_then(|store| crate::remote::ZedEntry::of(store.read(cx), cx));
                let here = project.is_some()
                    && of_host
                        .as_ref()
                        .is_some_and(|store| !store.read(cx).is_remote());
                let root = project
                    .as_ref()
                    .map(|(_, project)| project.root.to_string_lossy().into_owned());
                let invisible = crate::address::resolve(&target, conversation, cx)
                    .machine
                    .filter(|machine| crate::machines::invisible(machine, cx))
                    .map(|machine| {
                        crate::machines::invisible_note(
                            &crate::machines::machine(&machine, cx).name,
                        )
                    });
                menu.when_some(
                    crate::address::project_action(&target, conversation, cx),
                    |menu, open| menu.menu(crate::tr_s!("mention.new_thread"), open),
                )
                .when_some(invisible, |menu, note| menu.label(note))
                .when_some(root, |menu, root| {
                    menu.when_some(zed, |menu, zed| {
                        menu.menu(
                            crate::tr_s!(zed.label),
                            crate::widgets::menu::OpenPathInZed {
                                path: root.clone(),
                                host: Some(zed.host),
                            },
                        )
                    })
                    .when(here, |menu| {
                        menu.menu(
                            crate::tr_s!("chat.reveal_in_file_manager"),
                            crate::widgets::menu::RevealPath(root.clone()),
                        )
                    })
                    .menu(crate::tr_s!("chat.copy_path"), CopyText(root))
                })
            }
            MentionRef::Agent { .. } | MentionRef::DecodedPath(_) => menu,
        };
        let link = crate::address::absolute(target.clone(), conversation, cx);
        menu.menu(crate::tr_s!("mention.copy_link"), CopyText(link.url()))
    }
}

fn absolute(path: &str, base_dir: Option<&Path>) -> String {
    match base_dir {
        Some(base) if Path::new(path).is_relative() => {
            base.join(path).to_string_lossy().into_owned()
        }
        _ => path.to_owned(),
    }
}
