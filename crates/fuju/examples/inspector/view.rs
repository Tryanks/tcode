use super::model::{Inspector, Request, Selection};
use fuju::prelude::*;

const INK: Color = Color::hex(0x142338);
const SOFT: Color = Color::hex(0x51677b);
const HAIRLINE: Color = Color::hex(0xdce4ea);
const TINT: Color = Color::hex(0xf3f6f9);
const ACCENT: Color = Color::hex(0x2759ab);
const SELECTED: Color = Color::hex(0xe3eefa);
const ERROR: Color = Color::hex(0xb13737);
const SUCCESS: Color = Color::hex(0x137259);

fn font(size: f32, weight: u16) -> Font {
    Font {
        size,
        weight,
        ..Font::default()
    }
    .with_features([FontFeature::TABULAR_NUMBERS])
}

fn control<'a>(
    ui: &'a mut Ui,
    label: impl TextInput,
    press: impl FnMut(&mut Cx) + 'static,
) -> View<'a> {
    ui.text(label)
        .font(font(13., 600))
        .padding_xy(12., 9.)
        .color(ACCENT)
        .background(TINT)
        .hover(SELECTED)
        .pressed(HAIRLINE)
        .radius(7.)
        .on_activate(press)
}

pub fn mount(ui: &mut Ui, model: Inspector) {
    let info = ui.window().info();
    let compact = ui.memo(move |rx| info.get(rx).size.width < 740.);
    let mut search = None;
    ui.row(|ui| {
        ui.column(|ui| {
            ui.row(|ui| {
                ui.text("Requests").font(font(21., 700));
                ui.spacer();
                let full = ui.memo(move |rx| model.full(rx));
                control(
                    ui,
                    bind(move |rx| {
                        if full.get(rx) {
                            "Log full"
                        } else if model.live.get(rx) {
                            "Pause"
                        } else {
                            "Stream"
                        }
                    }),
                    move |cx| model.live.update(cx, |v| *v = !*v),
                )
                .test_id("live")
                .enabled(full.select(|&b| !b))
                .name("Stream sample requests")
                .selected(model.live);
            })
            .center()
            .gap(8.);
            ui.row(|ui| {
                search = Some(
                    ui.text_field(model.query)
                        .name("Filter paths")
                        .test_id("filter")
                        .placeholder("Filter paths")
                        .grow()
                        .background(Color::WHITE)
                        .border(1., HAIRLINE)
                        .radius(7.)
                        .padding(10.)
                        .target(),
                );
                control(ui, "Errors", move |cx| {
                    model.errors.update(cx, |v| *v = !*v)
                })
                .test_id("errors")
                .selected(model.errors)
                .background(model.errors.select(|&b| if b { SELECTED } else { TINT }));
            })
            .gap(8.)
            .center();
            let rows = model.rows;
            ui.text(bind(move |rx| match rows.len(rx) {
                0 => "No matches".into(),
                1 => "1 request".into(),
                n => format!("{n} requests"),
            }))
            .font_size(12.)
            .color(SOFT)
            .test_id("count");
            let mut list = ui
                .list(rows, move |ui, &id, row| request_row(ui, model, id, row))
                .estimated_row_height(48.)
                .overscan(90.)
                .follow_tail(true)
                .grow()
                .name("Request log")
                .test_id("requests");
            let target = list.target();
            let info = list.list_info();
            control(ui, "Jump to latest", move |cx| target.follow_tail(cx, true))
                .enabled(info.select(|s| !s.following_tail))
                .opacity(info.select(|s| if s.following_tail { 0.45 } else { 1. }))
                .test_id("latest");
        })
        .padding(16.)
        .gap(12.)
        .grow()
        .visible(bind(move |rx| {
            !compact.get(rx) || model.selection.get(rx).is_none()
        }));
        ui.column(|ui| {
            ui.switch(model.selection, move |ui, selection| {
                if let Some(detail) = *selection {
                    details(ui, model, detail);
                } else {
                    ui.column(|ui| {
                        ui.text("Inspect a request").font(font(20., 600));
                        ui.text("Select a row to review its timing and add a note.")
                            .wrap()
                            .color(SOFT)
                            .text_align(TextAlign::Center);
                    })
                    .grow()
                    .gap(10.)
                    .center()
                    .padding(28.);
                }
            });
        })
        .background(TINT)
        .grow()
        .visible(bind(move |rx| {
            !compact.get(rx) || model.selection.get(rx).is_some()
        }));
    })
    .fill()
    .color(INK)
    .background(Color::WHITE)
    .padding_edges(info.select(|w| {
        let viewport = w.visual_viewport();
        Edges::new(
            viewport.x,
            viewport.y,
            w.size.width - viewport.right(),
            w.size.height - viewport.bottom(),
        )
    }));
    let filter = search.unwrap();
    ui.root()
        .capture_shortcut(Shortcut::primary("f"), move |cx| {
            if compact.get(cx) {
                model.selection.set(cx, None);
            }
            filter.focus(cx);
            filter.edit(cx, TextEdit::SelectAll);
        })
        .on_back(model.selection.select(Option::is_some), move |cx| {
            model.selection.set(cx, None);
        });
}

fn request_row(ui: &mut Ui, model: Inspector, index: usize, row: Read<Request>) {
    let selected = ui.memo(move |rx| model.selection.get(rx).is_some_and(|s| s.index == index));
    ui.row(|ui| {
        ui.text(row.select(|r| r.status.to_string()))
            .width(38.)
            .font(font(13., 700))
            .color(row.select(|r| if r.status >= 400 { ERROR } else { SUCCESS }));
        ui.column(|ui| {
            ui.text(row.select(|r| r.path))
                .line_clamp(1)
                .font(font(14., 550));
            ui.text(bind(move |rx| {
                let tag = match model.notes.item(rx, &index).map(|n| n.get(rx)) {
                    Some(note) if note.dirty(rx) => " · Draft",
                    Some(note) if note.saved.with(rx, |text| !text.is_empty()) => " · Noted",
                    _ => "",
                };
                format!("#{}{tag}", index + 1)
            }))
            .font_size(11.)
            .color(SOFT);
        })
        .gap(2.)
        .grow();
        ui.text(row.select(|r| format!("{} ms", r.elapsed())))
            .color(SOFT)
            .font_size(13.);
    })
    .padding_xy(10., 4.)
    .gap(6.)
    .height(48.)
    .center()
    .radius(7.)
    .name(row.select(move |r| format!("Request {}, {}, status {}", index + 1, r.path, r.status)))
    .test_id(format!("request-{index}"))
    .on_activate(move |cx| model.inspect(cx, index, row.get(cx)))
    .selected(selected)
    .background(selected.select(|&s| if s { SELECTED } else { Color::WHITE }))
    .hover(TINT)
    .pressed(HAIRLINE);
}

fn details(ui: &mut Ui, model: Inspector, detail: Selection) {
    let Selection {
        index,
        request,
        note,
    } = detail;
    let dirty = ui.memo(move |rx| note.dirty(rx));
    ui.row(|ui| {
        control(ui, "Close", move |cx| {
            model.selection.set(cx, None);
        })
        .test_id("close")
        .background(Color::WHITE);
        ui.spacer();
        ui.text(format!("Request #{}", index + 1))
            .font(font(13., 600))
            .color(SOFT);
    })
    .center()
    .padding_xy(18., 12.);
    ui.scroll(|ui| {
        ui.text(request.path)
            .font(font(23., 650))
            .wrap()
            .test_id("path");
        ui.column(|ui| {
            ui.row(|ui| {
                ui.text("Timing").font(font(15., 600));
                ui.spacer();
                ui.text(format!("{} ms", request.elapsed()))
                    .font(font(16., 700));
            })
            .center();
            ui.element(Timing(request))
                .role(Role::Image)
                .name("Time by phase")
                .test_id("timing")
                .height(14.);
            for (i, name) in ["Connect", "Wait", "Transfer"].iter().enumerate() {
                ui.row(|ui| {
                    ui.row(|_| {}).size(9., 9.).background(PHASES[i]).radius(3.);
                    ui.text(*name).color(SOFT);
                    ui.text(format!("{} ms", request.phases[i]))
                        .text_align(TextAlign::Right)
                        .grow();
                })
                .gap(8.)
                .center();
            }
        })
        .background(Color::WHITE)
        .radius(11.)
        .padding(16.)
        .gap(12.);
        ui.column(|ui| {
            ui.row(|ui| {
                ui.text("Review note").font(font(15., 600));
                ui.spacer();
                ui.text(bind(move |rx| {
                    if dirty.get(rx) {
                        "Unsaved changes"
                    } else if note.saved.with(rx, String::is_empty) {
                        ""
                    } else {
                        "Saved in this session"
                    }
                }))
                .font_size(12.)
                .color(SOFT);
            })
            .center();
            ui.editor(note.draft)
                .multiline()
                .name("Review note")
                .test_id("note")
                .placeholder("Write a note for this request")
                .height(116.)
                .padding(10.)
                .border(1., HAIRLINE)
                .radius(7.)
                .capture_shortcut(Shortcut::primary("Enter"), move |cx| note.save(cx));
            ui.row(|ui| {
                control(ui, "Undo", move |cx| note.draft.update(cx, Editor::undo))
                    .enabled(note.draft.select(Editor::can_undo))
                    .test_id("undo");
                ui.spacer();
                control(ui, "Save note", move |cx| note.save(cx))
                    .test_id("save")
                    .color(Color::WHITE)
                    .background(ACCENT)
                    .hover(INK)
                    .pressed(SOFT)
                    .enabled(dirty)
                    .opacity(dirty.select(|&d| if d { 1. } else { 0.5 }));
            })
            .gap(8.);
        })
        .background(Color::WHITE)
        .radius(11.)
        .padding(16.)
        .gap(12.);
    })
    .grow()
    .gap(16.)
    .padding_edges(Edges::new(18., 4., 18., 18.));
}

const PHASES: [Color; 3] = [Color::hex(0x258479), ACCENT, Color::hex(0xa474cd)];

struct Timing(Request);

impl Element for Timing {
    fn paint(&self, canvas: &mut Canvas) {
        let mut x = 0.;
        let width = (canvas.size.width - 6.).max(0.);
        for (ms, ink) in self.0.phases.into_iter().zip(PHASES) {
            let w = width * ms as f32 / self.0.elapsed() as f32;
            canvas.fill(Rect::new(x, 0., w, canvas.size.height), ink, 3.);
            x += w + 3.;
        }
    }
}
