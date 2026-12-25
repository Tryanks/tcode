use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use tcode_protocol::Principal;

pub use tcode_core::ui::TerminalSplitDirection;
pub use tcode_protocol::{
    TerminalContextStatus as TerminalContext, TerminalSplitStatus as TerminalSplit,
};

mod command_output;
mod projection;
pub(crate) use command_output::{delta as command_output_delta, render as render_command_output};
pub(crate) use projection::{FRAME_INTERVAL, TerminalProjection, TerminalUpdate};

static NEXT_TERMINAL_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn start_ids_at(secs: u64) {
    NEXT_TERMINAL_ID.fetch_max(secs, Ordering::Relaxed);
}

pub struct TerminalEntry {
    pub id: u64,
    pub terminal: Arc<term::Terminal>,
    pub command: Option<String>,
    pub by_model: bool,
    pub typed_by_model: bool,
    pub started_at: u64,
    pub stopped: bool,
}

impl TerminalEntry {
    pub fn in_drawer(&self) -> bool {
        self.command.is_none()
    }

    pub fn used_by_model(&self) -> bool {
        self.by_model || self.typed_by_model
    }

    pub fn title(&self) -> String {
        match &self.command {
            Some(command) => {
                let line = command.trim_start().lines().next();
                line.unwrap_or_default().to_owned()
            }
            None => self.terminal.label(),
        }
    }

    pub(crate) fn restart(&mut self, terminal: term::Terminal, now_ms: u64) {
        self.terminal = Arc::new(terminal);
        self.typed_by_model = false;
        self.started_at = now_ms;
        self.stopped = false;
    }
}

pub struct TerminalWorkspace {
    pub terminals: Vec<TerminalEntry>,
    pub active_id: Option<u64>,
    restart_next: Option<(Principal, u64)>,
    pub splits: Vec<TerminalSplit>,
    pub contexts: Vec<TerminalContext>,
    pub open: bool,
    pub height: f32,
    next_context_id: u64,
}

#[derive(Clone, Default)]
pub(crate) struct TerminalRegistry {
    handles: Arc<RwLock<HashMap<u64, Arc<term::Terminal>>>>,
}

impl TerminalRegistry {
    pub(crate) fn replace_from<'a>(
        &self,
        workspaces: impl IntoIterator<Item = &'a TerminalWorkspace>,
    ) {
        let mut handles = self.handles.write().unwrap();
        handles.clear();
        for workspace in workspaces {
            for entry in &workspace.terminals {
                handles.insert(entry.id, entry.terminal.clone());
            }
        }
    }

    pub(crate) fn terminal(&self, id: u64) -> Option<Arc<term::Terminal>> {
        self.handles.read().unwrap().get(&id).cloned()
    }
}

impl Default for TerminalWorkspace {
    fn default() -> Self {
        Self {
            terminals: Vec::new(),
            active_id: None,
            restart_next: None,
            splits: Vec::new(),
            contexts: Vec::new(),
            open: false,
            height: tcode_protocol::terminal::DEFAULT_TERMINAL_HEIGHT,
            next_context_id: 1,
        }
    }
}

impl TerminalWorkspace {
    pub fn active(&self) -> Option<&TerminalEntry> {
        let id = self.active_id?;
        self.terminals.iter().find(|entry| entry.id == id)
    }

    pub fn terminal(&self, id: u64) -> Option<&TerminalEntry> {
        self.terminals.iter().find(|entry| entry.id == id)
    }

    pub(crate) fn activate(&mut self, id: u64, by: &Principal) {
        let Some(in_drawer) = self.terminal(id).map(TerminalEntry::in_drawer) else {
            return;
        };
        if in_drawer {
            self.active_id = Some(id);
            self.restart_next = None;
        } else {
            self.restart_next = Some((by.clone(), id));
        }
    }

    pub(crate) fn take_restart(&mut self, by: &Principal) -> Option<u64> {
        self.restart_next
            .take_if(|(activated_by, _)| activated_by == by)
            .map(|(_, id)| id)
            .or(self.active_id)
    }

    pub fn in_use(&self) -> bool {
        self.terminals.iter().any(|entry| !entry.terminal.exited())
    }

    pub(crate) fn kept(&self) -> bool {
        self.in_use() || self.terminals.iter().any(|entry| entry.by_model)
    }

    pub(crate) fn push(&mut self, terminal: term::Terminal, now_ms: u64) -> u64 {
        let id = self.add(terminal, None, false, now_ms);
        self.active_id = Some(id);
        self.restart_next = None;
        id
    }

    pub(crate) fn push_by_model(
        &mut self,
        terminal: term::Terminal,
        command: Option<String>,
        now_ms: u64,
    ) -> u64 {
        let in_drawer = command.is_none();
        let id = self.add(terminal, command, true, now_ms);
        if in_drawer {
            self.active_id.get_or_insert(id);
        }
        id
    }

    fn add(
        &mut self,
        terminal: term::Terminal,
        command: Option<String>,
        by_model: bool,
        now_ms: u64,
    ) -> u64 {
        let id = NEXT_TERMINAL_ID.fetch_add(1, Ordering::Relaxed);
        self.terminals.push(TerminalEntry {
            id,
            terminal: Arc::new(terminal),
            command,
            by_model,
            typed_by_model: false,
            started_at: now_ms,
            stopped: false,
        });
        id
    }

    pub(crate) fn remove(&mut self, id: u64) {
        let in_drawer = self.terminal(id).is_some_and(TerminalEntry::in_drawer);
        self.terminals.retain(|entry| entry.id != id);
        self.restart_next.take_if(|(_, next)| *next == id);
        if !in_drawer {
            return;
        }
        self.splits
            .retain(|split| split.first != id && split.second != id);
        if self.active_id == Some(id) {
            let last = self.terminals.iter().rfind(|entry| entry.in_drawer());
            self.active_id = last.map(|entry| entry.id);
        }
        if self.active_id.is_none() {
            self.open = false;
            self.height = tcode_protocol::terminal::DEFAULT_TERMINAL_HEIGHT;
        }
    }

    pub fn split_for(&self, terminal_id: u64) -> Option<TerminalSplit> {
        self.splits
            .iter()
            .copied()
            .find(|split| split.first == terminal_id || split.second == terminal_id)
    }

    pub fn add_context(&mut self, label: String, selection: term::SelectedText) {
        let id = self.next_context_id;
        self.next_context_id += 1;
        self.contexts.push(TerminalContext {
            id,
            terminal_label: label,
            line_start: selection.line_start,
            line_end: selection.line_end,
            text: selection.text,
        });
    }
}
