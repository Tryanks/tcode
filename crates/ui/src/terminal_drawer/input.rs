use super::*;
use fuju::{Editor, Event, TextEdit, TextInputState, TextSelection};
use std::cell::Cell;

pub(super) struct TerminalInput {
    pub terminal: Option<u64>,
    pub state: TextInputState,
    pub bounds: Rc<Cell<Rect>>,
    pub grids: Rc<RefCell<HashMap<u64, GridGeometry>>>,
    pub cursor: Option<(usize, usize)>,
}

impl fuju::Element for TerminalInput {
    fn text_input(&self) -> Option<TextInputState> {
        self.terminal.map(|_| self.state.clone())
    }

    fn caret(&self) -> Option<Rect> {
        let grids = self.grids.borrow();
        let grid = grids.get(&self.terminal?)?;
        let (row, col) = self.cursor.unwrap_or_default();
        let prefix = &self.state.text[..self.state.selection.cursor];
        let cells = unicode_width::UnicodeWidthStr::width(prefix);
        let x = (col + cells).min(grid.cols.saturating_sub(1)) as f32 * grid.cell_width;
        let offset = grid.bounds.origin() - self.bounds.get().origin();
        Some(Rect::new(
            offset.x + x,
            offset.y + row as f32 * grid.cell_height,
            grid.cell_width,
            grid.cell_height,
        ))
    }
}

impl MarkedText {
    pub(super) fn new(terminal_id: u64) -> Self {
        let mut editor = Editor::default();
        editor.options.purpose = fuju::InputPurpose::Terminal;
        editor.multiline = true;
        Self {
            terminal_id,
            editor,
        }
    }
}

impl TerminalDrawer {
    pub(super) fn terminal_event(&mut self, id: u64, event: &Event, cx: &mut ModelCx<Self>) {
        let edit = match event {
            Event::Paste(text) => {
                self.paste_to_terminal(id, text, cx);
                cx.stop_propagation();
                return;
            }
            Event::Text(text) => TextEdit::Replace {
                range: None,
                text: text.clone(),
            },
            Event::Preedit { text, selection } => TextEdit::Mark {
                range: None,
                text: text.clone(),
                selection: selection
                    .as_ref()
                    .map(|range| TextSelection::new(range.start, range.end)),
            },
            Event::Edit(edit) => edit.clone(),
            Event::Focus(false) => {
                if self.marked_text.take().is_some() {
                    cx.changed();
                }
                return;
            }
            Event::Copy => {
                if let Some(selected) = self.current(cx).and_then(|t| t.selected_text()) {
                    cx.copy_text(selected.text);
                    cx.stop_propagation();
                }
                return;
            }
            _ => return,
        };
        let mut marked = self
            .marked_text
            .take()
            .filter(|m| m.terminal_id == id)
            .unwrap_or_else(|| MarkedText::new(id));
        let accepted = marked.editor.apply(&edit);
        if marked.editor.is_composing() {
            self.marked_text = Some(marked);
        } else if accepted && !marked.editor.text().is_empty() {
            self.restart_blink(cx);
            self.bell_tabs.remove(&id);
            self.send_committed_text(id, marked.editor.text(), cx);
        }
        if accepted {
            cx.stop_propagation();
        }
        cx.changed();
    }
}

pub(super) fn terminal_clipboard_shortcut(
    key: &str,
    modifiers: fuju::Modifiers,
    use_platform_modifier: bool,
) -> Option<ClipboardShortcut> {
    let chord = if use_platform_modifier {
        modifiers.meta && !modifiers.ctrl && !modifiers.shift
    } else {
        modifiers.ctrl && modifiers.shift && !modifiers.meta
    };
    if !chord || modifiers.alt {
        return None;
    }
    match key.to_ascii_lowercase().as_str() {
        "c" => Some(ClipboardShortcut::Copy),
        "v" => Some(ClipboardShortcut::Paste),
        _ => None,
    }
}

pub(super) fn terminal_link_modifier(
    modifiers: fuju::Modifiers,
    use_platform_modifier: bool,
) -> bool {
    if use_platform_modifier {
        modifiers.meta
    } else {
        modifiers.ctrl
    }
}

pub(super) fn prepare_terminal_paste(text: &str, bracketed_paste: bool) -> String {
    if bracketed_paste {
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r")
    }
}

pub(super) fn terminal_key_bytes(
    keystroke: &fuju::KeyInput,
    mode: Mode,
    keyboard_mode: tcode_protocol::terminal::KeyboardModes,
    modify_other_keys: Option<u8>,
) -> Option<Vec<u8>> {
    let logical = if keystroke.modifiers.alt || keystroke.modifiers.ctrl {
        keystroke.unmodified.as_deref().unwrap_or(&keystroke.key)
    } else {
        &keystroke.key
    };
    let key = match logical {
        " " => "space".to_owned(),
        "Meta" => "super".to_owned(),
        other => other
            .strip_prefix("Arrow")
            .unwrap_or(other)
            .to_ascii_lowercase(),
    };
    mappings::key_bytes(
        &key,
        term_modifiers(keystroke.modifiers),
        mode,
        keyboard_mode,
        modify_other_keys,
        true,
    )
}

pub(super) fn term_modifiers(modifiers: fuju::Modifiers) -> TermModifiers {
    TermModifiers {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.ctrl,
        platform: modifiers.meta,
    }
}

pub(super) fn term_mouse_button(button: PointerButton) -> Option<TermPointerButton> {
    match button {
        PointerButton::Primary => Some(TermPointerButton::Left),
        PointerButton::Middle => Some(TermPointerButton::Middle),
        PointerButton::Secondary => Some(TermPointerButton::Right),
        _ => None,
    }
}

pub(super) fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}
