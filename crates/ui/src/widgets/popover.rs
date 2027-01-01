use crate::material;
use crate::motion::PresencePhase;
use crate::motion::STEP;
use crate::scene::Focusable;
use crate::scene::{Anchor, Control, PointerButton, Skin};
use crate::session::Focus;
use crate::session::Task;
use crate::ui_prelude::*;
use crate::widgets::Button;
use fuju::Role;

use crate::scene::Decorate as _;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub struct PopoverState {
    open: bool,
    focus: Focus,
    target: Option<Focus>,
    previous: Option<crate::session::WeakFocus>,
    changed: Option<super::ToggleHandler>,
}

impl Focusable for PopoverState {
    fn focus_handle(&self, _: &ClientUi) -> Focus {
        self.focus.clone()
    }
}

impl PopoverState {
    fn new(open: bool, cx: &mut ModelCx<Self>) -> Self {
        Self {
            open,
            focus: cx.focus_handle(),
            target: None,
            previous: None,
            changed: None,
        }
    }
    fn is_open(&self) -> bool {
        self.open
    }
    fn sync_open(&mut self, open: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            self.previous = window.focused(cx).map(|f| f.downgrade());
            self.target
                .as_ref()
                .unwrap_or(&self.focus)
                .focus(window, cx);
        } else if self.focus.contains_focused(window, cx) {
            match self
                .previous
                .take()
                .and_then(|f| f.upgrade())
                .filter(|f| f.target().is_some())
            {
                Some(f) => f.focus(window, cx),
                None => window.blur(cx),
            }
        }
        cx.changed();
    }
    pub(crate) fn dismiss(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.open {
            self.toggle_open(window, cx);
        }
    }
    fn toggle_open(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let open = !self.open;
        self.sync_open(open, window, cx);
        if let Some(notify) = self.changed.clone() {
            cx.queue(move |w, cx| notify(&open, w, cx));
        }
    }
}

pub(crate) fn anchored(anchor: Anchor, active: bool) -> fuju::PopupOptions {
    let side = match anchor {
        Anchor::TopLeft | Anchor::TopRight => fuju::Side::Bottom,
        Anchor::BottomLeft | Anchor::BottomRight => fuju::Side::Top,
    };
    let align = match anchor {
        Anchor::TopLeft | Anchor::BottomLeft => fuju::PopupAlign::Start,
        Anchor::TopRight | Anchor::BottomRight => fuju::PopupAlign::End,
    };
    fuju::PopupOptions {
        align,
        gap: 4.,
        margin: 8.,
        ..crate::overlay::floating(
            if active {
                fuju::PopupMode::NonModal
            } else {
                fuju::PopupMode::Passive
            },
            fuju::Placement::Parent(side),
        )
    }
}

pub struct Popover {
    id: ViewKey,
    sheet_title: Option<SmolStr>,
    anchor: Anchor,
    default_open: bool,
    open: Option<bool>,
    tracked_focus: Option<Focus>,
    trigger: Option<TriggerBuilder>,
    content: Option<ContentBuilder>,
    children: Vec<Widget>,
    style: Skin,
    mouse_button: PointerButton,
    overlay_closable: bool,
    spares: Option<Spares>,
    appearance: bool,
    hover: bool,
    on_open_change: Option<super::ToggleHandler>,
}

type TriggerBuilder = Box<dyn FnOnce(bool, Option<SheetToggle>, &Surface, &ClientUi) -> Widget>;
pub(crate) type SheetToggle = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;
type Spares = Rc<dyn Fn(fuju::Point, &ClientUi) -> bool>;
type ContentBuilder =
    Box<dyn FnOnce(&mut PopoverState, &mut Surface, &mut ModelCx<PopoverState>) -> Widget>;

impl Popover {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        Self {
            id: id.into(),
            sheet_title: None,
            anchor: Anchor::TopLeft,
            default_open: false,
            open: None,
            tracked_focus: None,
            trigger: None,
            content: None,
            children: Vec::new(),
            style: Skin::default(),
            mouse_button: PointerButton::Primary,
            overlay_closable: true,
            spares: None,
            appearance: true,
            hover: false,
            on_open_change: None,
        }
    }
    crate::builders!(into => pub anchor(impl Into<Anchor>));
    pub fn bottom_sheet(mut self, title: impl Into<SmolStr>) -> Self {
        self.sheet_title = Some(title.into());
        self
    }
    pub fn bottom_sheet_if(self, compact: bool, title: impl Into<SmolStr>) -> Self {
        if compact {
            self.bottom_sheet(title)
        } else {
            self
        }
    }
    pub fn trigger_opt(self, trigger: Option<super::Button>) -> Self {
        match trigger {
            Some(trigger) => self.trigger(trigger),
            None => self,
        }
    }
    crate::builders!(val => pub mouse_button(PointerButton), pub default_open(bool), pub overlay_closable(bool), pub appearance(bool));
    crate::builders!(some => pub open(bool));
    crate::builders!(set => pub open_on_hover: hover = true);
    crate::builders!(rc => pub on_open_change(impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static));
    // upstream: #1340
    pub(crate) fn spares(
        mut self,
        spares: impl Fn(fuju::Point, &ClientUi) -> bool + 'static,
    ) -> Self {
        self.spares = Some(Rc::new(spares));
        self
    }
    pub fn track_focus(mut self, focus: &Focus) -> Self {
        self.tracked_focus = Some(focus.clone());
        self
    }
    pub fn trigger(mut self, trigger: super::Button) -> Self {
        self.trigger = Some(Box::new(move |open, toggle, _, _| {
            let trigger = trigger.expanded(open);
            match toggle {
                Some(toggle) => trigger.press_action(toggle).widget(),
                None => trigger.widget(),
            }
        }));
        self
    }
    pub(crate) fn trigger_with(
        mut self,
        trigger: impl FnOnce(bool, Option<SheetToggle>, &Surface, &ClientUi) -> Widget + 'static,
    ) -> Self {
        self.trigger = Some(Box::new(trigger));
        self
    }
    pub fn content<F, E>(mut self, builder: F) -> Self
    where
        F: FnOnce(&mut PopoverState, &mut Surface, &mut ModelCx<PopoverState>) -> E + 'static,
        E: IntoWidget,
    {
        self.content = Some(Box::new(move |state, window, cx| {
            builder(state, window, cx).widget()
        }));
        self
    }
}

impl Container for Popover {
    fn children_mut(&mut self) -> &mut Vec<crate::scene::Widget> {
        &mut self.children
    }
}
crate::impl_styled!(Popover => style);

impl Control for Popover {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        if self.sheet_title.is_some() {
            return self.render_sheet(window, cx);
        }
        if self.hover {
            return self.render_hover(window, cx);
        }

        let model = window.local(self.id.clone(), cx, |_, cx| {
            PopoverState::new(self.default_open, cx)
        });
        model.update(cx, |state, cx| {
            state.target = self.tracked_focus;
            state.changed = self.on_open_change;
            if let Some(open) = self.open {
                state.sync_open(open, window, cx);
            }
        });
        let open = model.read(cx).is_open();
        let focus = model.read(cx).focus.clone();
        let shown = window.remember::<Rc<Cell<bool>>>((self.id.clone(), "visible"));
        let presence = (open || shown.get())
            .then(|| crate::motion::appear((self.id.clone(), "presence"), open, window, cx));
        let leaving = !open && presence.is_some_and(|p| p.phase == PresencePhase::Exiting);
        shown.set(open || leaving);
        let owner = model.clone();
        let toggle: SheetToggle =
            Rc::new(move |w, cx| owner.update(cx, |s, cx| s.toggle_open(w, cx)));
        let primary = self.mouse_button == PointerButton::Primary;
        let trigger = self.trigger.map(|trigger| {
            let click = toggle.clone();
            let confirm = toggle.clone();
            block()
                .id("popover-trigger")
                .shortcuts("Popover")
                .on_action(move |_: &crate::shortcut::Confirm, w, cx| confirm(w, cx))
                .when(primary, |el| el.on_activate(move |_, w, cx| click(w, cx)))
                .when(!primary, |el| {
                    el.on_press(
                        self.mouse_button,
                        clone_move!(toggle=>move |_,w,cx|{
                            toggle(w,cx);
                            cx.stop_propagation();
                        }),
                    )
                })
                .child(trigger(open, primary.then_some(toggle), window, cx))
        });
        let mut root = block().id(self.id).children(trigger);
        if open || leaving {
            let content = self
                .content
                .map(|builder| model.update(cx, |state, cx| builder(state, window, cx)));
            if open && self.overlay_closable {
                let spared = self.spares;
                let close = model.clone();
                root = root.on_press_outside(move |event, w, cx| {
                    if spared
                        .as_ref()
                        .is_some_and(|spare| spare(event.position, cx))
                    {
                        return;
                    }
                    crate::overlay::dismiss_outside(w, cx);
                    close.update(cx, |state, cx| state.dismiss(w, cx));
                });
            }
            let panel = surface(self.appearance, presence.map_or(1., |v| v.progress), cx)
                .refine_style(&self.style)
                .focus_target(&focus)
                .on_key(move |key, w, cx| {
                    if key.key == "Escape" {
                        model.update(cx, |state, cx| state.dismiss(w, cx));
                        cx.stop_propagation();
                    }
                })
                .children(content)
                .children(self.children);
            root = root.child(
                block()
                    .id("content")
                    .popup(anchored(self.anchor, open))
                    .child(panel),
            );
        }
        root.widget()
    }
}

const HOVER_OPEN_DELAY: Duration = Duration::from_millis(600);
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(300);

#[derive(Default)]
struct HoverIntent {
    open: bool,
    on_trigger: bool,
    on_content: bool,
    epoch: usize,
    task: Option<Task<()>>,
    on_open_change: Option<super::ToggleHandler>,
}

impl HoverIntent {
    fn hover_trigger(&mut self, hovering: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.on_trigger = hovering;
        if hovering {
            self.schedule(true, window, cx);
        } else if !self.on_content {
            self.schedule(false, window, cx);
        }
    }

    fn hover_content(&mut self, hovering: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.on_content = hovering;
        if hovering {
            self.epoch += 1;
            self.task = None;
        } else if !self.on_trigger {
            self.schedule(false, window, cx);
        }
    }

    fn schedule(&mut self, open: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        let delay = if open {
            HOVER_OPEN_DELAY
        } else {
            HOVER_CLOSE_DELAY
        };
        self.task = Some(cx.spawn_in_after(window, delay, move |this, window, cx| {
            let stays = open || (!this.on_trigger && !this.on_content);
            if this.epoch == epoch && stays && this.open != open {
                this.open = open;
                cx.changed();
                if let Some(callback) = this.on_open_change.clone() {
                    callback(&open, window, cx);
                }
            }
        }));
    }
}

impl Popover {
    fn render_hover(self, window: &mut Surface, cx: &mut ClientUi) -> Widget {
        let intent = window.local((self.id.clone(), "hover"), cx, |_, _| {
            HoverIntent::default()
        });
        intent.update(cx, |intent, _| intent.on_open_change = self.on_open_change);
        let open = intent.read(cx).open;
        let shown = window
            .local((self.id.clone(), "shown"), cx, |_, _| {
                Rc::new(Cell::new(false))
            })
            .read(cx)
            .clone();
        let presence = (open || shown.get())
            .then(|| crate::motion::appear((self.id.clone(), "presence"), open, window, cx));
        let leaving =
            !open && presence.is_some_and(|presence| presence.phase == PresencePhase::Exiting);
        shown.set(open || leaving);
        let progress = presence.map_or(1., |presence| presence.progress);
        let hoverable = !crate::window_seam::is_mobile(cx);
        let trigger = block()
            .id("hover-trigger")
            .children(self.trigger.map(|trigger| trigger(open, None, window, cx)))
            .when(hoverable, |trigger| {
                trigger.on_hover(window.listener_for(&intent, |intent, hovered, window, cx| {
                    intent.hover_trigger(*hovered, window, cx)
                }))
            });
        let id = self.id.clone();
        let popup = block().id(self.id).child(trigger);
        if !open && !leaving {
            return popup.widget();
        }
        let state = window.local((id, "hover-content"), cx, |_, cx| {
            PopoverState::new(false, cx)
        });
        let content = self
            .content
            .map(|builder| state.update(cx, |state, cx| builder(state, window, cx)));
        let surface = kids!(
            surface(self.appearance, progress, cx),
            ..content,
            ..self.children
        )
        .refine_style(&self.style)
        .when(open && hoverable, |surface| {
            surface.on_hover(window.listener_for(&intent, |intent, hovered, window, cx| {
                intent.hover_content(*hovered, window, cx)
            }))
        })
        .child_if(leaving, || block().fill_abs());
        popup
            .child(
                block()
                    .id("content")
                    .popup(anchored(self.anchor, open))
                    .child(surface),
            )
            .widget()
    }
}

fn surface(appearance: bool, progress: f32, cx: &ClientUi) -> crate::scene::Block {
    if appearance {
        material::overlay_contour(crate::scene::vstack(), cx)
            .pad(4.0)
            .round(material::radius_overlay(cx))
    } else {
        crate::scene::vstack()
    }
    .id("tcode-popover-content")
    .opacity(progress)
    .top(crate::motion::lift(progress))
}

impl Popover {
    fn render_sheet(self, window: &mut Surface, cx: &mut ClientUi) -> Widget {
        let state = window.local(self.id.clone(), cx, |_, cx| {
            PopoverState::new(self.default_open, cx)
        });
        state.update(cx, |state, cx| {
            state.target = self.tracked_focus;
            state.changed = self.on_open_change;
            if let Some(open) = self.open {
                state.sync_open(open, window, cx);
            }
        });
        let closable = self.overlay_closable;
        let open = state.read(cx).is_open();
        let parent = window.current_view();
        let close = state.clone();
        let binding = crate::overlay::bind_sheet(
            self.id.clone(),
            state.read(cx).focus_handle(cx),
            open,
            move |window, cx| {
                close.update(cx, |state, cx| state.dismiss(window, cx));
                cx.invalidate(parent);
            },
            window,
            cx,
        );
        let drag = binding.read(cx);
        let drag_progress = crate::edge_back::settle(
            (self.id.clone(), "edge-offset"),
            drag.progress,
            drag.dragging,
            window,
            cx,
        );
        let presence = crate::motion::Presence::new(ss!("{:?}-sheet", self.id), open)
            .transition(crate::motion::Curve::new(STEP))
            .sample(window, cx);
        let progress = presence.progress;
        let toggle: SheetToggle = Rc::new(clone_move!(state => move |window, cx| {
            state.update(cx, |state, cx| state.toggle_open(window, cx));
            cx.invalidate(parent);
        }));
        let mut root = block()
            .id(self.id)
            .on_activate(clone_move!(toggle => move |_, window, cx| {
                cx.stop_propagation();
                toggle(window, cx)
            }))
            .when_some(self.trigger, |el, trigger| {
                el.child(trigger(open, Some(toggle), window, cx))
            });
        if presence.should_render() && (open || progress > 0.) {
            let viewport = window.viewport_size();
            let insets = crate::window_seam::content_insets_gliding("sheet-seam", None, window, cx);
            let max_height = crate::overlay::sheet_max_height(&insets, window);
            let chrome_height = material::SHEET_GRABBER_HEIGHT + material::SHEET_TITLE_HEIGHT + 1.;
            let close = state.clone();
            let focus = state.read(cx).focus_handle(cx);
            let content = self
                .content
                .map(|content| state.update(cx, |state, cx| content(state, window, cx)));
            let surface = kids!(
                material::sheet_contour(crate::scene::vstack(), cx)
                    .id_dbg("touch-picker-sheet")
                    .role(Role::Group)
                    .aria_label(self.sheet_title.clone().unwrap_or_default())
                    .opacity(progress)
                    .width(viewport.width)
                    .max_width(viewport.width)
                    .fixed()
                    .max_height(max_height + insets.bottom)
                    .pad_bottom(insets.bottom)
                    .pad_left(insets.left)
                    .pad_right(insets.right)
                    .fg(cx),
                material::sheet_grabber(cx),
                kids!(
                    crate::scene::hstack()
                        .height(material::SHEET_TITLE_HEIGHT)
                        .fixed()
                        .pad_x(material::COMPACT_PAGE_INSET)
                        .items_center()
                        .text_body(true, cx),
                    block()
                        .grow_min()
                        .text_title(cx)
                        .clip()
                        .children(self.sheet_title.map(super::fade_text)),
                    Button::new("touch-picker-close")
                        .text()
                        .touch(true)
                        .label(tr!("mobile.cancel"))
                        .on_activate(move |_, window, cx| {
                            close.update(cx, |state, cx| state.dismiss(window, cx));
                            cx.invalidate(parent);
                        })
                ),
                material::faded_hairline(cx),
                kids!(
                    block()
                        .id_dbg("touch-picker-content")
                        .fill_width()
                        .max_height((max_height - chrome_height).max(0.))
                        .overflow_y_scroll_area()
                        .pad(material::COMPACT_PAGE_INSET),
                    ..content,
                    ..self.children
                )
            );
            let request_close = state.clone();
            root = root.child(crate::overlay::modal(
                focus,
                open,
                closable,
                Rc::new(move |window, cx| {
                    request_close.update(cx, |state, cx| state.dismiss(window, cx));
                    cx.invalidate(parent);
                }),
                block()
                    .id_dbg("touch-picker-backdrop")
                    .fill_abs()
                    .background(material::scrim(progress * (1. - drag_progress), cx)),
                crate::overlay::sheet_anchor(binding, drag_progress, progress, window, cx)
                    .child(surface),
            ));
        }
        root.widget()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Component;
    use crate::test_frames::TestPage;
    use std::cell::Cell;

    struct SheetHarness(Rc<Cell<usize>>);
    impl Component for SheetHarness {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let selected = self.0.clone();
            block().fill().vertical().justify_end().child(
                block().height(44.).fill_width().clip().child(
                    Popover::new("sheet-test")
                        .bottom_sheet("Model")
                        .default_open(false)
                        .trigger(
                            crate::widgets::button::Button::new("trigger")
                                .label("Model")
                                .test_id(|| "sheet-trigger".into()),
                        )
                        .content(move |_, _, _| {
                            block()
                                .id("sheet-option")
                                .test_id(|| "sheet-option".into())
                                .height(48.)
                                .fill_width()
                                .child("Choose")
                                .on_activate(move |_, _, _| selected.set(selected.get() + 1))
                        }),
                ),
            )
        }
    }

    #[derive(Clone, Copy)]
    enum Kind {
        Popover,
        Sheet,
        Dropdown,
    }
    struct OutsideHarness {
        kind: Kind,
        clicks: Rc<Cell<usize>>,
        releases: Rc<Cell<usize>>,
    }
    impl Component for OutsideHarness {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            use crate::widgets::menu::DropdownMenu as _;
            let button = crate::widgets::Button::new("open")
                .label("Open")
                .test_id(|| "outside-trigger".into());
            let trigger = match self.kind {
                Kind::Dropdown => button
                    .dropdown_menu(|menu, _, _| menu.menu("Choose", crate::shortcut::Cancel))
                    .widget(),
                kind => Popover::new("outside-popover")
                    .when(matches!(kind, Kind::Sheet), |popover| {
                        popover.bottom_sheet("Choose")
                    })
                    .trigger(button)
                    .content(|_, _, _| block().size(60.).child("Option"))
                    .widget(),
            };
            let clicks = self.clicks.clone();
            let releases = self.releases.clone();
            block().fill().child(trigger).child(
                block()
                    .id("outside-target")
                    .absolute()
                    .top(300.)
                    .left(280.)
                    .size(60.)
                    .test_id(|| "outside-target".into())
                    .on_release_pointer(PointerButton::Primary, move |_, _, _| {
                        releases.set(releases.get() + 1)
                    })
                    .on_activate(move |_, _, _| clicks.set(clicks.get() + 1)),
            )
        }
    }

    #[test]
    fn all_popovers_consume_dismissal_release_even_after_redraw() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        for kind in [Kind::Popover, Kind::Sheet, Kind::Dropdown] {
            for redraw in [false, true] {
                let clicks = Rc::new(Cell::new(0));
                let releases = Rc::new(Cell::new(0));
                let (_, cx) = cx.mount({
                    let clicks = clicks.clone();
                    let releases = releases.clone();
                    move |_, _| OutsideHarness {
                        kind,
                        clicks,
                        releases,
                    }
                });
                cx.resize(fuju::Size::new(393., 852.));
                cx.update(|window, cx| window.draw(cx).clear(cx));
                let trigger = cx.bounds("outside-trigger").unwrap().center();
                cx.click_at(trigger, Default::default());
                cx.update(|window, cx| window.draw(cx).clear(cx));
                cx.update(|window, cx| window.draw(cx).clear(cx));
                let position = cx.bounds("outside-target").unwrap().center();
                cx.event(crate::scene::Pointer {
                    button: PointerButton::Primary,
                    position,
                    click_count: 1,
                    ..Default::default()
                });
                if redraw {
                    cx.update(|window, cx| window.draw(cx).clear(cx));
                }
                cx.event(crate::scene::Pointer {
                    button: PointerButton::Primary,
                    position,
                    click_count: 1,
                    ..Default::default()
                });
                assert_eq!(clicks.get(), 0);
                assert_eq!(
                    releases.get(),
                    0,
                    "dismissed popup must retain its release guard"
                );
                crate::test_frames::draw_settled(cx);
                cx.click_at(position, Default::default());
                assert_eq!(clicks.get(), 1);
                assert_eq!(releases.get(), 1);
            }
        }
    }

    #[test]
    fn a_dismissal_without_a_press_leaves_the_next_click_alone() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        let clicks = Rc::new(Cell::new(0));
        let releases = Rc::new(Cell::new(0));
        let (_, cx) = cx.mount({
            let clicks = clicks.clone();
            let releases = releases.clone();
            move |_, _| OutsideHarness {
                kind: Kind::Sheet,
                clicks,
                releases,
            }
        });
        cx.resize(fuju::Size::new(393., 852.));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = cx.bounds("outside-trigger").unwrap().center();
        cx.click_at(trigger, Default::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.bounds("touch-picker-sheet").is_some());

        cx.keys("escape");
        crate::test_frames::draw_settled(cx);
        assert!(cx.bounds("touch-picker-sheet").is_none());

        let position = cx.bounds("outside-target").unwrap().center();
        cx.click_at(position, Default::default());
        assert_eq!((clicks.get(), releases.get()), (1, 1));
    }

    #[test]
    fn bottom_sheet_options_receive_clicks_above_the_backdrop() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        let selected = Rc::new(Cell::new(0));
        let (_, window) = cx.mount({
            let selected = selected.clone();
            move |_, _| SheetHarness(selected)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = window.bounds("sheet-trigger").expect("trigger");
        window.click_at(trigger.center(), fuju::Modifiers::default());
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            selected.get(),
            0,
            "opening must not select an overlapping option"
        );
        let bounds = window
            .bounds("sheet-option")
            .expect("sheet option is laid out");
        window.click_at(bounds.center(), fuju::Modifiers::default());
        assert_eq!(selected.get(), 1);
    }

    type SheetContent = Rc<dyn Fn(&mut Surface, &mut ClientUi) -> crate::scene::Widget>;

    fn tall(height: f32) -> SheetContent {
        Rc::new(move |_, _| block().height(height).fill_width().widget())
    }

    struct CoveredHarness {
        scroll: crate::scene::Scroller,
        menus: Rc<Cell<usize>>,
        sheet_content: SheetContent,
    }
    impl Component for CoveredHarness {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            use crate::widgets::menu::ContextMenuExt as _;
            let (menus, sheet_content) = (self.menus.clone(), self.sheet_content.clone());
            block()
                .fill()
                .child(
                    block()
                        .id("covered-scroller")
                        .fill()
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                        .child(
                            block()
                                .id("covered-row")
                                .height(1000.)
                                .fill_width()
                                .context_menu(move |menu, _, _| {
                                    menus.set(menus.get() + 1);
                                    menu.menu("Copy", crate::shortcut::Cancel)
                                })
                                .touch(true),
                        ),
                )
                .child(
                    block()
                        .absolute()
                        .inset(0.0)
                        .child(crate::widgets::scrollbar::Scrollbar::vertical(&self.scroll)),
                )
                .child(
                    block().absolute().top(0.0).left(0.0).child(
                        Popover::new("covering-sheet")
                            .bottom_sheet("Model")
                            .trigger(
                                crate::widgets::button::Button::new("trigger")
                                    .label("Model")
                                    .test_id(|| "sheet-trigger".into()),
                            )
                            .content(move |_, window, cx| sheet_content(window, cx)),
                    ),
                )
        }
    }

    fn covered_phone(
        sheet_content: SheetContent,
        cx: &mut TestPage,
    ) -> (
        crate::scene::Scroller,
        Rc<Cell<usize>>,
        &mut crate::test_frames::Driver,
    ) {
        cx.update(crate::test_client::init);
        cx.update(crate::window_seam::force_mobile_layout);
        let scroll = crate::scene::Scroller::new();
        let menus = Rc::new(Cell::new(0));
        let (_, cx) = crate::test_client::add_root_view(cx, {
            let (scroll, menus) = (scroll.clone(), menus.clone());
            move |_, cx| {
                cx.model(|_| CoveredHarness {
                    scroll,
                    menus,
                    sheet_content,
                })
            }
        });
        crate::test_frames::resize_phone(cx);
        crate::test_frames::draw_settled(cx);
        (scroll, menus, cx)
    }

    fn drag(cx: &mut crate::test_frames::Driver, id: u64, x: f32, ys: &[f32]) {
        use fuju::Touch::{End, Move, Start};
        let last = ys.len() - 1;
        for (index, y) in ys.iter().enumerate() {
            let phase = if index == 0 { Start } else { Move };
            crate::test_frames::touch(cx, id, phase, fuju::Point::new(x, (*y)));
            if index == last {
                crate::test_frames::touch(cx, id, End, fuju::Point::new(x, (*y)));
            } else {
                cx.advance(Duration::from_millis(16));
            }
        }
    }

    #[test]
    fn a_sheet_keeps_touches_from_what_it_covers() {
        let cx = &mut crate::test_frames::TestPage::new();
        use crate::test_frames::{click, draw, draw_settled, long_press_at};
        let (scroll, menus, cx) = covered_phone(tall(500.), cx);
        let drag_the_thumb = |cx: &mut crate::test_frames::Driver| {
            scroll.set_offset(fuju::Point::new(0., -60.));
            draw(cx);
            draw(cx);
            drag(cx, 1, 388., &[600., 630.]);
            scroll.offset().y
        };
        let row = fuju::Point::new(200., 700.);

        assert!(drag_the_thumb(cx) < -60.);
        draw_settled(cx);
        long_press_at(cx, row);
        assert_eq!(menus.get(), 1);
        cx.keys("escape");
        draw_settled(cx);

        click(cx, "sheet-trigger");
        assert!(cx.bounds("touch-picker-sheet").unwrap().contains(&row));
        assert_eq!(drag_the_thumb(cx), -60.);
        draw_settled(cx);
        long_press_at(cx, row);
        assert_eq!(menus.get(), 1);
    }

    #[test]
    fn a_dialog_keeps_touches_from_what_it_dims() {
        let cx = &mut crate::test_frames::TestPage::new();
        use crate::overlay::{OverlayExt as _, dialog_open};
        use crate::test_frames::{draw_settled, long_press_at, tap};
        let (_, menus, cx) = covered_phone(tall(0.), cx);
        for (sheet, dimmed) in [(false, 700.), (true, 100.)] {
            let dimmed = fuju::Point::new(200., dimmed);
            cx.update(|window, cx| {
                window.open_dialog(cx, move |dialog, _, _| {
                    let dialog = dialog.title("Details");
                    if sheet { dialog.sheet() } else { dialog }
                })
            });
            draw_settled(cx);
            long_press_at(cx, dimmed);
            assert_eq!(menus.get(), 0);
            tap(cx, 1, dimmed);
            draw_settled(cx);
            assert!(!cx.update(|window, cx| dialog_open(window, cx)));
        }
    }

    #[test]
    fn the_first_tap_after_a_flick_over_a_dialog_reaches_its_button() {
        let cx = &mut crate::test_frames::TestPage::new();
        use crate::overlay::{OverlayExt as _, dialog_open};
        use crate::test_frames::{draw, draw_settled, tap};
        let (_, _, cx) = covered_phone(tall(0.), cx);
        for sheet in [true, false] {
            for on_the_dialog in [true, false] {
                cx.update(|window, cx| {
                    window.open_dialog(cx, move |dialog, _, _| {
                        let dialog = dialog.title("Details").footer(
                            Button::new("done")
                                .label("Done")
                                .test_id(|| "done".into())
                                .on_activate(|_, window, cx| window.close_dialog(cx)),
                        );
                        if sheet { dialog.sheet() } else { dialog }
                    })
                });
                draw_settled(cx);
                let done = cx.bounds("done").unwrap();
                let y = if on_the_dialog {
                    done.top() - 24.
                } else {
                    400.
                };
                drag(cx, 1, 100., &[y, y + 20., y + 40., y + 60.]);
                cx.update(|window, cx| window.simulate_next_frame(cx));
                draw(cx);
                tap(cx, 2, done.center());
                draw_settled(cx);
                assert!(
                    !cx.update(|window, cx| dialog_open(window, cx)),
                    "sheet: {sheet}, flicked on the dialog: {on_the_dialog}"
                );
            }
        }
    }

    #[test]
    fn the_first_tap_after_a_flick_over_a_sheets_footer_reaches_it() {
        let cx = &mut crate::test_frames::TestPage::new();
        use crate::test_frames::{click, draw, tap};
        let taps = Rc::new(Cell::new(0));
        let tapped = taps.clone();
        let footer: SheetContent = Rc::new(move |_, _| {
            let tapped = tapped.clone();
            block()
                .id_dbg("sheet-footer")
                .height(100.)
                .on_activate(move |_, _, _| tapped.set(tapped.get() + 1))
                .widget()
        });
        let (_, _, cx) = covered_phone(footer, cx);
        click(cx, "sheet-trigger");
        let footer = cx.bounds("sheet-footer").unwrap().center();
        let y = footer.y;
        drag(cx, 1, 200., &[y, y - 20., y - 40., y - 60.]);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        tap(cx, 2, footer);
        assert_eq!(taps.get(), 1);
    }
}
