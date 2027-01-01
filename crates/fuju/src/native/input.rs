//! Reconcile an asynchronous input connection with the focused Rust client.
use crate::*;

#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub(crate) enum Update {
    Edit(i64, Option<TextEdit>),
    Enter(i64),
    #[cfg(any(test, target_os = "ios", target_os = "android"))]
    Paste(i64, Option<String>),
    #[cfg(target_os = "android")]
    Insets([i32; 4]),
    #[cfg(target_os = "android")]
    SafeArea([i32; 4]),
}

#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub(super) fn purpose(value: InputPurpose) -> i32 {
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

#[derive(Default)]
pub(super) struct InputMirror {
    pub session: i64,
    #[cfg(target_os = "android")]
    pub safe_area: Option<[i32; 4]>,
    pub current: Option<(NodeId, TextInputState)>,
    rejected: bool,
}

fn client(app: &App) -> Option<(NodeId, TextInputState)> {
    let focus = app.focused()?;
    if !app.window_info().focused {
        return None;
    }
    let state = app.text_input(focus)?;
    (!state.options.read_only).then_some((focus, state))
}

impl InputMirror {
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    pub fn receive(&mut self, app: &mut App, update: Update) {
        match update {
            Update::Edit(session, edit) => self.edit(app, session, edit),
            #[cfg(any(test, target_os = "ios", target_os = "android"))]
            Update::Paste(session, text) => {
                app.flush();
                if self.accepts(app, session)
                    && !app.event(Event::TextCommand(TextCommand::Paste))
                    && self.accepts(app, session)
                    && let Some(text) = text
                {
                    app.event(Event::Paste(text));
                }
            }
            Update::Enter(session) => {
                app.flush();
                if !self.accepts(app, session) {
                    return;
                }
                let Some((id, state)) = &self.current else {
                    return;
                };
                if state.marked.is_some() {
                    return;
                }
                let mut input = KeyInput::press("Enter", Modifiers::default());
                let key = state.options.effective_return_key(state.multiline);
                input.ime_action = (key != ReturnKey::Newline).then_some(key);
                app.key_input(input.clone());
                if app.focused() == Some(*id) {
                    input.down = false;
                    app.key_input(input);
                }
            }
            #[cfg(target_os = "android")]
            Update::SafeArea(edges) => self.safe_area = Some(edges),
            #[cfg(target_os = "android")]
            Update::Insets([left, top, right, bottom]) => {
                app.update_window(|info| {
                    let px = |n: i32| (n as f32 / info.scale).max(0.);
                    info.keyboard = Edges {
                        left: px(left),
                        top: px(top),
                        right: px(right),
                        bottom: px(bottom),
                    };
                });
                app.flush();
            }
        }
    }

    /// Only an external change or a rejected operation replaces the input
    /// connection. An accepted edit may already have a successor in flight.
    pub fn refresh(&mut self, app: &App) -> bool {
        if !self.rejected && self.matches_client(app) {
            return false;
        }
        self.rejected = false;
        self.current = client(app);
        self.session += 1;
        true
    }
    fn matches_client(&self, app: &App) -> bool {
        // A frame that only moves the caret or scrolls the field must not
        // allocate a second copy of the whole editing buffer.
        if let Some((id, state)) = &self.current {
            if app.focused() != Some(*id) || !app.window_info().focused {
                return false;
            }
            let t = app.tree.borrow();
            let Some(node) = t.nodes.get(*id).filter(|n| n.layout.visible) else {
                return false;
            };
            if let Some(e) = &node.editor {
                let e = e.borrow();
                return e.options == state.options
                    && e.multiline == state.multiline
                    && e.presented_selection() == state.selection
                    && e.marked_range() == state.marked
                    && e.presented().as_ref() == state.text.as_ref();
            }
        }
        self.current == client(app)
    }
    pub fn accepts(&self, app: &App, session: i64) -> bool {
        !self.rejected
            && self.session == session
            && self.current.is_some()
            && self.matches_client(app)
    }
    pub fn edit(&mut self, app: &mut App, session: i64, edit: Option<TextEdit>) {
        app.flush();
        if !self.accepts(app, session) {
            return;
        }
        self.rejected = true;
        if let Some((id, state)) = &mut self.current
            && let Some(change) = edit
            && app.apply_edit(*id, change.clone())
            && let TextEdit::Buffer {
                text,
                selection,
                marked,
            } = change
        {
            state.text = text.into();
            state.selection = selection;
            state.marked = marked;
            // If an application reformats its value, refresh must send the
            // authoritative state before another input from this session.
            self.rejected = !self.matches_client(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    #[test]
    fn a_software_action_sees_the_committed_buffer_and_never_inserts_a_newline() {
        let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut app = App::new(move |ui| {
            let draft = ui.state(String::new());
            ui.text_field(draft)
                .test_id("draft")
                .multiline()
                .field_options(FieldOptions {
                    return_key: ReturnKey::Send,
                    ..Default::default()
                })
                .on_event(move |cx, e| {
                    if matches!(e, Event::Key { down: true, .. }) {
                        let action = cx.key_input().unwrap().ime_action;
                        observed.borrow_mut().push((action, draft.cloned(cx)));
                    }
                    false
                });
        });
        let id = app.find("draft").unwrap();
        app.focus(Some(id));
        let mut mirror = InputMirror::default();
        assert!(mirror.refresh(&app));
        let s = mirror.session;
        let edit = |mark| Update::Edit(s, TextEdit::buffer_from_utf16("拼".into(), 1, 1, mark));
        mirror.receive(&mut app, edit(Some(0..1)));
        mirror.receive(&mut app, Update::Enter(s));
        mirror.receive(&mut app, edit(None));
        mirror.receive(&mut app, Update::Enter(s));
        assert_eq!(
            &*actions.borrow(),
            &[(Some(ReturnKey::Send), "拼".to_string())]
        );
        assert_eq!(app.field(id).unwrap().text, "拼");
        app.key_input(KeyInput::press("Enter", Modifiers::default()));
        assert_eq!(app.field(id).unwrap().text, "拼\n");
    }
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    #[test]
    fn paste_falls_back_to_the_editor_only_if_the_same_selection_is_still_current() {
        let mut app = App::new(|ui| {
            let draft = ui.state(String::new());
            let mut count = 0;
            ui.text_field(draft).test_id("draft").on_paste(move |cx| {
                count += 1;
                if count == 2 {
                    draft.set(cx, "replaced".to_owned());
                }
                count == 1
            });
        });
        let id = app.find("draft").unwrap();
        app.focus(Some(id));
        let mut mirror = InputMirror::default();
        mirror.refresh(&app);
        let session = mirror.session;
        let paste = |s| Update::Paste(s, Some("plain".to_owned()));
        mirror.receive(&mut app, paste(session));
        assert_eq!(app.field(id).unwrap().text, "");
        mirror.receive(&mut app, paste(session));
        assert_eq!(app.field(id).unwrap().text, "replaced");
        assert!(mirror.refresh(&app));
        mirror.receive(&mut app, paste(session));
        assert_eq!(app.field(id).unwrap().text, "replaced");
        mirror.receive(&mut app, paste(mirror.session));
        assert!(app.field(id).unwrap().text.contains("plain"));
    }
    #[test]
    fn queued_edits_survive_a_round_trip_but_not_a_correction_or_focus_change() {
        let mut app = App::new(|ui| {
            let first = ui.state(String::new());
            let second = ui.state("ok".to_owned());
            ui.text_field(first)
                .test_id("a")
                .filter_edit(|s| !s.contains('!'));
            ui.text_field(second).test_id("b");
        });
        let a = app.find("a").unwrap();
        let b = app.find("b").unwrap();
        app.focus(Some(a));
        let mut mirror = InputMirror::default();
        assert!(mirror.refresh(&app));
        let one = mirror.session;
        let edit = |s: &str| TextEdit::buffer_from_utf16(s.into(), s.len(), s.len(), None);
        mirror.edit(&mut app, one, edit("o"));
        mirror.edit(&mut app, one, edit("ok"));
        assert!(!mirror.refresh(&app));
        mirror.edit(&mut app, one, edit("ok!"));
        mirror.edit(&mut app, one, edit("late"));
        assert!(mirror.refresh(&app));
        assert_eq!(app.field(a).unwrap().text, "ok");
        let two = mirror.session;
        assert_ne!(two, one);
        app.focus(Some(b));
        mirror.edit(&mut app, two, edit("wrong window"));
        assert!(mirror.refresh(&app));
        assert_eq!(app.field(b).unwrap().text, "ok");
        assert_eq!(mirror.current.unwrap().0, b);
    }
}
