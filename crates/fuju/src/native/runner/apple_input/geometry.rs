use super::*;

pub(super) struct Geometry {
    text: Arc<str>,
    paragraph: Option<TextGeometry>,
    selected: Option<(std::ops::Range<usize>, Rect)>,
}

impl Geometry {
    pub(super) fn snapshot(app: &App, mirror: &InputMirror) -> Option<Self> {
        let (id, state) = mirror.current.as_ref()?;
        if state.options.purpose == InputPurpose::Password {
            return None;
        }
        let paragraph = app.text_geometry(*id);
        let selected = if paragraph.is_none() {
            let range = state.selection.range();
            app.text_rects(*id, range.clone())
                .into_iter()
                .next()
                .map(|r| (range, r))
        } else {
            None
        };
        Some(Self {
            text: state.text.clone(),
            paragraph,
            selected,
        })
    }

    fn rect(&self, at: usize, length: usize) -> Option<(Rect, usize)> {
        let start = utf16_to_byte(&self.text, at)?;
        let mut end = utf16_to_byte(&self.text, at.checked_add(length)?)?;
        if let Some(g) = self.paragraph.as_ref() {
            if let Some(line) = g.layout.line_at(start) {
                end = end.min(line.range.end.max(start));
            }
            let rect = if end == start {
                g.caret(TextHit {
                    offset: start,
                    affinity: Affinity::Downstream,
                })
            } else {
                g.selection(start..end).next()?
            };
            return Some((rect, self.text[start..end].encode_utf16().count()));
        }
        let (range, rect) = self.selected.as_ref()?;
        (*range == (start..end)).then_some((*rect, length))
    }

    fn index(&self, p: Point) -> Option<usize> {
        let hit = self.paragraph.as_ref()?.hit(p)?;
        byte_to_utf16(&self.text, hit.offset)
    }
}

type Query = unsafe extern "C" fn(*const c_void, usize, usize, *mut f32, *mut usize) -> bool;
type Hit = unsafe extern "C" fn(*const c_void, f32, f32) -> usize;
#[cfg(target_os = "macos")]
type Command = unsafe extern "C" fn(*const c_void, i64, u8);
#[cfg(target_os = "ios")]
type Paste = unsafe extern "C" fn(*const c_void, i64, *const u8, usize);

unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn fj_input_queries(peer: *mut c_void, rect: Query, hit: Hit, command: Command);
    #[cfg(target_os = "ios")]
    fn fj_input_keyboard(peer: *mut c_void, rect: Query, hit: Hit, paste: Paste);
}

pub(super) unsafe fn install(peer: *mut c_void) {
    #[cfg(target_os = "macos")]
    unsafe {
        fj_input_queries(peer, rect, hit, command)
    }
    #[cfg(target_os = "ios")]
    unsafe {
        fj_input_keyboard(peer, rect, hit, paste)
    }
}

unsafe extern "C" fn rect(
    owner: *const c_void,
    at: usize,
    len: usize,
    out: *mut f32,
    actual: *mut usize,
) -> bool {
    std::panic::catch_unwind(|| {
        let sender = unsafe { &*owner.cast::<Sender>() };
        let geometry = sender.geometry.try_borrow().ok()?;
        let (r, length) = geometry.as_ref()?.rect(at, len)?;
        unsafe {
            out.cast::<[f32; 4]>().write([r.x, r.y, r.width, r.height]);
            actual.write(length);
        }
        Some(())
    })
    .ok()
    .flatten()
    .is_some()
}

unsafe extern "C" fn hit(owner: *const c_void, x: f32, y: f32) -> usize {
    std::panic::catch_unwind(|| {
        let sender = unsafe { &*owner.cast::<Sender>() };
        let geometry = sender.geometry.try_borrow().ok()?;
        geometry.as_ref()?.index(Point::new(x, y))
    })
    .ok()
    .flatten()
    .unwrap_or(usize::MAX)
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn command(owner: *const c_void, session: i64, kind: u8) {
    let _ = std::panic::catch_unwind(|| {
        let sender = unsafe { &*owner.cast::<Sender>() };
        let op = match kind {
            0 => TextCommand::Copy,
            1 => TextCommand::Cut,
            2 => TextCommand::Paste,
            3 => TextCommand::SelectAll,
            4 => TextCommand::Undo,
            5 => TextCommand::Redo,
            _ => return,
        };
        let _ = sender
            .events
            .send_event(HostEvent(Message::EditCommand(sender.id, session, op)));
    });
}

#[test]
fn the_input_method_sees_utf16_indices_in_window_coordinates() {
    let mut app = App::new(|ui| {
        let text = ui.state("A🙂B\nsecond".to_owned());
        ui.column(|ui| {
            ui.text_field(text)
                .multiline()
                .test_id("field")
                .size(260., 100.);
        })
        .padding(17.5);
    });
    app.flush();
    app.focus(app.find("field"));
    let mut mirror = InputMirror::default();
    assert!(mirror.refresh(&app));
    let snapshot = Geometry::snapshot(&app, &mirror).unwrap();
    assert!(snapshot.rect(2, 0).is_none());
    let (caret, _) = snapshot.rect(3, 0).unwrap();
    assert!(caret.x > 17.5);
    assert_eq!(
        snapshot.index(Point::new(caret.x, caret.y + caret.height / 2.)),
        Some(3)
    );
    let (first, units) = snapshot.rect(0, 11).unwrap();
    assert_eq!(units, 4);
    assert!(first.x < caret.x);
    let (second, _) = snapshot.rect(5, 1).unwrap();
    assert!(second.y > first.y);
}

#[test]
fn dragging_across_lines_moves_by_grapheme_without_adding_undo_steps() {
    let mut app = App::new(|ui| {
        let draft = ui.state(String::new());
        ui.text_field(draft)
            .test_id("draft")
            .multiline()
            .size(240., 90.);
    });
    let id = app.find("draft").unwrap();
    app.focus(Some(id));
    let mut mirror = InputMirror::default();
    assert!(mirror.refresh(&app));
    let text = "汉👩‍💻e\u{301}文\n后排";
    let session = mirror.session;
    let buffer = |at| TextEdit::buffer_from_utf16(text.into(), at, at, None);
    mirror.edit(&mut app, session, buffer(text.encode_utf16().count()));
    let layout = Geometry::snapshot(&app, &mirror).unwrap();
    for (start, end, stops) in [(0, 9, &[0, 1, 6, 8, 9][..]), (10, 12, &[10, 11, 12][..])] {
        let (first, _) = layout.rect(start, 0).unwrap();
        let (last, _) = layout.rect(end, 0).unwrap();
        let y = first.y + first.height / 2.;
        let mut positions = Vec::new();
        for x in first.x.floor() as i32..=last.x.ceil() as i32 {
            positions.push(layout.index(Point::new(x as f32, y)).unwrap());
        }
        positions.dedup();
        assert_eq!(positions, stops);
        for at in positions {
            mirror.edit(&mut app, session, buffer(at));
            let state = app.text_input(id).unwrap();
            assert_eq!(&*state.text, text);
            assert_eq!(state.selection.to_utf16(text), Some((at, at)));
        }
    }
    assert!(app.apply_edit(id, TextEdit::Undo));
    assert!(app.field(id).unwrap().text.is_empty());
}
