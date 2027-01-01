use crate::ui_prelude::*;
use std::rc::Rc;

use crate::scene::{Activation, Control};
use fuju::{Corners, Rect};

use crate::overlay::Placement;

use crate::material;

type ItemHandler = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

#[derive(Clone)]
pub(crate) struct EditMenuItem {
    label: SmolStr,
    selector: &'static str,
    icon: Option<crate::icon::IconName>,
    on_click: ItemHandler,
}

impl EditMenuItem {
    pub(crate) fn new(
        selector: &'static str,
        label: impl Into<SmolStr>,
        on_click: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            selector,
            icon: None,
            on_click: Rc::new(on_click),
        }
    }

    pub(crate) fn icon(mut self, icon: crate::icon::IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

pub(crate) struct EditMenu {
    id: ViewKey,
    anchor: Rect,
    items: Vec<EditMenuItem>,
    open: bool,
    touch: bool,
}

impl EditMenu {
    pub(crate) fn new(id: impl Into<ViewKey>, anchor: Rect) -> Self {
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

const GAP: f32 = 8.;

impl Control for EditMenu {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let id = self.id;
        let presence = crate::motion::appear((id.clone(), "presence"), self.open, window, cx);
        if !presence.should_render() {
            return crate::scene::block().widget();
        }
        let progress = presence.progress;
        let radius = material::radius_overlay(cx);
        let inner_radius = radius - 1.;
        let hairline = cx.theme().border;
        let touch = self.touch;
        let last = self.items.len().saturating_sub(1);
        let items = self
            .items
            .into_iter()
            .enumerate()
            .map(|(ix, item)| (SmolStr::from(item.selector), (ix, item)))
            .collect::<Vec<_>>();
        let items = crate::motion::keyed_across(
            (id.clone(), "items"),
            items,
            window,
            cx,
            move |_, (ix, item), _, _| {
                let (ix, item) = (*ix, item.clone());
                let on_click = item.on_click;
                let corner = |on: bool| if on { inner_radius } else { 0. };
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
                        .with_size(material::TOUCH_TARGET)
                        .touch(true)
                        .text_size(17.),
                    (false, Some(icon)) => button.small().icon(icon),
                    (false, None) => button.small(),
                };
                let button = button
                    .rounded_corners(corners)
                    .focusable(false)
                    .dbg(format!("edit-menu-{selector}"))
                    .on_activate(move |_: &Activation, window, cx| on_click(window, cx));
                let button = button.label(item.label);
                #[cfg(target_os = "ios")]
                let button = if touch && selector == "paste" {
                    button.widget().decorate(|mut block, _, _| {
                        block.input().handlers.push(Box::new(|page, view| {
                            page.inspect(|_, cx| {
                                cx.system(crate::session::SystemRequest::PasteControl(view.id()))
                            });
                            view
                        }));
                        block
                    })
                } else {
                    button.widget()
                };
                kids!(hstack()
                    .fill_height()
                    .items_stretch(), if ix > 0 => block().flex_shrink(0.).width(1.).background(hairline), button)
                    .widget()
            },
        );
        block()
            .on_any_press(|_, _, cx| cx.stop_propagation())
            .popup(fuju::PopupOptions {
                margin: 8.,
                gap: GAP,
                align: fuju::PopupAlign::Center,
                ..crate::overlay::floating(
                    if self.open {
                        fuju::PopupMode::NonModal
                    } else {
                        fuju::PopupMode::Passive
                    },
                    fuju::Placement::Relative {
                        bounds: Some(self.anchor),
                        side: Placement::Top,
                    },
                )
            })
            .max_width((window.viewport_size().width - 16.).max(0.))
            .opacity(progress)
            .child(
                items.render(
                    material::overlay_contour(hstack().items_stretch().clip(), cx)
                        .round(radius)
                        .dbg("edit-menu"),
                ),
            )
            .widget()
    }
}
