//! Native input stays in the browser. A report is relative to the last server
//! text the browser has read. The browser replays unacknowledged edits after
//! receiving a newer text, so stale reports must not be applied twice.
use super::wire::{Bytes, Callback, WINDOW, byte_offset, family, invalid};
use crate::{App, Field, InputPurpose, NodeId, TextAlign};
use std::{collections::HashMap, io};

#[derive(Default)]
pub(super) struct Fields {
    entries: HashMap<NodeId, Entry>,
    next: i32,
    pub seen: i32,
}

struct Entry {
    id: i32,
    present: bool,
    focused: bool,
    version: i32,
    field: Field,
    // While composing, the browser owns the displayed draft. The model only
    // gets the committed edit. Never echo an intermediate spelling into an IME.
    composition_base: Option<String>,
    shortcuts: Vec<crate::Shortcut>,
    shortcut_version: i32,
}

impl Fields {
    pub fn place(&mut self, node: NodeId, f: &Field, focused: bool, out: &mut Vec<Bytes>) -> i32 {
        let entry = self.entries.entry(node).or_insert_with(|| {
            self.next += 1;
            let id = self.next;
            let mut m = Bytes::message(20, id);
            m.int(WINDOW);
            m.int(WINDOW);
            out.push(m);
            style(id, f, out);
            Entry {
                id,
                present: false,
                focused: false,
                version: 0,
                field: f.clone(),
                composition_base: None,
                shortcuts: Vec::new(),
                shortcut_version: 0,
            }
        });
        entry.present = true;
        let old = &entry.field;
        if old.font != f.font
            || old.color != f.color
            || old.options != f.options
            || old.line_height != f.line_height
            || old.align != f.align
            || old.rtl != f.rtl
            || old.multiline != f.multiline
            || old.disabled != f.disabled
            || old.reports_paste != f.reports_paste
        {
            style(entry.id, f, out);
        }
        if entry.composition_base.as_deref() != Some(f.text.as_str()) {
            if entry.version == 0 || entry.field.text != f.text || entry.composition_base.is_some()
            {
                entry.replace_from_model(f, self.seen, out)
            } else if old.selection != f.selection || old.reversed != f.reversed {
                send_selection(entry.id, f, self.seen, out);
            }
            entry.field.clone_from(f);
        }
        entry.focus(focused, self.seen, out);
        entry.id
    }

    pub fn empty(&self, node: NodeId) -> bool {
        self.entries
            .get(&node)
            .is_some_and(|e| e.field.text.is_empty())
    }

    pub fn id(&self, node: NodeId) -> Option<i32> {
        self.entries.get(&node).map(|e| e.id)
    }

    // An editable DOM field has to decide whether to insert a character
    // before it can wait for Rust. Only declared captures may stop its edit.
    pub fn sync_shortcuts(&mut self, app: &App, out: &mut Vec<Bytes>) {
        for (&node, entry) in &mut self.entries {
            let shortcuts = app.captured_shortcuts(node);
            if shortcuts == entry.shortcuts {
                continue;
            }
            entry.shortcuts = shortcuts;
            entry.shortcut_version = entry.shortcut_version.checked_add(1).unwrap_or(1);
            let mut msg = Bytes::message(129, entry.id);
            msg.int(entry.shortcut_version);
            msg.int(entry.shortcuts.len() as i32);
            for shortcut in &entry.shortcuts {
                let m = shortcut.resolved_modifiers(app.editing_convention());
                msg.byte(
                    u8::from(m.shift)
                        | (u8::from(m.ctrl) << 1)
                        | (u8::from(m.alt) << 2)
                        | (u8::from(m.meta) << 3),
                );
                use crate::KeyMatch::*;
                let (physical, name) = match &shortcut.key {
                    Logical(s) | Unmodified(s) => (false, s),
                    Physical(s) => (true, s),
                };
                msg.byte(physical.into());
                msg.string(name);
            }
            out.push(msg);
        }
    }

    pub fn accepts_shortcut(
        &self,
        app: &App,
        node: NodeId,
        version: i32,
        key: &crate::KeyInput,
    ) -> bool {
        self.entries.get(&node).is_some_and(|e| {
            e.shortcut_version == version
                && e.composition_base.is_none()
                && e.shortcuts
                    .iter()
                    .any(|shortcut| shortcut.matches_press(key, app.editing_convention()))
                && e.shortcuts == app.captured_shortcuts(node)
        })
    }

    pub fn finish(&mut self, out: &mut Vec<Bytes>) {
        self.entries.retain(|_, e| {
            if !e.present {
                out.push(Bytes::message(25, e.id));
            }
            std::mem::take(&mut e.present)
        });
    }
    pub fn sync_focus(&mut self, focus: Option<NodeId>, out: &mut Vec<Bytes>) {
        for (node, e) in &mut self.entries {
            e.focus(focus == Some(*node), self.seen, out);
        }
    }

    pub fn report(
        &mut self,
        app: &mut App,
        c: &Callback,
        out: &mut Vec<Bytes>,
    ) -> io::Result<bool> {
        let [id, kind, a, b, len, number, version] = c.args[..] else {
            return Err(invalid());
        };
        let kind = kind as i32;
        if !(0..=4).contains(&kind)
            || c.strings.len() != usize::from(kind == 0)
            || number as i32 <= self.seen
        {
            return Err(invalid());
        }
        let previous = self.seen;
        self.seen = number as i32;
        let Some((&node, e)) = self.entries.iter_mut().find(|(_, e)| e.id == id as i32) else {
            return Ok(false);
        };
        if kind == 2 {
            e.focused = a != 0.;
            if e.focused {
                app.focus(Some(node))
            } else if app.focused() == Some(node) {
                app.focus(None)
            }
            self.sync_focus(app.focused(), out);
            return Ok(false);
        }
        // A preceding key (for example Enter to submit) may have rewritten
        // the model before the next frame. Publish it as of the previous
        // report so the client can replay what was typed in the meantime.
        app.flush();
        let Some(current) = app.field(node) else {
            return Ok(false);
        };
        // A paste carries no offsets into a particular text version. It
        // still belongs to this focused editor, never to a replacement.
        if kind == 4 {
            return Ok(current.reports_paste
                && !current.disabled
                && app.focused() == Some(node)
                && e.composition_base.is_none());
        }
        if current.text
            != e.composition_base
                .as_ref()
                .unwrap_or(&e.field.text)
                .as_str()
        {
            e.replace_from_model(&current, previous, out);
            e.field = current;
        }
        if e.version != version as i32 {
            return Ok(false);
        }
        if a < 0. || b < 0. {
            return Err(invalid());
        }
        if kind == 3 {
            if a != 0. {
                e.composition_base = Some(e.field.text.clone());
                return Ok(false);
            }
            e.composition_base = None;
        } else if kind == 0 {
            if len != c.strings[0].len() as f64 {
                return Err(invalid());
            }
            // The browser diffs UTF-16. Two emoji can have the same first
            // surrogate, so decoding the insertion on its own would corrupt it.
            replace(&mut e.field, a as usize, b as usize, &c.strings[0])?;
        } else {
            let anchor = byte_offset(&e.field.text, a as usize).ok_or_else(invalid)?;
            let caret = byte_offset(&e.field.text, b as usize).ok_or_else(invalid)?;
            e.field.selection = anchor.min(caret)..anchor.max(caret);
            e.field.reversed = caret < anchor;
        }
        if e.composition_base.is_none() && !app.edit(node, e.field.text.clone(), directed(&e.field))
        {
            if kind == 0 {
                e.version += 1;
                let mut refused = Bytes::message(27, e.id);
                refused.int(e.version);
                refused.int(self.seen);
                out.push(refused);
                if let Some(f) = app.field(node) {
                    e.field = f;
                }
            } else if let Some(f) = app.field(node) {
                // Force a fresh authoritative text after a rejected composition.
                if kind == 3 || f.text != e.field.text {
                    e.replace_from_model(&f, self.seen, out);
                } else {
                    send_selection(e.id, &f, self.seen, out);
                }
                e.field = f;
            }
        }
        Ok(false)
    }
}

impl Entry {
    fn replace_from_model(&mut self, f: &Field, seen: i32, out: &mut Vec<Bytes>) {
        self.composition_base = None;
        self.version += 1;
        let mut m = Bytes::message(22, self.id);
        m.int(self.version);
        m.int(seen);
        m.text(&f.text);
        out.push(m);
        send_selection(self.id, f, seen, out);
    }
    fn focus(&mut self, focus: bool, seen: i32, out: &mut Vec<Bytes>) {
        if self.focused == focus {
            return;
        }
        self.focused = focus;
        let mut m = Bytes::message(24, self.id);
        m.int(seen);
        m.byte(focus.into());
        out.push(m);
    }
}

fn directed(f: &Field) -> std::ops::Range<usize> {
    if f.reversed {
        f.selection.end..f.selection.start
    } else {
        f.selection.clone()
    }
}
fn send_selection(id: i32, field: &Field, seen: i32, out: &mut Vec<Bytes>) {
    let mut m = Bytes::message(23, id);
    m.int(seen);
    let range = directed(field);
    for pos in [range.start, range.end] {
        m.int(field.text[..pos].encode_utf16().count() as i32);
    }
    out.push(m);
}

fn replace(f: &mut Field, start: usize, removed: usize, insert: &[u16]) -> io::Result<()> {
    let end = start.checked_add(removed).ok_or_else(invalid)?;
    let mut text = f.text.encode_utf16().collect::<Vec<_>>();
    if end > text.len() {
        return Err(invalid());
    }
    text.splice(start..end, insert.iter().copied());
    f.text = String::from_utf16(&text).map_err(|_| invalid())?;
    let p = byte_offset(&f.text, start + insert.len()).ok_or_else(invalid)?;
    f.selection = p..p;
    f.reversed = false;
    Ok(())
}

pub(super) fn purpose(value: InputPurpose) -> u8 {
    match value {
        InputPurpose::Text => 0,
        InputPurpose::Terminal => 1,
        InputPurpose::Password => 2,
        InputPurpose::Decimal => 3,
        InputPurpose::Telephone => 4,
        InputPurpose::Email => 5,
        InputPurpose::Url => 6,
        InputPurpose::Search => 7,
    }
}

fn style(id: i32, f: &Field, out: &mut Vec<Bytes>) {
    let mut m = Bytes::message(21, id);
    m.byte(purpose(f.options.purpose));
    let flags = (if f.disabled { 0 } else { 8 })
        | (if f.multiline { 3 } else { 0 })
        | (if f.options.read_only { 4 } else { 0 })
        | (if f.rtl { 16 } else { 0 })
        | (if f.font.italic { 32 } else { 0 })
        | (if f.reports_paste { 256 } else { 0 })
        | (if f.options.allows_autocorrect() {
            512
        } else {
            0
        })
        | ((f.options.effective_return_key(f.multiline) as u16) << 10);
    m.short(flags);
    m.int(f.options.max_length.min(i32::MAX as u32) as i32);
    m.short(f.font.weight);
    let rgba = |c: crate::Color| i32::from_be_bytes([c.r, c.g, c.b, c.a]);
    m.int(rgba(f.color));
    m.int(rgba(f.options.selection_color));
    m.int(rgba(f.options.caret_color.unwrap_or(f.color)));
    m.byte(match f.align {
        TextAlign::Center => 1,
        TextAlign::Right => 2,
        TextAlign::End if !f.rtl => 2,
        _ => 0,
    });
    m.floats([f.font.size, f.line_height, 0.]);
    m.string(&family(&f.font));
    m.string("");
    m.string(&super::wire::features(&f.font));
    m.string("");
    out.push(m);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Font, Rect};

    #[test]
    fn edit_whose_unchanged_prefix_ends_in_a_high_surrogate() {
        let mut f = Field {
            reports_paste: false,
            reversed: false,
            options: Default::default(),
            rtl: false,
            align: TextAlign::Start,
            line_height: 17.,
            text: "a😀b".into(),
            selection: 0..0,
            bounds: Rect::default(),
            multiline: false,
            disabled: false,
            clip: Rect::default(),
            clips: Default::default(),
            transform: Default::default(),
            local_bounds: Default::default(),
            opacity: 1.,
            placeholder: String::new(),
            font: Font::default(),
            color: Color::BLACK,
        };
        replace(&mut f, 2, 1, &[0xde01]).unwrap();
        assert_eq!(f.text, "a😁b");
        assert_eq!(f.selection, 5..5);
        assert!(replace(&mut f, 2, 1, &[]).is_err());
        assert_eq!(f.text, "a😁b");
    }
}
