use crate::ui_prelude::*;
use std::collections::HashMap;
use std::path::Path;

use agent::ItemStatus;
use serde_json::Value;
use tcode_core::session::TimelineEntry;

use super::window::{Argument, Chip, Header, Verb, section};
use super::{Bound, Call, ToolCtx, ToolView, bounded_text, copy_pairs, output_section};
use crate::chat::model::one_line;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};

const CONTROL: &[&str] = &["tcode_control"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Outline,
    Read,
    Search,
    SearchInItem,
    GetThread,
    ListThreads,
    ListMachines,
    Message,
    StartThread,
    Update,
    NotifyWhen,
    SettleSelf,
    SetTitle,
    Approve,
    Report,
    HandOver,
}

pub(in crate::chat) fn tool_call<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    let kind = match call.served_name(CONTROL)? {
        "outline" => Kind::Outline,
        "read" => Kind::Read,
        "search" => Kind::Search,
        "search_in_item" => Kind::SearchInItem,
        "get_thread" => Kind::GetThread,
        "list_threads" => Kind::ListThreads,
        "list_machines" => Kind::ListMachines,
        "send_message" => Kind::Message,
        "start_thread" | "start_thread_on_machine" => Kind::StartThread,
        "update_threads" | "control_thread" => Kind::Update,
        "notify_when" => Kind::NotifyWhen,
        "settle_self" => Kind::SettleSelf,
        "set_title" => Kind::SetTitle,
        "respond_approval" => Kind::Approve,
        "report_result" => Kind::Report,
        "hand_over" => Kind::HandOver,
        _ => return None,
    };
    call.input
        .is_object()
        .then(|| Box::new(Threads { kind }) as Box<dyn ToolView + 'a>)
}

struct Threads {
    kind: Kind,
}

pub(in crate::chat) struct Start<'a> {
    pub(in crate::chat) provider: Option<&'a str>,
    pub(in crate::chat) title: Option<String>,
    pub(in crate::chat) message: Option<&'a str>,
    pub(in crate::chat) subagent: bool,
    pub(in crate::chat) thread_id: Option<String>,
    pub(in crate::chat) running: bool,
    pub(in crate::chat) output: Option<&'a str>,
    pub(in crate::chat) machine: Option<&'a str>,
    pub(in crate::chat) link: Option<String>,
}

pub(in crate::chat) fn start(entry: &TimelineEntry) -> Option<Start<'_>> {
    let call = Call::of(entry)?;
    if !call.served(CONTROL, &["start_thread", "start_thread_on_machine"])
        || !matches!(call.status, ItemStatus::InProgress | ItemStatus::Completed)
    {
        return None;
    }
    let input = call.input;
    let answer = call
        .output
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok());
    let answered = |key: &str| {
        answer
            .as_ref()
            .and_then(|answer| string(answer, key))
            .map(str::to_owned)
    };
    let subagent = match &answer {
        Some(answer) => answer.get("subagent") == Some(&Value::Bool(true)),
        None => input.get("subagent") == Some(&Value::Bool(true)),
    };
    Some(Start {
        provider: string(input, "provider"),
        title: answered("title").or_else(|| string(input, "title").map(one_line)),
        message: string(input, "message"),
        subagent,
        thread_id: answered("thread_id"),
        running: call.status == ItemStatus::InProgress,
        output: call.output,
        machine: string(input, "machine"),
        link: answered("link"),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::chat) enum OutboundKind {
    Send,
    Watch,
    Interrupt,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::chat) enum SentHow {
    Steering,
    Starting,
    Joining,
    Queued,
    QueuedUnsupported,
    Scheduled,
    LegacySteered,
    LegacyQueued,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(in crate::chat) enum Outcome {
    Applied(Option<String>),
    NotApplied(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(in crate::chat) struct Target {
    pub(in crate::chat) thread_id: String,
    pub(in crate::chat) outcome: Option<Outcome>,
    pub(in crate::chat) how: Option<SentHow>,
    pub(in crate::chat) title: Option<String>,
    pub(in crate::chat) message_id: Option<String>,
    pub(in crate::chat) due: Option<u64>,
}

pub(in crate::chat) struct Outbound<'a> {
    pub(in crate::chat) kind: OutboundKind,
    pub(in crate::chat) targets: Vec<Target>,
    pub(in crate::chat) text: Option<&'a str>,
    pub(in crate::chat) attachments: Vec<String>,
    pub(in crate::chat) events: Vec<tcode_core::control::WatchEvent>,
    pub(in crate::chat) machine: Option<&'a str>,
    pub(in crate::chat) failure: Option<String>,
    pub(in crate::chat) input: &'a Value,
    pub(in crate::chat) output: Option<&'a str>,
}

fn sent_how(result: &Value, legacy_due: Option<u64>) -> Option<SentHow> {
    let delivery = string(result, "delivery").map(|delivery| match delivery {
        "steering" => Some(SentHow::Steering),
        "starting" => Some(SentHow::Starting),
        "joining" => Some(SentHow::Joining),
        "queued" => Some(SentHow::Queued),
        "queued_unsupported" => Some(SentHow::QueuedUnsupported),
        "scheduled" => Some(SentHow::Scheduled),
        _ => None,
    });
    match delivery {
        Some(how) => how,
        None => match string(result, "reason")? {
            "steered" => Some(SentHow::LegacySteered),
            "queued" => Some(SentHow::LegacyQueued),
            "started" => Some(SentHow::Starting),
            "scheduled" => legacy_due.map(|_| SentHow::Scheduled),
            _ => None,
        },
    }
}

fn outcome(result: &Value) -> Option<Outcome> {
    let reason = string(result, "reason").map(str::to_owned);
    Some(match string(result, "outcome")? {
        "applied" | "would_apply" => Outcome::Applied(reason),
        _ => Outcome::NotApplied(reason.unwrap_or_default()),
    })
}

fn control_op(input: &Value) -> Option<OutboundKind> {
    let changes = input.get("changes")?.as_array()?;
    let mut kinds = changes.iter().map(|change| match variant(change, "op") {
        Some("interrupt") => Some(OutboundKind::Interrupt),
        Some("cancel") => Some(OutboundKind::Cancel),
        _ => None,
    });
    let first = kinds.next()??;
    kinds.all(|kind| kind == Some(first)).then_some(first)
}

pub(in crate::chat) fn outbound(entry: &TimelineEntry) -> Option<Outbound<'_>> {
    let call = Call::of(entry)?;
    let kind = match call.served_name(CONTROL)? {
        "send_message" => OutboundKind::Send,
        "notify_when" => OutboundKind::Watch,
        "control_thread" => control_op(call.input)?,
        _ => return None,
    };
    let input = call.input;
    if !input.is_object() {
        return None;
    }
    let answer = call
        .output
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
        .filter(Value::is_object);
    let failure = match (&answer, call.status) {
        (None, ItemStatus::Failed) => Some(
            call.output
                .map(one_line)
                .filter(|output| !output.is_empty())
                .unwrap_or_else(|| tr_s!("tools.error")),
        ),
        _ => None,
    };
    let legacy_due = match input.get("mode") {
        Some(Value::Object(mode)) => mode
            .get("schedule")
            .and_then(|schedule| schedule.get("at"))
            .and_then(Value::as_u64),
        _ => None,
    };
    let results: Vec<&Value> = answer
        .as_ref()
        .and_then(|answer| answer.get("results"))
        .and_then(Value::as_array)
        .map(|results| results.iter().collect())
        .unwrap_or_default();
    let skipped: Vec<&Value> = answer
        .as_ref()
        .and_then(|answer| answer.get("skipped"))
        .and_then(Value::as_array)
        .map(|skipped| skipped.iter().collect())
        .unwrap_or_default();
    let ids: Vec<&str> = match kind {
        OutboundKind::Send | OutboundKind::Watch => strings(input, "thread_ids"),
        OutboundKind::Interrupt | OutboundKind::Cancel => input
            .get("changes")
            .and_then(Value::as_array)
            .map(|changes| {
                changes
                    .iter()
                    .filter_map(|change| string(change, "thread_id"))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let watched = answer
        .as_ref()
        .map(|answer| strings(answer, "thread_ids"))
        .unwrap_or_default();
    let targets = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let result = results
                .iter()
                .find(|result| string(result, "target") == Some(*id))
                .or_else(|| results.get(index))
                .copied()
                .or_else(|| {
                    skipped
                        .iter()
                        .find(|result| string(result, "target") == Some(*id))
                        .copied()
                });
            let outcome = match (kind, result) {
                (_, Some(result)) => outcome(result),
                (OutboundKind::Watch, None) if watched.contains(id) => Some(Outcome::Applied(None)),
                _ => None,
            };
            Target {
                thread_id: (*id).to_owned(),
                outcome,
                how: result.and_then(|result| sent_how(result, legacy_due)),
                title: result
                    .and_then(|result| string(result, "title"))
                    .map(one_line),
                message_id: result
                    .and_then(|result| string(result, "message_id"))
                    .map(str::to_owned),
                due: result
                    .and_then(|result| result.get("due"))
                    .and_then(Value::as_u64)
                    .or(legacy_due),
            }
        })
        .collect();
    let events = input
        .get("events")
        .and_then(Value::as_array)
        .map(|events| {
            events
                .iter()
                .filter_map(|event| serde_json::from_value(event.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Some(Outbound {
        kind,
        targets,
        text: carried(input),
        attachments: strings(input, "attachments")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        events,
        machine: string(input, "machine"),
        failure,
        input,
        output: call.output,
    })
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(in crate::chat) struct Anchor {
    pub(in crate::chat) thread_id: String,
    pub(in crate::chat) position: Option<u64>,
}

fn uuid_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes().get(..36)?;
    let ok = bytes.iter().enumerate().all(|(index, byte)| match index {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    });
    ok.then_some(36)
}

const THREAD_FIELDS: &[&str] = &[
    "thread_id",
    "thread_ids",
    "target",
    "new_thread_id",
    "parent_session_id",
    "parent",
    "children",
    "forked_from",
    "started_by",
];

fn anchors_in(text: &str, threads: bool, found: &mut Vec<Anchor>) {
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let boundary = index == 0
            || !text.as_bytes()[index - 1].is_ascii_alphanumeric()
                && text.as_bytes()[index - 1] != b'-';
        if boundary && let Some(len) = uuid_len(rest) {
            let thread_id = rest[..len].to_owned();
            let after = &rest[len..];
            let digits = after
                .strip_prefix('#')
                .map(|after| after.bytes().take_while(u8::is_ascii_digit).count())
                .unwrap_or(0);
            let position = (digits > 0)
                .then(|| after[1..=digits].parse().ok())
                .flatten();
            let anchor = Anchor {
                thread_id,
                position,
            };
            if (threads || anchor.position.is_some()) && !found.contains(&anchor) {
                found.push(anchor);
            }
            index += len + if digits > 0 { digits + 1 } else { 0 };
            continue;
        }
        index += rest.chars().next().map_or(1, char::len_utf8);
    }
}

fn named_in(value: &Value, threads: bool, found: &mut Vec<Anchor>) {
    match value {
        Value::String(text) => anchors_in(text, threads, found),
        Value::Array(items) => items.iter().for_each(|item| named_in(item, threads, found)),
        Value::Object(map) => map.iter().for_each(|(key, item)| {
            let threads =
                THREAD_FIELDS.contains(&key.as_str()) || key == "id" && map.contains_key("title");
            named_in(item, threads, found);
        }),
        _ => {}
    }
}

fn titles(value: &Value, found: &mut HashMap<String, String>) {
    match value {
        Value::Object(map) => {
            let id = map
                .get("thread_id")
                .or_else(|| map.get("id"))
                .or_else(|| map.get("target"))
                .and_then(Value::as_str);
            let title = map.get("title").and_then(Value::as_str);
            if let (Some(id), Some(title)) = (id, title)
                && uuid_len(id).is_some()
                && !title.trim().is_empty()
            {
                found
                    .entry(id.to_owned())
                    .or_insert_with(|| one_line(title));
            }
            map.values().for_each(|item| titles(item, found));
        }
        Value::Array(items) => items.iter().for_each(|item| titles(item, found)),
        _ => {}
    }
}

struct Named {
    anchors: Vec<Anchor>,
    titles: HashMap<String, String>,
}

impl Named {
    fn of(call: &Call<'_>) -> Self {
        let mut anchors = Vec::new();
        let output = call
            .output
            .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok());
        named_in(call.input, false, &mut anchors);
        let mut titles_found = HashMap::new();
        titles(call.input, &mut titles_found);
        if let Some(output) = &output {
            named_in(output, false, &mut anchors);
            titles(output, &mut titles_found);
        }
        let entries: Vec<String> = anchors
            .iter()
            .filter(|anchor| anchor.position.is_some())
            .map(|anchor| anchor.thread_id.clone())
            .collect();
        anchors.retain(|anchor| anchor.position.is_some() || !entries.contains(&anchor.thread_id));
        Self {
            anchors,
            titles: titles_found,
        }
    }

    fn thread(&self, thread_id: &str) -> String {
        if thread_id == "self" {
            return tr_s!("tools.this_thread");
        }
        self.titles
            .get(thread_id)
            .cloned()
            .unwrap_or_else(|| thread_id.chars().take(8).collect())
    }

    fn label(&self, anchor: &Anchor) -> String {
        match anchor.position {
            Some(position) => format!("{} #{position}", self.thread(&anchor.thread_id)),
            None => self.thread(&anchor.thread_id),
        }
    }

    fn threads(&self, ids: &[&str]) -> String {
        crate::i18n::join_list(ids.iter().map(|id| self.thread(id)))
    }
}

fn string<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.trim().is_empty())
}

fn strings<'v>(value: &'v Value, key: &str) -> Vec<&'v str> {
    match value.get(key) {
        Some(Value::String(text)) => vec![text.as_str()],
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn targets(input: &Value) -> Vec<&str> {
    let mut ids = strings(input, "thread_ids");
    ids.extend(strings(input, "thread_id"));
    if let Some(changes) = input.get("changes").and_then(Value::as_array) {
        ids.extend(
            changes
                .iter()
                .filter_map(|change| string(change, "thread_id")),
        );
    }
    ids
}

fn carried(input: &Value) -> Option<&str> {
    string(input, "text")
        .or_else(|| string(input, "message"))
        .or_else(|| string(input, "note"))
}

fn variant<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    match value.get(key)? {
        Value::String(name) => Some(name),
        Value::Object(fields) => fields.keys().next().map(String::as_str),
        _ => None,
    }
}

impl Threads {
    fn verb(&self) -> Verb {
        Verb(match self.kind {
            Kind::Outline => "outline",
            Kind::Read => "read",
            Kind::Search | Kind::SearchInItem => "search",
            Kind::GetThread => "look_up",
            Kind::ListThreads => "list_threads",
            Kind::ListMachines => "list_machines",
            Kind::Message => "message",
            Kind::StartThread => "start_thread",
            Kind::Update => "update_threads",
            Kind::NotifyWhen => "notify_when",
            Kind::SettleSelf => "settle_self",
            Kind::SetTitle => "set_title",
            Kind::Approve => "approve",
            Kind::Report => "report",
            Kind::HandOver => "hand_over",
        })
    }

    fn argument(&self, call: &Call<'_>, named: &Named) -> Option<Argument> {
        let argument = self.acted_on(call, named);
        match string(call.input, "machine") {
            Some(machine) => Some(argument.unwrap_or_default().machine(machine)),
            None => argument,
        }
    }

    fn acted_on(&self, call: &Call<'_>, named: &Named) -> Option<Argument> {
        let input = call.input;
        let threads = || named.threads(&targets(input));
        let entry = || {
            named
                .anchors
                .iter()
                .find(|anchor| anchor.position.is_some())
        };
        match self.kind {
            Kind::Outline | Kind::GetThread | Kind::Message => Argument::plain(threads()),
            Kind::Read => {
                let mut range = Vec::new();
                [string(input, "from"), string(input, "to")]
                    .into_iter()
                    .flatten()
                    .for_each(|text| anchors_in(text, false, &mut range));
                let text = match range.as_slice() {
                    [
                        Anchor {
                            thread_id,
                            position: Some(from),
                        },
                        Anchor {
                            thread_id: to_thread,
                            position: Some(to),
                        },
                    ] if thread_id == to_thread => {
                        format!("{} #{from}–#{to}", named.thread(thread_id))
                    }
                    [from, ..] => named.label(from),
                    [] => entry()
                        .map(|anchor| named.label(anchor))
                        .unwrap_or_default(),
                };
                Argument::plain(text)
            }
            Kind::Search => Argument::plain(
                string(input, "query").map(one_line).unwrap_or_default(),
            )
            .map(|argument| {
                let scope = targets(input);
                argument.detail((!scope.is_empty()).then(|| named.threads(&scope)))
            }),
            Kind::SearchInItem => {
                Argument::plain(string(input, "query").map(one_line).unwrap_or_default())
                    .map(|argument| argument.detail(entry().map(|anchor| named.label(anchor))))
            }
            Kind::ListMachines => None,
            Kind::ListThreads => Argument::plain(
                string(input, "title_query")
                    .or_else(|| string(input, "scope"))
                    .map(one_line)
                    .unwrap_or_default(),
            ),
            Kind::StartThread => {
                let model = [string(input, "provider"), string(input, "model")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                Argument::plain(string(input, "title").map(one_line).unwrap_or_default())
                    .map(|argument| argument.detail(Some(model)))
            }
            Kind::Update => {
                let changes = input
                    .get("changes")
                    .and_then(Value::as_array)
                    .map(|changes| {
                        changes
                            .iter()
                            .map(|change| {
                                let op = variant(change, "op").unwrap_or_default();
                                let thread = string(change, "thread_id")
                                    .map(|id| named.thread(id))
                                    .unwrap_or_default();
                                format!("{op} {thread}").trim().to_owned()
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                Argument::plain(changes)
            }
            Kind::NotifyWhen => Argument::plain(threads()),
            Kind::SettleSelf => Argument::plain(variant(input, "when").unwrap_or_default()),
            Kind::SetTitle => Argument::plain(
                call.output
                    .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
                    .and_then(|answer| string(&answer, "title").map(one_line))
                    .or_else(|| string(input, "title").map(one_line))
                    .unwrap_or_default(),
            ),
            Kind::Approve => Argument::plain(
                string(input, "option")
                    .or_else(|| {
                        (input.get("cancel") == Some(&Value::Bool(true))).then_some("cancel")
                    })
                    .unwrap_or_default(),
            ),
            Kind::Report | Kind::HandOver => Argument::plain(
                carried(input)
                    .and_then(super::window::first_line)
                    .map(|line| one_line(line.trim_start_matches('#').trim()))
                    .unwrap_or_default(),
            ),
        }
    }

    fn count(&self, call: &Call<'_>) -> Option<Chip> {
        let output = serde_json::from_str::<Value>(call.output?.trim()).ok()?;
        if self.kind == Kind::ListMachines {
            let machines = output.get("machines")?.as_array()?.len();
            return Some(Chip::Count(super::counted(
                "machines.dispatch.machines",
                machines,
            )));
        }
        let total = output.get("total")?.as_u64()? as usize;
        let key = match self.kind {
            Kind::Search => "tools.hits",
            Kind::ListThreads => "tools.threads",
            _ => return None,
        };
        Some(Chip::Count(super::counted(key, total)))
    }
}

impl ToolView for Threads {
    fn header(&self, call: &Call<'_>, _cwd: &Path) -> Header {
        let named = Named::of(call);
        let icon = match self.kind {
            Kind::Search | Kind::SearchInItem | Kind::ListThreads => IconName::Search,
            Kind::ListMachines => IconName::Network,
            Kind::StartThread => IconName::Bot,
            Kind::Report => IconName::FileText,
            Kind::NotifyWhen => IconName::Bell,
            Kind::HandOver => IconName::ArrowRightLeft,
            _ => IconName::MessageSquare,
        };
        let header = Header::new(icon, self.verb())
            .argument(self.argument(call, &named))
            .chip(self.count(call));
        match self.kind {
            Kind::SetTitle => header.undone_when_failed(),
            _ => header,
        }
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> AnyElement {
        let named = Named::of(call);
        let machine = string(call.input, "machine");
        let links = (!named.anchors.is_empty()).then(|| {
            let cx = ctx.app();
            let links = named.anchors.iter().enumerate().map(|(index, anchor)| {
                thread_link(
                    call.id(),
                    index,
                    named.label(anchor),
                    anchor.clone(),
                    machine,
                    cx,
                )
            });
            section(
                &tr!("tools.threads_caption"),
                h_flex().full_min().gap_2().flex_wrap().children(links),
                cx,
            )
            .into_any_element()
        });
        let carried = carried(call.input).map(|text| {
            let text = bounded_text(call.entry, "carried", text, false, Bound::HEAD, ctx);
            section(&tr!("tools.message"), text, ctx.app()).into_any_element()
        });
        let output = (call.status != ItemStatus::InProgress)
            .then(|| output_section(call, Bound::HEAD, ctx))
            .flatten();
        super::body(links.into_iter().chain(carried).chain(output))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        copy_pairs(
            carried(call.input)
                .map(|text| ("chat.copy_text", text))
                .into_iter()
                .chain([("chat.copy_output", call.output.unwrap_or_default())]),
        )
    }
}

fn thread_link(
    call_id: &str,
    index: usize,
    label: String,
    anchor: Anchor,
    machine: Option<&str>,
    cx: &gpui::App,
) -> impl gpui::IntoElement {
    let theme = cx.theme();
    let selector = format!("tool-thread-{call_id}-{index}");
    let url = match (machine, anchor.position) {
        (Some(machine), Some(position)) => {
            format!("tcode-thread://{}@{machine}#{position}", anchor.thread_id)
        }
        (Some(machine), None) => format!("tcode-thread://{}@{machine}", anchor.thread_id),
        (None, position) => crate::markdown::OpenThreadAnchor {
            thread_id: anchor.thread_id.clone(),
            position,
        }
        .url(),
    };
    let closed = machine
        .map(|machine| crate::machines::machine(machine, cx))
        .filter(|machine| machine.store.is_none())
        .map(|machine| crate::machines::not_open(&machine.name));
    let machine = machine.map(str::to_owned);
    let accent = theme.accent;
    let link = div()
        .id(SharedString::from(selector.clone()))
        .dbg(selector)
        .flex_none()
        .max_w(gpui::px(320.))
        .overflow_hidden()
        .px_1()
        .rounded(crate::material::radius_chip(cx))
        .text_secondary(false, cx)
        .child(fade_text(label));
    let link = match closed {
        Some(closed) => link
            .text_color(theme.muted_foreground)
            .with_text_tooltip(closed.to_string()),
        None => link
            .cursor_pointer()
            .hover(move |link| link.bg(accent))
            .text_color(theme.link)
            .on_click(move |_, window, cx| match &machine {
                Some(machine) => {
                    crate::machines::open_thread(machine, &anchor.thread_id, anchor.position, cx);
                }
                None => window.dispatch_action(
                    Box::new(crate::markdown::OpenThreadAnchor {
                        thread_id: anchor.thread_id.clone(),
                        position: anchor.position,
                    }),
                    cx,
                ),
            }),
    };
    link.context_menu(move |menu, _, _| menu.menu(tr_s!("tools.copy_link"), CopyText(url.clone())))
}
