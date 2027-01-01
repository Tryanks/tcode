use super::*;
use crate::test_frames::Driver;
use fuju::{Modifiers, Point, TextSelection};
use std::{cell::Cell, rc::Rc};

struct Form<const M: bool>(Model<FieldState<M>>, bool);

impl<const M: bool> Component for Form<M> {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        Field::new(&self.0).disabled(self.1)
    }
}

fn mount<'a, const M: bool>(
    cx: &'a mut Driver,
    value: &str,
    masked: bool,
) -> (Model<Form<M>>, Model<FieldState<M>>, &'a mut Driver) {
    cx.with_client(crate::test_client::init);
    let (form, driver) = cx.mount(|window, cx| {
        Form(
            cx.model(|cx| {
                FieldState::new(window, cx)
                    .default_value(value)
                    .masked(masked)
            }),
            false,
        )
    });
    let input = form.read_with(driver, |form, _| form.0.clone());
    driver.event(Event::WindowFocus(true));
    driver.update(|w, cx| input.update(cx, |state, cx| state.focus(w, cx)));
    driver.flush();
    (form, input, driver)
}

#[test]
fn native_selection_replaces_the_word_after_an_emoji() {
    let cx = &mut Driver::new();
    let (_form, input, cx) = mount::<true>(cx, "😀 exmple here", false);
    let display = cx.text_input().unwrap();
    assert_eq!(display.text.encode_utf16().count(), 14);
    let selection = TextSelection::from_utf16(&display.text, 3, 9).unwrap();
    assert!(cx.event(Event::Edit(TextEdit::Select(selection))));
    assert!(cx.event(Event::Edit(TextEdit::Replace {
        range: None,
        text: "example".into()
    })));
    assert_eq!(
        input.read_with(cx, |input, _| input.value()),
        "😀 example here"
    );
    let display = cx.text_input().unwrap();
    assert_eq!(display.selection.to_utf16(&display.text), Some((10, 10)));
}

#[test]
fn blur_and_disable_commit_marked_text_at_the_native_selection() {
    for disabled in [false, true] {
        let cx = &mut Driver::new();
        let (field, input, cx) = mount::<true>(cx, "", false);
        let committed = Rc::new(Cell::new(0));
        let observed = committed.clone();
        let _watch = cx.update(|_, cx| {
            cx.subscribe(&input, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Change) {
                    observed.set(observed.get() + 1);
                }
            })
        });
        cx.event(Event::Preedit {
            text: "你好".into(),
            selection: Some(0..0),
        });
        assert_eq!(committed.get(), 0);
        if disabled {
            field.update(cx, |form, cx| {
                form.1 = true;
                cx.changed();
            });
        } else {
            cx.update(|w, cx| w.blur(cx));
        }
        cx.flush();
        assert_eq!(committed.get(), 1, "disable={disabled}");
        field.update(cx, |form, cx| {
            form.1 = false;
            cx.changed();
        });
        cx.update(|w, cx| {
            input.update(cx, |state, cx| {
                assert!(state.marked_range().is_none());
                assert_eq!(state.selected_range(), 0..0);
                state.focus(w, cx);
            })
        });
        cx.flush();
        cx.type_text("!");
        assert_eq!(input.read_with(cx, |state, _| state.value()), "!你好");
    }
}

#[test]
fn tapping_inside_preedit_draws_the_caret_where_the_tap_put_it() {
    let cx = &mut Driver::new();
    let (_form, input, cx) = mount::<true>(cx, "", false);
    cx.event(Event::Preedit {
        text: "nihao".into(),
        selection: Some(5..5),
    });
    let color = cx.update(|_, cx| cx.theme().foreground);
    let check = |cx: &mut Driver, expected: Point| {
        let carets = cx
            .scene()
            .items
            .into_iter()
            .filter_map(|item| {
                if let fuju::Paint::Quad {
                    rect, color: ink, ..
                } = item.paint
                    && color == ink
                    && rect.width <= 2.
                {
                    Some(item.transform.bounds(rect))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        let [caret] = carets[..] else {
            panic!("one visible caret expected, got {carets:?}")
        };
        assert!(
            (caret.center().x - expected.x).abs() <= caret.width
                && (caret.center().y - expected.y).abs() <= 1.,
            "{caret:?} at {expected:?}"
        );
    };
    for offset in [2, 5] {
        let position = input.read_with(cx, |state, _| {
            state.range_to_bounds(&(offset..offset)).unwrap().center()
        });
        cx.click_at(position, Modifiers::default());
        check(cx, position);
        assert_eq!(cx.text_input().unwrap().marked, Some(0..5));
    }

    let text = "nihaoshijie".repeat(5);
    cx.resize(fuju::Size::new(174., 300.));
    cx.event(Event::Preedit {
        text: text.clone(),
        selection: Some(0..0),
    });
    let (offset, position) = input.read_with(cx, |state, _| {
        let at = |i| state.range_to_bounds(&(i..i)).unwrap().center();
        let i = (1..text.len())
            .find(|&i| at(i).y > at(i - 1).y)
            .expect("a soft wrap");
        let end = state.range_to_bounds(&(i - 1..i)).unwrap();
        (i, Point::new(end.right(), end.center().y))
    });
    crate::test_frames::tap(cx, 1, position);
    check(cx, position);
    assert_eq!(
        cx.text_input().unwrap().selection,
        TextSelection::caret(offset)
    );

    for masked in [false, true] {
        let cx = &mut Driver::new();
        let (_form, input, cx) = mount::<false>(cx, "", masked);
        cx.resize(fuju::Size::new(174., 300.));
        cx.event(Event::Preedit {
            text: text.clone(),
            selection: Some(text.len()..text.len()),
        });
        let (offset, position) = input.read_with(cx, |state, _| {
            let clip = state.caret().unwrap().1;
            let i = state.hit(clip.center()).unwrap();
            (i, state.range_to_bounds(&(i..i)).unwrap().center())
        });
        assert!(offset > 0 && offset < text.len());
        crate::test_frames::tap(cx, 1, position);
        check(cx, position);
        let draft = cx.text_input().unwrap();
        assert_eq!(draft.selection, TextSelection::caret(offset));
        assert_eq!(draft.marked, Some(0..text.len()));
        cx.event(Event::Edit(TextEdit::Select(TextSelection::caret(1))));
        let (caret, clip) = input.read_with(cx, |state, _| state.caret().unwrap());
        assert!(clip.contains(caret.center()));
        check(cx, caret.center());
    }
}
