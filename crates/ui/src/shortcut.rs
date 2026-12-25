use std::rc::Rc;

use crate::widgets::kbd::Kbd;
use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, Modifiers, NoAction};

crate::actions!(tcode =>
    pub(crate) enum NavigateThread {
        Index(usize),
        Next,
        Previous,
    }
);

pub(crate) fn init(cx: &mut App) {
    cx.on_action(crate::shell::navigate_thread);
    crate::shell::init_pane_actions(cx);
    cx.on_action(crate::shell::undo_thread_action);
    let bindings = [
        secondary("secondary-z", crate::sidebar::ThreadUndo, None, cx),
        secondary("secondary-c", gpui_base::input::Copy, Some("TcodeDiff"), cx),
        #[cfg(target_os = "ios")]
        KeyBinding::new("cmd-c", gpui_base::input::Copy, Some("TcodeDiff")),
        secondary("secondary-z", gpui_base::input::Undo, Some("Input"), cx),
    ];
    cx.bind_keys(bindings);
    #[cfg(target_os = "ios")]
    cx.bind_keys([
        KeyBinding::new("cmd-a", gpui_base::input::SelectAll, Some("Input")),
        KeyBinding::new("cmd-c", gpui_base::input::Copy, Some("Input")),
        KeyBinding::new("cmd-x", gpui_base::input::Cut, Some("Input")),
        KeyBinding::new("cmd-v", gpui_base::input::Paste, Some("Input")),
        KeyBinding::new("cmd-z", gpui_base::input::Undo, Some("Input")),
        KeyBinding::new("cmd-shift-z", gpui_base::input::Redo, Some("Input")),
    ]);
    #[cfg(target_family = "wasm")]
    cx.bind_keys([KeyBinding::new("ctrl-v", NoAction, Some("Input"))]);
    for number in 1..=9 {
        let key = format!("secondary-{number}");
        let bindings = [
            secondary(&key, NavigateThread::Index(number - 1), None, cx),
            secondary(
                &key,
                NoAction,
                Some("ModelPicker || ModelPicker > Input"),
                cx,
            ),
        ];
        cx.bind_keys(bindings);
    }
    cx.bind_keys([
        KeyBinding::new("ctrl-tab", NavigateThread::Next, None),
        KeyBinding::new("ctrl-shift-tab", NavigateThread::Previous, None),
    ]);
    let panes = pane_bindings(cx);
    let terminal = Some(crate::terminal_drawer::CONTEXT);
    let undo = secondary("secondary-z", NoAction, terminal, cx);
    let blanks: Vec<_> = panes
        .iter()
        .map(|(key, _)| secondary(key, NoAction, terminal, cx))
        .collect();
    cx.bind_keys(panes.into_iter().map(|(_, binding)| binding));
    cx.bind_keys([
        KeyBinding::new(
            "escape",
            crate::panes::ClosePane,
            Some(crate::panes::WAITING_CONTEXT),
        ),
        KeyBinding::new(
            "escape",
            crate::chat::CloseSide,
            Some(crate::chat::SIDE_CONTEXT),
        ),
        KeyBinding::new(
            "escape",
            crate::panes::CloseRightPanel,
            Some(crate::panes::RIGHT_PANEL_CONTEXT),
        ),
    ]);
    cx.bind_keys(blanks);
    cx.bind_keys([
        undo,
        KeyBinding::new(
            "escape",
            NoAction,
            Some(crate::terminal_drawer::TAKES_ESCAPE),
        ),
        KeyBinding::new("tab", NoAction, terminal),
        KeyBinding::new("shift-tab", NoAction, terminal),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", NoAction, terminal),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-c", NoAction, terminal),
    ]);
}

pub(crate) fn secondary<A: Action>(
    keystrokes: &str,
    action: A,
    context: Option<&str>,
    cx: &App,
) -> KeyBinding {
    let context = context.map(|context| {
        Rc::new(KeyBindingContextPredicate::parse(context).expect("valid key context"))
    });
    KeyBinding::load(keystrokes, Box::new(action), context, false, None, cx)
        .expect("valid keystroke")
}

fn pane_bindings(cx: &App) -> Vec<(&'static str, KeyBinding)> {
    use crate::panes::{
        CloseOtherPanes, ClosePane, FocusPane, MoveThreadToPane, PaneLayout, Side, SplitDown,
        SplitRight, SwapPane, ZoomPane,
    };
    fn bind(key: &'static str, action: impl Action, cx: &App) -> (&'static str, KeyBinding) {
        (key, secondary(key, action, None, cx))
    }
    let [move_left, move_right, move_up, move_down] = if cx.platform_info().is_mac() {
        [
            "secondary-ctrl-left",
            "secondary-ctrl-right",
            "secondary-ctrl-up",
            "secondary-ctrl-down",
        ]
    } else {
        ["alt-left", "alt-right", "alt-up", "alt-down"]
    };
    vec![
        bind("secondary-d", SplitRight, cx),
        bind("secondary-shift-d", SplitDown, cx),
        bind("secondary-shift-w", ClosePane, cx),
        bind("secondary-alt-w", CloseOtherPanes, cx),
        bind("secondary-shift-enter", ZoomPane, cx),
        bind("secondary-alt-left", FocusPane::Left, cx),
        bind("secondary-alt-right", FocusPane::Right, cx),
        bind("secondary-alt-up", FocusPane::Up, cx),
        bind("secondary-alt-down", FocusPane::Down, cx),
        bind("secondary-alt-]", FocusPane::Next, cx),
        bind("secondary-alt-[", FocusPane::Previous, cx),
        bind("secondary-alt-shift-left", SwapPane(Side::Left), cx),
        bind("secondary-alt-shift-right", SwapPane(Side::Right), cx),
        bind("secondary-alt-shift-up", SwapPane(Side::Up), cx),
        bind("secondary-alt-shift-down", SwapPane(Side::Down), cx),
        bind(move_left, MoveThreadToPane(Side::Left), cx),
        bind(move_right, MoveThreadToPane(Side::Right), cx),
        bind(move_up, MoveThreadToPane(Side::Up), cx),
        bind(move_down, MoveThreadToPane(Side::Down), cx),
        bind("secondary-alt-1", PaneLayout::Single, cx),
        bind("secondary-alt-2", PaneLayout::Columns, cx),
        bind("secondary-alt-3", PaneLayout::OneBesideTwo, cx),
        bind("secondary-alt-4", PaneLayout::Grid, cx),
        bind("secondary-alt-5", PaneLayout::SpreadAgents, cx),
    ]
}

pub(crate) fn format_secondary_shortcut(key: &str, cx: &App) -> String {
    let os = cx.platform_info().os;
    Kbd::format(
        &Keystroke {
            modifiers: Modifiers::secondary_key(cx),
            key: key.to_owned(),
            key_char: None,
        },
        os,
    )
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
        KeyDownEvent, ParentElement as _, Render, TestAppContext, VisualTestContext, Window, div,
    };

    struct Harness {
        terminal: FocusHandle,
        composer: FocusHandle,
        keys: Vec<String>,
    }

    impl Render for Harness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(
                    div()
                        .key_context(crate::terminal_drawer::CONTEXT)
                        .track_focus(&self.terminal)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            this.keys
                                .push(event.keystroke.unparse(cx.platform_info().os));
                        })),
                )
                .child(
                    div()
                        .key_context(crate::composer::CONTEXT)
                        .child(div().track_focus(&self.composer)),
                )
        }
    }

    fn mount(cx: &mut TestAppContext) -> (Entity<Harness>, &mut VisualTestContext) {
        cx.update(|cx| {
            crate::test_client::init(cx);
            super::init(cx);
        });
        let built = Rc::new(RefCell::new(None));
        let capture = built.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let harness = cx.new(|cx| Harness {
                terminal: cx.focus_handle().tab_stop(true),
                composer: cx.focus_handle().tab_stop(true),
                keys: Vec::new(),
            });
            *capture.borrow_mut() = Some(harness.clone());
            gpui_base::Root::new(harness, window, cx)
        });
        let harness = built.borrow_mut().take().unwrap();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (harness, cx)
    }

    #[gpui::test]
    fn root_focus_traversal_leaves_terminal_its_keys(cx: &mut TestAppContext) {
        let (harness, cx) = mount(cx);
        let terminal = harness.read_with(cx, |harness, _| harness.terminal.clone());
        cx.update(|window, cx| terminal.focus(window, cx));
        cx.simulate_keystrokes("tab shift-tab");
        harness.read_with(cx, |harness, _| {
            assert_eq!(harness.keys, ["tab", "shift-tab"]);
        });
        assert!(cx.update(|window, _| terminal.is_focused(window)));
    }
}
