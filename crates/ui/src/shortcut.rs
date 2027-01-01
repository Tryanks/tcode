use crate::scene::Action;
use crate::scene::BlockKey;
use crate::scene::Shortcut;
use crate::session::ClientUi;
use crate::widgets::kbd::Kbd;
macro_rules! commands {
    ($ns:ident, [$($name:ident),* $(,)?]) => {
        $(#[derive(Clone,Copy,Debug,PartialEq,Eq,serde::Deserialize)]
        pub(crate) struct $name;)*
    };
}
pub(crate) use commands;

commands!(
    navigation,
    [Cancel, SelectUp, SelectDown, SelectLeft, SelectRight]
);
crate::actions!(tcode =>
    pub(crate) struct Confirm {pub secondary:bool}

    pub(crate) enum NavigateThread {
        Index(usize),
        Next,
        Previous,
    }
);

pub(crate) fn init(cx: &mut ClientUi) {
    cx.on_action(crate::shell::navigate_thread);
    crate::shell::init_pane_actions(cx);
    cx.on_action(crate::shell::undo_thread_action);
    let bindings = [
        secondary("secondary-z", crate::sidebar::ThreadUndo, None, cx),
        secondary(
            "secondary-c",
            crate::widgets::input::Copy,
            Some("TcodeDiff"),
            cx,
        ),
        Shortcut::new("secondary-c", crate::widgets::input::Copy, Some("Input")),
        Shortcut::new("secondary-x", crate::widgets::input::Cut, Some("Input")),
        Shortcut::new("secondary-z", crate::widgets::input::Undo, Some("Input")),
    ];
    cx.bind_keys(bindings);
    for number in 1..=9 {
        let key = format!("secondary-{number}");
        let bindings = [
            secondary(&key, NavigateThread::Index(number - 1), None, cx),
            secondary(&key, BlockKey, Some("ModelPicker"), cx),
        ];
        cx.bind_keys(bindings);
    }
    cx.bind_keys([
        Shortcut::new("ctrl-tab", NavigateThread::Next, None),
        Shortcut::new("ctrl-shift-tab", NavigateThread::Previous, None),
    ]);
    let panes = pane_bindings(cx);
    let terminal = Some(crate::terminal_drawer::CONTEXT);
    let undo = secondary("secondary-z", BlockKey, terminal, cx);
    let blanks: Vec<_> = panes
        .iter()
        .map(|(key, _)| secondary(key, BlockKey, terminal, cx))
        .collect();
    cx.bind_keys(panes.into_iter().map(|(_, binding)| binding));
    cx.bind_keys([
        Shortcut::new(
            "escape",
            crate::panes::ClosePane,
            Some(crate::panes::WAITING_CONTEXT),
        ),
        Shortcut::new(
            "escape",
            crate::chat::CloseSide,
            Some(crate::chat::SIDE_CONTEXT),
        ),
        Shortcut::new(
            "escape",
            crate::panes::CloseRightPanel,
            Some(crate::panes::RIGHT_PANEL_CONTEXT),
        ),
    ]);
    cx.bind_keys(blanks);
    cx.bind_keys([
        undo,
        Shortcut::new(
            "escape",
            BlockKey,
            Some(crate::terminal_drawer::TAKES_ESCAPE),
        ),
        Shortcut::new("tab", BlockKey, terminal),
        Shortcut::new("shift-tab", BlockKey, terminal),
        #[cfg(target_os = "macos")]
        Shortcut::new("cmd-c", BlockKey, terminal),
        #[cfg(not(target_os = "macos"))]
        Shortcut::new("ctrl-c", BlockKey, terminal),
    ]);
}

pub(crate) fn secondary<A: Action>(
    keystrokes: &str,
    action: A,
    context: Option<&str>,
    _: &ClientUi,
) -> Shortcut {
    Shortcut::new(keystrokes, action, context)
}

fn pane_bindings(cx: &ClientUi) -> Vec<(&'static str, Shortcut)> {
    use crate::panes::{
        CloseOtherPanes, ClosePane, FocusPane, MoveThreadToPane, PaneLayout, Side, SplitDown,
        SplitRight, SwapPane, ZoomPane,
    };
    fn bind(key: &'static str, action: impl Action, cx: &ClientUi) -> (&'static str, Shortcut) {
        (key, secondary(key, action, None, cx))
    }
    let [move_left, move_right, move_up, move_down] = if cx.apple_keys() {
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

pub(crate) fn format_secondary_shortcut(key: &str, cx: &ClientUi) -> String {
    Kbd::format(
        &fuju::KeyInput::press(crate::scene::key_name(key), cx.primary_modifier()),
        cx.convention,
    )
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use crate::scene::{Component, Container as _, Interactive as _, IntoWidget, block};
    use crate::session::{Focus, Model, ModelCx, Surface};
    use crate::test_frames::{Driver, TestPage};

    struct Harness {
        terminal: Focus,
        composer: Focus,
        keys: Vec<String>,
    }

    impl Component for Harness {
        fn view(&mut self, _window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .child(
                    block()
                        .shortcuts(crate::terminal_drawer::CONTEXT)
                        .focus_target(&self.terminal)
                        .on_key(cx.handler(|this, event: &fuju::KeyInput, _, _| {
                            this.keys.push(format!(
                                "{}{}",
                                if event.modifiers.shift { "shift-" } else { "" },
                                event.key.to_ascii_lowercase()
                            ));
                        })),
                )
                .child(
                    block()
                        .shortcuts(crate::composer::CONTEXT)
                        .child(block().focus_target(&self.composer)),
                )
        }
    }

    fn mount(cx: &mut TestPage) -> (Model<Harness>, &mut Driver) {
        cx.update(|cx| {
            crate::test_client::init(cx);
            super::init(cx);
        });
        let built = Rc::new(RefCell::new(None));
        let capture = built.clone();
        let (_, cx) = cx.mount(move |window, cx| {
            let harness = cx.model(|cx| Harness {
                terminal: cx.focus_handle().tab_stop(true),
                composer: cx.focus_handle().tab_stop(true),
                keys: Vec::new(),
            });
            *capture.borrow_mut() = Some(harness.clone());
            crate::overlay::Root::new(harness, window, cx)
        });
        let harness = built.borrow_mut().take().unwrap();
        cx.flush();
        (harness, cx)
    }

    #[test]
    fn root_focus_traversal_leaves_terminal_its_keys() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (harness, cx) = mount(cx);
        let terminal = harness.read_with(cx, |harness, _| harness.terminal.clone());
        cx.update(|window, cx| terminal.focus(window, cx));
        cx.keys("tab shift-tab");
        harness.read_with(cx, |harness, _| {
            assert_eq!(harness.keys, ["tab", "shift-tab"]);
        });
        assert!(cx.update(|window, _| terminal.is_focused(window)));
    }
}
