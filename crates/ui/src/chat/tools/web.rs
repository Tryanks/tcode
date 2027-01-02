use crate::ui_prelude::*;
use std::path::Path;

use agent::{ToolFamily, WebLink};

use super::window::{Argument, Chip, Header, Verb, section};
use super::{Bound, Call, ToolCtx, ToolView, bounded_text, copy_pairs, output_section};
use crate::chat::model::one_line;
use crate::widgets::menu::{ContextMenuExt as _, CopyText, OpenUrl};

pub(in crate::chat) fn tool_call<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    match call.family? {
        ToolFamily::Fetch { url, prompt } => Some(Box::new(Fetch {
            url,
            prompt: prompt.as_deref(),
        })),
        ToolFamily::WebSearch { query, links } => Some(Box::new(Search {
            query,
            links: links.as_deref().unwrap_or_default(),
        })),
        _ => None,
    }
}

pub(in crate::chat) fn search_item_header(query: &str) -> Header {
    Header::new(IconName::Globe, Verb("search_web")).argument(Argument::plain(one_line(query)))
}

struct Fetch<'a> {
    url: &'a str,
    prompt: Option<&'a str>,
}

impl ToolView for Fetch<'_> {
    fn header(&self, _call: &Call<'_>, _cwd: &Path) -> Header {
        Header::new(IconName::Globe, Verb("fetch")).argument(Argument::plain(self.url))
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> Widget {
        let prompt = self
            .prompt
            .filter(|prompt| !prompt.is_empty())
            .map(|prompt| {
                let text = bounded_text(call.entry, "prompt", prompt, false, Bound::HEAD, ctx);
                section(&tr!("tools.prompt"), text, ctx.app()).widget()
            });
        let output = output_section(call, Bound::HEAD, ctx);
        super::body(prompt.into_iter().chain(output))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        copy_pairs([
            ("tools.copy_url", self.url),
            ("chat.copy_output", call.output.unwrap_or_default()),
        ])
    }
}

struct Search<'a> {
    query: &'a str,
    links: &'a [WebLink],
}

impl ToolView for Search<'_> {
    fn header(&self, _call: &Call<'_>, _cwd: &Path) -> Header {
        let count = (!self.links.is_empty()).then(|| {
            Chip::Count(crate::i18n::counted(
                "tools.links_one",
                "tools.links",
                self.links.len(),
            ))
        });
        search_item_header(self.query).chip(count)
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> Widget {
        if call.status == agent::ItemStatus::Failed || self.links.is_empty() {
            return super::body(output_section(call, Bound::HEAD, ctx));
        }
        let cx = ctx.app();
        let theme = cx.theme();
        let accent = theme.accent;
        let rows = self.links.iter().enumerate().map(|(index, link)| {
            let selector = format!("tool-link-{}-{index}", call.id());
            let url = link.url.clone();
            let menu_url = link.url.clone();
            let host = url::Url::parse(&link.url)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_else(|| link.url.clone());
            let title = if link.title.is_empty() {
                link.url.clone()
            } else {
                link.title.clone()
            };
            kids!(
                hstack()
                    .id(SmolStr::from(selector.clone()))
                    .dbg(selector)
                    .full_min()
                    .gap(8.0)
                    .pad_x(4.0)
                    .round(crate::material::radius_chip(cx))
                    .pointer()
                    .hover(move |row| row.background(accent))
                    .text_secondary(false, cx),
                block()
                    .clip_min()
                    .ink(theme.foreground.opacity(0.85))
                    .child(fade_text(title)),
                block()
                    .fixed()
                    .max_width(220.)
                    .clip()
                    .child(fade_text(host))
            )
            .on_activate(move |_, _, cx| cx.open_url(&url))
            .context_menu(move |menu, _, _| {
                menu.menu(tr_s!("chat.open"), OpenUrl(menu_url.clone()))
                    .menu(tr_s!("tools.copy_url"), CopyText(menu_url.clone()))
            })
            .widget()
        });
        let list = vstack()
            .full_min()
            .dbg(format!("tool-links-{}", call.id()))
            .children(rows)
            .widget();
        let raw = call
            .output
            .filter(|output| !output.trim().is_empty())
            .map(|output| super::raw_section(call.entry, output, ctx));
        super::body(std::iter::once(list).chain(raw))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        copy_pairs([
            ("tools.copy_query", self.query),
            ("chat.copy_output", call.output.unwrap_or_default()),
        ])
    }
}
