use crate::ui_prelude::*;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use crate::markdown::{MarkdownState, MarkdownView};
use crate::material::event_card;
use crate::scene::Activation;
use crate::widgets::copy::copy_button;
use crate::widgets::menu::{ContextMenuExt as _, PopupMenu};
use agent::{ApprovalOption, ApprovalOptionKind};

use super::assistant::message_items;

pub(crate) type ChooseOption = Rc<dyn Fn(&str, &mut Surface, &mut ClientUi)>;

pub(crate) struct PlanDecision<'a> {
    pub(crate) options: &'a [ApprovalOption],
    pub(crate) enabled: bool,
    pub(crate) on_choose: ChooseOption,
}

pub(crate) struct PlanData<'a> {
    pub(crate) image_host: crate::store::ImageHost,
    pub(crate) id: &'a str,
    pub(crate) text: &'a str,
    pub(crate) copy_text: Arc<str>,
    pub(crate) cwd: &'a Path,
    pub(crate) markdown: Option<Model<MarkdownState>>,
    pub(crate) compact: bool,
    pub(crate) copied: bool,
    pub(crate) expanded: bool,
    pub(crate) decision: Option<PlanDecision<'a>>,
    pub(crate) motion: crate::motion::owned::Owned,
}

pub(crate) fn plan_block(
    data: PlanData<'_>,
    on_toggle: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    on_copy: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> Widget {
    let PlanData {
        image_host,
        id,
        text,
        copy_text,
        cwd,
        markdown,
        compact,
        copied,
        expanded,
        decision,
        motion,
    } = data;
    let theme = cx.theme();
    let menu_items = message_items(copy_text, "plan.md");
    let body = expanded.then(|| {
        markdown.map_or_else(
            || block().child(text.to_string()).widget(),
            |markdown| {
                MarkdownView::new(&markdown)
                    .compact_headings(true)
                    .selectable(true)
                    .image_host(image_host)
                    .base_dir(cwd)
                    .menu_extension(menu_items.clone())
                    .widget()
            },
        )
    });
    let margin_menu = move |menu: PopupMenu, window: &mut Surface, cx: &mut ModelCx<PopupMenu>| {
        menu_items(menu, window, cx)
    };
    let subtitle = (!expanded).then(|| plan_preview(text)).flatten();
    let toggle_id = ss!("plan-toggle-{id}");
    let toggle_selector = format!("plan-toggle-{id}");
    let chevron = Icon::new(if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    })
    .small()
    .fixed()
    .ink(theme.muted_foreground);
    let header = kids!(
        event_card::header(subtitle.is_none(), cx),
        kids!(
            hstack()
                .id(toggle_id)
                .dbg(toggle_selector)
                .grow_min()
                .items_center()
                .gap(10.)
                .pointer()
                .on_activate(on_toggle),
            event_card::icon_tile(IconName::Map, cx),
            event_card::header_text(tr_s!("chat.plan_title"), subtitle, cx,),
            chevron
        ),
        copy_button(&format!("plan:{id}"), copied, compact, on_copy, cx)
            .motion(&motion)
            .context_menu(margin_menu.clone())
            .touch(crate::window_seam::is_mobile(cx))
    );
    let footer = decision.map(|decision| {
        let mut choices = hstack().gap(8.0).items_center().flex_wrap();
        for option in decision.options {
            let on_choose = decision.on_choose.clone();
            let option_id = option.id.clone();
            let button = Button::new(ss!("plan-option-{}", option.id))
                .motion(&motion)
                .chip()
                .touch(compact)
                .disabled(!decision.enabled)
                .label(option.label.clone())
                .map_view(|button| match option.kind {
                    ApprovalOptionKind::AllowOnce | ApprovalOptionKind::AllowAlways => {
                        button.primary()
                    }
                    ApprovalOptionKind::RejectOnce | ApprovalOptionKind::RejectAlways => {
                        button.outline()
                    }
                })
                .on_activate(move |_, window, cx| on_choose(&option_id, window, cx));
            let selector = format!("plan-option-{}", option.id);
            choices = choices.child(block().dbg(selector).child(button));
        }
        kids!(
            event_card::footer(cx).dbg("plan-decision").flex_wrap(),
            block()
                .grow_min()
                .text_secondary(compact, cx)
                .child(tr!("chat.plan_feedback_hint")),
            choices
        )
    });
    event_card::event_card(cx)
        .id(ss!("plan-{id}"))
        .dbg(format!("plan-card-{id}"))
        .fixed()
        .child(header)
        .when_some(body, |card, body| {
            card.child(
                event_card::section(cx)
                    .text_token(&theme.tokens.typography.md)
                    .child(body),
            )
        })
        .children(footer)
        .context_menu(margin_menu)
        .widget()
}

fn plan_preview(markdown: &str) -> Option<SmolStr> {
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.chars().all(|c| c == '-' || c == '=' || c == '*')
            || trimmed.starts_with("```")
        {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches(['>', '-', '*'])
            .trim_start();
        if !cleaned.is_empty() {
            return Some(SmolStr::from(crate::chat::model::one_line(cleaned)));
        }
    }
    None
}
