use super::*;

const ROOMY: f32 = 1345.;
const CRAMPED: f32 = 500.;

fn panel(cx: &mut VisualTestContext) -> gpui::Bounds<Pixels> {
    bounds("right-panel", cx)
}

fn typing(shell: &Entity<AppShell>, cx: &mut VisualTestContext) {
    let pane = shell.read_with(cx, |shell, cx| {
        shell.column.as_ref().expect("attached").all_panes(cx)[0].clone()
    });
    type_into(&pane, cx);
}

const NOWHERE: Vec<String> = Vec::new();

fn one_pane(width: f32, cx: &mut VisualTestContext) {
    resize(cx, SIDEBAR_WIDTH + width);
    settle(cx);
}

#[gpui::test]
fn a_narrow_pane_is_covered_and_its_panel_takes_the_keyboard(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    reduce_motion(cx);
    let store = store_of(&shell, cx);
    side_by_side(&shell, || serve_thread(&host, "thread-2"), cx);
    cx.update(|_, cx| crate::device::DevicePreferences::set_right_panel_width(Some(320), cx));
    resize(cx, 1440.);
    settle(cx);
    typing(&shell, cx);
    toggle_panel(&store, "thread-1", RightTab::Plan, cx);
    assert_eq!(
        typed_reaches(&host, cx),
        NOWHERE,
        "the panel has the keyboard"
    );
    keys("escape", cx);
    settle(cx);
    assert_eq!(panel_of(&store, "thread-1", cx), None);
    assert!(!bound("right-panel", cx));
    assert_eq!(typed_reaches(&host, cx), ["thread-1"], "it goes back");
}

#[gpui::test]
fn an_agent_opened_from_a_covering_panel_closes_it(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_lead_with_agent(cx);
    reduce_motion(cx);
    let store = store_of(&shell, cx);
    for (width, expanded) in [(800., false), (2000., true)] {
        resize(cx, width);
        settle(cx);
        toggle_panel(&store, "thread-1", RightTab::Agents, cx);
        if expanded {
            store.update(cx, |s, cx| s.toggle_diff_expanded_for(Some("thread-1"), cx));
            settle(cx);
        }
        open_agent_from_panel(&shell, &host, cx);
        settle(cx);
        assert_eq!(panel_of(&store, "thread-1", cx), None, "{width}");
        assert!(!bound("right-panel", cx), "{width}");
        assert!(bound("chat-side-header", cx), "{width}");
        store.update(cx, |s, cx| s.set_side_thread("thread-1", None, cx));
        settle(cx);
        if expanded {
            store.update(cx, |s, cx| s.toggle_diff_expanded_for(Some("thread-1"), cx));
        }
    }
}

#[gpui::test]
fn a_pane_narrowing_into_cover_hands_the_panel_the_keyboard(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    reduce_motion(cx);
    let store = store_of(&shell, cx);
    one_pane(ROOMY, cx);
    typing(&shell, cx);
    toggle_panel(&store, "thread-1", RightTab::Plan, cx);
    assert_eq!(
        typed_reaches(&host, cx),
        ["thread-1"],
        "docked, the composer keeps it"
    );
    tap(panel(cx).center(), cx);
    assert_eq!(typed_reaches(&host, cx), NOWHERE, "the press takes it");
    keys("escape", cx);
    settle(cx);
    assert_eq!(panel_of(&store, "thread-1", cx), Some(RightTab::Plan));
    click_settle("diff-expand", cx);
    keys("escape", cx);
    settle(cx);
    assert_eq!(panel_of(&store, "thread-1", cx), None);

    typing(&shell, cx);
    toggle_panel(&store, "thread-1", RightTab::Plan, cx);
    one_pane(CRAMPED, cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0), "the panel has it");
    assert_eq!(typed_reaches(&host, cx), NOWHERE, "the composer is covered");
    one_pane(ROOMY, cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-1"], "it goes back");
    store.update(cx, |s, cx| s.close_right_panel_for(Some("thread-1"), cx));
    settle(cx);
    resize(cx, 2000.);
    settle(cx);
    side_by_side(&shell, || serve_thread(&host, "thread-2"), cx);
    typing(&shell, cx);
    toggle_panel(&store, "thread-2", RightTab::Plan, cx);
    resize(cx, 1440.);
    settle(cx);
    assert_eq!(
        typed_reaches(&host, cx),
        ["thread-1"],
        "the other pane's stays"
    );
}
