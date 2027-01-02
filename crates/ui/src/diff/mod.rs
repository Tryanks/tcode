use crate::scene::RunStyle;
use crate::ui_prelude::*;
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
    pub(crate) whitespace_style: RunStyle,
}

impl RenderAppearance {
    pub(crate) fn of(cx: &ClientUi) -> Self {
        let theme = crate::theme::palette(cx.theme().mode, cx);
        Self {
            theme: theme.highlight_theme.clone(),
            colors: model::DiffColors {
                added_word_bg: theme.success_border,
                removed_word_bg: theme.danger_border,
            },
            whitespace_style: RunStyle {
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
        tr!("diff.unified_view")
    } else {
        tr!("diff.split_view")
    }
    .into_owned();
    [
        (actions[0], ids[0], IconName::PanelLeft, split, split_label),
        (
            actions[1],
            ids[1],
            IconName::Menu,
            wrap,
            tr_s!("diff.toggle_wrap"),
        ),
        (
            actions[2],
            ids[2],
            IconName::Eye,
            ignore_ws,
            tr_s!("diff.toggle_whitespace"),
        ),
        (
            actions[3],
            ids[3],
            IconName::CaseSensitive,
            show_invisibles,
            tr_s!("diff.toggle_invisibles"),
        ),
    ]
}

pub(crate) fn line_stats(
    added: u64,
    removed: u64,
    compact: bool,
    pr_style: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    let row = if pr_style {
        hstack().gap(4.0)
    } else {
        hstack().gap(8.0)
    };
    let removed_el = if pr_style {
        fade_text(format!("−{removed}")).widget()
    } else {
        crate::scene::IntoWidget::widget(format!("-{removed}"))
    };
    kids!(
        row.fixed().text_meta_mono(compact, cx),
        block()
            .ink(cx.theme().success_foreground)
            .child(format!("+{added}")),
        block().ink(cx.theme().danger_foreground).child(removed_el)
    )
}
