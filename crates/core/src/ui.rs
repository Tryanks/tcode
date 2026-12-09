pub const MAX_TERMINALS_PER_SESSION: usize = 6;

crate::serde_types! {
    pub enum TerminalSplitDirection @copy @eq @snake { Horizontal, Vertical }
    pub enum WorkspaceMode @default @eq @tag("kind") {
        #[default]
        LocalCheckout,
        NewWorktree { base: String },
    }
    pub enum RightTab @copy @default @eq @snake { #[default] Diff, Plan, Agents, Preview, PullRequests }
    pub enum ConversationDestination @eq @hash @tag("kind", "id") {
        Thread(String),
        ProjectDraft(String),
    }
}

impl ConversationDestination {
    pub fn preference_key(&self) -> String {
        match self {
            Self::Thread(id) => id.clone(),
            Self::ProjectDraft(id) => format!("draft:{id}"),
        }
    }
}
