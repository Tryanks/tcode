use crate::scroll::AutoscrollTarget as _;
use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::{ClipboardItem, Hsla};
use gpui_base::StyledExt as _;
use tcode_core::pull_request::{
    self as core_pr, PullRequestKey, PullRequestMergeMethod, PullRequestStackOperation,
    PullRequestState, StackBlocker, StackLayerCondition, StackLayerRole, StackMap,
    StackOperationKind, StackRebaseFailure, StackRebaseGitStep, StackRebaseStep,
    ThreadPullRequestLink,
};
use tcode_protocol::{
    Command, PullRequestActionResult, PullRequestActionState, PullRequestRead,
    PullRequestReadResponse, PullRequestRejection, PullRequestStackActionState,
    PullRequestStackHead, PullRequestStackPushAccess,
};

use super::{
    appearance,
    compose::rejection_reason,
    lifecycle::{Lifecycle, Target, dialog_footer, load_failed_block},
    row_state,
};
use crate::{
    material::{self, StatusTone},
    overlay::Notification,
    store::WorkspaceStore,
    widgets::Popover,
    widgets::spinner::Spinner,
};

crate::tr_scope!("pull_requests.stack.");

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Avail {
    Hidden,
    Disabled(String),
    Enabled,
}

#[derive(Clone)]
pub(super) struct StackOffer {
    pub(super) key: PullRequestKey,
    links: Rc<Vec<ThreadPullRequestLink>>,
    pub(super) operation: Option<PullRequestStackOperation>,
    pub(super) linked: bool,
}

pub(super) type StackId = (String, String, u64);

impl StackOffer {
    pub(super) fn new(
        key: &PullRequestKey,
        links: &[ThreadPullRequestLink],
        operations: &[PullRequestStackOperation],
    ) -> Option<Self> {
        core_pr::stack_map(links, key)?;
        Some(Self {
            key: key.clone(),
            linked: links.iter().any(|link| link.visible() && link.key == *key),
            operation: core_pr::stack_operation(operations, links, key).cloned(),
            links: Rc::new(links.to_vec()),
        })
    }

    pub(super) fn map(&self) -> StackMap<'_> {
        core_pr::stack_map(&self.links, &self.key).expect("a stack offer has a map")
    }

    pub(super) fn base(&self) -> String {
        self.map().stack.base.clone()
    }

    fn running(&self) -> Option<String> {
        Some(match &self.operation.as_ref()?.kind {
            StackOperationKind::Merging { .. } => ts!("disabled_merging"),
            StackOperationKind::MergeUnconfirmed { checked: false, .. } => ts!("waiting_state"),
            StackOperationKind::Rebasing { .. } => ts!("disabled_rebasing"),
            StackOperationKind::MergeUnconfirmed { .. }
            | StackOperationKind::RebaseEnded { .. } => {
                return None;
            }
        })
    }

    pub(super) fn merge(&self, action: Option<&PullRequestActionState>) -> Avail {
        let map = self.map();
        let selected = map.selected();
        let number = self.key.number.to_string();
        if selected.layer.state != PullRequestState::Open
            || action.is_some_and(|action| !action.can_merge || action.queued)
        {
            return Avail::Hidden;
        }
        if let Some(reason) = self.running() {
            return Avail::Disabled(reason);
        }
        if !self.linked {
            return Avail::Disabled(ts!("disabled_not_linked", number = number));
        }
        if action.is_some_and(|action| action.merge_methods.is_empty()) {
            return Avail::Disabled(ts!("no_methods"));
        }
        if selected.draft == Some(true) {
            return Avail::Disabled(ts!("summary_selected_draft", number = number));
        }
        match map.blockers().first() {
            Some((blocker, kind)) => Avail::Disabled(blocked(*blocker, *kind)),
            None => Avail::Enabled,
        }
    }

    pub(super) fn rebase(&self, action: Option<&PullRequestActionState>) -> Avail {
        let map = self.map();
        if map.unmerged().is_empty() || action.is_some_and(|action| !action.can_merge) {
            return Avail::Hidden;
        }
        if matches!(
            self.operation.as_ref().map(|operation| &operation.kind),
            Some(StackOperationKind::Rebasing { .. })
        ) {
            return Avail::Hidden;
        }
        if let Some(reason) = self.running() {
            return Avail::Disabled(reason);
        }
        if action.is_some_and(|action| action.queued) {
            return Avail::Disabled(ts!("disabled_queued"));
        }
        if !self.linked {
            return Avail::Disabled(ts!("disabled_not_linked", number = self.key.number));
        }
        match map
            .rows
            .iter()
            .find(|row| row.layer.state == PullRequestState::Closed)
        {
            Some(row) => Avail::Disabled(ts!("rebase_blocked_closed", number = row.layer.number)),
            None => Avail::Enabled,
        }
    }

    pub(super) fn operation_here(&self) -> Option<&PullRequestStackOperation> {
        self.operation
            .as_ref()
            .filter(|operation| operation.covers(self.key.number))
    }
}

fn blocked(blocker: u64, kind: StackBlocker) -> String {
    match kind {
        StackBlocker::Draft => ts!("blocked_signal_draft", blocker = blocker),
        StackBlocker::Closed => ts!("blocked_signal_closed", blocker = blocker),
    }
}

pub(super) fn list(numbers: &[u64]) -> String {
    match numbers.len() {
        0 => String::new(),
        1 => format!("#{}", numbers[0]),
        2 => ts!("list_two", a = numbers[0], b = numbers[1]),
        3 => ts!("list_three", a = numbers[0], b = numbers[1], c = numbers[2]),
        count if numbers.windows(2).all(|pair| pair[1] == pair[0] + 1) => {
            ts!("list_range", first = numbers[0], last = numbers[count - 1])
        }
        count => ts!("list_count", count = count),
    }
}

use super::short;

fn state_word(state: PullRequestState, draft: bool) -> String {
    tr_s!(match (state, draft) {
        (PullRequestState::Open, true) => "pull_requests.state_draft",
        (PullRequestState::Open, false) => "pull_requests.state_open",
        (PullRequestState::Merged, _) => "pull_requests.state_merged",
        (PullRequestState::Closed, _) => "pull_requests.state_closed",
    })
}

fn state_lower(state: PullRequestState, draft: bool) -> String {
    tr_s!(match (state, draft) {
        (PullRequestState::Open, true) => "pull_requests.state_draft_lower",
        (PullRequestState::Open, false) => "pull_requests.state_open_lower",
        (PullRequestState::Merged, _) => "pull_requests.state_merged_lower",
        (PullRequestState::Closed, _) => "pull_requests.state_closed_lower",
    })
}

fn summary(map: &StackMap<'_>) -> String {
    let selected = map.selected();
    let number = selected.layer.number.to_string();
    match selected.layer.state {
        PullRequestState::Merged => return ts!("summary_merged", number = number),
        PullRequestState::Closed => return ts!("summary_closed", number = number),
        PullRequestState::Open => {}
    }
    if selected.draft == Some(true) {
        return ts!("summary_selected_draft", number = number);
    }
    let blockers = map.blockers();
    if let Some((blocker, kind)) = blockers.first() {
        let mut text = match kind {
            StackBlocker::Draft => {
                ts!("summary_blocked_draft", number = number, blocker = blocker)
            }
            StackBlocker::Closed => {
                ts!("summary_blocked_closed", number = number, blocker = blocker)
            }
        };
        if blockers.len() > 1 {
            text.push(' ');
            text.push_str(&ts!(
                "summary_more",
                count = (blockers.len() - 1).to_string()
            ));
        }
        return text;
    }
    let scope = map.scope();
    if scope.len() <= 1 {
        return ts!("summary_bottom", number = number);
    }
    ts!(
        "summary_scope",
        number = number,
        count = scope.len(),
        base = map.stack.base
    )
}

pub(super) fn merge_tooltip(offer: &StackOffer) -> String {
    let map = offer.map();
    let scope = map.scope();
    let number = offer.key.number.to_string();
    if scope.len() <= 1 {
        return ts!("merge_tooltip_one", number = number, base = map.stack.base);
    }
    ts!(
        "merge_tooltip",
        first = scope[0],
        number = number,
        base = map.stack.base,
        count = scope.len()
    )
}

pub(super) fn merge_count_label(offer: &StackOffer) -> String {
    ts!("merge_count", count = offer.map().scope().len().max(1))
}

pub(super) fn rebase_menu_label() -> String {
    ts!("rebase_menu")
}

pub(super) fn rebase_tooltip(offer: &StackOffer) -> String {
    ts!(
        "rebase_tooltip",
        stack = offer.map().stack.number,
        base = offer.base()
    )
}

pub(super) fn merge_primary_label() -> String {
    ts!("merge")
}

pub(super) fn merge_primary_accessible(number: u64) -> String {
    ts!("merge_label", number = number)
}

pub(super) fn operation_chip(
    target: Option<Target>,
    operation: &PullRequestStackOperation,
    links: &[ThreadPullRequestLink],
    host_now: u64,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let (icon, tone, label, tooltip) = chip_words(operation, host_now);
    let mark = tone.mark(cx);
    let glyph = match operation.kind {
        StackOperationKind::Rebasing { .. } => None,
        _ => Some(crate::icon::IconNamed::path(icon)),
    };
    let chip_id = ss!("pr-stack-operation-{}", operation.stack);
    let chip = || {
        let (id, glyph, label) = (chip_id.clone(), glyph.clone(), label.clone());
        h_flex()
            .id(chip_id.clone())
            .flex_none()
            .rounded_full()
            .text_secondary(compact, cx)
            .child(crate::motion::Sampled::new(move |window, cx| {
                let mark = crate::motion::step(
                    (gpui::ElementId::from(id.clone()), "color"),
                    mark,
                    window,
                    cx,
                );
                kids!(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground),
                    crate::motion::cross_fade(
                        (gpui::ElementId::from(id.clone()), "glyph"),
                        glyph,
                        window,
                        cx,
                        move |glyph, _, _| match glyph {
                            Some(path) => Icon::empty()
                                .path(path.clone())
                                .text_color(mark)
                                .into_any_element(),
                            None => Spinner::new().color(mark).into_any_element(),
                        },
                    ),
                    div()
                        .whitespace_nowrap()
                        .child(crate::motion::cross_fade_text(
                            (gpui::ElementId::from(id), "label"),
                            label,
                            window,
                            cx,
                        ))
                )
                .into_any_element()
            }))
    };
    let (StackOperationKind::Merging { id, layers, .. }
    | StackOperationKind::MergeUnconfirmed { id, layers, .. }) = &operation.kind
    else {
        return match target {
            Some(target) => Button::new(ss!("pr-stack-operation-progress-{}", operation.stack))
                .text()
                .rounded(cx.theme().tokens.radius.full)
                .aria_label(label.clone())
                .tooltip(tooltip.clone())
                .on_click(move |_, window, cx| open_progress(target.clone(), window, cx))
                .child(chip())
                .into_any_element(),
            None => chip().with_text_tooltip(tooltip).into_any_element(),
        };
    };
    let id = id.clone();
    let titles: Vec<(u64, String)> = layers
        .iter()
        .map(|&number| {
            let title = links
                .iter()
                .find(|link| {
                    link.key.host == operation.host
                        && link.key.repository == operation.repository
                        && link.key.number == number
                })
                .and_then(|link| link.snapshot.as_ref())
                .map(|snapshot| snapshot.title.clone())
                .unwrap_or_default();
            (number, title)
        })
        .collect();
    let popover = Popover::new(ss!("pr-stack-operation-popover-{}", operation.stack)).trigger(
        Button::new(ss!("pr-stack-operation-trigger-{}", operation.stack))
            .text()
            .rounded(cx.theme().tokens.radius.full)
            .aria_label(format!("{label}, {}", ts!("operation_id", id = id)))
            .tooltip(tooltip.clone())
            .child(chip()),
    );
    let popover = if compact {
        popover.bottom_sheet(ts!("popover_title"))
    } else {
        popover
    };
    popover
        .content(move |_, _, cx| {
            let muted = cx.theme().muted_foreground;
            let mono = cx.theme().mono_font_family.clone();
            kids!(
                v_flex()
                    .when(!compact, |content| content.w(px(340.)))
                    .p_3()
                    .gap_2()
                    .text_xs_tok(cx),
                div().child(tooltip.clone()),
                v_flex()
                    .gap_0p5()
                    .children(titles.iter().map(|(number, title)| {
                        kids!(
                            h_flex().gap_2(),
                            div().font_family(mono.clone()).child(format!("#{number}")),
                            fade_flex(title.clone())
                        )
                    })),
                kids!(
                    h_flex().gap_1().items_center(),
                    div()
                        .grow_clip()
                        .font_family(mono.clone())
                        .text_color(muted)
                        .child(fade_text(ts!("operation_id", id = id))),
                    Button::new("pr-stack-copy-id")
                        .ghost_xs()
                        .compact()
                        .icon(IconName::Copy)
                        .tooltip(ts!("copy_id"))
                        .on_click(clone_move!(id => move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                        }))
                )
            )
        })
        .into_any_element()
}

pub(super) fn chip_words(
    operation: &PullRequestStackOperation,
    host_now: u64,
) -> (IconName, StatusTone, String, String) {
    let ago = super::detail::ago(operation.started_at, host_now);
    match &operation.kind {
        StackOperationKind::Merging {
            layers, adopted, ..
        } => {
            let mut tooltip = ts!("chip_merging_tooltip", list = list(layers), ago = ago);
            if *adopted {
                tooltip.push(' ');
                tooltip.push_str(&ts!("chip_adopted_tooltip"));
            }
            (
                IconName::Hourglass,
                StatusTone::Warning,
                ts!("chip_merging"),
                tooltip,
            )
        }
        StackOperationKind::MergeUnconfirmed { .. } => (
            IconName::CircleQuestionMark,
            StatusTone::Warning,
            ts!("chip_unconfirmed"),
            ts!("chip_unconfirmed_tooltip"),
        ),
        StackOperationKind::Rebasing { layers } => {
            let done = layers
                .iter()
                .filter(|layer| {
                    matches!(
                        layer.step,
                        StackRebaseStep::Pushed { .. } | StackRebaseStep::AlreadyCurrent
                    )
                })
                .count();
            let label = ts!("chip_rebasing", done = done, count = layers.len());
            (IconName::RefreshCw, StatusTone::Info, label.clone(), label)
        }
        StackOperationKind::RebaseEnded { layers } => {
            let (icon, tone, label) = match layers
                .iter()
                .find(|layer| matches!(layer.step, StackRebaseStep::Failed { .. }))
            {
                Some(failed) => (
                    IconName::CircleX,
                    StatusTone::Danger,
                    ts!("result_rebase_stopped", number = failed.number),
                ),
                None => (
                    IconName::CircleCheck,
                    StatusTone::Success,
                    ts!("result_rebased", stack = operation.stack),
                ),
            };
            (icon, tone, label.clone(), label)
        }
    }
}

pub(super) fn map_selector(
    view: Entity<super::detail::PullRequestView>,
    offer: StackOffer,
    target: Option<Target>,
    action: Option<PullRequestActionState>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let map = offer.map();
    let index = map.selected + 1;
    let count = map.rows.len();
    let stack_number = map.stack.number;
    let muted = cx.theme().muted_foreground;
    let mut accessible = ts!(
        "trigger_label",
        stack = stack_number,
        index = index,
        count = count
    );
    let status = offer
        .operation
        .as_ref()
        .and_then(|operation| match operation.kind {
            StackOperationKind::Merging { .. } => Some((
                IconName::Hourglass,
                cx.theme().warning_foreground,
                "trigger_merging",
            )),
            StackOperationKind::MergeUnconfirmed { .. } => Some((
                IconName::CircleQuestionMark,
                cx.theme().warning_foreground,
                "trigger_unconfirmed",
            )),
            StackOperationKind::Rebasing { .. } => Some((
                IconName::RefreshCw,
                cx.theme().info_foreground,
                "trigger_rebasing",
            )),
            StackOperationKind::RebaseEnded { .. } => None,
        });
    if let Some((_, _, suffix)) = status {
        accessible.push_str(&crate::translate(format!("pull_requests.stack.{suffix}")));
    }
    let trigger = Button::new("pr-layer-select")
        .ghost_outline_compact()
        .aria_tooltip(accessible)
        .child(kids!(
            h_flex().gap_1p5().items_center().text_body(compact, cx),
            Icon::new(IconName::Layers),
            fade_text(tr!(
                "pull_requests.layer_position",
                index = index,
                count = count
            )),
            {
                let status =
                    status.map(|(icon, color, _)| (crate::icon::IconNamed::path(icon), color));
                crate::motion::Sampled::new(move |window, cx| {
                    match crate::motion::shown("pr-layer-status", status, window, cx) {
                        Some(shown) => {
                            let (path, color) = shown.value.clone();
                            shown.fade(Icon::empty().path(path).text_color(color))
                        }
                        None => div().absolute().into_any_element(),
                    }
                })
            },
            Icon::new(IconName::ChevronDown).text_color(muted)
        ));
    let popover = Popover::new("pr-layer-popover").trigger(trigger);
    let popover = if compact {
        popover.bottom_sheet(tr!("pull_requests.detail.stack_title"))
    } else {
        popover
    };
    popover
        .content(move |_, window, cx| {
            map_content(
                &view,
                &offer,
                target.as_ref(),
                action.as_ref(),
                compact,
                window,
                cx,
            )
        })
        .into_any_element()
}

fn map_content(
    view: &Entity<super::detail::PullRequestView>,
    offer: &StackOffer,
    target: Option<&Target>,
    action: Option<&PullRequestActionState>,
    compact: bool,
    window: &mut Window,
    cx: &mut Context<gpui_base::PopoverState>,
) -> AnyElement {
    let popover = cx.entity();
    let host_now = view.read(cx).store.read(cx).host_now_secs(cx);
    let map = offer.map();
    let theme = cx.theme().clone();
    let muted = theme.muted_foreground;
    let mono = theme.mono_font_family.clone();
    let selected_number = offer.key.number;
    let collapsed = crate::device::DevicePreferences::stack_note_collapsed(cx);
    let head = kids!(
        h_flex()
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .text_secondary(compact, cx),
        Icon::new(IconName::Layers),
        fade_flex(ts!(
            "head",
            stack = map.stack.number,
            count = map.rows.len(),
            base = map.stack.base
        )),
        Button::new("pr-stack-about")
            .ghost_xs()
            .compact()
            .icon(IconName::CircleQuestionMark)
            .aria_label(ts!("about"))
            .tooltip(ts!("about"))
            .on_click(move |_, _, cx| {
                crate::device::DevicePreferences::set_stack_note_collapsed(!collapsed, cx)
            })
    );
    let note = crate::widgets::Collapsible::new("pr-stack-note", !collapsed).content(kids!(
        v_flex()
            .px_2()
            .pb_1()
            .gap_1()
            .items_start()
            .text_secondary(compact, cx),
        ts!("note"),
        Button::new("pr-stack-docs")
            .ghost_xs()
            .icon(IconName::ExternalLink)
            .label(ts!("docs_link"))
            .on_click(|_, _, cx| cx.open_url(core_pr::STACKS_DOCS_URL))
    ));
    let operation = crate::motion::shown("pr-map-operation", offer.operation.clone(), window, cx)
        .map(|shown| {
            shown.fold(h_flex().px_2().py_1().child(operation_chip(
                target.cloned(),
                &shown.value,
                &offer.links,
                host_now,
                compact,
                cx,
            )))
        });
    let rows = map.rows.iter().rev().map(|row| {
        let number = row.layer.number;
        let layer_key = PullRequestKey::new(&offer.key.host, &offer.key.repository, number);
        let linked = row.condition == StackLayerCondition::Linked;
        let (glyph, color, _) = appearance(
            row_state(
                row.link.and_then(|link| link.snapshot.as_ref()),
                Some(row.layer.state),
            ),
            cx,
        );
        let title = row
            .link
            .and_then(|link| link.snapshot.as_ref())
            .map(|snapshot| snapshot.title.clone());
        let state = state_lower(row.layer.state, row.draft == Some(true));
        let (trailing, role_label): (AnyElement, String) = match row.role {
            StackLayerRole::Selected => (
                Icon::new(IconName::Check).into_any_element(),
                ts!("role_label_selected"),
            ),
            StackLayerRole::Above => (
                div()
                    .text_color(muted)
                    .child(fade_text(state_word(
                        row.layer.state,
                        row.draft == Some(true),
                    )))
                    .into_any_element(),
                ts!("role_label_above"),
            ),
            StackLayerRole::InScope => (
                div()
                    .text_color(muted)
                    .child(fade_text(ts!("role_in_scope", number = selected_number)))
                    .into_any_element(),
                ts!("role_label_in_scope", number = selected_number),
            ),
            StackLayerRole::Blocks(kind) => {
                let (color, label) = match kind {
                    StackBlocker::Draft => (theme.warning_foreground, ts!("blocks_draft")),
                    StackBlocker::Closed => (theme.danger_foreground, ts!("blocks_closed")),
                };
                (
                    kids!(
                        h_flex().gap_1().items_center().text_color(color),
                        Icon::new(IconName::Lock),
                        fade_text(label)
                    )
                    .into_any_element(),
                    ts!("role_label_blocks", number = selected_number),
                )
            }
            StackLayerRole::BelowMerged => (
                div()
                    .text_color(muted)
                    .child(fade_text(ts!("role_merged")))
                    .into_any_element(),
                ts!("role_label_merged"),
            ),
        };
        let condition = match row.condition {
            StackLayerCondition::Dismissed => Some(tr!("pull_requests.source_dismissed")),
            StackLayerCondition::NotLinked => Some(tr!("pull_requests.detail.layer_not_linked")),
            StackLayerCondition::Linked => None,
        };
        let name = title
            .clone()
            .unwrap_or_else(|| row.layer.head_branch.clone());
        let mut label = ts!(
            "row_label",
            number = number,
            title = name,
            state = state,
            role = role_label
        );
        if let Some(condition) = &condition {
            label.push_str(", ");
            label.push_str(&condition.to_lowercase());
        }
        let selected = row.role == StackLayerRole::Selected;
        let rail = matches!(row.role, StackLayerRole::Selected | StackLayerRole::InScope);
        let view = view.clone();
        let popover = popover.clone();
        kids!(
            material::selectable_row(
                material::accessible_clickable(
                    h_flex(),
                    ("pr-layer", number as usize),
                    gpui::Role::MenuItem,
                    label,
                    cx,
                ),
                selected,
                compact,
                cx,
            )
            .aria_selected(selected)
            .w_full()
            .text_secondary(compact, cx)
            .text_color(theme.foreground)
            .cursor_pointer(),
            div()
                .w(px(2.))
                .h_full()
                .when(rail, |bar| bar.bg(theme.primary.opacity(0.6))),
            Icon::new(glyph).text_color(if linked { color } else { muted }),
            crate::typography::code(format!("#{number}"), cx),
            div()
                .grow_clip()
                .text_body(compact, cx)
                .when(title.is_none(), |text| {
                    text.font_family(mono.clone()).text_color(muted)
                })
                .child(fade_text(name)),
            trailing,
            ..condition.map(|condition| {
                div()
                    .text_color(muted)
                    .child(fade_text(condition.into_owned()))
            })
        )
        .on_click(move |_, window, cx| {
            view.update(cx, |view, cx| view.select_layer(layer_key.clone(), cx));
            popover.update(cx, |state, cx| state.dismiss(window, cx));
        })
    });
    let base = kids!(
        h_flex()
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .text_meta_mono(compact, cx),
        Icon::new(IconName::CornerDownRight),
        fade_text(map.stack.base.clone())
    );
    let summary = kids!(
        v_flex().px_2().py_1().gap_0p5(),
        crate::typography::body(summary(&map), compact, cx),
        crate::typography::secondary(ts!("summary_source"), compact, cx,)
    );
    let read_only = target.is_none();
    let action_button = |id: &'static str,
                         icon: IconName,
                         label: String,
                         avail: Avail,
                         kind: Lifecycle,
                         tooltip: Option<String>| {
        if read_only || avail == Avail::Hidden {
            return None;
        }
        let target = target.cloned();
        let popover = popover.clone();
        let disabled = matches!(avail, Avail::Disabled(_));
        let tooltip = match avail {
            Avail::Disabled(reason) => Some(reason),
            _ => tooltip,
        };
        let button = Button::new(id)
            .outline()
            .icon(icon)
            .label(label)
            .disabled(disabled)
            .when_some(tooltip, |button, tooltip| button.tooltip(tooltip))
            .on_click(move |_, window, cx| {
                popover.update(cx, |state, cx| state.dismiss(window, cx));
                if let Some(target) = target.clone() {
                    target.run(kind, window, cx);
                }
            });
        Some(if compact {
            button.w_full().touch(true).into_any_element()
        } else {
            button.xsmall().into_any_element()
        })
    };
    let actions: Vec<AnyElement> = [
        action_button(
            "pr-stack-merge",
            IconName::GitMerge,
            merge_count_label(offer),
            offer.merge(action),
            Lifecycle::MergeStack,
            Some(merge_tooltip(offer)),
        ),
        action_button(
            "pr-stack-rebase",
            IconName::RefreshCw,
            rebase_menu_label(),
            offer.rebase(action),
            Lifecycle::RebaseStack,
            Some(rebase_tooltip(offer)),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let actions = (!actions.is_empty()).then(|| {
        let row = if compact { v_flex() } else { h_flex() };
        row.gap_2()
            .px_2()
            .pt_2()
            .pb_1()
            .border_t_1()
            .border_color(theme.border)
            .children(actions)
    });
    kids!(
        v_flex()
            .id("pr-layer-list")
            .role(gpui::Role::Menu)
            .when(compact, |list| list.w_full())
            .when(!compact, |list| list.w(px(380.)).max_h(px(480.)))
            .gap_0p5()
            .overflow_y_scroll(),
        head,
        note,
        ..operation,
        ..rows,
        base,
        summary,
        ..actions
    )
    .autoscroll_target()
    .into_any_element()
}

pub(super) fn caption(
    stack: &core_pr::PullRequestStack,
    operation: Option<&PullRequestStackOperation>,
    links: &[ThreadPullRequestLink],
    host_now: u64,
    compact: bool,
    cx: &App,
) -> AnyElement {
    kids!(
        v_flex().px_3().py_1().gap_0p5().text_secondary(compact, cx),
        kids!(
            h_flex()
                .text_caption(cx)
                .id(ss!("pr-stack-{}", stack.id))
                .gap_2()
                .items_center()
                .with_text_tooltip(tr!("pull_requests.stack_tooltip")),
            Icon::new(IconName::Layers),
            fade_flex(tr!(
                "pull_requests.stack_caption",
                count = stack.layers.len(),
                base = stack.base.clone()
            )),
            {
                let (operation, links) = (operation.cloned(), links.to_vec());
                let id = ss!("pr-stack-caption-operation-{}", stack.id);
                crate::motion::Sampled::new(move |window, cx| {
                    match crate::motion::shown(id, operation, window, cx) {
                        Some(shown) => shown.fade(operation_chip(
                            None,
                            &shown.value,
                            &links,
                            host_now,
                            compact,
                            cx,
                        )),
                        None => div().absolute().into_any_element(),
                    }
                })
            }
        ),
        kids!(
            h_flex().flex_wrap().gap_1().items_center(),
            ts!("note_short"),
            Button::new(ss!("pr-stack-docs-{}", stack.id))
                .ghost_xs()
                .compact()
                .icon(IconName::ExternalLink)
                .label(ts!("about"))
                .on_click(|_, _, cx| cx.open_url(core_pr::STACKS_DOCS_URL))
        )
    )
    .into_any_element()
}

pub(super) fn row_blocker(links: &[ThreadPullRequestLink], key: &PullRequestKey) -> Option<String> {
    let map = core_pr::stack_map(links, key)?;
    let selected = map.selected();
    if selected.condition != StackLayerCondition::Linked
        || selected.layer.state != PullRequestState::Open
        || selected.draft == Some(true)
    {
        return None;
    }
    let (blocker, kind) = *map.blockers().first()?;
    Some(blocked(blocker, kind))
}

struct StackWrite;

fn slot(stack: &StackId) -> SharedString {
    ss!("{}/{}/{}", stack.0, stack.1, stack.2)
}

pub(super) struct Answer<'a> {
    pub(super) stack: StackId,
    pub(super) target: u64,
    pub(super) layers: &'a [u64],
    pub(super) base: &'a str,
    pub(super) branches: Vec<(u64, String)>,
    pub(super) host_name: String,
    pub(super) url: Option<String>,
    pub(super) rebase: bool,
    pub(super) late: bool,
}

pub(super) fn answer_toast(
    answer: &Answer<'_>,
    result: &PullRequestActionResult,
) -> Option<Notification> {
    let number = answer.target.to_string();
    let count = answer.layers.len().max(1);
    let host_name = answer.host_name.as_str();
    let open = |note: Notification| match answer.url.clone() {
        Some(url) => {
            super::lifecycle::open_on_host_note(note, "pr-stack-result-open", host_name, url)
        }
        None => note,
    };
    let not = |title: String, body: String| Notification::error(body).title(title);
    let note = match result {
        PullRequestActionResult::Applied if answer.late => Notification::success(ts!(
            "result_finished_late_body",
            list = list(answer.layers),
            base = answer.base
        ))
        .title(ts!("result_finished_late")),
        PullRequestActionResult::Applied => Notification::success(ts!(
            "result_merged_body",
            list = list(answer.layers),
            base = answer.base
        ))
        .title(if count == 1 {
            ts!("result_merged_one", number = number)
        } else {
            ts!("result_merged", count = count, number = number)
        }),
        PullRequestActionResult::Queued { .. } => Notification::info(ts!("result_queued_body"))
            .title(ts!("result_queued", number = number)),
        PullRequestActionResult::Pending { adopted: false, .. } => {
            Notification::info(ts!("result_submitted_body", list = list(answer.layers)))
                .title(ts!("result_submitted"))
        }
        PullRequestActionResult::Pending { adopted: true, .. } => {
            Notification::info(ts!("result_adopted_body")).title(ts!("result_adopted"))
        }
        PullRequestActionResult::MergeUnconfirmed { .. } => {
            open(Notification::warning(ts!("result_deadline_body")).title(ts!("result_deadline")))
        }
        PullRequestActionResult::RebaseStarted => return None,
        PullRequestActionResult::Rebased { pushed, current } => Notification::success(ts!(
            "result_rebased_body",
            pushed = pushed.len(),
            current = current.len()
        ))
        .title(ts!("result_rebased", stack = answer.stack.2)),
        PullRequestActionResult::RebaseStopped {
            pushed,
            failed,
            reason,
            untouched,
        } => {
            let stayed = if pushed.is_empty() {
                String::new()
            } else {
                ts!("result_pushed_stay", list = list(pushed))
            };
            let failed_number = failed.to_string();
            match reason {
                StackRebaseFailure::PushUnconfirmed => open(
                    Notification::warning(ts!(
                        "result_push_uncertain_body",
                        pushed = stayed,
                        branch = branch_of(answer, *failed)
                    ))
                    .title(ts!("result_push_uncertain", number = failed_number)),
                ),
                StackRebaseFailure::Stopped => Notification::info(
                    ts!(
                        "result_rebase_user_stopped_body",
                        pushed = stayed,
                        number = failed_number
                    )
                    .trim()
                    .to_owned(),
                )
                .title(ts!("result_rebase_stopped", number = failed_number)),
                _ => {
                    let body = match reason {
                        StackRebaseFailure::Conflict => {
                            let untouched = if untouched.is_empty() {
                                String::new()
                            } else {
                                ts!("result_untouched", list = list(untouched))
                            };
                            let below = answer
                                .layers
                                .iter()
                                .position(|layer| layer == failed)
                                .and_then(|index| index.checked_sub(1))
                                .map(|index| answer.layers[index]);
                            match below {
                                Some(below) => ts!(
                                    "result_rebase_conflict_body",
                                    pushed = stayed,
                                    number = failed_number,
                                    below = below,
                                    untouched = untouched
                                ),
                                None => ts!(
                                    "result_rebase_conflict_base_body",
                                    pushed = stayed,
                                    number = failed_number,
                                    base = answer.base,
                                    untouched = untouched
                                ),
                            }
                        }
                        StackRebaseFailure::LeaseRefused => ts!(
                            "result_rebase_lease_body",
                            branch = branch_of(answer, *failed),
                            pushed = stayed
                        ),
                        StackRebaseFailure::Git { step, message } => ts!(
                            "result_rebase_git_body",
                            step = git_step(*step),
                            message = message,
                            pushed = stayed
                        ),
                        StackRebaseFailure::PushUnconfirmed | StackRebaseFailure::Stopped => {
                            unreachable!()
                        }
                    };
                    open(
                        Notification::error(body.trim().to_owned())
                            .title(ts!("result_rebase_stopped", number = failed_number)),
                    )
                }
            }
        }
        PullRequestActionResult::Rejected(rejection)
            if answer.rebase && *rejection != PullRequestRejection::OperationRunning =>
        {
            not(
                ts!(
                    "result_not_rebased",
                    reason = rejection_reason(rejection, host_name)
                ),
                ts!("nothing_changed"),
            )
        }
        PullRequestActionResult::Rejected(rejection) => {
            let titled = not;
            match rejection {
                PullRequestRejection::LayerChanged {
                    number,
                    expected,
                    actual,
                } => titled(
                    ts!("result_layer_changed", number = number),
                    ts!(
                        "result_layer_changed_body",
                        expected = short(expected),
                        actual = short(actual)
                    ),
                ),
                PullRequestRejection::StackChanged => titled(
                    ts!("result_stack_changed"),
                    ts!("result_stack_changed_body"),
                ),
                PullRequestRejection::LayerNotOpen { number, state } => titled(
                    ts!(
                        "result_not_open",
                        number = number,
                        state = state_lower(*state, false)
                    ),
                    ts!("result_not_open_body"),
                ),
                PullRequestRejection::LayerDraft { number } => titled(
                    ts!(
                        "result_not_open",
                        number = number,
                        state = state_lower(PullRequestState::Open, true)
                    ),
                    ts!("result_not_open_body"),
                ),
                PullRequestRejection::OperationRunning => {
                    Notification::info(ts!("waiting_state")).title(ts!("result_running"))
                }
                PullRequestRejection::MergeRunning => {
                    open(not(ts!("result_409_no_id"), ts!("result_409_no_id_body")))
                }
                PullRequestRejection::NoPushAccess { numbers } => not(
                    ts!(
                        "result_not_rebased",
                        reason = ts!("result_no_push", list = list(numbers))
                    ),
                    ts!("nothing_changed"),
                ),
                PullRequestRejection::NoGitIdentity => not(
                    ts!("result_not_rebased", reason = ts!("result_no_identity")),
                    ts!("nothing_changed"),
                ),
                PullRequestRejection::NotLinked => {
                    titled(ts!("result_refused"), ts!("result_not_linked"))
                }
                PullRequestRejection::Refused { messages } if !answer.rebase => {
                    let body = if messages.is_empty() {
                        ts!("result_refused_body")
                    } else {
                        messages.join(" ")
                    };
                    not(ts!("result_refused"), body)
                }
                rejection => titled(
                    ts!("result_refused"),
                    rejection_reason(rejection, host_name),
                ),
            }
        }
        PullRequestActionResult::Uncertain => open(
            Notification::warning(super::compose::uncertain_body(host_name))
                .title(ts!("result_uncertain", number = number)),
        ),
        _ => return None,
    };
    let settled = matches!(
        result,
        PullRequestActionResult::Applied
            | PullRequestActionResult::Queued { .. }
            | PullRequestActionResult::Rebased { .. }
    );
    Some(
        note.autohide(settled)
            .id1::<StackWrite>(slot(&answer.stack)),
    )
}

fn branch_of(answer: &Answer<'_>, number: u64) -> String {
    answer
        .branches
        .iter()
        .find(|(layer, _)| *layer == number)
        .map(|(_, branch)| branch.clone())
        .unwrap_or_else(|| format!("#{number}"))
}

fn branches(links: &[ThreadPullRequestLink], key: &PullRequestKey) -> Vec<(u64, String)> {
    core_pr::native_stack(links, key)
        .map(|stack| {
            stack
                .layers
                .iter()
                .map(|layer| (layer.number, layer.head_branch.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn git_step(step: StackRebaseGitStep) -> String {
    tr_s!(match step {
        StackRebaseGitStep::Preparing => "pull_requests.stack.git_preparing",
        StackRebaseGitStep::Fetching => "pull_requests.stack.git_fetching",
        StackRebaseGitStep::ForkPoint => "pull_requests.stack.git_fork_point",
        StackRebaseGitStep::CheckingOut => "pull_requests.stack.git_checking_out",
        StackRebaseGitStep::Rebasing => "pull_requests.stack.git_rebasing",
        StackRebaseGitStep::Pushing => "pull_requests.stack.git_pushing",
    })
}

#[allow(clippy::too_many_arguments)]
pub fn present_result(
    store: &Entity<WorkspaceStore>,
    session: &str,
    target: &PullRequestKey,
    stack: u64,
    layers: &[u64],
    base: &str,
    result: &PullRequestActionResult,
    late: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let id = (target.host.clone(), target.repository.clone(), stack);
    let rebase = matches!(
        result,
        PullRequestActionResult::Rebased { .. } | PullRequestActionResult::RebaseStopped { .. }
    );
    let links = store.read(cx).pull_requests(session);
    let answer = Answer {
        stack: id,
        target: target.number,
        layers,
        base,
        branches: branches(links, target),
        host_name: super::host_name(store.read(cx), &target.host),
        url: super::page_url(links, target),
        rebase,
        late,
    };
    if let Some(note) = answer_toast(&answer, result) {
        window.push_notification(note, cx);
    }
}

fn stays(result: &PullRequestActionResult) -> bool {
    matches!(
        result,
        PullRequestActionResult::Rejected(
            PullRequestRejection::StackChanged
                | PullRequestRejection::LayerChanged { .. }
                | PullRequestRejection::LayerNotOpen { .. }
                | PullRequestRejection::LayerDraft { .. }
                | PullRequestRejection::NoPushAccess { .. }
                | PullRequestRejection::NoGitIdentity
        )
    )
}

fn notice_text(result: &PullRequestActionResult, machine: &str) -> Option<String> {
    let PullRequestActionResult::Rejected(rejection) = result else {
        return None;
    };
    Some(match rejection {
        PullRequestRejection::LayerChanged { number, actual, .. } => {
            ts!("changed_head", number = number, new = short(actual))
        }
        PullRequestRejection::StackChanged => ts!("changed_layers"),
        PullRequestRejection::LayerNotOpen { number, .. } => {
            ts!("changed_state", number = number)
        }
        PullRequestRejection::LayerDraft { number } => {
            ts!("changed_draft", number = number)
        }
        PullRequestRejection::NoPushAccess { numbers } => {
            ts!("rebase_blocked_access", layers = list(numbers))
        }
        PullRequestRejection::NoGitIdentity => {
            ts!("rebase_blocked_identity", machine = machine)
        }
        _ => return None,
    })
}

fn machine_label(store: &WorkspaceStore) -> String {
    store
        .remote_host_name()
        .map(str::to_owned)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| ts!("this_machine"))
}

fn fact(label: String, value: impl IntoElement, cx: &App) -> AnyElement {
    super::lifecycle::fact_row(label, value, None, cx)
}

fn finish_stack_answer(
    target: &Target,
    stack_meta: (u64, &[u64], &str, bool),
    result: &PullRequestActionResult,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let (stack, layers, base, rebase) = stack_meta;
    let answer = Answer {
        stack: (
            target.offer.key.host.clone(),
            target.offer.key.repository.clone(),
            stack,
        ),
        target: target.offer.key.number,
        layers,
        base,
        branches: branches(
            target.store.read(cx).pull_requests(&target.session),
            &target.offer.key,
        ),
        host_name: super::host_name(target.store.read(cx), &target.offer.key.host),
        url: Some(target.offer.url.clone()).filter(|url| !url.is_empty()),
        rebase,
        late: false,
    };
    if let Some(note) = answer_toast(&answer, result) {
        window.push_notification(note, cx);
    }
    if stays(result) {
        notice_text(result, &machine_label(target.store.read(cx)))
    } else {
        window.close_dialog(cx);
        None
    }
}

fn changed_warning_banner(
    ids: (&'static str, &'static str),
    changed: Option<String>,
    on_again: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let shown = crate::motion::shown(ids.0, changed, window, cx)?;
    let theme = cx.theme();
    Some(shown.fold(kids!(
            warning_wash(cx),
            line(IconName::TriangleAlert, theme.warning_foreground, ts!("changed")),
            div().child(shown.value.clone()),
            Button::new(ids.1)
                .outline_xs()
                .label(ts!("review_again"))
                .on_click(on_again)
        )))
}

fn line(icon: IconName, color: Hsla, text: String) -> AnyElement {
    kids!(
        h_flex().gap_1p5().items_start(),
        div().pt_0p5().child(Icon::new(icon).text_color(color)),
        div().grow_min().child(text)
    )
    .into_any_element()
}

type MergeNote = (IconName, Hsla, String);

fn notes(cx: &App) -> gpui::Div {
    v_flex().gap_1().text_xs_tok(cx)
}

fn warning_wash(cx: &App) -> gpui::Div {
    material::notice(crate::material::StatusTone::Warning, cx)
        .flex_col()
        .items_start()
        .text_xs_tok(cx)
}

fn layer_row(
    index: Option<usize>,
    layer: &tcode_protocol::PullRequestStackLayerState,
    tag: AnyElement,
    branch: bool,
    muted_row: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (glyph, color, _) = appearance(
        match (layer.state, layer.draft) {
            (PullRequestState::Open, true) => core_pr::PullRequestBadgeState::Draft,
            (PullRequestState::Open, false) => core_pr::PullRequestBadgeState::Open,
            (PullRequestState::Merged, _) => core_pr::PullRequestBadgeState::Merged,
            (PullRequestState::Closed, _) => core_pr::PullRequestBadgeState::Closed,
        },
        cx,
    );
    let head = layer.head.clone();
    kids!(material::group_row(cx)
        .id(ss!("pr-stack-layer-{}", layer.number))
        .when(muted_row, |row| row.text_color(theme.muted_foreground)), ..index.map(|index| step_number(index, cx)), Icon::new(glyph).text_color(if muted_row {
            theme.muted_foreground
        } else {
            color
        }), crate::typography::code(format!("#{}", layer.number), cx), kids!(v_flex()
                .grow_min(), div()
                        .overflow_hidden()
                        .text_body(false, cx)
                        .child(fade_text(layer.title.clone())), if branch => div()
                            .overflow_hidden()
                            .text_meta_mono(false, cx)
                            .child(fade_text(layer.head_branch.clone()))), if index.is_some() => div()
                    .id(ss!("pr-stack-head-{}", layer.number))
                    .text_meta_mono(false, cx)
                    .child(fade_text(
                        head.as_deref().map(short).unwrap_or_else(|| "—".into()),
                    ))
                    .when_some(head, |cell, head| cell.with_text_tooltip(head)), div().flex_none().text_secondary(false, cx).child(tag))
        .into_any_element()
}

fn step_number(index: usize, cx: &App) -> gpui::Div {
    div()
        .w(px(14.))
        .flex_none()
        .text_secondary(false, cx)
        .child((index + 1).to_string())
}

fn scope_box(rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    material::grouped(rows, cx)
        .id("pr-stack-scope")
        .max_h(px(240.))
        .overflow_y_scroll()
        .autoscroll_target()
        .into_any_element()
}

enum StackKind {
    Merge {
        method: Option<PullRequestMergeMethod>,
        project: Option<(String, String)>,
        project_default: Option<PullRequestMergeMethod>,
        make_default: bool,
    },
    Rebase {
        started: bool,
        last: Option<StackOperationKind>,
    },
}

struct StackDialog {
    target: Target,
    state: Option<Result<PullRequestStackActionState, String>>,
    sending: bool,
    notice: Option<String>,
    _observe: gpui::Subscription,
    kind: StackKind,
}

impl StackDialog {
    fn layers_of(
        state: &PullRequestStackActionState,
        target: Option<u64>,
    ) -> Vec<&tcode_protocol::PullRequestStackLayerState> {
        let end = match target {
            Some(number) => match state.layers.iter().position(|l| l.number == number) {
                Some(idx) => idx + 1,
                None => return Vec::new(),
            },
            None => state.layers.len(),
        };
        state.layers[..end]
            .iter()
            .filter(|l| l.state != PullRequestState::Merged)
            .collect()
    }

    fn blockers(&self, state: &PullRequestStackActionState, machine: &str) -> Vec<String> {
        let mut blockers = Vec::new();
        let target = match &self.kind {
            StackKind::Merge { .. } => Some(self.target.offer.key.number),
            StackKind::Rebase { .. } => None,
        };
        let layers = Self::layers_of(state, target);
        match &self.kind {
            StackKind::Merge { .. } => {
                if layers.is_empty() {
                    blockers.push(ts!("changed_layers"));
                }
                for l in &layers {
                    if l.state != PullRequestState::Open || l.draft {
                        blockers.push(ts!(
                            "note_blocked",
                            number = l.number,
                            state = state_lower(l.state, l.draft)
                        ));
                    } else if l.head.is_none() {
                        blockers.push(ts!("no_head", number = l.number));
                    }
                }
                if state.merge_methods.is_empty() {
                    blockers.push(ts!("no_methods"));
                }
                if !state.can_merge {
                    blockers.push(ts!("no_merge_right"));
                }
            }
            StackKind::Rebase { .. } => {
                if layers.is_empty() {
                    blockers.push(ts!("rebase_nothing"));
                }
                let denied: Vec<_> = layers
                    .iter()
                    .filter(|l| l.push == Some(PullRequestStackPushAccess::Denied))
                    .map(|l| l.number)
                    .collect();
                if !denied.is_empty() {
                    blockers.push(ts!("rebase_blocked_access", layers = list(&denied)));
                }
                for l in &layers {
                    if l.state == PullRequestState::Closed {
                        blockers.push(ts!("rebase_blocked_closed", number = l.number));
                    } else if l.head.is_none() {
                        blockers.push(ts!("no_head", number = l.number));
                    }
                }
                if state.git_identity == Some(false) {
                    blockers.push(ts!("rebase_blocked_identity", machine = machine));
                }
            }
        }
        blockers
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.state = None;
        self.notice = None;
        let rebase = matches!(self.kind, StackKind::Rebase { .. });
        self.target.clone().read_state(
            PullRequestRead::StackState { rebase },
            PullRequestReadResponse::stack_state,
            cx,
            |d, result, _| {
                if let (
                    Ok(state),
                    StackKind::Merge {
                        method,
                        project_default,
                        ..
                    },
                ) = (&result, &mut d.kind)
                {
                    *method = super::lifecycle::merge_method(
                        &state.merge_methods,
                        d.target.offer.method,
                        *project_default,
                    );
                }
                d.state = Some(result);
            },
        );
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(state)) = &self.state else {
            return;
        };
        let machine = machine_label(self.target.store.read(cx));
        if self.sending || !self.blockers(state, &machine).is_empty() || self.notice.is_some() {
            return;
        }
        let target_num =
            matches!(self.kind, StackKind::Merge { .. }).then_some(self.target.offer.key.number);
        let heads: Vec<_> = Self::layers_of(state, target_num)
            .iter()
            .filter_map(|l| {
                Some(PullRequestStackHead {
                    number: l.number,
                    head: l.head.clone()?,
                })
            })
            .collect();
        let layers: Vec<_> = heads.iter().map(|h| h.number).collect();
        let (stack, base) = (state.stack, state.base.clone());
        let rebase = matches!(self.kind, StackKind::Rebase { .. });
        let action = match &self.kind {
            StackKind::Merge {
                method: Some(method),
                project,
                make_default,
                ..
            } => {
                super::lifecycle::maybe_patch_default_method(
                    &self.target.store,
                    *make_default,
                    project.as_ref(),
                    *method,
                    cx,
                );
                tcode_protocol::PullRequestAction::MergeStack {
                    stack,
                    heads,
                    method: *method,
                }
            }
            StackKind::Merge { method: None, .. } => return,
            StackKind::Rebase { .. } => {
                tcode_protocol::PullRequestAction::RebaseStack { stack, heads }
            }
        };
        self.sending = true;
        cx.notify();
        let target = self.target.clone();
        let task = target.command(action, cx);
        cx.spawn_in_then(window, task, move |d, result, window, cx| {
            d.sending = false;
            d.notice = if rebase && result == PullRequestActionResult::RebaseStarted {
                if let StackKind::Rebase { started, .. } = &mut d.kind {
                    *started = true;
                }
                None
            } else {
                finish_stack_answer(
                    &target,
                    (stack, &layers, &base, rebase),
                    &result,
                    window,
                    cx,
                )
            };
            (target.done)(&result, window, cx);
            cx.notify();
        });
    }
}

impl Render for StackDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let StackKind::Rebase {
            started: true,
            last,
        } = &mut self.kind
        {
            let shown =
                crate::motion::appear("pr-stack-rebase-view-true", true, window, cx).progress;
            return crate::motion::glide_keyed(
                "pr-stack-rebase-height",
                3,
                div()
                    .opacity(shown)
                    .child(progress_view(&self.target, last, window, cx)),
                window,
                cx,
            );
        }
        let target = &self.target;
        let key = &target.offer.key;
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let phase = super::lifecycle::read_phase(self.state.as_ref());
        let state = self.state.as_ref().and_then(|s| s.as_ref().ok());
        let stored = target.offer.stack.as_ref().map(|o| o.map().stack.clone());
        let base = state
            .map(|s| s.base.clone())
            .or_else(|| stored.as_ref().map(|s| s.base.clone()))
            .unwrap_or_default();
        let stack_number = state
            .map(|s| s.stack)
            .or_else(|| stored.as_ref().map(|s| s.number))
            .unwrap_or_default();
        let machine = machine_label(target.store.read(cx));
        let rebase = matches!(self.kind, StackKind::Rebase { .. });
        let prefix = if rebase {
            "pr-stack-rebase-"
        } else {
            "pr-stack-merge-"
        };
        let read = crate::motion::appear(ss!("{prefix}phase-{phase}"), true, window, cx).progress;
        let mut outer = v_flex().gap_3();
        outer = match &self.kind {
            StackKind::Merge {
                method,
                project_default,
                project,
                make_default,
            } => kids!(
                outer,
                kids!(
                    v_flex().gap_1p5(),
                    super::lifecycle::repo_fact_row(&key.repository, None, cx),
                    fact(
                        ts!("fact_stack"),
                        ts!("fact_stack_value", stack = stack_number, base = base),
                        cx,
                    )
                ),
                super::lifecycle::merge_method_section(
                    "pr-stack-merge-default",
                    state.map(|s| s.merge_methods.as_slice()),
                    *method,
                    *project_default,
                    project.as_ref(),
                    *make_default,
                    self.sending,
                    None,
                    |m| div().opacity(read).child(m).into_any_element(),
                    |d: &mut Self, m| if let StackKind::Merge { method, .. } = &mut d.kind {
                        *method = Some(m);
                    },
                    |d: &mut Self, checked| {
                        if let StackKind::Merge { make_default, .. } = &mut d.kind {
                            *make_default = checked;
                        }
                    },
                    window,
                    cx,
                )
            ),
            StackKind::Rebase { .. } => outer.child(kids!(
                v_flex().gap_1p5(),
                super::lifecycle::repo_fact_row(&key.repository, None, cx),
                fact(ts!("fact_onto"), div().mono(cx).child(base), cx),
                fact(
                    ts!("fact_runs_on"),
                    ts!("runs_on_value", machine = machine),
                    cx
                )
            )),
        };
        let mut body = v_flex().gap_3().opacity(read);
        let mut ready = false;
        let mut count = 0;
        match &self.state {
            None => {
                if rebase {
                    count = target
                        .offer
                        .stack
                        .as_ref()
                        .map_or(0, |o| o.map().unmerged().len());
                    body = body.child(h_flex().justify_center().child(Spinner::new()));
                } else if let Some(offer) = &target.offer.stack {
                    let map = offer.map();
                    let rows: Vec<_> = map.rows[..=map.selected]
                        .iter()
                        .filter(|r| r.layer.state != PullRequestState::Merged)
                        .enumerate()
                        .map(|(index, row)| {
                            kids!(
                                material::group_row(cx),
                                step_number(index, cx),
                                crate::typography::code(format!("#{}", row.layer.number), cx),
                                div().grow_clip().text_body(false, cx).child(fade_text(
                                    row.link
                                        .and_then(|l| l.snapshot.as_ref())
                                        .map(|s| s.title.clone())
                                        .unwrap_or_else(|| row.layer.head_branch.clone()),
                                )),
                                Spinner::new()
                            )
                            .into_any_element()
                        })
                        .collect();
                    body = body.child(scope_box(rows, cx));
                }
            }
            Some(Err(reason)) => {
                body = body.child(load_failed_block(
                    if rebase {
                        "pr-stack-rebase-retry"
                    } else {
                        "pr-stack-merge-retry"
                    },
                    key.number,
                    reason,
                    false,
                    cx.listener(|this, _, _, cx| this.load(cx)),
                    cx,
                ));
            }
            Some(Ok(state)) => {
                let target_num = (!rebase).then_some(key.number);
                let scope = Self::layers_of(state, target_num);
                count = scope.len();
                let blockers = self.blockers(state, &machine);
                let tag_badge = |icon: IconName, color: Hsla, text: String| {
                    kids!(
                        h_flex().gap_1().text_color(color),
                        Icon::new(icon),
                        fade_text(text)
                    )
                    .into_any_element()
                };
                if let StackKind::Merge { method, .. } = &self.kind {
                    let selected_index = state
                        .layers
                        .iter()
                        .position(|l| l.number == key.number)
                        .unwrap_or_default();
                    let merged_below: Vec<_> = state.layers
                        [..selected_index.min(state.layers.len())]
                        .iter()
                        .filter(|l| l.state == PullRequestState::Merged)
                        .map(|l| l.number)
                        .collect();
                    let rows: Vec<_> = scope
                        .iter()
                        .enumerate()
                        .map(|(index, layer)| {
                            let tag = if layer.state != PullRequestState::Open || layer.draft {
                                tag_badge(
                                    IconName::Lock,
                                    if layer.draft {
                                        theme.warning_foreground
                                    } else {
                                        theme.danger_foreground
                                    },
                                    t_if!(layer.draft, "blocks_draft", "blocks_closed")
                                        .into_owned(),
                                )
                            } else {
                                div()
                                    .text_color(muted)
                                    .child(fade_text(ts!("tag_ready")))
                                    .into_any_element()
                            };
                            layer_row(Some(index), layer, tag, false, false, cx)
                        })
                        .collect();
                    body = body.child(kids!(
                        v_flex().gap_1(),
                        crate::typography::caption(
                            fade_text(ts!("scope_label", count = count)),
                            cx
                        ),
                        ..merged_below.iter().map(|n| crate::typography::secondary(
                            ts!("already_merged", number = n),
                            false,
                            cx
                        )),
                        scope_box(rows, cx)
                    ));
                    let above: Vec<_> = state.layers
                        [(selected_index + 1).min(state.layers.len())..]
                        .iter()
                        .filter(|l| l.state == PullRequestState::Open)
                        .collect();
                    if !above.is_empty() {
                        body = body.child(kids!(
                            v_flex().gap_1(),
                            crate::typography::caption(
                                fade_text(ts!("above_label", count = above.len())),
                                cx
                            ),
                            ..above.iter().map(|layer| {
                                layer_row(
                                    None,
                                    layer,
                                    div()
                                        .child(fade_text(ts!("above_tag", base = state.base)))
                                        .into_any_element(),
                                    false,
                                    true,
                                    cx,
                                )
                            })
                        ));
                    }
                    let mut notes: Vec<(SharedString, MergeNote)> = vec![if state.merge_queue {
                        (
                            "queue".into(),
                            (
                                IconName::ListOrdered,
                                theme.info_foreground,
                                ts!("note_queue"),
                            ),
                        )
                    } else {
                        (
                            "merge".into(),
                            (
                                IconName::GitMerge,
                                theme.info_foreground,
                                crate::i18n::counted(
                                    "pull_requests.stack.note_merge_one",
                                    "pull_requests.stack.note_merge",
                                    count,
                                ),
                            ),
                        )
                    }];
                    for b in &blockers {
                        notes.push((
                            ss!("blocker-{b}"),
                            (IconName::Lock, theme.danger_foreground, b.clone()),
                        ));
                    }
                    let links = target.store.read(cx).pull_requests(&target.session);
                    for l in &scope {
                        if let Some(snap) = links
                            .iter()
                            .find(|x| {
                                x.visible()
                                    && x.key.host == key.host
                                    && x.key.repository == key.repository
                                    && x.key.number == l.number
                            })
                            .and_then(|x| x.snapshot.as_ref())
                        {
                            if snap.checks_state == Some(core_pr::ChecksState::Failing) {
                                notes.push((
                                    ss!("checks-{}", l.number),
                                    (
                                        IconName::CircleX,
                                        theme.danger_foreground,
                                        ts!("note_checks", number = l.number),
                                    ),
                                ));
                            }
                            if snap.review_decision
                                == Some(core_pr::ReviewDecision::ChangesRequested)
                            {
                                notes.push((
                                    ss!("changes-{}", l.number),
                                    (
                                        IconName::MessageSquareWarning,
                                        theme.danger_foreground,
                                        ts!("note_changes", number = l.number),
                                    ),
                                ));
                            }
                        }
                    }
                    if let Some(PullRequestStackOperation {
                        started_at,
                        kind: StackOperationKind::MergeUnconfirmed { .. },
                        ..
                    }) = target
                        .offer
                        .stack
                        .as_ref()
                        .and_then(|o| o.operation.as_ref())
                    {
                        notes.push((
                            "unconfirmed".into(),
                            (
                                IconName::CircleQuestionMark,
                                theme.warning_foreground,
                                ts!(
                                    "previous_unconfirmed",
                                    ago = super::detail::ago(
                                        *started_at,
                                        target.store.read(cx).host_now_secs(cx)
                                    )
                                ),
                            ),
                        ));
                    }
                    let notes = crate::motion::keyed(
                        "pr-stack-merge-notes",
                        notes,
                        window,
                        cx,
                        |_, (icon, color, text), _, _| {
                            div()
                                .pt_1()
                                .child(line(icon.clone(), *color, text.clone()))
                                .into_any_element()
                        },
                    );
                    body = body.child(notes.render(self::notes(cx).gap_0().mt(gpui::rems(-0.25))));
                    ready = blockers.is_empty() && self.notice.is_none() && method.is_some();
                } else {
                    let rows: Vec<_> = scope
                        .iter()
                        .enumerate()
                        .map(|(index, layer)| {
                            let tag = match layer.push {
                                Some(PullRequestStackPushAccess::Write) => {
                                    tag_badge(IconName::Check, muted, ts!("access_write"))
                                }
                                Some(PullRequestStackPushAccess::MaintainerCanModify) => {
                                    tag_badge(IconName::Check, muted, ts!("access_maintainer"))
                                }
                                _ => tag_badge(
                                    IconName::Lock,
                                    theme.danger_foreground,
                                    ts!("access_denied"),
                                ),
                            };
                            layer_row(Some(index), layer, tag, true, false, cx)
                        })
                        .collect();
                    let merged: Vec<_> = state
                        .layers
                        .iter()
                        .filter(|l| l.state == PullRequestState::Merged)
                        .map(|l| l.number)
                        .collect();
                    body = kids!(
                        body,
                        kids!(
                            v_flex().gap_1(),
                            crate::typography::caption(fade_text(ts!("rebase_layers_label", count = count)), cx),
                            ..merged.iter().map(|n| crate::typography::secondary(ts!("merged_skipped", number = n), false, cx)),
                            scope_box(rows, cx)
                        ),
                        kids!(
                            notes(cx),
                            line(IconName::RefreshCw, muted, ts!("rebase_step_own")),
                            line(IconName::Upload, muted, ts!("rebase_step_lease")),
                            line(IconName::CircleDashed, muted, ts!("rebase_step_checks")),
                            line(IconName::GitBranch, muted, ts!("rebase_step_local"))
                        ),
                        crate::typography::secondary(ts!("rebase_no_promise", machine = machine), false, cx),
                        if !blockers.is_empty() => notes(cx).children(blockers.iter().map(|b| line(IconName::Lock, theme.danger_foreground, b.clone())))
                    );
                    ready = blockers.is_empty() && self.notice.is_none();
                }
                if let Some(banner) = changed_warning_banner(
                    if rebase {
                        ("pr-stack-rebase-changed", "pr-stack-rebase-review-again")
                    } else {
                        ("pr-stack-merge-changed", "pr-stack-review-again")
                    },
                    self.notice.clone(),
                    cx.listener(|this, _, _, cx| this.load(cx)),
                    window,
                    cx,
                ) {
                    body = body.child(banner);
                }
            }
        }
        let label = match (&self.kind, self.sending) {
            (StackKind::Merge { .. }, true) => ts!("submitting"),
            (StackKind::Merge { .. }, false) if count <= 1 => {
                ts!("merge_confirm_one", number = key.number)
            }
            (StackKind::Merge { .. }, false) => ts!("merge_confirm", count = count),
            (StackKind::Rebase { .. }, true) => ts!("starting"),
            (StackKind::Rebase { .. }, false) if count == 1 => ts!("rebase_confirm_one"),
            (StackKind::Rebase { .. }, false) => ts!("rebase_confirm", count = count),
        };
        let content = kids!(
            outer,
            body,
            dialog_footer(
                if rebase {
                    "pr-stack-rebase-cancel"
                } else {
                    "pr-stack-merge-cancel"
                },
                self.sending,
                Button::new(if rebase {
                    "pr-stack-rebase-confirm"
                } else {
                    "pr-stack-merge-confirm"
                })
                .when(rebase, |b| b.icon(IconName::RefreshCw))
                .disabled(!ready || self.sending)
                .label(label)
                .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
            )
        );
        if rebase {
            let shown =
                crate::motion::appear("pr-stack-rebase-view-false", true, window, cx).progress;
            crate::motion::glide_keyed(
                "pr-stack-rebase-height",
                phase,
                div().opacity(shown).child(content),
                window,
                cx,
            )
        } else {
            crate::motion::glide_keyed("pr-stack-merge-height", phase, content, window, cx)
        }
    }
}

fn open_stack_dialog(
    target: Target,
    kind: StackKind,
    load: bool,
    title: impl Fn(&StackDialog) -> String + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let store = target.store.clone();
    let dialog = cx.new(|cx| {
        let mut d = StackDialog {
            target,
            state: None,
            sending: false,
            notice: None,
            _observe: cx.observe(&store, |_, _, cx| cx.notify()),
            kind,
        };
        if load {
            d.load(cx);
        }
        d
    });
    super::lifecycle::open_locked_dialog(dialog, |d| d.sending, title, window, cx);
}

pub(super) fn open_merge_dialog(target: Target, window: &mut Window, cx: &mut App) {
    let (project, project_default) = (target.project.clone(), target.project_default);
    let scope = target
        .offer
        .stack
        .as_ref()
        .map(|o| o.map().scope().len())
        .unwrap_or(1);
    let number = target.offer.key.number.to_string();
    let title = if scope <= 1 {
        ts!("merge_title_one", number = number)
    } else {
        ts!("merge_title", number = number)
    };
    open_stack_dialog(
        target,
        StackKind::Merge {
            method: None,
            project,
            project_default,
            make_default: false,
        },
        true,
        move |_| title.clone(),
        window,
        cx,
    );
}

fn step_parts(
    step: &StackRebaseStep,
    below: Option<u64>,
    base: &str,
    cx: &App,
) -> (AnyElement, String) {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    match step {
        StackRebaseStep::Waiting => (
            Icon::new(IconName::CircleDashed)
                .text_color(muted)
                .into_any_element(),
            ts!("step_waiting"),
        ),
        StackRebaseStep::Rebasing => (
            Spinner::new().into_any_element(),
            match below {
                Some(below) => ts!("step_rebasing", number = below),
                None => ts!("step_rebasing_base", base = base),
            },
        ),
        StackRebaseStep::Pushing => (Spinner::new().into_any_element(), ts!("step_pushing")),
        StackRebaseStep::Pushed { from, to } => (
            Icon::new(IconName::CircleCheck)
                .text_color(theme.success_foreground)
                .into_any_element(),
            ts!("step_pushed", from = short(from), to = short(to)),
        ),
        StackRebaseStep::AlreadyCurrent => (
            Icon::new(IconName::Check)
                .text_color(muted)
                .into_any_element(),
            ts!("step_current"),
        ),
        StackRebaseStep::Failed { reason } => (
            Icon::new(match reason {
                StackRebaseFailure::PushUnconfirmed => IconName::CircleQuestionMark,
                StackRebaseFailure::Stopped => IconName::Minus,
                _ => IconName::CircleX,
            })
            .text_color(match reason {
                StackRebaseFailure::PushUnconfirmed => theme.warning_foreground,
                StackRebaseFailure::Stopped => muted,
                _ => theme.danger_foreground,
            })
            .into_any_element(),
            match reason {
                StackRebaseFailure::Conflict => match below {
                    Some(below) => ts!("step_conflict", number = below),
                    None => ts!("step_conflict_base", base = base),
                },
                StackRebaseFailure::LeaseRefused => ts!("step_lease"),
                StackRebaseFailure::PushUnconfirmed => ts!("step_unknown"),
                StackRebaseFailure::Stopped => ts!("step_stopped"),
                StackRebaseFailure::Git { step, .. } => {
                    ts!("step_git", step = git_step(*step))
                }
            },
        ),
        StackRebaseStep::NotStarted => (
            Icon::new(IconName::Minus)
                .text_color(muted)
                .into_any_element(),
            ts!("step_not_started"),
        ),
    }
}

fn progress_view(
    target: &Target,
    last: &mut Option<StackOperationKind>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let store = target.store.read(cx);
    let machine = machine_label(store);
    let offer = StackOffer::new(
        &target.offer.key,
        store.pull_requests(&target.session),
        store
            .thread_meta(&target.session)
            .map_or(&[][..], |meta| meta.pull_request_operations.as_slice()),
    );
    let base = offer.as_ref().map(StackOffer::base).unwrap_or_default();
    let mut started_at = None;
    let mut running = None;
    if let Some(operation) = offer.and_then(|offer| offer.operation) {
        if let StackOperationKind::Rebasing { .. } = operation.kind {
            started_at = Some(operation.started_at);
            running = Some(operation.stack);
        }
        if let StackOperationKind::Rebasing { .. } | StackOperationKind::RebaseEnded { .. } =
            operation.kind
        {
            *last = Some(operation.kind);
        }
    }
    let (last, ended): (&[core_pr::StackRebaseLayer], bool) = match last.as_ref() {
        Some(StackOperationKind::Rebasing { layers }) => (layers, false),
        Some(StackOperationKind::RebaseEnded { layers }) => (layers, true),
        _ => (&[], false),
    };
    let rows: Vec<_> = last
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let below = index
                .checked_sub(1)
                .and_then(|below| last.get(below))
                .map(|below| below.number);
            let row_id = gpui::ElementId::from(ss!("pr-stack-progress-step-{}", layer.number));
            let step = (layer.step.clone(), below);
            let icon = crate::motion::cross_fade(
                (row_id.clone(), "icon"),
                step.clone(),
                window,
                cx,
                |(step, below), _, cx| step_parts(step, *below, &base, cx).0,
            );
            let text = crate::motion::cross_fade(
                (row_id, "text"),
                step,
                window,
                cx,
                |(step, below), _, cx| {
                    div()
                        .whitespace_nowrap()
                        .child(fade_text(step_parts(step, *below, &base, cx).1))
                        .into_any_element()
                },
            );
            kids!(
                material::group_row(cx)
                    .id(ss!("pr-stack-progress-{}", layer.number))
                    .text_token(&theme.tokens.typography.xs),
                step_number(index, cx),
                icon,
                crate::typography::code(format!("#{}", layer.number), cx),
                div()
                    .grow_clip()
                    .text_meta_mono(false, cx)
                    .child(fade_text(layer.branch.clone())),
                div().flex_none().child(text)
            )
            .into_any_element()
        })
        .collect();
    let mut body = v_flex().gap_2().child(scope_box(rows, cx));
    if let Some(started) = started_at {
        body = body.child(crate::typography::secondary(
            ts!(
                "progress_started",
                ago = super::detail::ago(started, target.store.read(cx).host_now_secs(cx)),
                machine = machine
            ),
            false,
            cx,
        ));
    }
    let stopped = last.iter().find_map(|layer| match &layer.step {
        StackRebaseStep::Failed { reason } => Some((layer.number, reason)),
        _ => None,
    });
    let shown =
        crate::motion::shown_if("pr-stack-recovery", stopped.is_some() && ended, window, cx);
    if let Some((failed, reason)) = stopped.filter(|_| ended) {
        let numbers = |wanted: fn(&StackRebaseStep) -> bool| -> Vec<u64> {
            last.iter()
                .filter(|layer| wanted(&layer.step))
                .map(|layer| layer.number)
                .collect()
        };
        let pushed = numbers(|step| matches!(step, StackRebaseStep::Pushed { .. }));
        let mut rest = numbers(|step| matches!(step, StackRebaseStep::NotStarted));
        if !matches!(reason, StackRebaseFailure::PushUnconfirmed) {
            rest.insert(0, failed);
        }
        let state = match (pushed.is_empty(), rest.is_empty()) {
            (true, true) => None,
            (true, false) => Some(ts!("recovery_none", rest = list(&rest))),
            (false, true) => Some(ts!("recovery_pushed", pushed = list(&pushed))),
            (false, false) => Some(ts!(
                "recovery_state",
                pushed = list(&pushed),
                rest = list(&rest)
            )),
        };
        let layer = last.iter().position(|layer| layer.number == failed);
        let branch = layer
            .map(|index| last[index].branch.clone())
            .unwrap_or_default();
        let below = layer
            .and_then(|index| index.checked_sub(1))
            .map(|index| last[index].branch.clone())
            .unwrap_or_else(|| base.clone());
        let advice = match reason {
            StackRebaseFailure::Conflict => ts!(
                "recovery_conflict",
                number = failed,
                branch = branch,
                below = below
            ),
            StackRebaseFailure::LeaseRefused | StackRebaseFailure::PushUnconfirmed => {
                ts!("recovery_lease", branch = branch)
            }
            StackRebaseFailure::Git { .. } => ts!("recovery_git"),
            StackRebaseFailure::Stopped => ts!("recovery_stopped"),
        };
        let can_ask = !target
            .store
            .read(cx)
            .session_status_for(Some(&target.session), cx)
            .is_none_or(|status| status.conversation_read_only);
        let ask = matches!(reason, StackRebaseFailure::Conflict).then(|| {
            let ask_target = target.clone();
            let text = ts!(
                "ask_rebase_conflict",
                number = failed,
                branch = branch,
                below = below
            );
            Button::new("pr-stack-ask")
                .outline_xs()
                .disabled(!can_ask)
                .label(tr!(if can_ask {
                    "pull_requests.actions.ask_agent"
                } else {
                    "pull_requests.actions.thread_unavailable"
                }))
                .on_click(move |_, window, cx| {
                    ask_target.ask_with(text.clone(), cx);
                    window.close_dialog(cx);
                })
        });
        let url = super::page_url(
            target.store.read(cx).pull_requests(&target.session),
            &PullRequestKey::new(&target.offer.key.host, &target.offer.key.repository, failed),
        );
        let wash = kids!(
            warning_wash(cx),
            ..state.map(|state| div().child(state)),
            div().child(advice),
            kids!(
                h_flex().gap_2().items_center(),
                ..ask,
                ..url.map(|url| {
                    Button::new("pr-stack-open-failed")
                        .ghost_xs()
                        .icon(IconName::ExternalLink)
                        .label(ts!("open_layer", number = failed))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                })
            )
        );
        body = body.children(shown.map(|shown| shown.fold(wash)));
    }
    let stop = running.filter(|_| !ended).map(|stack| {
        let store = target.store.clone();
        let session = target.session.clone();
        let key = target.offer.key.clone();
        Button::new("pr-stack-progress-stop")
            .ghost_sm()
            .label(ts!("stop_rebase"))
            .on_click(update_cb!(store => |store, cx| {
                store
                    .command(
                        Command::StopStackRebase {
                            session_id: session.clone(),
                            key: key.clone(),
                            stack,
                        },
                        cx,
                    )
                    .detach();
            }))
    });
    body.child(kids!(
        h_flex().justify_end().gap_2(),
        ..stop,
        Button::new("pr-stack-progress-close")
            .outline_sm()
            .label(t_if!(ended, "done", "hide"))
            .on_click(|_, window, cx| window.close_dialog(cx))
    ))
    .into_any_element()
}

fn open_rebase_modal(target: Target, started: bool, window: &mut Window, cx: &mut App) {
    let stack = target
        .offer
        .stack
        .as_ref()
        .map(|o| o.map().stack.number)
        .unwrap_or_default();
    open_stack_dialog(
        target,
        StackKind::Rebase {
            started,
            last: None,
        },
        !started,
        move |d| {
            if matches!(d.kind, StackKind::Rebase { started: true, .. }) {
                ts!("progress_title", stack = stack)
            } else {
                ts!("rebase_title", stack = stack)
            }
        },
        window,
        cx,
    );
}

pub(super) fn open_rebase_dialog(target: Target, window: &mut Window, cx: &mut App) {
    open_rebase_modal(target, false, window, cx);
}

fn open_progress(target: Target, window: &mut Window, cx: &mut App) {
    open_rebase_modal(target, true, window, cx);
}
