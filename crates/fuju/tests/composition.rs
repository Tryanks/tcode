use fuju::{
    App, Point, Presentation, TextSelection,
    taffy::{self, prelude::length},
};

#[test]
fn reordering_keeps_the_editor_selection_scroll_and_focus_until_removal() {
    let mut order = None;
    let mut app = App::new(|ui| {
        let rows = ui.state(vec![1, 2, 3]);
        order = Some(rows);
        ui.compose(rows, |branch, rows: Vec<i32>| {
            for row in rows {
                let mut item = Presentation {
                    test_id: format!("item-{row}"),
                    clip: true,
                    ..Default::default()
                };
                item.layout.size.height = length(60.);
                item.layout.overflow.y = taffy::Overflow::Scroll;
                branch.node(
                    row,
                    item,
                    |_, _| {},
                    |children| {
                        children.once(0, |ui| {
                            let draft = ui.state(String::new());
                            ui.text_field(draft)
                                .size(120., 35.)
                                .test_id(format!("edit-{row}"));
                            ui.text(format!("Response {row}")).height(180.);
                        });
                    },
                );
            }
        });
    });
    let order = order.unwrap();
    app.flush();
    let editor = app.find("edit-2").unwrap();
    let item = app.find("item-2").unwrap();
    app.focus(Some(editor));
    assert!(app.edit(editor, "a字文b".to_owned(), 1..7));
    app.scroll_to(item, Point::new(0., 8.));
    app.flush();
    assert_eq!(app.scroll_offset(item), Some(Point::new(0., 8.)));
    app.update(|cx| order.set(cx, vec![4, 3, 1, 2]));
    assert_eq!(app.find("edit-2"), Some(editor));
    assert_eq!(app.focused(), Some(editor));
    assert_eq!(
        app.text_input(editor).unwrap().selection,
        TextSelection::new(1, 7)
    );
    assert_eq!(app.scroll_offset(item), Some(Point::new(0., 8.)));
    app.update(|cx| order.set(cx, vec![1, 3]));
    assert!(app.text_input(editor).is_none());
    assert_eq!(app.focused(), None);
    app.update(|cx| order.set(cx, vec![1, 2, 3]));
    let new = app.find("edit-2").unwrap();
    assert_ne!(editor, new);
    assert!(app.text_input(new).unwrap().text.is_empty());
}

#[test]
fn an_indeterminate_progress_bar_stops_requesting_frames_while_hidden_or_reduced() {
    use std::time::Duration;
    let mut phase = None;
    let mut app = App::new(|ui| {
        let progress = ui.cycle(Duration::from_secs(1), 0.5);
        phase = Some(progress);
        ui.spacer().width(progress).height(2.);
    });
    let progress = phase.unwrap();
    app.flush();
    app.advance(Duration::from_millis(250));
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.25);
    app.update_window(|info| info.occluded = true);
    app.scene();
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.5);
    assert!(!app.needs_frame());
    app.update_window(|info| info.occluded = false);
    app.flush();
    app.advance(Duration::from_millis(125));
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.125);
    app.update_window(|info| info.preferences.reduce_motion = true);
    app.scene();
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.5);
    assert!(!app.needs_frame());
}

#[test]
fn measuring_a_tab_strip_reports_its_final_children_in_visual_order() {
    use std::{cell::RefCell, rc::Rc};
    let mut order = None;
    let boxes = Rc::new(RefCell::new(Vec::new()));
    let sink = boxes.clone();
    let mut app = App::new(|ui| {
        let tabs = ui.state(vec![84, 40]);
        order = Some(tabs);
        ui.compose(tabs, move |branch, widths: Vec<u32>| {
            let sink = sink.clone();
            let mut track = Presentation::default();
            track.layout.flex_direction = taffy::FlexDirection::Row;
            branch.node(
                0,
                track,
                |mut view, _| {
                    view.observe_children(move |_, bounds| {
                        *sink.borrow_mut() = bounds.iter().map(|r| (r.x, r.width)).collect();
                    });
                },
                |branch| {
                    for width in widths {
                        branch.once(width, |ui| {
                            ui.text("tab").width(width as f32);
                        });
                    }
                },
            );
        });
    });
    app.flush();
    assert_eq!(&*boxes.borrow(), &[(0., 84.), (84., 40.)]);
    app.update(|cx| order.unwrap().set(cx, vec![40, 84]));
    assert_eq!(&*boxes.borrow(), &[(0., 40.), (40., 84.)]);
}
