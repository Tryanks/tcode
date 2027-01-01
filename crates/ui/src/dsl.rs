use crate::scene::{Block, Container, Decorate, Interactive, IntoWidget, Widget, block};
use crate::session::ClientUi;
use fuju::Color;
use smol_str::SmolStr;

use crate::{
    icon::{Icon, IconName},
    theme::ActiveTheme as _,
    typography::TextRole as _,
};

pub(crate) trait DbgExt: Interactive + Sized {
    fn dbg(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.test_id(move || selector.clone())
    }

    fn id_dbg(self, id: impl Into<SmolStr>) -> Self {
        let id = id.into();
        self.id(id.clone()).dbg(id.as_str())
    }
}

impl<T: Interactive> DbgExt for T {}

pub(crate) trait StyledUiExt: Decorate + Sized {
    fn grow_min(self) -> Self {
        self.grow().min_width(0.0)
    }

    fn grow_clip(self) -> Self {
        self.grow().min_width(0.0).clip()
    }

    fn full_min(self) -> Self {
        self.fill_width().min_width(0.0)
    }

    fn clip_min(self) -> Self {
        self.min_width(0.0).clip()
    }

    fn grow_min_h(self) -> Self {
        self.grow().min_height(0.0)
    }

    fn full_min_h(self) -> Self {
        self.fill().min_height(0.0)
    }

    fn fill_abs(self) -> Self {
        self.absolute().inset(0.0)
    }

    fn center(self) -> Self {
        self.horizontal().items_center().justify_center()
    }

    fn border_box(self, radius: f32, color: Color) -> Self {
        self.round(radius).border(1.).border_color(color)
    }

    fn gap_xxs(self, cx: &ClientUi) -> Self {
        self.gap(cx.theme().tokens.spacing.xxs)
    }

    fn gap_xs(self, cx: &ClientUi) -> Self {
        self.gap(cx.theme().tokens.spacing.xs)
    }

    fn gap_sm(self, cx: &ClientUi) -> Self {
        self.gap(cx.theme().tokens.spacing.sm)
    }

    fn gap_md(self, cx: &ClientUi) -> Self {
        self.gap(cx.theme().tokens.spacing.md)
    }

    fn gap_lg(self, cx: &ClientUi) -> Self {
        self.gap(cx.theme().tokens.spacing.lg)
    }

    fn fg(self, cx: &ClientUi) -> Self {
        self.ink(cx.theme().foreground)
    }

    fn muted_fg(self, cx: &ClientUi) -> Self {
        self.ink(cx.theme().muted_foreground)
    }

    fn mono(self, cx: &ClientUi) -> Self {
        self.font_family(cx.theme().mono_font_family.clone())
    }

    fn text_xs_tok(self, cx: &ClientUi) -> Self {
        self.text_token(&cx.theme().tokens.typography.xs)
    }
}

impl<T: Decorate> StyledUiExt for T {}

pub(crate) trait ParentUiExt: Container + Sized {
    fn child_if<E: IntoWidget>(self, cond: bool, f: impl FnOnce() -> E) -> Self {
        if cond { self.child(f()) } else { self }
    }

    fn child_opt<T, E: IntoWidget>(self, opt: Option<T>, f: impl FnOnce(T) -> E) -> Self {
        if let Some(value) = opt {
            self.child(f(value))
        } else {
            self
        }
    }

    fn spacer(self) -> Self {
        self.child(block().grow())
    }
}

impl<T: Container> ParentUiExt for T {}

pub(crate) fn empty() -> Widget {
    block().widget()
}

pub(crate) fn fade_body(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Block {
    crate::typography::body(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn fade_secondary(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Block {
    crate::typography::secondary(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn fade_caption(text: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    crate::typography::caption(crate::widgets::fade_text(text), cx).clip_min()
}

pub(crate) fn fade_mono(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Block {
    crate::typography::meta_mono(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn muted_icon(icon: IconName, cx: &ClientUi) -> Icon {
    Icon::new(icon).ink(cx.theme().muted_foreground)
}

macro_rules! kids {
    ($el:expr $(,)?) => {
        $el
    };
    ($el:expr, if $cond:expr => $child:expr $(, $($rest:tt)*)?) => {
        $crate::kids!($el.when($cond, |__el| __el.child($child)) $(, $($rest)*)?)
    };
    ($el:expr, if let Some($pat:pat) = $opt:expr => $child:expr $(, $($rest:tt)*)?) => {
        $crate::kids!($el.when_some($opt, |__el, $pat| __el.child($child)) $(, $($rest)*)?)
    };
    ($el:expr, ..$iter:expr $(, $($rest:tt)*)?) => {
        $crate::kids!($el.children($iter) $(, $($rest)*)?)
    };
    ($el:expr, $child:expr $(, $($rest:tt)*)?) => {
        $crate::kids!($el.child($child) $(, $($rest)*)?)
    };
}
pub(crate) use kids;

macro_rules! on_actions {
    ($el:expr, $cx:expr => $($handler:path),+ $(,)?) => {{
        let __el = $el;
        $( let __el = __el.on_action($cx.handler($handler)); )+
        __el
    }};
}
pub(crate) use on_actions;

macro_rules! update_cb {
    ($entity:expr => |$this:pat_param, $cx:pat_param| $body:expr) => {{
        let __entity = $entity.clone();
        move |_, _, cx| __entity.update(cx, |$this, $cx| $body)
    }};
    ($entity:expr, $($cap:ident),+ $(,)? => |$this:pat_param, $cx:pat_param| $body:expr) => {{
        let __entity = $entity.clone();
        $( let $cap = $cap.clone(); )+
        move |_, _, cx| __entity.update(cx, |$this, $cx| $body)
    }};
}
pub(crate) use update_cb;

macro_rules! update_win_cb {
    ($entity:expr => |$this:pat_param, $win:pat_param, $cx:pat_param| $body:expr) => {{
        let __entity = $entity.clone();
        move |_, $win, cx| __entity.update(cx, |$this, $cx| $body)
    }};
    ($entity:expr, $($cap:ident),+ $(,)? => |$this:pat_param, $win:pat_param, $cx:pat_param| $body:expr) => {{
        let __entity = $entity.clone();
        $( let $cap = $cap.clone(); )+
        move |_, $win, cx| __entity.update(cx, |$this, $cx| $body)
    }};
}
pub(crate) use update_win_cb;

macro_rules! clone_move {
    ($($name:ident $(= $val:expr)?),+ $(,)? => $body:expr) => {{
        $( let $name = $crate::clone_move!(@get $name $(= $val)?); )+
        $body
    }};
    (@get $name:ident) => { $name.clone() };
    (@get $name:ident = $val:expr) => { ($val).clone() };
}
pub(crate) use clone_move;

pub(crate) fn hash_key<T: std::hash::Hash + ?Sized>(value: &T) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[allow(unused_imports)]
pub(crate) mod ui_prelude {
    pub(crate) use crate::dsl::{
        DbgExt as _, ParentUiExt as _, StyledUiExt as _, clone_move, empty, fade_body,
        fade_caption, fade_mono, fade_secondary, hash_key, kids, muted_icon, on_actions, update_cb,
        update_win_cb,
    };
    pub(crate) use crate::icon::{Icon, IconName};
    pub(crate) use crate::overlay::OverlayExt as _;
    pub(crate) use crate::scene::Build as _;
    pub(crate) use crate::scene::{
        Block, Component, Container, Decorate, Interactive, IntoWidget, ViewKey, Widget, block,
    };
    pub(crate) use crate::scene::{hstack, vstack};
    pub(crate) use crate::scroll::ScrollableElement as _;
    pub(crate) use crate::session::{ClientUi, Model, ModelCx, Surface};
    pub(crate) use crate::sizing::Sizable as _;
    pub(crate) use crate::theme::ActiveTheme as _;
    pub(crate) use crate::typography::TextRole as _;
    pub(crate) use crate::widgets::TooltipTrigger as _;
    pub(crate) use crate::widgets::button::{Button, ButtonVariants as _};
    pub(crate) use crate::widgets::{fade_box, fade_flex, fade_text};
    pub(crate) use crate::{ContextSpawnExt as _, WindowSpawnExt as _, ss, tr, tr_s};
    pub(crate) use smol_str::SmolStr;
}
