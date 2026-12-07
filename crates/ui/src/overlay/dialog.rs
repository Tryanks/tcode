use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled, WeakFocusHandle, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_base::motion::PresenceSample;

use crate::{
    icon::IconName,
    motion::{self, PresencePhase},
    sizing::Sizable as _,
    theme::ActiveTheme as _,
    typography::TextRole as _,
    widgets::{Button, ButtonVariant, ButtonVariants as _},
};
use gpui_base::StyledExt as _;

use super::OverlayExt as _;

const DIALOG_WIDTH: f32 = 448.;
const DIALOG_WIDE_WIDTH: f32 = 640.;

pub(crate) const DIALOG_LIST_HEIGHT: f32 = 456.;

type Decision = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) -> bool>;
type Closed = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ContentBuilder = Rc<dyn Fn(DialogContent, &mut Window, &mut App) -> DialogContent>;

pub(crate) struct ActiveDialog {
    pub id: usize,
    pub closing: bool,
    pub layer: usize,
    pub focus_handle: FocusHandle,
    pub previous_focus_handle: Option<WeakFocusHandle>,
    pub builder: DialogBuilder,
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
            on_ok: Rc::new(|_, _, _| true),
            on_cancel: Rc::new(|_, _, _| true),
            on_close: Rc::new(|_, _, _| {}),
        }
    }
}

impl DialogButtons {
    pub fn ok_text(mut self, text: impl Into<SharedString>) -> Self {
        self.ok_text = Some(text.into());
        self
    }
    pub fn cancel_text(mut self, text: impl Into<SharedString>) -> Self {
        self.cancel_text = Some(text.into());
        self
    }
    pub fn ok_variant(mut self, variant: ButtonVariant) -> Self {
        self.ok_variant = variant;
        self
    }
    pub fn show_cancel(mut self, show: bool) -> Self {
        self.show_cancel = show;
        self
    }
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

impl Styled for DialogActions {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for DialogActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        gpui_base::h_flex()
            .items_center()
            .gap_2()
            .justify_end()
            .refine_style(&self.style)
            .when(!self.leading.is_empty(), |el| {
                el.child(
                    gpui_base::h_flex()
                        .flex_1()
                        .flex_wrap()
                        .gap_2()
                        .children(self.leading),
                )
            })
            .children(self.children)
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
        match self {
            Self::Dialog(base) => base
                .layer(layer, topmost)
                .focus_handle(focus)
                .close_on_escape(keyboard)
                .close_on_backdrop_press(overlay_closable)
                .backdrop(backdrop)
                .popup(popup)
                .on_ok(move |event, window, cx| on_ok(event, window, cx))
                .on_cancel(move |event, window, cx| on_cancel(event, window, cx))
                .on_close(move |event, window, cx| on_close(event, window, cx))
                .request_close(|_, window, cx| window.close_dialog(cx))
                .into_any_element(),
            Self::Alert(base) => base
                .layer(layer, topmost)
                .focus_handle(focus)
                .close_on_escape(keyboard)
                .backdrop(backdrop)
                .popup(popup)
                .on_ok(move |event, window, cx| on_ok(event, window, cx))
                .on_cancel(move |event, window, cx| on_cancel(event, window, cx))
                .on_close(move |event, window, cx| on_close(event, window, cx))
                .request_close(|_, window, cx| window.close_dialog(cx))
                .into_any_element(),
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
            base: DialogBase::Dialog(gpui_base::Dialog::new(cx)),
            style: StyleRefinement::default(),
            title: None,
            footer: None,
            content: None,
            children: Vec::new(),
            width: px(DIALOG_WIDTH),
            max_width: None,
            close_button: true,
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
        this.base = DialogBase::Alert(gpui_base::AlertDialog::new(cx));
        this.close_button = false;
        this.overlay_closable = false;
        this
    }
    pub fn title(mut self, title: impl IntoElement) -> Self {
        self.title = Some(title.into_any_element());
        self
    }
    pub fn content<F>(mut self, builder: F) -> Self
    where
        F: Fn(DialogContent, &mut Window, &mut App) -> DialogContent + 'static,
    {
        self.content = Some(Rc::new(builder));
        self
    }
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
    pub fn button_props(mut self, props: DialogButtons) -> Self {
        self.button_props = props;
        self
    }
    pub fn close_button(mut self, value: bool) -> Self {
        self.close_button = value;
        self
    }

    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    pub fn sheet(mut self) -> Self {
        self.sheet = true;
        self
    }
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self
    }
    pub fn width(self, width: impl Into<Pixels>) -> Self {
        self.w(width)
    }
    pub fn wide(self) -> Self {
        self.w(px(DIALOG_WIDE_WIDTH))
    }
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self
    }
    pub fn overlay_closable(mut self, value: bool) -> Self {
        self.overlay_closable = value;
        self
    }
    pub fn keyboard(mut self, value: bool) -> Self {
        self.keyboard = value;
        self
    }
    pub fn on_ok(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.button_props = self.button_props.on_ok(handler);
        self
    }
    pub fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.button_props = self.button_props.on_cancel(handler);
        self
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
    pub(crate) fn focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus_handle = focus;
        self
    }
    pub(crate) fn presence(mut self, presence: PresenceSample) -> Self {
        self.presence = Some(presence);
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}
impl Styled for Dialog {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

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
                el.left(x)
                    .top(y + motion::lift(progress))
                    .w(width)
                    .when_some(self.max_width, |el, width| el.max_w(width))
                    .max_h(viewport.height - y - inset)
                    .min_h_24()
                    .flex()
                    .flex_col()
                    .gap(inset)
                    .p(inset)
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(crate::material::radius_overlay(cx))
                    .shadow_xl()
            })
            .occlude()
            .opacity(progress)
            .refine_style(&self.style)
            .when(as_sheet, |el| {
                el.role(gpui::Role::Dialog)
                    .debug_selector(|| "dialog-sheet".into())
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
            .when(!self.children.is_empty(), |el| el.children(self.children))
            .when_some(self.footer, |el, footer| el.child(footer))
            .when(self.close_button, |el| {
                el.child(
                    gpui_base::DialogClose::new()
                        .absolute()
                        .top_2()
                        .right_2()
                        .child(
                            Button::new(("dialog-close-button", self.layer))
                                .ghost()
                                .small()
                                .icon(IconName::Close),
                        ),
                )
            });
        let popup = crate::material::raised(popup).when(exiting, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_scroll(|_, _, cx| cx.stop_propagation()),
            )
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
                self.layer,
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
    pub fn title(mut self, title: impl IntoElement) -> Self {
        self.title = Some(title.into_any_element());
        self
    }
    pub fn description(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
    pub fn button_props(mut self, props: DialogButtons) -> Self {
        self.button_props = props;
        self
    }
    pub fn width(mut self, width: impl Into<Pixels>) -> Self {
        self.base = self.base.width(width);
        self
    }
    pub fn wide(mut self) -> Self {
        self.base = self.base.wide();
        self
    }
    pub fn show_cancel(mut self, value: bool) -> Self {
        self.button_props.show_cancel = value;
        self
    }
    pub fn close_button(mut self, value: bool) -> Self {
        self.base = self.base.close_button(value);
        self
    }
    pub fn keyboard(mut self, value: bool) -> Self {
        self.base = self.base.keyboard(value);
        self
    }
    pub fn on_ok(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.button_props = self.button_props.on_ok(handler);
        self
    }
    pub fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.button_props = self.button_props.on_cancel(handler);
        self
    }
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_close(handler);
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
                .unwrap_or_else(|| crate::tr!("settings.cancel").into_owned().into());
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
            .unwrap_or_else(|| crate::tr!("dialog.ok").into_owned().into());
        let ok = Button::new("alert-ok")
            .label(ok_label)
            .with_variant(self.button_props.ok_variant)
            .on_click(move |event, window, cx| {
                if on_ok(event, window, cx) {
                    window.close_dialog(cx);
                }
            });
        let footer = self.footer.take().unwrap_or_else(|| {
            DialogActions::new()
                .children(cancel)
                .child(ok)
                .into_any_element()
        });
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
