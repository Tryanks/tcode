use crate::motion::STEP;
use std::collections::{HashMap, HashSet};

use crate::scene::{RowList, Scroller};
use crate::session::{Subscription, Task};
use tcode_core::pull_request::{
    Mergeability, PullRequestKey, PullRequestSource, PullRequestState, ThreadPullRequestLink,
};
use tcode_protocol::{
    Command, ProtocolError, PullRequestConversation, PullRequestFile, PullRequestFiles,
    PullRequestRead, PullRequestReadResponse, PullRequestViewedFiles,
};

use super::{ChangeLink, ChangeWatch, appearance, row_menu, row_state};
use crate::ui_prelude::*;
use crate::{
    material, overlay::Notification, store::TopicKind, store::WorkspaceStore,
    store::observe_store_topics, widgets::input::Input, widgets::menu::DropdownMenu as _,
    widgets::tabs::TabBar, widgets::tabs::TabItem, widgets::tooltip::Tooltip,
    window_state::WindowState,
};
crate::tr_scope!("pull_requests.");

#[derive(Clone, PartialEq)]
struct Behind {
    label: String,
    tooltip: String,
    updates: Option<PullRequestKey>,
    merges: bool,
    busy: bool,
}

crate::actions!(tcode_pull_requests @partial => struct EditTitle;);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Files,
    Conversation,
}

pub(super) struct Read<T> {
    pub(super) data: Option<T>,
    pub(super) expires_at: u64,
    pub(super) loading: bool,
    pub(super) error: Option<ProtocolError>,
    pub(super) loaded_at: u64,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self {
            data: None,
            expires_at: 0,
            loading: false,
            error: None,
            loaded_at: 0,
        }
    }
}

impl<T> Read<T> {
    pub(super) fn due(&self, now: u64) -> bool {
        !self.loading && self.error.is_none() && (self.data.is_none() || now >= self.expires_at)
    }

    pub(super) fn finish<U>(
        &mut self,
        result: Result<(U, u64), ProtocolError>,
        at: u64,
    ) -> Option<U> {
        self.loading = false;
        match result {
            Ok((value, expires_at)) => {
                self.expires_at = expires_at;
                self.error = None;
                self.loaded_at = at;
                Some(value)
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }
}

pub(super) fn icon_action(
    id: impl Into<crate::scene::ViewKey>,
    icon: IconName,
    tooltip: impl Into<SmolStr>,
) -> Button {
    Button::new(id).ghost_xs().compact().icon_tip(icon, tooltip)
}

pub(super) enum TextState {
    Loading,
    Loaded { old: String, new: String },
    Missing,
    Oversized,
    Unreadable,
}

#[derive(Default)]
pub(super) struct FilesView {
    pub(super) list: Option<crate::diff::list::DiffList>,
    pub(super) rendered: Option<(String, usize, bool, bool, bool)>,
    pub(super) rendering: bool,
    pub(super) page_loading: bool,
    pub(super) page_error: Option<ProtocolError>,
    pub(super) texts: HashMap<String, TextState>,
    pub(super) collapsed: HashMap<String, bool>,
    pub(super) pending_expand: Option<(String, u32, crate::diff::model::ExpandDir)>,
    pub(super) text_failure: Option<String>,
    pub(super) off_diff_open: bool,
}

#[derive(Default)]
pub(super) struct Replies {
    pub(super) comments: Vec<tcode_protocol::PullRequestComment>,
    pub(super) after: Option<String>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
}

pub(super) struct ConversationView {
    pub(super) list: RowList,
    pub(super) rows: Vec<super::conversation::Item>,
    pub(super) keys: Vec<u64>,
    pub(super) arrivals: crate::motion::list_rows::ListRows<(), super::conversation::LeftRow>,
    pub(super) drawn: Option<std::rc::Rc<tcode_protocol::PullRequestConversation>>,
    pub(super) drawn_pending: usize,
    pub(super) shared: crate::motion::shared::SharedMoves,
    pub(super) markdown:
        std::cell::RefCell<HashMap<String, (String, Model<crate::markdown::MarkdownState>)>>,
    pub(super) replies: HashMap<String, Replies>,
    pub(super) expanded: HashSet<String>,
    pub(super) hover: crate::motion::ListHover,
    pub(super) scroll: crate::motion::ListScroll,
}

impl Default for ConversationView {
    fn default() -> Self {
        Self {
            hover: crate::motion::ListHover::new(crate::material::HOVER),
            scroll: crate::motion::ListScroll::default(),
            list: RowList::new(0, 200.),
            rows: Vec::new(),
            keys: Vec::new(),
            arrivals: crate::motion::list_rows::ListRows::over(STEP),
            drawn: None,
            drawn_pending: 0,
            shared: Default::default(),
            markdown: Default::default(),
            replies: HashMap::new(),
            expanded: HashSet::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct PullRequestPage {
    pub(super) tab: Option<Tab>,
    pub(super) files: Read<PullRequestFiles>,
    pub(super) files_view: FilesView,
    pub(super) conversation: Read<PullRequestConversation>,
    pub(super) conversation_view: ConversationView,
    pub(super) viewed: Read<PullRequestViewedFiles>,
    pub(super) viewed_marks: HashMap<String, bool>,
    pub(super) viewed_batch: HashMap<String, bool>,
    pub(super) viewed_flush: Option<Task<()>>,
    pub(super) refreshing: bool,
    pub(super) restart_files: bool,
    pub(super) writes: super::compose::Writes,
    pub(super) action_state: Read<tcode_protocol::PullRequestActionState>,
    pub(super) merge_method: Option<tcode_core::pull_request::PullRequestMergeMethod>,
}

pub struct PullRequestView {
    pub(super) store: Model<WorkspaceStore>,
    pub(super) image_host: crate::store::ImageHost,
    pub(super) window_state: Model<WindowState>,
    pub(super) current: Option<(String, PullRequestKey)>,
    pub(super) pages: HashMap<(String, PullRequestKey), PullRequestPage>,
    pub(super) ignore_ws: bool,
    pub(super) show_invisibles: bool,
    pub(super) file_column: bool,
    pub(super) file_filter: Option<(Model<crate::widgets::input::InputState>, Subscription)>,
    chips_scroll: Scroller,
    pub(super) motion: crate::motion::owned::Owned,
    wake: Option<(u64, Task<()>)>,
    _subscriptions: [Subscription; 2],
}

const LIFECYCLE: &str = "lifecycle";

pub(super) fn ago(seconds: u64, now: u64) -> String {
    crate::time::humanize_ago(now.saturating_sub(seconds))
}

pub(super) fn ago_rfc3339(stamp: &str, now: u64) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|time| ago(time.timestamp().max(0) as u64, now))
}

pub(super) fn reason(error: &ProtocolError) -> String {
    error.message.trim().to_owned()
}

impl PullRequestView {
    pub(crate) fn share_scene(&mut self, scene: &crate::motion::Epoch) {
        self.motion = crate::motion::owned::Owned::in_scene(scene);
    }

    pub(crate) fn release(&mut self) {
        self.wake = None;
        for page in self.pages.values_mut() {
            if !page.files_view.rendering {
                page.files_view.list = None;
                page.files_view.rendered = None;
            }
            page.conversation_view.markdown.get_mut().clear();
        }
    }

    fn shown_host(&self) -> &str {
        let (_, key) = self.current.as_ref().expect("a pull request is shown");
        &key.host
    }

    pub(super) fn noun(&self, cx: &ClientUi) -> super::Noun {
        super::Noun::at(self.store.read(cx), self.shown_host())
    }

    pub(super) fn host_name(&self, cx: &ClientUi) -> String {
        super::host_name(self.store.read(cx), self.shown_host())
    }

    pub fn new(
        store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let subscriptions = [
            observe_store_topics(&store, &[TopicKind::Index, TopicKind::SessionStatus], cx),
            cx.observe(&window_state, |_, _, cx| cx.changed()),
        ];
        Self {
            image_host: store.read(cx).image_host(),
            store,
            window_state,
            current: None,
            pages: HashMap::new(),
            ignore_ws: false,
            show_invisibles: false,
            file_column: true,
            file_filter: None,
            chips_scroll: Scroller::new(),
            motion: Default::default(),
            wake: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn show(&mut self, session: String, key: PullRequestKey, cx: &mut ModelCx<Self>) {
        let current = Some((session, key));
        if self.current != current {
            self.current = current;
            cx.changed();
        }
    }

    pub(super) fn session(&self) -> Option<String> {
        self.current.as_ref().map(|(session, _)| session.clone())
    }

    pub(super) fn compact(&self, cx: &ClientUi) -> bool {
        self.window_state.read(cx).compact
    }

    pub(super) fn page(&self) -> Option<&PullRequestPage> {
        self.pages.get(self.current.as_ref()?)
    }

    pub(super) fn page_mut(&mut self) -> Option<&mut PullRequestPage> {
        let current = self.current.clone()?;
        Some(self.pages.entry(current).or_default())
    }

    pub(super) fn edit_page(
        &mut self,
        cx: &mut ModelCx<Self>,
        edit: impl FnOnce(&mut PullRequestPage),
    ) {
        if let Some(page) = self.page_mut() {
            edit(page);
        }
        cx.changed();
    }

    pub(super) fn link(&self, cx: &ClientUi) -> Option<ThreadPullRequestLink> {
        let (session, key) = self.current.as_ref()?;
        self.store
            .read(cx)
            .pull_requests(session)
            .iter()
            .find(|link| link.key == *key)
            .cloned()
    }

    fn stack(&self, cx: &ClientUi) -> Option<tcode_core::pull_request::PullRequestStack> {
        let (session, key) = self.current.as_ref()?;
        tcode_core::pull_request::native_stack(self.store.read(cx).pull_requests(session), key)
            .cloned()
    }

    fn stack_offer(&self, cx: &ClientUi) -> Option<super::stack::StackOffer> {
        let (session, key) = self.current.as_ref()?;
        let store = self.store.read(cx);
        super::stack::StackOffer::new(
            key,
            store.pull_requests(session),
            store
                .thread_meta(session)
                .map_or(&[][..], |meta| meta.pull_request_operations.as_slice()),
        )
    }

    pub(super) fn select_layer(&mut self, key: PullRequestKey, cx: &mut ModelCx<Self>) {
        if let Some((session, _)) = self.current.clone() {
            self.store.update(cx, |store, cx| {
                store.set_open_pull_request(&session, Some(key.clone()), cx)
            });
            self.show(session, key, cx);
        }
    }

    pub(super) fn url(&self, cx: &ClientUi) -> Option<String> {
        let (session, key) = self.current.as_ref()?;
        super::page_url(self.store.read(cx).pull_requests(session), key)
    }

    pub(super) fn tab(&self, cx: &ClientUi) -> Tab {
        if let Some(tab) = self.page().and_then(|page| page.tab) {
            return tab;
        }
        let state = self
            .link(cx)
            .and_then(|link| link.snapshot)
            .map(|snapshot| snapshot.state);
        match state {
            Some(PullRequestState::Merged | PullRequestState::Closed) => Tab::Conversation,
            _ => Tab::Files,
        }
    }

    fn select_tab(&mut self, tab: Tab, cx: &mut ModelCx<Self>) {
        self.edit_page(cx, |page| page.tab = Some(tab));
    }

    pub(super) fn read<T: 'static>(
        &mut self,
        read: PullRequestRead,
        answer: impl FnOnce(PullRequestReadResponse) -> Option<T> + 'static,
        cx: &mut ModelCx<Self>,
        land: impl FnOnce(&mut PullRequestPage, Result<(T, u64), ProtocolError>, u64) + 'static,
    ) {
        if let Some(current) = self.current.clone() {
            self.read_of(current, read, answer, cx, land);
        }
    }

    fn read_of<T: 'static>(
        &mut self,
        (session, key): (String, PullRequestKey),
        read: PullRequestRead,
        answer: impl FnOnce(PullRequestReadResponse) -> Option<T> + 'static,
        cx: &mut ModelCx<Self>,
        land: impl FnOnce(&mut PullRequestPage, Result<(T, u64), ProtocolError>, u64) + 'static,
    ) {
        let task = self.store.update(cx, |store, cx| {
            store.read_pull_request(session.clone(), key.clone(), read, answer, cx)
        });
        cx.spawn_then(task, move |this, result, cx| {
            let at = crate::time::now_secs(cx);
            let result = result.map(|(data, fresh_for)| (data, at.saturating_add(fresh_for)));
            if let Some(page) = this.pages.get_mut(&(session, key)) {
                land(page, result, at);
            }
            cx.changed();
        });
    }

    pub(super) fn read_files(&mut self, cx: &mut ModelCx<Self>) {
        let Some(page) = self.page_mut() else { return };
        page.files.loading = true;
        self.read(
            PullRequestRead::Files { cursor: None },
            PullRequestReadResponse::files,
            cx,
            |page, result, at| {
                page.refreshing = false;
                let Some(files) = page.files.finish(result, at) else {
                    return;
                };
                let restart = std::mem::take(&mut page.restart_files);
                let continued = page.files.data.as_ref().is_some_and(|held| {
                    !restart
                        && held.files.len() > files.files.len()
                        && (&held.head, &held.base) == (&files.head, &files.base)
                        && held.files[..files.files.len()] == files.files[..]
                });
                if !continued && page.files.data.as_ref() != Some(&files) {
                    let head_moved = page
                        .files
                        .data
                        .as_ref()
                        .is_some_and(|held| held.head != files.head);
                    if head_moved {
                        page.files_view = FilesView::default();
                    } else {
                        page.files_view.list = None;
                        page.files_view.rendered = None;
                        page.files_view.page_error = None;
                    }
                    page.files.data = Some(files);
                }
            },
        );
    }

    pub(super) fn read_next_page(&mut self, next: String, cx: &mut ModelCx<Self>) {
        let Some(page) = self.page_mut() else { return };
        page.files_view.page_loading = true;
        page.files_view.page_error = None;
        self.read(
            PullRequestRead::Files { cursor: Some(next) },
            PullRequestReadResponse::files,
            cx,
            move |page, result, _| {
                page.files_view.page_loading = false;
                match result {
                    Ok((more, _)) => {
                        let Some(files) = page.files.data.as_mut() else {
                            return;
                        };
                        if more.head != files.head {
                            page.files.expires_at = 0;
                            return;
                        }
                        files.files.extend(more.files);
                        files.next_cursor = more.next_cursor;
                        files.complete = more.complete;
                    }
                    Err(error) => page.files_view.page_error = Some(error),
                }
            },
        );
    }

    pub(super) fn read_conversation(&mut self, cx: &mut ModelCx<Self>) {
        let Some(page) = self.page_mut() else { return };
        page.conversation.loading = true;
        self.read(
            PullRequestRead::Conversation,
            PullRequestReadResponse::conversation,
            cx,
            |page, result, at| {
                page.refreshing = false;
                let Some(conversation) = page.conversation.finish(result, at) else {
                    return;
                };
                let account_changed = page
                    .conversation
                    .data
                    .as_ref()
                    .is_some_and(|held| held.account != conversation.account);
                if account_changed {
                    page.files = Read::default();
                    page.files_view = FilesView::default();
                    page.viewed = Read::default();
                    page.viewed_marks.clear();
                    page.viewed_batch.clear();
                    page.viewed_flush = None;
                    page.conversation_view.replies.clear();
                }
                page.conversation.data = Some(*conversation);
                page.writes.waiting = false;
                page.writes.reactions.clear();
            },
        );
    }

    pub(super) fn read_viewed(&mut self, cx: &mut ModelCx<Self>) {
        let Some(page) = self.page_mut() else { return };
        page.viewed.loading = true;
        self.read(
            PullRequestRead::ViewedFiles,
            PullRequestReadResponse::viewed_files,
            cx,
            |page, result, at| {
                let Some(viewed) = page.viewed.finish(result, at) else {
                    return;
                };
                page.viewed.data = Some(viewed);
                page.viewed_marks
                    .retain(|path, _| page.viewed_batch.contains_key(path));
            },
        );
    }

    pub(super) fn read_action_state(&mut self, cx: &mut ModelCx<Self>) {
        if let Some(current) = self.current.clone() {
            self.read_action_state_of(current, cx);
        }
    }

    fn read_action_state_of(&mut self, page: (String, PullRequestKey), cx: &mut ModelCx<Self>) {
        self.pages
            .entry(page.clone())
            .or_default()
            .action_state
            .loading = true;
        self.read_of(
            page,
            PullRequestRead::ActionState,
            PullRequestReadResponse::action_state,
            cx,
            |page, result, at| {
                if let Some(state) = page.action_state.finish(result, at) {
                    page.action_state.data = Some(state);
                    page.writes.waiting = false;
                }
            },
        );
    }

    pub(super) fn lifecycle_busy(&self, session: &str, key: &PullRequestKey) -> bool {
        self.pages
            .get(&(session.to_owned(), key.clone()))
            .is_some_and(|page| page.writes.waiting || page.writes.busy.contains(LIFECYCLE))
    }

    pub(super) fn lifecycle_target(
        &self,
        session: &str,
        key: &PullRequestKey,
        shown: bool,
        cx: &mut ModelCx<Self>,
    ) -> Option<super::lifecycle::Target> {
        let current = (session.to_owned(), key.clone());
        let page = self.pages.get(&current).filter(|_| shown);
        let mut target = super::lifecycle::Target::new(
            &self.store,
            &self.window_state,
            session,
            key,
            page.and_then(|page| page.action_state.data.clone()),
            page.and_then(|page| page.merge_method),
            cx,
        )?;
        target.offer.busy = self.lifecycle_busy(session, key);
        let view = cx.owner().downgrade();
        let sent = current.clone();
        target.started = std::rc::Rc::new(clone_move!(view => move |cx| {
            let _ = view.update(cx, |view, cx| {
                let page = view.pages.entry(sent.clone()).or_default();
                page.writes.busy.insert(LIFECYCLE.into());
                cx.changed();
            });
        }));
        target.done = std::rc::Rc::new(move |result, _, cx| {
            let _ = view.update(cx, |view, cx| {
                let page = view.pages.entry(current.clone()).or_default();
                page.writes.busy.remove(LIFECYCLE);
                page.action_state.expires_at = 0;
                if !matches!(result, tcode_protocol::PullRequestActionResult::Rejected(_)) {
                    page.conversation.expires_at = 0;
                    page.files.expires_at = 0;
                }
                if *result == tcode_protocol::PullRequestActionResult::Uncertain {
                    page.writes.waiting = true;
                    if view.current.as_ref() != Some(&current) {
                        view.read_action_state_of(current.clone(), cx);
                    }
                }
                cx.changed();
            });
        });
        Some(target)
    }

    fn shown_target(&self, cx: &mut ModelCx<Self>) -> Option<super::lifecycle::Target> {
        let (session, key) = self.current.as_ref()?;
        self.lifecycle_target(session, key, true, cx)
    }

    fn run_lifecycle(
        &mut self,
        action: &super::lifecycle::RunLifecycle,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if self.current.as_ref().map(|(_, key)| key) != Some(&action.key) {
            cx.propagate();
            return;
        }
        if let Some(target) = self.shown_target(cx) {
            target.run(action.kind, window, cx);
        }
    }

    fn choose_merge_method(
        &mut self,
        action: &super::lifecycle::ChooseMergeMethod,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if self.current.as_ref().map(|(_, key)| key) != Some(&action.key) {
            return;
        }
        self.edit_page(cx, |page| page.merge_method = Some(action.method));
    }

    fn ensure_reads(&mut self, cx: &mut ModelCx<Self>) {
        let tab = self.tab(cx);
        let Some(key) = self.current.as_ref().map(|(_, key)| key.clone()) else {
            return;
        };
        let open = self
            .link(cx)
            .and_then(|link| link.snapshot)
            .is_some_and(|snapshot| snapshot.state == PullRequestState::Open);
        let Some(page) = self.page_mut() else { return };
        let now = crate::time::now_secs(cx);
        let action_due = open && page.action_state.due(now);
        let action_expires = page.action_state.expires_at;
        let (files_due, conversation_due, viewed_due) = (
            page.files.due(now),
            page.conversation.due(now),
            page.viewed.due(now),
        );
        let (conversation_expires, files_expires, viewed_expires) = (
            page.conversation.expires_at,
            page.files.expires_at,
            page.viewed.expires_at,
        );
        if conversation_due && page.conversation.data.is_some() {
            crate::store::retry_failed_pull_request_media(&key, cx);
        }
        let mut expiries = vec![conversation_expires];
        if open {
            expiries.push(action_expires);
        }
        if action_due {
            self.read_action_state(cx);
        }
        if tab == Tab::Files {
            expiries.extend([files_expires, viewed_expires]);
        }
        match tab {
            Tab::Files => {
                if files_due {
                    self.read_files(cx);
                }
                if conversation_due {
                    self.read_conversation(cx);
                }
                if viewed_due {
                    self.read_viewed(cx);
                }
            }
            Tab::Conversation => {
                if conversation_due {
                    self.read_conversation(cx);
                }
            }
        }
        let soonest = expiries.into_iter().filter(|at| *at > now).min();
        if let Some(at) = soonest
            && self.wake.as_ref().is_none_or(|(wake, _)| *wake != at)
        {
            let delay = std::time::Duration::from_secs(at.saturating_sub(now));
            let task = cx.spawn_after(delay, |this, cx| {
                this.wake = None;
                cx.changed();
            });
            self.wake = Some((at, task));
        }
    }

    pub(super) fn refresh(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some((session, key)) = self.current.clone() else {
            return;
        };
        let tab = self.tab(cx);
        crate::store::retry_failed_pull_request_media(&key, cx);
        let Some(page) = self.page_mut() else { return };
        page.refreshing = true;
        page.restart_files = true;
        page.files.error = None;
        page.conversation.error = None;
        page.viewed.error = None;
        page.action_state.error = None;
        page.action_state.expires_at = 0;
        page.conversation_view.replies.clear();
        let task = self.store.update(cx, |store, cx| {
            store.command(
                Command::RefreshPullRequest {
                    session_id: session,
                    key,
                },
                cx,
            )
        });
        cx.spawn_in_then(window, task, move |this, result, window, cx| match result {
            Ok(_) => {
                match tab {
                    Tab::Files => {
                        this.read_files(cx);
                        this.read_viewed(cx);
                        this.read_conversation(cx);
                    }
                    Tab::Conversation => this.read_conversation(cx),
                }
                cx.changed();
            }
            Err(error) => {
                this.edit_page(cx, |page| page.refreshing = false);
                let failed = match this.loaded_at() {
                    Some(loaded) => {
                        t!(
                            "detail.refresh_failed",
                            ago = ago(loaded, crate::time::now_secs(cx))
                        )
                    }
                    None => t!("detail.refresh_failed_unloaded"),
                };
                window.push_notification(
                    Notification::warning(failed.into_owned() + " " + &reason(&error)),
                    cx,
                );
                cx.changed();
            }
        });
    }

    pub(super) fn retry(&mut self, cx: &mut ModelCx<Self>) {
        self.edit_page(cx, |page| {
            page.files.error = None;
            page.conversation.error = None;
            page.viewed.error = None;
            page.action_state.error = None;
        });
    }

    fn change_link(&mut self, action: &ChangeLink, window: &mut Surface, cx: &mut ModelCx<Self>) {
        super::change_link(&self.store, self.session(), action, window, cx);
    }

    fn change_watch(&mut self, action: &ChangeWatch, window: &mut Surface, cx: &mut ModelCx<Self>) {
        super::change_watch(&self.store, self.session(), action, window, cx);
    }

    fn header(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.compact(cx);
        let Some((session, key)) = self.current.clone() else {
            return crate::empty();
        };
        let link = self.link(cx);
        let stack = self.stack(cx);
        let layer = stack
            .as_ref()
            .and_then(|stack| stack.layers.iter().find(|layer| layer.number == key.number));
        let visible = link.as_ref().is_some_and(|link| link.visible());
        let snapshot = link
            .as_ref()
            .filter(|link| link.visible())
            .and_then(|link| link.snapshot.clone());
        let badge = row_state(
            link.as_ref().and_then(|link| link.snapshot.as_ref()),
            layer.map(|layer| layer.state),
        );
        let (glyph, color, state_label) = appearance(badge, cx);
        let id = |part: &str| {
            crate::scene::ViewKey::from(ss!("pr-detail-{}-{}-{part}", key.repository, key.number))
        };
        let glyph = crate::motion::status_icon(id("state"), glyph, color, window, cx);
        let chip_mark =
            crate::motion::step(id("state-chip"), super::state_mark(badge, cx), window, cx);
        let synced = crate::motion::shown(id("synced"), snapshot.clone(), window, cx);
        let title = snapshot
            .as_ref()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| {
                layer
                    .map(|layer| layer.head_branch.clone())
                    .unwrap_or_else(|| key.repository.clone())
            });
        let muted = cx.theme().muted_foreground;
        let mut line_two = kids!(
            hstack()
                .flex_wrap()
                .gap_x(cx.theme().tokens.spacing.sm)
                .gap_y(cx.theme().tokens.spacing.xxs)
                .items_center()
                .text_secondary(compact, cx),
            block()
                .id("pr-detail-number")
                .mono(cx)
                .child(format!("#{}", key.number))
                .with_tooltip({
                    let label =
                        super::number_tooltip(link.as_ref(), self.store.read(cx).host_now_secs(cx));
                    move |_, _| Tooltip::new(label.clone())
                }),
            material::marked_status_chip(chip_mark, tr!(state_label), cx)
        );
        if let Some(synced) = &synced {
            let snapshot = &synced.value;
            if let Some(author) = &snapshot.author {
                line_two = line_two.child(synced.fade(kids!(
                    hstack().gap(4.0).items_center(),
                    self.avatar(
                        &author.login,
                        self.author_avatar(&author.login).as_deref(),
                        16.,
                        cx,
                    ),
                    fade_text(author.login.clone())
                )));
            }
            let (base, head) = (snapshot.base_branch.clone(), snapshot.head_branch.clone());
            line_two = kids!(
                line_two,
                synced.fade(
                    block()
                        .id("pr-detail-branches")
                        .min_width(0.0)
                        .max_width(320.)
                        .clip()
                        .mono(cx)
                        .child(fade_text(format!("{base} ← {head}")))
                        .with_text_tooltip(t!(
                            "detail.merging_into",
                            head = head.clone(),
                            base = base.clone()
                        )),
                ),
                ..[
                    (&snapshot.updated_at, "pull_requests.detail.updated"),
                    (&snapshot.merged_at, "pull_requests.conversation.merged"),
                    (&snapshot.closed_at, "pull_requests.conversation.closed"),
                ]
                .into_iter()
                .find_map(|(at, key)| {
                    let host_now = self.store.read(cx).host_now_secs(cx);
                    Some((ago_rfc3339(at.as_deref()?, host_now)?, key))
                })
                .map(|(ago, key)| synced.fade(fade_text(tr!(key, ago = ago))))
            );
        }
        let mut chips = hstack()
            .gap_sm(cx)
            .items_center()
            .text_secondary(compact, cx)
            .fg(cx);
        let mut has_chip = false;
        let mut drawn = false;
        let open = snapshot
            .as_ref()
            .filter(|s| s.state == PullRequestState::Open);
        let chip = |part: &str,
                    icon: IconName,
                    color,
                    label: String,
                    window: &mut Surface,
                    cx: &mut ClientUi| {
            kids!(
                hstack().fixed().gap(4.0).items_center(),
                crate::motion::status_icon(id(&format!("{part}-icon")), icon, color, window, cx,),
                block().single_line().child(crate::motion::cross_fade_text(
                    id(&format!("{part}-label")),
                    label,
                    window,
                    cx,
                ))
            )
        };
        macro_rules! push_chip {
            ($part:literal, $shown:expr, $icon:expr, $color:expr, $label:expr) => {
                has_chip |= !$shown.leaving();
                drawn = true;
                chips = chips.child($shown.fade(chip($part, $icon, $color, $label, window, cx)));
            };
        }
        if let Some(checks) =
            crate::motion::shown(id("checks"), open.and_then(|s| s.checks_state), window, cx)
        {
            let (icon, color, label) = super::checks_appearance(checks.value, cx);
            push_chip!("checks", checks, icon, color, tr_s!(label));
        }
        if let Some(review) = crate::motion::shown(
            id("review"),
            open.and_then(|s| s.review_decision),
            window,
            cx,
        ) {
            let (icon, color, label) = super::review_appearance(review.value, cx);
            push_chip!("review", review, icon, color, tr_s!(label));
        }
        let behind = open.and_then(|snapshot| self.behind(&key, snapshot, cx));
        if let Some(behind) = crate::motion::shown(id("behind"), behind, window, cx) {
            has_chip |= !behind.leaving();
            drawn = true;
            chips =
                chips.child(behind.fade(block().child(Self::behind_chip(&behind.value, compact))));
        }
        if let Some(conflict) = crate::motion::shown(
            id("conflict"),
            open.filter(|s| s.mergeability == Mergeability::Conflicting)
                .map(|s| s.base_branch.clone()),
            window,
            cx,
        ) {
            let label = ts!("conflict", base = conflict.value.clone());
            push_chip!(
                "conflict",
                conflict,
                IconName::GitMergeConflict,
                cx.theme().warning_foreground,
                label
            );
        }
        let selector = self.stack_offer(cx).map(|offer| {
            let target = (!self.read_only(cx))
                .then(|| self.shown_target(cx))
                .flatten();
            let action = self.page().and_then(|page| page.action_state.data.clone());
            (offer, target, action)
        });
        if let Some(shown) =
            crate::motion::shown_if(id("stack-map"), selector.is_some(), window, cx)
        {
            has_chip |= !shown.leaving();
            drawn = true;
            chips = chips.child(shown.fade(block().children(selector.map(
                |(offer, target, action)| {
                    super::stack::map_selector(cx.owner(), offer, target, action, compact, cx)
                },
            ))));
        }
        let watching = (visible
            && link.as_ref().is_some_and(|link| link.watch.is_some())
            && snapshot
                .as_ref()
                .is_none_or(|s| s.state == PullRequestState::Open))
        .then(|| {
            self.store
                .read(cx)
                .thread_meta(&session)
                .is_some_and(|meta| meta.pull_request_watches_paused)
        });
        if let Some(watching) = crate::motion::shown(id("watching"), watching, window, cx) {
            has_chip |= !watching.leaving();
            drawn = true;
            let paused = watching.value;
            chips = chips.child(
                watching.fade(
                    block()
                        .id("pr-detail-watch")
                        .child(Icon::new(IconName::Eye).ink(muted))
                        .with_text_tooltip(tr!(if paused {
                            "pull_requests.watching_paused_tooltip"
                        } else {
                            "pull_requests.watching_note"
                        })),
                ),
            );
        }
        let chip_row = crate::motion::shown_if(id("chips"), has_chip, window, cx);
        let condition = match link.as_ref().map(|link| link.source) {
            Some(PullRequestSource::Dismissed) => Some("pull_requests.source_dismissed"),
            None => Some("pull_requests.source_not_linked"),
            _ => None,
        };
        let condition = crate::motion::shown(id("condition"), condition, window, cx);
        kids!(
            vstack()
                .fixed()
                .pad_x(if compact {
                    material::COMPACT_PAGE_INSET
                } else {
                    cx.theme().tokens.spacing.sm
                })
                .pad_top(8.0)
                .pad_bottom(8.0)
                .gap_xs(cx),
            kids!(
                hstack().items_start().gap(8.0),
                block()
                    .pad_top(cx.theme().tokens.spacing.xs)
                    .text_title(cx)
                    .child(glyph),
                self.title_line(title, snapshot.is_some(), window, cx)
            ),
            line_two
        )
        .when_some(chip_row.filter(|_| drawn), |header, chip_row| {
            header.child(chip_row.fold(if compact {
                hstack()
                    .id("pr-detail-chips")
                    .fill_width()
                    .overflow_x_scroll_area()
                    .track_scroll(&self.chips_scroll)
                    .edge_fades(material::content_surface(cx), 0.)
                    .child(chips.fixed())
                    .widget()
            } else {
                chips.flex_wrap().widget()
            }))
        })
        .children(condition.map(|condition| {
            condition.fold(kids!(
                hstack().gap(4.0).items_center().text_secondary(compact, cx),
                Icon::new(IconName::Unlink),
                block().min_width(0.0).child(tr!(condition.value))
            ))
        }))
        .widget()
    }

    fn behind(
        &self,
        key: &PullRequestKey,
        snapshot: &tcode_core::pull_request::PullRequestSnapshot,
        cx: &mut ModelCx<Self>,
    ) -> Option<Behind> {
        let offer = self.shown_target(cx)?.offer;
        let state = offer.action.as_ref()?;
        let behind = state.behind_by.filter(|behind| *behind > 0)?;
        if offer.conflicting
            || offer.route != tcode_core::pull_request::PullRequestStackRoute::Single
        {
            return None;
        }
        let base = snapshot.base_branch.clone();
        let label = if behind == 1 {
            ts!("actions.behind_one", base = base.clone())
        } else {
            ts!("actions.behind", count = behind, base = base.clone())
        };
        let merges = super::lifecycle::merges_base(state);
        let tooltip = tr_s!(
            if merges {
                "pull_requests.actions.update_tooltip"
            } else {
                "pull_requests.actions.rebase_tooltip"
            },
            base = base,
            head = snapshot.head_branch.clone(),
            host_name = self.host_name(cx)
        );
        let updates =
            (state.can_update_branch && state.capabilities.update_branch && !self.read_only(cx))
                .then(|| key.clone());
        Some(Behind {
            label,
            tooltip,
            updates,
            merges,
            busy: offer.busy,
        })
    }

    fn behind_chip(behind: &Behind, compact: bool) -> Widget {
        let Behind {
            label,
            tooltip,
            updates,
            merges,
            busy,
        } = behind.clone();
        let chip = Button::new("pr-behind")
            .ghost_compact()
            .xsmall()
            .icon(IconName::ArrowUpDown)
            .label(label);
        match updates {
            Some(key) => chip
                .dropdown_menu(move |menu, _, _| {
                    let item = |kind| super::lifecycle::RunLifecycle {
                        key: key.clone(),
                        kind,
                    };
                    let menu = menu.label(tooltip.clone());
                    let menu = if merges {
                        menu.menu_with_icon_and_enable(
                            ts!("actions.update_branch"),
                            IconName::GitMerge,
                            item(super::lifecycle::Lifecycle::UpdateBranch),
                            !busy,
                        )
                    } else {
                        menu
                    };
                    menu.menu_with_icon_and_enable(
                        ts!("actions.update_rebase_menu"),
                        IconName::RefreshCw,
                        item(super::lifecycle::Lifecycle::UpdateRebase),
                        !busy,
                    )
                })
                .touch(compact)
                .widget(),
            None => chip.tooltip(tooltip).widget(),
        }
    }

    fn title_line(
        &self,
        title: String,
        known: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.compact(cx);
        let id = |part: &str| {
            let key = self
                .current
                .as_ref()
                .map(|(_, key)| key.number)
                .unwrap_or_default();
            crate::scene::ViewKey::from(ss!("pr-detail-{key}-{part}"))
        };
        let editable = known
            && !self.read_only(cx)
            && self
                .page()
                .and_then(|page| page.conversation.data.as_ref())
                .is_some_and(|conversation| conversation.permissions.update);
        let editing = self.writes().and_then(|writes| writes.title.as_ref());
        let editor = self.motion.transition(
            SmolStr::from(id("title-editing").to_string()),
            if editing.is_some() && !compact {
                1.
            } else {
                0.
            },
            window,
            cx,
        );
        let plain = |cx: &ClientUi| {
            block()
                .grow_min()
                .text_title(cx)
                .line_clamp(2)
                .when(!known, |title| title.mono(cx))
                .child(title.clone())
        };
        if let Some((input, _)) = editing.filter(|_| !compact) {
            let saving = self.busy("title");
            let blank = input.read(cx).value().trim().is_empty();
            return kids!(
                hstack()
                    .grow_min()
                    .gap(8.0)
                    .items_center()
                    .child_if(editor < 1., || plain(cx).fill_abs().opacity(1. - editor))
                    .on_action(cx.handler(|this, _: &crate::shortcut::Cancel, _, cx| {
                        this.cancel_title(cx)
                    }),),
                block()
                    .grow_min()
                    .text_title(cx)
                    .opacity(editor)
                    .child(Input::new(input).disabled(saving)),
                Button::new("pr-title-cancel")
                    .ghost_xs()
                    .disabled(saving)
                    .label(t!("compose.cancel"))
                    .on_activate(cx.handler(|this, _, _, cx| this.cancel_title(cx))),
                Button::new("pr-title-save")
                    .primary_xs()
                    .loading(saving)
                    .disabled(blank)
                    .label(t!("compose.save"))
                    .on_activate(cx.handler(|this, _, window, cx| this.save_title(window, cx)))
            )
            .widget();
        }
        let text = block()
            .grow_min()
            .text_title(cx)
            .line_clamp(2)
            .opacity(1. - editor)
            .child(crate::motion::cross_fade(
                id("title"),
                (title.clone(), known),
                window,
                cx,
                |(title, known), _, cx| {
                    block()
                        .when(!*known, |title| title.mono(cx))
                        .child(title.clone())
                        .widget()
                },
            ));
        if !editable {
            return text.widget();
        }
        let hovered = window.local(id("title-hovered"), cx, |_, _| false);
        let affordance = if compact {
            self.title_sheet(cx)
        } else {
            let shown = crate::motion::step(
                id("title-edit-shown"),
                if *hovered.read(cx) { 1. } else { 0. },
                window,
                cx,
            );
            block()
                .fixed()
                .opacity(shown)
                .when(shown == 0., |affordance| affordance.invisible())
                .child(
                    icon_action("pr-title-edit", IconName::Pencil, t!("compose.edit_title"))
                        .on_activate(
                            cx.handler(move |this, _, window, cx| this.start_title(window, cx)),
                        ),
                )
                .widget()
        };
        kids!(
            hstack()
                .id("pr-header-title")
                .grow_min()
                .gap(4.0)
                .items_start()
                .on_hover(crate::motion::pointer_hover(move |is_hovered, _, cx| {
                    hovered.update(cx, |hovered, cx| {
                        if *hovered != *is_hovered {
                            *hovered = *is_hovered;
                            cx.changed();
                        }
                    })
                })),
            text,
            affordance
        )
        .widget()
    }

    fn title_sheet(&self, cx: &mut ModelCx<Self>) -> Widget {
        let view = cx.owner();
        crate::widgets::Popover::new("pr-title-sheet")
            .bottom_sheet(t!("compose.edit_title"))
            .open(self.sheet_open(&super::compose::Sheet::Title))
            .on_open_change(clone_move!(view => move |open, _, cx| {
                    if !*open {
                        view.update(cx, |view, cx| view.cancel_title(cx));
                    }
                }))
            .content(move |_, _, cx| {
                let this = view.read(cx);
                let Some((input, _)) = this.writes().and_then(|writes| writes.title.as_ref())
                else {
                    return crate::empty();
                };
                let saving = this.busy("title");
                let blank = input.read(cx).value().trim().is_empty();
                kids!(vstack()
                    .fill_width()
                    .pad(12.0)
                    .gap(12.0), Input::new(input).disabled(saving), hstack().justify_end().child(
                            Button::new("pr-title-sheet-save")
                                .primary_sm()
                                .loading(saving)
                                .disabled(blank)
                                .label(t!("compose.save"))
                                .on_activate(update_win_cb!(view => |view, window, cx| view.save_title(window, cx))),
                        ))
                    .widget()
            })
            .widget()
    }

    fn start_title(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let title = self
            .link(cx)
            .and_then(|link| link.snapshot)
            .map(|snapshot| snapshot.title)
            .unwrap_or_default();
        let input = cx.model(|cx| {
            let mut input = crate::widgets::input::InputState::new(window, cx);
            input.set_value(title, window, cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &crate::widgets::input::InputEvent, window, cx| match event {
                crate::widgets::input::InputEvent::PressEnter { .. } => this.save_title(window, cx),
                crate::widgets::input::InputEvent::Change => cx.changed(),
                _ => {}
            },
        );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let compact = self.compact(cx);
        self.edit_writes(cx, |writes| {
            writes.title = Some((input, subscription));
            if compact {
                writes.sheet = Some(super::compose::Sheet::Title);
            }
        });
    }

    fn cancel_title(&mut self, cx: &mut ModelCx<Self>) {
        if self.busy("title") {
            return;
        }
        self.edit_writes(cx, |writes| {
            writes.title = None;
            if writes.sheet == Some(super::compose::Sheet::Title) {
                writes.sheet = None;
            }
        });
    }

    fn save_title(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(title) = self
            .writes()
            .and_then(|writes| writes.title.as_ref())
            .map(|(input, _)| input.read(cx).value().trim().to_owned())
            .filter(|title| !title.is_empty())
        else {
            return;
        };
        if self.busy("title") {
            return;
        }
        self.send_write(
            tcode_protocol::PullRequestAction::Edit {
                title: Some(title),
                body: None,
            },
            super::compose::Write::Edit,
            "title".into(),
            window,
            cx,
            |this, result, _, cx| {
                if *result == tcode_protocol::PullRequestActionResult::Applied {
                    this.cancel_title(cx);
                }
            },
        );
    }

    fn menu(&self, cx: &mut ModelCx<Self>) -> Option<super::RowMenu> {
        let offer = (!self.read_only(cx))
            .then(|| self.shown_target(cx).map(|target| target.offer))
            .flatten();
        let (session, key) = self.current.as_ref()?;
        let link = self.link(cx);
        let watchable = self
            .store
            .read(cx)
            .thread_meta(session)
            .is_some_and(|meta| {
                !meta.is_settled() && meta.archived_at.is_none() && meta.parent_session_id.is_none()
            });
        Some(row_menu(
            key.clone(),
            self.url(cx).unwrap_or_default(),
            self.host_name(cx),
            link.as_ref(),
            watchable,
            move |_| offer.clone(),
        ))
    }

    fn sub_bar(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let key = self.current.as_ref().map(|(_, key)| key.clone());
        let refreshing = self.page().is_some_and(|page| page.refreshing);
        let url = self.url(cx);
        let store = self.store.clone();
        let session = self.current.as_ref().map(|(session, _)| session.clone());
        kids!(
            material::bar_divider_below(
                material::bar("pr-detail-sub-bar", material::Bar::Toolbar, false, cx),
                cx,
            )
            .items_center()
            .child(
                Button::new("pr-detail-back")
                    .ghost_sm()
                    .icon(IconName::ChevronLeft)
                    .label(t!("detail.back"))
                    .tooltip(t!("detail.back_tooltip"))
                    .on_activate(move |_, _, cx| {
                        if let Some(session) = &session {
                            store.update(cx, |store, cx| {
                                store.set_open_pull_request(session, None, cx)
                            });
                        }
                    }),
            )
            .spacer(),
            ..self.primary(false, window, cx),
            self.refresh_button(refreshing, false, cx)
        )
        .when_some(url, |bar, url| {
            bar.child(
                Button::new("pr-detail-open")
                    .ghost_sm_compact()
                    .icon(IconName::ExternalLink)
                    .tooltip(t!("open_on_host", host_name = self.host_name(cx)))
                    .on_activate(move |_, _, cx| cx.open_url(&url)),
            )
        })
        .when_some(self.menu(cx).zip(key), |bar, (menu, key)| {
            bar.child(
                Button::new("pr-detail-menu")
                    .ghost_sm_compact()
                    .icon(IconName::Ellipsis)
                    .aria_tooltip(t!("actions_for", number = key.number))
                    .dropdown_menu(move |menu_state, window, cx| (menu)(menu_state, window, cx)),
            )
        })
    }

    fn primary(
        &self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let current = (!self.read_only(cx))
            .then(|| {
                let target = self.shown_target(cx)?;
                let primary = target.offer.primary()?;
                Some((target, primary))
            })
            .flatten();
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let id = |part: &str| crate::scene::ViewKey::from(ss!("pr-primary-{number}-{part}"));
        let target = self.shown_target(cx);
        let kept =
            crate::motion::shown(id("shown"), current.map(|(_, primary)| primary), window, cx)?;
        let action = match target {
            Some(target) => crate::motion::cross_fade(
                id("kind"),
                kept.value,
                window,
                cx,
                move |primary, _, cx| {
                    super::lifecycle::primary_element(&target, *primary, compact, cx)
                },
            ),
            None => crate::empty(),
        };
        Some(if compact {
            kept.fold(
                block()
                    .fixed()
                    .pad_x(material::COMPACT_PAGE_INSET)
                    .pad_bottom(8.0)
                    .child(action),
            )
        } else {
            kept.fade(action)
        })
    }

    fn loaded_at(&self) -> Option<u64> {
        self.page().and_then(|page| {
            [page.files.loaded_at, page.conversation.loaded_at]
                .into_iter()
                .filter(|at| *at > 0)
                .min()
        })
    }

    pub(super) fn refresh_button(
        &self,
        refreshing: bool,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let loaded = self.loaded_at();
        let tooltip = match (refreshing, loaded) {
            (true, _) => {
                ts!("detail.refreshing", pr = self.noun(cx).pr)
            }
            (false, Some(loaded)) => ts!(
                "detail.refresh",
                ago = ago(loaded, crate::time::now_secs(cx))
            ),
            (false, None) => ts!("detail.refresh_unloaded"),
        };
        let button = material::toolbar_icon_button(
            "pr-detail-refresh",
            IconName::RefreshCw,
            tooltip,
            compact,
        )
        .on_activate(cx.handler(|this, _, window, cx| this.refresh(window, cx)));
        crate::motion::Sampled::new(move |window, cx| {
            let spin = crate::motion::step(
                "pr-detail-refreshing",
                if refreshing { 1. } else { 0. },
                window,
                cx,
            );
            kids!(block()

                .fixed(), block().opacity(1. - spin).child(button), if spin > 0. => block()
                            .fill_abs()
                            .center()
                            .opacity(spin)
                            .when(refreshing, |spinner| spinner.intercept_pointer())
                            .child(crate::widgets::spinner::Spinner::new().small()))
            .widget()
        })
        .widget()
    }

    pub fn nav_actions(&self, cx: &mut ModelCx<Self>) -> Vec<Widget> {
        let refreshing = self.page().is_some_and(|page| page.refreshing);
        let mut actions = vec![self.refresh_button(refreshing, true, cx)];
        if let Some((menu, key)) = self
            .menu(cx)
            .zip(self.current.as_ref().map(|(_, key)| key.clone()))
        {
            let edit_title = !self.read_only(cx)
                && self
                    .page()
                    .and_then(|page| page.conversation.data.as_ref())
                    .is_some_and(|conversation| conversation.permissions.update);
            actions.push(
                on_actions!(
                    block(), cx => Self::change_link, Self::change_watch, Self::run_lifecycle, Self::choose_merge_method
                )
                .on_action(
                        cx.handler(|this, _: &EditTitle, window, cx| this.start_title(window, cx)),
                    )
                    .child(
                        material::toolbar_icon_button(
                            "pr-detail-menu",
                            IconName::Ellipsis,
                            ts!("actions_for", number = key.number),
                            true,
                        )
                        .dropdown_menu(move |menu_state, window, cx| {
                            let menu_state = (menu)(menu_state, window, cx);
                            if edit_title {
                                menu_state.separator().menu_with_icon(
                                    ts!("compose.edit_title"),
                                    IconName::Pencil,
                                    EditTitle,
                                )
                            } else {
                                menu_state
                            }
                        })
                        .touch(true),
                    )
                    .widget(),
            );
        }
        actions
    }

    pub fn nav_title(&self) -> SmolStr {
        self.current
            .as_ref()
            .map(|(_, key)| format!("#{}", key.number))
            .unwrap_or_default()
            .into()
    }

    fn files_label(&self, cx: &ClientUi) -> String {
        let read = self
            .page()
            .and_then(|page| page.files.data.as_ref())
            .and_then(|files| files.changed_files);
        let count = read.or_else(|| {
            self.link(cx)
                .and_then(|link| link.snapshot.as_ref().and_then(|s| s.changed_files))
        });
        count_label(
            "pull_requests.detail.files",
            "pull_requests.detail.files_count",
            count,
        )
    }

    fn switch(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.compact(cx);
        let tab = self.tab(cx);
        let page = self.page();
        let link = self.link(cx);
        let conversation_count =
            page.and_then(|page| page.conversation.data.as_ref())
                .map(|conversation| {
                    conversation
                        .comments
                        .iter()
                        .filter(|comment| {
                            comment.review_state.is_none()
                                || super::conversation::visible_body(&comment.body).is_some()
                        })
                        .count()
                });
        let segments = [
            ("files", self.files_label(cx), Tab::Files),
            (
                "conversation",
                count_label(
                    "pull_requests.detail.conversation",
                    "pull_requests.detail.conversation_count",
                    conversation_count.map(|count| count as u64),
                ),
                Tab::Conversation,
            ),
        ]
        .into_iter()
        .map(|(id, label, segment)| {
            TabItem::new(ss!("pr-view-{id}"), label)
                .selected(tab == segment)
                .on_activate(crate::update_cb!(cx.owner() => |view, cx| {
                    view.select_tab(segment, cx)
                }))
        })
        .collect::<Vec<_>>();
        let stats = (tab == Tab::Files)
            .then(|| link.as_ref().and_then(|link| link.snapshot.clone()))
            .flatten()
            .and_then(|snapshot| snapshot.additions.zip(snapshot.deletions));
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let stats = crate::motion::fade_opt(
            ss!("pr-detail-{number}-stats"),
            stats,
            window,
            cx,
            |&(additions, deletions), _, cx| {
                crate::diff::line_stats(additions, deletions, compact, true, cx)
            },
        );
        let switch = block().grow_min().child(
            TabBar::new("pr-view")
                .segmented()
                .compact(compact)
                .items(segments),
        );
        if compact {
            let spacing = &cx.theme().tokens.spacing;
            kids!(
                hstack()
                    .fixed()
                    .pad_y(spacing.sm)
                    .pad_x(material::COMPACT_PAGE_INSET)
                    .gap(spacing.sm),
                switch,
                ..stats
            )
            .widget()
        } else {
            kids!(
                material::bar("pr-view-bar", material::Bar::Toolbar, false, cx).items_center(),
                switch,
                ..stats
            )
            .widget()
        }
    }

    fn notices(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Vec<Widget> {
        let mut notices = Vec::new();
        let errors = self.page().map(|page| {
            [
                &page.files.error,
                &page.conversation.error,
                &page.viewed.error,
            ]
            .into_iter()
            .flatten()
            .map(|error| error.code.clone())
            .collect::<Vec<_>>()
        });
        let errors = errors.unwrap_or_default();
        let inset = if self.compact(cx) {
            material::COMPACT_PAGE_INSET
        } else {
            cx.theme().tokens.spacing.sm
        };
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let kept = |part: &str, text: Option<String>, window: &mut Surface, cx: &mut ClientUi| {
            crate::motion::shown(ss!("pr-detail-{number}-notice-{part}"), text, window, cx)
        };
        let notice =
            |kept: &crate::motion::Shown<String>, action: Option<Widget>, cx: &ClientUi| {
                let text = kept.value.clone();
                block()
                    .pad_x(inset)
                    .child(kept.fold(kids!(
                    material::card(cx).horizontal().items_center().text_xs_tok(cx),
                    block().grow_min().child(text),
                    ..action
                )))
                    .widget()
            };
        let credential = errors
            .iter()
            .find_map(|code| match code.as_str() {
                "pull_request_no_credential" => Some("pull_requests.notice_no_credential"),
                "pull_request_host_disabled" => Some("pull_requests.notice_host_disabled"),
                _ => None,
            })
            .map(|notice| {
                tr_s!(
                    notice,
                    host = self
                        .current
                        .as_ref()
                        .map(|(_, key)| key.host.clone())
                        .unwrap_or_default()
                )
            });
        if let Some(credential) = kept("credential", credential, window, cx) {
            notices.push(notice(
                &credential,
                Some(
                    Button::new("pr-detail-settings")
                        .ghost_xs()
                        .label(t!("open_settings"))
                        .on_activate(|_, window, cx| {
                            window.dispatch_action(Box::new(super::OpenSourceControl), cx)
                        })
                        .widget(),
                ),
                cx,
            ));
        }
        let rate_limited = errors
            .iter()
            .any(|code| code == "pull_request_rate_limited")
            .then(|| {
                ts!(
                    "notice_rate_limited",
                    host_name = self.host_name(cx),
                    when = self
                        .link(cx)
                        .and_then(|link| match link.sync_error {
                            Some(tcode_core::pull_request::PullRequestSyncError::RateLimited {
                                retry_at,
                            }) => Some(super::resumes(
                                retry_at,
                                self.store.read(cx).host_now_secs(cx),
                            )),
                            _ => None,
                        })
                        .unwrap_or_else(|| t!("notice_soon").into_owned())
                )
            });
        if let Some(rate_limited) = kept("rate-limited", rate_limited, window, cx) {
            notices.push(notice(&rate_limited, None, cx));
        }
        let unlinked = self
            .link(cx)
            .is_some_and(|link| !link.visible() && link.source != PullRequestSource::Stack)
            || (self.link(cx).is_none() && self.stack(cx).is_none());
        let relink = self
            .url(cx)
            .zip(self.current.as_ref().map(|(_, key)| key.clone()))
            .filter(|_| unlinked);
        let unlinked = kept(
            "unlinked",
            relink.is_some().then(|| ts!("detail.no_longer_linked")),
            window,
            cx,
        );
        if let Some(unlinked) = unlinked {
            notices.push(notice(
                &unlinked,
                relink.map(|(url, key)| {
                    Button::new("pr-detail-relink")
                        .ghost_xs()
                        .label(t!("relink"))
                        .on_activate(move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(ChangeLink {
                                    key: key.clone(),
                                    url: url.clone(),
                                    linking: true,
                                }),
                                cx,
                            )
                        })
                        .widget()
                }),
                cx,
            ));
        }
        let stale = self.page().and_then(|page| {
            let files = page
                .files
                .data
                .as_ref()
                .and(page.files.error.as_ref())
                .map(|error| (error.code.clone(), page.files.loaded_at));
            let conversation = page
                .conversation
                .data
                .as_ref()
                .and(page.conversation.error.as_ref())
                .map(|error| (error.code.clone(), page.conversation.loaded_at));
            files
                .or(conversation)
                .filter(|(code, _)| code != "pull_request_rate_limited")
        });
        let stale = stale.map(|(_, loaded_at)| {
            ts!(
                "detail.refresh_failed",
                ago = ago(loaded_at, crate::time::now_secs(cx))
            )
        });
        if let Some(stale) = kept("stale", stale, window, cx) {
            notices.push(notice(
                &stale,
                Some(
                    Button::new("pr-detail-retry")
                        .ghost_xs()
                        .label(t!("detail.retry"))
                        .on_activate(cx.handler(|this, _, _, cx| this.retry(cx)))
                        .widget(),
                ),
                cx,
            ));
        }
        notices
    }

    pub(super) fn settle_body(
        &self,
        part: &str,
        loading: bool,
        body: Widget,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let fade = crate::motion::CrossFade::new(
            ss!("pr-detail-{number}-{part}-loading"),
            usize::from(!loading),
            2,
            window,
            cx,
        )
        .fill();
        let column = |body: Widget| block().fill().vertical().clip().child(body).widget();
        let mut layers = vec![(usize::from(!loading), column(body))];
        if !loading && fade.shows(0) {
            layers.push((0, column(material::loading_skeleton(cx))));
        }
        fade.render(layers).grow_min_h().widget()
    }

    pub(super) fn failure(
        &self,
        error: &ProtocolError,
        title: String,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let Some((_, key)) = self.current.clone() else {
            return crate::empty();
        };
        match error.code.as_str() {
            code @ ("pull_request_no_credential" | "pull_request_host_disabled") => {
                material::empty_state(
                    Icon::new(IconName::Lock),
                    tr_s!(
                        if code == "pull_request_host_disabled" {
                            "pull_requests.detail.host_disabled_title"
                        } else {
                            "pull_requests.detail.no_credential_title"
                        },
                        host_name = self.host_name(cx),
                        pr = self.noun(cx).pr
                    ),
                    String::new(),
                    cx,
                )
                .widget()
            }
            "pull_request_not_found" => {
                let url = self.url(cx);
                material::empty_state(
                    Icon::new(IconName::GitPullRequest),
                    ts!(
                        "detail.unavailable_title",
                        number = key.number,
                        pr = self.noun(cx).title
                    ),
                    ts!("detail.unavailable_desc"),
                    cx,
                )
                .child(kids!(
                    hstack().gap(8.0),
                    Button::new("pr-unavailable-retry")
                        .outline_sm()
                        .label(t!("detail.retry"))
                        .on_activate(cx.handler(|this, _, _, cx| this.retry(cx))),
                    ..url.map(|url| {
                        Button::new("pr-unavailable-open")
                            .ghost_sm()
                            .label(t!("open_on_host", host_name = self.host_name(cx)))
                            .on_activate(move |_, _, cx| cx.open_url(&url))
                    })
                ))
                .widget()
            }
            _ => block()
                .pad(cx.theme().tokens.spacing.md)
                .child(kids!(
                    material::notice(crate::material::StatusTone::Danger, cx)
                        .vertical()
                        .items_start(),
                    crate::typography::title(title, cx),
                    crate::typography::secondary(reason(error), self.compact(cx), cx,),
                    block().child(
                        Button::new("pr-failure-retry")
                            .outline_xs()
                            .label(t!("detail.retry"))
                            .on_activate(cx.handler(|this, _, _, cx| this.retry(cx))),
                    )
                ))
                .widget(),
        }
    }

    fn author_avatar(&self, login: &str) -> Option<String> {
        let conversation = self.page()?.conversation.data.as_ref()?;
        std::iter::once(&conversation.description)
            .chain(&conversation.comments)
            .filter_map(|comment| comment.author.as_ref())
            .find(|author| author.login == login)?
            .avatar_url
            .clone()
    }

    pub(super) fn files_of(&self) -> Option<&[PullRequestFile]> {
        self.page()
            .and_then(|page| page.files.data.as_ref())
            .map(|files| files.files.as_slice())
    }
}

impl Component for PullRequestView {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        if self.current.is_none() {
            return crate::empty();
        }
        self.ensure_reads(cx);
        let compact = self.compact(cx);
        let tab = self.tab(cx);
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let fade = crate::motion::CrossFade::new(
            ss!("pr-detail-{number}-tab"),
            usize::from(tab == Tab::Conversation),
            2,
            window,
            cx,
        )
        .fill();
        let column = |body: Widget| block().fill().vertical().child(body);
        let mut layers = Vec::new();
        if fade.shows(0) {
            layers.push((0, column(self.render_files(window, cx)).widget()));
        }
        if fade.shows(1) {
            layers.push((1, column(self.render_conversation(window, cx)).widget()));
        }
        let page = self
            .motion
            .entered("page", key_id(self.current.as_ref()), window, cx);
        kids!(
            kids!(on_actions!(
            vstack().fill().opacity(page).min_width(0.0), cx =>
            Self::change_link, Self::change_watch, Self::on_selection_menu,
            Self::on_comment_menu, Self::run_lifecycle, Self::choose_merge_method
        ), if !compact => self.sub_bar(window, cx), self.header(window, cx))
            .when(compact, |view| {
                view.children(self.primary(true, window, cx))
            }),
            ..self.notices(window, cx),
            self.switch(window, cx),
            fade.render(layers).grow_min_h()
        )
        .widget()
    }
}

fn key_id(current: Option<&(String, PullRequestKey)>) -> String {
    current.map_or_else(String::new, |(session, key)| {
        format!("{session}-{}-{}-{}", key.host, key.repository, key.number)
    })
}

fn count_label(plain: &str, counted: &str, count: Option<u64>) -> String {
    match count {
        Some(count) => tr_s!(counted, count = count),
        None => tr_s!(plain),
    }
}

#[cfg(test)]
mod tests;
