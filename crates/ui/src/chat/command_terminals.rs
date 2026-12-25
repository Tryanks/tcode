use crate::ui_prelude::*;
use gpui::{Focusable as _, Role};
use tcode_protocol::SessionStatus;

use super::ChatView;
use super::background::{Place, stop_button};
use super::tcode_plugins::RailSection;
use crate::conversation_ui::SideTarget;
use crate::material::StatusTone;
use crate::motion::expand::Origins;
use crate::store::WorkspaceStore;
use crate::terminal_drawer::TerminalDrawer;
use crate::widgets::breathing::BreathingDot;
use crate::widgets::clock::Clock;
use crate::widgets::tooltip::{Tooltip, TooltipTrigger as _};
use crate::window_state::Destination;

pub(in crate::chat) const RAIL: RailSection = RailSection {
    title: || tr!("terminal.title").into(),
    icon: IconName::SquareTerminal,
    present: |store, session_id, cx| !listed(store, session_id, cx).is_empty(),
    summary: |store, session_id, cx| {
        let running = running(store.session_status_for(Some(session_id), cx)?);
        (running > 0).then(|| tr!("rail.commands_running", count = running).into())
    },
    rows,
};

const COMMAND_TIP_WIDTH: f32 = 420.;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::chat) enum RunState {
    Owed { started_at: u64 },
    Running,
    Exited(i32),
    Ended,
    Gone,
}

impl RunState {
    pub(in crate::chat) fn of(status: &SessionStatus, terminal: u64) -> Self {
        let mut commands = status.command_terminals.iter();
        let Some(tab) = commands.find(|tab| tab.id == terminal) else {
            return Self::Gone;
        };
        let owed = || {
            let mut rows = status.background_tasks.iter();
            rows.find(|row| row.terminal == Some(terminal))
        };
        match (tab.exited, tab.exit_code) {
            (false, _) => owed().map_or(Self::Running, |row| Self::Owed {
                started_at: row.task.started_at,
            }),
            (true, Some(code)) => Self::Exited(code),
            (true, None) => Self::Ended,
        }
    }

    pub(in crate::chat) fn is_running(self) -> bool {
        matches!(self, Self::Owed { .. } | Self::Running)
    }

    fn failed(self) -> bool {
        matches!(self, Self::Exited(code) if code != 0)
    }

    fn key(self) -> String {
        match self {
            Self::Owed { .. } | Self::Running => "running".to_owned(),
            Self::Exited(code) => format!("exit-{code}"),
            Self::Ended => "ended".to_owned(),
            Self::Gone => "gone".to_owned(),
        }
    }

    fn label(self) -> SharedString {
        match self {
            Self::Owed { .. } | Self::Running => tr!("tools.status.background"),
            Self::Exited(code) => tr!("tools.exit_code", code = code),
            Self::Ended => tr!("background.ended"),
            Self::Gone => tr!("chat.terminal.gone"),
        }
        .into()
    }

    pub(in crate::chat) fn chip(self, id: &str, cx: &App) -> Option<AnyElement> {
        let chip = match self {
            Self::Running => return None,
            Self::Owed { .. } => {
                crate::material::marked_status_chip(cx.theme().primary, self.label(), cx)
            }
            _ if self.failed() => {
                crate::material::status_chip(StatusTone::Danger, self.label(), cx)
            }
            _ => crate::material::quiet_status_chip(self.label(), cx),
        };
        let selector = format!("terminal-run-{}-{id}", self.key());
        Some(chip.dbg(selector).into_any_element())
    }
}

#[derive(Clone)]
struct CommandTerminal {
    id: u64,
    command: SharedString,
    line: SharedString,
    state: RunState,
}

fn commands(status: &SessionStatus) -> impl Iterator<Item = CommandTerminal> + '_ {
    status.command_terminals.iter().filter_map(|tab| {
        let command = tab.command.as_deref()?.trim();
        Some(CommandTerminal {
            id: tab.id,
            command: command.to_owned().into(),
            line: command.lines().next().unwrap_or_default().to_owned().into(),
            state: RunState::of(status, tab.id),
        })
    })
}

pub(in crate::chat) fn running(status: &SessionStatus) -> usize {
    commands(status)
        .filter(|terminal| terminal.state.is_running())
        .count()
}

fn listed(store: &WorkspaceStore, session_id: &str, cx: &App) -> Vec<CommandTerminal> {
    let Some(status) = store.session_status_for(Some(session_id), cx) else {
        return Vec::new();
    };
    let (mut listed, ended): (Vec<_>, Vec<_>) =
        commands(status).partition(|terminal| terminal.state.is_running());
    listed.reverse();
    listed.extend(ended.into_iter().rev());
    listed
}

fn state_mark(
    terminal: &CommandTerminal,
    key: &str,
    touch: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = terminal.id;
    let mark = ss!("{key}-mark");
    let state = crate::motion::cross_fade_part(
        ss!("{key}-state"),
        terminal.state,
        window,
        cx,
        move |state, _, cx| {
            let selector = format!("terminal-state-{}-{id}", state.key());
            if state.is_running() {
                return div()
                    .id(mark.clone())
                    .dbg(selector)
                    .child(BreathingDot::new(cx.theme().primary))
                    .with_text_tooltip(state.label())
                    .into_any_element();
            }
            let color = if state.failed() {
                StatusTone::Danger.foreground(cx)
            } else {
                cx.theme().muted_foreground
            };
            div()
                .dbg(selector)
                .text_color(color)
                .child(fade_text(state.label()))
                .into_any_element()
        },
    );
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_secondary(touch, cx)
        .child(state)
        .into_any_element()
}

fn elapsed(
    terminal: &CommandTerminal,
    place: &Place,
    key: &str,
    cx: &mut App,
) -> Option<AnyElement> {
    let RunState::Owed { started_at } = terminal.state else {
        return None;
    };
    let clock = Clock::since(
        ss!("{key}-elapsed"),
        place.store.read(cx).host_moment_here(started_at),
        |elapsed| crate::chat::model::format_elapsed_seconds(elapsed).into(),
    );
    Some(
        div()
            .flex_none()
            .whitespace_nowrap()
            .text_secondary(place.touch, cx)
            .muted_fg(cx)
            .child(clock)
            .into_any_element(),
    )
}

fn stop(terminal: &CommandTerminal, place: &Place, key: &str, cx: &App) -> Option<Button> {
    let id = terminal.id;
    let store = place.store.read(cx);
    let offered = store.offers_terminal(Some(&place.session_id), id, cx);
    (offered && terminal.state.is_running())
        .then(|| stop_button(place, key, format!("terminal:{id}")))
}

fn rows(place: &Place, origins: Option<&Origins>, window: &mut Window, cx: &mut App) -> AnyElement {
    let rows = listed(place.store.read(cx), &place.session_id, cx)
        .into_iter()
        .map(|terminal| (ss!("{}-terminal-{}", place.key, terminal.id), terminal));
    crate::motion::keyed(
        ss!("{}-command-terminals", place.key),
        rows,
        window,
        cx,
        |key, terminal, window, cx| row(key, terminal, place, origins, window, cx),
    )
    .render(v_flex().full_min())
    .into_any_element()
}

fn row(
    key: &SharedString,
    terminal: &CommandTerminal,
    place: &Place,
    origins: Option<&Origins>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = terminal.id;
    let touch = place.touch;
    let offered = place
        .store
        .read(cx)
        .offers_terminal(Some(&place.session_id), id, cx);
    let state = state_mark(terminal, key, touch, window, cx);
    let elapsed = elapsed(terminal, place, key, cx);
    let stop = stop(terminal, place, key, cx).map(|stop| stop.text_secondary(touch, cx));
    let close = offered.then(|| {
        let (store, session_id) = (place.store.clone(), place.session_id.clone());
        Button::new(ss!("{key}-close"))
            .dbg(format!("terminal-row-close-{id}"))
            .ghost_xs()
            .touch(touch)
            .icon_aria_tip(IconName::Trash, tr!("terminal.close"))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                store.update(cx, |store, cx| {
                    store.close_terminal_for(session_id.clone(), id, cx)
                });
            })
    });
    let radius = crate::material::radius_card(cx);
    let color = if terminal.state.is_running() {
        cx.theme().foreground
    } else {
        cx.theme().muted_foreground
    };
    let whole = terminal.command.clone();
    let line = kids!(
        h_flex()
            .full_min()
            .gap_2()
            .items_center()
            .when(touch, |line| line.min_h(px(crate::material::TOUCH_TARGET))),
        div()
            .id(ss!("{key}-command"))
            .grow_clip()
            .text_meta_mono(touch, cx)
            .text_color(color)
            .with_tooltip(move |_, _| {
                let whole = whole.clone();
                Tooltip::element(move |_, cx| {
                    div()
                        .max_w(px(COMMAND_TIP_WIDTH))
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(whole.clone())
                })
            })
            .child(fade_text(terminal.line.clone())),
        state,
        ..elapsed,
        ..stop,
        ..close
    );
    let row = if offered {
        let label = format!("{} · {}", terminal.line, terminal.state.label());
        let place = place.clone();
        let origin = origins.is_some().then(|| key.clone());
        framed(
            crate::material::accessible_clickable(div(), key.clone(), Role::Button, label, cx),
            id,
            radius,
        )
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            let origin = origin.clone();
            place.go(window, cx, move |chat, window, cx| {
                chat.open_terminal(id, origin, window, cx)
            });
        })
        .child(crate::material::row_hover(radius, cx))
        .child(line)
        .into_any_element()
    } else {
        framed(div(), id, radius).child(line).into_any_element()
    };
    match origins {
        Some(origins) => origins.mark(key.clone(), radius, row),
        None => row,
    }
}

fn framed<E: Styled + InteractiveElement>(row: E, id: u64, radius: gpui::Pixels) -> E {
    row.dbg(format!("terminal-row-{id}"))
        .relative()
        .full_min()
        .px_1()
        .py_1()
        .rounded(radius)
}

impl ChatView {
    pub(in crate::chat) fn open_terminal(
        &mut self,
        id: u64,
        origin: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        if self.window_state.read(cx).compact {
            self.workspace_store.update(cx, |store, cx| {
                store.set_side_target(&session_id, Some(SideTarget::Terminal(id)), cx)
            });
            self.window_state
                .update(cx, |state, cx| state.go(Destination::Terminal, cx));
            return;
        }
        if self.panel_lies_over(cx) {
            self.workspace_store.update(cx, |store, cx| {
                store.close_right_panel_for(Some(&session_id), cx)
            });
        }
        self.open_side_target(SideTarget::Terminal(id), origin, window, cx);
        self.focus_side(window, cx);
    }

    pub(in crate::chat) fn terminal_pane(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalDrawer>> {
        let session_id = self.session_id.clone()?;
        if let Some((held, pane)) = &self.terminal_pane
            && *held == id
        {
            return Some(pane.clone());
        }
        let store = self.workspace_store.clone();
        let pane = cx.new(|cx| TerminalDrawer::alone(store, session_id, id, window, cx));
        self.terminal_pane = Some((id, pane.clone()));
        Some(pane)
    }

    pub(crate) fn leave_terminal_page(&mut self, cx: &mut Context<Self>) {
        if let Some(session_id) = self.session_id.clone() {
            self.workspace_store
                .update(cx, |store, cx| store.set_side_target(&session_id, None, cx));
        }
    }

    pub(crate) fn wants_terminal_page(&self, cx: &App) -> Option<u64> {
        let session_id = self.session_id.as_deref()?;
        let store = self.workspace_store.read(cx);
        match store.side_target_for(session_id)? {
            SideTarget::Terminal(id) => store
                .offers_terminal(Some(session_id), id, cx)
                .then_some(id),
            _ => None,
        }
    }

    pub(crate) fn terminal_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, AnyElement)> {
        let last = self.terminal_pane.as_ref().map(|(id, _)| *id);
        let id = self.wants_terminal_page(cx).or(last)?;
        let terminal = self.shown_command_terminal(id, cx)?;
        let place = self.background_place("terminal-page", cx)?;
        let pane = self.terminal_pane(id, window, cx)?;
        let controls = self.terminal_controls(&terminal, &place, cx);
        let bar = kids!(
            crate::material::bar("terminal-page-bar", crate::material::Bar::Toolbar, true, cx)
                .items_center(),
            state_mark(&terminal, "terminal-page", true, window, cx),
            div().flex_1(),
            controls
        );
        let body = kids!(
            v_flex().size_full().dbg("terminal-page"),
            crate::material::bar_divider_below(bar, cx),
            div().grow_min_h().child(pane)
        );
        Some((terminal.line, body.into_any_element()))
    }

    fn shown_command_terminal(&self, id: u64, cx: &App) -> Option<CommandTerminal> {
        let session_id = self.session_id.as_deref()?;
        let current = listed(self.workspace_store.read(cx), session_id, cx)
            .into_iter()
            .find(|terminal| terminal.id == id);
        self.motion
            .keep_last(format!("terminal-window-{id}"), current)
    }

    fn terminal_controls(
        &self,
        terminal: &CommandTerminal,
        place: &Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = terminal.id;
        let offered = place
            .store
            .read(cx)
            .offers_terminal(Some(&place.session_id), id, cx);
        let button = |name: &'static str, icon: IconName, label: SharedString| {
            let button = Button::new(name).dbg(name).ghost_xs().touch(place.touch);
            if place.touch {
                button.label(label)
            } else {
                button.icon_aria_tip(icon, label)
            }
        };
        let elapsed = elapsed(terminal, place, "terminal-window", cx);
        let stop = stop(terminal, place, "terminal-window", cx);
        let restart = offered.then(|| {
            button(
                "terminal-window-restart",
                IconName::RotateCcw,
                tr!("terminal.restart").into(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let session_id = this.session_id.clone().unwrap_or_default();
                this.workspace_store.update(cx, |store, _| {
                    store.restart_terminal_for(session_id, Some(id))
                });
            }))
        });
        let close = offered.then(|| {
            button(
                "terminal-window-close",
                IconName::Trash,
                tr!("terminal.close").into(),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let session_id = this.session_id.clone().unwrap_or_default();
                if !this.window_state.read(cx).compact {
                    this.close_side(window, cx);
                }
                this.workspace_store
                    .update(cx, |store, cx| store.close_terminal_for(session_id, id, cx));
            }))
        });
        kids!(
            h_flex().flex_none().gap_1().items_center(),
            ..elapsed,
            ..stop,
            ..restart,
            ..close
        )
        .into_any_element()
    }

    pub(super) fn render_terminal_window(
        &self,
        id: u64,
        pane: &Entity<TerminalDrawer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((terminal, place)) = self
            .shown_command_terminal(id, cx)
            .zip(self.background_place("terminal-window", cx))
        else {
            return crate::empty();
        };
        let controls = self.terminal_controls(&terminal, &place, cx);
        let header = kids!(
            crate::material::bar(
                "terminal-window-header",
                crate::material::Bar::Toolbar,
                false,
                cx
            )
            .dbg("terminal-window-header")
            .items_center(),
            state_mark(&terminal, "terminal-window", false, window, cx),
            div()
                .grow_clip()
                .text_meta_mono(false, cx)
                .child(fade_text(terminal.line.clone())),
            controls,
            Button::new("terminal-window-leave")
                .motion(&self.motion)
                .dbg("terminal-window-leave")
                .ghost_xs()
                .icon_aria_tip(IconName::Close, tr!("side_question.close"))
                .on_click(cx.listener(|this, _, window, cx| this.close_side(window, cx)))
        );
        kids!(
            v_flex()
                .id(("terminal-window", id))
                .dbg(format!("terminal-window-{id}"))
                .size_full()
                .track_focus(&self.side.panel_focus),
            crate::material::bar_divider_below(header, cx),
            div().grow_min_h().child(pane.clone())
        )
        .into_any_element()
    }

    pub(super) fn focus_terminal_window(
        &self,
        pane: &Entity<TerminalDrawer>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if crate::window_seam::is_mobile(cx) {
            self.side.panel_focus.focus(window, cx);
        } else {
            pane.focus_handle(cx).focus(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use tcode_protocol::{Command, TerminalStatus};

    use crate::chat::background::Background;
    use crate::chat::tests::*;
    use crate::test_frames::{click, draw_settled};

    fn tab(id: u64, command: Option<&str>, exited: Option<i32>) -> TerminalStatus {
        TerminalStatus {
            id,
            title: "zsh".into(),
            exited: exited.is_some(),
            command: command.map(str::to_owned),
            exit_code: exited,
            used_by_model: false,
        }
    }

    fn list(thread: &mut ScriptedThread, tabs: Vec<TerminalStatus>, cx: &mut VisualTestContext) {
        let (commands, tabs) = tabs.into_iter().partition(|tab| tab.command.is_some());
        thread.status.terminals = tabs;
        thread.status.command_terminals = commands;
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
    }

    fn opened(cx: &mut TestAppContext) -> (ScriptedThread, &mut VisualTestContext) {
        let thread = ScriptedThread::new(cx, qa_turns(1, 1), 0, false);
        let (_, cx) = thread.open_at(size(px(1_400.), px(900.)), cx);
        cx.update(|_, cx| {
            cx.set_reduce_motion(true);
            crate::shortcut::init(cx);
        });
        draw_settled(cx);
        (thread, cx)
    }

    #[gpui::test]
    fn a_command_is_a_row_that_outlives_it_and_no_tab_of_the_drawer(cx: &mut TestAppContext) {
        let (mut thread, cx) = opened(cx);
        thread.status.active_terminal_id = Some(3);
        let shell = tab(3, None, None);
        list(
            &mut thread,
            vec![shell.clone(), tab(7, Some("npm test"), None)],
            cx,
        );
        let store = thread.store.clone();
        store.update(cx, |store, cx| {
            store.toggle_terminal_panel_for(THREAD.into(), cx)
        });
        draw_settled(cx);
        assert!(cx.debug_bounds("terminal-tab-3").is_some());
        assert!(cx.debug_bounds("terminal-tab-7").is_none());
        assert!(cx.debug_bounds("terminal-row-3").is_none());
        assert!(cx.debug_bounds("terminal-state-running-7").is_some());

        list(
            &mut thread,
            vec![shell, tab(7, Some("npm test"), Some(3))],
            cx,
        );
        assert!(cx.debug_bounds("terminal-state-exit-3-7").is_some());
        thread.clear_outgoing();
        store.update(cx, |store, cx| {
            store.close_terminal_for(THREAD.into(), 3, cx)
        });
        draw_settled(cx);
        assert!(
            !store.read_with(cx, |store, _| store
                .panel_state_for(Some(THREAD))
                .terminal_open),
            "the drawer shuts with its last tab, whatever commands are left"
        );
        click(cx, "terminal-row-close-7");
        let closes =
            |command: &Command| matches!(command, Command::CloseTerminal { terminal_id: 7, .. });
        assert!(thread.commands().iter().any(closes));
    }

    #[gpui::test]
    fn only_a_tab_the_model_used_is_outlined(cx: &mut TestAppContext) {
        let (mut thread, cx) = opened(cx);
        thread.status.active_terminal_id = Some(3);
        let used = TerminalStatus {
            used_by_model: true,
            ..tab(4, None, None)
        };
        list(&mut thread, vec![tab(3, None, None), used], cx);
        thread.store.update(cx, |store, cx| {
            store.toggle_terminal_panel_for(THREAD.into(), cx)
        });
        draw_settled(cx);
        assert!(cx.debug_bounds("terminal-tab-3").is_some());
        assert!(cx.debug_bounds("terminal-tab-3-outline").is_none());
        assert!(cx.debug_bounds("terminal-tab-4-outline").is_some());
    }

    #[gpui::test]
    fn a_restarted_command_is_counted_and_stopped_while_nothing_is_owed(cx: &mut TestAppContext) {
        let (mut thread, cx) = opened(cx);
        list(
            &mut thread,
            vec![
                tab(7, Some("npm test"), None),
                tab(8, Some("exit 0"), Some(0)),
            ],
            cx,
        );
        let running = thread.store.read_with(cx, |store, cx| {
            Background::of(store, THREAD, cx).map(|background| background.running())
        });
        assert_eq!(running, Some(1));
        assert!(cx.debug_bounds("background-stop-terminal:8").is_none());
        click(cx, "background-stop-terminal:7");
        let stop = Command::StopBackgroundTask {
            session_id: THREAD.into(),
            task_id: Some("terminal:7".into()),
        };
        assert!(thread.commands().contains(&stop));
    }

    #[gpui::test]
    fn a_running_command_has_the_keyboard_and_an_ended_one_lets_escape_close_it(
        cx: &mut TestAppContext,
    ) {
        let (mut thread, cx) = opened(cx);
        list(&mut thread, vec![tab(7, Some("npm init"), None)], cx);
        click(cx, "terminal-row-7");
        assert!(cx.debug_bounds("terminal-window-7").is_some());
        thread.clear_outgoing();
        cx.simulate_keystrokes("enter escape");
        draw_settled(cx);
        let typed: Vec<_> = thread
            .commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::TerminalInput { terminal_id, bytes } => Some((terminal_id, bytes)),
                _ => None,
            })
            .collect();
        assert_eq!(typed, [(7, b"\r".to_vec()), (7, b"\x1b".to_vec())]);
        assert!(cx.debug_bounds("terminal-window-7").is_some());

        thread.event(
            tcode_protocol::Topic::Terminal { terminal_id: 7 },
            tcode_protocol::ServerEvent::TerminalFrame {
                terminal_id: 7,
                frame: Box::new(tcode_protocol::terminal::TerminalFrame {
                    cols: 80,
                    rows: 24,
                    exited: true,
                    exit_code: Some(0),
                    ..Default::default()
                }),
            },
        );
        list(&mut thread, vec![tab(7, Some("npm init"), Some(0))], cx);
        click(cx, "terminal-window-restart");
        let asked: Vec<_> = thread
            .commands()
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    Command::ActivateTerminal { .. } | Command::RestartTerminal { .. }
                )
            })
            .collect();
        let session_id = THREAD.to_owned();
        assert_eq!(
            asked,
            [Command::RestartTerminal {
                session_id,
                terminal_id: Some(7)
            }]
        );
        cx.simulate_keystrokes("escape");
        draw_settled(cx);
        assert!(cx.debug_bounds("terminal-window-7").is_none());
    }
}
