use crate::material;
use crate::motion::PresencePhase;
use crate::motion::STEP;
use crate::ui_prelude::*;
use crate::widgets::Button;
use gpui::{Anchor, FocusHandle, MouseButton, RenderOnce, StyleRefinement};
use gpui::{Focusable as _, Role, Task, deferred};
use gpui_base::StyledExt as _;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub use gpui_base::PopoverState;

#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    sheet_title: Option<SharedString>,
    anchor: Anchor,
    default_open: bool,
    open: Option<bool>,
    tracked_focus: Option<FocusHandle>,
    trigger: Option<TriggerBuilder>,
    content: Option<ContentBuilder>,
    children: Vec<AnyElement>,
    style: StyleRefinement,
    mouse_button: MouseButton,
    overlay_closable: bool,
    appearance: bool,
    hover: bool,
    on_open_change: Option<super::ToggleHandler>,
}

type TriggerBuilder = Box<dyn FnOnce(bool, Option<SheetToggle>, &Window, &App) -> AnyElement>;
pub(crate) type SheetToggle = Rc<dyn Fn(&mut Window, &mut App)>;
type ContentBuilder =
    Box<dyn FnOnce(&mut PopoverState, &mut Window, &mut Context<PopoverState>) -> AnyElement>;

impl Popover {
    pub fn new(id: impl Into<ElementId>) -> Self {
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
            style: StyleRefinement::default(),
            mouse_button: MouseButton::Left,
            overlay_closable: true,
            appearance: true,
            hover: false,
            on_open_change: None,
        }
    }
    crate::builders!(into => pub anchor(impl Into<Anchor>));
    pub fn bottom_sheet(mut self, title: impl Into<SharedString>) -> Self {
        self.sheet_title = Some(title.into());
        self
    }
    pub fn bottom_sheet_if(self, compact: bool, title: impl Into<SharedString>) -> Self {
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
    crate::builders!(val => pub mouse_button(MouseButton), pub default_open(bool), pub overlay_closable(bool), pub appearance(bool));
    crate::builders!(some => pub open(bool));
    crate::builders!(set => pub open_on_hover: hover = true);
    crate::builders!(rc => pub on_open_change(impl Fn(&bool, &mut Window, &mut App) + 'static));
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.tracked_focus = Some(focus.clone());
        self
    }
    pub fn trigger(mut self, trigger: super::Button) -> Self {
        self.trigger = Some(Box::new(move |open, toggle, _, _| {
            let is_open = gpui_base::Selectable::is_open(&trigger);
            let trigger = gpui_base::Selectable::open(trigger, is_open || open);
            match toggle {
                Some(toggle) => trigger.press_action(toggle).into_any_element(),
                None => trigger.into_any_element(),
            }
        }));
        self
    }
    pub(crate) fn trigger_with(
        mut self,
        trigger: impl FnOnce(bool, Option<SheetToggle>, &Window, &App) -> AnyElement + 'static,
    ) -> Self {
        self.trigger = Some(Box::new(trigger));
        self
    }
    pub fn content<F, E>(mut self, builder: F) -> Self
    where
        F: FnOnce(&mut PopoverState, &mut Window, &mut Context<PopoverState>) -> E + 'static,
        E: IntoElement,
    {
        self.content = Some(Box::new(move |state, window, cx| {
            builder(state, window, cx).into_any_element()
        }));
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}
crate::impl_styled!(Popover => style);

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.sheet_title.is_some() {
            return self.render_sheet(window, cx);
        }
        if self.hover {
            return self.render_hover(window, cx);
        }

        let dismissal = crate::overlay::OutsideDismissal::new(self.id.clone(), window, cx);
        let release = dismissal.clone();
        let closable = self.overlay_closable;
        let appearance = self.appearance;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| {
            PopoverState::new(self.default_open, cx)
        });
        state.update(cx, |state, cx| {
            state.track_focus(self.tracked_focus.clone());
            state.set_on_open_change(self.on_open_change.clone());
            if let Some(open) = self.open {
                state.sync_open(open, window, cx);
            }
        });
        let open = state.read(cx).is_open();
        let shown = window
            .use_keyed_state((self.id.clone(), "shown"), cx, |_, _| {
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
        let content = self.content;
        let children = self.children;
        let style = self.style;
        let parent = window.current_view();
        let trigger = self.trigger.map(|trigger| {
            let state = state.clone();
            move |open: bool, window: &Window, cx: &App| {
                let toggle: SheetToggle = Rc::new(move |window, cx| {
                    state.update(cx, |state, cx| state.toggle_open(window, cx));
                    cx.notify(parent);
                });
                kids!(
                    div(),
                    trigger(open, Some(toggle), window, cx),
                    release.release_listener()
                )
                .into_any_element()
            }
        });

        if leaving && let Some(trigger) = trigger {
            let content =
                content.map(|builder| state.update(cx, |state, cx| builder(state, window, cx)));
            let surface = kids!(surface(appearance, progress, cx), ..content, ..children)
                .refine_style(&style)
                .child(div().fill_abs().occlude());
            let confirm = state.clone();
            return gpui_base::Popup::new(self.id, trigger(false, window, cx))
                .anchor(self.anchor)
                .key_context("Popover")
                .on_action(move |_: &gpui_base::actions::Confirm, window, cx| {
                    confirm.update(cx, |state, cx| state.toggle_open(window, cx));
                    cx.notify(parent);
                })
                .on_mouse_down(self.mouse_button, move |_, window, cx| {
                    cx.stop_propagation();
                    state.update(cx, |state, cx| state.show(window, cx));
                    cx.notify(parent);
                })
                .content(div().id("content").child(surface))
                .into_any_element();
        }

        gpui_base::Popover::new(self.id)
            .anchor(self.anchor)
            .mouse_button(self.mouse_button)
            .default_open(self.default_open)
            .overlay_closable(false)
            .when_some(self.open, |base, open| base.open(open))
            .when_some(self.tracked_focus, |base, focus| base.track_focus(&focus))
            .when_some(trigger, |base, trigger| base.trigger_with(trigger))
            .when_some(self.on_open_change, |base, callback| {
                base.on_open_change(move |open, window, cx| callback(open, window, cx))
            })
            .content(move |state, window, cx| {
                let popover = cx.entity();
                let content = content.map(|builder| builder(state, window, cx));
                if !state.is_open() {
                    shown.set(false);
                }
                kids!(
                    surface(appearance, progress, cx).when(closable, |el| {
                        el.on_mouse_down_out(move |_, window, cx| {
                            dismissal.consume(window, cx);
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                            cx.notify(parent);
                        })
                    }),
                    ..content,
                    ..children
                )
                .refine_style(&style)
            })
            .render(window, cx)
            .into_any_element()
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
    fn hover_trigger(&mut self, hovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_trigger = hovering;
        if hovering {
            self.schedule(true, window, cx);
        } else if !self.on_content {
            self.schedule(false, window, cx);
        }
    }

    fn hover_content(&mut self, hovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_content = hovering;
        if hovering {
            self.epoch += 1;
            self.task = None;
        } else if !self.on_trigger {
            self.schedule(false, window, cx);
        }
    }

    fn schedule(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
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
                cx.notify();
                if let Some(callback) = this.on_open_change.clone() {
                    callback(&open, window, cx);
                }
            }
        }));
    }
}

impl Popover {
    fn render_hover(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let intent = window.use_keyed_state((self.id.clone(), "hover"), cx, |_, _| {
            HoverIntent::default()
        });
        intent.update(cx, |intent, _| intent.on_open_change = self.on_open_change);
        let open = intent.read(cx).open;
        let shown = window
            .use_keyed_state((self.id.clone(), "shown"), cx, |_, _| {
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
        let hoverable = !gpui_base::is_mobile();
        let trigger = div()
            .id("hover-trigger")
            .children(self.trigger.map(|trigger| trigger(open, None, window, cx)))
            .when(hoverable, |trigger| {
                trigger.on_hover(window.listener_for(&intent, |intent, hovered, window, cx| {
                    intent.hover_trigger(*hovered, window, cx)
                }))
            });
        let id = self.id.clone();
        let popup = gpui_base::Popup::new(self.id, trigger).anchor(self.anchor);
        if !open && !leaving {
            return popup.into_any_element();
        }
        let state = window.use_keyed_state((id, "hover-content"), cx, |_, cx| {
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
        .child_if(leaving, || div().fill_abs().occlude());
        popup
            .content(div().id("content").child(surface))
            .into_any_element()
    }
}

fn surface(
    appearance: bool,
    progress: f32,
    cx: &App,
) -> gpui::Stateful<material::Raised<gpui::Div>> {
    if appearance {
        material::overlay_contour(gpui_base::v_flex(), cx)
            .p_1()
            .rounded(material::radius_overlay(cx))
    } else {
        material::raised(gpui_base::v_flex())
    }
    .id("tcode-popover-content")
    .occlude()
    .opacity(progress)
    .top(crate::motion::lift(progress))
}

impl Popover {
    fn render_sheet(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| {
            PopoverState::new(self.default_open, cx)
        });
        state.update(cx, |state, cx| {
            state.track_focus(self.tracked_focus);
            state.set_on_open_change(self.on_open_change);
            if let Some(open) = self.open {
                state.sync_open(open, window, cx);
            }
        });
        let dismissal = crate::overlay::OutsideDismissal::new(self.id.clone(), window, cx);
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
                cx.notify(parent);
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
        let presence = gpui_base::motion::Presence::new(ss!("{:?}-sheet", self.id), open)
            .transition(gpui_base::motion::Transition::new(STEP))
            .sample(window, cx);
        let progress = presence.progress;
        let toggle: SheetToggle = Rc::new(clone_move!(state => move |window, cx| {
            state.update(cx, |state, cx| state.toggle_open(window, cx));
            cx.notify(parent);
        }));
        let mut root = div()
            .id(self.id)
            .on_click(clone_move!(toggle => move |_, window, cx| {
                cx.stop_propagation();
                toggle(window, cx)
            }))
            .when_some(self.trigger, |el, trigger| {
                el.child(trigger(open, Some(toggle), window, cx))
            })
            .child(dismissal.release_listener());
        if presence.should_render() && (open || progress > 0.) {
            let viewport = window.viewport_size();
            let insets = crate::window_seam::content_insets_gliding("sheet-seam", None, window, cx);
            let max_height = crate::overlay::sheet_max_height(&insets, window);
            let chrome_height =
                px(material::SHEET_GRABBER_HEIGHT + material::SHEET_TITLE_HEIGHT + 1.);
            let close = state.clone();
            let focus = state.read(cx).focus_handle(cx);
            let content = self
                .content
                .map(|content| state.update(cx, |state, cx| content(state, window, cx)));
            let surface = kids!(
                material::sheet_contour(gpui_base::v_flex(), cx)
                    .id_dbg("touch-picker-sheet")
                    .role(Role::Group)
                    .aria_label(self.sheet_title.clone().unwrap_or_default())
                    .occlude()
                    .opacity(progress)
                    .w(viewport.width)
                    .max_w(viewport.width)
                    .flex_none()
                    .max_h(max_height + insets.bottom)
                    .pb(insets.bottom)
                    .pl(insets.left)
                    .pr(insets.right)
                    .fg(cx),
                material::sheet_grabber(cx),
                kids!(
                    gpui_base::h_flex()
                        .h(px(material::SHEET_TITLE_HEIGHT))
                        .flex_none()
                        .px(px(material::COMPACT_PAGE_INSET))
                        .items_center()
                        .text_body(true, cx),
                    div()
                        .grow_min()
                        .text_title(cx)
                        .overflow_hidden()
                        .children(self.sheet_title.map(super::fade_text)),
                    Button::new("touch-picker-close")
                        .text()
                        .touch(true)
                        .label(tr!("mobile.cancel"))
                        .on_click(move |_, window, cx| {
                            close.update(cx, |state, cx| state.dismiss(window, cx));
                            cx.notify(parent);
                        })
                ),
                material::faded_hairline(cx),
                kids!(
                    div()
                        .id_dbg("touch-picker-content")
                        .w_full()
                        .max_h((max_height - chrome_height).max(px(0.)))
                        .overflow_y_scroll_area()
                        .p(px(material::COMPACT_PAGE_INSET)),
                    ..content,
                    ..self.children
                ),
                crate::scroll::still_surface()
            );
            let request_close = state.clone();
            root = root.child(
                deferred(
                    gpui_base::Sheet::new(cx)
                        .focus_handle(focus)
                        .overlay_closable(closable)
                        .request_close(move |window, cx| {
                            dismissal.dismissed();
                            request_close.update(cx, |state, cx| state.dismiss(window, cx));
                            cx.notify(parent);
                        })
                        .overlay(
                            div()
                                .id_dbg("touch-picker-backdrop")
                                .fill_abs()
                                .occlude()
                                .bg(material::scrim(progress * (1. - drag_progress), cx))
                                .child(crate::scroll::still_surface()),
                        )
                        .surface(
                            crate::overlay::sheet_anchor(
                                binding,
                                drag_progress,
                                progress,
                                window,
                                cx,
                            )
                            .child(surface),
                        ),
                )
                .with_priority(gpui_base::POPUP_PRIORITY),
            );
        }
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext};
    use std::cell::Cell;

    struct SheetHarness(Rc<Cell<usize>>);
    impl Render for SheetHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let selected = self.0.clone();
            div().size_full().flex().flex_col().justify_end().child(
                div().h(px(44.)).w_full().overflow_hidden().child(
                    Popover::new("sheet-test")
                        .bottom_sheet("Model")
                        .default_open(false)
                        .trigger(
                            crate::widgets::button::Button::new("trigger")
                                .label("Model")
                                .debug_selector(|| "sheet-trigger".into()),
                        )
                        .content(move |_, _, _| {
                            div()
                                .id("sheet-option")
                                .debug_selector(|| "sheet-option".into())
                                .h(px(48.))
                                .w_full()
                                .child("Choose")
                                .on_click(move |_, _, _| selected.set(selected.get() + 1))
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
    impl Render for OutsideHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use crate::widgets::menu::DropdownMenu as _;
            let button = crate::widgets::Button::new("open")
                .label("Open")
                .debug_selector(|| "outside-trigger".into());
            let trigger = match self.kind {
                Kind::Dropdown => button
                    .dropdown_menu(|menu, _, _| menu.menu("Choose", gpui_base::actions::Cancel))
                    .into_any_element(),
                kind => Popover::new("outside-popover")
                    .when(matches!(kind, Kind::Sheet), |popover| {
                        popover.bottom_sheet("Choose")
                    })
                    .trigger(button)
                    .content(|_, _, _| div().size(px(60.)).child("Option"))
                    .into_any_element(),
            };
            let clicks = self.clicks.clone();
            let releases = self.releases.clone();
            div().size_full().child(trigger).child(
                div()
                    .id("outside-target")
                    .absolute()
                    .top(px(300.))
                    .left(px(280.))
                    .size(px(60.))
                    .debug_selector(|| "outside-target".into())
                    .on_mouse_up(MouseButton::Left, move |_, _, _| {
                        releases.set(releases.get() + 1)
                    })
                    .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
            )
        }
    }

    #[gpui::test]
    fn all_popovers_consume_dismissal_release_even_after_redraw(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        for kind in [Kind::Popover, Kind::Sheet, Kind::Dropdown] {
            for redraw in [false, true] {
                let clicks = Rc::new(Cell::new(0));
                let releases = Rc::new(Cell::new(0));
                let (_, cx) = cx.add_window_view({
                    let clicks = clicks.clone();
                    let releases = releases.clone();
                    move |_, _| OutsideHarness {
                        kind,
                        clicks,
                        releases,
                    }
                });
                cx.simulate_resize(gpui::size(px(393.), px(852.)));
                cx.update(|window, cx| window.draw(cx).clear(cx));
                let trigger = cx.debug_bounds("outside-trigger").unwrap().center();
                cx.simulate_click(trigger, Default::default());
                cx.update(|window, cx| window.draw(cx).clear(cx));
                cx.update(|window, cx| window.draw(cx).clear(cx));
                let position = cx.debug_bounds("outside-target").unwrap().center();
                cx.simulate_event(gpui::MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                });
                if redraw {
                    cx.update(|window, cx| window.draw(cx).clear(cx));
                }
                cx.simulate_event(gpui::MouseUpEvent {
                    button: MouseButton::Left,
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
                cx.simulate_click(position, Default::default());
                assert_eq!(clicks.get(), 1);
                assert_eq!(releases.get(), 1);
            }
        }
    }

    #[gpui::test]
    fn a_dismissal_without_a_press_leaves_the_next_click_alone(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let clicks = Rc::new(Cell::new(0));
        let releases = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view({
            let clicks = clicks.clone();
            let releases = releases.clone();
            move |_, _| OutsideHarness {
                kind: Kind::Sheet,
                clicks,
                releases,
            }
        });
        cx.simulate_resize(gpui::size(px(393.), px(852.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = cx.debug_bounds("outside-trigger").unwrap().center();
        cx.simulate_click(trigger, Default::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("touch-picker-sheet").is_some());

        cx.simulate_keystrokes("escape");
        crate::test_frames::draw_settled(cx);
        assert!(cx.debug_bounds("touch-picker-sheet").is_none());

        let position = cx.debug_bounds("outside-target").unwrap().center();
        cx.simulate_click(position, Default::default());
        assert_eq!((clicks.get(), releases.get()), (1, 1));
    }

    #[gpui::test]
    fn bottom_sheet_options_receive_clicks_above_the_backdrop(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let selected = Rc::new(Cell::new(0));
        let (_, window) = cx.add_window_view({
            let selected = selected.clone();
            move |_, _| SheetHarness(selected)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = window.debug_bounds("sheet-trigger").expect("trigger");
        window.simulate_click(trigger.center(), gpui::Modifiers::default());
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            selected.get(),
            0,
            "opening must not select an overlapping option"
        );
        let bounds = window
            .debug_bounds("sheet-option")
            .expect("sheet option is laid out");
        window.simulate_click(bounds.center(), gpui::Modifiers::default());
        assert_eq!(selected.get(), 1);
    }

    type SheetContent = Rc<dyn Fn(&mut Window, &mut App) -> gpui::AnyElement>;

    fn tall(height: f32) -> SheetContent {
        Rc::new(move |_, _| {
            div()
                .debug_selector(|| "sheet-content".into())
                .h(px(height))
                .w_full()
                .into_any_element()
        })
    }

    struct CoveredHarness {
        scroll: gpui::ScrollHandle,
        menus: Rc<Cell<usize>>,
        sheet_content: SheetContent,
    }
    impl Render for CoveredHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use crate::widgets::menu::ContextMenuExt as _;
            let (menus, sheet_content) = (self.menus.clone(), self.sheet_content.clone());
            div()
                .size_full()
                .relative()
                .child(crate::scroll::gesture_recorder())
                .child(
                    div()
                        .id("covered-scroller")
                        .size_full()
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                        .child(
                            div()
                                .id("covered-row")
                                .h(px(1000.))
                                .w_full()
                                .context_menu(move |menu, _, _| {
                                    menus.set(menus.get() + 1);
                                    menu.menu("Copy", gpui_base::actions::Cancel)
                                })
                                .touch(true),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(crate::widgets::scrollbar::Scrollbar::vertical(&self.scroll)),
                )
                .child(
                    div().absolute().top_0().left_0().child(
                        Popover::new("covering-sheet")
                            .bottom_sheet("Model")
                            .trigger(
                                crate::widgets::button::Button::new("trigger")
                                    .label("Model")
                                    .debug_selector(|| "sheet-trigger".into()),
                            )
                            .content(move |_, window, cx| sheet_content(window, cx)),
                    ),
                )
        }
    }

    fn covered_phone(
        sheet_content: SheetContent,
        cx: &mut TestAppContext,
    ) -> (
        gpui::ScrollHandle,
        Rc<Cell<usize>>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(crate::test_client::init);
        cx.update(crate::window_seam::force_mobile_layout);
        let scroll = gpui::ScrollHandle::new();
        let menus = Rc::new(Cell::new(0));
        let (_, cx) = crate::test_client::add_root_view(cx, {
            let (scroll, menus) = (scroll.clone(), menus.clone());
            move |_, cx| {
                cx.new(|_| CoveredHarness {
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

    fn drag(cx: &mut gpui::VisualTestContext, id: u64, x: f32, ys: &[f32]) {
        use gpui::TouchPhase::{Ended, Moved, Started};
        let last = ys.len() - 1;
        for (index, y) in ys.iter().enumerate() {
            let phase = if index == 0 { Started } else { Moved };
            crate::test_frames::touch(cx, id, phase, gpui::point(px(x), px(*y)));
            if index == last {
                crate::test_frames::touch(cx, id, Ended, gpui::point(px(x), px(*y)));
            } else {
                cx.executor().advance_clock(Duration::from_millis(16));
            }
        }
    }

    #[gpui::test]
    fn a_sheet_keeps_touches_from_what_it_covers(cx: &mut TestAppContext) {
        use crate::test_frames::{click, draw, draw_settled, long_press_at};
        let (scroll, menus, cx) = covered_phone(tall(500.), cx);
        let drag_the_thumb = |cx: &mut gpui::VisualTestContext| {
            scroll.set_offset(gpui::point(px(0.), px(-60.)));
            draw(cx);
            draw(cx);
            drag(cx, 1, 388., &[600., 630.]);
            scroll.offset().y
        };
        let row = gpui::point(px(200.), px(700.));

        assert!(drag_the_thumb(cx) < px(-60.));
        draw_settled(cx);
        long_press_at(cx, row);
        assert_eq!(menus.get(), 1);
        cx.simulate_keystrokes("escape");
        draw_settled(cx);

        click(cx, "sheet-trigger");
        assert!(
            cx.debug_bounds("touch-picker-sheet")
                .unwrap()
                .contains(&row)
        );
        assert_eq!(drag_the_thumb(cx), px(-60.));
        draw_settled(cx);
        long_press_at(cx, row);
        assert_eq!(menus.get(), 1);
    }

    #[gpui::test]
    fn a_dialog_keeps_touches_from_what_it_dims(cx: &mut TestAppContext) {
        use crate::overlay::{OverlayExt as _, dialog_open};
        use crate::test_frames::{draw_settled, long_press_at, tap};
        let (_, menus, cx) = covered_phone(tall(0.), cx);
        for (sheet, dimmed) in [(false, 700.), (true, 100.)] {
            let dimmed = gpui::point(px(200.), px(dimmed));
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

    #[gpui::test]
    fn the_first_tap_after_a_flick_over_a_dialog_reaches_its_button(cx: &mut TestAppContext) {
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
                                .debug_selector(|| "done".into())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        );
                        if sheet { dialog.sheet() } else { dialog }
                    })
                });
                draw_settled(cx);
                let done = cx.debug_bounds("done").unwrap();
                let y = if on_the_dialog {
                    done.top().as_f32() - 24.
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

    #[gpui::test]
    fn the_first_tap_after_a_flick_over_a_sheets_footer_reaches_it(cx: &mut TestAppContext) {
        use crate::test_frames::{click, draw, tap};
        let taps = Rc::new(Cell::new(0));
        let tapped = taps.clone();
        let footer: SheetContent = Rc::new(move |_, _| {
            let tapped = tapped.clone();
            div()
                .id_dbg("sheet-footer")
                .occlude()
                .h(px(100.))
                .on_click(move |_, _, _| tapped.set(tapped.get() + 1))
                .into_any_element()
        });
        let (_, _, cx) = covered_phone(footer, cx);
        click(cx, "sheet-trigger");
        let footer = cx.debug_bounds("sheet-footer").unwrap().center();
        let y = footer.y.as_f32();
        drag(cx, 1, 200., &[y, y - 20., y - 40., y - 60.]);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        tap(cx, 2, footer);
        assert_eq!(taps.get(), 1);
    }

    #[gpui::test]
    fn a_sheet_flicked_after_pulling_past_its_top_coasts(cx: &mut TestAppContext) {
        pull_past_the_top_then_flick(tall(6000.), cx);
    }

    #[gpui::test]
    fn a_page_as_tall_as_its_rows_lets_the_sheet_around_it_coast(cx: &mut TestAppContext) {
        let page = gpui::ScrollHandle::new();
        let rows = tall(6000.);
        let content: SheetContent = Rc::new(move |window, cx| {
            crate::scroll::page_viewport(
                "page",
                &page,
                div()
                    .id("page-rows")
                    .track_scroll(&page)
                    .overflow_y_scroll()
                    .child(rows(window, cx)),
            )
            .into_any_element()
        });
        pull_past_the_top_then_flick(content, cx);
    }

    fn pull_past_the_top_then_flick(content: SheetContent, cx: &mut TestAppContext) {
        use crate::test_frames::{click, draw, draw_settled};
        let (_, _, cx) = covered_phone(content, cx);
        click(cx, "sheet-trigger");
        let top =
            |cx: &mut gpui::VisualTestContext| cx.debug_bounds("sheet-content").unwrap().top();
        drag(
            cx,
            1,
            200.,
            &[500., 520., 540., 560., 530., 490., 440., 380., 320.],
        );
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        let coasting = top(cx);
        draw_settled(cx);
        assert!(top(cx) < coasting - px(100.));
    }

    #[gpui::test]
    fn a_flick_over_long_text_in_a_sheet_coasts(cx: &mut TestAppContext) {
        use crate::test_frames::{click, draw, draw_settled};
        use crate::widgets::input::{Textarea, TextareaState};
        let text: Rc<std::cell::RefCell<Option<gpui::Entity<TextareaState>>>> = Rc::default();
        let made = text.clone();
        let content: SheetContent = Rc::new(move |window, cx| {
            let state = made
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(4, 10)
                            .default_value("line\n".repeat(400))
                    })
                })
                .clone();
            Textarea::new(&state).into_any_element()
        });
        let (_, _, cx) = covered_phone(content, cx);
        click(cx, "sheet-trigger");
        let state = text.borrow().clone().unwrap();
        let offset = |cx: &mut gpui::VisualTestContext| {
            state.read_with(cx, |state, _| state.scroll_offset().y)
        };
        let y = cx.update(|_, cx| state.read(cx).text_bounds().unwrap().center().y.as_f32());
        drag(cx, 1, 200., &[y, y - 20., y - 50., y - 90., y - 140.]);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        let coasting = offset(cx);
        assert!(coasting < px(0.));
        draw_settled(cx);
        assert!(offset(cx) < coasting - px(100.));
    }
}
