use super::*;
use crate::chat::CopyWholeOutput;
use crate::chat::components::notices::{
    self, ACTOR, Activity, Actor, Capsule, Expandable, MessageTag, RelayLine,
};
use crate::chat::model::{
    cache_line, dual_role_name, format_local_time, hand_over_key, message_tags,
    standing_rewind_failure,
};
use crate::chat::tools::{ElidedOutput, Whole, elided_control, terminal::typed_lines};
use crate::material::{StatusTone, event_card::Received};
use crate::provider_card::{profile_glyph, provider_glyph};
use crate::store::{Arrival, WorkspaceStore};
use agent::{DualRelay, DualRole, ProviderKind};
use gpui::ClickEvent;
use tcode_core::control::action;

const UNREADABLE_KEY: &str = "unreadable-records";

pub(super) fn provider_at(
    entries: &[std::sync::Arc<TimelineEntry>],
    at: usize,
) -> Option<ProviderKind> {
    let relay = |entry: &TimelineEntry| match &entry.content {
        EntryContent::ProviderRelay {
            from_provider,
            to_provider,
            ..
        } => Some((*from_provider, *to_provider)),
        _ => None,
    };
    entries[..at]
        .iter()
        .rev()
        .find_map(|entry| relay(entry).map(|(_, to)| to))
        .or_else(|| {
            entries[at..]
                .iter()
                .find_map(|entry| relay(entry).map(|(from, _)| from))
        })
}

fn seat_name(
    store: &WorkspaceStore,
    provider: ProviderKind,
    profile_id: Option<&str>,
    model: Option<&str>,
) -> String {
    let Some(model) = model else {
        return provider.display_name().to_owned();
    };
    store
        .profile_model_name(provider, profile_id, model)
        .unwrap_or_else(|| model.to_owned())
}

fn did(key: &str, actor: &str, label: &str) -> String {
    match key {
        action::INTERRUPT => tr_s!("control.did.interrupt", actor = actor),
        action::CANCEL => tr_s!("control.did.cancel", actor = actor),
        action::REWIND => tr_s!("control.did.rewind", actor = actor),
        action::RETRY => tr_s!("control.did.retry", actor = actor),
        action::COMPACT => tr_s!("control.did.compact", actor = actor),
        action::SET_MODEL => tr_s!("control.did.set_model", actor = actor),
        action::SET_OPTION => tr_s!("control.did.set_option", actor = actor),
        action::FORK => tr_s!("control.did.fork", actor = actor),
        action::RESPOND_APPROVAL => tr_s!("control.did.respond_approval", actor = actor),
        action::RESPOND_INPUT => tr_s!("control.did.respond_input", actor = actor),
        action::STEER_QUEUED => tr_s!("control.did.steer_queued", actor = actor),
        action::DROP_QUEUED => tr_s!("control.did.drop_queued", actor = actor),
        _ => tr_s!("control.did.generic", actor = actor, label = label),
    }
}

fn icon_of(key: &str) -> (IconName, Option<StatusTone>) {
    match key {
        action::INTERRUPT => (IconName::Square, Some(StatusTone::Warning)),
        action::CANCEL => (IconName::Ban, Some(StatusTone::Warning)),
        action::REWIND => (IconName::RotateCcw, Some(StatusTone::Warning)),
        action::RETRY => (IconName::RefreshCw, None),
        action::FORK => (IconName::GitBranch, None),
        action::SET_MODEL | action::SET_OPTION => (IconName::Settings2, None),
        action::RESPOND_APPROVAL | action::RESPOND_INPUT => (IconName::MessageSquare, None),
        action::STEER_QUEUED | action::DROP_QUEUED => (IconName::Inbox, None),
        _ => (IconName::Bot, None),
    }
}

fn detail_shown(key: &str) -> bool {
    !matches!(
        key,
        action::RESPOND_INPUT
            | action::RESPOND_APPROVAL
            | action::STEER_QUEUED
            | action::DROP_QUEUED
            | action::RETRY
            | action::REWIND
            | action::TERMINAL_INPUT
            | action::TERMINAL_CLOSE
            | action::START_THREAD
    )
}

fn delivers(key: &str) -> bool {
    matches!(
        key,
        action::SEND_QUEUED | action::SEND_STEERED | action::SEND_SCHEDULED | action::START_THREAD
    )
}

pub(in crate::chat) fn told_by_a_call(key: &str) -> bool {
    delivers(key)
        || matches!(
            key,
            action::INTERRUPT | action::CANCEL | action::NOTIFY_WHEN
        )
}

impl TimelineView {
    fn turn_entries<R>(
        &self,
        turn: usize,
        read: impl FnOnce(&[Arc<TimelineEntry>]) -> R,
        cx: &App,
    ) -> Option<R> {
        self.workspace_store.read(cx).with_timeline_for(
            self.session_id.as_deref(),
            |timeline| {
                let entries = &timeline.entries;
                let start = entries.partition_point(|entry| entry.turn < turn);
                let len = entries[start..].partition_point(|entry| entry.turn == turn);
                read(&entries[start..start + len])
            },
            cx,
        )
    }

    pub(super) fn message_tags_of(&self, turn: usize, entry_id: &str, cx: &App) -> Vec<MessageTag> {
        self.turn_entries(
            turn,
            |entries| {
                entries
                    .iter()
                    .position(|entry| entry.id == entry_id)
                    .map(|at| message_tags(&entries[at..]))
                    .unwrap_or_default()
            },
            cx,
        )
        .unwrap_or_default()
    }

    pub(super) fn rewind_failure_label(
        &self,
        checkpoint_id: &str,
        undo: bool,
        cx: &App,
    ) -> Option<String> {
        let store = self.workspace_store.read(cx);
        let harness = store.harness_name_for(self.session_id.as_deref(), cx);
        store
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let (mode, failure) =
                        standing_rewind_failure(&timeline.entries, checkpoint_id, undo)?;
                    let reason = components::dividers::rewind_reason(failure, &harness);
                    Some(
                        match mode {
                            Some(_) => tr!("rewind.failed", reason = reason),
                            None => tr!("rewind.undo_failed", reason = reason),
                        }
                        .into_owned(),
                    )
                },
                cx,
            )
            .flatten()
    }

    fn actor_of(&self, control: &agent::ControlAction, cx: &App) -> Actor {
        let named = self.named_thread(
            &control.actor_thread_id,
            control.actor_machine.as_deref(),
            Some(&control.actor_title),
            cx,
        );
        Actor {
            title: named.title,
            machine: named.machine,
            on_open: named.on_open.map(|on_open| {
                Box::new(
                    move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                        on_open(event, window, cx)
                    },
                ) as components::changed_files::ClickHandler
            }),
        }
    }

    fn told_in_turn(&self, turn: usize, cx: &App) -> bool {
        self.turn_entries(
            turn,
            |entries| {
                entries.iter().any(|entry| {
                    crate::chat::tools::threads::outbound(entry).is_some()
                        || crate::chat::tools::threads::start(entry).is_some()
                })
            },
            cx,
        )
        .unwrap_or(false)
    }

    pub(super) fn compose_control_actions(
        &self,
        turn: usize,
        run: &[&TimelineEntry],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let [entry] = run
            && let EntryContent::ControlAction(control) = &entry.content
            && let Some(terminal) = control.terminal
        {
            return Some(self.terminal_record_line(turn, entry, control, terminal, cx));
        }
        let own = self.session_id.as_deref();
        let mut lines = Vec::new();
        let mut shown: Vec<(&TimelineEntry, &agent::ControlAction)> = Vec::new();
        let mut told = None;
        for entry in run {
            let EntryContent::ControlAction(control) = &entry.content else {
                continue;
            };
            let itself =
                control.actor_machine.is_none() && own == Some(control.actor_thread_id.as_str());
            if itself && told_by_a_call(&control.action) {
                if *told.get_or_insert_with(|| self.told_in_turn(turn, cx)) {
                    continue;
                }
                shown.push((entry, control));
                continue;
            }
            if !itself && delivers(&control.action) {
                let lost = control.message_id.as_deref().is_some_and(|message_id| {
                    self.workspace_store
                        .read(cx)
                        .message_arrival_for(own, message_id, cx)
                        == Some(Arrival::Lost)
                });
                if lost {
                    lines.push(self.lost_line(entry, control, cx));
                }
                continue;
            }
            shown.push((entry, control));
        }
        if let Some(line) = self.actions_line(&shown, cx) {
            lines.push(line);
        }
        match lines.len() {
            0 => None,
            1 => lines.pop(),
            _ => Some(v_flex().w_full().gap_2().children(lines).into_any_element()),
        }
    }

    fn terminal_record_line(
        &self,
        turn: usize,
        entry: &TimelineEntry,
        control: &agent::ControlAction,
        terminal: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = control.text.as_deref();
        let closed = control.action == action::TERMINAL_CLOSE;
        let received = text
            .filter(|text| {
                !closed
                    && (control.cut.is_some()
                        || text.trim_end_matches(['\r', '\n']).contains(['\r', '\n']))
            })
            .map(|text| {
                let label = match control.cut {
                    Some(bytes) => format!(
                        "{} · {}",
                        tr!("chat.terminal.typed_text"),
                        tr!("chat.terminal.cut", count = bytes)
                    ),
                    None => tr_s!("chat.terminal.typed_text"),
                };
                self.received(turn, &entry.id, label, &typed_lines(text), cx)
            });
        notices::activity_line(
            Activity {
                key: entry.id.clone(),
                icon: IconName::SquareTerminal,
                tone: None,
                actor: None,
                sentence: crate::control::action_label(&control.action),
                detail: text.map(|text| {
                    if closed {
                        text.to_owned()
                    } else {
                        tcode_core::control::typed(text)
                    }
                }),
                at: entry.ts.map(|at| format_local_time(at).into()),
                open: self.terminal_link(terminal, None, cx),
                received,
            },
            &self.motion,
        )
    }

    fn lost_line(
        &self,
        entry: &TimelineEntry,
        control: &agent::ControlAction,
        cx: &App,
    ) -> AnyElement {
        let store = self.workspace_store.read(cx);
        let sentence = match control.due {
            Some(due) => tr_s!(
                "chat.undelivered_lost_scheduled",
                actor = ACTOR,
                time = crate::time::format_moment(
                    store.host_moment_here_secs(due),
                    crate::time::now_local(cx)
                )
            ),
            None => tr_s!(
                "chat.undelivered_lost",
                actor = ACTOR,
                time = entry.ts.map(format_local_time).unwrap_or_default()
            ),
        };
        notices::activity_line(
            Activity {
                key: format!("lost-{}", entry.id),
                icon: IconName::TriangleAlert,
                tone: Some(StatusTone::Warning),
                actor: Some(self.actor_of(control, cx)),
                sentence,
                detail: None,
                at: None,
                open: None,
                received: None,
            },
            &self.motion,
        )
    }

    fn actions_line(
        &self,
        shown: &[(&TimelineEntry, &agent::ControlAction)],
        cx: &App,
    ) -> Option<AnyElement> {
        let (first, _) = shown.first()?;
        let (last, latest) = shown.last()?;
        let own = self.session_id.as_deref();
        let itself = latest.actor_machine.is_none() && own == Some(latest.actor_thread_id.as_str());
        let mut counted: Vec<(&str, String, usize)> = Vec::new();
        let mut details = Vec::new();
        for (_, control) in shown {
            let label = crate::control::action_label(&control.action);
            if let Some(detail) = control
                .detail
                .as_deref()
                .filter(|detail| !detail.trim().is_empty())
                .filter(|_| detail_shown(&control.action))
            {
                let detail = match control.action.as_str() {
                    action::SET_MODEL => self.model_name(detail, cx),
                    _ => detail.to_owned(),
                };
                details.push(detail);
            }
            match counted
                .iter_mut()
                .find(|(key, _, _)| *key == control.action)
            {
                Some((_, _, count)) => *count += 1,
                None => counted.push((&control.action, label, 1)),
            }
        }
        let (icon, tone) = icon_of(&latest.action);
        let sentence = match (itself, counted.as_slice()) {
            (true, _) => crate::i18n::join_list(counted.iter().map(|(_, label, count)| {
                if *count > 1 {
                    tr_s!("chat.control_action_times", action = label, count = count)
                } else {
                    label.clone()
                }
            })),
            (false, [(key, label, 1)]) => did(key, ACTOR, label),
            (false, _) => tr_s!(
                "control.did.several",
                actor = ACTOR,
                actions = crate::i18n::join_list(counted.iter().map(|(_, label, count)| {
                    if *count > 1 {
                        tr_s!("chat.control_action_times", action = label, count = count)
                    } else {
                        label.clone()
                    }
                }))
            ),
        };
        Some(notices::activity_line(
            Activity {
                key: first.id.clone(),
                icon,
                tone,
                actor: (!itself).then(|| self.actor_of(latest, cx)),
                sentence,
                detail: Some(crate::i18n::join_list(details)).filter(|detail| !detail.is_empty()),
                at: last.ts.map(|at| format_local_time(at).into()),
                open: None,
                received: None,
            },
            &self.motion,
        ))
    }

    pub(super) fn compose_unreadable_banner(
        &self,
        turn: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lines = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .filter_map(|entry| match &entry.content {
                            EntryContent::Unreadable { line } => Some(line.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                },
                cx,
            )
            .unwrap_or_default();
        if lines.is_empty() {
            return None;
        }
        Some(notices::expandable_alert(
            Expandable {
                key: UNREADABLE_KEY,
                label: if lines.len() == 1 {
                    tr!("chat.unreadable_record_one")
                } else {
                    tr!("chat.unreadable_records", count = lines.len())
                }
                .into_owned(),
                texts: lines,
                expanded: self.expanded.contains(UNREADABLE_KEY),
            },
            cx.listener(move |this, _, _, cx| this.toggle_expanded(turn, UNREADABLE_KEY, cx)),
            &self.motion,
        ))
    }

    pub(super) fn compose_said(
        &self,
        turn: usize,
        said: notices::Said<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = said.key.to_owned();
        let expanded = self.expanded.contains(&key);
        notices::said_line(
            notices::Said { expanded, ..said },
            cx.listener(move |this, _, _, cx| this.toggle_expanded(turn, &key, cx)),
            &self.motion,
        )
    }

    pub(super) fn compose_model_change(
        &self,
        entry: &TimelineEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let EntryContent::ModelChanged { from, to, reason } = &entry.content else {
            unreachable!();
        };
        let store = self.workspace_store.read(cx);
        let session_id = self.session_id.as_deref();
        let meta = session_id.and_then(|id| store.thread_meta(id));
        let (provider, latest) = store
            .with_timeline_for(
                session_id,
                |timeline| {
                    let at = timeline
                        .entries
                        .iter()
                        .rposition(|other| other.id == entry.id)?;
                    let latest = !timeline.entries[at + 1..].iter().any(|later| {
                        matches!(
                            later.content,
                            EntryContent::ModelChanged { .. } | EntryContent::ProviderRelay { .. }
                        )
                    });
                    Some((provider_at(&timeline.entries, at), latest))
                },
                cx,
            )
            .flatten()
            .unwrap_or((None, false));
        let (glyph, harness) = match provider {
            Some(provider) => (
                Some(provider_glyph(provider)),
                provider.display_name().to_owned(),
            ),
            None => (
                meta.map(|meta| profile_glyph(store, meta.provider, meta.profile_id.as_deref())),
                store.harness_name_for(session_id, cx),
            ),
        };
        let name = |model: &str| {
            provider
                .and_then(|provider| store.profile_model_name(provider, None, model))
                .unwrap_or_else(|| self.model_name(model, cx))
        };
        let capsule = |model: &str| Capsule {
            glyph: glyph.clone(),
            label: name(model),
            role: None,
            back: None,
        };
        let rerouted = reason
            .as_deref()
            .filter(|reason| !reason.is_empty())
            .map(|reason| {
                tr_s!(
                    "chat.model_rerouted",
                    harness = harness.as_str(),
                    reason = reason
                )
            });
        let back = from
            .clone()
            .filter(|_| rerouted.is_some() && !self.workspace_store.read(cx).view_only())
            .zip(meta.filter(|meta| latest && meta.dual.is_none()))
            .filter(|(from, meta)| meta.model.as_deref() != Some(from.as_str()))
            .zip(self.session_id.clone())
            .map(|((from, meta), session_id)| {
                let label = tr_s!("chat.model_switch_back", model = name(&from));
                let (provider, profile_id, acp_agent_id) = (
                    meta.provider,
                    meta.profile_id.clone(),
                    meta.acp_agent_id.clone(),
                );
                let store = self.workspace_store.clone();
                let on_click: components::changed_files::ClickHandler =
                    Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let (session_id, from) = (session_id.clone(), from.clone());
                        store.update(cx, |store, _| match acp_agent_id.clone() {
                            Some(agent) => {
                                store.set_active_acp_agent_for(session_id, agent, Some(from))
                            }
                            None => store.set_active_model_for(
                                session_id,
                                provider,
                                Some(from),
                                profile_id.clone(),
                            ),
                        });
                    });
                (label, on_click)
            });
        notices::model_change(
            &entry.id,
            notices::ModelChange {
                from: from.as_deref().map(|from| Capsule {
                    back,
                    ..capsule(from)
                }),
                to: capsule(to),
                rerouted,
            },
            cx,
        )
    }

    pub(super) fn dual_worker(&self, cx: &App) -> Option<components::indicator::Worker> {
        let store = self.workspace_store.read(cx);
        let dual = store
            .session_status_for(self.session_id.as_deref(), cx)?
            .dual
            .as_ref()?;
        let seat = crate::store::dual_seat(dual, dual.role);
        let profile_id = seat.profile_id.as_deref();
        let model = seat_name(store, seat.provider, profile_id, seat.model.as_deref());
        Some(components::indicator::Worker {
            glyph: provider_glyph(seat.provider),
            label: format!("{} · {model}", dual_role_name(dual.role)),
        })
    }

    pub(super) fn compose_relay(
        &mut self,
        (turn, cwd): (usize, &Path),
        entry: &TimelineEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let EntryContent::ProviderRelay {
            from_provider,
            to_provider,
            prompt,
            moved_from,
            dual,
            ..
        } = &entry.content
        else {
            unreachable!();
        };
        let (from, to) = (*from_provider, *to_provider);
        let quiet = |text| RelayLine {
            text,
            warning: false,
        };
        let moved = moved_from.as_ref().map(|dir| {
            quiet(tr_s!(
                "chat.moved",
                from = dir.to_string_lossy(),
                to = to.display_name()
            ))
        });
        if let Some(dual) = dual {
            return self.compose_hand_over((turn, cwd), entry, dual, moved, window, cx);
        }
        let capsule = |provider: ProviderKind| Capsule {
            glyph: Some(provider_glyph(provider)),
            label: provider.display_name().to_owned(),
            role: None,
            back: None,
        };
        let line = moved.or_else(|| {
            (from == to).then(|| quiet(tr_s!("chat.handed_over", to = to.display_name())))
        });
        let key = format!("relay-handoff-{}", entry.id);
        let received = prompt
            .as_deref()
            .map(|prompt| self.received(turn, &key, tr_s!("chat.relay_content"), prompt, cx));
        notices::relay_handoff(
            &entry.id,
            notices::Relay {
                from: Some(capsule(from)),
                to: capsule(to),
                lines: line.into_iter().collect(),
                brief: None,
                received,
                rest: None,
            },
            &self.motion,
        )
    }

    fn compose_hand_over(
        &mut self,
        (turn, cwd): (usize, &Path),
        entry: &TimelineEntry,
        dual: &DualRelay,
        moved: Option<RelayLine>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let EntryContent::ProviderRelay {
            from_provider,
            from_model,
            to_provider,
            to_model,
            prompt,
            first_request,
            ..
        } = &entry.content
        else {
            unreachable!();
        };
        let store = self.workspace_store.read(cx);
        let capsule = |provider: ProviderKind, model: Option<&str>, role: DualRole| Capsule {
            glyph: Some(provider_glyph(provider)),
            label: seat_name(store, provider, None, model),
            role: Some(dual_role_name(role)),
            back: None,
        };
        let from = (dual.from != dual.to)
            .then(|| capsule(*from_provider, from_model.as_deref(), dual.from));
        let to = capsule(*to_provider, to_model.as_deref(), dual.to);
        let key = hand_over_key(&entry.id);
        let brief = dual
            .note
            .as_deref()
            .map(|note| self.hand_over_brief((turn, &key, cwd), note, window, cx));
        let elided = self.elided_output(&entry.id, turn, cx);
        let received = prompt.as_deref().map(|prompt| {
            let received = self.received(turn, &key, tr_s!("chat.relay_content"), prompt, cx);
            match &elided {
                None => received,
                Some(ElidedOutput::Loaded(whole)) => Received {
                    text: whole.clone(),
                    ..received
                },
                Some(_) => {
                    let copy = CopyWholeOutput {
                        item_id: entry.id.clone(),
                        turn,
                    };
                    Received {
                        on_copy: Some(std::rc::Rc::new(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.on_copy_whole_output(&copy, window, cx)
                            },
                        ))),
                        ..received
                    }
                }
            }
        });
        let rest =
            elided.and_then(|elided| elided_control(elided, Whole::Text, &entry.id, &self.motion));
        notices::relay_handoff(
            &entry.id,
            notices::Relay {
                from,
                to,
                lines: moved
                    .into_iter()
                    .chain(first_request.map(|first| {
                        let line = cache_line(dual, first);
                        RelayLine {
                            text: line.text,
                            warning: line.missed,
                        }
                    }))
                    .collect(),
                brief,
                received,
                rest,
            },
            &self.motion,
        )
    }
}
