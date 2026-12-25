use crate::ui_prelude::*;
use tcode_core::session::TimelineEntry;

use super::background::Place;
use super::timeline::TimelineView;
use super::tools::{self, Call, Matcher, ToolView};
use crate::motion::expand::Origins;
use crate::store::WorkspaceStore;

pub(in crate::chat) struct ClientPlugin {
    pub(in crate::chat) id: &'static str,
    pub(in crate::chat) name: fn() -> SharedString,
    pub(in crate::chat) summary: fn(bool) -> SharedString,
    pub(in crate::chat) row: Matcher,
    pub(in crate::chat) card: Card,
    pub(in crate::chat) notice: Option<fn(&str) -> Option<Notice>>,
    pub(in crate::chat) rail: Option<RailSection>,
}

pub(in crate::chat) struct RailSection {
    pub(in crate::chat) title: fn() -> SharedString,
    pub(in crate::chat) icon: IconName,
    pub(in crate::chat) present: fn(&WorkspaceStore, &str, &App) -> bool,
    pub(in crate::chat) summary: fn(&WorkspaceStore, &str, &App) -> Option<SharedString>,
    pub(in crate::chat) rows: fn(&Place, Option<&Origins>, &mut Window, &mut App) -> AnyElement,
}

pub(in crate::chat) struct Card {
    pub(in crate::chat) claims: fn(&TimelineEntry) -> bool,
    pub(in crate::chat) compose: fn(
        &mut TimelineView,
        &TimelineEntry,
        &mut Window,
        &mut Context<TimelineView>,
    ) -> AnyElement,
}

pub(in crate::chat) struct Notice {
    pub(in crate::chat) sentence: SharedString,
    pub(in crate::chat) detail: Option<SharedString>,
    pub(in crate::chat) terminal: Option<u64>,
}

static PLUGINS: [ClientPlugin; 2] = [tools::visualize::PLUGIN, tools::terminal::PLUGIN];

pub(crate) fn words(id: &str, on: bool) -> Option<(SharedString, SharedString)> {
    let plugin = PLUGINS.iter().find(|plugin| plugin.id == id)?;
    Some(((plugin.name)(), (plugin.summary)(on)))
}

pub(in crate::chat) fn row<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    PLUGINS.iter().find_map(|plugin| (plugin.row)(call))
}

pub(in crate::chat) fn card_of(entry: &TimelineEntry) -> Option<&'static str> {
    PLUGINS
        .iter()
        .find(|plugin| (plugin.card.claims)(entry))
        .map(|plugin| plugin.id)
}

pub(in crate::chat) fn compose_card(
    view: &mut TimelineView,
    id: &str,
    entry: &TimelineEntry,
    window: &mut Window,
    cx: &mut Context<TimelineView>,
) -> AnyElement {
    let plugin = PLUGINS
        .iter()
        .find(|plugin| plugin.id == id)
        .expect("a card is claimed by a listed plugin");
    (plugin.card.compose)(view, entry, window, cx)
}

pub(in crate::chat) fn rail_sections() -> impl Iterator<Item = (&'static str, &'static RailSection)>
{
    PLUGINS
        .iter()
        .filter_map(|plugin| Some((plugin.id, plugin.rail.as_ref()?)))
}

pub(in crate::chat) fn rail_section(id: &str) -> &'static RailSection {
    rail_sections()
        .find_map(|(plugin, section)| (plugin == id).then_some(section))
        .expect("a rail card is of a listed plugin")
}

pub(in crate::chat) fn notice(message: &str) -> Option<Notice> {
    PLUGINS
        .iter()
        .filter_map(|plugin| plugin.notice)
        .find_map(|read| read(message))
}
