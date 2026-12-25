use crate::ui_prelude::*;
use tcode_core::session::TimelineEntry;

use super::timeline::TimelineView;
use super::tools::{self, Call, Matcher, ToolView};

pub(in crate::chat) struct ClientPlugin {
    pub(in crate::chat) id: &'static str,
    pub(in crate::chat) name: fn() -> SharedString,
    pub(in crate::chat) summary: fn(bool) -> SharedString,
    pub(in crate::chat) follows_control: bool,
    pub(in crate::chat) row: Matcher,
    pub(in crate::chat) card: Card,
}

pub(crate) type ComposeCard =
    fn(&mut TimelineView, &TimelineEntry, &mut Window, &mut Context<TimelineView>) -> AnyElement;

pub(in crate::chat) struct Card {
    pub(in crate::chat) claims: fn(&TimelineEntry) -> bool,
    pub(in crate::chat) compose: ComposeCard,
}

static PLUGINS: [ClientPlugin; 2] = [tools::visualize::PLUGIN, tools::terminal::PLUGIN];

pub(crate) fn words(id: &str, on: bool) -> Option<(SharedString, SharedString)> {
    let plugin = PLUGINS.iter().find(|plugin| plugin.id == id)?;
    Some(((plugin.name)(), (plugin.summary)(on)))
}

pub(crate) fn follows_control(id: &str) -> Option<bool> {
    let plugin = PLUGINS.iter().find(|plugin| plugin.id == id)?;
    Some(plugin.follows_control)
}

pub(in crate::chat) fn row<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    PLUGINS.iter().find_map(|plugin| (plugin.row)(call))
}

pub(in crate::chat) fn card_of(entry: &TimelineEntry) -> Option<ComposeCard> {
    PLUGINS
        .iter()
        .find(|plugin| (plugin.card.claims)(entry))
        .map(|plugin| plugin.card.compose)
}
