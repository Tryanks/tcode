use fuju::prelude::*;
use std::time::Duration;

#[test]
fn overlapping_system_insets_and_motion_changes_reach_existing_bindings() {
    let mut state = None;
    let mut app = App::new(|ui| {
        let window = ui.window().info();
        let width = ui.state(12.);
        let shown = ui.animate(width.read(), Duration::from_secs(1), Easing::Linear);
        state = Some((width, shown));
        ui.text(bind(move |rx| {
            let info = window.get(rx);
            let visible = info.visual_viewport();
            format!("{} {} {}", visible.width, visible.height, info.focused)
        }))
        .test_id("metrics");
    });
    app.flush();
    let (width, shown) = state.unwrap();
    app.update(|cx| width.set(cx, 40.));
    app.advance(Duration::from_millis(250));
    assert_eq!(app.peek(|rx| shown.get(rx)), 19.);
    app.update_window(|info| {
        info.size = Size::new(370., 700.);
        info.safe_area = Edges::new(4., 30., 6., 16.);
        info.keyboard = Edges::new(0., 0., 0., 300.);
        info.preferences.reduce_motion = true;
        info.focused = false;
    });
    app.flush();
    assert!(app.semantics().iter().any(|n| n.name == "360 370 false"));
    assert_eq!(app.peek(|rx| shown.get(rx)), 40.);
    app.scene();
    assert!(app.next_wake().is_none());
}

#[test]
fn a_deferred_window_action_and_close_check_follow_their_owners() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let mounted = ui.state(true);
        let window = ui.window();
        handles = Some((mounted, window));
        ui.show(mounted, move |ui| {
            ui.on_close_requested(move |cx| {
                window.title(cx, "Confirm");
                CloseDecision::KeepOpen
            });
            ui.text("Exit")
                .on_activate(move |cx| window.request_close(cx))
                .test_id("ask");
        });
    });
    app.flush();
    app.activate(app.find("ask").unwrap());
    assert!(matches!(
        app.take_window_requests().as_slice(),
        [WindowRequest::RequestClose]
    ));
    assert!(!app.allow_close());
    assert!(
        matches!(app.take_window_requests().as_slice(), [WindowRequest::Title(s)] if s == "Confirm")
    );
    let (mounted, window) = handles.unwrap();
    app.update(|cx| window.close(cx));
    assert!(matches!(
        app.take_window_requests().as_slice(),
        [WindowRequest::Close]
    ));
    app.update(|cx| mounted.set(cx, false));
    assert!(app.allow_close());
    assert!(!app.has_window_requests());
}

#[test]
fn a_repeating_phase_does_not_keep_an_inactive_window_awake() {
    let mut handles = None;
    let period = Duration::from_secs(2);
    let mut app = App::new(|ui| {
        let visible = ui.state(true);
        let phase = ui.cycle_while(period, 0.75, move |rx| visible.get(rx));
        handles = Some((visible, phase));
        ui.text("Loading")
            .color(phase.select(|t| Color::rgba(20, 70, 121, 0).interpolate(Color::WHITE, *t)));
    });
    let (visible, phase) = handles.unwrap();
    app.advance(Duration::from_millis(121_000));
    assert_eq!(app.peek(|rx| phase.get(rx)), 0.5);
    let scene = app.scene();
    assert!(scene.items.iter().any(|draw| matches!(
        draw.paint, Paint::Text { color, .. } if color == Color::WHITE.opacity(0.5)
    )));
    app.update_window(|info| info.occluded = true);
    app.scene();
    assert_eq!(app.next_wake(), None);
    assert_eq!(app.peek(|rx| phase.get(rx)), 0.75);

    app.update_window(|info| info.occluded = false);
    app.advance(Duration::from_millis(500));
    assert_eq!(app.peek(|rx| phase.get(rx)), 0.25);
    app.update_window(|info| info.preferences.reduce_motion = true);
    app.scene();
    assert_eq!(app.next_wake(), None);
    app.update_window(|info| info.preferences.reduce_motion = false);
    app.update(|cx| visible.set(cx, false));
    app.scene();
    assert_eq!(app.next_wake(), None);
}
