use agent::AgentEvent;

use super::boundaries::TurnBoundaryChange;
use super::{Timeline, TurnBoundaries};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnSnapshots<K> {
    latest: Vec<Option<K>>,
}

impl<K> Default for TurnSnapshots<K> {
    fn default() -> Self {
        Self { latest: Vec::new() }
    }
}

impl<K> TurnSnapshots<K> {
    pub fn apply_boundaries(
        &mut self,
        boundaries: &mut TurnBoundaries,
        event: &AgentEvent,
        key: K,
    ) -> (TurnBoundaryChange, Option<K>) {
        let change = boundaries.apply(event);
        self.end_rewound(change.rewind.as_ref());
        let superseded = self.track(
            boundaries.len(),
            matches!(event, AgentEvent::TurnChangesUpdated { .. })
                .then_some(change.target)
                .flatten(),
            key,
        );
        (change, superseded)
    }

    fn end_rewound(&mut self, cut: Option<&super::RewindCut>) {
        if let Some(cut) = cut {
            self.latest
                .truncate(cut.turn + usize::from(cut.steer.is_some()));
        }
    }

    fn track(&mut self, turns: usize, target: Option<usize>, key: K) -> Option<K> {
        self.latest.truncate(turns);
        self.latest.resize_with(turns, || None);
        self.latest[target?].replace(key)
    }

    pub fn apply_at(
        &mut self,
        fold: &mut Timeline,
        ts: Option<u64>,
        event: &AgentEvent,
        key: K,
    ) -> (TurnBoundaryChange, Option<K>) {
        let target = match event {
            AgentEvent::TurnChangesUpdated { turn_id, .. } => Some(fold.provider_turn(turn_id)),
            _ => None,
        };
        let change = fold.apply_at(ts, event);
        self.end_rewound(change.rewind.as_ref());
        let target = target.map(|target| target.unwrap_or(fold.turns.len() - 1));
        let superseded = self.track(fold.turns.len(), target, key);
        (change, superseded)
    }
}

pub fn drop_turn_diffs(event: &mut AgentEvent) -> bool {
    let AgentEvent::TurnChangesUpdated { changes, .. } = event else {
        return false;
    };
    let mut dropped = false;
    for change in changes {
        dropped |= change.diff.take().is_some();
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::StoredEvent;
    use crate::test_support::stored as at;
    use agent::test_support::ev;
    use agent::{ChangeCompleteness, FileChange, FileChangeKind, RewindMode};

    fn checkpoint(turn: &str, cp: &str) -> AgentEvent {
        AgentEvent::TurnCheckpoint {
            turn_id: turn.into(),
            checkpoint_id: cp.into(),
        }
    }
    fn rewind(cp: &str) -> AgentEvent {
        AgentEvent::RewindCompleted {
            checkpoint_id: cp.into(),
            mode: RewindMode::Conversation,
            prefill: None,
            prefill_attachments: Vec::new(),
            later_history: agent::LaterHistory::Truncated,
            files: None,
            incomplete: None,
            undo_token: None,
        }
    }
    fn changes(turn: &str, diff: &str) -> AgentEvent {
        AgentEvent::TurnChangesUpdated {
            turn_id: turn.into(),
            changes: vec![FileChange {
                path: "f".into(),
                kind: FileChangeKind::Modify,
                diff: Some(diff.into()),
            }],
            completeness: ChangeCompleteness::Exact,
        }
    }
    fn superseded(log: &[StoredEvent]) -> Vec<usize> {
        let mut fold = Timeline::default();
        let mut snapshots = TurnSnapshots::default();
        let mut ids: Vec<_> = log
            .iter()
            .enumerate()
            .filter_map(|(i, r)| snapshots.apply_at(&mut fold, r.ts, &r.event, i).1)
            .collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn superseded_snapshots_follow_the_turn_the_fold_lands_them_on() {
        let (st, dn, msg, u) = (ev::turn_started, ev::turn_done, ev::assistant, |id| {
            ev::user(id, id)
        });
        let reused_id = vec![
            at(1, st("x")),
            at(2, changes("x", "a")),
            at(3, msg("m1", "one")),
            at(4, dn("x")),
            at(5, st("x")),
            at(6, changes("x", "b")),
            at(7, changes("", "c")),
            at(8, msg("m2", "two")),
            at(9, changes("", "d")),
            at(10, msg("m3", "three")),
            at(11, dn("x")),
        ];
        let opens_turn = vec![
            at(1, changes("x", "a")),
            at(2, msg("m1", "one")),
            at(3, changes("x", "b")),
            at(4, msg("m2", "two")),
        ];
        let names_turn = vec![
            at(1, st("t")),
            at(2, changes("x", "a")),
            at(3, msg("m1", "one")),
            at(4, dn("t")),
            at(5, st("u")),
            at(6, changes("x", "b")),
            at(7, msg("m2", "two")),
            at(8, dn("u")),
        ];
        let rewound = vec![
            at(1, u("u1")),
            at(2, st("t1")),
            at(3, checkpoint("t1", "c1")),
            at(4, dn("t1")),
            at(5, u("u2")),
            at(6, st("t2")),
            at(7, checkpoint("t2", "c2")),
            at(8, changes("t2", "a")),
            at(9, msg("m1", "one")),
            at(10, dn("t2")),
            at(11, rewind("c2")),
            at(12, u("u3")),
            at(13, st("t3")),
            at(14, changes("t3", "b")),
            at(15, msg("m2", "two")),
            at(16, changes("t3", "c")),
            at(17, msg("m3", "three")),
            at(18, dn("t3")),
        ];
        let late_changes = vec![
            at(1, st("t")),
            at(2, changes("t", "a")),
            at(3, msg("m", "done")),
            at(4, dn("t")),
            at(5, changes("t", "b")),
        ];
        for (label, log, expected) in [
            ("reused turn id", reused_id, vec![5, 6]),
            ("snapshot opened turn", opens_turn, vec![0]),
            ("snapshot named turn", names_turn, vec![1]),
            ("rewind reused index", rewound, vec![13]),
            ("snapshot after turn", late_changes, vec![1]),
        ] {
            assert_eq!(superseded(&log), expected, "{label}");
            let mut stubbed = log.clone();
            for &i in &expected {
                assert!(drop_turn_diffs(&mut stubbed[i].event), "{label}");
            }
            assert_eq!(
                Timeline::fold_stored(&stubbed),
                Timeline::fold_stored(&log),
                "{label}"
            );
            assert_eq!(superseded(&stubbed), expected, "{label}");
        }
    }
}
