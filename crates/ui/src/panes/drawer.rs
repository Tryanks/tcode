use crate::ui_prelude::*;
use std::cell::Cell;
use std::rc::Rc;

use crate::scene::Axis;
use crate::scene::Build as _;
use crate::session::{Focus, WeakModel};
use crate::widgets::split::{Pane, SplitState};
use fuju::Rect;
use tcode_core::ui::RightTab;

use super::ThreadPanel;
use crate::chat::ChatView;
use crate::diff::DiffPanel;
use crate::motion::resize_glide::{Panel, ResizeGlide};
use crate::preview_panel::PreviewPanel;
use crate::store::WorkspaceStore;
use crate::window_state::WindowState;

crate::shortcut::commands!(tcode_shell, [CloseRightPanel]);

pub(crate) const RIGHT_PANEL_CONTEXT: &str = "RightPanel";

const RIGHT_PANEL_WIDTH: f32 = 560.;

fn minimum_width(cx: &ClientUi) -> f32 {
    crate::material::PANEL_CONTENT_MIN_WIDTH
        + if crate::window_caption::client_decorated(cx) {
            crate::window_caption::CAPTION_CLUSTER_WIDTH
        } else {
            0.
        }
}

const CONVERSATION_MIN_WIDTH: f32 = crate::shell::PANE_MIN_WIDTH;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rest {
    Beside(f32),
    Cover,
}

pub(crate) fn panel_covers(pane: f32, cx: &ClientUi) -> bool {
    pane < (minimum_width(cx) + CONVERSATION_MIN_WIDTH)
}

fn beside_width(chosen: f32, pane: f32, cx: &ClientUi) -> f32 {
    chosen
        .min(pane - CONVERSATION_MIN_WIDTH)
        .max(minimum_width(cx))
        .min(pane)
}

fn rest_width(chosen: f32, pane: f32, cx: &ClientUi) -> Rest {
    if panel_covers(pane, cx) {
        Rest::Cover
    } else {
        Rest::Beside(beside_width(chosen, pane, cx))
    }
}

pub(crate) struct Drawer {
    pane: WeakModel<ThreadPanel>,
    pane_width: f32,
    store: Model<WorkspaceStore>,
    window_state: Model<WindowState>,
    browser: Model<PreviewPanel>,
    tabs: Option<Model<DiffPanel>>,
    preview: Rc<std::cell::RefCell<Option<Model<PreviewPanel>>>>,
    scene: crate::motion::Epoch,
    motion: crate::motion::owned::Owned,
    split: Model<SplitState>,
    glide: ResizeGlide,
    subject: Option<String>,
    handed_width: Option<(crate::session::ModelId, f32)>,
    laid_out: Option<f32>,
    focus: Focus,
    return_to: Option<Focus>,
    open: bool,
    drawn: bool,
    covering: bool,
}

struct PanelFrame {
    tab: RightTab,
    covers: bool,
    lift: f32,
    leaving: bool,
    subject: Option<String>,
}

pub(super) type Split = crate::width_frame::WidthFrame<Drawer>;

impl Component for Drawer {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let Some(pane) = self.pane.upgrade() else {
            return crate::empty();
        };
        let host = pane.read(cx).drawer_host();
        let conversation = ThreadPanel::conversation(&pane, window, cx);
        self.render_split(&host, conversation, self.pane_width, window, cx)
    }
}

impl Drawer {
    pub(super) fn in_pane(mut self, pane: WeakModel<ThreadPanel>) -> Self {
        self.pane = pane;
        self
    }

    pub(super) fn set_pane_width(&mut self, width: f32) {
        self.pane_width = width;
    }

    pub(super) fn preview(&self) -> Rc<std::cell::RefCell<Option<Model<PreviewPanel>>>> {
        self.preview.clone()
    }

    pub(crate) fn new(
        store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        browser: Model<PreviewPanel>,
        session_id: Option<&str>,
        cx: &mut ClientUi,
    ) -> Self {
        let scene = crate::motion::Epoch::default();
        scene.show(session_id);
        Self {
            pane: WeakModel::default(),
            pane_width: 0.,
            store,
            window_state,
            browser,
            tabs: None,
            preview: Rc::default(),
            motion: crate::motion::owned::Owned::in_scene(&scene),
            glide: ResizeGlide::new("right-panel-split", Axis::Horizontal).in_scene(&scene),
            scene,
            split: cx.model(|_| SplitState::default()),
            subject: None,
            handed_width: None,
            laid_out: None,
            focus: cx.focus_handle(),
            return_to: None,
            open: false,
            drawn: false,
            covering: false,
        }
    }
}

struct Host {
    session_id: Option<String>,
    chat: Model<ChatView>,
    focus: Focus,
    covered: bool,
    conversation: Rc<Cell<Rect>>,
}

impl Host {
    fn subject(&self, cx: &ClientUi) -> Option<String> {
        self.session_id.as_ref()?;
        self.chat.read(cx).drawer_subject().map(str::to_owned)
    }
}

impl ThreadPanel {
    fn drawer_host(&self) -> Host {
        Host {
            session_id: self.session_id.clone(),
            chat: self.chat.clone(),
            focus: self.focus_handle.clone(),
            covered: self.zoom.beneath,
            conversation: self.conversation.clone(),
        }
    }

    pub(crate) fn drawer_tabs(&mut self, cx: &mut ModelCx<Self>) -> Model<DiffPanel> {
        let host = self.drawer_host();
        self.drawer
            .update(cx, |drawer, cx| drawer.tabs_for(&host, cx))
    }

    pub(crate) fn drawer_preview(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Model<PreviewPanel> {
        let host = self.drawer_host();
        self.drawer
            .update(cx, |drawer, cx| drawer.preview_for(&host, window, cx))
    }

    pub(crate) fn select_compact_preview(
        &mut self,
        selected: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if !selected && self.preview.borrow().is_none() {
            return;
        }
        self.drawer_preview(window, cx).update(cx, |preview, cx| {
            preview.set_compact_panel_selected(selected, cx)
        });
    }

    pub(crate) fn release_preview(&mut self, cx: &mut ModelCx<Self>) {
        let preview = self.preview.borrow().clone();
        if let Some(preview) = preview {
            preview.update(cx, |preview, cx| preview.release_preview(cx));
        }
    }

    pub(crate) fn sync_preview(this: &Model<Self>, cx: &mut ClientUi) {
        let preview = this.read(cx).preview.borrow().clone();
        if let Some(preview) = preview {
            preview.update(cx, |preview, cx| preview.sync_visibility(cx));
        }
    }

    pub(super) fn set_preview_covered(&mut self, covered: bool, cx: &mut ModelCx<Self>) {
        let preview = self.preview.borrow().clone();
        if let Some(preview) = preview {
            PreviewPanel::set_covered(&preview, covered, cx);
        }
    }

    pub(super) fn conversation_bounds(&self) -> Rect {
        self.conversation.get()
    }

    pub(crate) fn set_drawer(&mut self, drawer: Drawer, cx: &mut ModelCx<Self>) {
        let drawer = cx.model(|_| drawer);
        self.seat(drawer, cx);
    }

    pub(crate) fn exchange_drawers(this: &Model<Self>, other: &Model<Self>, cx: &mut ClientUi) {
        let (ours, theirs) = (this.read(cx).drawer.clone(), other.read(cx).drawer.clone());
        this.update(cx, |pane, cx| pane.seat(theirs, cx));
        other.update(cx, |pane, cx| pane.seat(ours, cx));
    }

    fn seat(&mut self, drawer: Model<Drawer>, cx: &mut ModelCx<Self>) {
        let pane = cx.weak();
        drawer.update(cx, |drawer, _| drawer.pane = pane);
        self.preview = drawer.read(cx).preview();
        self.split = Split::new(
            drawer.downgrade(),
            |drawer: &mut Drawer, width| drawer.set_pane_width(width),
            cx,
        );
        self.drawer = drawer;
        cx.changed();
    }
}

impl Drawer {
    fn tabs_for(&mut self, host: &Host, cx: &mut ModelCx<Self>) -> Model<DiffPanel> {
        let subject = host.subject(cx);
        let lead = host
            .session_id
            .clone()
            .filter(|_| host.session_id != subject);
        let at_corner = host.chat.read(cx).at_window_corner();
        let tabs = self.tabs.get_or_insert_with(|| {
            let (store, window_state) = (self.store.clone(), self.window_state.clone());
            let scene = self.scene.clone();
            cx.model(|cx| {
                let mut tabs = DiffPanel::new(store, window_state, subject.clone(), cx);
                tabs.share_scene(&scene, cx);
                tabs
            })
        });
        let tabs = tabs.clone();
        DiffPanel::set_session(&tabs, subject, cx);
        DiffPanel::set_lead(&tabs, lead, cx);
        DiffPanel::set_at_window_corner(&tabs, at_corner, cx);
        tabs
    }

    fn preview_for(
        &mut self,
        host: &Host,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Model<PreviewPanel> {
        let subject = host.subject(cx);
        let at_corner = host.chat.read(cx).at_window_corner();
        let existing = self.preview.borrow().clone();
        let preview = match existing {
            Some(preview) => preview,
            None => {
                let preview = self.browser.clone().update(cx, |browser, cx| {
                    browser.for_pane(subject.clone(), window, cx)
                });
                preview.update(cx, |preview, _| preview.share_scene(&self.scene));
                *self.preview.borrow_mut() = Some(preview.clone());
                preview
            }
        };
        PreviewPanel::set_session(&preview, subject, cx);
        PreviewPanel::set_at_window_corner(&preview, at_corner, cx);
        PreviewPanel::set_covered(&preview, host.covered, cx);
        preview
    }
    fn render_split(
        &mut self,
        host: &Host,
        conversation: impl IntoWidget,
        pane_width: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let new_scene = self.scene.show(host.session_id.as_deref());
        let subject = host.subject(cx);
        if std::mem::replace(&mut self.subject, subject.clone()) != subject
            && self.open
            && !new_scene
        {
            self.scene.restart();
        }
        if let Some(tabs) = &self.tabs {
            DiffPanel::set_session(tabs, subject.clone(), cx);
        }
        if self.preview.borrow().is_some() {
            self.preview_for(host, window, cx);
        }
        let handed = (host.chat.id(), pane_width);
        if self.handed_width.replace(handed) != Some(handed) {
            ChatView::set_pane_width(&host.chat, pane_width, cx);
        }
        let store = self.store.clone();
        let panel = store.read(cx).panel_state_for(subject.as_deref());
        let panel_open = panel.right_panel_open;
        let right_tab = panel.right_tab;
        let expanded = panel.right_panel_expanded;

        let chosen = crate::device::DevicePreferences::right_panel_width(cx)
            .map_or(RIGHT_PANEL_WIDTH, |width| width as f32);
        let rest = rest_width(chosen, pane_width, cx);
        let covering = rest == Rest::Cover;
        let motion = self.motion.clone();
        let slide = motion.transition(
            "right-panel-in",
            if panel_open { 1f32 } else { 0. },
            window,
            cx,
        );
        let cover = motion.transition(
            "right-panel-cover",
            if covering { 1f32 } else { 0. },
            window,
            cx,
        );
        let expand = motion.transition(
            "right-panel-expand",
            if expanded { 1f32 } else { 0. },
            window,
            cx,
        );
        let docked = beside_width(chosen, pane_width, cx);
        let room = docked * (1. - cover);
        let lift = cover.max(expand);
        let panel_width = docked + (pane_width - docked) * lift;

        let glide = self.glide.sample(
            &[Panel::flex(true), Panel::sized(room, panel_open)],
            true,
            &self.split,
            window,
            cx,
        );
        let drawn = panel_open || glide.mounted(1) || (cover > 0. && slide > 0.);
        let leaving = !panel_open && drawn;

        let was_open = std::mem::replace(&mut self.open, panel_open);
        let was_covering = std::mem::replace(&mut self.covering, covering);
        if new_scene {
            self.return_to = None;
        } else if panel_open && !was_open {
            if !self.focus.contains_focused(window, cx) {
                self.return_to = window.focused(cx);
            }
            if covering {
                self.focus.focus(window, cx);
            }
        } else if !panel_open
            && was_open
            && let Some(previous) = self.return_to.take()
            && self.focus.contains_focused(window, cx)
        {
            previous.focus(window, cx);
        } else if panel_open && covering && !was_covering {
            if host.focus.contains_focused(window, cx) && !self.focus.contains_focused(window, cx) {
                self.return_to = window.focused(cx);
                self.focus.focus(window, cx);
            }
        } else if panel_open
            && !covering
            && was_covering
            && self.focus.is_focused(window)
            && let Some(previous) = self.return_to.take()
        {
            previous.focus(window, cx);
        }
        let was_drawn = std::mem::replace(&mut self.drawn, drawn);
        if !drawn && host.session_id != subject {
            host.chat.update(cx, |chat, _| chat.release_drawer_agent());
        }
        if was_drawn && !drawn {
            if let Some(tabs) = &self.tabs {
                tabs.update(cx, |tabs, cx| tabs.release(cx));
            }
            if !new_scene {
                self.scene.restart();
                window.request_animation_frame();
                let preview = self.preview.borrow().clone();
                if let Some(preview) = preview {
                    preview.update(cx, |preview, cx| preview.release_page(cx));
                }
            }
        }

        let moved = drawn && self.laid_out.replace(room) != Some(room);
        if !drawn {
            self.laid_out = None;
        }
        if moved && glide.size(1).is_none() {
            self.split.update(cx, |state, _| state.clear());
        }

        let panel = drawn.then(|| {
            let open_docked = match glide.size(1) {
                Some(size) => size / docked.max(1.),
                None if panel_open => 1.,
                None => 0.,
            };
            let docked_away = panel_width * (1. - open_docked);
            let covering_away = panel_width * (1. - slide);
            let away = docked_away + (covering_away - docked_away) * cover;
            let panel = self.render_panel(
                host,
                PanelFrame {
                    tab: right_tab,
                    covers: expanded || covering,
                    lift,
                    leaving,
                    subject,
                },
                window,
                cx,
            );
            let fills_slot = glide.size(1).is_none() && cover == 0. && expand == 0.;
            block()
                .absolute()
                .top(0.0)
                .fill_height()
                .map_view(|this| match fills_slot {
                    true => this.left(0.0).right(0.0),
                    false => this.right(0. - away).width(panel_width),
                })
                .child(panel)
        });
        let slot = panel.map(|panel| {
            let at_rest = if moved || cover > 0. {
                room..room
            } else {
                let least = minimum_width(cx);
                least..(pane_width - CONVERSATION_MIN_WIDTH).max(least)
            };
            Pane::new(
                glide.range(1, at_rest),
                kids!(block().fill(), glide.hold(1, block()), panel),
            )
            .preferred(room)
        });
        let edge_cover = (drawn && (expanded || expand > 0. || cover > 0.)).then(|| {
            block()
                .absolute()
                .top(0.0)
                .left(pane_width - glide.size(1).unwrap_or(room) - 5.)
                .width(10.)
                .fill_height()
                .intercept_pointer()
        });
        let conversation_bounds = host.conversation.clone();
        let conversation = block()
            .dbg("pane-conversation")
            .fill()
            .on_layout(move |painted, _, _| conversation_bounds.set(painted))
            .child(conversation);
        let chat_min = (pane_width - room).min(CONVERSATION_MIN_WIDTH);
        let group = crate::widgets::split::Split::new(
            "right-panel-split",
            crate::scene::Axis::Horizontal,
            &self.split,
            Pane::new(
                glide.range(0, chat_min..f32::MAX),
                glide.hold(0, conversation),
            ),
            slot,
        )
        .overlay_second()
        .on_reset(|state, cx| {
            state.update(cx, |state, cx| {
                state.clear();
                cx.changed();
            });
            crate::device::DevicePreferences::set_right_panel_width(None, cx);
        })
        .on_resize(move |state, cx| {
            if !expanded
                && !covering
                && let Some(width) = state.read(cx).sizes().get(1)
            {
                let width = (*width).round() as u32;
                crate::device::DevicePreferences::set_right_panel_width(Some(width), cx);
            }
        });
        kids!(block().fill(), group, ..edge_cover).widget()
    }

    fn render_panel(
        &mut self,
        host: &Host,
        frame: PanelFrame,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let fade = self
            .motion
            .layers(
                "right-panel-body",
                usize::from(frame.tab == RightTab::Preview),
                2,
                window,
                cx,
            )
            .fill();
        let mut layers: Vec<(usize, Widget)> = Vec::new();
        if fade.shows(0) {
            layers.push((0, self.tabs_for(host, cx).widget()));
        }
        if fade.shows(1) {
            layers.push((1, self.preview_for(host, window, cx).widget()));
        }
        let content = block()
            .id(self.scene.id("right-panel-scene"))
            .fill()
            .child(fade.render(layers).fill());
        let closing = self.store.downgrade();
        let subject = frame.subject;
        kids!(crate::material::lifting_panel(
            block().id("right-panel"),
            crate::material::Side::Right,
            frame.lift,
            cx,
        )
        .dbg("right-panel")
        .fill()
        .role(fuju::Role::Complementary)
        .tab_scope(&self.focus)
        .when(frame.covers, |panel| panel.shortcuts(RIGHT_PANEL_CONTEXT))
        .on_action(move |_: &CloseRightPanel, _, cx| {
            _ = closing.update(cx, |store, cx| {
                store.close_right_panel_for(subject.as_deref(), cx)
            });
        })
        .intercept_pointer(), content, if frame.leaving => crate::motion::shield())
        .widget()
    }
}
