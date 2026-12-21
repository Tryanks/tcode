use super::*;

const AUTO_ACTIVITY_MIN_VISIBILITY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoActivityExpansion {
    Manual {
        expanded: bool,
    },
    Expanded {
        visible_since: Instant,
    },
    CollapsePending {
        generation: u64,
        visible_since: Instant,
    },
    Collapsed,
}

#[derive(Debug, Default)]
pub(in crate::chat) struct AutoActivityExpansions {
    entries_by_session: HashMap<String, HashMap<String, AutoActivityExpansion>>,
    session_snapshot: Option<AutoActivitySessionSnapshot>,
    next_generation: u64,
}

#[derive(Debug)]
struct AutoActivitySessionSnapshot {
    session_key: String,
    pending_keys: Option<HashSet<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::chat) enum AutoActivityRecency {
    Latest,
    ImmediatelySuperseded,
    Older,
}

impl AutoActivityRecency {
    pub(in crate::chat) fn from_newer_activity_count(count: usize) -> Self {
        match count {
            0 => Self::Latest,
            1 => Self::ImmediatelySuperseded,
            _ => Self::Older,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutoActivityObservation {
    expanded: bool,
    collapse: Option<(u64, Duration)>,
}

impl AutoActivityExpansions {
    pub(in crate::chat) fn activate_session(&mut self, session_key: Option<&str>) {
        self.session_snapshot = session_key.map(|session_key| AutoActivitySessionSnapshot {
            session_key: session_key.to_string(),
            pending_keys: None,
        });
    }

    pub(in crate::chat) fn awaiting_session_snapshot(&self, session_key: Option<&str>) -> bool {
        self.session_snapshot.as_ref().is_some_and(|snapshot| {
            Some(snapshot.session_key.as_str()) == session_key && snapshot.pending_keys.is_none()
        })
    }

    pub(in crate::chat) fn hydrate_session_snapshot(
        &mut self,
        session_key: &str,
        keys: HashSet<String>,
    ) {
        if let Some(snapshot) = self
            .session_snapshot
            .as_mut()
            .filter(|snapshot| snapshot.session_key == session_key)
            && snapshot.pending_keys.is_none()
        {
            snapshot.pending_keys = Some(keys);
        }
    }

    fn observe(
        &mut self,
        session_key: &str,
        key: &str,
        enabled: bool,
        recency: AutoActivityRecency,
        now: Instant,
    ) -> AutoActivityObservation {
        let current = self
            .entries_by_session
            .get(session_key)
            .and_then(|entries| entries.get(key))
            .copied();
        if let Some(AutoActivityExpansion::Manual { expanded }) = current {
            return AutoActivityObservation {
                expanded,
                collapse: None,
            };
        }

        if !enabled {
            if let Some(entries) = self.entries_by_session.get_mut(session_key) {
                entries.remove(key);
            }
            return AutoActivityObservation {
                expanded: false,
                collapse: None,
            };
        }

        let first_snapshot_observation = self
            .session_snapshot
            .as_mut()
            .filter(|snapshot| snapshot.session_key == session_key)
            .and_then(|snapshot| snapshot.pending_keys.as_mut())
            .is_some_and(|keys| keys.remove(key));
        if first_snapshot_observation {
            let latest = recency == AutoActivityRecency::Latest;
            let state = if latest {
                AutoActivityExpansion::Expanded { visible_since: now }
            } else {
                AutoActivityExpansion::Collapsed
            };
            self.insert(session_key, key, state);
            return AutoActivityObservation {
                expanded: latest,
                collapse: None,
            };
        }

        if recency == AutoActivityRecency::Older {
            self.insert(session_key, key, AutoActivityExpansion::Collapsed);
            return AutoActivityObservation {
                expanded: false,
                collapse: None,
            };
        }

        let visible_since = match current {
            Some(AutoActivityExpansion::Expanded { visible_since })
            | Some(AutoActivityExpansion::CollapsePending { visible_since, .. }) => visible_since,
            _ => now,
        };
        if recency == AutoActivityRecency::Latest {
            self.insert(
                session_key,
                key,
                AutoActivityExpansion::Expanded { visible_since },
            );
            return AutoActivityObservation {
                expanded: true,
                collapse: None,
            };
        }

        match current {
            Some(AutoActivityExpansion::CollapsePending { .. }) => {
                return AutoActivityObservation {
                    expanded: true,
                    collapse: None,
                };
            }
            Some(AutoActivityExpansion::Collapsed) => {
                return AutoActivityObservation {
                    expanded: false,
                    collapse: None,
                };
            }
            _ => {}
        }
        let remaining = AUTO_ACTIVITY_MIN_VISIBILITY
            .saturating_sub(now.saturating_duration_since(visible_since));
        if remaining.is_zero() {
            self.insert(session_key, key, AutoActivityExpansion::Collapsed);
            AutoActivityObservation {
                expanded: false,
                collapse: None,
            }
        } else {
            self.next_generation = self.next_generation.wrapping_add(1);
            let generation = self.next_generation;
            self.insert(
                session_key,
                key,
                AutoActivityExpansion::CollapsePending {
                    generation,
                    visible_since,
                },
            );
            AutoActivityObservation {
                expanded: true,
                collapse: Some((generation, remaining)),
            }
        }
    }

    fn finish_collapse(&mut self, session_key: &str, key: &str, generation: u64) -> bool {
        if matches!(
            self.entries_by_session
                .get(session_key)
                .and_then(|entries| entries.get(key)),
            Some(AutoActivityExpansion::CollapsePending {
                generation: pending,
                ..
            }) if *pending == generation
        ) {
            self.insert(session_key, key, AutoActivityExpansion::Collapsed);
            true
        } else {
            false
        }
    }

    fn insert(&mut self, session_key: &str, key: &str, state: AutoActivityExpansion) {
        self.entries_by_session
            .entry(session_key.to_string())
            .or_default()
            .insert(key.to_string(), state);
    }
}

pub(in crate::chat) fn auto_activity_snapshot_keys(
    entries: &[Arc<TimelineEntry>],
) -> HashSet<String> {
    let mut keys = HashSet::new();
    for entry in entries {
        match &entry.content {
            EntryContent::Item(ItemContent::CommandExecution { .. }) => {
                keys.insert(format!("activity-{}", entry.id));
            }
            EntryContent::Item(ItemContent::FileChange { changes, .. }) => {
                for (file_index, change) in changes.iter().enumerate() {
                    if live_edit_counts(change.diff.as_deref()).is_some() {
                        keys.insert(format!("activity-{}-file-{file_index}", entry.id));
                    }
                }
            }
            _ => {}
        }
    }
    keys
}

impl TimelineView {
    pub(in crate::chat) fn toggle_expanded(
        &mut self,
        turn: usize,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_string());
        }
        self.rows_regrouped = true;
        self.remeasure_expanded(turn, cx);
    }

    pub(in crate::chat) fn toggle_activity_expanded(
        &mut self,
        (turn, entry_id): (usize, &str),
        key: &str,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(session_key) = self.session_key.as_deref() {
            self.auto_activity_expansions.insert(
                session_key,
                key,
                AutoActivityExpansion::Manual {
                    expanded: !expanded,
                },
            );
        }
        self.remeasure_activity(turn, entry_id, cx);
        cx.notify();
    }

    pub(in crate::chat) fn note_overflow(
        &mut self,
        turn: usize,
        key: &str,
        over: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = if over {
            self.overflowing.insert(key.to_owned())
        } else {
            self.overflowing.remove(key)
        };
        if changed {
            self.remeasure_expanded(turn, cx);
        }
    }

    fn remeasure_expanded(&mut self, turn: usize, cx: &mut Context<Self>) {
        self.timeline_stale = true;
        self.remeasure_turn(turn);
        cx.notify();
    }

    pub(in crate::chat) fn auto_activity_expanded(
        &mut self,
        (turn, entry_id): (usize, &str),
        key: &str,
        enabled: bool,
        recency: AutoActivityRecency,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_key) = self.session_key.clone() else {
            return false;
        };
        let auto = self.auto_activity_expansions.observe(
            &session_key,
            key,
            enabled,
            recency,
            cx.background_executor().now(),
        );
        if let Some((generation, delay)) = auto.collapse {
            let collapse_key = key.to_string();
            let collapse_entry_id = entry_id.to_string();
            let collapse_session_key = session_key.clone();
            let timer = cx.background_executor().timer(delay);
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    if this.auto_activity_expansions.finish_collapse(
                        &collapse_session_key,
                        &collapse_key,
                        generation,
                    ) && this.session_key.as_deref() == Some(collapse_session_key.as_str())
                    {
                        this.remeasure_activity(turn, &collapse_entry_id, cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        auto.expanded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tests::*;
    use crate::test_frames::{draw_settled, resize};
    use agent::test_support::ev;
    use gpui::{TestAppContext, VisualTestContext};

    fn open_pair(
        cx: &mut TestAppContext,
    ) -> (TwoThreads, Entity<ChatView>, &mut VisualTestContext) {
        let threads = seed_two_threads(cx, Timeline::default(), Timeline::default());
        cx.update(|cx| cx.set_reduce_motion(true));
        let window_state = cx.new(|_| WindowState::default());
        let (store, first) = (threads.store.clone(), threads.first.clone());
        let (view, cx) = add_chat_window(cx, |window, cx| {
            ChatView::new(store, window_state, Some(first), window, cx)
        });
        resize(cx, 1_024., 900.);
        (threads, view, cx)
    }

    fn start_turn(
        threads: &mut TwoThreads,
        thread: &str,
        cx: &mut VisualTestContext,
    ) -> ScriptedHandles {
        let turn = scripted_turn(
            &threads.scripts,
            &mut threads.live.driver,
            thread,
            agent::ProviderKind::ClaudeCode,
            cx,
        );
        turn.1.try_send(ev::turn_started("turn")).unwrap();
        turn
    }

    fn send_item(
        threads: &mut TwoThreads,
        turn: &ScriptedHandles,
        event: agent::AgentEvent,
        cx: &mut VisualTestContext,
    ) {
        let (agent::AgentEvent::ItemStarted(item) | agent::AgentEvent::ItemCompleted(item)) =
            &event
        else {
            unreachable!("an item event")
        };
        let (id, content) = (item.id.clone(), item.content.clone());
        turn.1.try_send(event).unwrap();
        let store = threads.store.clone();
        threads.live.driver.wait_until(cx, "the item", |cx| {
            store.read_with(cx, |store, cx| {
                store
                    .with_timeline_for(
                        store.sole_thread().as_deref(),
                        |timeline| {
                            timeline.entries.iter().any(|entry| {
                                entry.id == id
                                    && entry.content == EntryContent::Item(content.clone())
                            })
                        },
                        cx,
                    )
                    .unwrap_or(false)
            })
        });
        draw_settled(cx);
    }

    fn cmd_event(id: &str) -> agent::AgentEvent {
        let EntryContent::Item(ref content) = command_with_output(id).content else {
            unreachable!("a command is an item")
        };
        ev::completed(agent::ThreadItem {
            id: id.into(),
            parent_item_id: None,
            content: content.clone(),
        })
    }

    fn advance(ms: u64, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(ms));
        draw_settled(cx);
    }

    #[gpui::test]
    fn an_edit_before_its_diff_leaves_the_latest_open(cx: &mut TestAppContext) {
        use agent::{FileChange, FileChangeKind, ItemStatus};

        let (mut threads, _view, cx) = open_pair(cx);
        let first = threads.first.clone();
        let turn = start_turn(&mut threads, &first, cx);
        let edit = |status: ItemStatus, diff: Option<&str>| agent::ThreadItem {
            id: "edit".into(),
            parent_item_id: None,
            content: ItemContent::FileChange {
                changes: vec![FileChange {
                    path: "src/lib.rs".into(),
                    kind: FileChangeKind::Modify,
                    diff: diff.map(str::to_owned),
                }],
                status,
                output: None,
                command: None,
            },
        };

        send_item(&mut threads, &turn, cmd_event("done"), cx);
        assert!(command_open(cx, "done").is_some());

        send_item(
            &mut threads,
            &turn,
            ev::started(edit(ItemStatus::InProgress, None)),
            cx,
        );
        advance(1_000, cx);
        assert!(
            command_open(cx, "done").is_some(),
            "an edit with nothing to show folded the command before it"
        );

        send_item(
            &mut threads,
            &turn,
            ev::completed(edit(
                ItemStatus::Completed,
                Some("--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n"),
            )),
            cx,
        );
        assert!(
            command_open(cx, "done").is_none(),
            "the command stayed open after the edit opened on its diff"
        );
        assert!(cx.debug_bounds("file-edit-diff").is_some());
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn a_pending_collapse_stays_with_its_thread(cx: &mut TestAppContext) {
        let (mut threads, view, cx) = open_pair(cx);
        let (first, second) = (threads.first.clone(), threads.second.clone());

        let first_turn = start_turn(&mut threads, &first, cx);
        send_item(&mut threads, &first_turn, cmd_event("shared"), cx);
        send_item(&mut threads, &first_turn, cmd_event("newer"), cx);
        assert!(command_open(cx, "shared").is_some());

        threads.bind(&view, &second, cx);
        let second_turn = start_turn(&mut threads, &second, cx);
        draw_settled(cx);
        advance(300, cx);
        send_item(&mut threads, &second_turn, cmd_event("shared"), cx);
        assert!(command_open(cx, "shared").is_some());
        advance(100, cx);
        send_item(&mut threads, &second_turn, cmd_event("next"), cx);
        advance(200, cx);
        assert!(
            command_open(cx, "shared").is_some(),
            "the first thread's collapse ran out the second thread's command"
        );
        advance(400, cx);
        assert!(
            command_open(cx, "shared").is_none(),
            "the second thread's command stayed past its own minimum"
        );
        threads.shutdown(cx);
    }
}
