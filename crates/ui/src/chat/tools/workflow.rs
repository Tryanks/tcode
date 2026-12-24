use crate::ui_prelude::*;
use serde_json::Value;
use tcode_core::session::TimelineEntry;

use super::generic::Generic;
use super::{Call, ToolCtx, ToolView as _, code_block};

pub(in crate::chat) fn launch(
    entry: &TimelineEntry,
    ctx: &mut ToolCtx<'_, '_>,
) -> Option<AnyElement> {
    let call = Call::of(entry)?;
    let mut input = call.input.clone();
    let script = input
        .as_object_mut()
        .and_then(|input| match input.remove("script") {
            Some(Value::String(script)) => Some(script),
            Some(other) => {
                input.insert("script".into(), other);
                None
            }
            None => None,
        });
    let code = script.map(|script| {
        code_block(
            format!("tool-code-{}", call.id()),
            &script,
            crate::highlight::language_name_for_path("script.js"),
            ctx,
        )
    });
    let rest = Generic.body(
        &Call {
            input: &input,
            ..call
        },
        ctx,
    );
    Some(super::body(code.into_iter().chain([rest])))
}

pub(in crate::chat) fn script(entry: &TimelineEntry) -> Option<&str> {
    Call::of(entry)?.input.get("script")?.as_str()
}
