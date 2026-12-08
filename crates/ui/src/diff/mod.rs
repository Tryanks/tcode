use crate::{icon::IconName, theme::ActiveTheme as _, typography::TextRole as _};
use gpui::{App, HighlightStyle, IntoElement as _, ParentElement as _, Styled as _, div};
use gpui_base::h_flex;
use std::sync::Arc;

pub mod algorithm;
pub(crate) mod list;
pub mod model;
pub mod parse;
mod rows;
mod view;

pub use view::DiffPanel;

pub(crate) struct RenderAppearance {
    pub(crate) theme: Arc<crate::highlight::HighlightTheme>,
    pub(crate) colors: model::DiffColors,
    pub(crate) whitespace_style: HighlightStyle,
}

impl RenderAppearance {
    pub(crate) fn of(cx: &App) -> Self {
        let theme = crate::theme::palette(cx.theme().mode, cx);
        Self {
            theme: theme.highlight_theme.clone(),
            colors: model::DiffColors {
                added_word_bg: theme.success.opacity(0.30),
                removed_word_bg: theme.danger.opacity(0.28),
            },
            whitespace_style: HighlightStyle {
                color: Some(theme.muted_foreground),
                ..Default::default()
            },
        }
    }
}

pub(crate) fn view_toggles<A: Copy>(
    actions: [A; 4],
    ids: [&'static str; 4],
    split: bool,
    wrap: bool,
    ignore_ws: bool,
    show_invisibles: bool,
) -> [(A, &'static str, IconName, bool, String); 4] {
    let split_label = if split {
        crate::tr!("diff.unified_view")
    } else {
        crate::tr!("diff.split_view")
    }
    .into_owned();
    [
        (actions[0], ids[0], IconName::PanelLeft, split, split_label),
        (
            actions[1],
            ids[1],
            IconName::Menu,
            wrap,
            crate::tr_s!("diff.toggle_wrap"),
        ),
        (
            actions[2],
            ids[2],
            IconName::Eye,
            ignore_ws,
            crate::tr_s!("diff.toggle_whitespace"),
        ),
        (
            actions[3],
            ids[3],
            IconName::CaseSensitive,
            show_invisibles,
            crate::tr_s!("diff.toggle_invisibles"),
        ),
    ]
}

pub(crate) fn line_stats(
    added: u64,
    removed: u64,
    compact: bool,
    pr_style: bool,
    cx: &App,
) -> gpui::Div {
    let row = if pr_style {
        h_flex().gap_1()
    } else {
        h_flex().gap_2()
    };
    let removed_el = if pr_style {
        crate::widgets::fade_text(format!("−{removed}")).into_any_element()
    } else {
        gpui::IntoElement::into_any_element(format!("-{removed}"))
    };
    row.flex_none()
        .text_meta_mono(compact, cx)
        .child(
            div()
                .text_color(cx.theme().success)
                .child(format!("+{added}")),
        )
        .child(div().text_color(cx.theme().danger).child(removed_el))
}
