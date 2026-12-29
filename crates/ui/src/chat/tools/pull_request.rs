use agent::{ItemStatus, McpRegistration};
use serde::Deserialize;
use tcode_core::pull_request::{PullRequestKey, ThreadPullRequestLink};
use tcode_core::session::TimelineEntry;

use super::Call;

pub(in crate::chat) struct Linked {
    pub(in crate::chat) target: Target,
    pub(in crate::chat) already: bool,
}

#[derive(Debug, PartialEq)]
pub(in crate::chat) enum Target {
    Key(PullRequestKey),
    Url(String),
}

impl Target {
    pub(in crate::chat) fn names(&self, link: &ThreadPullRequestLink) -> bool {
        match self {
            Self::Key(key) => link.key == *key,
            Self::Url(url) => link.url.eq_ignore_ascii_case(url),
        }
    }
}

#[derive(Deserialize)]
struct LinkInput<'a> {
    #[serde(default, borrow)]
    url: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Linking {
    url: Option<String>,
    already_linked: bool,
}

#[derive(Deserialize)]
struct ControlInput<'a> {
    #[serde(borrow)]
    thread_id: &'a str,
    #[serde(borrow)]
    op: &'a str,
    #[serde(default, borrow)]
    reference: Option<&'a str>,
    #[serde(default, borrow)]
    key: Option<&'a str>,
}

#[derive(Deserialize)]
struct ControlAnswer {
    thread_id: String,
    outcome: String,
    output: Option<ControlLinked>,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
enum ControlLinked {
    PullRequestLinked {
        key: PullRequestKey,
        already_linked: bool,
    },
}

struct SelfLink<'a> {
    thread_id: String,
    reference: &'a str,
    linked: Linked,
}

fn self_link<'a>(call: &Call<'a>) -> Option<SelfLink<'a>> {
    if !call.served(&[McpRegistration::SERVER_NAME_CONTROL], &["pull_request"]) {
        return None;
    }
    let input = call.input::<ControlInput<'a>>()?;
    if input.thread_id != "self" || input.op != "link" {
        return None;
    }
    let answer = serde_json::from_str::<ControlAnswer>(call.output?.trim()).ok()?;
    if answer.outcome != "applied" {
        return None;
    }
    let ControlLinked::PullRequestLinked {
        key,
        already_linked,
    } = answer.output?;
    Some(SelfLink {
        thread_id: answer.thread_id,
        reference: input.reference.or(input.key)?,
        linked: Linked {
            target: Target::Key(key),
            already: already_linked,
        },
    })
}

fn linking(call: &Call<'_>) -> Option<Linked> {
    if !call.served(
        &[McpRegistration::SERVER_NAME_PULL_REQUESTS],
        &["link_pull_request"],
    ) {
        return None;
    }
    let linking = serde_json::from_str::<Linking>(call.output?.trim()).ok()?;
    let url = linking.url.or_else(|| {
        let passed = call.input::<LinkInput>()?.url?;
        Some(passed.trim().to_owned())
    })?;
    Some(Linked {
        target: Target::Url(url),
        already: linking.already_linked,
    })
}

pub(in crate::chat) fn card(entry: &TimelineEntry) -> Option<Linked> {
    let call = Call::of(entry)?;
    if call.status != ItemStatus::Completed {
        return None;
    }
    linking(&call).or_else(|| self_link(&call).map(|link| link.linked))
}

pub(in crate::chat) fn told_by_card(
    action: &agent::ControlAction,
    entries: &[std::sync::Arc<TimelineEntry>],
) -> bool {
    action.action == tcode_core::control::action::PR_LINK
        && entries.iter().any(|entry| {
            Call::of(entry)
                .filter(|call| call.status == ItemStatus::Completed)
                .and_then(|call| self_link(&call))
                .is_some_and(|link| {
                    link.thread_id == action.actor_thread_id
                        && action.detail.as_deref() == Some(link.reference)
                })
        })
}

#[cfg(test)]
mod tests {
    use crate::chat::model::{Segment, segment_entries};
    use agent::{ItemContent, ItemStatus};
    use serde_json::Value;
    use std::sync::Arc;
    use tcode_core::session::{EntryContent, TimelineEntry};

    fn entry(id: &str, content: EntryContent) -> Arc<TimelineEntry> {
        Arc::new(TimelineEntry {
            id: id.into(),
            content,
            ts: None,
            finished_ts: None,
            background: false,
            turn: 0,
            agents: Vec::new(),
        })
    }

    fn call(id: &str, name: &str, input: Value, output: &str) -> Arc<TimelineEntry> {
        entry(
            id,
            EntryContent::Item(ItemContent::ToolCall {
                name: name.into(),
                input,
                output: Some(output.into()),
                status: ItemStatus::Completed,
                image_reads: Vec::new(),
                family: None,
                workflow: None,
            }),
        )
    }

    fn audit(id: &str, actor: &str, detail: &str) -> Arc<TimelineEntry> {
        entry(
            id,
            EntryContent::ControlAction(agent::ControlAction {
                detail: Some(detail.into()),
                ..agent::test_support::control_action(
                    actor,
                    "",
                    tcode_core::control::action::PR_LINK,
                )
            }),
        )
    }

    #[test]
    fn a_link_to_the_thread_itself_is_its_record_and_its_audit_goes() {
        let answer = |thread: &str| {
            format!(
                r#"{{"thread_id":"{thread}","outcome":"applied","output":{{"type":"pull_request_linked","content":{{"key":{{"host":"github.com","repository":"o/r","number":8}},"already_linked":false}}}}}}"#
            )
        };
        let control = |id: &str, thread: &str, answered: &str| {
            call(
                id,
                "mcp__tcode_control__pull_request",
                serde_json::json!({"thread_id": thread, "op": "link", "reference": "o/r#8"}),
                &answer(answered),
            )
        };
        let link = |id: &str, input: Value, answer: &str| {
            call(
                id,
                "mcp__tcode_pull_requests__link_pull_request",
                input,
                answer,
            )
        };
        let entries = [
            link(
                "linked",
                serde_json::json!({"url": "https://github.com/o/r/pull/7"}),
                r#"{"alreadyLinked":true}"#,
            ),
            link(
                "numbered",
                serde_json::json!({"repository": "o/r", "number": 7}),
                r#"{"alreadyLinked":true,"url":"https://github.com/o/r/pull/7"}"#,
            ),
            link(
                "released-answer",
                serde_json::json!({"repository": "o/r", "number": 7}),
                r#"{"host":"github.com","repository":"o/r","number":7,"url":"https://github.com/o/r/pull/7","alreadyLinked":true,"wasLinked":false}"#,
            ),
            control("own", "self", "me"),
            audit("own-audit", "me", "o/r#8"),
            control("other", "them", "them"),
            audit("other-audit", "me", "Them — o/r#8"),
            audit("linked-here", "someone", "o/r#8"),
        ];
        let flow = segment_entries(&entries, false).flow;
        let shown = flow
            .iter()
            .map(|segment| match segment {
                Segment::PullRequest(entry) => format!("record {}", entry.id),
                Segment::ControlAction(run) => format!(
                    "divider {}",
                    run.iter()
                        .map(|entry| entry.id.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                Segment::ActivityRun(run) => format!(
                    "run {}",
                    run.iter()
                        .map(|entry| entry.id.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shown,
            [
                "record linked",
                "record numbered",
                "record released-answer",
                "record own",
                "run other",
                "divider other-audit",
                "divider linked-here",
            ]
        );
        for entry in &entries[..3] {
            let record = super::card(entry).expect("a link is its record");
            assert_eq!(
                (record.target, record.already),
                (
                    super::Target::Url("https://github.com/o/r/pull/7".into()),
                    true
                )
            );
        }
    }
}
