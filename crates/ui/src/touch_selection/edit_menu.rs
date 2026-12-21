use crate::ui_prelude::*;
use std::rc::Rc;

#[cfg(target_os = "ios")]
use gpui::canvas;
use gpui::{Bounds, ClickEvent, Corners, RenderOnce, deferred};
use gpui_base::{Placement, Positioner};

use crate::material;

type ItemHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct EditMenuItem {
    label: SharedString,
    selector: &'static str,
    icon: Option<crate::icon::IconName>,
    on_click: ItemHandler,
    #[cfg(target_os = "ios")]
    native_paste: bool,
}

impl EditMenuItem {
    pub(crate) fn new(
        selector: &'static str,
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            selector,
            icon: None,
            on_click: Rc::new(on_click),
            #[cfg(target_os = "ios")]
            native_paste: false,
        }
    }

    pub(crate) fn icon(mut self, icon: crate::icon::IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(crate) fn native_paste(self) -> Self {
        #[cfg(target_os = "ios")]
        {
            Self {
                native_paste: true,
                ..self
            }
        }
        #[cfg(not(target_os = "ios"))]
        {
            self
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct EditMenu {
    id: ElementId,
    anchor: Bounds<Pixels>,
    items: Vec<EditMenuItem>,
    open: bool,
    touch: bool,
}

impl EditMenu {
    pub(crate) fn new(id: impl Into<ElementId>, anchor: Bounds<Pixels>) -> Self {
        Self {
            id: id.into(),
            anchor,
            items: Vec::new(),
            open: true,
            touch: true,
        }
    }

    pub(crate) fn pointer(mut self) -> Self {
        self.touch = false;
        self
    }

    pub(crate) fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub(crate) fn items(mut self, items: impl IntoIterator<Item = EditMenuItem>) -> Self {
        self.items.extend(items);
        self
    }
}

const GAP: Pixels = px(8.);

impl RenderOnce for EditMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let presence = crate::motion::appear((id.clone(), "presence"), self.open, window, cx);
        if !presence.should_render() {
            return gpui::Empty.into_any_element();
        }
        let progress = presence.progress;
        let radius = material::radius_overlay(cx);
        let inner_radius = radius - px(1.);
        let hairline = cx.theme().border;
        #[cfg(target_os = "ios")]
        let (foreground, background) = (cx.theme().foreground, cx.theme().popover);
        let touch = self.touch;
        let last = self.items.len().saturating_sub(1);
        let items = self
            .items
            .into_iter()
            .enumerate()
            .map(|(ix, item)| (SharedString::from(item.selector), (ix, item)))
            .collect::<Vec<_>>();
        let items = crate::motion::keyed_across(
            (id.clone(), "items"),
            items,
            window,
            cx,
            move |_, (ix, item), _, _| {
                let (ix, item) = (*ix, item.clone());
                let on_click = item.on_click;
                #[cfg(target_os = "ios")]
                let native_paste = item.native_paste;
                #[cfg(not(target_os = "ios"))]
                let native_paste = false;
                let corner = |on: bool| if on { inner_radius } else { px(0.) };
                let corners = Corners {
                    top_left: corner(ix == 0),
                    bottom_left: corner(ix == 0),
                    top_right: corner(ix == last),
                    bottom_right: corner(ix == last),
                };
                let selector = item.selector;
                let button = Button::new(selector).ghost();
                let button = match (touch, item.icon) {
                    (true, _) => button
                        .with_size(px(material::TOUCH_TARGET))
                        .touch(true)
                        .text_size(px(17.)),
                    (false, Some(icon)) => button.small().icon(icon),
                    (false, None) => button.small(),
                };
                let button = button
                    .rounded_corners(corners)
                    .tab_stop(false)
                    .focusable(false)
                    .dbg(format!("edit-menu-{selector}"))
                    .on_click(move |_: &ClickEvent, window, cx| on_click(window, cx));
                let button = if native_paste {
                    button.aria_label(item.label.clone()).child(
                        div()
                            .text_color(gpui::transparent_black())
                            .child(item.label),
                    )
                } else {
                    button.label(item.label)
                };
                let button = button.into_any_element();
                #[cfg(target_os = "ios")]
                let button = if native_paste {
                    kids!(
                        div().relative().flex(),
                        button,
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, _, _| {
                                gpui_ios::set_paste_control(Some(gpui_ios::PasteControl {
                                    bounds,
                                    foreground,
                                    background,
                                    corner_radius: inner_radius,
                                }))
                            },
                        )
                        .fill_abs()
                    )
                    .into_any_element()
                } else {
                    button
                };
                kids!(h_flex()
                    .h_full()
                    .items_stretch(), if ix > 0 => div().flex_shrink_0().w(px(1.)).bg(hairline), button)
                    .into_any_element()
            },
        );
        deferred(
            Positioner::side(self.anchor)
                .placement(Placement::Top)
                .boundary(window.fully_visible_bounds())
                .offset(GAP)
                .occlude()
                .child(kids!(div()
                        .relative()
                        .opacity(progress)
                        .top(crate::motion::lift(progress)), items.render(
                                material::overlay_contour(
                                    h_flex().relative().items_stretch().overflow_hidden(),
                                    cx,
                                )
                                .rounded(radius)
                                .dbg("edit-menu"),
                            ), if !self.open => crate::motion::shield())),
        )
        .with_priority(gpui_base::POPUP_PRIORITY)
        .into_any_element()
    }
}
