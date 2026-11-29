//! The floating composer card: input, control row (model picker + context +
//! permission/mode chips + send/stop), the below-card checkout/branch row, and
//! the pending-approval panel.

mod components;

pub(crate) use components::force_terminate::{UNANSWERED, confirm_force_terminate};
pub(crate) mod model;

pub(crate) use components::goal_strip::{
    status_label as goal_status_label, usage_line as goal_usage_line,
};

pub(crate) use components::approval::{
    Decide, approval_answerable, approval_decisions, not_answerable,
};
pub(crate) use components::checkout::{CheckoutRowAt, checkout_row};
use components::images::PendingImage;
use components::steer_gesture::SteerGesture;
#[cfg(feature = "voice")]
use components::voice::Voice;
use model::*;

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use std::path::PathBuf;

use crate::overlay::{DialogButtons, Notification, OverlayExt as _};
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::button::{Button, ButtonVariants as _};
use crate::widgets::input::{
    BrowserPaste, Input, InputEvent, InputState, Paste, Textarea, TextareaState,
};
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use crate::widgets::spinner::Spinner;
use crate::widgets::whole::whole;
use crate::{
    icon::{Icon, IconName},
    sizing::Sizable as _,
};
use agent::{
    ApprovalDecision, ApprovalKind, ApprovalOptionKind, ApprovalRequest, ModelSpec,
    OptionDescriptor, ProviderCommandKind, ProviderKind, TokenUsage, UserInputQuestion,
};
use gpui::{
    Anchor, AnyElement, App, AppContext as _, ClipboardEntry, Context, Entity, EventEmitter,
    ExternalPaths, Focusable as _, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
    div, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_base::PopoverState;
use gpui_base::input::{MoveDown, MoveUp};

/// How long a value drawn here takes to glide to a new one.
const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

/// How long what is drawn here only some of the time takes to come in or go.
const SHOW: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a row drawn here takes to fold in or out, or to move to a new place.
const ROWS: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a part drawn here takes to cross-fade to another of its states.
const CHANGE: std::time::Duration = std::time::Duration::from_millis(200);

pub(crate) const CONTEXT: &str = "Composer";

/// A context-menu action on the composer's chips, queue rows and pending
/// images, which the composer applies as their buttons do.
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = tcode_composer, no_json)]
enum ComposerMenu {
    RemoveTerminalContext(u64),
    RemoveReviewComment(usize),
    QueueSteer(u64),
    QueueEdit { id: u64, text: String },
    QueueDrop(u64),
    ImageOpen(usize),
    ImageRemove(usize),
    FileRemove(usize),
}
use crate::scroll::ScrollableElement as _;
use gpui_base::{ElementExt as _, h_flex, v_flex};

use crate::attachments::attach_error_message;
use crate::composer_trigger::{
    ComposerTrigger, TriggerKind, detect_composer_trigger, serialize_composer_file_link,
    serialize_composer_thread_link,
};
use crate::context_meter;
use crate::fuzzy::fuzzy_score;
use crate::provider_card::profile_glyph;
use crate::settings::provider_label;
use crate::shortcut::format_secondary_shortcut;
use crate::store::{ComposerState, WorkspaceStore};
use crate::workspace_walk::filter_entries;
use tcode_core::attachments::{
    is_image_attachment, mime_from_path, text_with_file_paths, validate_attachment,
};
use tcode_core::provider_models::{FastLevel, FastMode};
use tcode_core::ui::WorkspaceMode;
use tcode_protocol::WorkspaceListing;

/// Context-meter colors, shared with provider usage bars.
/// File mentions are potentially unbounded; command and skill feeds are not
/// capped and instead use the trigger menu's scrolling viewport.
const FILE_MENU_ROW_CAP: usize = 50;
/// Matching threads an `@` menu offers above the files.
const THREAD_MENU_ROW_CAP: usize = 5;

/// The desktop send and stop disc.
const SEND_SIZE: f32 = 32.;
/// The square of each of the control row's icon buttons on the desktop.
const BAR_ICON_SIZE: f32 = 30.;
/// The narrowest the model picker's name truncates to: a chip's height, so
/// the picker can still be opened.
const MODEL_PICKER_MIN_WIDTH: f32 = 28.;
/// Below this measured control-row width the row collapses its context /
/// permission / mode chips into a "⋯" overflow popover so nothing spills past
/// the card edge (diff panel open, or a small window).
const CONTROL_ROW_COMPACT_BELOW: f32 = 520.;

/// Which rail filter the model picker is showing.
#[derive(Clone, PartialEq, Eq)]
enum PickerRail {
    Favorites,
    /// The collaborations. Favorites lists the starred ones too, ahead of its models.
    Collaborations,
    /// One provider profile (by profile id) — a built-in (`"claude"`/`"codex"`)
    /// or a user-created third-party profile. Each profile is its own rail entry
    /// and lists only its own models.
    Profile(String),
    /// One installed ACP agent (by registry id), listing the models it
    /// offered a new session, or the agent itself until it has.
    Acp(String),
}

pub enum ComposerEvent {
    /// A message just went into the outbox for the thread: a new turn, one
    /// queued behind the running turn, or a steer.
    Sent,
}

/// How far the draft field may grow before it scrolls. A compact window has to
/// leave room for the keyboard, so it starts taller and stops sooner.
fn auto_grow_rows(compact: bool) -> (usize, usize) {
    if compact { (2, 5) } else { (1, 8) }
}

/// How long the typing pauses before the host is told a draft's text.
const DRAFT_SAVE_PAUSE: std::time::Duration = std::time::Duration::from_millis(400);

/// Host-side canonical draft text (matches `AppState::set_draft_text`).
fn normalize_draft_text(text: &str) -> &str {
    if text.trim().is_empty() { "" } else { text }
}

/// Host synchronization state for a draft thread's composer text.
#[derive(Default)]
struct DraftTextSync {
    /// Last draft text observed from the host.
    last_host_text: Option<String>,
    /// `SetDraftText` commands from this composer still awaiting a host reply.
    in_flight: usize,
    /// Normalized texts recently sent by this composer whose index echo may
    /// still arrive after the command ack.
    pending_echoes: std::collections::VecDeque<String>,
}

fn draft_placeholder(compact: bool) -> Cow<'static, str> {
    if compact {
        crate::tr!("mobile.message")
    } else {
        crate::tr!("composer.placeholder")
    }
}

pub struct Composer {
    compact: bool,
    /// How far right of the page inset the column keeps clear, for the
    /// chat's side rail ([`Self::set_column_shift`]).
    column_shift: Pixels,
    /// How far the card's bottom is above the composer's, as last laid out:
    /// what the column keeps under the card, and the inset under that.
    below_card: Rc<Cell<Pixels>>,
    workspace_store: Entity<WorkspaceStore>,
    /// The thread this composer writes to.
    session_id: Option<String>,
    /// The composer state of the render under way, if one is; see
    /// [`Self::composer_state`].
    frame_state: Option<Rc<ComposerState>>,
    input: Entity<TextareaState>,
    /// What the composer's render needs of `input`, kept here so that the
    /// render never reads it: its focus handle, and whether the draft has
    /// text. gpui-base's input notifies its whole state each time the caret
    /// blinks, which would draw again whatever read it.
    input_focus: gpui::FocusHandle,
    draft_has_text: bool,
    /// The view drawing `input`.
    field: Entity<ComposerField>,
    /// Dedicated free-form answer field shown inside an agent question card.
    /// Keeping it separate from the turn composer makes the pending question
    /// and the destination of typed text unambiguous.
    user_input_custom: Entity<TextareaState>,
    /// The typed answer's field as it glides to the height of its lines,
    /// and how tall its row was last drawn.
    user_input_custom_glide: crate::motion::GlideState,
    user_input_custom_height: Rc<Cell<Pixels>>,
    /// Unsent text is isolated by persisted thread or project New thread page.
    input_destination: Option<ComposerDestination>,
    input_cache: std::collections::HashMap<ComposerDestination, Entity<TextareaState>>,
    /// The draft's text changed and the host has yet to be told: it is, once
    /// the typing pauses or the composer turns to another thread.
    draft_save: Option<Task<()>>,
    /// Per-draft host synchronization state, kept across thread switches so
    /// cached draft inputs still pick up remote edits and in-flight saves stay
    /// protected.
    draft_sync: std::collections::HashMap<ComposerDestination, DraftTextSync>,
    input_subscription: Subscription,
    input_observation: Subscription,
    model_search: Entity<InputState>,
    /// `None` = follow the active session's provider (set on first open).
    picker_rail: Option<PickerRail>,
    /// Whether the approval panel's detail is expanded.
    approval_expanded: bool,
    /// The user-input request currently being answered (its id), plus the
    /// question index and per-question selected option labels. Reset when a new
    /// request arrives or it resolves.
    ui_request_id: Option<String>,
    ui_question_index: usize,
    ui_selections: std::collections::HashMap<String, Vec<String>>,
    /// A non-blocking request the user closed on this client; its panel stays
    /// hidden until a newer request replaces it. The agent keeps working and
    /// the question text remains in the transcript.
    ui_dismissed_request_id: Option<String>,
    /// Whether the question card shows its answer area. A blocking request
    /// opens it; a non-blocking one arrives closed so it never takes the
    /// composer's place.
    ui_expanded: bool,
    /// Bumped by `/model` so the model-picker popover re-opens (a fresh popover
    /// instance, keyed by this token, starts open).
    model_picker_token: u64,
    /// Whether the control row was last laid out narrower than its controls
    /// fit, which folds them into the "⋯" overflow menu. Only layout knows
    /// the width, so its prepaint callback writes it here.
    control_row_narrow: Rc<Cell<bool>>,
    /// The composer's motion, kept here so it carries on when the window
    /// draws the composer under another parent: the chat moves between the
    /// phone's thread page and a pane as the window turns compact or wide,
    /// and a zoom lifts its pane over the column. Kept for the thread it
    /// shows, its scene's, which its element-keyed motion is drawn under too.
    motion: crate::motion::owned::Owned,
    scene: crate::motion::Epoch,
    /// The inline trigger (`@`/`/`/`$`) active at the cursor, recomputed on every
    /// input change. Drives the trigger menu.
    active_trigger: Option<ComposerTrigger>,
    /// Highlighted row index within the open trigger menu (arrows + hover).
    menu_highlight: usize,
    /// Every row the open trigger menu has listed, by key, for a row a
    /// keystroke takes away to be drawn from as it folds.
    menu_rows_seen: Rc<std::cell::RefCell<std::collections::HashMap<u64, MenuRow>>>,
    /// The trigger identity the menu was last shown for; when it changes the
    /// highlight resets and any Escape-dismissal clears.
    menu_last_key: Option<String>,
    /// Set when Escape dismissed the menu (until the query changes).
    menu_dismissed: bool,
    /// Cached workspace listing for the active session cwd (for `@`-mentions),
    /// loaded lazily in the background the first time a mention trigger opens.
    /// The `@` menu's listing of a cwd, or why the host could not give it.
    workspace: Option<(PathBuf, Result<WorkspaceListing, String>)>,
    workspace_loading: bool,
    /// Pending image attachments for the active session, validated + persisted to
    /// disk. Cleared on send and whenever the active session changes.
    pending_images: Vec<PendingImage>,
    /// Attached non-image files, under the same rules.
    pending_files: Vec<components::files::PendingFile>,
    next_file_id: u64,
    /// The session id `pending_images` belongs to (reset the strip on switch).
    images_session: Option<String>,
    /// Invalidates image jobs when the owning session changes or a turn sends.
    image_load_generation: u64,
    /// Reserved strip slots for image jobs that have not completed yet.
    pending_image_loads: usize,
    /// The order the next added image takes ([`PendingImage::order`]).
    next_image_order: u64,
    queued_refill: Option<(String, u64, String)>,
    queue_drag: Option<components::queue_strip::QueueDrag>,
    /// Redraws the composer when an unanswered stop has waited long enough to
    /// offer the force terminate, keyed by when this client first saw it.
    stop_wait: Option<(Instant, gpui::Task<()>)>,
    queue_scroll: gpui::ScrollHandle,
    /// A touch on the compact Queue button that has not lifted yet.
    steer_gesture: Option<SteerGesture>,
    /// Mic button + live dictation session (see `components::voice`).
    #[cfg(feature = "voice")]
    voice: Voice,
    /// Where the keyboard rests in a subagent's thread, which has no field.
    focus_handle: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// Whether a send has something to send: the draft's text, or the
    /// words a dictation under way is still to write, which a send stops
    /// it for and goes out with once the recognizer's last result is in.
    fn can_send(&self, cx: &App) -> bool {
        #[cfg(feature = "voice")]
        let dictating = self.dictating(cx);
        #[cfg(not(feature = "voice"))]
        let dictating = false;
        self.interactive(cx) && (self.draft_has_text || dictating)
    }

    /// Whether a send waits for a dictation's last result before it goes.
    fn send_awaits_dictation(&self) -> bool {
        #[cfg(feature = "voice")]
        return self.voice.pending_submit.is_some();
        #[cfg(not(feature = "voice"))]
        false
    }

    fn interactive(&self, cx: &App) -> bool {
        !self.subagent(cx)
            && !self.view_only(cx)
            && !matches!(self.workspace_store.read(cx).connection_state(),
            tcode_client::ConnectionState::Offline { reason } if reason.is_terminal())
            && self.moving_to(cx).is_none()
    }

    /// The machine the thread's project is moving to, while it moves: the
    /// host takes no work in it until the move ends.
    fn moving_to(&self, cx: &App) -> Option<String> {
        let session_id = self.session_id.as_deref()?;
        self.workspace_store
            .read(cx)
            .thread_project_move(session_id, cx)
            .map(|status| status.machine.clone())
    }

    /// Whether the thread's machine lets this device only view it: nothing
    /// typed here can reach it.
    pub(crate) fn view_only(&self, cx: &App) -> bool {
        self.workspace_store.read(cx).view_only()
    }

    /// Whether the thread is a native subagent's, which only its lead
    /// writes to: the composer shows its settings, read-only, and no field.
    fn subagent(&self, cx: &App) -> bool {
        self.workspace_store
            .read(cx)
            .native_subagent_readonly_for(self.session_id.as_deref(), cx)
    }

    /// What the composer draws from the store for its thread. Within a
    /// render, the one state built for it: everything the composer draws
    /// reads it, many times over, and building it clones the thread's
    /// branches, commands, options and approvals.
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
        if self.subagent(cx) {
            self.focus_handle.focus(window, cx);
        } else if self.interactive(cx) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Whether the keyboard is in the composer: in the field of a
    /// conversation that takes text, which the card's hairline shows, or on
    /// a subagent's row.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        if self.subagent(cx) {
            self.focus_handle.is_focused(window)
        } else {
            self.input_focus.is_focused(window)
        }
    }

    /// The keyboard follows the composer's shape: out of the field a
    /// subagent's thread does not draw, which would leave it nowhere, and
    /// back into the field from the row when the thread takes text again.
    fn sync_keyboard(&self, subagent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.input_focus.clone();
        let target = if subagent && field.is_focused(window) {
            self.focus_handle.clone()
        } else if !subagent
            && self.focus_handle.is_focused(window)
            && !crate::window_seam::is_mobile(cx)
        {
            field
        } else {
            return;
        };
        window.defer(cx, move |window, cx| target.focus(window, cx));
    }

    /// Write to `session_id`'s thread, or none. What the composer holds for
    /// a thread follows on the next render. Another thread is a new scene:
    /// its controls are drawn at rest, rather than carrying on from where
    /// the composer last drew that thread's, and the composer's motion holds
    /// only the thread it shows.
    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        if self.session_id != session_id {
            self.scene.show(session_id.as_deref());
            self.session_id = session_id;
            cx.notify();
        }
    }

    /// Keep the composer's motion in `scene`, its host's: what the host
    /// shows is what the composer shows.
    pub(crate) fn share_scene(&mut self, scene: &crate::motion::Epoch) {
        scene.show(self.session_id.as_deref());
        self.scene = scene.clone();
        self.motion = crate::motion::owned::Owned::in_scene(scene);
    }

    /// Follow the window onto the other layout. Updated in place on purpose: a
    /// rebuilt composer would drop the draft, its selection and its pending
    /// attachments, and the user only resized a window.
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
        cx.notify();
    }

    /// Keep `shift` clear right of the page inset, so the column centres
    /// where the chat's rows do beside its side rail. Only the column's
    /// place changes: the width it is laid out at stays the same. Handed
    /// as the chat renders, before the composer is built in the same frame,
    /// so it does not notify: that would build the composer again on the
    /// next frame as well.
    pub(crate) fn set_column_shift(&mut self, shift: Pixels) {
        self.column_shift = shift;
    }

    /// How far its card's bottom is above the composer's bottom, as its
    /// layout put it this frame, or the last frame it was laid out in: read
    /// only once the composer is laid out and prepainted.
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
        // A typed answer grows as the draft does, from one line.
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
        let field = cx.new(|_| ComposerField {
            input: input.clone(),
            glide: Default::default(),
            placeholder: Default::default(),
            disabled: false,
        });
        let subscriptions = vec![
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

        #[cfg(feature = "voice")]
        let (voice, subscriptions) = {
            let mut subscriptions = subscriptions;
            let voice = Voice::new(window, cx, &mut subscriptions);
            (voice, subscriptions)
        };

        let scene = crate::motion::Epoch::default();
        scene.show(session_id.as_deref());
        Self {
            compact,
            column_shift: px(0.),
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
            menu_highlight: 0,
            menu_rows_seen: Rc::default(),
            menu_last_key: None,
            menu_dismissed: false,
            workspace: None,
            workspace_loading: false,
            pending_images: Vec::new(),
            pending_files: Vec::new(),
            next_file_id: 0,
            images_session: None,
            image_load_generation: 0,
            pending_image_loads: 0,
            next_image_order: 0,
            queued_refill: None,
            queue_drag: None,
            stop_wait: None,
            queue_scroll: gpui::ScrollHandle::new(),
            steer_gesture: None,
            #[cfg(feature = "voice")]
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
                self.queued_refill = None;
                self.recompute_trigger(cx);
                self.draft_text_changed(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// A draft's text is the host's to keep. Gaining its first character or
    /// losing its last decides whether the draft stays listed, so the host
    /// hears of that at once; of the rest, when the typing pauses.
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
            self.draft_save = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DRAFT_SAVE_PAUSE).await;
                let _ = this.update(cx, |this, cx| this.save_draft_text(cx));
            }));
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
        let text = self.input.read(cx).value().to_string();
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

    /// Keep the composer's field in step with the host's draft text: initial
    /// load, live edits or clears from another client (whether open or cached),
    /// and clearing once another client sends the draft.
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
                    let value = self.input.read(cx).value();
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
        #[cfg(feature = "voice")]
        if self.dictating(cx) {
            return true;
        }
        use gpui::EntityInputHandler as _;
        self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        })
    }

    fn apply_host_draft_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if normalize_draft_text(&self.input.read(cx).value()) == normalize_draft_text(&text) {
            return;
        }
        let end = text.len();
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_selected_range(end..end, cx);
        });
        self.draft_has_text = draft_has_text(&self.input, cx);
        self.active_trigger = None;
        self.menu_last_key = None;
        self.menu_dismissed = false;
    }

    /// The draft gaining its first character or losing its last, which
    /// enables or disables sending, draws the composer again; anything else
    /// the input notifies (its caret's blink) leaves it alone.
    fn on_input_notified(&mut self, input: Entity<TextareaState>, cx: &mut Context<Self>) {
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
        #[cfg(feature = "voice")]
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

    /// The prompt a rewind this client asked for gave back goes into the
    /// ordinary composer to edit or resend: first, with what the user had
    /// typed after it, never in its place; its images join the strip, its
    /// other files the chips.
    fn sync_native_rewind_prefill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = self.workspace_store.update(cx, |store, cx| {
            store.take_native_rewind_prefill_for(self.session_id.as_deref(), cx)
        });
        let Some(prefill) = prefill else {
            return;
        };
        self.sync_images_session(cx);
        for path in prefill.attachments {
            let path = PathBuf::from(path);
            if !is_image_attachment(&mime_from_path(&path)) {
                self.restore_file(path);
                continue;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let order = self.next_image_order();
            self.insert_pending_image(components::images::PendingImage {
                path,
                name,
                scaled: None,
                order,
            });
        }
        let typed = self.input.read(cx).value().trim().to_owned();
        let text = if typed.is_empty() {
            prefill.text
        } else {
            format!("{}\n\n{typed}", prefill.text.trim_end())
        };
        self.set_input_text(text, window, cx);
    }

    /// Text another surface put here goes after what the user typed, which it never replaces.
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

    /// Replace the composer text with `text`, caret at the end.
    /// Software-keyboard devices wait for an explicit tap to focus.
    fn set_input_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Remove a queued message and return its text to the composer for editing.
    /// Selecting the replacement lets the user discard it with one keystroke,
    /// while queued attachments are deliberately ignored.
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
            ComposerMenu::QueueEdit { id, text } => {
                self.drop_queued_and_refill(id, text, window, cx)
            }
            ComposerMenu::QueueDrop(id) => self.workspace_store.update(cx, |store, _cx| {
                store.drop_queued_for(self.session_id.clone().unwrap_or_default(), id)
            }),
            ComposerMenu::ImageOpen(index) => self.open_image_preview(index, window, cx),
            ComposerMenu::ImageRemove(index) => self.remove_image(index, cx),
            ComposerMenu::FileRemove(index) => self.remove_file(index, cx),
        }
    }

    fn drop_queued_and_refill(
        &mut self,
        id: u64,
        text: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx)
            || !self.composer_state(cx).queue.as_ref().is_some_and(|queue| {
                queue
                    .messages
                    .iter()
                    .any(|message| message.id == id && message.editable)
            })
        {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        self.queued_refill = Some((session_id, id, text));
        self.workspace_store.update(cx, |store, _cx| {
            store.drop_queued_for(self.session_id.clone().unwrap_or_default(), id)
        });
        cx.notify();
    }

    fn sync_queued_refill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session_id, id, _)) = &self.queued_refill else {
            return;
        };
        let store = self.workspace_store.read(cx);
        if self.session_id.clone().as_ref() != Some(session_id) {
            self.queued_refill = None;
            return;
        }
        let Some(queue) = store
            .session_status_for(self.session_id.as_deref(), cx)
            .map(|status| &status.queued_messages)
        else {
            return;
        };
        if let Some(message) = queue.iter().find(|message| message.id == *id) {
            if !message.editable {
                self.queued_refill = None;
            }
            return;
        }
        let (_, _, text) = self.queued_refill.take().unwrap();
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
            || !self.pending_images.is_empty()
            || !self.pending_files.is_empty()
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

    /// Send the composer's contents. `steer` is set by the ⌘/Ctrl+Enter gesture:
    /// inject into the running turn rather than queue behind it. It is a no-op
    /// when no turn is running (steering just sends), and degrades to
    /// queueing (with a notice) on providers that cannot steer.
    fn submit(
        &mut self,
        input: &Entity<TextareaState>,
        steer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The host takes no work from a device that may only view, nor in a thread
        // whose project is moving.
        if self.subagent(cx) || self.view_only(cx) || self.moving_to(cx).is_some() {
            return;
        }
        #[cfg(feature = "voice")]
        if self.submit_after_dictation(steer, cx) {
            return;
        }
        // A blocking question uses this text as the current custom answer,
        // advancing through the same path as an option click. A non-blocking
        // one leaves the composer to ordinary sends and steers.
        if self
            .pending_user_input(cx)
            .is_some_and(|pending| pending.delivery.is_blocking())
        {
            self.submit_custom_user_input(input, window, cx);
            return;
        }
        let text = input.read(cx).value().trim().to_string();
        let composer_state = self.composer_state(cx);
        let compact_offered = compact_offered(&composer_state);
        let goal_offered = goal_offered(&composer_state);
        let current_goal = composer_state.goal.clone();
        let terminal_contexts = composer_state.terminal_contexts.clone();
        if !self.has_sendable_content(cx) {
            return;
        }
        if !composer_state.has_active_session {
            window.push_notification(Notification::info(crate::tr!("composer.no_session")), cx);
            return;
        }
        if self.files_unsettled() {
            window.push_notification(Notification::info(crate::tr!("attach.wait_for_files")), cx);
            return;
        }
        if terminal_contexts.is_empty()
            && let Some(later) = parse_later(&text, crate::time::now_local(cx))
        {
            let (delay_secs, message) = match later {
                Ok(later) => later,
                Err(error) => {
                    let text = match error {
                        LaterError::SkippedTime { hour, minute } => crate::tr!(
                            "composer.later_skipped_time",
                            time = format!("{hour}:{minute:02}")
                        ),
                        _ => crate::tr!("composer.later_usage"),
                    };
                    window.push_notification(Notification::error(text), cx);
                    return;
                }
            };
            let (whole, paths) = self.carried_files();
            let attachment_paths = self
                .pending_images
                .iter()
                .map(|image| image.path.clone())
                .chain(whole)
                .collect();
            input.update(cx, |state, cx| state.replace_all("", window, cx));
            let message = text_with_file_paths(&message, &paths);
            self.pending_images.clear();
            self.pending_files.clear();
            self.image_load_generation = self.image_load_generation.wrapping_add(1);
            self.pending_image_loads = 0;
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
        // Local mode and picker commands are consumed without sending a turn.
        if terminal_contexts.is_empty()
            && let Some(command) = slash_command(&text, compact_offered, goal_offered)
        {
            if let SlashIntent::Goal(GoalIntent::Edit) = command {
                match current_goal {
                    Some(goal) => self.edit_goal(&goal.objective, window, cx),
                    None => window.push_notification(
                        Notification::info(crate::tr!("composer.goal_usage")),
                        cx,
                    ),
                }
                return;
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
        // While the agent waits on its plan, words sent from here answer it:
        // the agent keeps planning from them.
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
            let text = text_with_file_paths(&text, &self.file_paths());
            self.pending_files.clear();
            self.respond(plan.id, ApprovalDecision::Feedback(text), cx);
            cx.notify();
            return;
        }
        let (whole, paths) = self.carried_files();
        let sent_text = text_with_file_paths(&text, &paths);
        let attachment_paths = self
            .pending_images
            .iter()
            .map(|image| image.path.clone())
            .chain(whole)
            .collect::<Vec<_>>();
        if let Some((from, to)) = self.composer_state(cx).relay_confirmation.clone() {
            let composer = cx.entity();
            let input = input.clone();
            window.open_alert_dialog(cx, move |alert, _, _| {
                let composer = composer.clone();
                let input = input.clone();
                let sent_text = sent_text.clone();
                let attachment_paths = attachment_paths.clone();
                alert
                    .title(crate::tr!("composer.relay_title"))
                    .description(crate::tr!(
                        "composer.relay_description",
                        from = from,
                        to = to
                    ))
                    .button_props(
                        DialogButtons::default()
                            .ok_text(crate::tr!("composer.relay_confirm"))
                            .cancel_text(crate::tr!("composer.relay_cancel"))
                            .show_cancel(true),
                    )
                    .on_ok(move |_, window, cx| {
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
                    })
            });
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
        #[cfg(feature = "voice")]
        self.abort_dictation(cx);
        input.update(cx, |state, cx| state.replace_all("", window, cx));
        self.pending_images.clear();
        self.pending_files.clear();
        self.image_load_generation = self.image_load_generation.wrapping_add(1);
        self.pending_image_loads = 0;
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

    /// Compact control that switches between Send, Queue and Stop: one
    /// cross-fades into the next, and the caption naming what a press does
    /// folds in under it while a turn runs and there is text.
    fn render_compact_primary_action(
        &self,
        turn_running: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = self.interactive(cx);
        let has_text = self.can_send(cx);
        let awaiting = self.send_awaits_dictation();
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
            CHANGE,
            window,
            cx,
            move |mode, _, cx| {
                let (label, id): (_, &'static str) = match mode {
                    CompactAction::Preparing => {
                        return div()
                            .size(touch)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Spinner::new().color(cx.theme().primary))
                            .into_any_element();
                    }
                    CompactAction::Stop => (crate::tr!("composer.stop"), "stop-turn"),
                    CompactAction::Arrow if turn_running => {
                        (crate::tr!("mobile.queue"), "steer-turn")
                    }
                    CompactAction::Arrow => (crate::tr!("composer.send"), "send-message"),
                };
                let stop = *mode == CompactAction::Stop;
                Button::new(id)
                    .motion(&buttons)
                    .debug_selector(move || id.into())
                    .with_size(touch)
                    .rounded(touch / 2.)
                    .aria_label(label)
                    .map(|button| {
                        if stop {
                            // A filled stop square; the icon set's square is an
                            // outline. A child is not an icon, so the button's
                            // width is set too.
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
        let button = div().relative().flex_none().child(button).when(
            mode != CompactAction::Preparing && (steerable || self.steer_gesture.is_some()),
            |el| el.child(self.render_steer_gesture(cx)),
        );
        let caption = self
            .motion
            .shown(
                self.motion_key("compact-action-caption"),
                (mode == CompactAction::Arrow && turn_running && has_text).then_some(()),
                SHOW,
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
                    GLIDE,
                    window,
                    cx,
                );
                let text = self.motion.cross_fade_part(
                    self.motion_key("compact-action-caption-text"),
                    armed,
                    CHANGE,
                    window,
                    cx,
                    |armed, _, _| {
                        div()
                            .whitespace_nowrap()
                            .child(crate::widgets::fade_text(crate::tr!(if *armed {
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
        v_flex()
            .flex_none()
            .items_center()
            .child(button)
            .children(caption)
            .into_any_element()
    }

    fn render_stop(&self, cx: &mut Context<Self>) -> Button {
        let size = px(SEND_SIZE);
        // A filled stop square; the icon set's square is an outline. A child is
        // not an icon, so the button's width is set too.
        Button::new("stop-turn")
            .motion(&self.button_motion())
            .debug_selector(|| "stop-turn".into())
            .danger()
            .with_size(size)
            .w(size)
            .rounded(size / 2.)
            .aria_label(crate::tr!("composer.stop"))
            .disabled(!self.interactive(cx) || self.composer_state(cx).stopping)
            .child(div().size(px(11.)).rounded(px(2.)).bg(cx.theme().danger))
            .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
    }

    /// Stop the thread's turn. A message the provider had not been given yet
    /// comes back from the host, and is put back here to send again.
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
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(tcode_protocol::CommandResponse::Unsent(messages)) => {
                    this.take_back_unsent(messages, window, cx)
                }
                Ok(_) => {}
                Err(error) => window.push_notification(Notification::error(error.message), cx),
            });
        })
        .detach();
    }

    /// Put messages Stop took back before delivery into the composer: their
    /// text after what is typed, their images in the strip, their other
    /// files as chips.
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
                self.restore_file(PathBuf::from(path));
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
                    self.add_image_bytes(name, attachment.media_type, bytes, window, cx);
                }
                Err(error) => window.push_notification(
                    Notification::error(crate::tr!(
                        "attach.read_failed",
                        name = name,
                        error = error.to_string()
                    )),
                    cx,
                ),
            }
        }
        self.recompute_trigger(cx);
    }

    /// The desktop send control. A running turn widens it into a spinner,
    /// Steer (for providers that steer) and Stop, worktree preparation into
    /// a spinner and its caption: each part folds in or away along the row
    /// and the parts that stay move over, so the chips beside it give way
    /// rather than jump.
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
        let awaiting = self.send_awaits_dictation();
        let parts: &[DesktopAction] = if turn_running {
            // Providers with native mid-turn steering keep a send button
            // active beside Stop while a turn runs.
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
            // The provider the next turn waits on can be stopped before it
            // runs one.
            &[DesktopAction::Spinner, DesktopAction::Stop]
        } else if composer_state.preparing_worktree {
            // First-send worktree preparation holds the send control.
            &[DesktopAction::Spinner, DesktopAction::Preparing]
        } else {
            &[DesktopAction::Send]
        };
        crate::motion::keyed::keyed_owned(
            &self.motion,
            self.motion_key("send-or-stop"),
            crate::motion::keyed::Fold::Across(px(0.)),
            parts
                .iter()
                .map(|part| (gpui::SharedString::from(part.key()), *part)),
            ROWS,
            window,
            cx,
            |_, part, _, cx| {
                let part = match part {
                    DesktopAction::Spinner => {
                        Spinner::new().color(cx.theme().primary).into_any_element()
                    }
                    DesktopAction::Steer => {
                        let queue_hint = crate::tr!(
                            "composer.queue_hint",
                            shortcut = format_secondary_shortcut("enter", cx)
                        )
                        .into_owned();
                        Button::new("steer-turn")
                            .motion(&self.button_motion())
                            .debug_selector(|| "steer-turn".into())
                            .primary()
                            .with_size(px(SEND_SIZE))
                            .rounded(px(SEND_SIZE / 2.))
                            .icon(IconName::ArrowUp)
                            .aria_label(crate::tr!("composer.steer_tooltip"))
                            .tooltip(queue_hint)
                            .disabled(!has_text)
                            .loading(awaiting)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let input = this.input.clone();
                                this.submit(&input, false, window, cx);
                            }))
                            .into_any_element()
                    }
                    DesktopAction::Stop => self.render_stop(cx).into_any_element(),
                    DesktopAction::Preparing => div()
                        .whitespace_nowrap()
                        .text_secondary(false, cx)
                        .child(crate::widgets::fade_text(crate::tr!(
                            "composer.preparing_worktree"
                        )))
                        .into_any_element(),
                    DesktopAction::Send => Button::new("send-message")
                        .motion(&self.button_motion())
                        .debug_selector(|| "send-message".into())
                        .primary()
                        .with_size(px(SEND_SIZE))
                        .rounded(px(SEND_SIZE / 2.))
                        .icon(IconName::ArrowUp)
                        .aria_label(crate::tr!("composer.send"))
                        .disabled(!has_text)
                        .loading(awaiting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let input = this.input.clone();
                            this.submit(&input, false, window, cx);
                        }))
                        .into_any_element(),
                };
                // Each part carries the gap before it, so the gap goes with it.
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

/// What the compact send control shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactAction {
    Preparing,
    /// Send, or Queue while a turn runs.
    Arrow,
    Stop,
}

/// One part of the desktop send control.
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

/// One row of the card's chips: what the draft carries besides its text.
#[derive(Clone)]
enum ChipRow {
    Terminal(Vec<tcode_protocol::TerminalContextStatus>),
    Review(Vec<tcode_core::session::ReviewComment>),
}

impl Composer {
    /// The id of a part's motion.
    fn motion_id(&self, part: impl std::fmt::Display) -> gpui::ElementId {
        gpui::ElementId::Name(self.motion_key(part))
    }

    /// [`Self::motion_id`] as a key of the composer's own motion.
    fn motion_key(&self, part: impl std::fmt::Display) -> gpui::SharedString {
        format!("composer:{part}").into()
    }

    /// The motion of the composer's buttons ([`Button::motion`]).
    fn button_motion(&self) -> crate::motion::owned::Owned {
        self.motion.scope(self.motion_key("buttons"))
    }

    /// The chip rows above the field: terminal contexts and review comments.
    /// A chip that goes narrows away and the ones after it move over; a row
    /// folds in with its first chip and away with its last. Each chip carries
    /// the gap after and under it, and each row the space under it, so a gap
    /// goes with what it separates.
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
            ROWS,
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
                        ROWS,
                        window,
                        cx,
                        |_, context, _, cx| chip(self.terminal_context_chip(context, cx)),
                    ),
                    ChipRow::Review(comments) => {
                        // The same comment twice is two chips, told apart by
                        // how many came before.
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
                            ROWS,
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
        let text = context.text.clone();
        Button::new(("terminal-context-chip", id))
            .motion(&self.button_motion())
            .ghost()
            .small()
            .chip()
            .text_meta_mono(self.compact, cx)
            .label(format!("{} · {}  ×", context.terminal_label, range))
            .tooltip(context.text.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.workspace_store.update(cx, |store, _cx| {
                    store.remove_terminal_context_for(
                        this.session_id.clone().unwrap_or_default(),
                        id,
                    )
                });
            }))
            .context_menu(move |menu, _, _| {
                menu.menu(
                    crate::tr!("chat.copy_text").into_owned(),
                    Box::new(CopyText(text.clone())),
                )
                .separator()
                .menu(
                    crate::tr!("composer.remove_context").into_owned(),
                    Box::new(ComposerMenu::RemoveTerminalContext(id)),
                )
            })
            .into_any_element()
    }

    /// The chip for the review comment at `index`; `key` names it for as
    /// long as it is drafted, wherever it moves in the list.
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
        let text = comment.text.clone();
        Button::new(gpui::ElementId::NamedChild(
            std::sync::Arc::new("review-comment-chip".into()),
            key.clone(),
        ))
        .motion(&self.button_motion())
        .ghost()
        .small()
        .chip()
        .text_meta_mono(self.compact, cx)
        .label(format!("{} {}  ×", comment.file, range))
        .tooltip(comment.text.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.workspace_store.update(cx, |store, _cx| {
                store.remove_review_comment_for(this.session_id.clone().unwrap_or_default(), index)
            });
        }))
        .context_menu(move |menu, _, _| {
            menu.menu(
                crate::tr!("chat.copy_text").into_owned(),
                Box::new(CopyText(text.clone())),
            )
            .separator()
            .menu(
                crate::tr!("composer.remove_context").into_owned(),
                Box::new(ComposerMenu::RemoveReviewComment(index)),
            )
        })
        .into_any_element()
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
        self.sync_images_session(cx);
        self.sync_text_destination(window, cx);
        self.sync_draft_text(window, cx);
        self.sync_queued_refill(window, cx);
        // Taking the text writes the store, which draws every view that
        // reads it again; most frames have none to take.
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
        self.sync_keyboard(subagent, window, cx);
        let turn_running = composer_state.turn_running;
        // On a machine that lets this device only view it the row shows what
        // the thread runs with and takes nothing, as a subagent's does, and
        // the field says why.
        let view_only = self.view_only(cx);
        let control_row = self.render_control_row(subagent || view_only, turn_running, window, cx);

        let desired_placeholder = if view_only {
            crate::tr!(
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
            crate::tr!("machines.move.composer", machine = machine)
        } else if !self.interactive(cx) {
            crate::tr!("mobile.offline_message")
        } else if composer_state.pending_plan.is_some() {
            crate::tr!("composer.plan_feedback_placeholder")
        } else {
            draft_placeholder(self.compact)
        };

        let card = self.render_card(subagent, desired_placeholder, control_row, window, cx);
        let panels = self.render_panels(&composer_state, window, cx);
        let checkout = self.render_checkout_foot(&composer_state, subagent, window, cx);
        // A viewer's row, like a subagent's, carries the permission and context meter
        // itself, read-only.
        let drawer = self.render_settings_drawer(subagent || view_only, window, cx);

        // Mirror the chat timeline's centered content column (same page
        // padding, same max width) so the composer lines up with the messages
        // above it instead of stretching edge to edge on wide windows.
        let inset = px(if self.compact {
            crate::material::COMPACT_PAGE_INSET
        } else {
            crate::chat::CONTENT_MIN_PADDING
        });
        // Where the card ends, measured from the composer's bottom once both
        // are laid out: the line under the card, then the composer's whole
        // extent, which comes after it.
        let card_bottom = Rc::new(Cell::new(px(0.)));
        let under_card = gpui::canvas(
            {
                let card_bottom = card_bottom.clone();
                move |bounds, _, _| card_bottom.set(bounds.top())
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h_0();
        let extent = gpui::canvas(
            {
                let below_card = self.below_card.clone();
                move |bounds, _, _| below_card.set(bounds.bottom() - card_bottom.get())
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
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
            .on_action(cx.listener(Self::on_menu))
            .child(
                v_flex()
                    .w_full()
                    .min_h_0()
                    .max_w(px(crate::chat::CONTENT_MAX_WIDTH))
                    // The card keeps its place at the foot of the column;
                    // the panels over it have what the column has left, and
                    // scroll in it where that is less than they draw: under
                    // a software keyboard, a question's answer field is
                    // brought into view there instead of pushing the card
                    // off the screen.
                    .child(
                        div()
                            .id("composer-panels")
                            .debug_selector(|| "composer-panels".into())
                            .min_h_0()
                            // Room at the sides for the panels' shadows,
                            // which the viewport would otherwise clip.
                            .mx(-PANEL_SHADOW_ROOM)
                            .px(PANEL_SHADOW_ROOM)
                            .overflow_y_scroll_area()
                            .children(panels),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .flex_none()
                            .child(card)
                            .child(under_card)
                            .children(drawer),
                    )
                    .children(checkout.map(|checkout| div().w_full().flex_none().child(checkout))),
            )
            .child(extent)
            .into_any_element()
    }

    /// The row of controls under the field: attach, model, traits, context
    /// meter, permission, mic and send or stop.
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

        let control_row_base = h_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .gap_1()
            .items_center();

        // A subagent's thread shows what it runs with and takes nothing: its
        // settings stay, read-only, and the field, send and mic go, so the
        // timeline keeps their height.
        #[cfg(feature = "voice")]
        let mic = self.render_mic_button(cx);
        #[cfg(not(feature = "voice"))]
        let mic: Option<AnyElement> = None;
        let mic = self
            .motion
            .shown(
                self.motion_key("mic"),
                (!subagent && mic.is_some()).then_some(()),
                SHOW,
                window,
                cx,
            )
            .and_then(|shown| mic.map(|mic| shown.fold_across(mic)));

        // A platform picker is the only way in for phones and browsers, and
        // desktops have the system's file picker beside paste and drop; the
        // subagent and offline states have nothing to add to.
        let attach_shown = !subagent
            && self.interactive(cx)
            && (cfg!(feature = "native-dialogs") || {
                let client = cx.global::<crate::remote::ClientAttachment>().host();
                client.supports_image_picker() || client.supports_file_picker()
            });
        // It narrows away when the host goes offline, and widens back.
        let attach_menu = self.motion.shown(
            self.motion_key("attach-menu"),
            attach_shown.then_some(()),
            SHOW,
            window,
            cx,
        );
        // The model picker and the traits chip widen in once the thread has
        // a model (and the model traits), and narrow away as they go, drawn
        // with the name they last had.
        let leaving_chip = |id: &'static str, label: &gpui::SharedString, cx: &App| {
            Button::new(id)
                .motion(&self.button_motion())
                .ghost()
                .chip()
                .touch(self.compact)
                .label(label.clone())
                .text_color(cx.theme().muted_foreground)
                .into_any_element()
        };
        let mut model_picker = self.render_model_picker(cx);
        let model_label = model_picker.as_ref().map(|(label, _)| label.clone());
        let model_picker = self
            .motion
            .shown(
                self.motion_key("model-picker"),
                model_label,
                SHOW,
                window,
                cx,
            )
            .map(|shown| {
                let picker = match model_picker.take() {
                    Some((_, picker)) if !shown.leaving() => picker,
                    _ => leaving_chip("model-picker-leaving", &shown.value, cx),
                };
                shown.fold_across(div().min_w(px(MODEL_PICKER_MIN_WIDTH)).child(picker))
            });
        let mut traits_picker = self.render_traits_picker(cx);
        // The chips give way to the send/stop control: Stop must stay
        // reachable however long the chips' labels run.
        let leading = || {
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap_1()
                .items_center()
        };
        let primary = self
            .motion
            .shown(
                self.motion_key("primary"),
                (!subagent).then_some(()),
                SHOW,
                window,
                cx,
            )
            .map(|shown| {
                // Narrower than the row's actions themselves, they keep to
                // its end and are cut from their start, so Stop, the last of
                // them, is what stays.
                shown.fold_across(
                    h_flex()
                        .min_w_0()
                        .overflow_hidden()
                        .justify_end()
                        .child(self.render_send_or_stop(turn_running, window, cx)),
                )
            });
        let mut reflow_scope = None;
        let control_row = if self.compact {
            // The phone keeps the permission and the context meter in the
            // drawer under the card; a subagent's thread has no card, so they
            // join the row.
            let beside = |part: &'static str,
                          build: &mut dyn FnMut(&mut Context<Self>) -> AnyElement,
                          window: &mut Window,
                          cx: &mut Context<Self>| {
                self.motion
                    .shown(
                        self.motion_key(format_args!("control-row-{part}")),
                        subagent.then_some(()),
                        SHOW,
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
            control_row_base
                .child(
                    leading()
                        .children(attach_menu.map(|shown| {
                            shown.fold_across_gap(
                                px(4.),
                                div().flex_none().child(self.render_attach_menu(cx)),
                            )
                        }))
                        .children(model_picker)
                        .children(
                            self.motion
                                .shown(
                                    self.motion_key("control-row-traits"),
                                    traits_picker.as_ref().map(|(label, _)| label.clone()),
                                    SHOW,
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
                        )
                        .children(meter)
                        .children(permission)
                        .child(div().flex_1())
                        .children(mic),
                )
                .children(primary)
        } else {
            // A row that folds narrows the traits, permission and divider
            // away and the overflow in, and glides the context meter and
            // the mic to their places on the frame that folds it. Each part
            // after the model carries the gap before it, so a gap goes with
            // its part. A subagent's row has nothing to fold into: its four
            // controls stay, the model's name giving way first.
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
                        SHOW,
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
                    SHOW,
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
            // What the row has no room for even with the model's name cut
            // down goes from the end, each part whole.
            let row = control_row_base
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .items_center()
                        .children(attach_menu.map(|shown| {
                            whole(shown.fold_across(
                                div().flex_none().pr_1().child(self.render_attach_menu(cx)),
                            ))
                        }))
                        .children(model_picker.map(whole))
                        .children(traits.map(whole))
                        .children(divider.map(whole))
                        .children(meter_inside.map(whole))
                        .children(permission.map(whole))
                        .children(overflow.map(whole))
                        .child(div().flex_1())
                        .children(mic.map(|mic| whole(reflow.part("mic", gapped(mic)))))
                        .children(meter_end.map(whole)),
                )
                .children(primary);
            reflow_scope = Some(reflow);
            row
        };

        // The row's width is known only once it is laid out, after this
        // render; one that folds or unfolds the controls renders again.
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

    /// The card: the draft over `control_row`, inside the frame that takes
    /// paste, drop and the trigger menu's keys.
    fn render_card(
        &self,
        subagent: bool,
        desired_placeholder: Cow<'static, str>,
        control_row: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let composer = cx.entity();
        let view_only = self.view_only(cx);
        let chip_rows = self.render_chip_rows(window, cx);
        let input = self.input.clone();
        let draft_glide = self.motion.glide_state(self.motion_key("draft-glide"));
        self.field.update(cx, |field, _| {
            field.input = input;
            field.glide = draft_glide;
            field.placeholder = desired_placeholder.into();
            field.disabled = subagent || view_only;
        });

        // The keyboard lifts the card off the page, gliding there and back;
        // its hairline keeps its colour. Geometry stays fixed: focus never
        // changes border width, radius, or layout.
        let composer_focused = !subagent && self.has_keyboard(window, cx);
        let lift = self.motion.transition(
            self.motion_key("lift"),
            if composer_focused { 1f32 } else { 0. },
            GLIDE,
            window,
            cx,
        );
        // A subagent's row keeps the card's place but none of its frame:
        // the hairline, the fill, the shadow and the space above and below
        // the controls fade and close as the field folds away.
        let frame = self.motion.transition(
            self.motion_key("card-frame"),
            if subagent { 0f32 } else { 1. },
            GLIDE,
            window,
            cx,
        );
        let draft = self
            .motion
            .shown(
                self.motion_key("draft"),
                (!subagent).then_some(()),
                SHOW,
                window,
                cx,
            )
            .map(|shown| {
                shown.fold(
                    v_flex()
                        .w_full()
                        .pb_1p5()
                        .child(chip_rows)
                        .child(self.field.clone())
                        .child(self.render_image_strip(window, cx)),
                )
            });
        let radius = crate::material::radius_composer(self.compact);
        let (inset_y, inset_x) = if self.compact { (10., 12.) } else { (12., 14.) };
        // The fill darkens a shade toward the bottom, and a highlight lies
        // along its top edge inside the hairline, so the card reads as a
        // solid thing lit from above.
        let theme = cx.theme();
        let (top, hairline) = (theme.popover, theme.border);
        let bottom =
            top.blend(theme.by_mode(theme.foreground.opacity(0.025), gpui::black().opacity(0.04)));
        let highlight = theme.by_mode(gpui::white().opacity(0.9), gpui::white().opacity(0.06));
        let highlight = div()
            .absolute()
            .inset_0()
            .rounded(radius - px(1.))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(1.), highlight.opacity(frame)).inset(),
            ]);
        v_flex()
            .debug_selector(move || {
                if subagent {
                    "composer-subagent".into()
                } else {
                    "composer-card".into()
                }
            })
            .relative()
            .w_full()
            .px(px(inset_x))
            .py(px(inset_y * frame))
            .rounded(radius)
            .border_1()
            .border_color(hairline.opacity(frame))
            // The editor needs an opaque fill over the translucent canvas.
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
            // Nothing here takes text, so the keyboard rests on the row: the
            // pane keeps it, its shortcuts work, and a key types nowhere.
            .when(subagent, |card| card.track_focus(&self.focus_handle))
            // The editor binds Secondary+V to Paste, which consumes the keystroke
            // before any key-down listener runs — so image paste must intercept
            // the Paste *action* in the capture phase. Swallow it only when the
            // clipboard held an image; text paste propagates to the editor.
            .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                if this.interactive(cx) && this.paste_clipboard_image(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, paste: &BrowserPaste, window, cx| {
                if this.interactive(cx) && this.paste_images(&paste.0, window, cx) {
                    cx.stop_propagation();
                }
            }))
            // Arrow/Escape trigger-menu navigation (fires after the input's own
            // key actions).
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if this.handle_user_input_digit(ev, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                // Escape ends dictation (keeping the transcript) before it can
                // mean anything else.
                #[cfg(feature = "voice")]
                if key == "escape" && this.stop_dictation(cx) {
                    cx.stop_propagation();
                    return;
                }
                if key == "escape" && this.menu_visible(cx) {
                    this.menu_dismissed = true;
                    cx.notify();
                }
            }))
            // The editor binds Up and Down to cursor moves, which consume the
            // keystroke before any key-down listener runs.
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
            .on_drop(
                move |paths: &ExternalPaths, window: &mut Window, cx: &mut App| {
                    let paths: Vec<PathBuf> = paths.paths().to_vec();
                    composer.update(cx, |this, cx| {
                        if !this.interactive(cx) {
                            return;
                        }
                        this.add_paths(paths, window, cx);
                    });
                },
            )
            .child(highlight)
            .children(draft)
            .child(div().w_full().child(control_row))
    }

    /// The panels above the card, each folding in as it comes and away,
    /// drawn as it was, as it goes.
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
            SHOW,
            window,
            cx,
        ) {
            let (request, count, asker) = &shown.value;
            let panel = self.render_approval_panel(request, *count, asker.clone(), window, cx);
            panels.push(column_fold(&shown, panel));
        }
        if let Some(shown) =
            self.motion
                .shown(self.motion_key("user-input"), user_input, SHOW, window, cx)
        {
            let (pending, asker) = &shown.value;
            let panel = self.render_user_input_panel(pending, asker.clone(), window, cx);
            panels.push(column_fold(&shown, panel));
        }
        if let Some(shown) = self.motion.shown(
            self.motion_key("trigger-menu"),
            self.trigger_menu(cx),
            SHOW,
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
            SHOW,
            window,
            cx,
        ) {
            let panel = self.render_goal_strip(&shown.value, window, cx);
            panels.push(column_fold(&shown, panel));
        }
        panels.extend(self.render_force_terminate(window, cx));
        panels.extend(self.render_queue_strip(window, cx));
        panels
    }

    /// The checkout row under the card carries the space above it. A
    /// compact window keeps that height for the thread: its Panels page
    /// has the row instead.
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
                SHOW,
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
                        .debug_selector(|| "composer-checkout".into())
                        .w_full()
                        .pt_2()
                        .px_2()
                        .child(row),
                )
            })
    }

    /// The phone's permission and context meter under the card; a
    /// subagent's row carries them itself.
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
                SHOW,
                window,
                cx,
            )
            .map(|shown| {
                shown.fold(
                    h_flex()
                        .debug_selector(|| "composer-settings-drawer".into())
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
                        .child(div().flex_1())
                        .child(self.render_context_meter(cx)),
                )
            })
    }
}

/// Whether `input`'s draft has anything to send but whitespace.
fn draft_has_text(input: &Entity<TextareaState>, cx: &App) -> bool {
    !input.read(cx).value().trim().is_empty()
}

/// The composer's field, drawn by a view of its own: the caret's blink
/// draws this view again, not the composer around it.
struct ComposerField {
    input: Entity<TextareaState>,
    glide: crate::motion::GlideState,
    placeholder: gpui::SharedString,
    disabled: bool,
}

impl Render for ComposerField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The field grows and shrinks a line at a time as the draft does, and
        // clears to one line on send; its height glides there, carrying the
        // card and everything above it.
        let draft_key = {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.input.read(cx).value().hash(&mut hasher);
            hasher.finish()
        };
        crate::motion::SizeGlide::new(
            &self.glide,
            Textarea::new(&self.input)
                .placeholder(self.placeholder.clone())
                .disabled(self.disabled)
                .appearance(false)
                .text_size(px(15.))
                .line_height(px(22.)),
        )
        .on_change(draft_key)
    }
}

/// How far a panel's shadow reaches past its sides.
const PANEL_SHADOW_ROOM: Pixels = px(4.);

/// A panel in the column above the card, folding in as it comes and away as
/// it goes. It carries the space under it, so the space folds with it.
fn column_fold<T>(shown: &crate::motion::Shown<T>, panel: impl IntoElement) -> AnyElement {
    shown.fold(div().w_full().pb_2().child(panel))
}

#[cfg(test)]
mod replica_tests;
