use crate::scene::Block;
use crate::scene::Decorate as _;
use crate::ui_prelude::*;
use fuju::Color;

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

pub(crate) fn event_card(cx: &ClientUi) -> Block {
    let theme = cx.theme();
    vstack()
        .fill_width()
        .round(RADIUS)
        .border(1.)
        .border_color(theme.border)
        .background(fill(cx))
        .clip()
}

pub(crate) fn raised_event_card(cx: &ClientUi) -> Block {
    event_card(cx)
        .background(cx.theme().popover.blend(fill(cx)))
        .shadow_small()
}

fn fill(cx: &ClientUi) -> Color {
    cx.theme().foreground.opacity(0.03)
}

pub(crate) fn header(slim: bool, cx: &ClientUi) -> Block {
    hstack()
        .full_min()
        .items_center()
        .pad_x(CARD_INSET)
        .pad_y(if slim { 9. } else { 12. })
        .gap(10.)
        .text_xs_tok(cx)
        .fg(cx)
}

pub(crate) fn tinted_tile(icon: IconName, tone: StatusTone, cx: &ClientUi) -> Block {
    tile_in(Icon::new(icon), tone.foreground(cx), tone.subtle(cx))
}

fn neutral_tile(cx: &ClientUi) -> Color {
    cx.theme().foreground.opacity(0.07)
}

fn tile_in(icon: Icon, color: Color, bg: Color) -> Block {
    block()
        .fixed()
        .size(TILE)
        .round(TILE_RADIUS)
        .background(bg)
        .center()
        .child(icon.size(TILE_ICON).ink(color))
}

pub(crate) fn icon_tile(icon: IconName, cx: &ClientUi) -> Block {
    tile_in(
        Icon::new(icon),
        cx.theme().muted_foreground,
        neutral_tile(cx),
    )
}

pub(crate) fn header_text(
    title: impl Into<SmolStr>,
    subtitle: Option<SmolStr>,
    cx: &ClientUi,
) -> Block {
    let theme = cx.theme();
    vstack()
        .grow_clip()
        .child(
            block()
                .min_width(0.0)
                .text_token(&theme.tokens.typography.sm)
                .font_medium()
                .child(fade_text(title.into())),
        )
        .when_some(subtitle, |text, subtitle| {
            text.child(
                block()
                    .min_width(0.0)
                    .text_token(&theme.tokens.typography.xs)
                    .ink(theme.muted_foreground)
                    .child(fade_text(subtitle)),
            )
        })
}

pub(crate) fn status(
    glyph: Option<Widget>,
    label: impl Into<SmolStr>,
    color: Color,
    cx: &ClientUi,
) -> Block {
    kids!(
        hstack()
            .fixed()
            .items_center()
            .gap_xs(cx)
            .text_xs_tok(cx)
            .ink(color),
        ..glyph,
        label.into()
    )
}

pub(crate) fn section(cx: &ClientUi) -> Block {
    let theme = cx.theme();
    vstack()
        .full_min()
        .pad_x(CARD_INSET)
        .pad_y(11.)
        .gap(theme.tokens.spacing.sm)
        .border_top(1.)
        .border_color(theme.border)
        .text_token(&theme.tokens.typography.sm)
}

pub(crate) fn fold_section<E: IntoWidget>(
    motion: &crate::motion::owned::Owned,
    key: impl Into<SmolStr>,
    expanded: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> E,
) -> Option<Widget> {
    motion.fold_if(key, expanded, window, cx, |window, cx| {
        section(cx).child(build(window, cx))
    })
}

pub(crate) fn footer(cx: &ClientUi) -> Block {
    let theme = cx.theme();
    hstack()
        .fill_width()
        .items_center()
        .justify_end()
        .pad_x(CARD_INSET)
        .pad_y(theme.tokens.spacing.sm)
        .gap(theme.tokens.spacing.sm)
        .border_top(1.)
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
    pub(crate) fn space(self) -> f32 {
        match self {
            Self::Body | Self::Meta => 6.,
            Self::Actions => 10.,
            Self::Fold => 8.,
        }
    }
}

pub(crate) fn comment_card(cx: &ClientUi) -> Block {
    event_card(cx).pad_x(CARD_INSET).pad_y(COMMENT_INSET_Y)
}

pub(crate) fn comment_header(cx: &ClientUi) -> Block {
    hstack()
        .full_min()
        .items_center()
        .gap(AVATAR_GAP)
        .text_xs_tok(cx)
        .fg(cx)
}

pub(crate) fn avatar(icon: Icon, cx: &ClientUi) -> Block {
    let color = icon
        .explicit_text_color()
        .unwrap_or(cx.theme().muted_foreground);
    block()
        .fixed()
        .size(AVATAR)
        .pill()
        .background(neutral_tile(cx))
        .center()
        .child(icon.size(AVATAR_GLYPH).ink(color))
}

pub(crate) fn under_header(beat: Beat) -> Block {
    vstack().full_min().pad_left(INDENT).pad_top(beat.space())
}

pub(crate) fn meta_line(items: Vec<Widget>, cx: &ClientUi) -> Option<Block> {
    let mut items = items.into_iter();
    let first = items.next()?;
    Some(kids!(
        hstack()
            .full_min()
            .flex_wrap()
            .items_center()
            .gap_x(META_GAP)
            .text_xs_tok(cx)
            .ink(cx.theme().muted_foreground),
        first,
        ..items.map(|item| {
            kids!(
                hstack().min_width(0.0).gap(META_GAP).items_center(),
                block().fixed().child("·"),
                item
            )
        })
    ))
}

pub(crate) type Toggle =
    std::rc::Rc<dyn Fn(&crate::scene::Activation, &mut Surface, &mut ClientUi)>;

const RECEIVED_MAX_HEIGHT: f32 = 320.;

pub(crate) struct Received {
    pub(crate) key: String,
    pub(crate) label: SmolStr,
    pub(crate) text: SmolStr,
    pub(crate) expanded: bool,
    pub(crate) on_toggle: Toggle,
    pub(crate) on_copy: Option<Toggle>,
}

impl Received {
    pub(crate) fn toggle(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        self.disclosure(false, motion, window, cx)
    }

    pub(crate) fn trailing_toggle(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        self.disclosure(true, motion, window, cx)
    }

    fn disclosure(
        &self,
        chevron_last: bool,
        motion: &crate::motion::owned::Owned,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        let key = &self.key;
        let on_toggle = self.on_toggle.clone();
        let chevron = crate::widgets::Chevron::owned_icon(
            motion,
            ss!("{key}-chevron"),
            self.expanded,
            window,
            cx,
        )
        .fixed()
        .size(13.);
        let label = block().min_width(0.0).child(fade_text(self.label.clone()));
        let row = super::accessible_clickable(
            hstack(),
            ss!("{key}-toggle"),
            fuju::Role::Button,
            self.label.clone(),
            cx,
        )
        .dbg(format!("{key}-toggle"))
        .aria_expanded(self.expanded)
        .min_width(0.0)
        .gap(4.0)
        .items_center()
        .pointer()
        .text_xs_tok(cx)
        .ink(cx.theme().muted_foreground)
        .on_activate(move |event, window, cx| {
            cx.stop_propagation();
            on_toggle(event, window, cx)
        });
        if chevron_last {
            kids!(row, label, chevron).widget()
        } else {
            kids!(row, chevron, label).widget()
        }
    }

    pub(crate) fn fold_under(
        &self,
        motion: &crate::motion::owned::Owned,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Widget> {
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
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Widget> {
        let (key, text, label) = (self.key.clone(), self.text.clone(), self.label.clone());
        let on_copy = self.on_copy.clone();
        motion.fold_if(
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                block().fill_width().pad_top(4.0).child(kids!(
                    event_card(cx)
                        .pad_x(CARD_INSET)
                        .pad_y(11.)
                        .gap(cx.theme().tokens.spacing.sm),
                    block()
                        .text_xs_tok(cx)
                        .ink(cx.theme().muted_foreground)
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
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Widget> {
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
                    vstack().fill_width().gap(4.0),
                    block()
                        .text_xs_tok(cx)
                        .ink(cx.theme().muted_foreground)
                        .child(label),
                    received_block(&key, text, on_copy, window, cx)
                )
            },
        )
    }

    pub(crate) fn fold_framed(
        &self,
        below: Option<Widget>,
        motion: &crate::motion::owned::Owned,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Widget> {
        let (key, text) = (self.key.clone(), self.text.clone());
        let on_copy = self.on_copy.clone();
        motion.fold_if(
            format!("{key}-fold"),
            self.expanded,
            window,
            cx,
            move |window, cx| {
                block().fill_width().pad_top(4.0).child(kids!(
                    event_card(cx)
                        .pad_x(CARD_INSET)
                        .pad_y(11.)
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
    text: SmolStr,
    on_copy: Option<Toggle>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Block {
    let source = fenced(&text);
    let state = window.local(ss!("{key}-received-text"), cx, |_, cx| {
        crate::markdown::MarkdownState::new(&source, cx)
    });
    state.update(cx, |state, cx| state.set_text(&source, cx));
    let copy = Button::new(ss!("{key}-copy"))
        .ghost_xs()
        .icon(IconName::Copy)
        .tooltip(tr!("chat.copy_text"))
        .dbg(format!("{key}-copy"))
        .on_activate(move |event, window, cx| match &on_copy {
            Some(on_copy) => on_copy(event, window, cx),
            None => cx.copy_text(text.to_string()),
        });
    kids!(
        vstack().fill_width().gap(4.0),
        block()
            .id(ss!("{key}-received-body"))
            .dbg(format!("{key}-body"))
            .fill_width()
            .max_height(RECEIVED_MAX_HEIGHT)
            .overflow_y_scroll_area()
            .child(crate::markdown::MarkdownView::new(&state).selectable(true)),
        block().absolute().top(6.).right(6.).child(copy)
    )
}
