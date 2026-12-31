use fuju::prelude::*;

#[test]
fn range_requests_obey_bounds_read_only_and_mount_lifetime() {
    let mut state = None;
    let mut app = App::new(|ui| {
        let value = ui.state(4.);
        let mounted = ui.state(true);
        let locked = ui.state(false);
        state = Some((value, mounted, locked));
        ui.show(mounted, move |ui| {
            ui.canvas(|_| {})
                .size(100., 20.)
                .role(Role::Slider)
                .focusable()
                .test_id("scale")
                .name("Scale")
                .accessibility(bind(move |rx| Accessibility {
                    range: Some(ValueRange::new(0., 6., value.get(rx), 0.5)),
                    read_only: locked.get(rx),
                    ..Default::default()
                }))
                .on_access(move |cx, action| {
                    if let AccessAction::SetNumber(next) = *action {
                        value.set(cx, next);
                        true
                    } else {
                        false
                    }
                });
        });
        ui.row(|ui| {
            ui.text("decorative label");
        })
        .accessibility(Accessibility {
            hidden: true,
            ..Default::default()
        });
    });
    app.flush();
    let (value, mounted, locked) = state.unwrap();
    let id = app.find("scale").unwrap();
    assert!(app.access(id, AccessAction::Focus));
    assert!(app.access(id, AccessAction::Increment));
    let tree = app.semantics();
    assert!(!tree.iter().any(|n| n.name == "decorative label"));
    let item = tree.iter().find(|n| n.focused).unwrap();
    assert_eq!(item.name, "Scale");
    assert_eq!(item.info.range.unwrap().value, 4.5);
    assert!(!app.access(id, AccessAction::SetNumber(f64::NAN)));
    assert!(app.access(id, AccessAction::SetNumber(9.)));
    app.update(|cx| locked.set(cx, true));
    assert!(!app.access(id, AccessAction::Decrement));
    assert_eq!(app.peek(|rx| value.get(rx)), 6.);
    app.update(|cx| mounted.set(cx, false));
    app.update(|cx| {
        locked.set(cx, false);
        mounted.set(cx, true)
    });
    assert!(!app.access(id, AccessAction::Decrement));
    assert!(app.access(app.find("scale").unwrap(), AccessAction::Decrement));
    assert_eq!(app.peek(|rx| value.get(rx)), 5.5);
}
