use agent::ForkPoint;
use tcode_core::dual::Seat;
use tcode_core::project::ForkOrigin;
use tcode_core::session::{EntryContent, ForkEdge, Timeline, TimelineEntry};
use tcode_protocol::{ForkAt, ForkStatus};
use tcode_services::store::CloneBound;

use super::dual::seat_in;
use super::sessions::fork_refusal;
use super::*;

pub(super) struct ForkPlan {
    point: ForkPoint,
    bound: Option<CloneBound>,
    branch: Option<String>,
    seat: Option<Seat>,
}

impl AppState {
    pub(super) fn fork_status(&self, active: &ActiveSession) -> Option<ForkStatus> {
        if Self::conversation_read_only(&active.meta) {
            return None;
        }
        let own = active.meta.provider.caps().fork_at
            && (active.meta.resume_cursor.is_some() || active.meta.handoff_due)
            && !matches!(active.meta.pending_fork, Some(ForkPoint::Branch { .. }));
        let own = own || active.meta.dual.is_some();
        (own || active.timeline.has_relays()).then(|| ForkStatus {
            blocked: self.rewind_requests.contains_key(&active.meta.id),
            left_only: !own,
        })
    }

    pub(super) fn fork_plan(&self, active: &ActiveSession, at: &ForkAt) -> Option<ForkPlan> {
        let status = self.fork_status(active)?;
        if status.blocked {
            return None;
        }
        let timeline = &active.timeline;
        if timeline.turns.get(at.turn)?.provider_checkpoint_id != at.checkpoint_id {
            return None;
        }
        let left = timeline.left_session(at.turn);
        if left.is_none() && status.left_only {
            return None;
        }
        let edge = timeline.fork_edge(at.turn)?;
        let later: Vec<_> = timeline
            .hand_overs()
            .filter(|(opened, _)| {
                *opened > at.turn && left.is_none_or(|left| *opened < left.relay_turn)
            })
            .collect();
        let seats = active.meta.dual.as_ref().filter(|_| left.is_none());
        let seat = match (left, seats) {
            (Some(left), _) if later.is_empty() => left.session.map(|session| Seat {
                provider: left.provider,
                profile_id: session.profile.clone(),
                acp_agent_id: session.acp_agent.clone(),
                model: left.model.map(str::to_owned),
                option_selections: session.options.clone(),
                resume_cursor: Some(session.resume.clone()),
                scheduled_wakes: Vec::new(),
                pending_fork: None,
                session_transfer_from: None,
                handoff_due: false,
            }),
            (None, None) if later.is_empty() => None,
            (_, Some(dual)) => {
                let owner = timeline.dual_role_at(&dual.id, at.turn);
                let mut seat = active.seat(owner);
                let replaced = |(_, relay): &(usize, &agent::DualRelay)| {
                    relay.pair != dual.id || (relay.whole && relay.to == owner)
                };
                if seat.handoff_due || !seat.provider.caps().fork_at || later.iter().any(replaced) {
                    seat.resume_cursor = None;
                }
                Some(seat)
            }
            (_, None) => Some(Seat {
                resume_cursor: None,
                ..active.seat(agent::DualRole::Lead)
            }),
        };
        let (point, bound) = match edge {
            ForkEdge::BeforePrompt {
                turn,
                checkpoint_id,
            } => {
                let opens_with_divider = timeline
                    .entries
                    .iter()
                    .find(|entry| entry.turn == turn)
                    .is_some_and(|entry| matches!(entry.content, EntryContent::Rewound(_)));
                let bound = if opens_with_divider {
                    CloneBound::ThroughTurnOpening(turn)
                } else {
                    CloneBound::BeforeTurn(turn)
                };
                let point = match seats.zip(later.first()) {
                    Some((dual, (opened, _))) if *opened == turn => {
                        let owner = timeline.dual_role_at(&dual.id, at.turn);
                        let back = seat
                            .as_ref()
                            .filter(|seat| seat.resume_cursor.is_some())
                            .and_then(|_| later.iter().find(|(_, relay)| relay.to == owner));
                        match back {
                            Some((back, _)) => ForkPoint::Before {
                                checkpoint_id: timeline.turns[*back]
                                    .provider_checkpoint_id
                                    .clone()?,
                            },
                            None => ForkPoint::Tail,
                        }
                    }
                    _ => ForkPoint::Before { checkpoint_id },
                };
                (point, Some(bound))
            }
            ForkEdge::LeftEnd { turn } => (ForkPoint::Tail, Some(CloneBound::BeforeTurn(turn))),
            ForkEdge::End if active.turn_in_flight => return None,
            ForkEdge::End => {
                let begun = seat
                    .as_ref()
                    .map_or(&active.meta.pending_fork, |seat| &seat.pending_fork);
                (begun.clone().unwrap_or(ForkPoint::Tail), None)
            }
        };
        Some(ForkPlan {
            point,
            bound,
            branch: None,
            seat,
        })
    }

    pub fn fork_thread(&mut self, id: &str, cx: &mut HostCx) -> Result<String, &'static str> {
        let resident = self.resident(id);
        let source = resident
            .map(|session| &session.meta)
            .or_else(|| self.sessions.iter().find(|meta| meta.id == id))
            .ok_or("This thread is no longer available.")?;
        if let Some(error) = fork_refusal(Self::session_fork_availability(source, resident)) {
            return Err(error);
        }
        let source = source.clone();
        let knows_it_all = source.dual.as_ref().is_none_or(|dual| {
            resident
                .is_some_and(|active| active.timeline.missed_from(&dual.id, dual.role).is_none())
        });
        let seat = (!knows_it_all).then(|| Seat {
            resume_cursor: None,
            ..seat_in(&source, agent::DualRole::Lead)
        });
        let point = source.pending_fork.clone().unwrap_or(ForkPoint::Tail);
        Ok(self.make_fork(
            &source,
            ForkPlan {
                point,
                bound: None,
                branch: None,
                seat,
            },
            cx,
        ))
    }

    pub fn fork_thread_at(&mut self, id: &str, at: &ForkAt, cx: &mut HostCx) -> Option<String> {
        let active = self.resident(id)?;
        let plan = self.fork_plan(active, at)?;
        let source = active.meta.clone();
        Some(self.make_fork(&source, plan, cx))
    }

    pub(super) fn rewound_branch(
        active: &ActiveSession,
        turn: usize,
        checkpoint_id: &str,
    ) -> Option<String> {
        active
            .timeline
            .entries
            .iter()
            .filter(|entry| entry.turn == turn)
            .find_map(|entry| match &entry.content {
                EntryContent::Rewound(rewound)
                    if rewound.checkpoint_id == checkpoint_id && rewound.undo_token.is_none() =>
                {
                    rewound.branch.clone()
                }
                _ => None,
            })
    }

    pub fn open_rewound_branch(
        &mut self,
        id: &str,
        turn: usize,
        checkpoint_id: &str,
        cx: &mut HostCx,
    ) -> Option<String> {
        let active = self.resident(id)?;
        let token = Self::rewound_branch(active, turn, checkpoint_id)?;
        let source = active.meta.clone();
        let seat = source
            .dual
            .as_ref()
            .map(|dual| active.seat(rewound_role(&active.timeline, &dual.id, turn, &token)));
        let taken = self
            .sessions
            .iter()
            .find(|meta| {
                meta.fork_origin
                    .as_ref()
                    .is_some_and(|origin| origin.branch.as_ref() == Some(&token))
            })
            .map(|meta| meta.id.clone());
        if let Some(thread) = taken {
            return Some(thread);
        }
        Some(self.make_fork(
            &source,
            ForkPlan {
                point: ForkPoint::Branch {
                    token: token.clone(),
                },
                bound: Some(CloneBound::BeforeTurn(turn)),
                branch: Some(token),
                seat,
            },
            cx,
        ))
    }

    pub(super) fn release_left_branch(&mut self, id: &str, cx: &mut HostCx) {
        let Some(session) = self.resident(id) else {
            return;
        };
        let Some(branch) = session
            .meta
            .fork_origin
            .as_ref()
            .and_then(|origin| origin.branch.as_ref())
        else {
            return;
        };
        let left = session.timeline.entries.iter().any(|entry| {
            matches!(&entry.content, EntryContent::Rewound(rewound)
                if rewound.undo_token.is_none() && rewound.branch.as_ref() == Some(branch))
        });
        if !left {
            return;
        }
        self.mutate_resident_meta(id, false, cx, |meta| {
            if let Some(origin) = &mut meta.fork_origin {
                origin.branch = None;
            }
        });
    }

    fn make_fork(&mut self, source: &SessionMeta, plan: ForkPlan, cx: &mut HostCx) -> String {
        let mut fork = SessionMeta::new(source.provider, source.cwd.clone(), source.model.clone());
        fork.title = format!("{} (fork)", source.title);
        fork.title_origin = source.title_origin;
        fork.option_selections = source.option_selections.clone();
        fork.project_id = source.project_id.clone();
        fork.acp_agent_id = source.acp_agent_id.clone();
        fork.profile_id = source.profile_id.clone();
        fork.resume_cursor = source.resume_cursor.clone();
        fork.session_transfer_from = source.session_transfer_from.clone();
        fork.pending_relay = source.pending_relay.clone();
        fork.turn_reach = cx.reach.clone();
        if let Some(seat) = plan.seat {
            fork.provider = seat.provider;
            fork.model = seat.model;
            fork.option_selections = seat.option_selections;
            fork.acp_agent_id = seat.acp_agent_id;
            fork.profile_id = seat.profile_id;
            fork.resume_cursor = seat.resume_cursor;
            fork.session_transfer_from = seat.session_transfer_from;
            fork.pending_relay = None;
        }
        if fork.provider.caps().relayed_history || fork.resume_cursor.is_none() {
            fork.resume_cursor = None;
            fork.session_transfer_from = None;
            fork.handoff_due = true;
        } else {
            fork.pending_fork = Some(plan.point);
        }
        let new_session = plan.branch.is_none();
        fork.fork_origin = Some(ForkOrigin {
            thread_id: source.id.clone(),
            title: source.title.clone(),
            branch: plan.branch,
        });

        let fork_id = fork.id.clone();
        self.upsert_session_in_memory(fork.clone());
        let (completion, completed) = smol::channel::bounded(1);
        self.enqueue_store_write(
            StoreWrite::Fork {
                src: source.id.clone(),
                bound: plan.bound,
                meta: Box::new(fork.clone()),
                completion,
            },
            cx,
        );
        self.queue_activity_load(&fork_id, cx);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let result =
                crate::host::await_barrier(completed, "session store writer stopped").await;
            host_cx.enqueue(move |state, cx| match result {
                Ok(()) => {
                    let closing = if new_session {
                        AgentEvent::CheckpointsCleared
                    } else {
                        AgentEvent::RewindUndoClosed
                    };
                    state.record_event(&fork.id, &closing, cx);
                    state.select_session(&fork.id, cx);
                    state.reply_to_subscription(
                        None,
                        tcode_protocol::Subscription::new(Topic::SessionEvents {
                            session_id: fork.id.clone(),
                        }),
                        Some(tcode_protocol::MAX_LINE_BYTES),
                        cx,
                    );
                }
                Err(error) => {
                    state.report_error(RuntimeError::PersistSession { error }, cx);
                }
            });
        });
        fork_id
    }
}

#[cfg(test)]
#[path = "fork_tests.rs"]
mod tests;

fn rewound_role(timeline: &Timeline, pair: &str, turn: usize, branch: &str) -> agent::DualRole {
    let role = |entry: &Arc<TimelineEntry>| match &entry.content {
        EntryContent::ProviderRelay {
            dual: Some(dual), ..
        } if dual.pair == pair => Some(dual.to),
        _ => None,
    };
    timeline
        .entries
        .iter()
        .enumerate()
        .find_map(|(at, entry)| match &entry.content {
            EntryContent::Rewound(rewound) if rewound.branch.as_deref() == Some(branch) => {
                Some((at, rewound))
            }
            _ => None,
        })
        .and_then(|(at, rewound)| {
            let opening = rewound.removed.iter().filter(|entry| entry.turn == turn);
            opening
                .chain(timeline.entries[..at].iter().rev())
                .find_map(role)
        })
        .unwrap_or_default()
}
