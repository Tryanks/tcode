use crate::ui_prelude::*;
use std::path::Path;

use crate::material::{Bar, TOUCH_TARGET, bar_height};
use crate::scene::{Activation, Block};
use crate::widgets::spinner::Spinner;
use agent::TurnStatus;
use fuju::Role;
use tcode_core::session::{TimelineEntry, TurnMeta};

use super::super::timeline::rows::RowPart;

pub(crate) type WorkLogArgs<'a> = (
    usize,
    &'a RowPart,
    &'a TurnMeta,
    &'a Path,
    &'a [&'a TimelineEntry],
    bool,
);

pub(crate) struct WorkLogData {
    pub(crate) index: usize,
    pub(crate) compact: bool,
    pub(crate) segment_id: String,
    pub(crate) capsule_label: String,
    pub(crate) duration: Option<String>,
    pub(crate) outcome: TurnStatus,
    pub(crate) expanded: bool,
    pub(crate) running: bool,
    pub(crate) rows: Vec<Widget>,
    pub(crate) hover: crate::motion::ListHover,
    pub(crate) motion: crate::motion::owned::Owned,
}

pub(crate) fn work_log(
    data: WorkLogData,
    on_toggle: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget {
    let WorkLogData {
        index,
        compact,
        segment_id,
        capsule_label,
        duration,
        outcome,
        expanded,
        running,
        rows,
        hover,
        motion,
    } = data;
    let muted = cx.theme().muted_foreground;
    let key = format!("worklog-header-{index}-{segment_id}");
    let radius = crate::material::radius_button(cx);
    let fill = hover.layer(key.clone(), cx.theme().accent, radius);
    let header = kids!(
        crate::material::accessible_clickable(
            hstack(),
            SmolStr::from(key.clone()),
            Role::Button,
            capsule_label.clone(),
            cx,
        )
        .dbg(key)
        .aria_expanded(expanded)
        .self_start()
        .height(bar_height(Bar::Section, false))
        .when(compact, |row| row
            .height(crate::scene::Length::Auto)
            .min_height(TOUCH_TARGET))
        .when(compact, |row| row
            .max_width(crate::scene::fraction(1.))
            .flex_wrap())
        .pad_x(6.0)
        .gap(6.0)
        .items_center()
        .round(radius)
        .text_body(false, cx)
        .ink(muted)
        .pointer()
        .on_activate(on_toggle),
        fill,
        crate::widgets::Chevron::new(ss!("worklog-chevron-{index}-{segment_id}"), expanded)
            .owned(&motion)
            .ink(muted),
        capsule_label.clone(),
        settled_state(
            &motion,
            ss!("worklog-state-{index}-{segment_id}"),
            ss!("worklog-running-{index}-{segment_id}"),
            running,
            outcome,
            capsule_label,
            duration,
            cx,
        )
    );

    kids!(vstack()
        .fill_width()
        .gap(4.0), header, if expanded && !rows.is_empty() => work_log_body(rows))
}

pub(crate) fn work_log_body(rows: Vec<Widget>) -> Block {
    vstack().fill_width().gap(4.0).pad_left(22.).children(rows)
}

#[allow(clippy::too_many_arguments)]
fn settled_state(
    motion: &crate::motion::owned::Owned,
    id: SmolStr,
    running_selector: SmolStr,
    running: bool,
    outcome: TurnStatus,
    label: String,
    duration: Option<String>,
    cx: &ClientUi,
) -> Widget {
    let primary = cx.theme().primary;
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let running_selector = running_selector.clone();
        motion.cross_fade_part(id, running, window, cx, move |running, window, cx| {
            if *running {
                let selector = running_selector.clone();
                return block()
                    .fixed()
                    .dbg(selector)
                    .child(Spinner::new().color(primary))
                    .widget();
            }
            let failure = match outcome {
                TurnStatus::Completed => None,
                TurnStatus::Failed => Some(tr!("chat.work_log_failed")),
                TurnStatus::Interrupted => Some(tr!("chat.work_log_interrupted")),
            };
            let theme = cx.theme();
            let typography = &theme.tokens.typography;
            let duration = duration.clone().map(|duration| {
                let drop = crate::typography::baseline_below_centre(
                    SmolStr::from(label.clone()),
                    theme.font_family.clone(),
                    typography.sm.size,
                    window,
                ) - crate::typography::baseline_below_centre(
                    SmolStr::from(duration.clone()),
                    typography.mono.clone(),
                    typography.xs.size,
                    window,
                );
                block()
                    .fixed()
                    .text_meta_mono(false, cx)
                    .top(drop)
                    .child(duration)
            });
            hstack()
                .gap(6.0)
                .items_center()
                .when_some(failure, |row, failure| {
                    row.child(crate::material::status_chip(
                        crate::material::StatusTone::Danger,
                        failure,
                        cx,
                    ))
                })
                .children(duration)
                .widget()
        })
    })
    .widget()
}
