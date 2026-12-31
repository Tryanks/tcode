//! Reconcile an asynchronous input connection with the focused Rust client.
use crate::*;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) enum Update {
    Edit(i64, Option<TextEdit>),
    Enter(i64),
    #[cfg(target_os = "android")]
    Insets([i32; 4]),
}

#[cfg(any(target_os = "ios", target_os = "android"))]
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
    #[cfg(any(target_os = "ios", target_os = "android"))]
    pub fn receive(&mut self, app: &mut App, update: Update) {
        match update {
            Update::Edit(session, edit) => self.edit(app, session, edit),
            Update::Enter(session) => {
                app.flush();
                if self.accepts(app, session) {
                    for down in [true, false] {
                        app.event(Event::Key {
                            key: "Enter".into(),
                            modifiers: Modifiers::default(),
                            down,
                            repeat: false,
                        });
                    }
                }
            }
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
        let next = client(app);
        if !self.rejected && self.current == next {
            return false;
        }
        self.rejected = false;
        self.current = next;
        self.session += 1;
        true
    }
    pub fn accepts(&self, app: &App, session: i64) -> bool {
        !self.rejected
            && self.session == session
            && self.current.is_some()
            && self.current == client(app)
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
            self.rejected = self.current != client(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
