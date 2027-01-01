use std::collections::BTreeMap;

use crate::session::Subscription;
use tcode_protocol::{
    ProtocolError, PullRequestAction, PullRequestActionResult, PullRequestLabelCandidates,
    PullRequestRead, PullRequestReadResponse, PullRequestReviewState, PullRequestReviewer,
    PullRequestReviewerCandidates, PullRequestReviewerKind,
};

use super::compose::{Sheet, Write};
use super::detail::{PullRequestView, reason};
use crate::ui_prelude::*;
use crate::{
    material, widgets::Popover, widgets::checkbox::Checkbox, widgets::input::Input,
    widgets::input::InputEvent, widgets::input::InputState, widgets::spinner::Spinner,
};
crate::tr_scope!("pull_requests.");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PickerKind {
    Labels,
    Reviewers,
}

#[derive(Clone)]
struct Row {
    id: String,
    key: String,
    reviewer: Option<PullRequestReviewer>,
    applied: bool,
    color: Option<String>,
    avatar: Option<String>,
    secondary: Option<String>,
}

pub(super) struct Picker {
    kind: PickerKind,
    filter: Model<InputState>,
    _filter: Subscription,
    rows: Option<Vec<Row>>,
    complete: bool,
    error: Option<ProtocolError>,
    staged: BTreeMap<String, bool>,
    applying: bool,
}

fn label_color(hex: Option<&str>, cx: &ClientUi) -> fuju::Color {
    hex.and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
        .map(|value| fuju::Color::hex(value).into())
        .unwrap_or(cx.theme().muted_foreground)
}

fn dot(color: fuju::Color) -> impl IntoWidget {
    block().fixed().size(10.).pill().background(color)
}

#[derive(Clone)]
enum MetaChip {
    Caption {
        icon: IconName,
        title: String,
    },
    Empty(String),
    Reviewer {
        name: String,
        avatar: Option<(String, Option<crate::scene::PictureSource>)>,
        icon: IconName,
        color: fuju::Color,
        tooltip: String,
    },
    Label {
        name: String,
        color: fuju::Color,
        description: Option<String>,
    },
    Edit,
}

impl MetaChip {
    fn render(&self, muted: fuju::Color, cx: &ClientUi) -> Widget {
        match self {
            Self::Caption { icon, title } => kids!(
                hstack().min_width(72.).gap(4.0).items_center().ink(muted),
                Icon::new(icon.clone()),
                fade_text(title.clone())
            )
            .widget(),
            Self::Empty(text) => block().ink(muted).child(fade_text(text.clone())).widget(),
            Self::Reviewer {
                name,
                avatar,
                icon,
                color,
                tooltip,
            } => {
                let (verdict, icon, color) =
                    (ss!("pr-reviewer-verdict-{name}"), icon.clone(), *color);
                let tooltip = tooltip.clone();
                kids!(
                    hstack()
                        .id(ss!("pr-reviewer-{name}"))
                        .gap(4.0)
                        .items_center()
                        .when_some(avatar.clone(), |chip, (login, source)| {
                            chip.child(super::conversation::avatar_image(&login, source, 16., cx))
                        }),
                    fade_text(name.clone()),
                    crate::motion::Sampled::new(move |window, cx| {
                        crate::motion::status_icon(verdict, icon, color, window, cx)
                    })
                )
                .with_text_tooltip(tooltip)
                .widget()
            }
            Self::Label {
                name,
                color,
                description,
            } => kids!(
                hstack()
                    .id(ss!("pr-label-{name}"))
                    .pad_x(cx.theme().tokens.spacing.sm)
                    .gap(4.0)
                    .items_center()
                    .round(material::radius_chip(cx))
                    .border(1.)
                    .border_color(cx.theme().border)
                    .background(cx.theme().secondary)
                    .text_xs_tok(cx),
                dot(*color),
                fade_text(name.clone())
            )
            .when_some(description.clone(), |chip, description| {
                chip.with_text_tooltip(description)
            })
            .widget(),
            Self::Edit => crate::empty(),
        }
    }
}

impl PullRequestView {
    fn picker(&self) -> Option<&Picker> {
        self.writes()?.picker.as_ref()
    }

    fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.writes_mut()?.picker.as_mut()
    }

    fn open_picker(&mut self, kind: PickerKind, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let filter = cx.model(|cx| {
            InputState::new(window, cx).placeholder(tr!(match kind {
                PickerKind::Labels => "pull_requests.meta.labels_search",
                PickerKind::Reviewers => "pull_requests.meta.reviewers_search",
            }))
        });
        let subscription = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.changed();
            }
        });
        filter.update(cx, |filter, cx| filter.focus(window, cx));
        if let Some(writes) = self.writes_mut() {
            writes.picker = Some(Picker {
                kind,
                filter,
                _filter: subscription,
                rows: None,
                complete: true,
                error: None,
                staged: BTreeMap::new(),
                applying: false,
            });
            writes.sheet = Some(match kind {
                PickerKind::Labels => Sheet::Labels,
                PickerKind::Reviewers => Sheet::Reviewers,
            });
        }
        let read = match kind {
            PickerKind::Labels => PullRequestRead::LabelCandidates,
            PickerKind::Reviewers => PullRequestRead::ReviewerCandidates,
        };
        let answer = move |response: PullRequestReadResponse| match kind {
            PickerKind::Labels => response
                .label_candidates()
                .map(|labels| (labels.complete, label_rows(labels))),
            PickerKind::Reviewers => response
                .reviewer_candidates()
                .map(|reviewers| (reviewers.complete, reviewer_rows(reviewers))),
        };
        self.read(read, answer, cx, move |page, result, _| {
            let Some(picker) = page
                .writes
                .picker
                .as_mut()
                .filter(|picker| picker.kind == kind)
            else {
                return;
            };
            match result {
                Ok(((complete, rows), _)) => {
                    picker.complete = complete;
                    picker.rows = Some(rows);
                }
                Err(error) => picker.error = Some(error),
            }
        });
        cx.changed();
    }

    fn close_picker(&mut self, cx: &mut ModelCx<Self>) {
        self.edit_writes(cx, |writes| {
            if writes.picker.as_ref().is_none_or(|picker| !picker.applying) {
                writes.picker = None;
                writes.sheet = None;
            }
        });
    }

    fn toggle_staged(&mut self, key: String, applied: bool, cx: &mut ModelCx<Self>) {
        if let Some(picker) = self.picker_mut() {
            match picker.staged.get(&key).copied() {
                Some(_) => {
                    picker.staged.remove(&key);
                }
                None => {
                    picker.staged.insert(key, !applied);
                }
            }
        }
        cx.changed();
    }

    fn apply_picker(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(current) = self.current.clone() else {
            return;
        };
        let Some(picker) = self.picker_mut() else {
            return;
        };
        if picker.applying || picker.staged.is_empty() {
            return;
        }
        picker.applying = true;
        let kind = picker.kind;
        let rows = picker.rows.clone().unwrap_or_default();
        let (adds, removes): (Vec<_>, Vec<_>) = picker
            .staged
            .iter()
            .map(|(key, checked)| (key.clone(), *checked))
            .partition(|(_, checked)| *checked);
        let names =
            |list: Vec<(String, bool)>| list.into_iter().map(|(key, _)| key).collect::<Vec<_>>();
        let (adds, removes) = (names(adds), names(removes));
        let reviewers = |keys: &[String]| -> Vec<PullRequestReviewer> {
            keys.iter()
                .filter_map(|id| rows.iter().find(|row| row.id == *id))
                .filter_map(|row| row.reviewer.clone())
                .collect()
        };
        let action = match kind {
            PickerKind::Labels => PullRequestAction::SetLabels {
                add: adds,
                remove: removes,
            },
            PickerKind::Reviewers => PullRequestAction::SetReviewers {
                add: reviewers(&adds),
                remove: reviewers(&removes),
            },
        };
        let write = match kind {
            PickerKind::Labels => Write::Labels,
            PickerKind::Reviewers => Write::Reviewers,
        };
        let task = self.command_write(action, cx);
        cx.changed();
        cx.spawn_in_then(window, task, move |this, result, window, cx| {
            this.written(&current, write, &result, window, cx);
            if let Some(page) = this.pages.get_mut(&current) {
                if let Some(picker) = page.writes.picker.as_mut() {
                    picker.applying = false;
                }
                if !matches!(result, PullRequestActionResult::Rejected(_)) {
                    page.writes.picker = None;
                    page.writes.sheet = None;
                }
            }
            cx.changed();
        });
    }

    pub(super) fn meta_block(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let conversation = self.page()?.conversation.data.as_ref()?;
        let permissions = conversation.permissions.clone();
        let read_only = self.read_only(cx);
        let labelled = conversation.capabilities.labels;
        let (can_review, can_label) = (
            permissions.request_reviewers && !read_only,
            labelled && permissions.label && !read_only,
        );
        if conversation.reviewers.is_empty()
            && conversation.labels.is_empty()
            && !can_review
            && !can_label
        {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let compact = self.compact(cx);
        let reviewers: Vec<(SmolStr, MetaChip)> = conversation
            .reviewers
            .iter()
            .map(|state| {
                let (icon, color) = super::review_verdict_icon(state.verdict, muted, cx);
                let word = match state.verdict {
                    Some(PullRequestReviewState::Approved) => "pull_requests.meta.state_approved",
                    Some(PullRequestReviewState::ChangesRequested) => {
                        "pull_requests.meta.state_changes_requested"
                    }
                    Some(_) => "pull_requests.meta.state_commented",
                    None => "pull_requests.meta.state_requested",
                };
                let team = state.reviewer.kind == PullRequestReviewerKind::Team;
                let name = state.reviewer.login.clone();
                let tooltip = ts!(
                    "meta.reviewer_state",
                    login = name.clone(),
                    state = tr!(word).into_owned()
                );
                let avatar = (!team).then(|| {
                    (
                        state.reviewer.login.clone(),
                        self.avatar_source(state.avatar_url.as_deref()),
                    )
                });
                (
                    ss!("reviewer-{name}"),
                    MetaChip::Reviewer {
                        name,
                        avatar,
                        icon,
                        color,
                        tooltip,
                    },
                )
            })
            .collect();
        let labels: Vec<(SmolStr, MetaChip)> = conversation
            .labels
            .iter()
            .map(|label| {
                (
                    ss!("label-{}", label.name),
                    MetaChip::Label {
                        name: label.name.clone(),
                        color: label_color(label.color.as_deref(), cx),
                        description: label.description.clone(),
                    },
                )
            })
            .collect();
        let row = |selector: &'static str,
                   icon: IconName,
                   title: &'static str,
                   empty: &'static str,
                   chips: Vec<(SmolStr, MetaChip)>,
                   edit: Option<Widget>| {
            let mut parts = vec![(
                SmolStr::from("caption"),
                MetaChip::Caption {
                    icon,
                    title: tr_s!(title),
                },
            )];
            if chips.is_empty() {
                parts.push(("empty".into(), MetaChip::Empty(tr_s!(empty))));
            }
            parts.extend(chips);
            if edit.is_some() {
                parts.push(("edit".into(), MetaChip::Edit));
            }
            let mut edit = edit;
            crate::motion::Sampled::new(move |window, cx| {
                let parts =
                    crate::motion::keyed_across(selector, parts, window, cx, |_, part, _, cx| {
                        let part = match part {
                            MetaChip::Edit => edit.take(),
                            part => Some(part.render(muted, cx)),
                        };
                        block().pad_left(8.0).children(part).widget()
                    });
                parts.render(
                    hstack()
                        .dbg(selector)
                        .margin_left(crate::scene::em(-0.5))
                        .gap_y(8.0)
                        .items_center()
                        .flex_wrap()
                        .fg(cx),
                )
            })
        };
        let reviewers_edit = can_review.then(|| self.picker_popover(PickerKind::Reviewers, cx));
        let labels_edit = can_label.then(|| self.picker_popover(PickerKind::Labels, cx));
        Some(
            kids!(vstack()
            .pad_y(8.0)
            .gap(4.0)
            .border_bottom(1.)
            .border_color(cx.theme().border)
            .text_secondary(compact, cx), row(
                "pr-meta-reviewers",
                IconName::Users,
                "pull_requests.meta.reviewers",
                "pull_requests.meta.no_reviewers",
                reviewers,
                reviewers_edit,
            ), if labelled || !conversation.labels.is_empty() => row(
                    "pr-meta-labels",
                    IconName::Tag,
                    "pull_requests.meta.labels",
                    "pull_requests.meta.no_labels",
                    labels,
                    labels_edit,
                ))
            .widget(),
        )
    }

    fn picker_popover(&self, kind: PickerKind, cx: &mut ModelCx<Self>) -> Widget {
        let view = cx.owner();
        let sheet = match kind {
            PickerKind::Labels => Sheet::Labels,
            PickerKind::Reviewers => Sheet::Reviewers,
        };
        let title = tr_s!(match kind {
            PickerKind::Labels => "pull_requests.meta.labels_title",
            PickerKind::Reviewers => "pull_requests.meta.reviewers_title",
        });
        let id = match kind {
            PickerKind::Labels => "pr-labels-edit",
            PickerKind::Reviewers => "pr-reviewers-edit",
        };
        let popover = Popover::new(ss!("{id}-picker"))
            .open(self.sheet_open(&sheet))
            .on_open_change(clone_move!(view => move |open, _, cx| {
                if !*open {
                    view.update(cx, |view, cx| view.close_picker(cx));
                }
            }))
            .trigger(
                Button::new(id)
                    .ghost_xs()
                    .label(t!("meta.edit"))
                    .on_activate(
                        cx.handler(move |this, _, window, cx| this.open_picker(kind, window, cx)),
                    ),
            );
        let popover = if self.compact(cx) {
            popover.bottom_sheet(title)
        } else {
            popover
        };
        popover
            .content(move |_, window, cx| Self::picker_body(&view, window, cx))
            .widget()
    }

    fn picker_body(view: &Model<Self>, window: &mut Surface, cx: &mut ClientUi) -> Widget {
        let loading = view
            .read(cx)
            .picker()
            .is_some_and(|picker| picker.rows.is_none() && picker.error.is_none());
        let spinning = crate::motion::step(
            "pr-picker-loading",
            if loading { 1. } else { 0. },
            window,
            cx,
        );
        let glide = crate::motion::GlideState::keyed("pr-picker-height", window, cx);
        let this = view.read(cx);
        let compact = this.compact(cx);
        let host_name = this.host_name(cx);
        let Some(picker) = this.picker() else {
            return crate::empty();
        };
        let kind = picker.kind;
        let filter = picker.filter.read(cx).value().to_lowercase();
        let row_height = material::selectable_row_height(compact);
        let answered = match (&picker.rows, &picker.error) {
            (_, Some(_)) => 1,
            (None, None) => 0,
            (Some(rows), None) if rows.is_empty() => 2,
            (Some(_), None) => 3,
        };
        let body: Widget = match (&picker.rows, &picker.error) {
            (_, Some(error)) => block()
                .pad_x(8.0)
                .pad_y(8.0)
                .text_secondary(compact, cx)
                .ink(cx.theme().warning_foreground)
                .child(t!("meta.read_failed", reason = reason(error)))
                .widget(),
            (None, None) => loading_line(row_height, compact, cx).widget(),
            (Some(rows), None) if rows.is_empty() => material::empty_row(
                tr!(match kind {
                    PickerKind::Labels => "pull_requests.meta.labels_empty",
                    PickerKind::Reviewers => "pull_requests.meta.reviewers_empty",
                }),
                cx,
            )
            .widget(),
            (Some(rows), None) => {
                let shown: Vec<_> = rows
                    .iter()
                    .filter(|row| {
                        filter.is_empty()
                            || row.key.to_lowercase().contains(&filter)
                            || row
                                .secondary
                                .as_ref()
                                .is_some_and(|text| text.to_lowercase().contains(&filter))
                    })
                    .cloned()
                    .collect();
                if shown.is_empty() {
                    material::empty_row(
                        tr!(match kind {
                            PickerKind::Labels => "pull_requests.meta.labels_no_match",
                            PickerKind::Reviewers => "pull_requests.meta.reviewers_no_match",
                        }),
                        cx,
                    )
                    .widget()
                } else {
                    vstack()
                        .id("pr-picker-rows")
                        .max_height(280.)
                        .overflow_y_scroll()
                        .children(shown.into_iter().enumerate().map(|(index, row)| {
                            let checked =
                                picker.staged.get(&row.id).copied().unwrap_or(row.applied);
                            let lead = match kind {
                                PickerKind::Labels => {
                                    dot(label_color(row.color.as_deref(), cx)).widget()
                                }
                                PickerKind::Reviewers => {
                                    this.avatar(&row.key, row.avatar.as_deref(), 20., cx)
                                }
                            };
                            let toggle_view = view.clone();
                            let (id, applied) = (row.id.clone(), row.applied);
                            kids!(
                                Checkbox::new(("pr-picker-row", index))
                                    .aria_label(row.key.clone())
                                    .checked(checked)
                                    .disabled(picker.applying)
                                    .height(row_height)
                                    .pad_x(8.0)
                                    .gap(8.0)
                                    .items_center(),
                                lead,
                                crate::typography::body(fade_text(row.key.clone()), compact, cx,),
                                ..row.secondary.clone().map(|secondary| {
                                    block()
                                        .grow_clip()
                                        .text_secondary(compact, cx)
                                        .child(fade_text(secondary))
                                })
                            )
                            .on_activate(update_cb!(toggle_view => |view, cx| {
                                view.toggle_staged(id.clone(), applied, cx)
                            }))
                            .widget()
                        }))
                        .widget()
                }
            }
        };
        let changes = picker.staged.len();
        let applying = picker.applying;
        kids!(vstack()
            .when(!compact, |body| body.width(320.))
            .when(compact, |body| body.fill_width())
            .pad(4.0)
            .gap(4.0)
            .font_family(cx.theme().font_family.clone()), block().pad(4.0).child(Input::new(&picker.filter)), crate::motion::SizeGlide::new(
                    &glide,
                    kids!(block()
                        , block()
                                .opacity(if loading { 1. } else { 1. - spinning })
                                .child(body), if !loading && spinning > 0. => loading_line(row_height, compact, cx)
                                    .absolute()
                                    .top(0.0)
                                    .left(0.0)
                                    .right(0.0)
                                    .opacity(spinning)),
                )
                .on_change(answered), if !picker.complete => block().pad_x(8.0).text_secondary(compact, cx).child(tr!(
                    match kind {
                        PickerKind::Labels => "pull_requests.meta.labels_truncated",
                        PickerKind::Reviewers => "pull_requests.meta.reviewers_truncated",
                    },
                    host_name = host_name.clone()
                )), kids!(hstack()
                    .justify_end()
                    .gap(8.0)
                    .pad_x(8.0)
                    .pad_y(8.0)
                    .border_top(1.)
                    .border_color(cx.theme().border), Button::new("pr-picker-cancel")
                            .ghost_xs()
                            .disabled(applying)
                            .label(t!("meta.cancel"))
                            .on_activate(update_cb!(view => |view, cx| view.close_picker(cx))), Button::new("pr-picker-apply")
                            .primary_xs()
                            .loading(applying)
                            .disabled(changes == 0)
                            .label(match changes {
                                0 => ts!("meta.apply"),
                                1 => ts!("meta.apply_count_one"),
                                _ => {
                                    ts!("meta.apply_count", count = changes)
                                }
                            })
                            .on_activate(update_win_cb!(view => |view, window, cx| view.apply_picker(window, cx)))))
            .widget()
    }
}

fn label_rows(labels: PullRequestLabelCandidates) -> Vec<Row> {
    let mut rows: Vec<Row> = labels
        .labels
        .into_iter()
        .map(|label| Row {
            id: label.id,
            key: label.name,
            reviewer: None,
            applied: label.applied,
            color: label.color,
            avatar: None,
            secondary: label.description,
        })
        .collect();
    rows.sort_by_key(|row| !row.applied);
    rows
}

fn reviewer_rows(reviewers: PullRequestReviewerCandidates) -> Vec<Row> {
    reviewers
        .reviewers
        .into_iter()
        .map(|candidate| Row {
            id: candidate.reviewer.id.clone(),
            key: candidate.reviewer.login.clone(),
            applied: candidate.requested,
            color: None,
            avatar: candidate.avatar_url,
            secondary: candidate.name,
            reviewer: Some(candidate.reviewer),
        })
        .collect()
}

fn loading_line(height: f32, compact: bool, cx: &ClientUi) -> crate::scene::Block {
    kids!(
        hstack()
            .pad_x(8.0)
            .height(height)
            .gap(8.0)
            .items_center()
            .text_secondary(compact, cx),
        Spinner::new(),
        fade_text(t!("meta.loading"))
    )
}
