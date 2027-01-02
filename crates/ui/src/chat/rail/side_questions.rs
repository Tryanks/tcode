use crate::ui_prelude::*;

use super::RailView;
use crate::chat::side_question::{Place, list};

fn count(rail: &RailView, cx: &ClientUi) -> usize {
    rail.workspace_store
        .read(cx)
        .side_questions_for(rail.session_id.as_deref())
        .len()
}

pub(super) fn present(rail: &RailView, cx: &ClientUi) -> bool {
    rail.lead.is_none() && count(rail, cx) > 0
}

pub(super) fn summary(rail: &RailView, cx: &ClientUi) -> Option<SmolStr> {
    Some(count(rail, cx).to_string().into())
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Option<Widget> {
    let lead = rail.session_id.clone()?;
    let rows = rail
        .workspace_store
        .read(cx)
        .side_questions_for(Some(&lead))
        .to_vec();
    if rows.is_empty() {
        return None;
    }
    let place = Place {
        chat: rail.chat.clone(),
        store: rail.workspace_store.clone(),
        lead,
        touch: false,
        hover: rail.side_question_hover.clone(),
    };
    Some(list(
        &place,
        &rows,
        Some(&rail.origins),
        "rail",
        &rail.motion,
        window,
        cx,
    ))
}
