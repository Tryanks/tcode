use crate::ui_prelude::*;
use tcode_core::mention::MentionRef;

use crate::store::{HostKey, ImageHost, WorkspaceStore};

pub(crate) fn machine_of(store: &Model<WorkspaceStore>, cx: &ClientUi) -> Option<String> {
    match store.read(cx).host_key() {
        HostKey::Remote(id) => Some(id),
        HostKey::Local => crate::shell::machine_directory(cx)?
            .read(cx)
            .local()
            .map(str::to_owned),
    }
}

pub(crate) fn written(
    target: MentionRef,
    home: &Model<WorkspaceStore>,
    reader: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> MentionRef {
    let reader = reader.and_then(|reader| machine_of(reader, cx));
    target.written_for(machine_of(home, cx).as_deref(), reader.as_deref())
}

pub(crate) struct Place {
    pub(crate) machine: Option<String>,
    pub(crate) store: Option<Model<WorkspaceStore>>,
}

pub(crate) fn resolve(
    target: &MentionRef,
    conversation: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> Place {
    match target.machine() {
        Some(machine) => Place {
            machine: Some(machine.to_owned()),
            store: crate::machines::machine(machine, cx).store,
        },
        None => Place {
            machine: conversation.and_then(|store| machine_of(store, cx)),
            store: conversation.cloned(),
        },
    }
}

pub(crate) fn conversation_of(host: ImageHost, cx: &ClientUi) -> Option<Model<WorkspaceStore>> {
    if host == ImageHost::NONE {
        return None;
    }
    crate::shell::open_stores(cx)
        .into_iter()
        .find(|store| store.read(cx).image_host() == host)
}

pub(crate) fn absolute(
    target: MentionRef,
    conversation: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> MentionRef {
    let home = conversation.and_then(|store| machine_of(store, cx));
    target.written_for(home.as_deref(), None)
}

pub(crate) fn open_action(
    target: &MentionRef,
    conversation: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> Option<Box<dyn crate::scene::Action>> {
    let MentionRef::Thread { id, position, .. } = target else {
        return None;
    };
    let place = resolve(target, conversation, cx);
    Some(match place.machine {
        Some(machine) => Box::new(crate::markdown::OpenMachineThreadAnchor {
            machine,
            thread_id: id.clone(),
            position: *position,
        }),
        None if place.store?.read(cx).host_key() == HostKey::Local => {
            Box::new(crate::markdown::OpenThreadAnchor {
                thread_id: id.clone(),
                position: *position,
            })
        }
        None => return None,
    })
}

pub(crate) fn project_action(
    target: &MentionRef,
    conversation: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> Option<crate::sidebar::StartDraftForProject> {
    let MentionRef::Project { id, .. } = target else {
        return None;
    };
    let place = resolve(target, conversation, cx);
    let key = match place.store {
        Some(store) => {
            let store = store.read(cx);
            let project_id = match store.mentioned_project(id) {
                Some(project) => project.id.clone(),
                None if !store.index_hydrated() => id.clone(),
                None => return None,
            };
            crate::sidebar::ProjectKey {
                host: store.host_key(),
                project_id,
            }
        }
        None => {
            let machine = place.machine?;
            if !crate::machines::openable(&machine, cx) {
                return None;
            }
            crate::sidebar::ProjectKey {
                host: HostKey::Remote(machine),
                project_id: id.clone(),
            }
        }
    };
    Some(crate::sidebar::StartDraftForProject(key))
}

pub(crate) fn open_thread(
    target: &MentionRef,
    conversation: Option<&Model<WorkspaceStore>>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    if let Some(action) = open_action(target, conversation, cx) {
        window.dispatch_action(action, cx);
    }
}

pub(crate) fn peers(store: &Model<WorkspaceStore>, cx: &ClientUi) -> Vec<Model<WorkspaceStore>> {
    let reaching = |store: &Model<WorkspaceStore>| {
        store
            .read(cx)
            .scope()
            .is_full()
            .then(|| machine_of(store, cx))
            .flatten()
    };
    let Some(own) = reaching(store) else {
        return Vec::new();
    };
    crate::shell::open_stores(cx)
        .into_iter()
        .filter(|peer| {
            peer != store
                && reaching(peer).is_some_and(|other| {
                    crate::machines::share_group(&own, &other, cx)
                        && !crate::machines::invisible(&other, cx)
                })
        })
        .collect()
}

pub(crate) fn absolute_text(
    text: &str,
    conversation: Option<&Model<WorkspaceStore>>,
    cx: &ClientUi,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for mention in tcode_core::mention::mentions(text) {
        out.push_str(&text[cursor..mention.range.start]);
        let target = absolute(mention.target, conversation, cx);
        out.push_str(&tcode_core::mention::link(&mention.label, &target));
        cursor = mention.range.end;
    }
    out.push_str(&text[cursor..]);
    out
}
