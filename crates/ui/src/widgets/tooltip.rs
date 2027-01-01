use crate::dsl::StyledUiExt as _;
use std::rc::Rc;

use crate::overlay::{TooltipBuilder, TooltipHost, TooltipOwner};
use crate::scene::{Container, Decorate, Interactive, IntoWidget, Skin, ViewKey, Widget, block};
use crate::session::{ClientUi, Model, Surface};
use crate::{theme::ActiveTheme as _, typography::TextRole as _};
use fuju::Rect;

use crate::scene::Decorate as _;
use smol_str::SmolStr;

enum TooltipContent {
    Text(SmolStr),
    Element(ElementBuilder),
}

type ElementBuilder = Box<dyn Fn(&mut Surface, &mut ClientUi) -> Widget>;

pub struct Tooltip {
    style: Skin,
    content: TooltipContent,
}

impl Tooltip {
    pub fn new(text: impl Into<SmolStr>) -> Self {
        Self {
            style: Skin::default(),
            content: TooltipContent::Text(text.into()),
        }
    }

    pub fn element<E, F>(builder: F) -> Self
    where
        E: IntoWidget,
        F: Fn(&mut Surface, &mut ClientUi) -> E + 'static,
    {
        Self {
            style: Skin::default(),
            content: TooltipContent::Element(Box::new(move |window, cx| {
                builder(window, cx).widget()
            })),
        }
    }

    pub(crate) fn surface(&self, progress: f32, window: &mut Surface, cx: &mut ClientUi) -> Widget {
        crate::scene::hstack()
            .id("tooltip-popup")
            .top(crate::motion::lift(progress))
            .opacity(progress)
            .font_family(cx.theme().font_family.clone())
            .margin(4.0)
            .background(cx.theme().popover)
            .fg(cx)
            .border(1.)
            .border_color(cx.theme().border)
            .shadow_medium()
            .round(8.)
            .pad_y(5.)
            .pad_x(8.)
            .text_token(&cx.theme().tokens.typography.sm)
            .refine_style(&self.style)
            .child(block().child(match &self.content {
                TooltipContent::Text(text) => text.clone().widget(),
                TooltipContent::Element(builder) => builder(window, cx),
            }))
            .widget()
    }
}

crate::impl_styled!(Tooltip => style);

pub trait TooltipTrigger: Container + Interactive + Sized {
    fn with_text_tooltip(self, text: impl Into<SmolStr>) -> Self {
        let text = text.into();
        self.with_tooltip(move |_, _| Tooltip::new(text.clone()))
    }

    fn with_tooltip(
        self,
        build: impl Fn(&mut Surface, &mut ClientUi) -> Tooltip + 'static,
    ) -> Self {
        self.with_tooltip_on(false, build)
    }

    fn with_tooltip_on(
        self,
        tap: bool,
        build: impl Fn(&mut Surface, &mut ClientUi) -> Tooltip + 'static,
    ) -> Self {
        let build: TooltipBuilder = Rc::new(build);
        self.prepare(move |base, window, cx| {
            let owner = window.local("tooltip", cx, |_, _| TooltipOwner::default());
            let bounds = window.remember::<Rc<std::cell::Cell<Rect>>>("tooltip-bounds");
            let layout = bounds.clone();
            let tap_owner = owner.clone();
            let tapped = build.clone();
            let area = bounds.clone();
            base.on_layout(move |r, _, _| layout.set(r))
                .on_hover(move |hovered, w, cx| {
                    let part = (*hovered && !w.last_input_was_touch())
                        .then(|| (0, bounds.get(), build.clone()));
                    track_part(&owner, part, w, cx);
                })
                .on_input(false, move |e, _, w, cx| {
                    if tap
                        && matches!(e, fuju::Event::PointerUp { .. })
                        && let Some(host) = TooltipHost::of(w, cx)
                    {
                        host.update(cx, |host, cx| {
                            host.show_for_tap(&tap_owner, area.get(), tapped.clone(), w, cx)
                        });
                    }
                })
        })
    }
}
impl<E: Container + Interactive> TooltipTrigger for E {}

pub fn tooltip_area(
    id: impl Into<ViewKey>,
    child: impl IntoWidget,
    build: impl Fn(&mut Surface, &mut ClientUi) -> Tooltip + 'static,
) -> impl IntoWidget {
    let id = id.into();
    child
        .widget()
        .decorate(move |block, _, _| block.id(id).with_tooltip(build))
}

pub(crate) type TooltipPart = (usize, Rect, TooltipBuilder);
pub(crate) fn track_part(
    owner: &Model<TooltipOwner>,
    part: Option<TooltipPart>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let index = part.as_ref().map(|(i, _, _)| *i);
    if owner.read(cx).hovered.replace(index) == index {
        return;
    }
    let Some(host) = TooltipHost::of(window, cx) else {
        return;
    };
    host.update(cx, |host, cx| match part {
        Some((i, bounds, build)) => host.request_show(owner, i, bounds, build, window, cx),
        None => host.request_hide(owner, window, cx),
    });
}
