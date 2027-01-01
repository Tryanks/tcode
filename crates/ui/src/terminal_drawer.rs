use crate::motion::Instant;
use crate::scene::Build as _;
use crate::scene::{Pointer, PointerButton, Wheel};
use crate::session::Focus;
use crate::session::Focusable;
use crate::ui_prelude::*;
use crate::widgets::caret_blink::CaretBlink;
use crate::widgets::menu::{ContextMenuExt as _, DropdownMenu as _};
use crate::widgets::split::{Pane, Split};
use crate::widgets::tabs::{TabBar, TabItem};
use fuju::{Color, FontFeature, Point, Rect, Role};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};
use tcode_protocol::terminal::{
    CellFlags, CellWidth, CursorShape, TerminalColor, TerminalMode as Mode,
    mappings::{self, GridPoint, Modifiers as TermModifiers, MouseButton as TermPointerButton},
};

use crate::{
    material,
    store::{
        TerminalChange, WorkspaceStore,
        terminal::{HyperlinkMatch, SelectionKind, SelectionSide, TerminalModel},
    },
    terminal_key_bar::{
        TerminalKey, TerminalKeyBar, TerminalKeyBarEvent, should_show_terminal_key_bar,
    },
};
use tcode_core::ui::{MAX_TERMINALS_PER_SESSION, TerminalSplitDirection};

crate::tr_scope!("terminal.");
pub(crate) const TERMINAL_FONT_SIZE: f32 = 13.;
pub(crate) const TERMINAL_CELL_WIDTH: f32 = 7.83;
pub(crate) const TERMINAL_CELL_HEIGHT: f32 = 17.;
#[cfg(target_os = "macos")]
pub(crate) const TERMINAL_FONT_FAMILY: &str = "Menlo";
#[cfg(target_os = "windows")]
pub(crate) const TERMINAL_FONT_FAMILY: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) const TERMINAL_FONT_FAMILY: &str = "Lilex";
const PANE_PADDING: f32 = 8.;
const SELECTION_DRAG_THRESHOLD: f32 = 2.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScreenPoint {
    x: f32,
    y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionDragAction {
    None,
    ClearAndWait,
    Start {
        kind: SelectionKind,
        point: (usize, usize),
        side: SelectionSide,
    },
    Update {
        point: (usize, usize),
        side: SelectionSide,
    },
    StartSimpleAndUpdate {
        anchor: (usize, usize),
        anchor_side: SelectionSide,
        point: (usize, usize),
        side: SelectionSide,
    },
}

#[derive(Default)]
struct SelectionDrag {
    selecting: Option<u64>,
    pending_simple: Option<(u64, (usize, usize), SelectionSide)>,
    mouse_down: Option<(u64, ScreenPoint)>,
    last_reported_point: HashMap<u64, (usize, usize)>,
}

impl SelectionDrag {
    fn on_down(
        &mut self,
        terminal_id: u64,
        position: ScreenPoint,
        point: (usize, usize),
        side: SelectionSide,
        click_count: usize,
        shift: bool,
    ) -> SelectionDragAction {
        self.mouse_down = Some((terminal_id, position));
        self.selecting = None;
        self.pending_simple = None;
        let kind = match click_count {
            1 => SelectionKind::Simple,
            2 => SelectionKind::Semantic,
            3 => SelectionKind::Lines,
            _ => return SelectionDragAction::None,
        };
        if kind == SelectionKind::Simple && shift {
            return SelectionDragAction::Update { point, side };
        }
        if kind == SelectionKind::Simple {
            self.pending_simple = Some((terminal_id, point, side));
            return SelectionDragAction::ClearAndWait;
        }
        SelectionDragAction::Start { kind, point, side }
    }

    fn on_move(
        &mut self,
        terminal_id: u64,
        position: ScreenPoint,
        point: (usize, usize),
        side: SelectionSide,
    ) -> SelectionDragAction {
        if !self.pressed_on(terminal_id) {
            return SelectionDragAction::None;
        }
        if self.selecting != Some(terminal_id)
            && let Some((_, mouse_down)) = self.mouse_down
        {
            if !selection_drag_started(position.x - mouse_down.x, position.y - mouse_down.y) {
                return SelectionDragAction::None;
            }
            self.selecting = Some(terminal_id);
            if self
                .pending_simple
                .is_some_and(|(pending_id, _, _)| pending_id == terminal_id)
                && let Some((_, anchor, anchor_side)) = self.pending_simple.take()
            {
                return SelectionDragAction::StartSimpleAndUpdate {
                    anchor,
                    anchor_side,
                    point,
                    side,
                };
            }
        }
        self.selecting = Some(terminal_id);
        SelectionDragAction::Update { point, side }
    }

    fn on_up(&mut self, terminal_id: u64) -> bool {
        let was_selecting = self.selecting == Some(terminal_id);
        if was_selecting {
            self.selecting = None;
        }
        if self
            .mouse_down
            .is_some_and(|(mouse_id, _)| mouse_id == terminal_id)
        {
            self.mouse_down = None;
        }
        if self
            .pending_simple
            .is_some_and(|(pending_id, _, _)| pending_id == terminal_id)
        {
            self.pending_simple = None;
        }
        self.last_reported_point.remove(&terminal_id);
        was_selecting
    }

    fn pressed_on(&self, terminal_id: u64) -> bool {
        self.mouse_down
            .is_some_and(|(mouse_id, _)| mouse_id == terminal_id)
    }

    fn should_report_mouse_move(&mut self, terminal_id: u64, point: (usize, usize)) -> bool {
        if self.last_reported_point.get(&terminal_id) == Some(&point) {
            false
        } else {
            self.last_reported_point.insert(terminal_id, point);
            true
        }
    }
}

pub(crate) const CONTEXT: &str = "Terminal";
const RUNNING_CONTEXT: &str = "Terminal running";
pub(crate) const TAKES_ESCAPE: &str = RUNNING_CONTEXT;

crate::actions!(tcode_terminal =>
    struct TerminalCopy(u64);
    struct TerminalPaste(u64);
    struct TerminalSelectAll(u64);
    struct TerminalClear(u64);
    struct TerminalAddContext(u64);
);

crate::actions!(tcode_terminal @copy =>
    struct TerminalTabMenu {
        id: u64,
        kind: TerminalTabMenuKind,
    }
    enum TerminalOverflow {
        SplitHorizontal,
        SplitVertical,
        Restart,
        Close,
    }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
enum TerminalTabMenuKind {
    Restart,
    SplitHorizontal,
    SplitVertical,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipboardShortcut {
    Copy,
    Paste,
}

#[derive(Clone, Copy)]
struct GridGeometry {
    bounds: Rect,
    cols: usize,
    rows: usize,
    cell_width: f32,
    cell_height: f32,
}

struct MarkedText {
    terminal_id: u64,
    editor: fuju::Editor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GridTextStyle {
    pub(crate) fg: TerminalColor,
    pub(crate) bg: TerminalColor,
    bold: bool,
    italic: bool,
    underline: bool,
    underline_wavy: bool,
    selected: bool,
    cursor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BatchedTextRun {
    pub(crate) start_col: usize,
    pub(crate) text: SmolStr,
    cell_count: usize,
    pub(crate) style: GridTextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TerminalPalette {
    pub(crate) foreground: Color,
    pub(crate) background: Color,
    pub(crate) selection: Color,
}

#[derive(Clone, Copy)]
struct BackgroundRect {
    start_col: usize,
    cell_count: usize,
    color: Color,
}

#[derive(Clone, Copy)]
struct CursorPaint {
    row: usize,
    start_col: usize,
    cell_count: usize,
    color: Color,
    visible: bool,
    shape: CursorShape,
    focused: bool,
}

#[derive(Clone)]
pub(crate) struct GridPaintData {
    pub(crate) rows: Vec<Rc<RowPaintData>>,
    cursor: Option<CursorPaint>,
}

#[derive(Default)]
pub(crate) struct RowPaintData {
    pub(crate) text_runs: Vec<BatchedTextRun>,
    backgrounds: Vec<BackgroundRect>,
    selections: Vec<BackgroundRect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CursorRowKey {
    position: (usize, usize),
    shape: CursorShape,
    blinking: bool,
    marked_text: Option<String>,
    focused: bool,
    blink_phase: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RowLayoutKey {
    selection: Option<(usize, usize)>,
    hovered_link: Option<((usize, usize), (usize, usize))>,
    cursor: Option<CursorRowKey>,
}

#[derive(Clone)]
struct CachedRowLayout {
    key: RowLayoutKey,
    paint: Rc<RowPaintData>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GridCacheKey {
    cols: usize,
    screen_lines: usize,
    display_offset: usize,
    palette: TerminalPalette,
}

struct TerminalGridCache {
    key: GridCacheKey,
    rows: Vec<Option<CachedRowLayout>>,
}

pub struct TerminalDrawer {
    workspace_store: Model<WorkspaceStore>,
    session_id: Option<String>,
    alone: Option<u64>,
    alone_last: Option<Rc<crate::store::ClientTerminal>>,
    focus_handle: Focus,
    key_bar: Model<TerminalKeyBar>,
    grid_bounds: Rc<RefCell<HashMap<u64, GridGeometry>>>,
    split_states: [Model<crate::widgets::split::SplitState>; 2],
    split_glide: crate::motion::resize_glide::ResizeGlide,
    scene: crate::motion::Epoch,
    last_split: Option<tcode_protocol::TerminalSplitStatus>,
    body_size: Rc<std::cell::Cell<fuju::Size>>,
    row_layout_cache: RefCell<HashMap<u64, TerminalGridCache>>,
    cell_width: f32,
    cell_height: f32,
    scroll_remainder: HashMap<u64, f32>,
    pointer_button: Option<PointerButton>,
    selection_drag: SelectionDrag,
    drag_scroll: crate::scroll::EdgeScroll,
    _focus_subscriptions: Vec<crate::session::Subscription>,
    marked_text: Option<MarkedText>,
    bell_tabs: HashSet<u64>,
    hovered_link: Option<(u64, HyperlinkMatch)>,
    pressed_link: Option<(u64, String)>,
    last_link_hover: Option<Instant>,
    caret_blink: Model<CaretBlink>,
    terminal_focused: bool,
    current_size: Option<(f32, f32)>,
    _notices: Option<crate::session::Subscription>,
}

impl TerminalDrawer {
    pub fn new(
        workspace_store: Model<WorkspaceStore>,
        session_id: Option<String>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let drains_notices = cx.subscribe_in(
            &workspace_store,
            window,
            |this, store, change: &TerminalChange, window, cx| {
                let own = store
                    .read(cx)
                    .with_terminal_workspace_for(
                        this.session_id.as_deref(),
                        |workspace| workspace.terminal(change.terminal_id).is_some(),
                        cx,
                    )
                    .unwrap_or(false);
                if own {
                    this.drain_terminal_notices(window, cx);
                }
            },
        );
        let focus_handle = cx.focus_handle().tab_index(0).tab_stop(true);
        let key_bar = cx.model(|_| TerminalKeyBar::new(focus_handle.clone()));
        let tell_focus = |report: &'static [u8], cx: &mut ModelCx<Self>| {
            let drawer = cx.owner().downgrade();
            move |cx: &mut ClientUi| {
                let Ok(Some(terminal)) = drawer.read_with(cx, |drawer, cx| drawer.current(cx))
                else {
                    return;
                };
                if terminal.mode().contains(Mode::FOCUS_IN_OUT) {
                    terminal.write_raw(report.to_vec());
                }
            }
        };
        let told_in = tell_focus(b"\x1b[I", cx);
        let focus_in = window.on_focus_in(&focus_handle, cx, move |_, cx| told_in(cx));
        let told_out = tell_focus(b"\x1b[O", cx);
        let focus_out = window.on_focus_out(&focus_handle, cx, move |_, _, cx| told_out(cx));
        let key_bar_subscription = cx.subscribe_in(
            &key_bar,
            window,
            |this, _, event: &TerminalKeyBarEvent, window, cx| {
                this.send_key_bar_key(event.0, cx);
                this.focus_handle.focus(window, cx);
            },
        );
        let caret_blink = cx.model(|_| CaretBlink::new());
        cx.observe(&caret_blink, |_, _, cx| cx.changed()).detach();
        let scene = crate::motion::Epoch::default();
        scene.show(session_id.as_deref());
        Self {
            session_id,
            alone: None,
            alone_last: None,
            workspace_store,
            focus_handle,
            key_bar,
            grid_bounds: Rc::new(RefCell::new(HashMap::new())),
            split_states: [
                cx.model(|_| crate::widgets::split::SplitState::default()),
                cx.model(|_| crate::widgets::split::SplitState::default()),
            ],
            split_glide: split_glide(&scene),
            scene,
            last_split: None,
            body_size: Rc::default(),
            row_layout_cache: RefCell::new(HashMap::new()),
            cell_width: TERMINAL_CELL_WIDTH,
            cell_height: TERMINAL_CELL_HEIGHT,
            scroll_remainder: HashMap::new(),
            pointer_button: None,
            selection_drag: SelectionDrag::default(),
            drag_scroll: crate::scroll::EdgeScroll::default(),
            _focus_subscriptions: vec![focus_in, focus_out, key_bar_subscription],
            marked_text: None,
            bell_tabs: HashSet::new(),
            hovered_link: None,
            pressed_link: None,
            last_link_hover: None,
            caret_blink,
            terminal_focused: false,
            current_size: None,
            _notices: Some(drains_notices),
        }
    }

    pub(crate) fn alone(
        workspace_store: Model<WorkspaceStore>,
        session_id: String,
        terminal_id: u64,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        Self {
            alone: Some(terminal_id),
            _notices: None,
            ..Self::new(workspace_store, Some(session_id), window, cx)
        }
    }

    fn current_id(&self, workspace: &crate::store::TerminalWorkspace) -> Option<u64> {
        self.alone.or(workspace.active_id)
    }

    fn current(&self, cx: &ClientUi) -> Option<Rc<crate::store::ClientTerminal>> {
        self.workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    let entry = workspace.terminal(self.current_id(workspace)?)?;
                    Some(entry.terminal.clone())
                },
                cx,
            )
            .flatten()
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        if self.session_id != session_id {
            self.scene.show(session_id.as_deref());
            self.session_id = session_id;
            self.last_split = None;
            cx.changed();
        }
    }

    pub(crate) fn share_scene(&mut self, scene: &crate::motion::Epoch) {
        scene.show(self.session_id.as_deref());
        self.scene = scene.clone();
        self.split_glide = split_glide(scene);
    }

    pub fn is_size(&self, width: f32, height: f32) -> bool {
        self.current_size == Some((width, height))
    }

    pub fn resize(&mut self, width: f32, height: f32, cx: &mut ModelCx<Self>) {
        if self.is_size(width, height) {
            return;
        }
        self.current_size = Some((width, height));
        let session_id = self.session_id.clone().unwrap_or_default();
        let held = self
            .workspace_store
            .read(cx)
            .panel_state_for(Some(&session_id))
            .terminal_height;
        if held != height {
            self.workspace_store.update(cx, |store, cx| {
                store.set_terminal_height_for(session_id, height, cx)
            });
        }
    }

    fn with_terminal_id(
        &self,
        terminal_id: u64,
        cx: &mut ModelCx<Self>,
        f: impl FnOnce(&crate::store::ClientTerminal),
    ) {
        self.workspace_store.read(cx).with_terminal_workspace_for(
            self.session_id.as_deref(),
            |workspace| {
                if let Some(entry) = workspace.terminal(terminal_id) {
                    f(&entry.terminal);
                }
            },
            cx,
        );
    }

    fn paste_to_terminal(&self, terminal_id: u64, text: &str, cx: &mut ModelCx<Self>) {
        self.with_terminal_id(terminal_id, cx, |terminal| {
            let mode = terminal.mode();
            let text = prepare_terminal_paste(text, mode.contains(Mode::BRACKETED_PASTE));
            terminal.write_input(text.into_bytes());
        });
    }

    fn send_key_bar_key(&mut self, key: TerminalKey, cx: &mut ModelCx<Self>) {
        let Some(terminal) = self.current(cx) else {
            return;
        };
        let bytes = self.key_bar.update(cx, |bar, _| {
            bar.encode_key(
                key,
                terminal.mode(),
                terminal.keyboard_mode(),
                terminal.modify_other_keys(),
            )
        });
        if let Some(bytes) = bytes {
            terminal.write_input(bytes);
            self.note_input(cx);
        }
    }

    fn send_committed_text(&mut self, terminal_id: u64, text: &str, cx: &mut ModelCx<Self>) {
        let terminal = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    workspace
                        .terminal(terminal_id)
                        .map(|entry| entry.terminal.clone())
                },
                cx,
            )
            .flatten();
        let Some(terminal) = terminal else {
            return;
        };
        let bytes = self.key_bar.update(cx, |bar, cx| {
            let bytes = bar.encode_text(
                text,
                terminal.mode(),
                terminal.keyboard_mode(),
                terminal.modify_other_keys(),
            );
            cx.changed();
            bytes
        });
        if !bytes.is_empty() {
            terminal.write_input(bytes);
        }
    }

    fn on_terminal_copy(
        &mut self,
        action: &TerminalCopy,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(text) = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    workspace
                        .terminal(action.0)
                        .and_then(|entry| entry.terminal.selected_text())
                        .map(|selection| selection.text)
                },
                cx,
            )
            .flatten()
        {
            cx.copy_text(text);
        }
    }

    fn on_terminal_paste(
        &mut self,
        action: &TerminalPaste,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.request_terminal_paste(action.0, cx);
    }

    fn request_terminal_paste(&self, id: u64, cx: &mut ModelCx<Self>) {
        let session = self.session_id.clone();
        let owner = cx.weak();
        let terminal = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                session.as_deref(),
                |workspace| workspace.terminal(id).map(|t| Rc::downgrade(&t.terminal)),
                cx,
            )
            .flatten();
        let Some(target) = terminal else {
            return;
        };
        cx.read_clipboard_text(move |text, _, cx| {
            let (Some(text), Some(target)) = (text, target.upgrade()) else {
                return;
            };
            let _ = owner.update(cx, |this, cx| {
                if this.session_id != session {
                    return;
                }
                let valid = this.workspace_store.read(cx).with_terminal_workspace_for(
                    session.as_deref(),
                    |workspace| {
                        workspace
                            .terminal(id)
                            .is_some_and(|entry| Rc::ptr_eq(&entry.terminal, &target))
                    },
                    cx,
                ) == Some(true);
                if valid {
                    this.paste_to_terminal(id, &text, cx);
                }
            });
        });
    }

    fn on_terminal_select_all(
        &mut self,
        action: &TerminalSelectAll,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.with_terminal_id(action.0, cx, |terminal| terminal.select_all());
    }

    fn on_terminal_clear(
        &mut self,
        action: &TerminalClear,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.with_terminal_id(action.0, cx, |terminal| terminal.clear());
    }

    fn on_terminal_add_context(
        &mut self,
        action: &TerminalAddContext,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.workspace_store.update(cx, |store, _cx| {
            store.capture_terminal_selection_for(
                self.session_id.clone().unwrap_or_default(),
                action.0,
            )
        });
    }

    fn on_overflow(
        &mut self,
        action: &TerminalOverflow,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.workspace_store.update(cx, |store, cx| match action {
            TerminalOverflow::SplitHorizontal => store.split_terminal_for(
                self.session_id.clone().unwrap_or_default(),
                TerminalSplitDirection::Horizontal,
            ),
            TerminalOverflow::SplitVertical => store.split_terminal_for(
                self.session_id.clone().unwrap_or_default(),
                TerminalSplitDirection::Vertical,
            ),
            TerminalOverflow::Restart => {
                store.restart_terminal_for(self.session_id.clone().unwrap_or_default(), None)
            }
            TerminalOverflow::Close => {
                store.close_terminal_panel_for(self.session_id.clone().unwrap_or_default(), cx)
            }
        });
    }

    fn on_tab_menu(&mut self, action: &TerminalTabMenu, _: &mut Surface, cx: &mut ModelCx<Self>) {
        let TerminalTabMenu { id, kind } = *action;
        self.workspace_store.update(cx, |store, cx| match kind {
            TerminalTabMenuKind::Restart => {
                store.activate_terminal_for(self.session_id.clone().unwrap_or_default(), id);
                store.restart_terminal_for(self.session_id.clone().unwrap_or_default(), Some(id));
            }
            TerminalTabMenuKind::SplitHorizontal => {
                store.activate_terminal_for(self.session_id.clone().unwrap_or_default(), id);
                store.split_terminal_for(
                    self.session_id.clone().unwrap_or_default(),
                    TerminalSplitDirection::Horizontal,
                );
            }
            TerminalTabMenuKind::SplitVertical => {
                store.activate_terminal_for(self.session_id.clone().unwrap_or_default(), id);
                store.split_terminal_for(
                    self.session_id.clone().unwrap_or_default(),
                    TerminalSplitDirection::Vertical,
                );
            }
            TerminalTabMenuKind::Close => {
                store.close_terminal_for(self.session_id.clone().unwrap_or_default(), id, cx)
            }
        });
    }

    fn drain_terminal_notices(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let notices = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    workspace
                        .terminals
                        .iter()
                        .map(|entry| (entry.id, entry.terminal.take_notices()))
                        .collect::<Vec<_>>()
                },
                cx,
            )
            .unwrap_or_default();
        for (terminal_id, (bell, clipboard)) in notices {
            if bell {
                self.bell_tabs.insert(terminal_id);
                cx.system(crate::session::SystemRequest::Bell);
            }
            if let Some(clipboard) = clipboard.filter(|clipboard| !clipboard.selection) {
                cx.copy_text(clipboard.text);
            }
        }
        window.request_animation_frame();
    }

    fn on_key(&mut self, event: &fuju::KeyInput, _window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.note_input(cx);
        let keystroke = event;
        if let Some(shortcut) =
            terminal_clipboard_shortcut(&keystroke.key, keystroke.modifiers, cx.apple_keys())
        {
            match shortcut {
                ClipboardShortcut::Copy => {
                    if let Some(selection) = self
                        .current(cx)
                        .and_then(|terminal| terminal.selected_text())
                    {
                        cx.copy_text(selection.text);
                    }
                }
                ClipboardShortcut::Paste => {
                    if let Some(terminal_id) = self
                        .workspace_store
                        .read(cx)
                        .with_terminal_workspace_for(
                            self.session_id.as_deref(),
                            |workspace| self.current_id(workspace),
                            cx,
                        )
                        .flatten()
                    {
                        self.request_terminal_paste(terminal_id, cx);
                    }
                }
            }
            cx.stop_propagation();
            return;
        }
        if let Some(terminal) = self.current(cx)
            && let Some(bytes) = terminal_key_bytes(
                keystroke,
                terminal.mode(),
                terminal.keyboard_mode(),
                terminal.modify_other_keys(),
            )
        {
            terminal.write_input(bytes);
            cx.stop_propagation();
        }
    }

    fn note_input(&mut self, cx: &mut ModelCx<Self>) {
        self.restart_blink(cx);
        if let Some(id) = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| self.current_id(workspace),
                cx,
            )
            .flatten()
        {
            self.bell_tabs.remove(&id);
        }
        cx.changed();
    }

    fn restart_blink(&self, cx: &mut ModelCx<Self>) {
        self.caret_blink.update(cx, |blink, _| blink.restart());
    }

    fn whole_lines(&mut self, terminal_id: u64, pixels: f32) -> i32 {
        let remainder = self.scroll_remainder.entry(terminal_id).or_default();
        let total = *remainder + pixels;
        let lines = (total / self.cell_height).trunc() as i32;
        *remainder = total - lines as f32 * self.cell_height;
        lines
    }

    fn on_wheel(
        &mut self,
        terminal_id: u64,
        event: &Wheel,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let delta = event.delta.y;
        let lines = self.whole_lines(terminal_id, delta);
        if lines != 0 {
            self.workspace_store.read(cx).with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    if let Some(entry) = workspace.terminal(terminal_id) {
                        let mode = entry.terminal.mode();
                        let point = self
                            .grid_point_and_side(terminal_id, event.position)
                            .map(|((row, column), _)| GridPoint { row, column })
                            .unwrap_or(GridPoint { row: 0, column: 0 });
                        if mappings::routes_mouse(mode, event.modifiers.shift) {
                            if let Some(bytes) = mappings::scroll_report(
                                point,
                                lines,
                                term_modifiers(event.modifiers),
                                mode,
                            ) {
                                entry.terminal.write_raw(bytes);
                            }
                        } else if mode.contains(Mode::ALT_SCREEN)
                            && mode.contains(Mode::ALTERNATE_SCROLL)
                            && !event.modifiers.shift
                        {
                            entry.terminal.write_raw(mappings::alt_scroll(lines));
                        } else {
                            entry.terminal.scroll(lines);
                        }
                    }
                },
                cx,
            );
            cx.stop_propagation();
            cx.changed();
        }
    }

    fn render_grid(
        &self,
        terminal_id: u64,
        state: &TerminalModel,
        register_input: bool,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget {
        let palette = TerminalPalette {
            foreground: cx.theme().foreground,
            background: cx.theme().background,
            selection: cx.theme().primary.opacity(0.28),
        };
        let marked_text = self
            .marked_text
            .as_ref()
            .filter(|marked| marked.terminal_id == terminal_id)
            .map(|marked| marked.editor.presented().into_owned());
        let hovered_link = self
            .hovered_link
            .as_ref()
            .filter(|(id, _)| *id == terminal_id)
            .map(|(_, link)| link);
        let blinks = state.cursor_blinking()
            && marked_text.is_none()
            && state.cursor_shape() != CursorShape::Hidden
            && state.cursor().is_some();
        let blink_phase = !blinks || self.caret_blink.update(cx, |blink, cx| blink.draw(cx));
        let paint_data = layout_grid_cached(
            &mut self.row_layout_cache.borrow_mut(),
            terminal_id,
            state,
            palette,
            marked_text.as_deref(),
            hovered_link,
            self.terminal_focused,
            blink_phase,
        );
        let cell_width = self.cell_width;
        let cell_height = self.cell_height;
        let cols = state.cols();
        let rows = state.rows();
        let grid_bounds = self.grid_bounds.clone();
        block()
            .clip()
            .fixed()
            .element(TerminalRows {
                grid: CellGrid {
                    width: cell_width,
                    height: cell_height,
                    palette,
                },
                data: paint_data,
                cursor: true,
                preedit: marked_text.filter(|_| register_input),
            })
            .on_layout(move |bounds, _, _| {
                grid_bounds.borrow_mut().insert(
                    terminal_id,
                    GridGeometry {
                        bounds,
                        cols,
                        rows,
                        cell_width,
                        cell_height,
                    },
                );
            })
            .width(cols as f32 * cell_width)
            .height(rows as f32 * cell_height)
    }

    fn render_terminal(
        &self,
        terminal_id: u64,
        terminals: &[(u64, Rc<crate::store::ClientTerminal>)],
        active_id: Option<u64>,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let Some(terminal) = terminals
            .iter()
            .find_map(|(id, terminal)| (*id == terminal_id).then_some(terminal))
        else {
            return crate::empty();
        };
        let register_input = active_id == Some(terminal_id);

        terminal.watch_grid(cx);
        let model = terminal.model();
        let label = model.title();
        let (exited, exit_code) = (model.exited(), model.exit_code());
        let has_selection = model.has_selection();
        let mut grid = vstack().child(self.render_grid(terminal_id, &model, register_input, cx));
        drop(model);
        terminal.model_mut().clear_damage();
        let status = (exited && self.alone.is_none()).then(|| {
            exit_code
                .map(|code| ts!("exited_code", code = code))
                .unwrap_or_else(|| ts!("exited"))
        });
        let (cell_height, muted) = (self.cell_height, cx.theme().muted_foreground);
        grid = grid.child(crate::motion::Sampled::new(
            move |window, cx| match crate::motion::shown(
                ("terminal-exited", terminal_id),
                status,
                window,
                cx,
            ) {
                Some(shown) => shown.fold(
                    block()
                        .height(cell_height)
                        .ink(muted)
                        .child(shown.value.clone()),
                ),
                None => crate::scene::block().widget(),
            },
        ));

        let link_hovered = self
            .hovered_link
            .as_ref()
            .is_some_and(|(id, _)| *id == terminal_id);
        let terminal = terminal.clone();
        let cell_width = self.cell_width;
        kids!(block()
            .id(("terminal-grid", terminal_id))
            .on_layout(move |bounds,w,_|{
                if bounds.is_empty(){return}
                let cells=|extent:f32,cell:f32|((extent-2.*PANE_PADDING)/cell).floor().max(2.) as usize;
                let physical=|cell:f32|(cell*w.scale_factor()).round().max(1.) as u32;
                terminal.resize_with_cell_size(cells(bounds.width,cell_width),cells(bounds.height,cell_height),
                    physical(cell_width),physical(cell_height));
            })

            .full_min_h()
            .clip()
            .pad(PANE_PADDING)
            .items_center()
            .justify_center()
            .when(link_hovered, |this| this.pointer())
            .on_press(
                PointerButton::Primary,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_down(terminal_id, event, window, cx)
                }),
            )
            .on_press(
                PointerButton::Middle,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_down(terminal_id, event, window, cx)
                }),
            )
            .on_press(
                PointerButton::Secondary,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_down(terminal_id, event, window, cx)
                }),
            )
            .on_input(false, {
                let owner=cx.owner();
                move |event,_,_,cx|if matches!(event,fuju::Event::PointerCancel){
                    owner.update(cx,|this,cx|{
                        this.pointer_button=None;
                        this.end_selection_drag(terminal_id,cx);
                        this.pressed_link=None;
                    });
                }
            })
            .on_move_pointer(cx.handler(move |this, event, window, cx| {
                this.terminal_mouse_move(terminal_id, event, window, cx)
            }))
            .on_release_pointer(
                PointerButton::Primary,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_up(terminal_id, event, window, cx)
                }),
            )
            .on_release_pointer(
                PointerButton::Middle,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_up(terminal_id, event, window, cx)
                }),
            )
            .on_release_pointer(
                PointerButton::Secondary,
                cx.handler(move |this, event, window, cx| {
                    this.terminal_mouse_up(terminal_id, event, window, cx)
                }),
            )
            .on_wheel(cx.handler(move |this, event, window, cx| {
                this.on_wheel(terminal_id, event, window, cx)
            }))
            .on_drop(cx.handler(move |this, paths: &Vec<std::path::PathBuf>, window, cx| {
                if paths.is_empty() {
                    return;
                }
                this.focus_handle.focus(window, cx);
                let quoted = paths
                    .iter()
                    .map(|path| shell_quote(&path.to_string_lossy()))
                    .collect::<Vec<_>>()
                    .join(" ");
                this.paste_to_terminal(terminal_id, &format!(" {quoted} "), cx);
            })), grid, {
                let button = Button::new(("terminal-add-context", terminal_id))
                    .small()
                    .label(t!("add_context"))
                    .tooltip(format!("{} · {}", label, t!("selection")))
                    .on_press(PointerButton::Primary, |_, _, cx| cx.stop_propagation())
                    .on_activate(cx.handler(move |this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.capture_terminal_selection_for(
                                this.session_id.clone().unwrap_or_default(),
                                terminal_id,
                            )
                        });
                    }));
                crate::motion::Sampled::new(move |window, cx| {
                    match crate::motion::shown_if(
                        ("terminal-add-context-shown", terminal_id),
                        has_selection,
                        window,
                        cx,
                    ) {
                        Some(shown) => block()
                            .absolute()
                            .right(PANE_PADDING)
                            .top(PANE_PADDING)
                            .child(shown.fade(button))
                            .widget(),
                        None => crate::scene::block().widget(),
                    }
                })
            })
            .context_menu(clone_move!(workspace_store = self.workspace_store, session_id = self.session_id => move |menu, _window, cx| {
                    let has_selection = workspace_store
                        .read(cx)
                        .with_terminal_workspace_for(
                            session_id.as_deref(),
                            |workspace| {
                                workspace
                                    .terminal(terminal_id)
                                    .and_then(|entry| entry.terminal.selected_text())
                                    .is_some()
                            },
                            cx,
                        )
                        .unwrap_or(false);
                    menu.menu_with_enable(
                        ts!("copy"),
                        TerminalCopy(terminal_id),
                        has_selection,
                    )
                    .when(!cfg!(target_family = "wasm"), |menu| {
                        menu.menu(ts!("paste"), TerminalPaste(terminal_id))
                    })
                    .menu(ts!("select_all"), TerminalSelectAll(terminal_id))
                    .menu(ts!("clear"), TerminalClear(terminal_id))
                    .separator()
                    .menu_with_enable(
                        ts!("add_context"),
                        TerminalAddContext(terminal_id),
                        has_selection,
                    )
                }))
            .widget()
    }
}

impl Focusable for TerminalDrawer {
    fn focus_handle(&self, _: &crate::session::ClientUi) -> Focus {
        self.focus_handle.clone()
    }
}

impl Component for TerminalDrawer {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.terminal_focused = self.focus_handle.is_focused(window);

        let metrics = window.fonts.measure("M", &terminal_font());
        self.cell_width = metrics.width.max(0.1);
        self.cell_height = (metrics.ascent + metrics.descent)
            .ceil()
            .max(TERMINAL_FONT_SIZE + 2.);
        let (mut terminals, active_id, active_split) = self
            .workspace_store
            .read(cx)
            .with_terminal_workspace_for(
                self.session_id.as_deref(),
                |workspace| {
                    (
                        workspace
                            .terminals
                            .iter()
                            .filter(|entry| {
                                self.alone
                                    .map_or(entry.in_drawer, |alone| alone == entry.id)
                            })
                            .map(|entry| (entry.id, entry.terminal.clone()))
                            .collect::<Vec<_>>(),
                        self.current_id(workspace),
                        workspace
                            .active_id
                            .filter(|_| self.alone.is_none())
                            .and_then(|id| workspace.split_for(id)),
                    )
                },
                cx,
            )
            .unwrap_or_default();
        if let Some(id) = self.alone {
            match terminals.first() {
                Some((_, terminal)) => self.alone_last = Some(terminal.clone()),
                None => terminals.extend(self.alone_last.clone().map(|last| (id, last))),
            }
        }

        if self
            .marked_text
            .as_ref()
            .is_some_and(|marked| Some(marked.terminal_id) != active_id)
        {
            self.marked_text = None;
        }

        let header = self
            .alone
            .is_none()
            .then(|| self.render_header(&terminals, active_id, window, cx));
        let running = terminals
            .iter()
            .any(|(id, terminal)| Some(*id) == active_id && !terminal.exited());
        let measured = self.body_size.clone();
        let bounds = Rc::new(std::cell::Cell::default());
        let state = self
            .marked_text
            .as_ref()
            .map(|marked| marked.editor.input_state())
            .unwrap_or_else(|| MarkedText::new(0).editor.input_state());
        let cursor = terminals
            .iter()
            .find(|(id, _)| Some(*id) == active_id)
            .and_then(|(_, terminal)| terminal.model().cursor());
        let editor = TerminalInput {
            terminal: active_id.filter(|_| running),
            state,
            bounds: bounds.clone(),
            grids: self.grid_bounds.clone(),
            cursor,
        };
        let owner = cx.owner();
        let body = self.render_split_body(&terminals, active_id, active_split, window, cx);

        kids!(
            crate::on_actions!(
                vstack()
                    .id(self.scene.id("terminal-scene"))
                    .full_min_h()
                    .font_family(TERMINAL_FONT_FAMILY)
                    .text_size(TERMINAL_FONT_SIZE),
                cx =>
                Self::on_terminal_copy,
                Self::on_terminal_paste,
                Self::on_terminal_select_all,
                Self::on_terminal_clear,
                Self::on_terminal_add_context,
                Self::on_overflow,
                Self::on_tab_menu,
            ),
            ..header,
            crate::material::accessible_clickable(
                block(),
                "terminal-content",
                Role::Terminal,
                t!("content"),
                cx,
            )
            .shortcuts(if running { RUNNING_CONTEXT } else { CONTEXT })
            .focus_target(&self.focus_handle)
            .element(editor)
            .on_key(cx.handler(Self::on_key))
            .on_input(false, move |event, _, _, cx| {
                if let Some(id) = active_id
                    && matches!(
                        event,
                        fuju::Event::Text(_)
                            | fuju::Event::Edit(_)
                            | fuju::Event::Preedit { .. }
                            | fuju::Event::Paste(_)
                            | fuju::Event::Focus(false)
                            | fuju::Event::Copy
                    )
                {
                    owner.update(cx, |drawer, cx| drawer.terminal_event(id, event, cx));
                }
            })
            .background(cx.theme().popover)
            .when(
                self.alone.is_some() && !crate::window_seam::window_is_compact(window, cx),
                |content| content.round_bottom(material::radius_card(cx)),
            )
            .grow_min_h()
            .on_layout(move |rect, _, _| {
                bounds.set(rect);
                measured.set(rect.size());
            })
            .child(body),
            ..crate::motion::shown_if(
                "terminal-key-bar-shown",
                should_show_terminal_key_bar(self.terminal_focused, cx),
                window,
                cx,
            )
            .map(|shown| shown.fold(self.key_bar.clone()))
        )
    }
}

fn split_glide(scene: &crate::motion::Epoch) -> crate::motion::resize_glide::ResizeGlide {
    crate::motion::resize_glide::ResizeGlide::new(
        "terminal-split-glide",
        crate::scene::Axis::Horizontal,
    )
    .in_scene(scene)
}

fn grid_point_and_side(
    x: f32,
    y: f32,
    cols: usize,
    rows: usize,
    cell_width: f32,
    cell_height: f32,
) -> ((usize, usize), SelectionSide) {
    let last_column = cols.saturating_sub(1);
    let mut column = (x / cell_width) as usize;
    let cell_x = x.max(0.) % cell_width;
    let mut side = if cell_x > cell_width / 2. {
        SelectionSide::Right
    } else {
        SelectionSide::Left
    };
    if column > last_column {
        column = last_column;
        side = SelectionSide::Right;
    }

    let bottommost_row = rows.saturating_sub(1) as i32;
    let mut row = (y / cell_height) as i32;
    if row > bottommost_row {
        row = bottommost_row;
        side = SelectionSide::Right;
    } else if y < 0. {
        side = SelectionSide::Left;
    }

    ((row.max(0) as usize, column.min(last_column)), side)
}

fn selection_drag_started(dx: f32, dy: f32) -> bool {
    dx.hypot(dy) > SELECTION_DRAG_THRESHOLD
}

pub(crate) fn terminal_font() -> fuju::Font {
    fuju::Font {
        family: TERMINAL_FONT_FAMILY.into(),
        size: TERMINAL_FONT_SIZE,
        ..Default::default()
    }
    .with_features([FontFeature::new(*b"liga", 0), FontFeature::new(*b"calt", 0)])
    .with_fallbacks(
        std::iter::once("Tcode Terminal Symbols")
            .chain(crate::i18n::cjk_fallback_families().iter().copied()),
    )
}

pub(crate) fn terminal_color(color: TerminalColor, palette: TerminalPalette) -> Color {
    match color {
        TerminalColor::Foreground | TerminalColor::Cursor => palette.foreground,
        TerminalColor::Background => palette.background,
        TerminalColor::Rgb { r, g, b } => {
            fuju::Color::hex((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into()
        }
        TerminalColor::Indexed(index) => {
            const ANSI: [u32; 16] = [
                0x1f2329, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xabb2bf,
                0x5c6370, 0xff616e, 0x7bc275, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
            ];
            if index < 16 {
                return fuju::Color::hex(ANSI[index as usize]).into();
            }
            if index < 232 {
                let n = index - 16;
                let component = |v: u8| if v == 0 { 0 } else { 55 + 40 * u32::from(v) };
                let r = component(n / 36);
                let g = component((n % 36) / 6);
                let b = component(n % 6);
                return fuju::Color::hex((r << 16) | (g << 8) | b).into();
            }
            let gray = 8 + 10 * u32::from(index - 232);
            fuju::Color::hex((gray << 16) | (gray << 8) | gray).into()
        }
    }
}

mod grid;
mod input;
mod mouse;
mod split;
mod toolbar;
pub(crate) use grid::*;
use input::*;

#[cfg(test)]
mod tests;
