use crate::ui_prelude::*;
use std::path::Path;

use agent::{ItemStatus, McpRegistration};
use serde::Deserialize;
use tcode_core::session::TimelineEntry;

use super::window::{Argument, Header, Verb};
use super::{Bound, Call, ToolCtx, ToolView, code_section, copy, output_section};
use crate::chat::tcode_plugins::{Card, ClientPlugin};

pub(in crate::chat) const PLUGIN: ClientPlugin = ClientPlugin {
    id: tcode_core::plugin::VISUALIZE,
    name: || tr!("control.settings.visualize_enabled").into(),
    summary: |on| {
        if on {
            tr!("control.settings.visualize_enabled_description")
        } else {
            tr!("control.settings.visualize_enabled_off_description")
        }
        .into()
    },
    follows_control: false,
    row: tool_call,
    card: Card {
        claims: |entry| card(entry).is_some(),
        compose: |view, entry, _, cx| view.compose_visualize(entry, cx),
    },
};

#[derive(Deserialize)]
struct Input<'a> {
    #[serde(default, borrow)]
    title: Option<&'a str>,
    #[serde(default, borrow)]
    html: Option<&'a str>,
    #[serde(default, borrow)]
    path: Option<&'a str>,
}

pub(in crate::chat) struct Visualization<'a> {
    pub(in crate::chat) title: &'a str,
    pub(in crate::chat) page: Page<'a>,
    pub(in crate::chat) running: bool,
}

pub(in crate::chat) enum Page<'a> {
    Inline(&'a str),
    File(&'a str),
}

fn visualization<'a>(call: &Call<'a>) -> Option<Visualization<'a>> {
    if !call.served(&[McpRegistration::SERVER_NAME_VISUALIZE], &["visualize"]) {
        return None;
    }
    let input = call.input::<Input<'a>>()?;
    let filled = |text: Option<&'a str>| text.map(str::trim).filter(|text| !text.is_empty());
    let page = match (filled(input.html), filled(input.path)) {
        (None, Some(path)) => Page::File(path),
        _ => Page::Inline(input.html.unwrap_or_default()),
    };
    Some(Visualization {
        title: filled(input.title).unwrap_or_default(),
        page,
        running: call.status == ItemStatus::InProgress,
    })
}

pub(in crate::chat) fn card(entry: &TimelineEntry) -> Option<Visualization<'_>> {
    let call = Call::of(entry)?;
    matches!(call.status, ItemStatus::InProgress | ItemStatus::Completed)
        .then(|| visualization(&call))
        .flatten()
}

fn tool_call<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    Some(Box::new(VisualizeView(visualization(call)?)))
}

struct VisualizeView<'a>(Visualization<'a>);

impl VisualizeView<'_> {
    fn inline(&self) -> &str {
        match self.0.page {
            Page::Inline(html) => html,
            Page::File(_) => "",
        }
    }
}

impl ToolView for VisualizeView<'_> {
    fn header(&self, _call: &Call<'_>, _cwd: &Path) -> Header {
        Header::new(IconName::LayoutDashboard, Verb("visualize"))
            .argument(Argument::plain(self.0.title))
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> AnyElement {
        let html = self.inline();
        let html = (!html.trim().is_empty()).then(|| code_section(call, html, "html", ctx));
        let output = output_section(call, Bound::OUTPUT, ctx);
        super::body(html.into_iter().chain(output))
    }

    fn copy_items(&self, _call: &Call<'_>) -> Vec<(String, String)> {
        let mut items = Vec::new();
        copy(&mut items, "chat.copy_html", self.inline());
        items
    }

    fn path(&self) -> Option<&str> {
        match self.0.page {
            Page::File(path) => Some(path),
            Page::Inline(_) => None,
        }
    }
}
