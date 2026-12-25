use crate::ui_prelude::*;
use gpui::{Div, Hsla};
use gpui_base::StyledExt as _;

use super::{CARD_INSET, StatusTone};

pub(crate) const RADIUS: f32 = 14.;
const TILE: f32 = 32.;
const TILE_RADIUS: f32 = 9.;
const TILE_ICON: f32 = 17.;
const COMMENT_INSET_Y: f32 = 12.;
const AVATAR: f32 = 20.;
const AVATAR_GLYPH: f32 = 12.;
const AVATAR_GAP: f32 = 8.;
const INDENT: f32 = AVATAR + AVATAR_GAP;
const META_GAP: f32 = 6.;

pub(crate) fn event_card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(fill(cx))
        .overflow_hidden()
}

pub(crate) fn raised_event_card(cx: &App) -> super::Raised<Div> {
    super::raised(
        event_card(cx)
            .bg(cx.theme().popover.blend(fill(cx)))
            .shadow_sm(),
    )
}

fn fill(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.03)
}

pub(crate) fn header(slim: bool, cx: &App) -> Div {
    h_flex()
        .full_min()
        .items_center()
        .px(px(CARD_INSET))
        .py(px(if slim { 9. } else { 12. }))
        .gap(px(10.))
        .text_xs_tok(cx)
        .fg(cx)
}

pub(crate) fn tinted_tile(icon: IconName, tone: StatusTone, cx: &App) -> Div {
    tile_in(Icon::new(icon), tone.foreground(cx), tone.subtle(cx))
}

fn neutral_tile(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.07)
}

fn tile_in(icon: Icon, color: Hsla, bg: Hsla) -> Div {
    div()
        .flex_none()
        .size(px(TILE))
        .rounded(px(TILE_RADIUS))
        .bg(bg)
        .center()
        .child(icon.size(px(TILE_ICON)).text_color(color))
}

pub(crate) fn icon_tile(icon: IconName, cx: &App) -> Div {
    tile_in(
        Icon::new(icon),
        cx.theme().muted_foreground,
        neutral_tile(cx),
    )
}

pub(crate) fn header_text(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    v_flex()
        .grow_clip()
        .child(
            div()
                .min_w_0()
                .text_token(&theme.tokens.typography.sm)
                .font_medium()
                .child(fade_text(title.into())),
        )
        .when_some(subtitle, |text, subtitle| {
            text.child(
                div()
                    .min_w_0()
                    .text_token(&theme.tokens.typography.xs)
                    .text_color(theme.muted_foreground)
                    .child(fade_text(subtitle)),
            )
        })
}

pub(crate) fn status(
    glyph: Option<AnyElement>,
    label: impl Into<SharedString>,
    color: Hsla,
    cx: &App,
) -> Div {
    kids!(
        h_flex()
            .flex_none()
            .items_center()
            .gap_xs(cx)
            .text_xs_tok(cx)
            .text_color(color),
        ..glyph,
        label.into()
    )
}

pub(crate) fn section(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .full_min()
        .px(px(CARD_INSET))
        .py(px(11.))
        .gap(theme.tokens.spacing.sm)
        .border_t_1()
        .border_color(theme.border)
        .text_token(&theme.tokens.typography.sm)
}

pub(crate) fn fold_section<E: IntoElement>(
    motion: &crate::motion::owned::Owned,
    key: impl Into<SharedString>,
    expanded: bool,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> E,
) -> Option<AnyElement> {
    motion.fold_if(key, expanded, window, cx, |window, cx| {
        section(cx).child(build(window, cx))
    })
}

pub(crate) fn footer(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .items_center()
        .justify_end()
        .px(px(CARD_INSET))
        .py(theme.tokens.spacing.sm)
        .gap(theme.tokens.spacing.sm)
        .border_t_1()
        .border_color(theme.border)
        .text_token(&theme.tokens.typography.xs)
}

#[derive(Clone, Copy)]
pub(crate) enum Beat {
    Body,
    Meta,
    Actions,
    Fold,
}

impl Beat {
    pub(crate) fn space(self) -> Pixels {
        px(match self {
            Self::Body | Self::Meta => 6.,
            Self::Actions => 10.,
            Self::Fold => 8.,
        })
    }
}

pub(crate) fn comment_card(cx: &App) -> Div {
    event_card(cx).px(px(CARD_INSET)).py(px(COMMENT_INSET_Y))
}

pub(crate) fn comment_header(cx: &App) -> Div {
    h_flex()
        .full_min()
        .items_center()
        .gap(px(AVATAR_GAP))
        .text_xs_tok(cx)
        .fg(cx)
}

pub(crate) fn avatar(icon: Icon, cx: &App) -> Div {
    let color = icon
        .explicit_text_color()
        .unwrap_or(cx.theme().muted_foreground);
    div()
        .flex_none()
        .size(px(AVATAR))
        .rounded_full()
        .bg(neutral_tile(cx))
        .center()
        .child(icon.size(px(AVATAR_GLYPH)).text_color(color))
}

pub(crate) fn under_header(beat: Beat) -> Div {
    v_flex().full_min().pl(px(INDENT)).pt(beat.space())
}

pub(crate) fn meta_line(items: Vec<AnyElement>, cx: &App) -> Option<Div> {
    let mut items = items.into_iter();
    let first = items.next()?;
    Some(kids!(
        h_flex()
            .full_min()
            .flex_wrap()
            .items_center()
            .gap_x(px(META_GAP))
            .text_xs_tok(cx)
            .text_color(cx.theme().muted_foreground),
        first,
        ..items.map(|item| {
            kids!(
                h_flex().min_w_0().gap(px(META_GAP)).items_center(),
                div().flex_none().child("·"),
                item
            )
        })
    ))
}

pub(crate) type Toggle = std::rc::Rc<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

const RECEIVED_MAX_HEIGHT: f32 = 320.;

pub(crate) struct Received {
    pub(crate) key: String,
    pub(crate) label: SharedString,
    pub(crate) text: SharedString,
    pub(crate) expanded: bool,
    pub(crate) on_toggle: Toggle,
    pub(crate) on_copy: Option<Toggle>,
}

impl Received {
    pub(crate) fn toggle(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.disclosure(false, motion, window, cx)
    }

    pub(crate) fn trailing_toggle(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.disclosure(true, motion, window, cx)
    }

    fn disclosure(
        &self,
        chevron_last: bool,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let key = &self.key;
        let on_toggle = self.on_toggle.clone();
        let chevron = crate::widgets::Chevron::owned_icon(
            motion,
            ss!("{key}-chevron"),
            self.expanded,
            window,
            cx,
        )
        .flex_none()
        .size(px(13.));
        let label = div().min_w_0().child(fade_text(self.label.clone()));
        let row = super::accessible_clickable(
            h_flex(),
            ss!("{key}-toggle"),
            gpui::Role::Button,
            self.label.clone(),
            cx,
        )
        .dbg(format!("{key}-toggle"))
        .aria_expanded(self.expanded)
        .min_w_0()
        .gap_1()
        .items_center()
        .cursor_pointer()
        .text_xs_tok(cx)
        .text_color(cx.theme().muted_foreground)
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_toggle(event, window, cx)
        });
        if chevron_last {
            kids!(row, label, chevron).into_any_element()
        } else {
            kids!(row, chevron, label).into_any_element()
        }
    }

    pub(crate) fn fold_under(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (key, text) = (self.key.clone(), self.text.clone());
        let on_copy = self.on_copy.clone();
        motion.fold_if(
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                under_header(Beat::Fold).child(received_block(&key, text, on_copy, window, cx))
            },
        )
    }

    pub(crate) fn fold_below(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (key, text, label) = (self.key.clone(), self.text.clone(), self.label.clone());
        let on_copy = self.on_copy.clone();
        motion.fold_if(
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                div().w_full().pt_1().child(kids!(
                    event_card(cx)
                        .px(px(CARD_INSET))
                        .py(px(11.))
                        .gap(cx.theme().tokens.spacing.sm),
                    div()
                        .text_xs_tok(cx)
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                    received_block(&key, text, on_copy, window, cx)
                ))
            },
        )
    }
}

impl Received {
    pub(crate) fn fold_labelled_in_card(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (key, text, label) = (self.key.clone(), self.text.clone(), self.label.clone());
        let on_copy = self.on_copy.clone();
        fold_section(
            motion,
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                kids!(
                    v_flex().w_full().gap_1(),
                    div()
                        .text_xs_tok(cx)
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                    received_block(&key, text, on_copy, window, cx)
                )
            },
        )
    }

    pub(crate) fn fold_framed(
        &self,
        below: Option<AnyElement>,
        motion: &crate::motion::owned::Owned,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (key, text) = (self.key.clone(), self.text.clone());
        let on_copy = self.on_copy.clone();
        motion.fold_if(
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                div().w_full().pt_1().child(kids!(
                    event_card(cx)
                        .px(px(CARD_INSET))
                        .py(px(11.))
                        .gap(cx.theme().tokens.spacing.sm),
                    received_block(&key, text, on_copy, window, cx),
                    ..below
                ))
            },
        )
    }
}

fn fenced(text: &str) -> String {
    let longest = text
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}text\n{}\n{fence}", text.trim_end_matches('\n'))
}

fn received_block(
    key: &str,
    text: SharedString,
    on_copy: Option<Toggle>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let source = fenced(&text);
    let state = window.use_keyed_state(ss!("{key}-received-text"), cx, |_, cx| {
        crate::markdown::MarkdownState::new(&source, cx)
    });
    state.update(cx, |state, cx| state.set_text(&source, cx));
    let copy = Button::new(ss!("{key}-copy"))
        .ghost_xs()
        .icon(IconName::Copy)
        .tooltip(tr!("chat.copy_text"))
        .dbg(format!("{key}-copy"))
        .on_click(move |event, window, cx| match &on_copy {
            Some(on_copy) => on_copy(event, window, cx),
            None => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string())),
        });
    kids!(
        v_flex().w_full().gap_1().relative(),
        div()
            .id(ss!("{key}-received-body"))
            .dbg(format!("{key}-body"))
            .w_full()
            .max_h(px(RECEIVED_MAX_HEIGHT))
            .overflow_y_scroll_area()
            .child(crate::markdown::MarkdownView::new(&state).selectable(true)),
        div().absolute().top(px(6.)).right(px(6.)).child(copy)
    )
}
