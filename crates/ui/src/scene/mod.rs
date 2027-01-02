mod interaction;
mod list;
mod measure;
mod picture;
pub use fuju::ListPosition;
pub(crate) use list::list_by;
pub use list::{RowList, list};
pub use picture::{Frames, PictureSource, picture};
mod keys;
pub use keys::*;
mod style;
mod text;
pub use text::{RichText, RunStyle};
mod key;

use crate::session::{ClientUi, Model, ModelCx, ModelId, Page, Surface};
use fuju::{Branch, Read, Ui};
pub use interaction::*;
pub use key::ViewKey;
use smol_str::SmolStr;
use std::{cell::RefCell, sync::Arc};
pub use style::*;

pub trait Component: 'static {
    fn view(&mut self, surface: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget
    where
        Self: Sized;
}

pub trait Control: 'static {
    fn compose(self, surface: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget;
}

pub trait IntoWidget: 'static {
    fn widget(self) -> Widget;
}

pub trait Build: Sized {
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
    fn when_some<T>(self, value: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(value) = value {
            f(self, value)
        } else {
            self
        }
    }
    fn map_view<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}

impl<T> Build for T {}

pub trait Container: Sized {
    fn children_mut(&mut self) -> &mut Vec<Widget>;

    fn child(mut self, child: impl IntoWidget) -> Self {
        self.children_mut().push(child.widget());
        self
    }

    fn children(mut self, children: impl IntoIterator<Item = impl IntoWidget>) -> Self {
        self.children_mut()
            .extend(children.into_iter().map(IntoWidget::widget));
        self
    }
}

pub type Block = Box<BlockData>;

#[derive(Default)]
pub struct BlockData {
    pub(crate) skin: Skin,
    pub(crate) input: Input,
    pub(crate) children: Vec<Widget>,
    pub(crate) element: Option<(Box<dyn fuju::Element>, bool)>,
}

pub fn block() -> Block {
    Block::default()
}
pub fn hstack() -> Block {
    block().horizontal().items_center()
}
pub fn vstack() -> Block {
    block()
}

struct Draw<F>(F);
impl<F: Fn(&mut fuju::Canvas) + 'static> fuju::Element for Draw<F> {
    fn paint(&self, canvas: &mut fuju::Canvas) {
        (self.0)(canvas)
    }
}
pub fn canvas(draw: impl Fn(&mut fuju::Canvas) + 'static) -> Block {
    block().element(Draw(draw))
}

impl BlockData {
    pub(crate) fn element(mut self: Box<Self>, element: impl fuju::Element) -> Block {
        self.element = Some((Box::new(element), false));
        self
    }
    pub(crate) fn layout_children(mut self: Box<Self>, element: impl fuju::Element) -> Block {
        self.element = Some((Box::new(element), true));
        self
    }
}

impl Decorate for Block {
    fn style(&mut self) -> &mut Skin {
        &mut self.skin
    }
}

impl Container for Block {
    fn children_mut(&mut self) -> &mut Vec<Widget> {
        &mut self.children
    }
}

impl Interactive for Block {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
}

#[derive(PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Position(usize),
    Named(ViewKey),
    Component(ModelId),
    List(usize),
}

type Factory = Box<dyn FnOnce(&mut Surface, &mut ClientUi) -> Widget>;
type Mount = Box<dyn FnOnce(&mut Branch<Key>, Key, &Page, &Typography)>;

pub struct Widget(Contents);

enum Contents {
    Empty,
    Text(Arc<str>),
    Rich(RichText),
    Block(Block),
    Control(Factory),
    Mount(Option<Key>, Mount),
}

impl Widget {
    pub(crate) fn cycle<T: Clone + PartialEq + 'static>(
        duration: std::time::Duration,
        rest: f32,
        properties: T,
        draw: impl Fn(T, f32, &Typography) -> Block + 'static,
    ) -> Self {
        Self::retained(None, move |branch, key, page, text| {
            let page = page.clone();
            branch.bind_by(
                key,
                (properties, text.clone()),
                PartialEq::eq,
                move |ui, properties| {
                    let phase = ui.cycle(duration, rest);
                    ui.compose(
                        move |rx: &fuju::Rx| (properties.cloned(rx), phase.get(rx)),
                        move |branch, ((props, text), t)| {
                            draw(props, t, &text)
                                .widget()
                                .place(0, branch, &text, &page);
                        },
                    );
                },
            );
        })
    }

    pub(crate) fn retained(
        key: Option<Key>,
        mount: impl FnOnce(&mut Branch<Key>, Key, &Page, &Typography) + 'static,
    ) -> Self {
        Self(Contents::Mount(key, Box::new(mount)))
    }

    pub fn build(f: impl FnOnce(&mut Surface, &mut ClientUi) -> Widget + 'static) -> Self {
        Self(Contents::Control(Box::new(f)))
    }

    pub(crate) fn decorate(
        mut self,
        modify: impl FnOnce(Block, &mut Surface, &mut ClientUi) -> Block + 'static,
    ) -> Self {
        Self::build(move |surface, cx| {
            self.expand(surface, cx);
            let base = match self.0 {
                Contents::Block(block) => block,
                _ => block().child(self),
            };
            modify(base, surface, cx).widget()
        })
    }

    pub(crate) fn positioned(
        self,
        move_to: impl FnMut(&mut fuju::Arrangement, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.decorate(move |mut block, surface, _| {
            let projection = surface.projection.clone();
            block.input.handlers.insert(
                0,
                Box::new(move |page, view| {
                    let page = page.clone();
                    let move_to = RefCell::new(move_to);
                    view.place(move |at| {
                        page.update(|surface, cx| {
                            let previous =
                                std::mem::replace(&mut surface.projection, projection.clone());
                            move_to.borrow_mut()(at, surface, cx);
                            surface.projection = previous;
                        })
                    })
                }),
            );
            block
        })
    }

    fn expand(&mut self, surface: &mut Surface, cx: &mut ClientUi) {
        while let Contents::Control(_) = self.0 {
            let Contents::Control(build) = std::mem::replace(&mut self.0, Contents::Empty) else {
                unreachable!()
            };
            *self = build(surface, cx);
        }
    }

    pub(crate) fn resolve(&mut self, surface: &mut Surface, cx: &mut ClientUi) {
        self.expand(surface, cx);
        self.0 = match std::mem::replace(&mut self.0, Contents::Empty) {
            Contents::Block(mut block) => {
                let scope = surface.enter(block.input.id.as_ref());
                for setup in std::mem::take(&mut block.input.setup) {
                    block = setup(block, surface, cx);
                }
                if block.input.scroll.is_some() {
                    block.input.scroll_owner = surface.projection.clone();
                }
                if let Some(mut ring) = block.input.ring
                    && let Some(id) = block.input.id.as_ref()
                    && block.skin.props.enabled
                {
                    let focus = block
                        .input
                        .focus
                        .get_or_insert_with(|| crate::motion::focus_ring::handle(id, surface, cx));
                    let amount = crate::motion::focus_ring::reveal(focus, surface, cx);
                    if amount > 0. {
                        ring.color = ring.color.opacity(amount);
                        block.skin.props.shadows.push(ring);
                    }
                }
                for child in &mut block.children {
                    child.resolve(surface, cx);
                }
                surface.leave(scope);
                Contents::Block(block)
            }
            other => other,
        };
    }

    pub(crate) fn place(
        self,
        index: usize,
        branch: &mut Branch<Key>,
        parent: &Typography,
        page: &Page,
    ) {
        let key = Key::Position(index);
        match self.0 {
            Contents::Empty => {}
            Contents::Control(_) => unreachable!(),
            Contents::Mount(named, mount) => mount(branch, named.unwrap_or(key), page, parent),
            Contents::Rich(rich) => {
                let mut props = parent.label(rich.text);
                props.pointer_events = fuju::PointerEvents::Children;
                props.spans.extend(
                    rich.marks
                        .into_iter()
                        .map(|(range, style)| style.span(range, parent)),
                );
                branch.node(key, props, |_, _| {}, |_| {});
            }
            Contents::Text(text) => {
                let mut properties = parent.label(text);
                properties.pointer_events = fuju::PointerEvents::Children;
                branch.node(key, properties, |_, _| {}, |_| {});
            }
            Contents::Block(block) => {
                let BlockData {
                    skin,
                    mut input,
                    children,
                    element,
                } = *block;
                let key = input.id.take().map(Key::Named).unwrap_or(key);
                let (mut props, typography) = skin.apply(parent);
                input.describe(&mut props);
                let popup = props.popup.as_ref().map(|o| o.mode);
                branch.node(
                    key,
                    props,
                    |mut view, fresh| {
                        if !fresh || popup.is_some() {
                            page.popup(&mut view, popup);
                        }
                        if let Some((el, layout)) = element {
                            view.set_element(el, layout);
                        }
                        input.attach(page, view, fresh);
                    },
                    |branch| {
                        for (i, child) in children.into_iter().enumerate() {
                            child.place(i, branch, &typography, page);
                        }
                    },
                );
            }
        }
    }
}

impl IntoWidget for Widget {
    fn widget(self) -> Widget {
        self
    }
}
impl IntoWidget for Block {
    fn widget(self) -> Widget {
        Widget(Contents::Block(self))
    }
}

impl<T: IntoWidget> IntoWidget for Option<T> {
    fn widget(self) -> Widget {
        self.map(IntoWidget::widget)
            .unwrap_or(Widget(Contents::Empty))
    }
}

impl<T: Control> IntoWidget for T {
    fn widget(self) -> Widget {
        Widget::build(move |surface, cx| self.compose(surface, cx).widget())
    }
}

macro_rules! labels {
    ($($t:ty),*) => {$(
        impl IntoWidget for $t {
            fn widget(self) -> Widget { Widget(Contents::Text(Arc::from(AsRef::<str>::as_ref(&self)))) }
        }
    )*}
}
labels!(
    SmolStr,
    String,
    &'static str,
    std::borrow::Cow<'static, str>
);

impl IntoWidget for Arc<str> {
    fn widget(self) -> Widget {
        Widget(Contents::Text(self))
    }
}

impl<T: Component> IntoWidget for Model<T> {
    fn widget(self) -> Widget {
        Widget::retained(
            Some(Key::Component(self.id())),
            move |branch, key, page, parent| {
                branch.bind_by(key, parent.clone(), PartialEq::eq, |ui, text| {
                    self.mount_in(ui, page, text);
                });
            },
        )
    }
}

impl<T: Component> Model<T> {
    pub fn mount(&self, ui: &mut Ui, page: &Page) {
        let text = ui.state(Typography::default());
        self.mount_in(ui, page, text.read());
    }

    fn mount_in(&self, ui: &mut Ui, page: &Page, text: Read<Typography>) {
        let model = self.clone();
        mount_view(ui, page, self.id(), text, move |surface, cx| {
            model.update(cx, |value, cx| value.view(surface, cx).widget())
        });
    }
}

pub(crate) fn mount_view(
    ui: &mut Ui,
    page: &Page,
    id: ModelId,
    text: Read<Typography>,
    view: impl Fn(&mut Surface, &mut ClientUi) -> Widget + 'static,
) {
    let projection = crate::session::Projection::new(id);
    let local = RefCell::new(Default::default());
    let app = page.clone();
    let target = page.clone();
    let source = move |rx: &fuju::Rx| {
        let typography = text.cloned(rx);
        let widget = app.project(rx, &projection, |surface, cx| {
            surface.begin(&mut local.borrow_mut());
            let mut widget = view(surface, cx);
            widget.resolve(surface, cx);
            surface.end(&mut local.borrow_mut());
            widget
        });
        (typography, widget)
    };
    ui.compose(
        source,
        move |branch, (typography, widget): (Typography, Widget)| {
            widget.place(0, branch, &typography, &target);
        },
    );
}
