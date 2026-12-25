use crate::ui_prelude::*;
use std::path::Path;

use agent::McpRegistration;
use gpui_base::StyledExt as _;
use serde::Deserialize;
use tcode_core::control::{action, typed};
use tcode_core::notice::{TerminalEnding, TerminalNotice};
use tcode_core::session::{EntryContent, TimelineEntry};

use super::window::{Argument, Header, Verb, first_line};
use super::{Bound, Call, ToolCtx, ToolView, bounded_text, copy_pairs, output_section};
use crate::chat::command_terminals::RunState;
use crate::chat::tcode_plugins::{Card, ClientPlugin};
use crate::chat::timeline::TimelineView;
use crate::material::{TOUCH_TARGET, event_card};

pub(in crate::chat) const PLUGIN: ClientPlugin = ClientPlugin {
    id: tcode_core::plugin::TERMINAL,
    name: || tr!("control.settings.terminal_plugin_enabled").into(),
    summary: |on| {
        if on {
            tr!("control.settings.terminal_plugin_enabled_description")
        } else {
            tr!("control.settings.terminal_plugin_enabled_off_description")
        }
        .into()
    },
    follows_control: true,
    row: tool_call,
    card: Card {
        claims: |entry| run_record(entry).is_some(),
        compose: compose_run,
    },
};

const TOOLS: [&str; 6] = [
    "terminal_list",
    "terminal_open",
    "terminal_run",
    "terminal_type",
    "terminal_read",
    "terminal_close",
];

const CARD_HEADER_HEIGHT: f32 = TOUCH_TARGET + 18.;

#[derive(Default, Deserialize)]
struct Input<'a> {
    #[serde(default, borrow)]
    command: Option<&'a str>,
    #[serde(default, borrow)]
    text: Option<&'a str>,
}

struct TerminalView<'a> {
    verb: &'static str,
    input: Input<'a>,
}

fn tool_call<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    let name = call.served_name(&[McpRegistration::SERVER_NAME_TERMINAL])?;
    let verb = TOOLS.into_iter().find(|tool| *tool == name)?;
    Some(Box::new(TerminalView {
        verb,
        input: call.input().unwrap_or_default(),
    }))
}

impl ToolView for TerminalView<'_> {
    fn header(&self, _call: &Call<'_>, _cwd: &Path) -> Header {
        let argument = match (self.input.command, self.input.text) {
            (Some(command), _) => first_line(command),
            (None, text) => text.map(typed),
        };
        Header::new(IconName::SquareTerminal, Verb(self.verb))
            .undone_when_failed()
            .argument(argument.and_then(Argument::mono))
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> AnyElement {
        let given = self
            .input
            .command
            .map(str::to_owned)
            .or_else(|| self.input.text.map(typed_lines))
            .map(|given| bounded_text(call.entry, "given", &given, true, Bound::OUTPUT, ctx));
        let output = output_section(call, Bound::OUTPUT, ctx);
        super::body(given.into_iter().chain(output))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        copy_pairs([
            ("chat.copy_command", self.input.command.unwrap_or_default()),
            ("chat.copy_text", self.input.text.unwrap_or_default()),
            ("chat.copy_output", call.output.unwrap_or_default()),
        ])
    }
}

pub(in crate::chat) fn typed_lines(text: &str) -> String {
    text.split_inclusive(['\r', '\n'])
        .map(typed)
        .collect::<Vec<_>>()
        .join("\n")
}

fn run_record(entry: &TimelineEntry) -> Option<(&agent::ControlAction, u64)> {
    match &entry.content {
        EntryContent::ControlAction(control) if control.action == action::TERMINAL_RUN => {
            Some((control, control.terminal?))
        }
        _ => None,
    }
}

fn compose_run(
    view: &mut TimelineView,
    entry: &TimelineEntry,
    _: &mut Window,
    cx: &mut Context<TimelineView>,
) -> AnyElement {
    let Some((run, terminal)) = run_record(entry) else {
        unreachable!("the card claims run records only");
    };
    let id = &entry.id;
    let status = view
        .workspace_store
        .read(cx)
        .session_status_for(view.session_id.as_deref(), cx);
    let cwd = status.map(|status| status.cwd.clone()).unwrap_or_default();
    let state = status.map(|status| RunState::of(status, terminal));
    let form = if matches!(state, Some(RunState::Owed { .. })) {
        agent::ItemStatus::InProgress
    } else {
        agent::ItemStatus::Completed
    };
    let touch = view.window_state.read(cx).compact;
    let origin = ss!("terminal-run-{id}");
    let show = view
        .terminal_link(terminal, Some(origin.clone()), cx)
        .map(|on_click| {
            Button::new(ss!("terminal-run-show-{id}"))
                .dbg(format!("terminal-run-show-{id}"))
                .ghost_sm()
                .touch(touch)
                .flex_none()
                .label(tr!("chat.terminal.show"))
                .on_click(move |event, window, cx| on_click(event, window, cx))
        });
    let command = bounded_text(
        entry,
        "command",
        run.command.as_deref().unwrap_or_default(),
        true,
        Bound::OUTPUT,
        &mut ToolCtx {
            chat: view,
            cx,
            cwd: &cwd,
            images_inline: false,
        },
    );
    let cut = run.cut.map(|bytes| {
        crate::typography::secondary(tr!("chat.terminal.cut", count = bytes), touch, cx)
    });
    let label = run.detail.clone().map(|label| {
        div()
            .full_min()
            .text_token(&cx.theme().tokens.typography.sm)
            .child(label)
    });
    let card = kids!(
        event_card::event_card(cx).dbg(origin.to_string()),
        kids!(
            event_card::header(true, cx).min_h(px(CARD_HEADER_HEIGHT)),
            event_card::icon_tile(IconName::SquareTerminal, cx),
            kids!(
                v_flex().grow_clip().items_start().gap(px(2.)),
                div()
                    .full_min()
                    .text_token(&cx.theme().tokens.typography.sm)
                    .font_medium()
                    .child(Verb("terminal_run").text(form)),
                ..label,
                ..state.and_then(|state| state.chip(id, cx))
            ),
            ..show
        ),
        kids!(event_card::section(cx), command, ..cut)
    );
    view.side_origins.mark(origin, px(event_card::RADIUS), card)
}

pub(in crate::chat) fn ending_sentence(ending: TerminalEnding) -> String {
    match ending {
        TerminalEnding::Exited(code) => tr!("chat.woke.terminal_exited_code", code = code),
        TerminalEnding::Ended => tr!("chat.woke.terminal_ended"),
        TerminalEnding::Closed => tr!("chat.woke.terminal_closed"),
        TerminalEnding::Stopped => tr!("chat.woke.terminal_stopped"),
        TerminalEnding::Restarted => tr!("chat.woke.terminal_restarted"),
        TerminalEnding::Deadline(seconds) => {
            tr!("chat.woke.terminal_deadline", seconds = seconds)
        }
    }
    .into_owned()
}

pub(in crate::chat) fn told_detail(told: &TerminalNotice<'_>) -> String {
    match told.label {
        Some(label) => format!("{label} · {}", told.command),
        None => told.command.to_owned(),
    }
}
