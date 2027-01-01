use crate::ui_prelude::*;
use serde_json::Value;
use tcode_core::session::{identifying_argument, other_argument};

use super::window::{Argument, Header, Verb, section};
use super::{Bound, Call, ToolCtx, ToolView, bounded_text, copy_pairs, output_section, thumbnails};
use crate::chat::model::one_line;

const ICON: &str = "icons/wrench.svg";

pub(in crate::chat) struct Generic;

impl Generic {
    pub(in crate::chat) fn of(_call: &Call<'_>) -> Self {
        Self
    }
}

impl ToolView for Generic {
    fn header(&self, call: &Call<'_>, _cwd: &std::path::Path) -> Header {
        Header::with_icon(ICON, Verb("call"))
            .subject(super::subject(call.name))
            .argument(Argument::plain(
                identifying_argument(call.input)
                    .map(|argument| one_line(&argument))
                    .unwrap_or_default(),
            ))
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> Widget {
        let input = input_section(call, ctx);
        let output = output_section(call, Bound::OUTPUT, ctx);
        let images = thumbnails(call, ctx);
        super::body(input.into_iter().chain(output).chain(images))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        let input = (!is_empty(call.input)).then(|| {
            serde_json::to_string_pretty(call.input).unwrap_or_else(|_| call.input.to_string())
        });
        copy_pairs(
            input
                .as_deref()
                .map(|input| ("tools.copy_arguments", input))
                .into_iter()
                .chain([("chat.copy_output", call.output.unwrap_or_default())]),
        )
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        Value::String(text) => text.is_empty(),
        _ => false,
    }
}

fn input_section(call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> Option<Widget> {
    if is_empty(call.input) {
        return None;
    }
    let label = tr!("tools.input");
    let content = match call.input {
        Value::Object(map) => {
            let rows: Vec<Widget> = map
                .iter()
                .map(|(key, value)| {
                    let value = value_element(call, key, value, ctx);
                    let selector = format!("tool-input-{}-{key}", call.id());
                    key_value_row(selector, key, value, ctx.app())
                })
                .collect();
            vstack()
                .full_min()
                .gap(4.0)
                .dbg(format!("tool-input-{}", call.id()))
                .children(rows)
                .widget()
        }
        Value::String(text) => bounded_text(call.entry, "input", text, true, Bound::HEAD, ctx),
        other => {
            let text = serde_json::to_string_pretty(other).unwrap_or_default();
            bounded_text(call.entry, "input", &text, true, Bound::HEAD, ctx)
        }
    };
    Some(section(&label, content, ctx.app()).widget())
}

fn key_value_row(selector: String, key: &str, value: Widget, cx: &ClientUi) -> Widget {
    kids!(
        hstack()
            .fill_width()
            .dbg(selector)
            .min_width(0.0)
            .gap(8.0)
            .items_start(),
        block()
            .fixed()
            .max_width(180.)
            .clip()
            .text_meta_mono(false, cx)
            .child(fade_text(key.to_owned())),
        block().grow_min().child(value)
    )
    .widget()
}

fn value_element(call: &Call<'_>, key: &str, value: &Value, ctx: &mut ToolCtx<'_, '_>) -> Widget {
    let text = |text: String, mono: bool, cx: &ClientUi| {
        block()
            .full_min()
            .text_secondary(false, cx)
            .ink(cx.theme().foreground.opacity(0.85))
            .when(mono, |el| el.mono(cx))
            .whitespace_normal()
            .child(text)
            .widget()
    };
    match value {
        Value::String(string) => bounded_text(
            call.entry,
            &format!("input-{key}"),
            string,
            false,
            Bound::HEAD,
            ctx,
        ),
        Value::Number(_) | Value::Bool(_) | Value::Null => text(value.to_string(), true, ctx.app()),
        Value::Array(_) | Value::Object(_) => {
            let fold_key = format!("tool-nested-{}-{key}", call.id());
            let open = ctx.is_open(&fold_key);
            let summary = match value {
                Value::Array(items) => tr!("tools.items", count = items.len()),
                Value::Object(map) => tr!("tools.keys", count = map.len()),
                _ => unreachable!(),
            }
            .into_owned();
            let on_click = ctx.toggle(call.entry, fold_key.clone());
            let control = super::super::components::changed_files::quiet_control(
                SmolStr::from(fold_key.clone()),
                summary.into(),
                on_click,
                ctx.app(),
            )
            .font_family(ctx.app().theme().mono_font_family.clone());
            let control = hstack().child(block().dbg(fold_key.clone()).child(control));
            if !open {
                return control.widget();
            }
            let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
            kids!(
                vstack().full_min().items_start(),
                control,
                bounded_text(
                    call.entry,
                    &format!("nested-{key}"),
                    &pretty,
                    true,
                    Bound::HEAD,
                    ctx,
                )
            )
            .widget()
        }
    }
}

pub(in crate::chat) fn other_header(provider_kind: &str, summary: &str) -> Header {
    Header::bare(crate::icon::IconName::Bot)
        .subject(provider_kind.to_owned())
        .argument(
            other_argument(summary)
                .map(|argument| one_line(&argument))
                .and_then(Argument::plain),
        )
}
