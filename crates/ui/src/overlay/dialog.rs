use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::{Bounds, ClickEvent, FocusHandle, RenderOnce, StyleRefinement, WeakFocusHandle};
use gpui_base::motion::{Interpolate as _, PresenceSample};

use crate::{motion, motion::PresencePhase, widgets::Button, widgets::ButtonVariant};
use gpui_base::StyledExt as _;

use super::OverlayExt as _;

const DIALOG_WIDTH: f32 = 448.;
const DIALOG_WIDE_WIDTH: f32 = 640.;

pub(crate) const DIALOG_LIST_HEIGHT: f32 = 456.;

type Decision = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) -> bool>;
type Closed = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ContentBuilder = Rc<dyn Fn(DialogContent, &mut Window, &mut App) -> DialogContent>;

pub(super) struct ActiveDialog {
    pub id: usize,
    pub closing: bool,
    pub layer: usize,
    pub focus: DialogFocus,
    pub builder: DialogBuilder,
}

pub(super) struct DialogFocus {
    pub handle: FocusHandle,
    pub previous: Option<WeakFocusHandle>,
}

impl DialogFocus {
    pub fn take(window: &mut Window, cx: &mut App) -> Self {
        let previous = window.focused(cx).map(|focus| focus.downgrade());
        let handle = cx.focus_handle();
        handle.focus(window, cx);
        Self { handle, previous }
    }

    pub fn restore(&self, window: &mut Window, cx: &mut App) {
        if !self.handle.contains_focused(window, cx) {
            return;
        }
        if let Some(previous) = self
            .previous
            .as_ref()
            .and_then(WeakFocusHandle::upgrade)
            .filter(|focus| focus.is_rendered(window))
        {
            previous.focus(window, cx);
        } else {
            window.blur(cx);
            window.defer(cx, |window, cx| {
                if window.focused(cx).is_none() {
                    crate::shell::return_keyboard(window, cx);
                }
            });
        }
    }
}

type PageOrigin = (Bounds<Pixels>, Pixels);

pub(crate) struct PageDialog<K> {
    page: K,
    origin: Option<PageOrigin>,
    focus: DialogFocus,
}

impl<K: Copy + Eq> PageDialog<K> {
    pub(crate) fn sample(
        slot: &mut Option<Self>,
        page: Option<K>,
        origin: Option<PageOrigin>,
        window: &mut Window,
        cx: &mut App,
        close: impl Fn(&mut App) + 'static,
    ) -> Option<(K, Dialog)> {
        let presence = motion::appear("page-dialog", page.is_some(), window, cx);
        let topmost = !super::dialog_open(window, cx);
        if let Some(page) = page {
            let active = slot.get_or_insert_with(|| Self {
                page,
                origin,
                focus: DialogFocus::take(window, cx),
            });
            if topmost
                && !gpui_base::GlobalState::is_in_deferred_context(cx)
                && (active.page != page || !active.focus.handle.contains_focused(window, cx))
            {
                active.focus.handle.focus(window, cx);
            }
            if active.page != page || presence.phase == PresencePhase::Present {
                active.origin = origin;
            }
            active.page = page;
        } else if let Some(active) = slot {
            active.focus.restore(window, cx);
            if !presence.should_render() {
                *slot = None;
            }
        }
        let active = slot.as_ref()?;
        let base = gpui_base::Dialog::new(cx).request_close(move |_, _, cx| close(cx));
        let dialog = Dialog {
            base: DialogBase::Dialog(base),
            origin: active.origin,
            ..Dialog::new(cx)
        }
        .close_button(false)
        .layer(0, topmost)
        .focus_handle(active.focus.handle.clone())
        .presence(presence);
        Some((active.page, dialog))
    }
}

pub type DialogBuilder = Rc<dyn Fn(Dialog, &mut Window, &mut App) -> Dialog>;

#[derive(Clone)]
pub struct DialogButtons {
    ok_text: Option<SharedString>,
    cancel_text: Option<SharedString>,
    ok_variant: ButtonVariant,
    show_cancel: bool,
    on_ok: Decision,
    on_cancel: Decision,
    on_close: Closed,
}

impl Default for DialogButtons {
    fn default() -> Self {
        Self {
            ok_text: None,
            cancel_text: None,
            ok_variant: ButtonVariant::Primary,
            show_cancel: false,
            on_ok: Rc::new(|_, _, cx| {
                cx.propagate();
                false
            }),
            on_cancel: Rc::new(|_, _, _| true),
            on_close: Rc::new(|_, _, _| {}),
        }
    }
}

impl DialogButtons {
    crate::builders!(into into => pub ok_text(impl Into<SharedString>), pub cancel_text(impl Into<SharedString>));
    crate::builders!(val => pub ok_variant(ButtonVariant), pub show_cancel(bool));
    fn on_ok(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.on_ok = Rc::new(handler);
        self
    }
    fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.on_cancel = Rc::new(handler);
        self
    }
}

#[derive(IntoElement)]
pub struct DialogContent {
    base: gpui::Div,
    children: Vec<AnyElement>,
}

impl DialogContent {
    fn new() -> Self {
        Self {
            base: div(),
            children: Vec::new(),
        }
    }
}

impl ParentElement for DialogContent {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for DialogContent {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for DialogContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.flex_auto().min_h_0().children(self.children)
    }
}

#[derive(IntoElement)]
pub struct DialogActions {
    style: StyleRefinement,
    leading: Vec<AnyElement>,
    children: Vec<AnyElement>,
}

impl DialogActions {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            leading: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn leading(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.leading
            .extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }

    pub fn cancel(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.child(
            Button::new(id)
                .label(label)
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
    }

    pub fn cancel_primary(
        cancel_id: impl Into<ElementId>,
        cancel_label: impl Into<SharedString>,
        primary: impl IntoElement,
    ) -> Self {
        Self::new().cancel(cancel_id, cancel_label).child(primary)
    }
}

impl Default for DialogActions {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for DialogActions {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

crate::impl_styled!(DialogActions => style);

impl RenderOnce for DialogActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        kids!(gpui_base::h_flex()
            .items_center()
            .gap_2()
            .justify_end()
            .refine_style(&self.style), if !self.leading.is_empty() => gpui_base::h_flex()
                        .flex_1()
                        .flex_wrap()
                        .gap_2()
                        .children(self.leading), ..self.children)
    }
}

enum DialogBase {
    Dialog(gpui_base::Dialog),
    Alert(gpui_base::AlertDialog),
}

impl DialogBase {
    #[allow(clippy::too_many_arguments)]
    fn render(
        self,
        layer: usize,
        topmost: bool,
        focus: FocusHandle,
        keyboard: bool,
        overlay_closable: bool,
        backdrop: impl IntoElement,
        popup: impl IntoElement,
        on_ok: Decision,
        on_cancel: Decision,
        on_close: Closed,
    ) -> AnyElement {
        macro_rules! configure {
            ($base:expr) => {
                $base
                    .layer(layer, topmost)
                    .focus_handle(focus)
                    .close_on_escape(keyboard)
                    .backdrop(backdrop)
                    .popup(popup)
                    .on_ok(move |event, window, cx| on_ok(event, window, cx))
                    .on_cancel(move |event, window, cx| on_cancel(event, window, cx))
                    .on_close(move |event, window, cx| on_close(event, window, cx))
            };
        }
        match self {
            Self::Dialog(base) => {
                configure!(base.close_on_backdrop_press(overlay_closable)).into_any_element()
            }
            Self::Alert(base) => configure!(base).into_any_element(),
        }
    }
}

struct SheetForm {
    focus: FocusHandle,
    close: super::SheetClose,
    binding: gpui::Entity<super::SheetBack>,
    drag_progress: f32,
    insets: gpui::Edges<Pixels>,
    max_height: Pixels,
}

impl SheetForm {
    fn new(
        focus: FocusHandle,
        open: bool,
        close: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let close: super::SheetClose = Rc::new(close);
        let swiped = close.clone();
        let binding = super::bind_sheet(
            "tcode-dialog".into(),
            focus.clone(),
            open,
            move |window, cx| swiped(window, cx),
            window,
            cx,
        );
        let drag = binding.read(cx);
        let drag_progress = crate::edge_back::settle(
            "dialog-edge-offset",
            drag.progress,
            drag.dragging,
            window,
            cx,
        );
        let insets = crate::window_seam::content_insets_gliding("dialog-seam", None, window, cx);
        let max_height = super::sheet_max_height(&insets, window);
        Self {
            focus,
            close,
            binding,
            drag_progress,
            insets,
            max_height,
        }
    }

    fn render(
        self,
        surface: impl IntoElement,
        backdrop: impl IntoElement,
        overlay_closable: bool,
        presence: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let close = self.close;
        gpui_base::Sheet::new(cx)
            .focus_handle(self.focus)
            .overlay_closable(overlay_closable)
            .request_close(move |window, cx| close(window, cx))
            .overlay(backdrop)
            .surface(
                super::sheet_anchor(self.binding, self.drag_progress, presence, window, cx)
                    .child(surface),
            )
            .into_any_element()
    }
}

#[derive(IntoElement)]
pub struct Dialog {
    base: DialogBase,
    style: StyleRefinement,
    title: Option<AnyElement>,
    footer: Option<AnyElement>,
    content: Option<ContentBuilder>,
    children: Vec<AnyElement>,
    width: Pixels,
    max_width: Option<Pixels>,
    close_button: bool,
    page_height: Option<Pixels>,
    origin: Option<PageOrigin>,
    fill: bool,
    sheet: bool,
    overlay_closable: bool,
    keyboard: bool,
    button_props: DialogButtons,
    focus_handle: FocusHandle,
    layer: usize,
    topmost: bool,
    presence: Option<PresenceSample>,
}

impl Dialog {
    pub fn new(cx: &mut App) -> Self {
        Self {
            base: DialogBase::Dialog(
                gpui_base::Dialog::new(cx).request_close(|_, window, cx| window.close_dialog(cx)),
            ),
            style: StyleRefinement::default(),
            title: None,
            footer: None,
            content: None,
            children: Vec::new(),
            width: px(DIALOG_WIDTH),
            max_width: None,
            close_button: true,
            page_height: None,
            origin: None,
            fill: false,
            sheet: false,
            overlay_closable: true,
            keyboard: true,
            button_props: DialogButtons::default(),
            focus_handle: cx.focus_handle(),
            layer: 0,
            topmost: true,
            presence: None,
        }
    }
    fn alert(cx: &mut App) -> Self {
        let mut this = Self::new(cx);
        this.base = DialogBase::Alert(
            gpui_base::AlertDialog::new(cx).request_close(|_, window, cx| window.close_dialog(cx)),
        );
        this.close_button = false;
        this.overlay_closable = false;
        this
    }
    crate::builders!(into into_any_element => pub title(impl IntoElement), pub footer(impl IntoElement));
    crate::builders!(flag => pub fill, pub sheet);
    crate::builders!(val => pub button_props(DialogButtons), pub close_button(bool), pub overlay_closable(bool), pub keyboard(bool));
    crate::builders!(delegate button_props =>
        pub on_ok(handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static),
        pub on_cancel(handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static)
    );
    crate::builders!(rc => pub content(impl Fn(DialogContent, &mut Window, &mut App) -> DialogContent + 'static));
    crate::builders!(val => pub(crate) focus_handle(FocusHandle));
    crate::builders!(some => pub(crate) presence(PresenceSample));
    pub(crate) fn page_size(mut self, width: Pixels, height: Pixels) -> Self {
        self.width = width;
        self.page_height = Some(height);
        self
    }

    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self
    }
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self
    }
    pub fn width(self, width: impl Into<Pixels>) -> Self {
        self.w(width)
    }
    pub fn wide(self) -> Self {
        self.w(px(DIALOG_WIDE_WIDTH))
    }
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.button_props.on_close = Rc::new(handler);
        self
    }
    pub(crate) fn layer(mut self, layer: usize, topmost: bool) -> Self {
        self.layer = layer;
        self.topmost = topmost;
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}
crate::impl_styled!(Dialog => style);

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = crate::sizing::fit_viewport(f32::from(self.width), viewport.width);
        let x = viewport.width / 2. - width / 2.;
        let inset = cx.theme().tokens.spacing.lg;
        let progress = self.presence.map_or(1., |presence| presence.progress);
        let exiting = self
            .presence
            .is_some_and(|presence| presence.phase == PresencePhase::Exiting);
        let y = viewport.height / 10. + inset * self.layer as f32;
        let as_sheet = self.sheet && crate::window_seam::window_is_compact(window, cx);
        let place = self.sheet.then(|| {
            window
                .use_keyed_state("tcode-dialog-place", cx, |_, _| {
                    motion::reflow::ReflowState::default()
                })
                .read(cx)
                .scope(u64::from(as_sheet))
                .in_window()
        });
        let sheet = as_sheet.then(|| {
            let (on_cancel, on_close) = (
                self.button_props.on_cancel.clone(),
                self.button_props.on_close.clone(),
            );
            SheetForm::new(
                self.focus_handle.clone(),
                !exiting,
                move |window, cx| {
                    let event = ClickEvent::default();
                    if on_cancel(&event, window, cx) {
                        window.close_dialog(cx);
                        on_close(&event, window, cx);
                    }
                },
                window,
                cx,
            )
        });
        let scrim = progress * (1. - sheet.as_ref().map_or(0., |sheet| sheet.drag_progress));
        let content = self
            .content
            .map(|builder| builder(DialogContent::new(), window, cx));
        let backdrop = div()
            .absolute()
            .size_full()
            .bg(crate::material::scrim(scrim, cx))
            .when(exiting, |el| el.occlude())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        let mut radius = crate::material::radius_overlay(cx);
        let mut children = self.children;
        let popup = div()
            .id(("tcode-dialog", self.layer))
            .absolute()
            .map(|el| {
                if self.fill {
                    return el.inset_0().overflow_hidden();
                }
                if let Some(sheet) = &sheet {
                    return crate::material::sheet_chrome(el, cx)
                        .relative()
                        .w(viewport.width)
                        .max_h(sheet.max_height + sheet.insets.bottom)
                        .flex()
                        .flex_col()
                        .gap(inset)
                        .px(inset)
                        .pb(sheet.insets.bottom + inset);
                }
                let el = if let Some(height) = self.page_height {
                    let margin = if crate::window_caption::traffic_light_inset(window, cx) > x {
                        px(crate::window_caption::CAPTION_STRIP_HEIGHT)
                    } else {
                        inset
                    };
                    let height = height.min((viewport.height - margin * 2.).max(px(0.)));
                    let target = Bounds::new(
                        gpui::point(x, (viewport.height - height) / 2.),
                        gpui::size(width, height),
                    );
                    let bounds = if let Some((button, corner)) = self.origin {
                        radius = corner.interpolate(&radius, progress);
                        button.interpolate(&target, progress)
                    } else {
                        target + gpui::point(px(0.), motion::lift(progress))
                    };
                    let body = div()
                        .flex_none()
                        .w((width - px(2.)).max(px(0.)))
                        .h((height - px(2.)).max(px(0.)))
                        .when(self.origin.is_some(), |el| el.opacity(progress))
                        .children(std::mem::take(&mut children));
                    el.left(bounds.left())
                        .top(bounds.top())
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .overflow_hidden()
                        .child(body)
                } else {
                    el.left(x)
                        .top(y + motion::lift(progress))
                        .w(width)
                        .max_h(viewport.height - y - inset)
                        .min_h_24()
                        .gap(inset)
                        .p(inset)
                };
                el.when_some(self.max_width, |el, width| el.max_w(width))
                    .flex()
                    .flex_col()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(radius)
                    .shadow_xl()
            })
            .occlude()
            .when(self.origin.is_none(), |el| el.opacity(progress))
            .refine_style(&self.style)
            .when(as_sheet, |el| {
                el.role(gpui::Role::Dialog)
                    .dbg("dialog-sheet")
                    .child(crate::material::sheet_grabber(cx))
            })
            .when_some(self.title, |el, title| {
                el.child(
                    div()
                        .pr_8()
                        .text_token(&cx.theme().tokens.typography.lg)
                        .font_semibold()
                        .child(title),
                )
            })
            .when_some(content, |el, content| el.child(content))
            .children(children)
            .when_some(self.footer, |el, footer| el.child(footer))
            .child_if(self.close_button, || {
                gpui_base::DialogClose::new()
                    .absolute()
                    .top_2()
                    .right_2()
                    .child(
                        Button::new(("dialog-close-button", self.layer))
                            .ghost_sm()
                            .icon(IconName::Close),
                    )
            })
            .child(crate::scroll::still_surface());
        let popup = crate::material::raised(popup).child_if(exiting, || {
            div()
                .fill_abs()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
        });
        let popup = match &place {
            Some(place) => place.part("surface", popup),
            None => popup.into_any_element(),
        };
        let host = if let Some(sheet) = sheet {
            sheet.render(
                popup,
                backdrop,
                self.overlay_closable && !exiting,
                progress,
                window,
                cx,
            )
        } else {
            self.base.render(
                self.layer + usize::from(self.page_height.is_none()),
                self.topmost && !exiting,
                self.focus_handle,
                self.keyboard && !exiting,
                self.overlay_closable && !exiting,
                backdrop,
                popup,
                self.button_props.on_ok,
                self.button_props.on_cancel,
                self.button_props.on_close,
            )
        };
        match place {
            Some(place) => place.render(host),
            None => host,
        }
    }
}

#[derive(IntoElement)]
pub struct AlertDialog {
    base: Dialog,
    title: Option<AnyElement>,
    description: Option<AnyElement>,
    footer: Option<AnyElement>,
    button_props: DialogButtons,
}

impl AlertDialog {
    pub fn new(cx: &mut App) -> Self {
        Self {
            base: Dialog::alert(cx),
            title: None,
            description: None,
            footer: None,
            button_props: DialogButtons::default(),
        }
    }
    crate::builders!(into into_any_element => pub title(impl IntoElement), pub description(impl IntoElement), pub footer(impl IntoElement));
    crate::builders!(val => pub button_props(DialogButtons));
    crate::builders!(delegate base => pub width(width: impl Into<Pixels>), pub close_button(value: bool), pub keyboard(value: bool),
        pub on_close(handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static));
    crate::builders!(delegate button_props =>
        pub on_ok(handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static),
        pub on_cancel(handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static)
    );
    pub fn wide(mut self) -> Self {
        self.base = self.base.wide();
        self
    }
    pub fn show_cancel(mut self, value: bool) -> Self {
        self.button_props.show_cancel = value;
        self
    }

    pub(crate) fn build_surface(mut self, _window: &mut Window, cx: &mut App) -> Dialog {
        let on_ok = self.button_props.on_ok.clone();
        let on_cancel = self.button_props.on_cancel.clone();
        let cancel = self.button_props.show_cancel.then(|| {
            let label = self
                .button_props
                .cancel_text
                .clone()
                .unwrap_or_else(|| tr!("settings.cancel").into());
            Button::new("alert-cancel")
                .label(label)
                .on_click(move |event, window, cx| {
                    if on_cancel(event, window, cx) {
                        window.close_dialog(cx);
                    }
                })
                .into_any_element()
        });
        let ok_label = self
            .button_props
            .ok_text
            .clone()
            .unwrap_or_else(|| tr!("dialog.ok").into());
        let ok = Button::new("alert-ok")
            .label(ok_label)
            .with_variant(self.button_props.ok_variant)
            .on_click(move |event, window, cx| {
                if on_ok(event, window, cx) {
                    window.close_dialog(cx);
                }
            });
        let footer = self
            .footer
            .take()
            .unwrap_or_else(|| kids!(DialogActions::new(), ..cancel, ok).into_any_element());
        let typography = &cx.theme().tokens.typography;
        self.base.button_props = self.button_props;
        self.base.title = None;
        self.base.footer = Some(footer);
        self.base.children.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(self.title, |el, title| {
                    el.child(
                        div()
                            .text_token(&typography.lg)
                            .font_semibold()
                            .child(title),
                    )
                })
                .when_some(self.description, |el, description| {
                    el.child(div().text_token(&typography.sm).child(description))
                })
                .into_any_element(),
        );
        self.base
    }
}

impl Styled for AlertDialog {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.base.style
    }
}

impl RenderOnce for AlertDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.build_surface(window, cx)
    }
}

type ConfirmDecision = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

#[derive(Clone)]
pub struct ConfirmSpec {
    pub(crate) title: SharedString,
    pub(crate) description: Option<SharedString>,
    pub(crate) ok_text: SharedString,
    pub(crate) cancel_text: Option<SharedString>,
    pub(crate) ok_variant: ButtonVariant,
    pub(crate) on_ok: ConfirmDecision,
    pub(crate) on_cancel: Option<ConfirmDecision>,
}

impl ConfirmSpec {
    pub fn new(
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        ok_text: impl Into<SharedString>,
        on_ok: impl Fn(&mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            description: Some(description.into()),
            ok_text: ok_text.into(),
            cancel_text: None,
            ok_variant: ButtonVariant::Primary,
            on_ok: Rc::new(on_ok),
            on_cancel: None,
        }
    }

    pub fn danger(mut self) -> Self {
        self.ok_variant = ButtonVariant::Danger;
        self
    }

    pub fn cancel_text(mut self, text: impl Into<SharedString>) -> Self {
        self.cancel_text = Some(text.into());
        self
    }

    pub fn on_cancel(mut self, handler: impl Fn(&mut Window, &mut App) -> bool + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }
}
