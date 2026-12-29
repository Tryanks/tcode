use crate::ui_prelude::*;

use super::spaces::Resolve;
use crate::store::WorkspaceStore;

#[expect(dead_code)]
pub(crate) struct ConnectionSection {
    store: Entity<WorkspaceStore>,
    resolve: Resolve,
}

impl ConnectionSection {
    pub(crate) fn new(store: Entity<WorkspaceStore>, resolve: Resolve) -> Self {
        Self { store, resolve }
    }
}

impl Render for ConnectionSection {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}
