use gpui::{
    AnyElement, App, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, Stateful, Styled, div,
};

use crate::{
    icon::{Icon, IconName},
    theme::ActiveTheme as _,
    typography::TextRole as _,
};

pub(crate) trait DbgExt: InteractiveElement + Sized {
    fn dbg(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.debug_selector(move || selector.clone())
    }

    fn id_dbg(self, id: impl Into<SharedString>) -> Stateful<Self> {
        let id = id.into();
        self.id(id.clone()).dbg(id.as_ref())
    }
}

impl<T: InteractiveElement> DbgExt for T {}

pub(crate) trait StyledUiExt: Styled + Sized {
    fn grow_min(self) -> Self {
        self.flex_1().min_w_0()
    }

    fn grow_clip(self) -> Self {
        self.flex_1().min_w_0().overflow_hidden()
    }

    fn full_min(self) -> Self {
        self.w_full().min_w_0()
    }

    fn clip_min(self) -> Self {
        self.min_w_0().overflow_hidden()
    }

    fn grow_min_h(self) -> Self {
        self.flex_1().min_h_0()
    }

    fn full_min_h(self) -> Self {
        self.size_full().min_h_0()
    }

    fn fill_abs(self) -> Self {
        self.absolute().inset_0()
    }

    fn center(self) -> Self {
        self.flex().items_center().justify_center()
    }

    fn border_box(self, radius: Pixels, color: Hsla) -> Self {
        self.rounded(radius).border_1().border_color(color)
    }

    fn gap_xxs(self, cx: &App) -> Self {
        self.gap(cx.theme().tokens.spacing.xxs)
    }

    fn gap_xs(self, cx: &App) -> Self {
        self.gap(cx.theme().tokens.spacing.xs)
    }

    fn gap_sm(self, cx: &App) -> Self {
        self.gap(cx.theme().tokens.spacing.sm)
    }

    fn gap_md(self, cx: &App) -> Self {
        self.gap(cx.theme().tokens.spacing.md)
    }

    fn gap_lg(self, cx: &App) -> Self {
        self.gap(cx.theme().tokens.spacing.lg)
    }

    fn fg(self, cx: &App) -> Self {
        self.text_color(cx.theme().foreground)
    }

    fn muted_fg(self, cx: &App) -> Self {
        self.text_color(cx.theme().muted_foreground)
    }

    fn mono(self, cx: &App) -> Self {
        self.font_family(cx.theme().mono_font_family.clone())
    }

    fn text_xs_tok(self, cx: &App) -> Self {
        self.text_token(&cx.theme().tokens.typography.xs)
    }
}

impl<T: Styled> StyledUiExt for T {}

pub(crate) trait ParentUiExt: ParentElement + Sized {
    fn child_if<E: IntoElement>(self, cond: bool, f: impl FnOnce() -> E) -> Self {
        if cond { self.child(f()) } else { self }
    }

    fn child_opt<T, E: IntoElement>(self, opt: Option<T>, f: impl FnOnce(T) -> E) -> Self {
        if let Some(value) = opt {
            self.child(f(value))
        } else {
            self
        }
    }

    fn spacer(self) -> Self {
        self.child(div().flex_1())
    }
}

impl<T: ParentElement> ParentUiExt for T {}

pub(crate) fn empty() -> AnyElement {
    div().into_any_element()
}

pub(crate) fn fade_body(text: impl Into<SharedString>, compact: bool, cx: &App) -> Div {
    crate::typography::body(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn fade_secondary(text: impl Into<SharedString>, compact: bool, cx: &App) -> Div {
    crate::typography::secondary(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn fade_caption(text: impl Into<SharedString>, cx: &App) -> Div {
    crate::typography::caption(crate::widgets::fade_text(text), cx).clip_min()
}

pub(crate) fn fade_mono(text: impl Into<SharedString>, compact: bool, cx: &App) -> Div {
    crate::typography::meta_mono(crate::widgets::fade_text(text), compact, cx).clip_min()
}

pub(crate) fn muted_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon).text_color(cx.theme().muted_foreground)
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
        $( let __el = __el.on_action($cx.listener($handler)); )+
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
    pub(crate) use crate::scroll::ScrollableElement as _;
    pub(crate) use crate::sizing::Sizable as _;
    pub(crate) use crate::theme::ActiveTheme as _;
    pub(crate) use crate::typography::TextRole as _;
    pub(crate) use crate::widgets::TooltipTrigger as _;
    pub(crate) use crate::widgets::button::{Button, ButtonVariants as _};
    pub(crate) use crate::widgets::{fade_box, fade_flex, fade_text};
    pub(crate) use crate::{ContextSpawnExt as _, WindowSpawnExt as _, ss, tr, tr_s};
    pub(crate) use gpui::prelude::FluentBuilder as _;
    pub(crate) use gpui::{
        AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement,
        IntoElement, ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement,
        Styled, Window, div, px,
    };
    pub(crate) use gpui_base::{h_flex, v_flex};
}
