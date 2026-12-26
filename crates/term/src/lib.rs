use std::collections::HashMap;
#[cfg(feature = "pty")]
use std::{
    io,
    path::{Path, PathBuf},
    thread,
};

pub use rio_vt;
use rio_vt::{
    ansi::KeyboardModes,
    clipboard::ClipboardType,
    crosswords::{
        Mode,
        grid::row::Row,
        pos::CursorState,
        square::{ContentTag, Square, Wide},
        style::Style,
    },
};

mod grid_emulator;
pub mod project;
#[cfg(feature = "pty")]
mod pty;
#[cfg(feature = "pty")]
mod pty_info;
mod sync;

pub use grid_emulator::GridEmulator;
pub use grid_emulator::GridEvent;
pub use project::Projector;
#[cfg(feature = "pty")]
use pty::{PtyEvent, PtyHandle};

#[cfg(feature = "pty")]
pub fn user_shell() -> (String, Vec<String>) {
    pty::default_shell()
}

#[cfg(feature = "pty")]
pub fn shell_command(command: &str) -> (String, Vec<String>) {
    pty::shell_command(command)
}

#[cfg(feature = "pty")]
pub fn shell_label(shell: &str) -> String {
    pty::shell_label(shell)
}

#[cfg(feature = "pty")]
pub struct RawPty {
    pty: PtyHandle,
    events: async_channel::Receiver<PtyEvent>,
}

#[cfg(feature = "pty")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawPtyEvent {
    Output(Vec<u8>),
    Exited { exit_code: Option<i32> },
}

#[cfg(feature = "pty")]
impl RawPty {
    pub fn spawn(
        cwd: &Path,
        program: String,
        args: Vec<String>,
        environment: Vec<(String, String)>,
    ) -> io::Result<Self> {
        let label = pty::shell_label(&program);
        Self::spawn_with_guard(cwd, program, args, label, environment, None)
    }

    pub fn spawn_with_guard(
        cwd: &Path,
        program: String,
        args: Vec<String>,
        label: String,
        environment: Vec<(String, String)>,
        guard: Option<Box<dyn Send + Sync>>,
    ) -> io::Result<Self> {
        let pty = PtyHandle::spawn_with_guard(cwd, program, args, label, environment, guard)?;
        let events = pty.events();
        Ok(Self { pty, events })
    }

    pub async fn next(&self) -> Option<RawPtyEvent> {
        loop {
            match self.events.recv().await.ok()? {
                PtyEvent::Output(bytes) => return Some(RawPtyEvent::Output(bytes)),
                PtyEvent::Exited { exit_code } => return Some(RawPtyEvent::Exited { exit_code }),
                PtyEvent::ProcessInfoChanged { .. } => {}
            }
        }
    }

    pub fn write(&self, bytes: Vec<u8>) -> io::Result<()> {
        self.pty.write_raw(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16, width_px: u16, height_px: u16) -> io::Result<()> {
        self.pty.resize(rio_vt::event::WindowSize {
            cols,
            rows,
            width: width_px,
            height: height_px,
        })
    }

    pub fn kill(&self) -> io::Result<()> {
        self.pty.kill()
    }
}

#[cfg(any(feature = "pty", test))]
const DEFAULT_COLS: usize = 80;
#[cfg(any(feature = "pty", test))]
const DEFAULT_ROWS: usize = 24;
const DEFAULT_CELL_WIDTH_PX: u32 = 8;
const DEFAULT_CELL_HEIGHT_PX: u32 = 17;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    Wakeup,
    Bell,
    Exited,
    ClipboardStore { kind: ClipboardType, text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedText {
    pub line_start: usize,
    pub line_end: usize,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct TermSnapshot {
    pub cols: usize,
    pub screen_lines: usize,
    pub visible_rows: Vec<Row<Square>>,
    pub history_rows: Vec<Row<Square>>,
    pub row_damage: Vec<bool>,
    pub cursor_state: CursorState,
    pub cursor: Option<(usize, usize)>,
    pub cursor_blinking: bool,
    pub title: String,
    pub exited: bool,
    pub exit_code: Option<i32>,
    pub history_size: usize,
    pub lines_evicted: u64,
    pub mode: Mode,
    pub keyboard_mode: KeyboardModes,
    pub styles: Vec<Style>,
    pub zero_width: HashMap<u16, Vec<char>>,
    pub links: HashMap<u16, (String, String)>,
}

impl TermSnapshot {
    pub fn cell(&self, row: usize, col: usize) -> Option<&Square> {
        self.visible_rows.get(row)?.inner.get(col)
    }

    pub fn cell_text(&self, row: usize, col: usize) -> Option<String> {
        self.cell(row, col).map(|square| self.square_text(*square))
    }

    fn square_text(&self, square: Square) -> String {
        if square.content_tag() != ContentTag::Codepoint {
            return " ".to_string();
        }
        let mut text = String::new();
        text.push(display_char(square.c()));
        if let Some(extra) = square.extras_id().and_then(|id| self.zero_width.get(&id)) {
            text.extend(extra.iter().copied().map(display_char));
        }
        text
    }

    pub fn text(&self) -> String {
        self.visible_rows
            .iter()
            .map(|row| self.row_text(row))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn text_with_history(&self) -> String {
        let written = self
            .visible_rows
            .iter()
            .rposition(|row| !self.row_text(row).is_empty())
            .map_or(0, |last| last + 1);
        self.history_rows
            .iter()
            .chain(&self.visible_rows[..written])
            .map(|row| self.row_text(row))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn row_text(&self, row: &Row<Square>) -> String {
        let text = row
            .inner
            .iter()
            .take(self.cols)
            .filter(|square| square.wide() != Wide::Spacer)
            .map(|square| self.square_text(*square))
            .collect::<String>();
        text.trim_end().to_string()
    }
}

fn display_char(ch: char) -> char {
    if ch == '\0' { ' ' } else { ch }
}

#[cfg(feature = "pty")]
pub struct Terminal {
    pty: PtyHandle,
    emulator: GridEmulator,
    events: async_channel::Receiver<TermEvent>,
}

#[cfg(feature = "pty")]
impl Terminal {
    pub fn spawn(cwd: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_pty(PtyHandle::spawn(cwd)?)
    }

    pub fn spawn_shell_command(cwd: impl AsRef<Path>, command: &str) -> io::Result<Self> {
        let (shell, args) = pty::shell_command(command);
        let label = pty::shell_label(&shell);
        Self::from_pty(PtyHandle::spawn_command(cwd, shell, args, label)?)
    }

    pub fn spawn_with_guard(
        cwd: impl AsRef<Path>,
        program: String,
        args: Vec<String>,
        shell_name: String,
        environment: Vec<(String, String)>,
        guard: Option<Box<dyn Send + Sync>>,
    ) -> io::Result<Self> {
        Self::from_pty(PtyHandle::spawn_with_guard(
            cwd,
            program,
            args,
            shell_name,
            environment,
            guard,
        )?)
    }

    #[cfg(test)]
    fn spawn_command(
        cwd: impl AsRef<Path>,
        program: String,
        args: Vec<String>,
        shell_name: String,
    ) -> io::Result<Self> {
        Self::from_pty(PtyHandle::spawn_command(cwd, program, args, shell_name)?)
    }

    fn from_pty(pty: PtyHandle) -> io::Result<Self> {
        let emulator = GridEmulator::with_size_and_title(DEFAULT_COLS, DEFAULT_ROWS, pty.label());
        let (notifications, events) = async_channel::unbounded();
        let pty_events = pty.events();
        let output_emulator = emulator.clone();
        let pty_notifications = notifications.clone();
        thread::Builder::new()
            .name("tcode-terminal-output-bridge".into())
            .spawn(move || {
                while let Ok(event) = pty_events.recv_blocking() {
                    match event {
                        PtyEvent::Output(bytes) => output_emulator.feed(&bytes),
                        PtyEvent::ProcessInfoChanged { name, .. } => {
                            output_emulator.set_fallback_title(name);
                            let _ = pty_notifications.try_send(TermEvent::Wakeup);
                        }
                        PtyEvent::Exited { exit_code } => {
                            output_emulator.set_exited(exit_code);
                            let _ = pty_notifications.try_send(TermEvent::Exited);
                            let _ = pty_notifications.try_send(TermEvent::Wakeup);
                        }
                    }
                }
            })?;

        let grid_events = emulator.events();
        let writer = pty.writer();
        let grid_notifications = notifications.clone();
        thread::Builder::new()
            .name("tcode-terminal-grid-events".into())
            .spawn(move || {
                while let Ok(event) = grid_events.recv_blocking() {
                    let notification = match event {
                        GridEvent::Wakeup => Some(TermEvent::Wakeup),
                        GridEvent::TitleChanged(_) | GridEvent::CursorBlinkingChanged => {
                            Some(TermEvent::Wakeup)
                        }
                        GridEvent::Bell => Some(TermEvent::Bell),
                        GridEvent::Input(bytes) => {
                            writer.write_raw(bytes);
                            None
                        }
                        GridEvent::ClipboardStore { kind, text } => {
                            Some(TermEvent::ClipboardStore { kind, text })
                        }
                    };
                    if let Some(notification) = notification {
                        let _ = grid_notifications.try_send(notification);
                    }
                }
            })?;

        Ok(Self {
            pty,
            emulator,
            events,
        })
    }

    pub fn grid(&self) -> &GridEmulator {
        &self.emulator
    }

    pub fn working_directory(&self) -> PathBuf {
        self.pty.working_directory()
    }

    pub fn events(&self) -> async_channel::Receiver<TermEvent> {
        self.events.clone()
    }

    pub fn label(&self) -> String {
        self.emulator
            .osc_title()
            .unwrap_or_else(|| self.pty.label())
    }

    pub fn write_input(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.pty.write_input(bytes.into());
    }

    pub fn resize_with_cell_size(&self, cols: usize, rows: usize, width_px: u32, height_px: u32) {
        if self
            .emulator
            .resize_with_cell_size_if_changed(cols, rows, width_px, height_px)
        {
            let _ = self.pty.resize(self.emulator.window_size());
        }
    }

    pub fn kill(&self) {
        let _ = self.pty.kill();
    }

    pub fn clear(&self) {
        self.emulator.clear();
    }

    pub fn modify_other_keys(&self) -> Option<u8> {
        self.emulator.modify_other_keys()
    }

    pub fn activity_mark(&self) -> u64 {
        self.pty.activity_mark()
    }

    pub fn idle_shell(&self) -> Option<bool> {
        self.pty.idle_shell()
    }

    pub fn exit(&self) -> Option<Option<i32>> {
        self.emulator.exit()
    }

    pub fn snapshot_since(&self, scrolled_before: u64, budget: usize) -> TermSnapshot {
        let mut snapshot = self.emulator.snapshot_since(scrolled_before, budget);
        snapshot.title = self.label();
        snapshot
    }
}

#[cfg(all(test, feature = "pty"))]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::thread;

    #[cfg(target_os = "linux")]
    use crate::pty::unix_shell;

    fn command(script: &str) -> Terminal {
        #[cfg(windows)]
        let (program, args, name) = (
            "cmd.exe".to_string(),
            vec!["/c".to_string(), script.to_string()],
            "cmd".to_string(),
        );
        #[cfg(not(windows))]
        let (program, args, name) = (
            "/bin/sh".to_string(),
            vec!["-c".to_string(), script.to_string()],
            "sh".to_string(),
        );
        Terminal::spawn_command(std::env::temp_dir(), program, args, name).unwrap()
    }

    fn wait_until(terminal: &Terminal, predicate: impl Fn(&TermSnapshot) -> bool) -> TermSnapshot {
        let events = terminal.events();
        loop {
            let state = terminal.grid().peek_with_history();
            if predicate(&state) {
                return state;
            }
            assert!(
                !state.exited,
                "the program exited first: {:?}",
                state.text()
            );
            events
                .recv_blocking()
                .unwrap_or_else(|_| panic!("the terminal closed: {:?}", state.text()));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_shell_resolves_explicit_paths_and_blank_fallbacks() {
        assert_eq!(unix_shell(Some("/usr/bin/fish")), "/usr/bin/fish");
        assert_eq!(unix_shell(None), "/bin/sh");
        assert_eq!(unix_shell(Some("")), "/bin/sh");
        assert_eq!(unix_shell(Some("  \t")), "/bin/sh");
    }

    #[cfg(unix)]
    #[test]
    fn interactive_pty_delivers_input_resize_and_final_output_before_exit() {
        let terminal = command(
            "stty -echo; printf 'ready\\n'; read line; stty size; printf 'received:%s\\n' \"$line\"; read proceed; i=1; while [ \"$i\" -le 5000 ]; do printf 'output-%s\\n' \"$i\"; i=$((i + 1)); done; exit 37",
        );
        wait_until(&terminal, |state| state.text().contains("ready"));
        terminal.resize_with_cell_size(42, 9, DEFAULT_CELL_WIDTH_PX, DEFAULT_CELL_HEIGHT_PX);
        terminal.write_input(b"tcode-term-ok\r".to_vec());
        let response = wait_until(&terminal, |state| {
            state.text().contains("received:tcode-term-ok")
        });
        assert!(response.text().contains("9 42"), "{}", response.text());
        terminal.write_input(b"continue\r".to_vec());
        let state = wait_until(&terminal, |state| state.exited);
        assert_eq!(state.exit_code, Some(37), "{}", state.text());
        assert_eq!((state.cols, state.screen_lines), (42, 9));
        assert!(state.text().contains("output-5000"), "{}", state.text());
    }

    #[cfg(unix)]
    #[test]
    fn pty_kill_emits_exit_data_event() {
        let pty = PtyHandle::spawn_command(
            std::env::temp_dir(),
            "/bin/sh".to_string(),
            vec!["-c".to_string(), "sleep 10".to_string()],
            "sh".to_string(),
        )
        .unwrap();
        let events = pty.events();
        pty.kill().unwrap();
        loop {
            match events.recv_blocking() {
                Ok(PtyEvent::Exited { exit_code }) => {
                    assert_eq!(exit_code, None, "SIGHUP is not a normal exit code");
                    break;
                }
                Ok(PtyEvent::Output(_) | PtyEvent::ProcessInfoChanged { .. }) => {}
                Err(_) => panic!("PTY event stream closed before kill exit"),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn compatibility_events_cover_consumed_intents() {
        let terminal = command("printf '\\033]2;wire-title\\007\\007\\033]52;c;dGNvZGU=\\007'");
        let events = terminal.events();
        let mut emitted = Vec::new();
        while !emitted.contains(&TermEvent::Bell)
            || !emitted.contains(&TermEvent::Exited)
            || !emitted.contains(&TermEvent::Wakeup)
            || !emitted.contains(&TermEvent::ClipboardStore {
                kind: ClipboardType::Clipboard,
                text: "tcode".into(),
            })
        {
            match events.recv_blocking() {
                Ok(event) => emitted.push(event),
                Err(_) => panic!("compatibility event stream closed: {emitted:?}"),
            }
        }
        let state = terminal.grid().peek_with_history();
        assert_eq!(state.title, "wire-title");
        assert!(state.exited);
    }

    #[cfg(unix)]
    #[test]
    fn forwards_primary_device_attribute_response_to_pty() {
        let terminal = command(
            "saved=$(stty -g); stty raw -echo; printf '\\033[c'; response=$(dd bs=1 count=16 2>/dev/null); stty \"$saved\"; printf '%s' \"$response\" | od -An -tx1; printf '\\n'",
        );
        let state = wait_until(&terminal, |state| {
            let text = state.text();
            let fields = text.split_whitespace().collect::<Vec<_>>();
            state.exited
                && fields.windows(16).any(|window| {
                    window
                        == [
                            "1b", "5b", "3f", "36", "32", "3b", "34", "3b", "36", "3b", "32", "32",
                            "3b", "35", "32", "63",
                        ]
                })
        });
        assert_eq!(state.exit_code, Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn tracks_real_pty_foreground_cwd() {
        let terminal = Terminal::spawn_command(
            PathBuf::from("/"),
            "/bin/sh".into(),
            vec![
                "-c".into(),
                "stty -echo; printf 'ready\\n'; read proceed; cd /tmp; printf 'moved\\n'; read finish"
                    .into(),
            ],
            "sh".into(),
        )
        .unwrap();
        wait_until(&terminal, |state| state.text().contains("ready"));
        assert_eq!(terminal.working_directory(), PathBuf::from("/"));
        terminal.write_input(b"continue\r".to_vec());
        wait_until(&terminal, |state| state.text().contains("moved"));
        let expected = std::fs::canonicalize("/tmp").unwrap();
        let events = terminal.events();
        while terminal.working_directory() != expected {
            events.recv_blocking().expect("the terminal is open");
        }
        terminal.write_input(b"finish\r".to_vec());
        assert_eq!(
            wait_until(&terminal, |state| state.exited).exit_code,
            Some(0)
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_rejects_invalid_spawn_without_hanging() {
        let executable = std::env::current_exe().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for (cwd, program) in [
                (executable.clone(), "cmd.exe".to_string()),
                (executable.join("missing-project"), "cmd.exe".to_string()),
                (
                    std::env::temp_dir(),
                    executable
                        .join("missing-shell.exe")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ] {
                let result = Terminal::spawn_command(cwd, program, vec![], "cmd".into());
                sender.send(result.is_err()).unwrap();
            }
        });
        for _ in 0..3 {
            assert!(receiver.recv().expect("PTY spawn did not return"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_kills_child_with_pending_input() {
        let terminal = command("echo tcode-ready & ping -n 30 127.0.0.1 >nul");
        wait_until(&terminal, |state| state.text().contains("tcode-ready"));
        terminal.write_input(vec![b'x'; 1024 * 1024]);
        terminal.kill();
        let state = wait_until(&terminal, |state| state.exited);
        assert_eq!(state.exit_code, Some(1));
    }
}
