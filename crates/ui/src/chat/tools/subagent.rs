use agent::{ItemContent, ItemStatus};
use gpui::App;
use tcode_core::session::{EntryContent, TimelineEntry};

use super::threads;
use crate::chat::timeline::TimelineView;

pub(in crate::chat) enum Started<'a> {
    Native {
        agent_type: &'a str,
        description: &'a str,
        status: ItemStatus,
        summary: Option<&'a str>,
        model: Option<&'a str>,
        effort: Option<&'a str>,
    },
    Thread(threads::Start<'a>),
}

pub(in crate::chat) fn card(entry: &TimelineEntry) -> Option<Started<'_>> {
    match &entry.content {
        EntryContent::Item(ItemContent::Subagent {
            agent_type,
            description,
            status,
            summary,
            model,
            effort,
        }) => Some(Started::Native {
            agent_type,
            description,
            status: *status,
            summary: summary.as_deref().filter(|text| !text.trim().is_empty()),
            model: model.as_deref(),
            effort: effort.as_deref(),
        }),
        EntryContent::Item(ItemContent::ToolCall { .. }) => {
            threads::start(entry).map(Started::Thread)
        }
        _ => None,
    }
}

pub(in crate::chat) fn child_thread(
    chat: &TimelineView,
    entry: &TimelineEntry,
    cx: &App,
) -> Option<String> {
    if !matches!(
        &entry.content,
        EntryContent::Item(ItemContent::Subagent { .. })
    ) {
        return None;
    }
    let lead = chat.session_id.as_deref()?;
    chat.workspace_store
        .read(cx)
        .sidebar_sessions()
        .iter()
        .find(|meta| {
            meta.parent_session_id.as_deref() == Some(lead)
                && meta.native_subagent.as_deref() == Some(entry.id.as_str())
        })
        .map(|meta| meta.id.clone())
}
