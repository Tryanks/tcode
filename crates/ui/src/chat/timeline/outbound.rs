use super::*;
use crate::chat::components::notices::ACTOR;
use crate::chat::components::outbound::{
    Expanded, OutboundRow, Phrase, TargetLine, Title, outbound_row,
};
use crate::chat::model::{format_local_time, received_key};
use crate::chat::tools::threads::{self, Outbound, OutboundKind, Outcome, SentHow, Target};
use crate::material::{StatusTone, event_card};
use crate::store::Receipt;
use std::rc::Rc;
use tcode_core::control::WatchEvent;
use tcode_core::session::DeliveryHow;

const COLLAPSE_AFTER: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::chat) enum SendState {
    Unknown,
    Sent(SentHow),
    Delivered {
        how: Option<DeliveryHow>,
        at: Option<u64>,
    },
    Dropped,
    NotSent(String),
}

fn send_state(target: &Target, receipt: Option<Receipt>) -> SendState {
    match &target.outcome {
        None => return SendState::Unknown,
        Some(Outcome::NotApplied(reason)) => return SendState::NotSent(reason.clone()),
        Some(Outcome::Applied(_)) => {}
    }
    match receipt {
        Some(Receipt::Delivered { how, at }) => SendState::Delivered { how, at },
        Some(Receipt::Dropped { .. }) => SendState::Dropped,
        None => target.how.map_or(SendState::Unknown, SendState::Sent),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tally {
    Delivered,
    Sent,
    Queued,
    Dropped,
    NotSent,
}

impl SendState {
    fn tally(&self) -> Option<Tally> {
        Some(match self {
            Self::Unknown => return None,
            Self::Delivered { .. } | Self::Sent(SentHow::LegacySteered) => Tally::Delivered,
            Self::Sent(SentHow::Steering | SentHow::Starting | SentHow::Joining) => Tally::Sent,
            Self::Sent(
                SentHow::Queued
                | SentHow::QueuedUnsupported
                | SentHow::Scheduled
                | SentHow::LegacyQueued,
            ) => Tally::Queued,
            Self::Dropped => Tally::Dropped,
            Self::NotSent(_) => Tally::NotSent,
        })
    }
}

fn tallied(states: &[SendState]) -> Option<Phrase> {
    let order = [
        (Tally::Delivered, "chat.sent.count_delivered"),
        (Tally::Sent, "chat.sent.count_sent"),
        (Tally::Queued, "chat.sent.count_queued"),
        (Tally::Dropped, "chat.sent.count_dropped"),
        (Tally::NotSent, "chat.sent.count_not_sent"),
    ];
    let tallies: Vec<Tally> = states.iter().filter_map(SendState::tally).collect();
    let parts: Vec<String> = order
        .iter()
        .filter_map(|(tally, key)| {
            let count = tallies.iter().filter(|each| *each == tally).count();
            (count > 0).then(|| tr_s!(*key, count = count))
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let tone = if tallies.contains(&Tally::NotSent) {
        Some(StatusTone::Danger)
    } else if tallies.contains(&Tally::Dropped) {
        Some(StatusTone::Warning)
    } else {
        None
    };
    Some(Phrase {
        text: crate::i18n::join_list(parts).into(),
        tone,
    })
}

fn reason_text(reason: &str) -> String {
    let key = match reason.split_once(':').map_or(reason, |(head, _)| head) {
        "unknown_thread" | "unknown thread" => "chat.reason.unknown_thread",
        "thread_moved" => "chat.reason.thread_moved",
        "outside_space" => "chat.reason.outside_space",
        "archived" => "chat.reason.archived",
        "read-only" => "chat.reason.read_only",
        "draft" => "chat.reason.draft",
        "not your subagent" => "chat.reason.not_your_subagent",
        _ if still_preparing(reason) => "chat.reason.still_preparing",
        _ => return reason.to_owned(),
    };
    tr_s!(key)
}

fn still_preparing(reason: &str) -> bool {
    reason.starts_with("the provider is still getting ready")
}

pub(in crate::chat) struct PhraseFacts<'a> {
    pub(in crate::chat) sent_at: Option<u64>,
    pub(in crate::chat) due: Option<u64>,
    pub(in crate::chat) harness: Option<&'a str>,
}

pub(in crate::chat) fn sent_phrase(
    state: &SendState,
    facts: PhraseFacts<'_>,
    moment: impl Fn(u64) -> String,
) -> Option<(String, Option<StatusTone>)> {
    let said = match state {
        SendState::Unknown => return None,
        SendState::NotSent(reason) => {
            return Some((
                tr_s!("chat.sent.skipped", reason = reason_text(reason)),
                Some(StatusTone::Danger),
            ));
        }
        SendState::Dropped => {
            return Some((tr_s!("chat.sent.dropped"), Some(StatusTone::Warning)));
        }
        SendState::Sent(how) => match how {
            SentHow::Steering => tr_s!("chat.sent.steering"),
            SentHow::Starting => tr_s!("chat.sent.starting"),
            SentHow::Joining => tr_s!("chat.sent.joining"),
            SentHow::Queued => tr_s!("chat.sent.queued"),
            SentHow::QueuedUnsupported => match facts.harness {
                Some(harness) => tr_s!("chat.sent.queued_unsupported", harness = harness),
                None => tr_s!("chat.sent.queued"),
            },
            SentHow::Scheduled => match facts.due {
                Some(due) => tr_s!("chat.sent.scheduled", time = moment(due)),
                None => tr_s!("chat.sent.queued_legacy"),
            },
            SentHow::LegacySteered => tr_s!("chat.sent.steered"),
            SentHow::LegacyQueued => tr_s!("chat.sent.queued_legacy"),
        },
        SendState::Delivered { how, at } => match how {
            Some(DeliveryHow::Steered) => tr_s!("chat.sent.steered"),
            Some(DeliveryHow::Started) => tr_s!("chat.sent.started"),
            Some(DeliveryHow::AfterTurn) => match at.zip(facts.sent_at) {
                Some((at, sent)) if at.saturating_sub(sent) >= 60_000 => tr_s!(
                    "chat.sent.delivered_after",
                    wait = crate::time::format_span(at.saturating_sub(sent) / 1000)
                ),
                Some(_) => tr_s!("chat.sent.delivered_queued"),
                None => tr_s!("chat.sent.delivered"),
            },
            Some(DeliveryHow::Scheduled) => match at {
                Some(at) => tr_s!("chat.sent.delivered_scheduled", time = moment(at / 1000)),
                None => tr_s!("chat.sent.delivered"),
            },
            None => tr_s!("chat.sent.delivered"),
        },
    };
    Some((said, None))
}

fn watch_events(events: &[WatchEvent]) -> String {
    crate::i18n::join_list(events.iter().map(|event| match event {
        WatchEvent::TurnCompleted => tr_s!("chat.watch_when.turn_completed"),
        WatchEvent::Idle => tr_s!("chat.watch_when.idle"),
        WatchEvent::NeedsInput => tr_s!("chat.watch_when.needs_input"),
        WatchEvent::NeedsApproval => tr_s!("chat.watch_when.needs_approval"),
        WatchEvent::Settled => tr_s!("chat.watch_when.settled"),
        WatchEvent::PrChanged => tr_s!("chat.watch_when.pr_changed"),
    }))
}

fn raw_text(call: &Outbound<'_>) -> String {
    let input = serde_json::to_string_pretty(call.input).unwrap_or_default();
    let output = call
        .output
        .map(|output| {
            serde_json::from_str::<serde_json::Value>(output.trim())
                .ok()
                .and_then(|value| serde_json::to_string_pretty(&value).ok())
                .unwrap_or_else(|| output.to_owned())
        })
        .unwrap_or_default();
    [input, output]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl TimelineView {
    pub(super) fn compose_outbound(
        &self,
        turn: usize,
        run: &[&TimelineEntry],
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let calls: Vec<(&TimelineEntry, Outbound<'_>)> = run
            .iter()
            .filter_map(|entry| Some((*entry, threads::outbound(entry)?)))
            .collect();
        let rows: Vec<Widget> = calls
            .iter()
            .map(|(entry, call)| {
                let row = self.outbound(turn, entry, call, window, cx);
                outbound_row(row, &self.motion)
            })
            .collect();
        let mut rows = rows.into_iter();
        let mut items: Vec<Widget> = Vec::new();
        let mut start = 0;
        while start < calls.len() {
            let sends = calls[start..]
                .iter()
                .take_while(|(_, call)| call.kind == OutboundKind::Send)
                .count();
            if sends > COLLAPSE_AFTER {
                let group = rows.by_ref().take(sends).collect();
                items.push(self.collapsed_sends(turn, &calls[start..start + sends], group, cx));
                start += sends;
            } else {
                let step = sends.max(1);
                items.extend(rows.by_ref().take(step));
                start += step;
            }
        }
        vstack().fill_width().gap(8.0).children(items).widget()
    }

    fn collapsed_sends(
        &self,
        turn: usize,
        calls: &[(&TimelineEntry, Outbound<'_>)],
        rows: Vec<Widget>,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let first = calls[0].0;
        let key = format!("outbound-run-{}", first.id);
        let states: Vec<SendState> = calls
            .iter()
            .flat_map(|(_, call)| self.states(call, cx))
            .collect();
        let expanded = self.expanded.contains(&key);
        outbound_row(
            OutboundRow {
                key: format!("run-{}", first.id),
                icon: IconName::Send,
                tone: None,
                sentence: tr_s!("chat.sent.collapsed", count = states.len()),
                titles: Vec::new(),
                phrase: tallied(&states),
                text: None,
                at: calls
                    .last()
                    .and_then(|(entry, _)| entry.ts)
                    .map(|at| format_local_time(at).into()),
                expanded,
                on_toggle: Some(self.toggler(turn, key, cx)),
                detail: Some(Expanded {
                    body: None,
                    attachments: None,
                    targets: Vec::new(),
                    rows,
                }),
                received: None,
            },
            &self.motion,
        )
    }

    fn toggler(&self, turn: usize, key: String, cx: &mut ModelCx<Self>) -> event_card::Toggle {
        Rc::new(cx.handler(move |this, _: &Activation, _, cx| {
            this.toggle_expanded(turn, &key, cx);
        }))
    }

    pub(super) fn states(&self, call: &Outbound<'_>, cx: &ClientUi) -> Vec<SendState> {
        let store = self.workspace_store.read(cx);
        call.targets
            .iter()
            .map(|target| {
                let receipt = target
                    .message_id
                    .as_deref()
                    .filter(|_| call.machine.is_none())
                    .and_then(|message_id| {
                        store.message_receipt_for(self.session_id.as_deref(), message_id, cx)
                    });
                send_state(target, receipt)
            })
            .collect()
    }

    fn target_title(
        &self,
        key: String,
        call: &Outbound<'_>,
        target: &Target,
        cx: &ClientUi,
    ) -> Title {
        let named = self.named_thread(&target.thread_id, call.machine, target.title.as_deref(), cx);
        Title {
            key,
            title: named.title,
            machine: named.machine,
            on_open: named.on_open,
        }
    }

    fn send_phrase(
        &self,
        call: &Outbound<'_>,
        entry: &TimelineEntry,
        target: &Target,
        state: &SendState,
        cx: &ClientUi,
    ) -> Option<Phrase> {
        let store = self.workspace_store.read(cx);
        let harness = match call.machine {
            None => store
                .thread_meta(&target.thread_id)
                .map(|meta| store.harness_name_of(meta)),
            Some(_) => None,
        };
        let now = crate::time::now_local(cx);
        let (text, tone) = sent_phrase(
            state,
            PhraseFacts {
                sent_at: entry.ts,
                due: target.due,
                harness: harness.as_deref(),
            },
            |secs| crate::time::format_moment(store.host_moment_here_secs(secs), now),
        )?;
        Some(Phrase {
            text: text.into(),
            tone,
        })
    }

    fn outbound(
        &self,
        turn: usize,
        entry: &TimelineEntry,
        call: &Outbound<'_>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> OutboundRow {
        let id = &entry.id;
        let key = format!("outbound-{id}");
        let expanded = self.expanded.contains(&key);
        let at = entry.ts.map(|at| format_local_time(at).into());
        let failure = call.failure.clone().map(|failure| Phrase {
            text: match call.kind {
                OutboundKind::Send => tr_s!("chat.sent.skipped", reason = failure),
                _ => tr_s!("chat.sent.failed", reason = failure),
            }
            .into(),
            tone: Some(StatusTone::Danger),
        });
        let count = call.targets.len();
        let titles = |cx: &ClientUi| -> Vec<Title> {
            call.targets
                .iter()
                .enumerate()
                .map(|(index, target)| {
                    self.target_title(format!("outbound-title-{id}-{index}"), call, target, cx)
                })
                .collect()
        };
        let received_key = received_key(&key);
        let received = event_card::Received {
            expanded: self.expanded.contains(&received_key),
            on_toggle: self.toggler(turn, received_key.clone(), cx),
            key: received_key,
            label: tr!("chat.call_text").into_owned().into(),
            text: raw_text(call).into(),
            on_copy: None,
        };
        match call.kind {
            OutboundKind::Send => {
                let states = self.states(call, cx);
                let phrase = failure.or_else(|| match count {
                    1 => self.send_phrase(call, entry, &call.targets[0], &states[0], cx),
                    _ => tallied(&states),
                });
                let (sentence, shown) = match count {
                    0..=2 => (tr_s!("chat.sent.to", title = ACTOR), titles(cx)),
                    _ => (tr_s!("chat.sent.to_many", count = count), Vec::new()),
                };
                let images = call
                    .attachments
                    .iter()
                    .filter(|path| components::bubble::is_image_path(path))
                    .count();
                let sentence = match images {
                    0 => sentence,
                    images => format!("{sentence} · {}", tr_s!("chat.sent.images", count = images)),
                };
                let targets = if count > 1 {
                    call.targets
                        .iter()
                        .zip(&states)
                        .enumerate()
                        .map(|(index, (target, state))| TargetLine {
                            title: self.target_title(
                                format!("outbound-target-title-{id}-{index}"),
                                call,
                                target,
                                cx,
                            ),
                            phrase: self.send_phrase(call, entry, target, state, cx),
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let body = call.text.filter(|_| expanded).map(|text| {
                    let state = self.keyed_markdown(format!("{key}-markdown"), text, window, cx);
                    crate::markdown::MarkdownView::new(&state)
                        .selectable(true)
                        .compact_headings(true)
                        .image_host(self.workspace_store.read(cx).image_host())
                        .widget()
                });
                let attachments = expanded
                    .then(|| self.attachment_strip(&key, &call.attachments, cx))
                    .flatten();
                OutboundRow {
                    key: id.clone(),
                    icon: IconName::Send,
                    tone: None,
                    sentence,
                    titles: shown,
                    phrase,
                    text: call
                        .text
                        .map(|text| crate::chat::model::one_line(text).into()),
                    at,
                    expanded,
                    on_toggle: Some(self.toggler(turn, key, cx)),
                    detail: Some(Expanded {
                        body,
                        attachments,
                        targets,
                        rows: Vec::new(),
                    }),
                    received: Some(received),
                }
            }
            OutboundKind::Watch => {
                let skipped: Vec<&Target> = call
                    .targets
                    .iter()
                    .filter(|target| matches!(target.outcome, Some(Outcome::NotApplied(_))))
                    .collect();
                let (sentence, phrase) = match (skipped.as_slice(), count) {
                    ([target], 1) => {
                        let Some(Outcome::NotApplied(reason)) = &target.outcome else {
                            unreachable!();
                        };
                        (
                            tr_s!("chat.not_watching", title = ACTOR),
                            Some(Phrase {
                                text: reason_text(reason).into(),
                                tone: Some(StatusTone::Danger),
                            }),
                        )
                    }
                    _ => {
                        let wakes = match count {
                            1 => "chat.watch_wakes",
                            _ => "chat.watch_wakes_many",
                        };
                        (
                            match count {
                                0..=2 => tr_s!("chat.watching", title = ACTOR),
                                _ => tr_s!("chat.watching_many", count = count),
                            },
                            Some(Phrase {
                                text: tr_s!(wakes, events = watch_events(&call.events)).into(),
                                tone: None,
                            }),
                        )
                    }
                };
                OutboundRow {
                    key: id.clone(),
                    icon: IconName::Bell,
                    tone: None,
                    sentence,
                    titles: if count <= 2 { titles(cx) } else { Vec::new() },
                    phrase: failure.or(phrase),
                    text: None,
                    at,
                    expanded,
                    on_toggle: Some(self.toggler(turn, key, cx)),
                    detail: Some(Expanded {
                        body: None,
                        attachments: None,
                        targets: Vec::new(),
                        rows: Vec::new(),
                    }),
                    received: Some(received),
                }
            }
            OutboundKind::Interrupt | OutboundKind::Cancel => {
                let interrupt = call.kind == OutboundKind::Interrupt;
                let took = |target: &Target| match &target.outcome {
                    Some(Outcome::Applied(Some(reason))) if interrupt => {
                        reason != "nothing was running" && !still_preparing(reason)
                    }
                    Some(Outcome::Applied(_)) => true,
                    Some(Outcome::NotApplied(_)) | None => false,
                };
                let first = call.targets.first().map(|target| &target.outcome);
                let mixed = call
                    .targets
                    .iter()
                    .any(|target| Some(&target.outcome) != first);
                let reached: Vec<bool> = call.targets.iter().map(took).collect();
                let lead = match mixed {
                    true => call.targets.iter().find(|target| took(target)),
                    false => call.targets.first(),
                };
                let outcome = lead.and_then(|target| target.outcome.clone());
                let (sentence, phrase, tone) = match (interrupt, &outcome) {
                    (_, None) if mixed => (
                        if interrupt {
                            tr_s!("chat.not_interrupted_because", title = ACTOR)
                        } else {
                            tr_s!("chat.not_cancelled", title = ACTOR)
                        },
                        None,
                        None,
                    ),
                    (true, Some(Outcome::Applied(Some(reason)))) if reason == "interrupted" => (
                        tr_s!("chat.interrupted_other", title = ACTOR),
                        None,
                        Some(StatusTone::Warning),
                    ),
                    (true, Some(Outcome::Applied(Some(reason))))
                        if reason == "nothing was running" =>
                    {
                        (tr_s!("chat.not_interrupted", title = ACTOR), None, None)
                    }
                    (true, Some(Outcome::Applied(Some(reason)))) if still_preparing(reason) => (
                        tr_s!("chat.not_interrupted_because", title = ACTOR),
                        Some(Phrase {
                            text: reason_text(reason).into(),
                            tone: None,
                        }),
                        None,
                    ),
                    (true, Some(Outcome::Applied(reason))) => (
                        tr_s!("chat.interrupted_other", title = ACTOR),
                        reason.as_deref().map(|reason| Phrase {
                            text: reason_text(reason).into(),
                            tone: None,
                        }),
                        Some(StatusTone::Warning),
                    ),
                    (false, Some(Outcome::Applied(_))) => (
                        tr_s!("chat.cancelled_other", title = ACTOR),
                        None,
                        Some(StatusTone::Warning),
                    ),
                    (_, Some(Outcome::NotApplied(reason))) => (
                        if interrupt {
                            tr_s!("chat.not_interrupted_because", title = ACTOR)
                        } else {
                            tr_s!("chat.not_cancelled", title = ACTOR)
                        },
                        Some(Phrase {
                            text: reason_text(reason).into(),
                            tone: None,
                        }),
                        None,
                    ),
                    (_, None) => (
                        if interrupt {
                            tr_s!("chat.interrupting_other", title = ACTOR)
                        } else {
                            tr_s!("chat.cancelling_other", title = ACTOR)
                        },
                        None,
                        None,
                    ),
                };
                let mut titles = titles(cx);
                let mut phrase = phrase;
                if mixed && reached.contains(&true) {
                    let mut reached = reached.iter();
                    titles.retain(|_| reached.next().is_some_and(|reached| *reached));
                    let rest = count - titles.len();
                    phrase = Some(Phrase {
                        text: crate::i18n::counted(
                            if interrupt {
                                "chat.others_not_interrupted_one"
                            } else {
                                "chat.others_not_cancelled_one"
                            },
                            if interrupt {
                                "chat.others_not_interrupted"
                            } else {
                                "chat.others_not_cancelled"
                            },
                            rest,
                        )
                        .into(),
                        tone: None,
                    });
                }
                let (sentence, titles) = if titles.len() > 2 {
                    (
                        sentence.replace(ACTOR, &tr_s!("chat.sent.threads", count = titles.len())),
                        Vec::new(),
                    )
                } else {
                    (sentence, titles)
                };
                OutboundRow {
                    key: id.clone(),
                    icon: if interrupt {
                        IconName::Square
                    } else {
                        IconName::Ban
                    },
                    tone,
                    sentence,
                    titles,
                    phrase: failure.or(phrase),
                    text: None,
                    at,
                    expanded,
                    on_toggle: Some(self.toggler(turn, key, cx)),
                    detail: Some(Expanded {
                        body: None,
                        attachments: None,
                        targets: Vec::new(),
                        rows: Vec::new(),
                    }),
                    received: Some(received),
                }
            }
        }
    }
}
