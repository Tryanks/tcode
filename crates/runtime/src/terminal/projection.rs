//! The host-authoritative grid projection published on [`Topic::Terminal`].
//!
//! One projection per live terminal keeps the frame a subscriber would receive
//! right now. Deltas are produced from the same snapshot sequence that advances
//! that frame, so a client attaching at any moment gets frame N and then deltas
//! N+1…: never a duplicate row, never a gap.

use std::time::{Duration, Instant};

use tcode_protocol::terminal::{
    HISTORY_LIMIT, TerminalClipboard, TerminalDelta, TerminalExit, TerminalFrame,
    TerminalHistoryUpdate, TerminalRow, TerminalRowUpdate, TerminalStyle,
};
use term::Projector;

pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// Scrollback rows one delta may stream. A burst larger than this defers to a
/// single `Replaced` history once the flood settles, instead of shipping the
/// whole ring on every frame.
const HISTORY_STREAM_BUDGET: usize = 256;

/// PTY reads can have short gaps during a flood, especially under CPU load.
/// Wait for scrolling to stop before republishing deferred scrollback.
const HISTORY_QUIET_INTERVAL: Duration = Duration::from_millis(100);

const STYLE_TABLE_LIMIT: usize = 4096;

const CWD_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) enum TerminalUpdate {
    Frame(TerminalFrame),
    Delta(TerminalDelta),
}

pub(crate) struct TerminalProjection {
    pub(crate) frame: TerminalFrame,
    scrolled: u64,
    /// A burst exceeded [`HISTORY_STREAM_BUDGET`]. Republish the retained
    /// scrollback after this deadline, postponed by each new scrolled row.
    history_deadline: Option<Instant>,
    pub(crate) scheduled: bool,
    /// When [`Self::project`] last ran; `None` until it first does.
    pub(crate) last_projected: Option<Instant>,
    last_cwd: Option<Instant>,
    pub(crate) bell: bool,
    pub(crate) clipboard: Option<TerminalClipboard>,
}

impl TerminalProjection {
    pub(crate) fn new() -> Self {
        Self {
            frame: TerminalFrame::default(),
            scrolled: 0,
            history_deadline: None,
            scheduled: false,
            last_projected: None,
            last_cwd: None,
            bell: false,
            clipboard: None,
        }
    }

    pub(crate) fn project(
        &mut self,
        terminal: &term::Terminal,
        now: Instant,
    ) -> Option<TerminalUpdate> {
        self.last_projected = Some(now);
        if self.styles_exhausted() {
            Some(TerminalUpdate::Frame(self.reset(terminal, now)))
        } else {
            self.update(terminal, now)
        }
    }

    pub(crate) fn reset(&mut self, terminal: &term::Terminal, now: Instant) -> TerminalFrame {
        let snapshot = terminal.snapshot_since(0, HISTORY_LIMIT);
        let mut projector = Projector::default();
        let visible = (0..snapshot.screen_lines)
            .map(|row| projector.visible_row(&snapshot, row))
            .collect();
        let history = projector.history(&snapshot);
        self.frame = TerminalFrame {
            cols: snapshot.cols.min(u16::MAX as usize) as u16,
            rows: snapshot.screen_lines.min(u16::MAX as usize) as u16,
            modes: term::project::modes(&snapshot, terminal.modify_other_keys()),
            cursor: term::project::cursor(&snapshot),
            styles: projector.into_styles(),
            visible,
            history,
            lines_evicted: snapshot.lines_evicted,
            title: snapshot.title.clone(),
            working_directory: Some(terminal.working_directory()),
            exited: snapshot.exited,
            exit_code: snapshot.exit_code,
        };
        self.scrolled = snapshot.lines_evicted + snapshot.history_size as u64;
        self.history_deadline = None;
        self.last_cwd = Some(now);
        self.frame.clone()
    }

    pub(crate) fn update(
        &mut self,
        terminal: &term::Terminal,
        now: Instant,
    ) -> Option<TerminalUpdate> {
        let scrolled_now = terminal.grid().scrolled_lines();
        let pending = scrolled_now.saturating_sub(self.scrolled);
        let swapped = scrolled_now < self.scrolled;
        // A column change reflows the scrollback in place, so appending cannot
        // describe it. Row-only resizes (the drawer's height drag) do not.
        let reflowed = terminal.grid().dimensions().0.min(u16::MAX as usize) as u16
            != self.frame.cols
            && !self.frame.history.is_empty();
        let republish = swapped
            || reflowed
            || (pending == 0
                && self
                    .history_deadline
                    .is_some_and(|deadline| now >= deadline));
        let (since, budget) = if republish {
            (0, HISTORY_LIMIT)
        } else {
            (self.scrolled, HISTORY_STREAM_BUDGET)
        };
        let snapshot = terminal.snapshot_since(since, budget);

        let mut projector = Projector::default();
        let cols = snapshot.cols.min(u16::MAX as usize) as u16;
        let rows = snapshot.screen_lines.min(u16::MAX as usize) as u16;
        let resized = (cols, rows) != (self.frame.cols, self.frame.rows);

        let scrolled = snapshot.lines_evicted + snapshot.history_size as u64;
        let appended = scrolled.saturating_sub(self.scrolled) as usize;
        // Rows that scrolled off moved the screen up by as many, so the
        // subscriber moves its rows and only what that leaves different is
        // sent. Damage is relative to the rows before the move.
        let shift = if resized {
            0
        } else {
            appended.min(snapshot.screen_lines)
        };
        let blank = TerminalRow::default();
        let mut rows_replaced = Vec::new();
        for row in 0..snapshot.screen_lines {
            if !resized && shift == 0 && !snapshot.row_damage.get(row).copied().unwrap_or(true) {
                continue;
            }
            let projected = projector.visible_row(&snapshot, row);
            let current = match self.frame.visible.get(row + shift) {
                None if shift > 0 => Some(&blank),
                current => current,
            };
            let unchanged = current.is_some_and(|current| {
                same_row(current, &self.frame.styles, &projected, projector.styles())
            });
            if unchanged {
                continue;
            }
            rows_replaced.push(TerminalRowUpdate {
                index: row as u16,
                row: projected,
            });
        }
        let history = if republish {
            self.history_deadline = None;
            Some(TerminalHistoryUpdate::Replaced(
                projector.history(&snapshot),
            ))
        } else if appended == 0 {
            None
        } else if self.history_deadline.is_none() && appended <= snapshot.history_rows.len() {
            let start = snapshot.history_rows.len() - appended;
            Some(TerminalHistoryUpdate::Appended(
                (start..snapshot.history_rows.len())
                    .map(|row| projector.history_row(&snapshot, row))
                    .collect(),
            ))
        } else {
            self.history_deadline = Some(now + HISTORY_QUIET_INTERVAL);
            None
        };
        self.scrolled = scrolled;

        let cursor = term::project::cursor(&snapshot);
        let modes = term::project::modes(&snapshot, terminal.modify_other_keys());
        let title = (snapshot.title != self.frame.title).then(|| snapshot.title.clone());
        let exit = (snapshot.exited != self.frame.exited
            || snapshot.exit_code != self.frame.exit_code)
            .then_some(TerminalExit {
                exited: snapshot.exited,
                code: snapshot.exit_code,
            });
        let working_directory = self.refresh_cwd(terminal, now);

        let delta = TerminalDelta {
            cols,
            rows,
            modes,
            cursor,
            lines_evicted: snapshot.lines_evicted,
            styles: projector.into_styles(),
            scrolled: shift.min(u16::MAX as usize) as u16,
            rows_replaced,
            history,
            title,
            working_directory,
            exit,
            bell: std::mem::take(&mut self.bell),
            clipboard: self.clipboard.take(),
        };
        let changed = resized
            || delta.scrolled != 0
            || !delta.rows_replaced.is_empty()
            || delta.history.is_some()
            || delta.title.is_some()
            || delta.working_directory.is_some()
            || delta.exit.is_some()
            || delta.bell
            || delta.clipboard.is_some()
            || delta.cursor != self.frame.cursor
            || delta.modes != self.frame.modes
            || delta.lines_evicted != self.frame.lines_evicted;
        if !changed {
            return None;
        }
        self.frame.apply(&delta);
        Some(TerminalUpdate::Delta(delta))
    }

    fn refresh_cwd(
        &mut self,
        terminal: &term::Terminal,
        now: Instant,
    ) -> Option<std::path::PathBuf> {
        if self
            .last_cwd
            .is_some_and(|at| now.saturating_duration_since(at) < CWD_INTERVAL)
        {
            return None;
        }
        self.last_cwd = Some(now);
        let cwd = terminal.working_directory();
        (Some(&cwd) != self.frame.working_directory.as_ref()).then_some(cwd)
    }

    pub(crate) fn styles_exhausted(&self) -> bool {
        self.frame.styles.len() > STYLE_TABLE_LIMIT
    }

    /// A burst deferred its scrollback. The caller must schedule another
    /// projection, because the terminal may now be idle and produce no further
    /// wakeup of its own.
    pub(crate) fn owes_history(&self) -> bool {
        self.history_deadline.is_some()
    }
}

pub(super) fn same_row(
    current: &TerminalRow,
    current_styles: &[TerminalStyle],
    projected: &TerminalRow,
    projected_styles: &[TerminalStyle],
) -> bool {
    if current.wrapped != projected.wrapped || current.cells.len() != projected.cells.len() {
        return false;
    }
    current
        .cells
        .iter()
        .zip(&projected.cells)
        .all(|(current_cell, projected_cell)| {
            current_cell.text == projected_cell.text
                && current_cell.width == projected_cell.width
                && current_cell.link == projected_cell.link
                && current_styles.get(usize::from(current_cell.style))
                    == projected_styles.get(usize::from(projected_cell.style))
        })
}
