use gpui::SharedString;
use tcode_client::host::WorkspaceScope;

use crate::store::HostKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceKind {
    All,
    Group,
    Direct,
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeChoice {
    pub scope: WorkspaceScope,
    pub kind: ChoiceKind,
    pub title: SharedString,
    pub machines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripEntry {
    pub key: HostKey,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub this_machine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeView {
    pub choices: Vec<ScopeChoice>,
    pub selected: WorkspaceScope,
    pub strip: Vec<StripEntry>,
    pub machine: Option<HostKey>,
    pub visible: Vec<HostKey>,
}
