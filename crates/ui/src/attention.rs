use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};

use crate::session::WeakModel;
use crate::session::{Notification, SystemRequest};

use crate::device::DevicePreferences;
use crate::store::WorkspaceStore;

#[derive(Default)]
pub(crate) struct ApprovalAttention {
    waiting: HashSet<String>,
}

impl ApprovalAttention {
    pub(crate) fn update(&mut self, store: &Model<WorkspaceStore>, cx: &mut ClientUi) -> bool {
        let read = store.read(cx);
        let waiting: HashSet<String> = read
            .sidebar_sessions()
            .iter()
            .filter(|meta| read.pending_approval_for(&meta.id))
            .map(|meta| meta.id.clone())
            .collect();
        let started: Vec<String> = waiting.difference(&self.waiting).cloned().collect();
        for thread in self.waiting.difference(&waiting) {
            Notices::withdraw(store, thread, cx);
        }
        self.waiting = waiting;
        let away = !cx.active();
        if away && DevicePreferences::system_notifications(cx) {
            for thread in &started {
                Notices::post(store, thread, cx);
            }
        }
        away && !started.is_empty()
    }
}

#[derive(Default)]
struct Notices(HashMap<SmolStr, (WeakModel<WorkspaceStore>, String)>);

impl Notices {
    fn tag(store: &Model<WorkspaceStore>, thread: &str, cx: &ClientUi) -> SmolStr {
        format!("{}/{thread}", store.read(cx).host_key().name()).into()
    }

    fn post(store: &Model<WorkspaceStore>, thread: &str, cx: &mut ClientUi) {
        let tag = Self::tag(store, thread, cx);
        let read = store.read(cx);
        let Some(meta) = read.thread_meta(thread) else {
            return;
        };
        let notification = Notification {
            tag: tag.clone(),
            title: meta.title.clone().into(),
            body: tr_s!("attention.waiting", harness = read.harness_name_of(meta)).into(),
        };
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        let posted = &mut cx.global_mut::<Self>().0;
        if posted.contains_key(&tag) {
            return;
        }
        posted.insert(tag, (store.downgrade(), thread.to_owned()));
        cx.system(SystemRequest::Notify(notification));
    }

    fn withdraw(store: &Model<WorkspaceStore>, thread: &str, cx: &mut ClientUi) {
        let tag = Self::tag(store, thread, cx);
        if cx
            .try_global::<Self>()
            .is_some_and(|posted| posted.0.contains_key(&tag))
        {
            cx.global_mut::<Self>().0.remove(&tag);
            cx.system(SystemRequest::Withdraw(tag));
        }
    }
}
pub(crate) fn open(tag: &str, cx: &mut ClientUi) {
    let Some((store, thread)) = cx
        .try_global::<Notices>()
        .and_then(|posted| posted.0.get(tag))
        .cloned()
    else {
        return;
    };
    cx.activate();
    let _ = store.update(cx, |store, cx| store.show_thread(thread, cx));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::TestPage;
    use std::collections::HashMap;
    use tcode_core::project::SessionMeta;
    use tcode_protocol::{
        EventEnvelope, HostMessage, IndexSnapshot, IndexSummary, ServerEvent, SessionActivity,
        Topic, encode_line,
    };

    fn index(meta: &SessionMeta, waiting: bool) -> String {
        encode_line(&HostMessage::Event(EventEnvelope {
            request_id: None,
            topic: Topic::Index,
            event: ServerEvent::IndexSnapshot(IndexSnapshot {
                summary: IndexSummary {
                    activity: HashMap::from([(
                        meta.id.clone(),
                        SessionActivity {
                            waiting_for_approval: waiting,
                            ..crate::test_client::session_activity()
                        },
                    )]),
                    ..Default::default()
                },
                sessions: vec![meta.clone()],
                projects: Vec::new(),
            }),
        }))
        .unwrap()
    }

    fn away(
        cx: &mut TestPage,
    ) -> (
        Model<WorkspaceStore>,
        async_channel::Sender<String>,
        SessionMeta,
        &mut crate::test_frames::Driver,
    ) {
        let (store, _outgoing, incoming, _link, pump) =
            crate::test_client::scripted_store(crate::store::WorkspaceAttachment::Local, cx);
        pump.detach();
        let meta = SessionMeta::new(agent::ProviderKind::Codex, "/work".into(), None);
        let window: &mut crate::test_frames::Driver = cx.empty_window();
        window.deactivate_window();
        window.flush();
        (store, incoming, meta, window)
    }

    fn show(
        attention: &mut ApprovalAttention,
        store: &Model<WorkspaceStore>,
        incoming: &async_channel::Sender<String>,
        meta: &SessionMeta,
        waiting: bool,
        cx: &mut crate::test_frames::Driver,
    ) -> bool {
        incoming.try_send(index(meta, waiting)).unwrap();
        cx.flush();
        cx.flush();
        cx.update(|_, cx| attention.update(store, cx))
    }

    #[test]
    fn a_thread_starting_to_wait_while_tcode_is_away_asks_for_attention_once() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (store, incoming, meta, window) = away(cx);
        let mut attention = ApprovalAttention::default();
        let mut show = |waiting, cx: &mut crate::test_frames::Driver| {
            show(&mut attention, &store, &incoming, &meta, waiting, cx)
        };

        assert!(show(true, window));
        assert!(!show(true, window), "a thread still waiting asks once");
        assert!(!show(false, window));
        assert!(show(true, window), "waiting again asks again");
        assert!(!show(false, window));

        window.update(|window, _| window.activate_window());
        window.flush();
        assert!(!show(true, window), "the window shows it");
    }

    #[test]
    fn a_device_that_turned_notifications_on_is_told_and_a_click_opens_the_thread() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(|cx| cx.set_app_identity("com.tryanks.tcode", "Tcode"));
        let (store, incoming, meta, window) = away(cx);
        let mut attention = ApprovalAttention::default();
        let mut show = |waiting, cx: &mut crate::test_frames::Driver| {
            show(&mut attention, &store, &incoming, &meta, waiting, cx)
        };

        assert!(show(true, window), "the window still asks for attention");
        assert!(window.shown_system_notifications().is_empty());
        assert!(!show(false, window));
        assert!(window.dismissed_system_notifications().is_empty());

        window.update(|_, cx| DevicePreferences::set_system_notifications(true, cx));
        show(true, window);
        show(true, window);
        let shown = window.shown_system_notifications();
        assert_eq!(shown.len(), 1, "a thread still waiting is posted once");
        assert_eq!(shown[0].title.as_ref(), meta.title);

        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _opened = window.update({
            let opened = opened.clone();
            |_, cx| {
                cx.subscribe(&store, move |_, shown: &crate::store::ShowThread, _| {
                    opened.borrow_mut().push(shown.session_id.clone())
                })
            }
        });
        window.update(|_, cx| cx.notification_clicked(&shown[0].tag));
        window.flush();
        assert_eq!(*opened.borrow(), std::slice::from_ref(&meta.id));

        show(false, window);
        assert_eq!(
            window.dismissed_system_notifications(),
            std::slice::from_ref(&shown[0].tag)
        );
        assert!(window.delivered_system_notifications().is_empty());
    }
}
