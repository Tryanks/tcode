use crate::ui_prelude::*;
mod attached;
mod components;

pub(crate) use attached::Attached;

pub(crate) use components::force_terminate::{UNANSWERED, confirm_force_terminate};
pub(crate) mod model;

pub(crate) use components::goal_strip::{
    status_label as goal_status_label, usage_line as goal_usage_line,
};

pub(crate) use components::approval::{
    Decide, approval_answerable, approval_decisions, not_answerable,
};
pub(crate) use components::checkout::{CheckoutRowAt, checkout_row};
use components::steer_gesture::SteerGesture;
pub(crate) use components::user_input::{
    question_custom_box, question_option_row, question_send_tooltip,
};
use components::voice::Voice;
use model::*;
crate::tr_scope!("composer.");

use crate::motion::Instant;
use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::overlay::{ConfirmSpec, DialogButtons};
use crate::widgets::input::{
    BrowserPaste, Input, InputEvent, InputState, Paste, Textarea, TextareaState,
};
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use crate::widgets::spinner::Spinner;
use crate::widgets::whole::whole;
use agent::{
    ApprovalDecision, ApprovalKind, ApprovalOptionKind, ApprovalRequest, ModelSpec,
    OptionDescriptor, ProviderCommandKind, ProviderKind, TokenUsage, UserInputQuestion,
};
use gpui::{
    Anchor, ClipboardEntry, EventEmitter, ExternalPaths, Focusable as _, Hsla, Role, Subscription,
    Task, img, rgb,
};
use gpui_base::PopoverState;
use gpui_base::dock::AnyDrag;
use gpui_base::input::{Cut, IndentInline, MoveDown, MoveRight, MoveUp};

pub(crate) const CONTEXT: &str = "Composer";

crate::actions!(tcode_composer =>
    enum ComposerMenu {
        RemoveTerminalContext(u64),
        RemoveReviewComment(usize),
        QueueSteer(u64),
        QueueEdit(u64),
        QueueDrop(u64),
        ImageOpen(usize),
        ImageRemove(usize),
        FileRemove(usize),
    }
);
use gpui_base::ElementExt as _;
use tcode_core::mention::{AgentTarget, MentionRef};

use crate::attachments::attach_error_message;
use crate::composer_trigger::{ComposerTrigger, TriggerKind, detect_composer_trigger};
use crate::context_meter;
use crate::provider_card::profile_glyph;
use crate::settings::provider_label;
use crate::shortcut::format_secondary_shortcut;
use crate::store::{ComposerState, WorkspaceStore};
use crate::workspace_walk::filter_entries;
use tcode_core::attachments::{
    is_image_attachment, mime_from_path, text_with_file_paths, validate_attachment,
};
use tcode_core::fuzzy::fuzzy_score;
use tcode_core::provider_models::{FastLevel, FastMode};
use tcode_core::ui::WorkspaceMode;
use tcode_protocol::WorkspaceListing;

const FILE_MENU_ROW_CAP: usize = 50;
const THREAD_MENU_ROW_CAP: usize = 5;
const PROJECT_MENU_ROW_CAP: usize = 3;
const SEND_SIZE: f32 = 32.;
const OFFERED_QUOTE_OPACITY: f32 = 0.5;
const FIELD_TEXT_SIZE: f32 = 15.;
const FIELD_LINE_HEIGHT: f32 = 22.;
const OFFERED_QUOTE_MIN_WIDTH: f32 = 72.;
const BAR_ICON_SIZE: f32 = 30.;
const MODEL_PICKER_MIN_WIDTH: f32 = 28.;
const CONTROL_ROW_COMPACT_BELOW: f32 = 520.;

#[derive(Clone, PartialEq, Eq)]
enum PickerRail {
    Favorites,
    Collaborations,
    Profile(String),
    Acp(String),
}

pub enum ComposerEvent {
    Sent,
    SideQuestionAsked(u64),
    LatestSideQuestion,
    QuoteOpened(crate::markdown::QuoteOpened),
    QuoteKept,
}

struct QueuedRefill {
    session_id: String,
    id: u64,
    text: Option<String>,
    attachments: Vec<String>,
}

#[derive(PartialEq)]
struct OfferedQuote {
    source: tcode_core::quote::QuoteSource,
    text: String,
}

fn auto_grow_rows(compact: bool) -> (usize, usize) {
    if compact { (2, 5) } else { (1, 8) }
}

fn field_resting_height(compact: bool) -> Pixels {
    let (rows, _) = auto_grow_rows(compact);
    px(rows as f32 * FIELD_LINE_HEIGHT + 2. * crate::widgets::input::MULTI_LINE_PADDING_Y)
}

const DRAFT_SAVE_PAUSE: std::time::Duration = std::time::Duration::from_millis(400);

fn normalize_draft_text(text: &str) -> &str {
    if text.trim().is_empty() { "" } else { text }
}

#[derive(Default)]
struct DraftTextSync {
    last_host_text: Option<String>,
    in_flight: usize,
    pending_echoes: std::collections::VecDeque<String>,
}

fn draft_placeholder(compact: bool, lists_skills: bool) -> Cow<'static, str> {
    if compact {
        tr!("mobile.message")
    } else {
        t_if!(lists_skills, "placeholder", "placeholder_no_skills")
    }
}

pub struct Composer {
    compact: bool,
    column_shift: Pixels,
    card_bounds: Rc<Cell<gpui::Bounds<Pixels>>>,
    below_card: Rc<Cell<Pixels>>,
    workspace_store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    frame_state: Option<Rc<ComposerState>>,
    input: Entity<TextareaState>,
    input_focus: gpui::FocusHandle,
    draft_has_text: bool,
    field: Entity<ComposerField>,
    user_input_custom: Entity<TextareaState>,
    user_input_custom_glide: crate::motion::GlideState,
    user_input_custom_height: Rc<Cell<Pixels>>,
    input_destination: Option<ComposerDestination>,
    input_cache: std::collections::HashMap<ComposerDestination, Entity<TextareaState>>,
    draft_save: Option<Task<()>>,
    draft_sync: std::collections::HashMap<ComposerDestination, DraftTextSync>,
    input_subscription: Subscription,
    input_observation: Subscription,
    model_search: Entity<InputState>,
    picker_rail: Option<PickerRail>,
    approval_expanded: bool,
    ui_request_id: Option<String>,
    ui_question_index: usize,
    ui_selections: std::collections::HashMap<String, Vec<String>>,
    ui_dismissed_request_id: Option<String>,
    ui_expanded: bool,
    model_picker_token: u64,
    control_row_narrow: Rc<Cell<bool>>,
    motion: crate::motion::owned::Owned,
    scene: crate::motion::Epoch,
    active_trigger: Option<ComposerTrigger>,
    trigger_text_len: usize,
    menu_highlight: usize,
    menu_rows_seen: Rc<std::cell::RefCell<std::collections::HashMap<u64, MenuRow>>>,
    menu_dismissed: bool,
    menu_settled_shown: bool,
    workspace: Option<(PathBuf, Result<WorkspaceListing, String>)>,
    workspace_loading: bool,
    attached: Entity<Attached>,
    attached_observation: Subscription,
    quotes: std::collections::HashMap<String, String>,
    offered_quote: Option<OfferedQuote>,
    suggestion_answered: bool,
    queued_refill: Option<QueuedRefill>,
    queue_drag: Option<components::queue_strip::QueueDrag>,
    stop_wait: Option<(Instant, gpui::Task<()>)>,
    queue_scroll: gpui::ScrollHandle,
    steer_gesture: Option<SteerGesture>,
    voice: Voice,
    focus_handle: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    fn can_send(&self, cx: &App) -> bool {
        self.interactive(cx)
            && (self.draft_has_text
                || !self.attached.read(cx).is_empty()
                || self.dictating(cx)
                || self.recording_take(cx))
    }

    fn send_awaits_dictation(&self, cx: &App) -> bool {
        self.voice.pending_submit.is_some() || self.recording_on_its_way(cx)
    }

    fn selection_with_machines(&self, cx: &App) -> Option<String> {
        let selected = self.input.read(cx).selected_text().to_string();
        let written = crate::address::absolute_text(&selected, Some(&self.workspace_store), cx);
        (!selected.is_empty() && written != selected).then_some(written)
    }

    fn interactive(&self, cx: &App) -> bool {
        !self.subagent(cx)
            && !self.view_only(cx)
            && !matches!(self.workspace_store.read(cx).connection_state(),
            tcode_client::ConnectionState::Offline { reason } if reason.is_terminal())
            && self.moving_to(cx).is_none()
    }

    fn moving_to(&self, cx: &App) -> Option<String> {
        let session_id = self.session_id.as_deref()?;
        self.workspace_store
            .read(cx)
            .thread_project_move(session_id, cx)
            .map(|status| status.machine.clone())
    }

    pub(crate) fn view_only(&self, cx: &App) -> bool {
        self.workspace_store.read(cx).view_only()
    }

    fn subagent(&self, cx: &App) -> bool {
        self.workspace_store
            .read(cx)
            .native_subagent_readonly_for(self.session_id.as_deref(), cx)
    }

    fn composer_state(&self, cx: &App) -> Rc<ComposerState> {
        self.frame_state.clone().unwrap_or_else(|| {
            Rc::new(
                self.workspace_store
                    .read(cx)
                    .composer_state_for(self.session_id.as_deref(), cx),
            )
        })
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::window_seam::is_mobile(cx) {
            return;
        }
        if self.field_away(cx) {
            self.focus_handle.focus(window, cx);
        } else if self.interactive(cx) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        if self.field_away(cx) {
            self.focus_handle.is_focused(window)
        } else {
            self.input_focus.is_focused(window)
        }
    }

    fn field_away(&self, cx: &App) -> bool {
        self.subagent(cx) || self.recording_take(cx)
    }

    fn sync_keyboard(&self, field_away: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.input_focus.clone();
        let target = if field_away && field.is_focused(window) {
            self.focus_handle.clone()
        } else if !field_away
            && self.focus_handle.is_focused(window)
            && !crate::window_seam::is_mobile(cx)
        {
            field
        } else {
            return;
        };
        window.defer(cx, move |window, cx| target.focus(window, cx));
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        if self.session_id != session_id {
            self.scene.show(session_id.as_deref());
            self.session_id = session_id;
            self.forget_recording();
            self.attached = self.workspace_store.update(cx, |store, cx| {
                store.attached_for(self.session_id.as_deref(), cx)
            });
            self.attached_observation = cx.observe(&self.attached, |_, _, cx| cx.notify());
            cx.notify();
        }
    }

    pub(crate) fn share_scene(&mut self, scene: &crate::motion::Epoch) {
        scene.show(self.session_id.as_deref());
        self.scene = scene.clone();
        self.motion = crate::motion::owned::Owned::in_scene(scene);
    }

    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact == compact {
            return;
        }
        self.compact = compact;
        let (min_rows, max_rows) = auto_grow_rows(compact);
        self.input
            .update(cx, |input, cx| input.set_auto_grow(min_rows, max_rows, cx));
        self.user_input_custom
            .update(cx, |input, cx| input.set_auto_grow(1, max_rows, cx));
        self.voice.set_compact(compact, cx);
        cx.notify();
    }

    pub(crate) fn set_column_shift(&mut self, shift: Pixels) {
        self.column_shift = shift;
    }

    pub(crate) fn below_card(&self) -> Rc<Cell<Pixels>> {
        self.below_card.clone()
    }

    pub fn new(
        workspace_store: Entity<WorkspaceStore>,
        session_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_layout(workspace_store, session_id, false, window, cx)
    }

    pub fn new_with_layout(
        workspace_store: Entity<WorkspaceStore>,
        session_id: Option<String>,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (min_rows, max_rows) = auto_grow_rows(compact);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .autocorrect(true)
                .input_action(gpui::TextInputAction::Enter)
                .auto_grow(min_rows, max_rows)
                .submit_on_enter(true)
        });
        let model_search = cx.new(|cx| InputState::new(window, cx));
        let user_input_custom = cx.new(|cx| {
            TextareaState::new(window, cx)
                .input_action(gpui::TextInputAction::Enter)
                .auto_grow(1, max_rows)
                .submit_on_enter(true)
        });

        let input_subscription = cx.subscribe_in(&input, window, Self::on_input_event);
        let input_observation = cx.observe(&input, Self::on_input_notified);
        let input_focus = input.read(cx).focus_handle(cx);
        let draft_has_text = draft_has_text(&input, cx);
        let composer = cx.weak_entity();
        let field = cx.new(|_| ComposerField {
            composer,
            input: input.clone(),
            glide: Default::default(),
            placeholder: Default::default(),
            offered: false,
            disabled: false,
            base_dir: None,
        });
        let mut subscriptions = vec![
            cx.subscribe_in(
                &user_input_custom,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.submit_custom_user_input(input, window, cx);
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe(&model_search, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];

        let attached = workspace_store.update(cx, |store, cx| {
            store.attached_for(session_id.as_deref(), cx)
        });
        let attached_observation = cx.observe(&attached, |_, _, cx| cx.notify());

        let link = workspace_store.read(cx).host_link();
        let voice = Voice::new(link, compact, window, cx, &mut subscriptions);

        let scene = crate::motion::Epoch::default();
        scene.show(session_id.as_deref());
        Self {
            compact,
            column_shift: px(0.),
            card_bounds: Rc::default(),
            below_card: Rc::default(),
            session_id,
            workspace_store,
            frame_state: None,
            input,
            input_focus,
            draft_has_text,
            field,
            user_input_custom,
            user_input_custom_glide: Default::default(),
            user_input_custom_height: Rc::default(),
            input_destination: None,
            input_cache: Default::default(),
            draft_save: None,
            draft_sync: Default::default(),
            input_subscription,
            input_observation,
            model_search,
            picker_rail: None,
            approval_expanded: true,
            ui_request_id: None,
            ui_question_index: 0,
            ui_selections: std::collections::HashMap::new(),
            ui_dismissed_request_id: None,
            ui_expanded: false,
            model_picker_token: 0,
            control_row_narrow: Rc::default(),
            motion: crate::motion::owned::Owned::in_scene(&scene),
            scene,
            active_trigger: None,
            trigger_text_len: 0,
            menu_highlight: 0,
            menu_rows_seen: Rc::default(),
            menu_dismissed: false,
            menu_settled_shown: false,
            workspace: None,
            workspace_loading: false,
            attached,
            attached_observation,
            quotes: Default::default(),
            offered_quote: None,
            suggestion_answered: false,
            queued_refill: None,
            queue_drag: None,
            stop_wait: None,
            queue_scroll: gpui::ScrollHandle::new(),
            steer_gesture: None,
            voice,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn on_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter {
                shift: false,
                secondary,
            } => {
                if self.menu_visible(cx) {
                    self.accept_menu(self.menu_highlight, window, cx);
                } else {
                    self.submit(input, *secondary, window, cx);
                }
            }
            InputEvent::Change => {
                if let Some(refill) = &mut self.queued_refill
                    && Some(&refill.session_id) == self.session_id.as_ref()
                {
                    refill.text = None;
                }
                self.recompute_trigger(cx);
                self.draft_text_changed(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn draft_text_changed(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.input_destination.as_deref() else {
            self.draft_save = None;
            return;
        };
        let Some(held) = self
            .workspace_store
            .read(cx)
            .draft_text_for(Some(session_id), cx)
        else {
            self.draft_save = None;
            return;
        };
        let known_empty = self
            .draft_sync
            .get(session_id)
            .and_then(|sync| sync.pending_echoes.back())
            .map_or(held.is_empty(), String::is_empty);
        if known_empty == self.input.read(cx).value().trim().is_empty() {
            self.draft_save =
                Some(cx.spawn_after(DRAFT_SAVE_PAUSE, |this, cx| this.save_draft_text(cx)));
        } else {
            self.save_draft_text(cx);
        }
    }

    fn save_draft_text(&mut self, cx: &mut Context<Self>) {
        self.draft_save = None;
        let Some(session_id) = self.input_destination.clone() else {
            return;
        };
        if self.view_only(cx) {
            return;
        }
        let text = self.draft_text(cx);
        let normalized = normalize_draft_text(&text).to_owned();
        let entry = self.draft_sync.entry(session_id.clone()).or_default();
        entry.in_flight += 1;
        entry.pending_echoes.push_back(normalized);
        let request = self.workspace_store.update(cx, |store, cx| {
            store.set_draft_text(session_id.clone(), text, cx)
        });
        cx.spawn(async move |this, cx| {
            request.await;
            let _ = this.update(cx, |this, _| {
                if let Some(entry) = this.draft_sync.get_mut(&session_id) {
                    entry.in_flight = entry.in_flight.saturating_sub(1);
                }
            });
        })
        .detach();
    }

    fn sync_draft_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session_id) = self.input_destination.as_deref() else {
            return;
        };
        let held = self
            .workspace_store
            .read(cx)
            .draft_text_for(Some(session_id), cx)
            .map(str::to_owned);
        match held {
            Some(held) => {
                if self
                    .draft_sync
                    .get(session_id)
                    .is_some_and(|entry| entry.last_host_text.as_deref() == Some(held.as_str()))
                {
                    return;
                }
                if self.draft_input_busy(window, cx) {
                    return;
                }
                let session_id = session_id.to_owned();
                let entry = self.draft_sync.entry(session_id).or_default();
                if let Some(pos) = entry.pending_echoes.iter().position(|sent| sent == &held) {
                    entry.pending_echoes.drain(..=pos);
                    entry.last_host_text = Some(held);
                    return;
                }
                if entry.in_flight > 0 {
                    entry.last_host_text = Some(held);
                    return;
                }
                entry.pending_echoes.clear();
                entry.last_host_text = Some(held.clone());
                self.apply_host_draft_text(held, window, cx);
            }
            None => {
                let Some(entry) = self.draft_sync.remove(session_id) else {
                    return;
                };
                let Some(previous_held) = entry.last_host_text else {
                    return;
                };
                if previous_held.is_empty()
                    || entry.in_flight > 0
                    || self.draft_input_busy(window, cx)
                {
                    return;
                }
                let matches_draft = {
                    let value = self.draft_text(cx);
                    !value.is_empty() && normalize_draft_text(&value) == previous_held
                };
                if matches_draft {
                    self.apply_host_draft_text(String::new(), window, cx);
                }
            }
        }
    }

    fn draft_input_busy(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.draft_save.is_some() {
            return true;
        }
        if self.dictating(cx) {
            return true;
        }
        use gpui::EntityInputHandler as _;
        self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        })
    }

    fn apply_host_draft_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if normalize_draft_text(&self.draft_text(cx)) == normalize_draft_text(&text) {
            return;
        }
        let text = self.fold_quotes(&text);
        let end = text.len();
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_selected_range(end..end, cx);
        });
        self.draft_has_text = draft_has_text(&self.input, cx);
        self.active_trigger = None;
        self.menu_dismissed = false;
    }

    fn draft_text(&self, cx: &App) -> String {
        tcode_core::quote::unfold(&self.input.read(cx).value(), &self.quotes)
    }

    pub(crate) fn offer_quote(
        &mut self,
        quote: Option<(&tcode_core::quote::QuoteSource, &str)>,
        cx: &mut Context<Self>,
    ) {
        let value = self.input.read(cx).value();
        let offered = quote
            .filter(|(source, _)| {
                !tcode_core::quote::quotes(&value)
                    .iter()
                    .any(|quote| quote.source == **source)
            })
            .map(|(source, text)| OfferedQuote {
                source: source.clone(),
                text: text.to_owned(),
            });
        if self.offered_quote != offered {
            self.offered_quote = offered;
            cx.notify();
        }
    }

    fn keep_offered_quote(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offered) = self.offered_quote.take() else {
            return;
        };
        self.write_quote(at, &offered.source, &offered.text, window, cx);
        cx.emit(ComposerEvent::QuoteKept);
        cx.notify();
    }

    fn render_offered_quote(&self) -> Option<impl IntoElement + use<>> {
        let text = self.offered_quote.as_ref()?.text.clone();
        let input = self.input.clone();
        let chip = gpui::canvas(
            move |_, window, cx: &mut App| {
                let caret = input.read(cx).prepaint_caret_geometry()?;
                let (cursor, field) = (caret.cursor_bounds(), caret.input_bounds());
                if !field.contains(&cursor.center()) {
                    return None;
                }
                let room = field.right() - cursor.left();
                let label = (room >= px(OFFERED_QUOTE_MIN_WIDTH)).then_some(text.as_str());
                let chip = crate::quote_chip::offered(label, cx)
                    .h(caret.line_height())
                    .max_w(room)
                    .text_size(px(FIELD_TEXT_SIZE))
                    .opacity(OFFERED_QUOTE_OPACITY);
                let mut chip = div()
                    .dbg("offered-quote")
                    .bg(cx.theme().popover)
                    .rounded(crate::material::radius_chip(cx))
                    .child(chip)
                    .into_any_element();
                let space = gpui::size(
                    gpui::AvailableSpace::MaxContent,
                    gpui::AvailableSpace::Definite(caret.line_height()),
                );
                let width = chip.layout_as_root(space, window, cx).width;
                let top = cursor.center().y - caret.line_height() / 2.;
                chip.prepaint_at(
                    gpui::point(cursor.left().min(field.right() - width), top),
                    window,
                    cx,
                );
                Some(chip)
            },
            |_, chip, window, cx| {
                if let Some(mut chip) = chip {
                    chip.paint(window, cx);
                }
            },
        );
        Some(chip.absolute().size_0())
    }

    fn offered_suggestion(&self, state: &ComposerState, cx: &App) -> Option<gpui::SharedString> {
        let suggestion = state.prompt_suggestion.as_ref()?;
        (!self.suggestion_answered
            && !state.turn_running
            && state.pending_plan.is_none()
            && state.pending_user_input.is_none()
            && self.offered_quote.is_none()
            && self.interactive(cx)
            && self.input.read(cx).value().is_empty()
            && !self.dictating(cx)
            && !self.recording_take(cx))
        .then(|| suggestion.clone().into())
    }

    fn accept_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(suggestion) = self.offered_suggestion(&self.composer_state(cx), cx) else {
            return false;
        };
        self.set_input_text(suggestion.to_string(), window, cx);
        cx.notify();
        true
    }

    fn render_suggestion(&self, suggestion: gpui::SharedString, cx: &App) -> gpui::Div {
        use crate::widgets::input::{MULTI_LINE_PADDING_X, MULTI_LINE_PADDING_Y};
        let (rows, _) = auto_grow_rows(self.compact);
        div()
            .absolute()
            .top(px(MULTI_LINE_PADDING_Y))
            .left(px(MULTI_LINE_PADDING_X))
            .right(px(MULTI_LINE_PADDING_X))
            .text_size(px(FIELD_TEXT_SIZE))
            .line_height(px(FIELD_LINE_HEIGHT))
            .muted_fg(cx)
            .line_clamp(rows)
            .text_ellipsis()
            .child(suggestion)
    }

    fn render_accept_suggestion(&self, suggestion: &str, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("accept-suggestion")
            .motion(&self.button_motion())
            .dbg("accept-suggestion")
            .ghost_xs()
            .touch(self.compact)
            .tooltip(t!("accept_suggestion"))
            .aria_label(t!("accept_suggestion_named", message = suggestion))
            .map(|button| match self.compact {
                true => button.label(t!("accept_suggestion_short")),
                false => button.child(crate::widgets::kbd::Kbd::new(gpui::Keystroke {
                    modifiers: gpui::Modifiers::default(),
                    key: "tab".into(),
                    key_char: None,
                })),
            })
            .click(cx, |this, _, window, cx| {
                this.accept_suggestion(window, cx);
            });
        h_flex()
            .h(field_resting_height(false))
            .items_center()
            .child(button)
            .into_any_element()
    }

    fn write_quote(
        &mut self,
        at: usize,
        source: &tcode_core::quote::QuoteSource,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = self.fold_quotes(&tcode_core::quote::link(text, source));
        self.input.update(cx, |state, cx| {
            use gpui::EntityInputHandler as _;
            let value = state.value();
            let lead = match value[..at].chars().next_back() {
                Some(before) if !before.is_whitespace() => " ",
                _ => "",
            };
            let written = format!("{lead}{handle} ");
            let selection = state.selected_range();
            let utf16 = value[..at].encode_utf16().count();
            state.replace_text_in_range(Some(utf16..utf16), &written, window, cx);
            let moved = |end: usize| match end {
                end if end >= at => end + written.len(),
                end => end,
            };
            state.set_selected_range(moved(selection.start)..moved(selection.end), cx);
        });
    }

    fn fold_quotes(&mut self, text: &str) -> String {
        tcode_core::quote::fold(text, &mut self.quotes)
    }

    pub(crate) fn insert_quote(
        &mut self,
        source: &tcode_core::quote::QuoteSource,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.offered_quote = None;
        let at = self.input.read(cx).cursor();
        self.write_quote(at, source, text, window, cx);
        self.input.update(cx, |state, cx| state.focus(window, cx));
        self.recompute_trigger(cx);
    }

    fn quoted(&self, url: &str, written: &str) -> Option<String> {
        self.quotes.get(url).cloned().or_else(|| {
            tcode_core::quote::quotes(written)
                .into_iter()
                .next()
                .map(|quote| quote.text)
        })
    }

    fn open_quote(&mut self, url: &str, written: &str, after: usize, cx: &mut Context<Self>) {
        let Some(source) = tcode_core::quote::QuoteSource::parse(url) else {
            return;
        };
        let Some(text) = self.quoted(url, written) else {
            return;
        };
        self.input
            .update(cx, |state, cx| state.set_selected_range(after..after, cx));
        cx.emit(ComposerEvent::QuoteOpened(crate::markdown::QuoteOpened {
            source,
            text,
        }));
    }

    fn on_input_notified(&mut self, input: Entity<TextareaState>, cx: &mut Context<Self>) {
        sync_mention_tokens(&input, cx);
        let has_text = draft_has_text(&input, cx);
        if self.draft_has_text != has_text {
            self.draft_has_text = has_text;
            cx.notify();
        }
    }

    fn sync_text_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let destination = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .map(|status| status.session_id.clone());
        if self.input_destination == destination {
            return;
        }
        self.abort_dictation(cx);
        self.input.update(cx, |input, cx| {
            crate::widgets::input::commit_marked_text(input, window, cx);
        });
        if self.draft_save.is_some() {
            self.save_draft_text(cx);
        }
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        if let Some(outgoing) = self.input_destination.take() {
            self.input_cache.insert(outgoing, self.input.clone());
        }
        let (min_rows, max_rows) = auto_grow_rows(self.compact);
        self.input = destination
            .as_ref()
            .and_then(|key| self.input_cache.remove(key))
            .unwrap_or_else(|| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .autocorrect(true)
                        .input_action(gpui::TextInputAction::Enter)
                        .auto_grow(min_rows, max_rows)
                        .submit_on_enter(true)
                })
            });
        self.input_destination = destination;
        self.suggestion_answered = false;
        self.input_subscription = cx.subscribe_in(&self.input, window, Self::on_input_event);
        self.input_observation = cx.observe(&self.input, Self::on_input_notified);
        self.input_focus = self.input.read(cx).focus_handle(cx);
        self.draft_has_text = draft_has_text(&self.input, cx);
        self.input.update(cx, |state, cx| {
            state.set_auto_grow(min_rows, max_rows, cx);
            if focused {
                state.focus(window, cx);
            }
        });
        self.recompute_trigger(cx);
    }

    fn sync_native_rewind_prefill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = self.workspace_store.update(cx, |store, cx| {
            store.take_native_rewind_prefill_for(self.session_id.as_deref(), cx)
        });
        let Some(prefill) = prefill else {
            return;
        };
        self.attached.update(cx, |attached, cx| {
            attached.restore(prefill.attachments, cx);
        });
        let typed = self.input.read(cx).value().trim().to_owned();
        let text = if typed.is_empty() {
            prefill.text
        } else {
            format!("{}\n\n{typed}", prefill.text.trim_end())
        };
        self.set_input_text(text, window, cx);
    }

    fn sync_composer_append(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.workspace_store.update(cx, |store, cx| {
            store.take_composer_append_for(self.session_id.as_deref(), cx)
        }) else {
            return;
        };
        let typed = self.input.read(cx).value().trim_end().to_owned();
        let text = if typed.is_empty() {
            text
        } else {
            format!("{typed}\n\n{text}")
        };
        self.set_input_text(text, window, cx);
    }

    fn set_input_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.fold_quotes(&text);
        let cursor = text.len();
        self.input.update(cx, |state, cx| {
            state.replace_all(text, window, cx);
            state.set_selected_range(cursor..cursor, cx);
            if !crate::window_seam::is_mobile(cx) {
                state.focus(window, cx);
            }
        });
        self.recompute_trigger(cx);
    }

    fn on_menu(&mut self, action: &ComposerMenu, window: &mut Window, cx: &mut Context<Self>) {
        match action.clone() {
            ComposerMenu::RemoveTerminalContext(id) => {
                self.workspace_store.update(cx, |store, _cx| {
                    store.remove_terminal_context_for(
                        self.session_id.clone().unwrap_or_default(),
                        id,
                    )
                })
            }
            ComposerMenu::RemoveReviewComment(index) => {
                self.workspace_store.update(cx, |store, _cx| {
                    store.remove_review_comment_for(
                        self.session_id.clone().unwrap_or_default(),
                        index,
                    )
                })
            }
            ComposerMenu::QueueSteer(id) => self.workspace_store.update(cx, |store, _cx| {
                store.steer_queued_for(self.session_id.clone().unwrap_or_default(), id)
            }),
            ComposerMenu::QueueEdit(id) => self.drop_queued_and_refill(id, cx),
            ComposerMenu::QueueDrop(id) => self.workspace_store.update(cx, |store, _cx| {
                store.drop_queued_for(self.session_id.clone().unwrap_or_default(), id)
            }),
            ComposerMenu::ImageOpen(index) => {
                let attached = self.attached.clone();
                attached.update(cx, |attached, cx| {
                    attached.open_image_preview(index, window, cx)
                });
            }
            ComposerMenu::ImageRemove(index) => self
                .attached
                .update(cx, |attached, cx| attached.remove_image(index, cx)),
            ComposerMenu::FileRemove(index) => self
                .attached
                .update(cx, |attached, cx| attached.remove_file(index, cx)),
        }
    }

    fn drop_queued_and_refill(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.interactive(cx) {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let composer_state = self.composer_state(cx);
        let Some(message) = composer_state.queue.as_ref().and_then(|queue| {
            queue
                .messages
                .iter()
                .find(|message| message.id == id && message.editable)
        }) else {
            return;
        };
        self.queued_refill = Some(QueuedRefill {
            session_id: session_id.clone(),
            id,
            text: Some(message.text.clone()),
            attachments: message.attachments.clone(),
        });
        self.workspace_store
            .update(cx, |store, _cx| store.drop_queued_for(session_id, id));
        cx.notify();
    }

    fn sync_queued_refill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(refill) = &self.queued_refill else {
            return;
        };
        if self.session_id.as_ref() != Some(&refill.session_id) {
            return;
        }
        let Some(queue) = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .map(|status| &status.queued_messages)
        else {
            return;
        };
        if let Some(message) = queue.iter().find(|message| message.id == refill.id) {
            if !message.editable {
                self.queued_refill = None;
            }
            return;
        }
        let Some(refill) = self.queued_refill.take() else {
            return;
        };
        self.attached.update(cx, |attached, cx| {
            attached.restore(refill.attachments, cx);
        });
        let Some(text) = refill.text else {
            return;
        };
        let text = self.fold_quotes(&text);
        let selection = 0..text.len();
        self.input.update(cx, |state, cx| {
            state.replace_all(text, window, cx);
            state.set_selected_range(selection, cx);
            if !crate::window_seam::is_mobile(cx) {
                state.focus(window, cx);
            }
        });
        self.recompute_trigger(cx);
    }

    fn has_sendable_content(&self, cx: &App) -> bool {
        !self.input.read(cx).value().trim().is_empty()
            || !self.attached.read(cx).is_empty()
            || self
                .workspace_store
                .read(cx)
                .session_status_for(self.session_id.as_deref(), cx)
                .is_some_and(|status| !status.terminal_contexts.is_empty())
            || !self
                .workspace_store
                .read(cx)
                .review_comments_for(self.session_id.as_deref(), cx)
                .is_empty()
    }

    fn submit(
        &mut self,
        input: &Entity<TextareaState>,
        steer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.subagent(cx) || self.view_only(cx) || self.moving_to(cx).is_some() {
            return;
        }
        if self.submit_after_dictation(steer, cx) {
            return;
        }
        if self
            .pending_user_input(cx)
            .is_some_and(|pending| pending.delivery.is_blocking())
        {
            self.submit_custom_user_input(input, window, cx);
            return;
        }
        let text = tcode_core::quote::unfold(input.read(cx).value().trim(), &self.quotes);
        let composer_state = self.composer_state(cx);
        let compact_offered = compact_offered(&composer_state);
        let goal_offered = goal_offered(&composer_state);
        let side_questions_offered = side_questions_offered(&composer_state);
        let current_goal = composer_state.goal.clone();
        let terminal_contexts = composer_state.terminal_contexts.clone();
        if !self.has_sendable_content(cx) {
            return;
        }
        if !composer_state.has_active_session {
            window.notify_info(t!("no_session"), cx);
            return;
        }
        if self.attached.read(cx).unsettled() {
            window.notify_info(tr!("attach.wait_for_files"), cx);
            return;
        }
        if terminal_contexts.is_empty()
            && let Some(later) = parse_later(&text, crate::time::now_local(cx))
        {
            let (delay_secs, message) = match later {
                Ok(later) => later,
                Err(error) => {
                    let text = match error {
                        LaterError::SkippedTime { hour, minute } => {
                            t!("later_skipped_time", time = format!("{hour}:{minute:02}"))
                        }
                        _ => t!("later_usage"),
                    };
                    window.notify_error(text, cx);
                    return;
                }
            };
            let (attachment_paths, paths) = self.attached.read(cx).carried();
            input.update(cx, |state, cx| state.replace_all("", window, cx));
            let message = text_with_file_paths(&message, &paths);
            self.attached.update(cx, |attached, cx| attached.clear(cx));
            self.workspace_store.update(cx, |store, _cx| {
                store.schedule_turn_for(
                    self.session_id.clone().unwrap_or_default(),
                    message,
                    attachment_paths,
                    tcode_protocol::TurnDue::AfterSecs(delay_secs),
                );
            });
            cx.notify();
            return;
        }
        if terminal_contexts.is_empty()
            && let Some(command) =
                slash_command(&text, compact_offered, goal_offered, side_questions_offered)
        {
            if let SlashIntent::Goal(GoalIntent::Edit) = command {
                match current_goal {
                    Some(goal) => self.edit_goal(&goal.objective, window, cx),
                    None => window.notify_info(
                        t_if!(
                            goal_offered.is_some_and(|control| control.pause),
                            "goal_usage",
                            "goal_usage_no_pause"
                        ),
                        cx,
                    ),
                }
                return;
            }
            if let SlashIntent::SideQuestion(None) = command {
                let asked = self
                    .workspace_store
                    .read(cx)
                    .side_questions_for(self.session_id.as_deref());
                if asked.is_empty() {
                    window.notify_info(t!("btw_usage"), cx);
                    return;
                }
            }
            input.update(cx, |state, cx| state.replace_all("", window, cx));
            match command {
                SlashIntent::Model => {
                    self.model_picker_token = self.model_picker_token.wrapping_add(1);
                }
                SlashIntent::Compact => {
                    self.workspace_store.update(cx, |store, _cx| {
                        store.compact_context_for(self.session_id.clone().unwrap_or_default())
                    });
                }
                SlashIntent::SideQuestion(None) => cx.emit(ComposerEvent::LatestSideQuestion),
                SlashIntent::SideQuestion(Some(question)) => {
                    if let Some(session_id) = self.session_id.clone() {
                        let id = self.workspace_store.update(cx, |store, cx| {
                            store.ask_side_question(session_id, question, cx)
                        });
                        cx.emit(ComposerEvent::SideQuestionAsked(id));
                    }
                }
                SlashIntent::Goal(intent) => {
                    self.workspace_store.update(cx, |store, _cx| match intent {
                        GoalIntent::Set(objective) => store.set_goal_for(
                            self.session_id.clone().unwrap_or_default(),
                            Some(objective),
                            Some(agent::GoalStatus::Active),
                        ),
                        GoalIntent::Pause => store.set_goal_for(
                            self.session_id.clone().unwrap_or_default(),
                            None,
                            Some(agent::GoalStatus::Paused),
                        ),
                        GoalIntent::Resume => store.set_goal_for(
                            self.session_id.clone().unwrap_or_default(),
                            None,
                            Some(agent::GoalStatus::Active),
                        ),
                        GoalIntent::Clear => {
                            store.clear_goal_for(self.session_id.clone().unwrap_or_default())
                        }
                        GoalIntent::Edit => {}
                    })
                }
            }
            cx.notify();
            return;
        }
        if let Some(plan) = composer_state.pending_plan.clone()
            && !text.is_empty()
        {
            if self
                .workspace_store
                .read(cx)
                .approval_delivery_pending_for(self.session_id.as_deref(), &plan.id)
            {
                return;
            }
            input.update(cx, |state, cx| state.replace_all("", window, cx));
            let paths = self
                .attached
                .update(cx, |attached, cx| attached.take_file_paths(cx));
            let text = text_with_file_paths(&text, &paths);
            self.respond(plan.id, ApprovalDecision::Feedback(text), cx);
            cx.notify();
            return;
        }
        let (attachment_paths, paths) = self.attached.read(cx).carried();
        let sent_text = text_with_file_paths(&text, &paths);
        if let Some((from, to)) = self.composer_state(cx).relay_confirmation.clone() {
            let composer = cx.entity();
            let input = input.clone();
            window.confirm_dialog(
                cx,
                ConfirmSpec::new(
                    t!("relay_title"),
                    t!("relay_description", from = from, to = to),
                    t!("relay_confirm"),
                    move |window, cx| {
                        composer.update(cx, |composer, cx| {
                            composer.finish_submit(
                                &input,
                                sent_text.clone(),
                                attachment_paths.clone(),
                                false,
                                true,
                                window,
                                cx,
                            );
                        });
                        true
                    },
                )
                .cancel_text(t!("relay_cancel")),
            );
            return;
        }
        self.finish_submit(input, sent_text, attachment_paths, steer, false, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_submit(
        &mut self,
        input: &Entity<TextareaState>,
        sent_text: String,
        attachment_paths: Vec<PathBuf>,
        steer: bool,
        relay: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.abort_dictation(cx);
        self.suggestion_answered = true;
        input.update(cx, |state, cx| state.replace_all("", window, cx));
        self.attached.update(cx, |attached, cx| attached.clear(cx));
        self.workspace_store.update(cx, |store, _cx| {
            if relay {
                store.confirm_relay_and_send_for(
                    self.session_id.clone().unwrap_or_default(),
                    sent_text,
                    attachment_paths,
                );
            } else if steer {
                store.steer_for(
                    self.session_id.clone().unwrap_or_default(),
                    sent_text,
                    attachment_paths,
                );
            } else {
                store.send_turn_for(
                    self.session_id.clone().unwrap_or_default(),
                    sent_text,
                    attachment_paths,
                );
            }
        });
        cx.emit(ComposerEvent::Sent);
        cx.notify();
    }

    fn render_compact_primary_action(
        &self,
        turn_running: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = self.interactive(cx);
        let has_text = self.can_send(cx);
        let awaiting = self.send_awaits_dictation(cx);
        let composer_state = self.composer_state(cx);
        let stopping = (turn_running || composer_state.preparing_turn) && !has_text;
        let stop_pending = composer_state.stopping;
        let steerable = turn_running && has_text && composer_state.steering_supported;
        let armed = self.steer_gesture.as_ref().is_some_and(SteerGesture::armed);
        let mode = if composer_state.preparing_worktree {
            CompactAction::Preparing
        } else if stopping {
            CompactAction::Stop
        } else {
            CompactAction::Arrow
        };
        let touch = px(crate::material::TOUCH_TARGET);
        let buttons = self.button_motion();
        let button = self.motion.cross_fade(
            self.motion_key("compact-action"),
            mode,
            window,
            cx,
            move |mode, _, cx| {
                let (label, id): (_, &'static str) = match mode {
                    CompactAction::Preparing => {
                        return div()
                            .size(touch)
                            .center()
                            .child(Spinner::new().color(cx.theme().primary))
                            .into_any_element();
                    }
                    CompactAction::Stop => (t!("stop"), "stop-turn"),
                    CompactAction::Arrow if turn_running => (tr!("mobile.queue"), "steer-turn"),
                    CompactAction::Arrow => (t!("send"), "send-message"),
                };
                let stop = *mode == CompactAction::Stop;
                Button::new(id)
                    .motion(&buttons)
                    .dbg(id)
                    .with_size(touch)
                    .rounded(touch / 2.)
                    .aria_label(label)
                    .map(|button| {
                        if stop {
                            button
                                .danger()
                                .w(touch)
                                .disabled(!interactive || stop_pending)
                                .child(div().size(px(13.)).rounded(px(2.)).bg(cx.theme().danger))
                        } else {
                            button
                                .primary()
                                .disabled(!has_text)
                                .loading(awaiting)
                                .icon(IconName::ArrowUp)
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if stop {
                            this.stop(window, cx);
                            return;
                        }
                        let input = this.input.clone();
                        this.submit(&input, false, window, cx);
                    }))
                    .into_any_element()
            },
        );
        let button = kids!(div().relative().flex_none(), button, if mode != CompactAction::Preparing && (steerable || self.steer_gesture.is_some()) => self.render_steer_gesture(cx));
        let caption = self
            .motion
            .shown(
                self.motion_key("compact-action-caption"),
                (mode == CompactAction::Arrow && turn_running && has_text).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                let color = self.motion.transition(
                    self.motion_key("compact-action-caption-color"),
                    if armed {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    },
                    window,
                    cx,
                );
                let text = self.motion.cross_fade_part(
                    self.motion_key("compact-action-caption-text"),
                    armed,
                    window,
                    cx,
                    |armed, _, _| {
                        div()
                            .whitespace_nowrap()
                            .child(fade_text(tr!(if *armed {
                                "mobile.steer"
                            } else {
                                "mobile.queue"
                            })))
                            .into_any_element()
                    },
                );
                shown.fold(
                    div()
                        .flex()
                        .justify_center()
                        .pt(cx.theme().tokens.spacing.xxs)
                        .text_secondary(false, cx)
                        .text_color(color)
                        .child(text),
                )
            });
        kids!(v_flex().flex_none().items_center(), button, ..caption).into_any_element()
    }

    fn render_stop(&self, cx: &mut Context<Self>) -> Button {
        let size = px(SEND_SIZE);
        Button::new("stop-turn")
            .motion(&self.button_motion())
            .dbg("stop-turn")
            .danger()
            .with_size(size)
            .w(size)
            .rounded(size / 2.)
            .aria_label(t!("stop"))
            .disabled(!self.interactive(cx) || self.composer_state(cx).stopping)
            .child(div().size(px(11.)).rounded(px(2.)).bg(cx.theme().danger))
            .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let request = self.workspace_store.update(cx, |store, cx| {
            store.command(tcode_protocol::Command::Interrupt { session_id }, cx)
        });
        cx.spawn_in_then(
            window,
            request,
            move |this, answer, window, cx| match answer {
                Ok(tcode_protocol::CommandResponse::Unsent(messages)) => {
                    this.take_back_unsent(messages, window, cx)
                }
                Ok(_) => {}
                Err(error) => window.notify_error(error.message, cx),
            },
        );
    }

    fn take_back_unsent(
        &mut self,
        messages: Vec<tcode_protocol::UnsentMessage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use base64::Engine as _;
        let typed = self.input.read(cx).value().to_string();
        let text = std::iter::once(typed)
            .chain(messages.iter().map(|message| message.text.clone()))
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let text = self.fold_quotes(&text);
        self.input.update(cx, |state, cx| {
            state.replace_all(text, window, cx);
            if !crate::window_seam::is_mobile(cx) {
                state.focus(window, cx);
            }
        });
        for attachment in messages.into_iter().flat_map(|message| message.attachments) {
            if attachment.kind() != agent::AttachmentKind::Image
                && let Some(path) = &attachment.source_path
            {
                self.attached.update(cx, |attached, cx| {
                    attached.restore([path.clone()], cx);
                });
                continue;
            }
            let name = attachment
                .source_path
                .as_deref()
                .and_then(|path| std::path::Path::new(path).file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| attachment.media_type.clone());
            match base64::engine::general_purpose::STANDARD.decode(&attachment.data_base64) {
                Ok(bytes) => {
                    self.attached.update(cx, |attached, cx| {
                        attached.add_image(
                            name,
                            attachment.media_type,
                            components::images::PendingImageSource::Bytes(bytes),
                            components::images::Sizing::AsSent,
                            window,
                            cx,
                        )
                    });
                }
                Err(error) => {
                    window.notify_error(tr!("attach.read_failed", name = name, error = error), cx)
                }
            }
        }
        self.recompute_trigger(cx);
    }

    fn render_send_or_stop(
        &self,
        turn_running: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.compact {
            return self.render_compact_primary_action(turn_running, window, cx);
        }
        let composer_state = self.composer_state(cx);
        let has_text = self.can_send(cx);
        let awaiting = self.send_awaits_dictation(cx);
        let parts: &[DesktopAction] = if turn_running {
            if composer_state.steering_supported {
                &[
                    DesktopAction::Spinner,
                    DesktopAction::Steer,
                    DesktopAction::Stop,
                ]
            } else {
                &[DesktopAction::Spinner, DesktopAction::Stop]
            }
        } else if composer_state.preparing_turn {
            &[DesktopAction::Spinner, DesktopAction::Stop]
        } else if composer_state.preparing_worktree {
            &[DesktopAction::Spinner, DesktopAction::Preparing]
        } else {
            &[DesktopAction::Send]
        };
        let buttons = self.button_motion();
        let composer = cx.entity();
        let arrow = |id: &'static str, aria: &'static str, tip: Option<String>| {
            let composer = composer.clone();
            Button::new(id)
                .motion(&buttons)
                .dbg(id)
                .primary()
                .with_size(px(SEND_SIZE))
                .rounded(px(SEND_SIZE / 2.))
                .icon(IconName::ArrowUp)
                .aria_label(tr!(aria))
                .when_some(tip, |button, tip| button.tooltip(tip))
                .disabled(!has_text)
                .loading(awaiting)
                .on_click(update_win_cb!(composer => |this, window, cx| {
                    let input = this.input.clone();
                    this.submit(&input, false, window, cx);
                }))
                .into_any_element()
        };
        crate::motion::keyed::keyed_owned(
            &self.motion,
            self.motion_key("send-or-stop"),
            crate::motion::keyed::Fold::Across(px(0.)),
            parts
                .iter()
                .map(|part| (gpui::SharedString::from(part.key()), *part)),
            window,
            cx,
            |_, part, _, cx| {
                let part = match part {
                    DesktopAction::Spinner => {
                        Spinner::new().color(cx.theme().primary).into_any_element()
                    }
                    DesktopAction::Steer => arrow(
                        "steer-turn",
                        "composer.queue_message",
                        Some(ts!(
                            "queue_hint",
                            shortcut = format_secondary_shortcut("enter", cx)
                        )),
                    ),
                    DesktopAction::Stop => self.render_stop(cx).into_any_element(),
                    DesktopAction::Preparing => div()
                        .whitespace_nowrap()
                        .text_secondary(false, cx)
                        .child(fade_text(t!("preparing_worktree")))
                        .into_any_element(),
                    DesktopAction::Send => arrow("send-message", "composer.send", None),
                };
                h_flex()
                    .pl_2()
                    .items_center()
                    .child(part)
                    .into_any_element()
            },
        )
        .render(h_flex().items_center())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactAction {
    Preparing,
    Arrow,
    Stop,
}

#[derive(Clone, Copy)]
enum DesktopAction {
    Spinner,
    Steer,
    Stop,
    Preparing,
    Send,
}

impl DesktopAction {
    fn key(self) -> &'static str {
        match self {
            Self::Spinner => "spinner",
            Self::Steer => "steer",
            Self::Stop => "stop",
            Self::Preparing => "preparing",
            Self::Send => "send",
        }
    }
}

#[derive(Clone)]
enum ChipRow {
    Terminal(Vec<tcode_protocol::TerminalContextStatus>),
    Review(Vec<tcode_core::session::ReviewComment>),
}

impl Composer {
    fn motion_id(&self, part: impl std::fmt::Display) -> gpui::ElementId {
        gpui::ElementId::Name(self.motion_key(part))
    }

    fn motion_key(&self, part: impl std::fmt::Display) -> gpui::SharedString {
        format!("composer:{part}").into()
    }

    fn button_motion(&self) -> crate::motion::owned::Owned {
        self.motion.scope(self.motion_key("buttons"))
    }

    fn render_chip_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = self.workspace_store.read(cx);
        let composer_state = self.composer_state(cx);
        let terminal = &composer_state.terminal_contexts;
        let review = store.review_comments_for(self.session_id.as_deref(), cx);
        let mut rows = Vec::new();
        if !terminal.is_empty() {
            rows.push((
                gpui::SharedString::from("terminal"),
                ChipRow::Terminal(terminal.clone()),
            ));
        }
        if !review.is_empty() {
            rows.push((gpui::SharedString::from("review"), ChipRow::Review(review)));
        }
        let chip = |button: AnyElement| div().pr_1().pb_1().child(button).into_any_element();
        crate::motion::keyed::keyed_owned(
            &self.motion,
            self.motion_key("chip-rows"),
            crate::motion::keyed::Fold::Down,
            rows,
            window,
            cx,
            |key, row, window, cx| {
                let id = self.motion_key(format_args!("chips-{key}"));
                let chips = match row {
                    ChipRow::Terminal(contexts) => crate::motion::keyed::keyed_owned(
                        &self.motion,
                        id.clone(),
                        crate::motion::keyed::Fold::Across(px(0.)),
                        contexts
                            .iter()
                            .map(|context| (context.id.to_string().into(), context.clone())),
                        window,
                        cx,
                        |_, context, _, cx| chip(self.terminal_context_chip(context, cx)),
                    ),
                    ChipRow::Review(comments) => {
                        let mut seen = std::collections::HashMap::<String, usize>::new();
                        let items = comments.iter().enumerate().map(|(index, comment)| {
                            let key = format!(
                                "{}:{:?}:{}-{}:{}",
                                comment.file,
                                comment.side,
                                comment.line_start,
                                comment.line_end,
                                comment.text
                            );
                            let nth = seen.entry(key.clone()).or_default();
                            *nth += 1;
                            (format!("{key}#{nth}").into(), (index, comment.clone()))
                        });
                        crate::motion::keyed::keyed_owned(
                            &self.motion,
                            id.clone(),
                            crate::motion::keyed::Fold::Across(px(0.)),
                            items.collect::<Vec<_>>(),
                            window,
                            cx,
                            |key, (index, comment), _, cx| {
                                chip(self.review_comment_chip(key, *index, comment, cx))
                            },
                        )
                    }
                };
                chips.render(h_flex().w_full().flex_wrap().pb_0p5())
            },
        )
        .render(v_flex().w_full())
    }

    fn context_chip(
        &self,
        id: gpui::ElementId,
        label: String,
        text: String,
        remove_menu: ComposerMenu,
        on_remove: impl Fn(&mut WorkspaceStore, String) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new(id)
            .motion(&self.button_motion())
            .ghost_sm()
            .chip()
            .text_meta_mono(self.compact, cx)
            .label(label)
            .tooltip(text.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.workspace_store.update(cx, |store, _cx| {
                    on_remove(store, this.session_id.clone().unwrap_or_default())
                });
            }))
            .context_menu(move |menu, _, _| {
                menu.menu(tr_s!("chat.copy_text"), CopyText(text.clone()))
                    .separator()
                    .menu(ts!("remove_context"), remove_menu.clone())
            })
            .into_any_element()
    }

    fn terminal_context_chip(
        &self,
        context: &tcode_protocol::TerminalContextStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = context.id;
        let range = if context.line_start == context.line_end {
            format!("L{}", context.line_start)
        } else {
            format!("L{}-L{}", context.line_start, context.line_end)
        };
        self.context_chip(
            ("terminal-context-chip", id).into(),
            format!("{} · {}  ×", context.terminal_label, range),
            context.text.clone(),
            ComposerMenu::RemoveTerminalContext(id),
            move |store, session| store.remove_terminal_context_for(session, id),
            cx,
        )
    }

    fn review_comment_chip(
        &self,
        key: &gpui::SharedString,
        index: usize,
        comment: &tcode_core::session::ReviewComment,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let range = if comment.line_start == comment.line_end {
            format!("L{}", comment.line_start)
        } else {
            format!("L{}-L{}", comment.line_start, comment.line_end)
        };
        self.context_chip(
            gpui::ElementId::NamedChild(
                std::sync::Arc::new("review-comment-chip".into()),
                key.clone(),
            ),
            format!("{} {}  ×", comment.file, range),
            comment.text.clone(),
            ComposerMenu::RemoveReviewComment(index),
            move |store, session| store.remove_review_comment_for(session, index),
            cx,
        )
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame_state = Some(Rc::new(
            self.workspace_store
                .read(cx)
                .composer_state_for(self.session_id.as_deref(), cx),
        ));
        let composer = self.render_composer(window, cx);
        self.frame_state = None;
        composer
    }
}

impl Composer {
    fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_user_input_state(window, cx);
        self.sync_text_destination(window, cx);
        self.sync_draft_text(window, cx);
        self.sync_queued_refill(window, cx);
        if self
            .workspace_store
            .read(cx)
            .composer_text_waiting_for(self.session_id.as_deref(), cx)
        {
            self.sync_native_rewind_prefill(window, cx);
            self.sync_composer_append(window, cx);
        }
        let composer_state = self.composer_state(cx);
        let subagent = composer_state.conversation_read_only;
        self.sync_keyboard(subagent || self.recording_take(cx), window, cx);
        let turn_running = composer_state.turn_running;
        let view_only = self.view_only(cx);
        self.suggestion_answered &= composer_state.prompt_suggestion.is_some();
        let suggestion = self.offered_suggestion(&composer_state, cx);
        let control_row = self.render_control_row(subagent || view_only, turn_running, window, cx);

        let desired_placeholder = if view_only {
            tr!(
                "machines.access.composer",
                machine = self.workspace_store.read(cx).host_title()
            )
        } else if let Some(machine) = self.moving_to(cx) {
            let machine = crate::machines::machine_in_groups(
                std::slice::from_ref(&self.workspace_store),
                &machine,
                cx,
            )
            .name;
            tr!("machines.move.composer", machine = machine)
        } else if !self.interactive(cx) {
            tr!("mobile.offline_message")
        } else if composer_state.pending_plan.is_some() {
            t!("plan_feedback_placeholder")
        } else {
            draft_placeholder(
                self.compact,
                composer_state
                    .provider_commands
                    .iter()
                    .any(|command| command.kind == agent::ProviderCommandKind::Skill),
            )
        };

        let card = self.render_card(
            subagent,
            desired_placeholder,
            suggestion,
            control_row,
            window,
            cx,
        );
        let panels = self.render_panels(&composer_state, window, cx);
        let checkout = self.render_checkout_foot(&composer_state, subagent, window, cx);
        let drawer = self.render_settings_drawer(subagent || view_only, window, cx);

        let inset = px(if self.compact {
            crate::material::COMPACT_PAGE_INSET
        } else {
            crate::chat::CONTENT_MIN_PADDING
        });
        let card = card.on_prepaint(
            clone_move!(bounds = self.card_bounds => move |rect, _, _| bounds.set(rect)),
        );
        let extent = gpui::canvas(
            clone_move!(below_card = self.below_card, card = self.card_bounds => move |bounds, _, _| below_card.set(bounds.bottom() - card.get().bottom())),
            |_, _, _, _| {},
        )
        .fill_abs();
        kids!(
            v_flex()
                .id(self.scene.id("composer"))
                .relative()
                .min_h_0()
                .w_full()
                .items_center()
                .px(inset)
                .pr(inset + self.column_shift)
                .pb_2()
                .key_context(CONTEXT)
                .on_action(cx.listener(Self::on_menu)),
            kids!(
                v_flex()
                    .w_full()
                    .min_h_0()
                    .max_w(px(crate::chat::CONTENT_MAX_WIDTH)),
                div()
                    .id_dbg("composer-panels")
                    .min_h_0()
                    .mx(-PANEL_SHADOW_ROOM)
                    .px(PANEL_SHADOW_ROOM)
                    .overflow_y_scroll_area()
                    .children(panels),
                kids!(v_flex().w_full().flex_none(), card, ..drawer),
                ..checkout.map(|checkout| div().w_full().flex_none().child(checkout))
            ),
            extent,
            crate::scroll::still_surface()
        )
        .into_any_element()
    }

    fn render_control_row(
        &mut self,
        subagent: bool,
        turn_running: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let border = cx.theme().border;
        let divider = move || div().w_px().h(px(16.)).bg(border);

        let compact = self.compact || self.control_row_narrow.get();

        let control_row_base = h_flex().full_min().overflow_hidden().gap_1().items_center();

        let mic = self
            .motion
            .shown_if(self.motion_key("mic"), !subagent, window, cx)
            .map(|shown| shown.fold_across_gap(px(4.), self.render_mic_button(cx)));

        let attach_shown = !subagent
            && self.interactive(cx)
            && (cfg!(feature = "native-dialogs") || {
                let client = cx.global::<crate::remote::ClientAttachment>().host();
                client.supports_media_picker() || client.supports_file_picker()
            });
        let attach_menu = self.motion.shown(
            self.motion_key("attach-menu"),
            attach_shown.then_some(()),
            window,
            cx,
        );
        let leaving_chip = |id: &'static str, label: &gpui::SharedString, cx: &App| {
            Button::new(id)
                .motion(&self.button_motion())
                .ghost()
                .chip()
                .touch(self.compact)
                .label(label.clone())
                .muted_fg(cx)
                .into_any_element()
        };
        let mut model_picker = self.render_model_picker(cx);
        let model_label = model_picker.as_ref().map(|(label, _)| label.clone());
        let model_picker = self
            .motion
            .shown(self.motion_key("model-picker"), model_label, window, cx)
            .map(|shown| {
                let picker = match model_picker.take() {
                    Some((_, picker)) if !shown.leaving() => picker,
                    _ => leaving_chip("model-picker-leaving", &shown.value, cx),
                };
                shown.fold_across(div().min_w(px(MODEL_PICKER_MIN_WIDTH)).child(picker))
            });
        let mut traits_picker = self.render_traits_picker(cx);
        let leading = || h_flex().grow_clip().gap_1().items_center();
        let primary = self
            .motion
            .shown(
                self.motion_key("primary"),
                (!subagent).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                shown.fold_across(
                    h_flex()
                        .clip_min()
                        .justify_end()
                        .child(self.render_send_or_stop(turn_running, window, cx)),
                )
            });
        let mut reflow_scope = None;
        let control_row = if self.compact {
            let beside = |part: &'static str,
                          build: &mut dyn FnMut(&mut Context<Self>) -> AnyElement,
                          window: &mut Window,
                          cx: &mut Context<Self>| {
                self.motion
                    .shown(
                        self.motion_key(format_args!("control-row-{part}")),
                        subagent.then_some(()),
                        window,
                        cx,
                    )
                    .map(|shown| shown.fold_across_gap(px(4.), div().min_w_0().child(build(cx))))
            };
            let meter = beside("meter", &mut |cx| self.render_context_meter(cx), window, cx);
            let permission = beside(
                "permission",
                &mut |cx| self.render_permission_picker(cx),
                window,
                cx,
            );
            kids!(
                control_row_base,
                kids!(
                    leading(),
                    ..attach_menu.map(|shown| {
                        shown.fold_across_gap(
                            px(4.),
                            div().flex_none().child(self.render_attach_menu(cx)),
                        )
                    }),
                    ..model_picker,
                    ..self
                        .motion
                        .shown(
                            self.motion_key("control-row-traits"),
                            traits_picker.as_ref().map(|(label, _)| label.clone()),
                            window,
                            cx,
                        )
                        .map(|shown| {
                            let picker = match traits_picker.take() {
                                Some((_, picker)) if !shown.leaving() => picker,
                                _ => leaving_chip("traits-chip-leaving", &shown.value, cx),
                            };
                            shown.fold_across_gap(px(4.), picker)
                        }),
                    ..meter,
                    ..permission
                )
                .spacer(),
                ..mic,
                ..primary
            )
        } else {
            let folded = compact && !subagent;
            let reflow = self.motion.reflow_in(
                self.motion_key("control-row"),
                u64::from(folded),
                window,
                cx,
            );
            let gapped = |part: AnyElement| div().flex_none().pl_1().child(part);
            let fold = |part: &'static str,
                        shown: bool,
                        build: &mut dyn FnMut(&mut Context<Self>) -> AnyElement,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
                self.motion
                    .shown(
                        self.motion_key(format_args!("control-row-{part}")),
                        shown.then_some(()),
                        window,
                        cx,
                    )
                    .map(|shown| shown.fold_across(gapped(build(cx))))
            };
            let traits = self
                .motion
                .shown(
                    self.motion_key("control-row-traits"),
                    traits_picker
                        .as_ref()
                        .filter(|_| !folded)
                        .map(|(label, _)| label.clone()),
                    window,
                    cx,
                )
                .map(|shown| {
                    let picker = match traits_picker.take() {
                        Some((_, picker)) if !shown.leaving() => picker,
                        _ => leaving_chip("traits-chip-leaving", &shown.value, cx),
                    };
                    shown.fold_across(gapped(picker))
                });
            let divider = fold(
                "divider",
                !folded && !subagent,
                &mut |_| divider().into_any_element(),
                window,
                cx,
            );
            let permission = fold(
                "permission",
                !folded,
                &mut |cx| self.render_permission_picker(cx),
                window,
                cx,
            );
            let overflow = fold(
                "overflow",
                folded && self.has_overflow_controls(cx),
                &mut |cx| self.render_overflow_menu(cx),
                window,
                cx,
            );
            let meter = reflow.part("meter", gapped(self.render_context_meter(cx)));
            let (meter_inside, meter_end) = if folded {
                (None, Some(meter))
            } else {
                (Some(meter), None)
            };
            let row = kids!(
                control_row_base,
                kids!(
                    kids!(
                        h_flex().grow_clip().items_center(),
                        ..attach_menu.map(|shown| {
                            whole(shown.fold_across(
                                div().flex_none().pr_1().child(self.render_attach_menu(cx)),
                            ))
                        }),
                        ..model_picker.map(whole),
                        ..traits.map(whole),
                        ..divider.map(whole),
                        ..meter_inside.map(whole),
                        ..permission.map(whole),
                        ..overflow.map(whole)
                    )
                    .spacer(),
                    ..meter_end.map(whole)
                ),
                ..mic.map(|mic| reflow.part("mic", mic)),
                ..primary
            );
            reflow_scope = Some(reflow);
            row
        };

        let narrow_cell = self.control_row_narrow.clone();
        let composer = cx.entity_id();
        let control_row = control_row.on_prepaint(move |bounds, window, _| {
            let narrow = f32::from(bounds.size.width) < CONTROL_ROW_COMPACT_BELOW;
            if narrow_cell.replace(narrow) != narrow {
                window.on_next_frame(move |_, cx| cx.notify(composer));
            }
        });
        match reflow_scope {
            Some(reflow) => reflow.render(control_row),
            None => control_row.into_any_element(),
        }
    }

    fn render_card(
        &self,
        subagent: bool,
        desired_placeholder: Cow<'static, str>,
        suggestion: Option<gpui::SharedString>,
        control_row: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let composer = cx.entity();
        let view_only = self.view_only(cx);
        let chip_rows = self.render_chip_rows(window, cx);
        let input = self.input.clone();
        let draft_glide = self.motion.glide_state(self.motion_key("draft-glide"));
        let base_dir = self.workspace.as_ref().map(|(root, _)| root.clone());
        let offered = self.offered_quote.is_some() || suggestion.is_some();
        self.field.update(cx, |field, _| {
            field.input = input;
            field.glide = draft_glide;
            field.placeholder = desired_placeholder.into();
            field.offered = offered;
            field.disabled = subagent || view_only;
            field.base_dir = base_dir;
        });

        let recording = self.recording_take(cx);
        let composer_focused = !subagent && self.has_keyboard(window, cx);
        let lift = self.motion.transition(
            self.motion_key("lift"),
            if composer_focused { 1f32 } else { 0. },
            window,
            cx,
        );
        let frame = self.motion.transition(
            self.motion_key("card-frame"),
            if subagent { 0f32 } else { 1. },
            window,
            cx,
        );
        let draft = self
            .motion
            .shown(
                self.motion_key("draft"),
                (!subagent).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                let swap = self.motion.swap(
                    self.motion_key("field-or-take"),
                    usize::from(recording),
                    2,
                    window,
                    cx,
                );
                let mut layers = Vec::with_capacity(2);
                if swap.shows(0) {
                    let written = suggestion
                        .clone()
                        .map(|suggestion| self.render_suggestion(suggestion, cx));
                    let accept = self
                        .motion
                        .shown(
                            self.motion_key("accept-suggestion"),
                            suggestion.clone(),
                            window,
                            cx,
                        )
                        .map(|shown| {
                            let button = self.render_accept_suggestion(&shown.value, cx);
                            shown.fold_across_gap(px(8.), button)
                        });
                    layers.push((
                        0,
                        div()
                            .w_full()
                            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                                let at = this.input.read(cx).cursor();
                                cx.defer_in(window, move |this, window, cx| {
                                    this.keep_offered_quote(at, window, cx);
                                });
                            }))
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .child(self.field.clone())
                                            .children(written),
                                    )
                                    .children(accept),
                            )
                            .children(self.render_offered_quote())
                            .into_any_element(),
                    ));
                }
                if swap.shows(1) {
                    layers.push((1, self.render_take_row(cx)));
                }
                shown.fold(kids!(
                    v_flex().w_full().pb_1p5(),
                    chip_rows,
                    swap.render(layers),
                    self.render_image_strip(window, cx)
                ))
            });
        let radius = crate::material::radius_composer(self.compact);
        let (inset_y, inset_x) = if self.compact { (10., 12.) } else { (12., 14.) };
        let theme = cx.theme();
        let (top, hairline) = (theme.popover, theme.border);
        let bottom =
            top.blend(theme.by_mode(theme.foreground.opacity(0.025), gpui::black().opacity(0.04)));
        let highlight = theme.by_mode(gpui::white().opacity(0.9), gpui::white().opacity(0.06));
        let highlight = div().fill_abs().rounded(radius - px(1.)).shadow(vec![
            gpui::BoxShadow::new(px(0.), px(1.), highlight.opacity(frame)).inset(),
        ]);
        kids!(
            v_flex()
                .dbg(if subagent {
                    "composer-subagent"
                } else {
                    "composer-card"
                })
                .relative()
                .w_full()
                .px(px(inset_x))
                .py(px(inset_y * frame))
                .rounded(radius)
                .border_1()
                .border_color(hairline.opacity(frame))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(top.opacity(frame), 0.),
                    gpui::linear_color_stop(bottom.opacity(frame), 1.),
                ))
                .shadow(crate::material::composer_shadow(lift, cx))
                .map(|mut card| {
                    for shadow in card.style().box_shadow.iter_mut().flatten() {
                        shadow.color.a *= frame;
                    }
                    card
                })
                .when(
                    subagent || recording || self.focus_handle.is_focused(window),
                    |card| card.track_focus(&self.focus_handle),
                )
                .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                    if this.interactive(cx) && this.paste_clipboard_image(window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, _: &crate::widgets::input::Copy, _, cx| {
                    if let Some(text) = this.selection_with_machines(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, _: &Cut, window, cx| {
                    if this.interactive(cx)
                        && let Some(text) = this.selection_with_machines(cx)
                    {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        this.input
                            .update(cx, |input, cx| input.replace("", window, cx));
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, paste: &BrowserPaste, window, cx| {
                    if this.interactive(cx) && this.paste_images(&paste.0, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                    let key = ev.keystroke.key.as_str();
                    if this.handle_user_input_digit(ev, window, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    if key == "escape" && this.stop_dictation(cx) {
                        cx.stop_propagation();
                        return;
                    }
                    let steer = ev.keystroke.modifiers == gpui::Modifiers::secondary_key(cx);
                    if key == "enter"
                        && (steer || !ev.keystroke.modifiers.modified())
                        && this.focus_handle.is_focused(window)
                        && this.recording_take(cx)
                    {
                        let input = this.input.clone();
                        this.submit(&input, steer, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if key == "escape" && this.menu_visible(cx) {
                        this.menu_dismissed = true;
                        cx.notify();
                    }
                }))
                .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                    if this.accept_suggestion(window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveRight, window, cx| {
                    if this.accept_suggestion(window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                    if this.menu_visible(cx) {
                        this.menu_highlight = this.menu_highlight.saturating_sub(1);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                    if this.menu_visible(cx) {
                        let (rows, _, _) = this.menu_rows(cx);
                        this.menu_highlight =
                            (this.menu_highlight + 1).min(rows.len().saturating_sub(1));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .drag_over::<AnyDrag>(clone_move!(composer => move |style, item, window, cx| {
                    if let Some(thread) = crate::sidebar::thread_carried(item)
                        && composer.read(cx).thread_for_drop(thread, window, cx).is_some()
                    {
                        let accent = cx.theme().primary;
                        style.border_color(accent).bg(top.blend(accent.opacity(0.08)))
                    } else {
                        style
                    }
                }))
                .on_drop(
                    move |paths: &ExternalPaths, window: &mut Window, cx: &mut App| {
                        let paths: Vec<PathBuf> = paths.paths().to_vec();
                        composer.update(cx, |this, cx| {
                            if !this.interactive(cx) {
                                return;
                            }
                            this.attached
                                .update(cx, |attached, cx| attached.add_paths(paths, window, cx));
                        });
                    },
                ),
            highlight,
            ..draft,
            div().w_full().child(control_row)
        )
    }

    fn render_panels(
        &mut self,
        composer_state: &ComposerState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let approval = composer_state.pending_approval.clone();
        let approval_count = composer_state.pending_approval_count;
        let approval_asker = composer_state.pending_approval_asker.clone();
        let user_input = self
            .pending_user_input(cx)
            .map(|pending| (pending, composer_state.pending_user_input_asker.clone()));
        let mut panels = Vec::new();
        if let Some(shown) = self.motion.shown(
            self.motion_key("approval"),
            approval.map(|request| (request, approval_count, approval_asker)),
            window,
            cx,
        ) {
            let (request, count, asker) = &shown.value;
            let panel = self.render_approval_panel(request, *count, asker.clone(), window, cx);
            panels.push(column_fold(&shown, panel));
        }
        if let Some(shown) =
            self.motion
                .shown(self.motion_key("user-input"), user_input, window, cx)
        {
            let (pending, asker) = &shown.value;
            let panel = self.render_user_input_panel(pending, asker.clone(), window, cx);
            panels.push(column_fold(&shown, panel));
        }
        if let Some(shown) = self.motion.shown(
            self.motion_key("trigger-menu"),
            self.trigger_menu(cx),
            window,
            cx,
        ) {
            let panel = self.render_trigger_menu(&shown.value, cx);
            panels.push(column_fold(&shown, panel));
        } else {
            self.menu_rows_seen.borrow_mut().clear();
        }
        if let Some(shown) = self.motion.shown(
            self.motion_key("goal"),
            composer_state.goal.clone(),
            window,
            cx,
        ) {
            let panel = self.render_goal_strip(&shown.value, window, cx);
            panels.push(column_fold(&shown, panel));
        }
        panels.extend(self.render_force_terminate(window, cx));
        panels.extend(self.render_cut_off(window, cx));
        panels.extend(self.render_finished(window, cx));
        panels.extend(self.render_queue_strip(window, cx));
        panels
    }

    fn render_checkout_foot(
        &self,
        composer_state: &ComposerState,
        subagent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.motion
            .shown(
                self.motion_key("checkout"),
                composer_state
                    .checkout
                    .clone()
                    .filter(|_| !subagent && !self.compact),
                window,
                cx,
            )
            .map(|shown| {
                let row = checkout_row(
                    &self.workspace_store,
                    self.session_id.as_deref(),
                    &shown.value,
                    self.compact,
                    CheckoutRowAt::ComposerFoot,
                    cx,
                );
                shown.fold(
                    div()
                        .dbg("composer-checkout")
                        .w_full()
                        .pt_2()
                        .px_2()
                        .child(row),
                )
            })
    }

    fn render_settings_drawer(
        &self,
        subagent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.motion
            .shown(
                self.motion_key("settings-drawer"),
                (self.compact && !subagent).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                shown.fold(
                    h_flex()
                        .dbg("composer-settings-drawer")
                        .mx_2()
                        .px_1()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .rounded_b(px(12.))
                        .border_1()
                        .border_t_0()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().muted)
                        .child(self.render_permission_picker(cx))
                        .spacer()
                        .child(self.render_context_meter(cx)),
                )
            })
    }
}

fn draft_has_text(input: &Entity<TextareaState>, cx: &App) -> bool {
    !input.read(cx).value().trim().is_empty()
}

fn sync_mention_tokens(input: &Entity<TextareaState>, cx: &mut App) {
    input.update(cx, |state, cx| {
        let text = state.value();
        let selection = state.selected_range();
        let mut content = gpui_base::input::InputContent::new(text.clone());
        for quote in tcode_core::quote::quotes(&text) {
            let inside = |at: usize| quote.range.start < at && at < quote.range.end;
            if inside(selection.start) || inside(selection.end) {
                continue;
            }
            let token = gpui_base::input::InlineToken::new(
                quote.source.url(),
                text[quote.range.clone()].to_string(),
            )
            .with_label(tcode_core::quote::excerpt(&quote.text));
            if let Ok(next) = content.clone().with_token(quote.range.clone(), token) {
                content = next;
            }
        }
        for mention in tcode_core::mention::mentions(&text) {
            let inside = |at: usize| mention.range.start < at && at < mention.range.end;
            if inside(selection.start) || inside(selection.end) {
                continue;
            }
            let token = gpui_base::input::InlineToken::new(
                mention.target.url(),
                text[mention.range.clone()].to_string(),
            )
            .with_label(mention.label.clone());
            match content.clone().with_token(mention.range.clone(), token) {
                Ok(next) => content = next,
                Err(_) => continue,
            }
        }
        let _ = state.set_tokens(content, cx);
    });
}

struct ComposerField {
    composer: gpui::WeakEntity<Composer>,
    input: Entity<TextareaState>,
    glide: crate::motion::GlideState,
    placeholder: gpui::SharedString,
    offered: bool,
    disabled: bool,
    base_dir: Option<PathBuf>,
}

impl Render for ComposerField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft_key = crate::hash_key(&self.input.read(cx).value());
        let placeholder = match self.offered {
            true => Default::default(),
            false => self.placeholder.clone(),
        };
        crate::motion::SizeGlide::new(
            &self.glide,
            Textarea::new(&self.input)
                .placeholder(placeholder)
                .aria_label(self.placeholder.clone())
                .disabled(self.disabled)
                .appearance(false)
                .text_size(px(FIELD_TEXT_SIZE))
                .line_height(px(FIELD_LINE_HEIGHT))
                .on_token_click({
                    let composer = self.composer.clone();
                    move |click, _, cx| {
                        let (token, after) = (click.token(), click.range().end);
                        let _ = composer.update(cx, |composer, cx| {
                            composer.open_quote(token.id(), token.text(), after, cx)
                        });
                    }
                })
                .token({
                    let base_dir = self.base_dir.clone();
                    let composer = self.composer.clone();
                    move |token, _, cx| {
                        let id = token.token().id().as_ref();
                        if id.starts_with(tcode_core::quote::QUOTE_SCHEME) {
                            let quoted = composer.upgrade().and_then(|composer| {
                                composer.read(cx).quoted(id, token.token().text())
                            });
                            return crate::quote_chip::chip(
                                ("composer-quote", token.range().start),
                                quoted.as_deref().unwrap_or(token.token().label()),
                                token.is_selected(),
                                cx,
                            )
                            .dbg("composer-quote")
                            .h(token.line_height())
                            .into_any_element();
                        }
                        let target = MentionRef::parse(token.token().id()).unwrap_or_else(|| {
                            MentionRef::DecodedPath(token.token().id().to_string())
                        });
                        let conversation = composer
                            .upgrade()
                            .map(|composer| composer.read(cx).workspace_store.clone());
                        let chip = crate::mention_chip::chip(
                            ("composer-mention", token.range().start),
                            token.token().label().clone(),
                            &target,
                            conversation.as_ref(),
                            token.is_selected(),
                            cx,
                        )
                        .dbg("composer-mention")
                        .h(token.line_height())
                        .max_w(px(crate::mention_chip::MAX_WIDTH).min(token.available_width()));
                        crate::widgets::menu::DropdownMenu::dropdown_menu(
                            chip,
                            crate::mention_chip::menu(
                                target,
                                token.token().label().clone(),
                                base_dir.clone(),
                                conversation,
                            ),
                        )
                        .into_any_element()
                    }
                }),
        )
        .on_change(draft_key)
    }
}

const PANEL_SHADOW_ROOM: Pixels = px(4.);

fn column_fold<T>(shown: &crate::motion::Shown<T>, panel: impl IntoElement) -> AnyElement {
    shown.fold(div().w_full().pb_2().child(panel))
}

#[cfg(test)]
mod replica_tests;
