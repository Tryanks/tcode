use crate::pull_request_watch::{self, WatchNotice};

pub const CONTROL_CALLBACK_PREFIX: &str = "[control] ";
pub const TERMINAL_CALLBACK_PREFIX: &str = "[control] terminal ";
pub const ORCHESTRATE_CALLBACK_PREFIX: &str = "[orchestrate] thread ";
pub const ORCHESTRATE_APPROVAL_PHRASE: &str = "is waiting for approval: ";
pub const ORCHESTRATE_QUESTION_PHRASE: &str = "is asking (";
pub const ORCHESTRATE_APPROVAL_ID_PHRASE: &str = " (approval_id: ";
pub const ORCHESTRATE_QUESTION_ID_PHRASE: &str = "question_id: ";
pub const ORCHESTRATE_QUESTIONS_PHRASE: &str = "). Questions: ";
pub const ORCHESTRATE_REPORT_LABEL: &str = "Result (reported via report_result):\n";
pub const ORCHESTRATE_FALLBACK_LABEL: &str =
    "Final message (the child ended without report_result; this is a fallback, not its report):\n";

pub const CHILD_REPORT_REMINDER: &str = include_str!("../../../assets/subagents/reminder.md");

pub const CHILD_REPORT_FOOTER: &str = "\n\n---\nThe tcode_control report_result tool is the only channel through which your work reaches the thread that started you as its subagent; it cannot see your transcript, and your own turns, waits, background tasks and wake-ups never reach it. When your work is complete, send your complete final report through it once, then end your turn. Make the report self-contained: for a discussion, give your reasoning, recommendations, disagreements, and open questions; for execution, include files changed and commands actually run with their outcomes. Include the evidence behind your conclusions. Only if the tool call fails, write that same complete report as your final message instead — it is sent back as the fallback.";

const CHILD_REPORT_FOOTER_STARTS: [&str; 2] = [
    "\n\n---\nThe tcode_control report_result tool",
    "\n\n---\nThe tcode_report report_result tool",
];

pub fn split_brief(text: &str) -> (&str, Option<&str>) {
    let at = text
        .strip_suffix(CHILD_REPORT_FOOTER)
        .map(str::len)
        .or_else(|| {
            CHILD_REPORT_FOOTER_STARTS
                .iter()
                .filter_map(|start| text.rfind(start))
                .max()
        });
    match at {
        Some(at) => (&text[..at], Some(&text[at..])),
        None => (text, None),
    }
}

pub fn thread_ref(thread_id: &str, machine: Option<&str>) -> String {
    match machine {
        Some(machine) => format!("{thread_id}@{machine}"),
        None => thread_id.to_owned(),
    }
}

fn split_thread_ref(named: &str) -> (&str, Option<&str>) {
    match named.split_once('@') {
        Some((thread, machine)) if !machine.is_empty() => (thread, Some(machine)),
        _ => (named, None),
    }
}

pub fn callback_header(child_id: &str, machine: Option<&str>, title: &str) -> String {
    format!(
        "{ORCHESTRATE_CALLBACK_PREFIX}{} (\"{title}\")",
        thread_ref(child_id, machine)
    )
}

pub fn control_header(thread_id: &str, machine: Option<&str>, title: &str) -> String {
    format!(
        "thread {} ({})",
        thread_ref(thread_id, machine),
        serde_json::to_string(title).unwrap_or_default()
    )
}

pub fn on_machine(text: &str, thread_id: &str, machine: &str) -> String {
    if let Some(callback) = parse_callback(text)
        && callback.child_id == thread_id
        && callback.machine.is_none()
    {
        let here = callback_header(thread_id, None, &callback.title);
        if let Some(rest) = text.strip_prefix(&here) {
            return format!(
                "{}{rest}",
                callback_header(thread_id, Some(machine), &callback.title)
            );
        }
    }
    if let Some(message) = text.strip_prefix(CONTROL_CALLBACK_PREFIX)
        && let Some(thread) = control_thread(message)
        && thread.thread_id == thread_id
        && thread.machine.is_none()
    {
        let here = control_header(thread_id, None, &thread.title);
        if let Some(rest) = message.strip_prefix(&here) {
            return format!(
                "{CONTROL_CALLBACK_PREFIX}{}{rest}",
                control_header(thread_id, Some(machine), &thread.title)
            );
        }
    }
    text.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlThread<'a> {
    pub thread_id: &'a str,
    pub machine: Option<&'a str>,
    pub title: String,
}

pub fn control_thread(message: &str) -> Option<ControlThread<'_>> {
    let (named, rest) = message.strip_prefix("thread ")?.split_once(" (")?;
    let mut titles = serde_json::Deserializer::from_str(rest).into_iter::<String>();
    let title = titles.next()?.ok()?;
    if !rest[titles.byte_offset()..].starts_with(')') {
        return None;
    }
    let (thread_id, machine) = split_thread_ref(named);
    Some(ControlThread {
        thread_id,
        machine,
        title,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalEnding {
    Exited(i32),
    Ended,
    Closed,
    Stopped,
    Restarted,
    Deadline(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalNotice<'a> {
    pub terminal: u64,
    pub ending: TerminalEnding,
    pub label: Option<&'a str>,
    pub command: &'a str,
}

const TERMINAL_EXITED_PHRASE: &str = "exited with code ";
const TERMINAL_DEADLINE_PHRASE: &str = "was stopped at its deadline of ";
const TERMINAL_LABEL_PHRASE: &str = " (waited for: ";
const TERMINAL_NOTICE_COMMAND_CHARS: usize = 200;

impl TerminalEnding {
    fn words(self) -> String {
        match self {
            Self::Exited(code) => format!("{TERMINAL_EXITED_PHRASE}{code}"),
            Self::Ended => "ended without an exit code".into(),
            Self::Closed => "was closed by the user before its command exited".into(),
            Self::Stopped => "was stopped by the user".into(),
            Self::Restarted => "was restarted by the user before its command exited".into(),
            Self::Deadline(secs) => format!("{TERMINAL_DEADLINE_PHRASE}{secs} s"),
        }
    }

    fn read(message: &str) -> Option<(Self, &str)> {
        if let Some(rest) = message.strip_prefix(TERMINAL_EXITED_PHRASE) {
            let end = rest.find([' ', ':'])?;
            return Some((Self::Exited(rest[..end].parse().ok()?), &rest[end..]));
        }
        if let Some(rest) = message.strip_prefix(TERMINAL_DEADLINE_PHRASE) {
            let end = rest.find(" s")?;
            return Some((Self::Deadline(rest[..end].parse().ok()?), &rest[end + 2..]));
        }
        [Self::Ended, Self::Closed, Self::Stopped, Self::Restarted]
            .into_iter()
            .find_map(|ending| Some((ending, message.strip_prefix(&ending.words())?)))
    }
}

pub fn terminal_notice_text(
    terminal: u64,
    ending: TerminalEnding,
    label: Option<&str>,
    command: &str,
) -> String {
    let line = command.trim_start().lines().next().unwrap_or_default();
    let (kept, cut) = match line.char_indices().nth(TERMINAL_NOTICE_COMMAND_CHARS) {
        Some((end, _)) => (&line[..end], "…"),
        None => (line, ""),
    };
    let waited = label
        .map(|label| format!("{TERMINAL_LABEL_PHRASE}{label})"))
        .unwrap_or_default();
    format!(
        "{TERMINAL_CALLBACK_PREFIX}{terminal} {}{waited}: {kept}{cut}",
        ending.words()
    )
}

pub fn terminal_notice(message: &str) -> Option<TerminalNotice<'_>> {
    let (terminal, rest) = message.strip_prefix("terminal ")?.split_once(' ')?;
    let (ending, rest) = TerminalEnding::read(rest)?;
    let (label, command) = match rest.strip_prefix(TERMINAL_LABEL_PHRASE) {
        Some(rest) => {
            let (label, command) = rest.split_once("): ")?;
            (Some(label), command)
        }
        None => (None, rest.strip_prefix(": ")?),
    };
    Some(TerminalNotice {
        terminal: terminal.parse().ok()?,
        ending,
        label,
        command,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackClass {
    Orchestrate,
    Watch,
    Terminal,
}

pub fn callback_class(text: &str) -> CallbackClass {
    if text.starts_with(TERMINAL_CALLBACK_PREFIX) {
        CallbackClass::Terminal
    } else if text.starts_with(CONTROL_CALLBACK_PREFIX) {
        CallbackClass::Watch
    } else {
        CallbackClass::Orchestrate
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostNotice {
    Orchestrate(Vec<OrchestrateCallback>),
    PullRequest {
        number: u64,
        notice: WatchNotice,
    },
    ReportReminder,
    HandOver {
        to: agent::DualRole,
        note: Option<String>,
    },
    Control(Vec<String>),
}

pub fn host_notice(text: &str) -> Option<HostNotice> {
    if let Some((number, notice)) = pull_request_watch::parse_message(text) {
        return Some(HostNotice::PullRequest { number, notice });
    }
    if text.trim() == CHILD_REPORT_REMINDER.trim() {
        return Some(HostNotice::ReportReminder);
    }
    if let Some((to, note)) = crate::dual::parse_hand_over(text) {
        return Some(HostNotice::HandOver {
            to,
            note: note.map(str::to_owned),
        });
    }
    if let Some(messages) = parse_control(text) {
        return Some(HostNotice::Control(messages));
    }
    parse_callbacks(text).map(HostNotice::Orchestrate)
}

fn parse_control(text: &str) -> Option<Vec<String>> {
    text.split("\n\n")
        .map(|message| {
            message
                .strip_prefix(CONTROL_CALLBACK_PREFIX)
                .map(str::to_owned)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackEvent {
    Ended(String),
    Approval,
    Question,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrateCallback {
    pub child_id: String,
    pub machine: Option<String>,
    pub title: String,
    pub event: CallbackEvent,
    pub body: String,
}

impl OrchestrateCallback {
    pub fn report(&self) -> Option<&str> {
        if !matches!(self.event, CallbackEvent::Ended(_)) {
            return None;
        }
        if let Some(report) = self.body.strip_prefix(ORCHESTRATE_REPORT_LABEL) {
            return Some(report);
        }
        Some(
            self.body
                .strip_prefix(ORCHESTRATE_FALLBACK_LABEL)
                .unwrap_or(&self.body),
        )
    }

    pub fn request_summary(&self) -> Option<String> {
        match self.event {
            CallbackEvent::Ended(_) => None,
            CallbackEvent::Approval => {
                let rest = self.body.strip_prefix(ORCHESTRATE_APPROVAL_PHRASE)?;
                let end = rest.find(ORCHESTRATE_APPROVAL_ID_PHRASE)?;
                Some(rest[..end].to_owned())
            }
            CallbackEvent::Question => {
                let questions = self.questions()?;
                let asked = questions
                    .iter()
                    .map(|question| {
                        if question.question.trim().is_empty() {
                            question.header.trim()
                        } else {
                            question.question.trim()
                        }
                    })
                    .filter(|asked| !asked.is_empty())
                    .collect::<Vec<_>>();
                (!asked.is_empty()).then(|| asked.join(" · "))
            }
        }
    }

    pub fn request_id(&self) -> Option<&str> {
        match self.event {
            CallbackEvent::Ended(_) => None,
            CallbackEvent::Approval => {
                let (_, rest) = self.body.split_once(ORCHESTRATE_APPROVAL_ID_PHRASE)?;
                rest.split_once(')').map(|(id, _)| id)
            }
            CallbackEvent::Question => {
                let rest = self.body.strip_prefix(ORCHESTRATE_QUESTION_PHRASE)?;
                let rest = rest.strip_prefix(ORCHESTRATE_QUESTION_ID_PHRASE)?;
                rest.split_once(';').map(|(id, _)| id)
            }
        }
    }

    pub fn questions(&self) -> Option<Vec<agent::UserInputQuestion>> {
        if self.event != CallbackEvent::Question {
            return None;
        }
        let (_, rest) = self.body.split_once(ORCHESTRATE_QUESTIONS_PHRASE)?;
        serde_json::Deserializer::from_str(rest)
            .into_iter::<Vec<agent::UserInputQuestion>>()
            .next()?
            .ok()
    }
}

fn parse_callbacks(text: &str) -> Option<Vec<OrchestrateCallback>> {
    let separator = format!("\n\n{ORCHESTRATE_CALLBACK_PREFIX}");
    let mut callbacks = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices(&separator) {
        if parse_callback(&text[at + 2..]).is_none() {
            continue;
        }
        callbacks.push(parse_callback(&text[start..at])?);
        start = at + 2;
    }
    callbacks.push(parse_callback(&text[start..])?);
    Some(callbacks)
}

fn parse_callback(text: &str) -> Option<OrchestrateCallback> {
    let rest = text.strip_prefix(ORCHESTRATE_CALLBACK_PREFIX)?;
    let open = rest.find(" (\"")?;
    let (child_id, machine) = split_thread_ref(&rest[..open]);
    let after = &rest[open + 3..];
    if child_id.is_empty() || rest[..open].contains(char::is_whitespace) {
        return None;
    }
    for (phrase, event) in [
        (ORCHESTRATE_APPROVAL_PHRASE, CallbackEvent::Approval),
        (ORCHESTRATE_QUESTION_PHRASE, CallbackEvent::Question),
    ] {
        if let Some(close) = after.find(&format!("\") {phrase}")) {
            return Some(OrchestrateCallback {
                child_id: child_id.to_owned(),
                machine: machine.map(str::to_owned),
                title: after[..close].to_owned(),
                event,
                body: after[close + 3..].to_owned(),
            });
        }
    }
    let (first_line, body) = after.split_once('\n').unwrap_or((after, ""));
    let close = first_line.rfind("\") ")?;
    let state = first_line[close + 3..]
        .split('.')
        .next()
        .unwrap_or("")
        .trim();
    if state.is_empty() || state.contains(char::is_whitespace) {
        return None;
    }
    Some(OrchestrateCallback {
        child_id: child_id.to_owned(),
        machine: machine.map(str::to_owned),
        title: first_line[..close].to_owned(),
        event: CallbackEvent::Ended(state.to_owned()),
        body: body.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn callbacks(text: &str) -> Vec<OrchestrateCallback> {
        match host_notice(text) {
            Some(HostNotice::Orchestrate(callbacks)) => callbacks,
            other => panic!("not a callback: {other:?}"),
        }
    }

    #[test]
    fn a_brief_splits_from_the_footer_any_release_added() {
        let brief = "Fix the flaky test.\n\n---\nKeep the rule above.";
        let current = format!("{brief}{CHILD_REPORT_FOOTER}");
        assert_eq!(split_brief(&current), (brief, Some(CHILD_REPORT_FOOTER)));
        let older = "\n\n---\nThe tcode_report report_result tool is the only channel through which your work reaches the orchestrator that dispatched you.";
        let released = format!("{brief}{older}");
        assert_eq!(split_brief(&released), (brief, Some(older)));
        assert_eq!(split_brief(brief), (brief, None));
    }

    #[test]
    fn endings_read_the_wire_format() {
        let [normal] = &callbacks(
            "[orchestrate] thread child-7 (\"Investigate zed terminal\") reported. tokens: input 5, output 3, total 8.\nResult (reported via report_result):\nHere is the report.\nSecond line.",
        )[..] else {
            panic!("one callback");
        };
        assert_eq!(normal.child_id, "child-7");
        assert_eq!(normal.title, "Investigate zed terminal");
        assert_eq!(normal.event, CallbackEvent::Ended("reported".into()));
        assert_eq!(normal.report(), Some("Here is the report.\nSecond line."));

        let [quoted] =
            &callbacks("[orchestrate] thread abc (\"He said \"hi\" twice\") failed.\nbody")[..]
        else {
            panic!("one callback");
        };
        assert_eq!(quoted.title, "He said \"hi\" twice");
        assert_eq!(quoted.event, CallbackEvent::Ended("failed".into()));
        assert_eq!(quoted.body, "body");

        let [no_body] = &callbacks("[orchestrate] thread c (\"Title\") completed.")[..] else {
            panic!("one callback");
        };
        assert_eq!(no_body.body, "");

        assert_eq!(host_notice("Please run the tests"), None);
        assert_eq!(host_notice("[orchestrate] thread only-a-header"), None);
    }

    #[test]
    fn merged_callbacks_split_at_each_header() {
        let merged = callbacks(
            "[orchestrate] thread a (\"First\") reported.\nResult (reported via report_result):\npara one\n\npara two\n\n[orchestrate] thread b (\"Second\") failed.\nthe provider closed",
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].child_id, "a");
        assert_eq!(merged[0].report(), Some("para one\n\npara two"));
        assert_eq!(merged[1].child_id, "b");
        assert_eq!(merged[1].body, "the provider closed");
    }

    #[test]
    fn approvals_and_questions_are_requests_not_results() {
        let [approval] = &callbacks(
            "[orchestrate] thread kid (\"Fix (\"x\")\") is waiting for approval: Bash: rm -rf build (approval_id: r1). Native options: [{\"id\":\"allow\",\"label\":\"Allow\") \"}]. The user answers in the child thread.",
        )[..] else {
            panic!("one callback");
        };
        assert_eq!(approval.title, "Fix (\"x\")");
        assert_eq!(approval.event, CallbackEvent::Approval);
        assert!(approval.body.starts_with("is waiting for approval: Bash"));
        assert_eq!(approval.report(), None);
        assert_eq!(
            approval.request_summary().as_deref(),
            Some("Bash: rm -rf build")
        );
        assert_eq!(approval.request_id(), Some("r1"));

        let [question] = &callbacks(
            "[orchestrate] thread kid (\"Fix\") is asking (question_id: q1; the child is blocked until it is answered). Questions: [{\"id\":\"a\",\"header\":\"Scope\",\"question\":\"Touch the tests too?\",\"options\":[],\"multi_select\":false},{\"id\":\"b\",\"header\":\"Branch\",\"question\":\"\",\"options\":[],\"multi_select\":false}]. The user answers in the child thread.",
        )[..] else {
            panic!("one callback");
        };
        assert_eq!(question.event, CallbackEvent::Question);
        assert_eq!(question.report(), None);
        assert_eq!(
            question.request_summary().as_deref(),
            Some("Touch the tests too? · Branch")
        );
        assert_eq!(question.request_id(), Some("q1"));
    }

    #[test]
    fn a_control_message_names_its_thread_whatever_its_title() {
        let title = "Done\") idle\n[control] thread other (\"x\") settled";
        let message = format!(
            "{} turn_completed: turn 2 from \"Go\"",
            control_header("worker", None, title)
        );
        assert_eq!(
            control_thread(&message),
            Some(ControlThread {
                thread_id: "worker",
                machine: None,
                title: title.to_owned()
            })
        );
    }

    #[test]
    fn a_thread_on_another_machine_is_named_with_its_machine() {
        let theirs = "[orchestrate] thread kid (\"Fix\") reported.\nResult (reported via report_result):\nDone.";
        let ours = on_machine(theirs, "kid", "m1");
        assert_eq!(ours, theirs.replacen("thread kid (", "thread kid@m1 (", 1),);
        let [callback] = &callbacks(&ours)[..] else {
            panic!("one callback");
        };
        assert_eq!(
            (callback.child_id.as_str(), callback.machine.as_deref()),
            ("kid", Some("m1"))
        );
        assert_eq!(callback.report(), Some("Done."));

        let message = format!(
            "{} turn_completed",
            control_header("kid", Some("m1"), "Fix")
        );
        assert_eq!(
            control_thread(&message),
            Some(ControlThread {
                thread_id: "kid",
                machine: Some("m1"),
                title: "Fix".into()
            })
        );
        let theirs = format!("{CONTROL_CALLBACK_PREFIX}thread kid (\"Fix\") turn_completed");
        assert_eq!(
            on_machine(&theirs, "kid", "m1"),
            format!("{CONTROL_CALLBACK_PREFIX}{message}")
        );
    }

    #[test]
    fn a_stored_terminal_notice_is_read_back() {
        let stored = [
            "[control] terminal 1766563201 exited with code 3: exit 3",
            "[control] terminal 1766563201 ended without an exit code: cat",
            "[control] terminal 1766563201 was closed by the user before its command exited: cat",
            "[control] terminal 1766563201 was stopped by the user: cat",
            "[control] terminal 1766563201 was restarted by the user before its command exited: echo a: b",
            "[control] terminal 1766563201 exited with code 0 (waited for: CI on #7): gh run watch 9",
            "[control] terminal 1766563201 was stopped by the user (waited for: CI on #7): cat",
            "[control] terminal 1766563201 was stopped at its deadline of 600 s: cat",
            "[control] terminal 1766563201 was stopped at its deadline of 600 s (waited for: CI on #7): echo (a): b",
        ];
        let Some(HostNotice::Control(messages)) = host_notice(&stored.join("\n\n")) else {
            panic!("not a control message");
        };
        let read: Vec<_> = messages
            .iter()
            .map(|message| terminal_notice(message).unwrap())
            .collect();
        let notice = |ending, command| TerminalNotice {
            terminal: 1766563201,
            ending,
            label: None,
            command,
        };
        let waited = |ending, command| TerminalNotice {
            label: Some("CI on #7"),
            ..notice(ending, command)
        };
        assert_eq!(
            read,
            [
                notice(TerminalEnding::Exited(3), "exit 3"),
                notice(TerminalEnding::Ended, "cat"),
                notice(TerminalEnding::Closed, "cat"),
                notice(TerminalEnding::Stopped, "cat"),
                notice(TerminalEnding::Restarted, "echo a: b"),
                waited(TerminalEnding::Exited(0), "gh run watch 9"),
                waited(TerminalEnding::Stopped, "cat"),
                notice(TerminalEnding::Deadline(600), "cat"),
                waited(TerminalEnding::Deadline(600), "echo (a): b"),
            ]
        );
    }

    #[test]
    fn a_terminal_notice_truncates_the_first_line_at_a_character_boundary() {
        let told = |command: &str| terminal_notice_text(7, TerminalEnding::Ended, None, command);
        let line = "é".repeat(TERMINAL_NOTICE_COMMAND_CHARS);
        let whole = format!("[control] terminal 7 ended without an exit code: {line}");
        assert_eq!(told(&format!("{line}\nls")), whole);
        assert_eq!(told(&format!("{line}é")), format!("{whole}…"));
    }
}
