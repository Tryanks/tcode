//! An application owns all of its visual components.
use fuju::prelude::*;

const INK: Color = Color::hex(0x162f29);
const ACCENT: Color = Color::hex(0x25644d);
const PALE: Color = Color::hex(0xf1f5ee);
const EDGE: Color = Color::hex(0xd8e1d9);

#[derive(Clone, PartialEq)]
struct Note {
    id: u64,
    title: String,
    picked: bool,
}

fn action(ui: &mut Ui, title: &str, click: impl FnMut(&mut Cx) + 'static) {
    ui.row(|ui| {
        ui.text(title);
    })
    .padding_xy(18., 12.)
    .radius(8.)
    .background(ACCENT)
    .hover(Color::hex(0x30775a))
    .pressed(INK)
    .color(Color::WHITE)
    .on_activate(click)
    .name(title);
}
fn submit(cx: &mut Cx, notes: State<Vec<Note>>, draft: State<String>) {
    let title = draft.with(cx, |s| s.trim().to_owned());
    if title.is_empty() {
        return;
    }
    notes.update(cx, |rows| {
        let id = rows.first().map_or(1, |n| n.id + 1);
        rows.insert(
            0,
            Note {
                id,
                title,
                picked: false,
            },
        );
    });
    draft.set(cx, String::new());
}
pub fn notes(ui: &mut Ui) {
    let list = ui.state(vec![
        Note {
            id: 3,
            title: "Sketch the bend in the river".into(),
            picked: false,
        },
        Note {
            id: 2,
            title: "Record the dawn chorus".into(),
            picked: false,
        },
        Note {
            id: 1,
            title: "Mark the trailhead".into(),
            picked: true,
        },
    ]);
    let draft = ui.state(String::new());
    ui.column(|ui| {
        ui.text("FIELD NOTES").color(ACCENT).font_size(12.);
        ui.text("Weekend walk").font_size(32.);
        ui.row(|ui| {
            ui.text_field(draft)
                .grow()
                .placeholder("Add a note")
                .name("New note")
                .padding(12.)
                .radius(8.)
                .background(Color::WHITE)
                .border(1., EDGE)
                .on_event(move |cx, event| {
                    if matches!(event,Event::Key{key,down:true,..} if key=="Enter") {
                        submit(cx, list, draft);
                        true
                    } else {
                        false
                    }
                });
            action(ui, "Add", move |cx| submit(cx, list, draft));
        })
        .gap(10.);
        ui.text(list.select(|items| {
            format!(
                "{} of {} complete",
                items.iter().filter(|n| n.picked).count(),
                items.len()
            )
        }))
        .font_size(13.)
        .color(ACCENT);
        ui.scroll(|ui| {
            ui.each_by(
                list,
                |item| item.id,
                move |ui, &id, note| {
                    ui.row(|ui| {
                        ui.text(note.select(|n| if n.picked { "✓" } else { "○" }))
                            .color(ACCENT)
                            .width(22.);
                        ui.text(note.select(|n| n.title.clone())).wrap().grow();
                    })
                    .on_activate(move |cx| {
                        list.update(cx, |items| {
                            if let Some(item) = items.iter_mut().find(|n| n.id == id) {
                                item.picked = !item.picked;
                            }
                        })
                    })
                    .role(Role::CheckBox)
                    .name(note.select(|n| n.title.clone()))
                    .selected(note.select(|n| n.picked))
                    .padding(16.)
                    .radius(10.)
                    .background(Color::WHITE)
                    .hover(Color::hex(0xf9fcf8))
                    .border(1., EDGE);
                },
            );
        })
        .gap(8.)
        .grow();
    })
    .fill()
    .padding(24.)
    .gap(16.)
    .color(INK)
    .background(PALE);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_submission_updates_the_existing_view() {
        let mut app = App::new(notes);
        app.flush();
        let field = app
            .semantics()
            .into_iter()
            .find(|n| n.role == Role::TextInput)
            .unwrap()
            .id;
        app.focus(Some(field));
        app.event(Event::Text("In the woods".into()));
        app.event(Event::Key {
            key: "Enter".into(),
            down: true,
            modifiers: Default::default(),
            repeat: false,
        });
        let first = app
            .semantics()
            .into_iter()
            .find(|n| n.role == Role::CheckBox)
            .unwrap();
        assert_eq!(first.name, "In the woods");
        assert_eq!(app.field(field).unwrap().text, "");
        app.activate(first.id);
        assert!(app.semantics().iter().any(|n| n.name == "2 of 4 complete"));
    }
}
