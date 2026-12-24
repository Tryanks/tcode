use crate::pull_request_watch::{self, WatchNotice};

pub const CONTROL_CALLBACK_PREFIX: &str = "[control] ";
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
}
