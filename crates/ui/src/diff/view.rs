use crate::ui_prelude::*;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{RenderAppearance, view_toggles};
use crate::highlight::HighlightTheme;
use crate::scene::Decorate as _;
use crate::scene::RunStyle;
use crate::session::Subscription;
use crate::widgets::Popover;
use crate::widgets::input::{Input, InputState};
use crate::widgets::popover::PopoverState;
use crate::widgets::tabs::{TabBar, TabItem};
use agent::FileChange;
use fuju::Role;

use super::list::{
    DiffList, DiffListHost, DiffSelectionMenu, FileMenu, GapState, LineSelection,
    file_header_index, render_list, render_notice,
};
use super::model::{
    DiffColors, ExpandDir, FileDiffInput, RenderedFile, build_file, reconstruct_from_text,
};
use super::parse::{RowKind, is_binary_patch};
use crate::agents_panel::{Agents, AgentsPanel};
use crate::plan_panel::PlanPanel;
use crate::store::{StoreChange, WorkspaceStore};
use crate::widgets::menu::DropdownMenu as _;
use crate::window_caption;
use crate::window_state::WindowState;
use crate::workspace_walk::relativize_to_workspace;
use crate::{highlight, material};
use tcode_core::{
    session::{ReviewComment, ReviewSide},
    ui::RightTab,
};
use tcode_protocol::{GitDiffResult, GitDiffScope, GitFileText};
crate::tr_scope!("diff.");

const SUBJECT_WIDEST: f32 = 180.;

crate::actions!(tcode_diff @copy => enum DiffViewOption { Split, Wrap, Whitespace, Invisibles });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DiffScope {
    Turn(usize),
    WorkingTree,
    Branch,
}

#[derive(Clone, Copy)]
struct DiffOptions {
    ignore_ws: bool,
    show_invisibles: bool,
}

struct RenderFileContext<'a> {
    cwd: &'a Path,
    options: DiffOptions,
    theme: &'a HighlightTheme,
    colors: &'a DiffColors,
    whitespace_style: &'a RunStyle,
}

#[derive(Debug, Clone)]
enum NoContext {
    Unreadable(String),
    NotText,
    Changed,
}

impl NoContext {
    fn describe(&self) -> String {
        match self {
            Self::Unreadable(reason) => {
                ts!("context_unreadable", reason = reason)
            }
            Self::NotText => ts!("context_not_text"),
            Self::Changed => ts!("context_changed"),
        }
    }
}

fn render_file(
    change: &FileChange,
    texts: Option<&GitFileText>,
    current: Option<&Result<String, NoContext>>,
    context: RenderFileContext<'_>,
) -> (RenderedFile, Option<NoContext>) {
    let needs_reconstruction = texts.is_none_or(|texts| texts.new.is_none());
    let mut no_context = None;
    let reconstructed = needs_reconstruction
        .then(|| {
            let patch = change.diff.as_deref()?;
            match current? {
                Ok(text) => {
                    let reconstructed = reconstruct_from_text(text.clone(), patch);
                    if reconstructed.is_none() {
                        no_context = Some(NoContext::Changed);
                    }
                    reconstructed
                }
                Err(reason) => {
                    no_context = Some(reason.clone());
                    None
                }
            }
        })
        .flatten();
    let old_text = texts
        .and_then(|texts| texts.old.as_deref())
        .or_else(|| reconstructed.as_ref().map(|(old, _)| old.as_str()));
    let new_text = texts
        .and_then(|texts| texts.new.as_deref())
        .or_else(|| reconstructed.as_ref().map(|(_, new)| new.as_str()));

    let file = build_file(
        &FileDiffInput {
            path: &change.path,
            kind: change.kind,
            old_text,
            new_text,
            patch: change.diff.as_deref(),
            ignore_whitespace: context.options.ignore_ws,
            show_invisibles: context.options.show_invisibles,
        },
        relativize_to_workspace(&change.path, context.cwd),
        highlight::language_name_for_path(&change.path),
        context.theme,
        context.colors,
        context.whitespace_style,
    );
    (file, no_context)
}

struct DiffCache {
    session: String,
    scope: DiffScope,
    revision: u64,
    dark: bool,
    ignore_ws: bool,
    show_invisibles: bool,
    list: DiffList,
    fallback_texts: HashMap<String, Result<String, NoContext>>,
    no_context: Vec<Option<NoContext>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderKey {
    session: String,
    scope: DiffScope,
    revision: u64,
    dark: bool,
    ignore_ws: bool,
    show_invisibles: bool,
}

struct GitPreview {
    session: String,
    scope: DiffScope,
    base: Option<String>,
    revision: u64,
    ignore_ws: bool,
    result: GitDiffResult,
}

#[derive(Clone, Copy)]
struct GitPreviewOptions {
    revision: u64,
    ignore_ws: bool,
}

pub struct DiffPanel {
    workspace_store: Model<WorkspaceStore>,
    window_state: Model<WindowState>,
    session_id: Option<String>,
    lead: Option<String>,
    at_window_corner: bool,
    plan: Model<PlanPanel>,
    pull_requests: Model<crate::pull_requests::PullRequestsPanel>,
    agents: Model<AgentsPanel>,
    ignore_ws: bool,
    show_invisibles: bool,
    scopes: HashMap<String, DiffScope>,
    bases: HashMap<String, String>,
    cache: Option<DiffCache>,
    git_preview: Option<GitPreview>,
    loading_key: Option<(String, DiffScope, Option<String>, u64, bool)>,
    render_loading_key: Option<RenderKey>,
    comment_input: Option<Model<InputState>>,
    observed_review_comments: Vec<ReviewComment>,
    motion: crate::motion::owned::Owned,
    tab_icons: Rc<std::cell::Cell<Option<bool>>>,
    _subscriptions: Vec<Subscription>,
}

impl DiffPanel {
    pub fn new(
        workspace_store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        session_id: Option<String>,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let pull_requests = cx.model(|cx| {
            crate::pull_requests::PullRequestsPanel::new(
                workspace_store.clone(),
                window_state.clone(),
                session_id.clone(),
                cx,
            )
        });
        let plan = cx.model(|_| PlanPanel::new(workspace_store.clone(), session_id.clone()));
        let agents =
            cx.model(|cx| AgentsPanel::new(workspace_store.clone(), session_id.clone(), cx));
        let subscriptions = vec![
            cx.observe(&workspace_store, |this, _, cx| {
                this.sync_agents_shown(cx);
                this.sync_review_comments(cx);
                cx.changed();
            }),
            cx.subscribe(&workspace_store, |this, _, change: &StoreChange, cx| {
                if change.topic == crate::store::TopicKind::SessionStatus {
                    this.sync_review_comments(cx);
                }
            }),
        ];
        let mut panel = Self {
            workspace_store,
            window_state,
            session_id,
            lead: None,
            at_window_corner: false,
            plan,
            pull_requests,
            agents,
            ignore_ws: false,
            show_invisibles: false,
            scopes: HashMap::new(),
            bases: HashMap::new(),
            cache: None,
            git_preview: None,
            loading_key: None,
            render_loading_key: None,
            comment_input: None,
            observed_review_comments: Vec::new(),
            motion: Default::default(),
            tab_icons: Default::default(),
            _subscriptions: subscriptions,
        };
        panel.sync_agents_shown(cx);
        panel.sync_review_comments(cx);
        panel
    }

    fn sync_review_comments(&mut self, cx: &ClientUi) {
        let comments = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .map_or(&[][..], |status| &status.review_comment_drafts);
        if self.observed_review_comments != comments {
            self.observed_review_comments = comments.to_vec();
            self.remeasure_lists();
        }
    }

    pub(crate) fn set_session(this: &Model<Self>, session_id: Option<String>, cx: &mut ClientUi) {
        if this.read(cx).session_id == session_id {
            return;
        }
        this.update(cx, |panel, cx| {
            panel.session_id = session_id.clone();
            panel.sync_review_comments(cx);
            panel
                .plan
                .update(cx, |plan, cx| plan.set_session(session_id.clone(), cx));
            panel.pull_requests.update(cx, |pull_requests, cx| {
                pull_requests.set_session(session_id.clone(), cx)
            });
            panel
                .agents
                .update(cx, |agents, cx| agents.set_session(session_id, cx));
            panel.sync_agents_shown(cx);
            cx.changed();
        });
    }

    pub(crate) fn set_lead(this: &Model<Self>, lead: Option<String>, cx: &mut ClientUi) {
        if this.read(cx).lead != lead {
            this.update(cx, |panel, cx| {
                panel.lead = lead;
                cx.changed();
            });
        }
    }

    pub(crate) fn set_at_window_corner(this: &Model<Self>, at_corner: bool, cx: &mut ClientUi) {
        if this.read(cx).at_window_corner != at_corner {
            this.update(cx, |panel, cx| {
                panel.at_window_corner = at_corner;
                cx.changed();
            });
        }
    }

    fn sync_agents_shown(&mut self, cx: &mut ModelCx<Self>) {
        let panel = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref());
        self.agents.update(cx, |agents, cx| {
            agents.set_shown(
                panel.right_panel_open && panel.right_tab == RightTab::Agents,
                cx,
            )
        });
    }

    pub(crate) fn share_scene(&mut self, scene: &crate::motion::Epoch, cx: &mut ModelCx<Self>) {
        self.motion = crate::motion::owned::Owned::in_scene(scene);
        self.pull_requests
            .update(cx, |pull_requests, cx| pull_requests.share_scene(scene, cx));
    }

    fn turn_number(&self, session: &str, turn: usize, cx: &ClientUi) -> usize {
        self.workspace_store
            .read(cx)
            .absolute_turn_for(Some(session), turn)
            + 1
    }

    pub(crate) fn release(&mut self, cx: &mut ModelCx<Self>) {
        self.cache = None;
        self.git_preview = None;
        self.loading_key = None;
        self.render_loading_key = None;
        self.pull_requests
            .update(cx, |pull_requests, cx| pull_requests.release(cx));
    }

    fn selected_scope(&self, session: &str, cx: &ClientUi) -> Option<DiffScope> {
        self.scopes
            .get(session)
            .copied()
            .or_else(|| {
                self.workspace_store
                    .read(cx)
                    .diff_selected_turn_for(self.session_id.as_deref(), cx)
                    .map(DiffScope::Turn)
            })
            .or(Some(DiffScope::WorkingTree))
    }

    fn remeasure_lists(&self) {
        if let Some(cache) = &self.cache {
            cache.list.remeasure();
        }
    }

    fn apply_pending_file_focus(
        &mut self,
        session: &str,
        scope: DiffScope,
        cx: &mut ModelCx<Self>,
    ) {
        let DiffScope::Turn(turn) = scope else {
            return;
        };
        let (request, cwd) = {
            let store = self.workspace_store.read(cx);
            let request = store
                .pending_diff_focus_for(self.session_id.as_deref())
                .filter(|request| request.session == session && request.turn == turn);
            let cwd = store
                .diff_active_state_for(self.session_id.as_deref(), cx)
                .filter(|active| active.session == session)
                .map(|active| active.cwd);
            (request, cwd)
        };
        let (Some(request), Some(cwd)) = (request, cwd) else {
            return;
        };
        let Some(cache) = self
            .cache
            .as_ref()
            .filter(|cache| cache.session == session && cache.scope == scope)
        else {
            return;
        };
        let list = &cache.list;
        if let Some(path) = &request.path {
            if let Some(index) = file_header_index(&list.files, &list.unified_items, path, &cwd) {
                list.glide_to(false, index, cx);
            }
            if let Some(index) = file_header_index(&list.files, &list.split_items, path, &cwd) {
                list.glide_to(true, index, cx);
            }
        }
        self.workspace_store.update(cx, |store, _cx| {
            store.take_diff_focus_for(self.session_id.as_deref(), session, turn);
        });
    }

    fn request_git_preview(
        &mut self,
        session: String,
        cwd: PathBuf,
        scope: DiffScope,
        base: Option<String>,
        options: GitPreviewOptions,
        cx: &mut ModelCx<Self>,
    ) {
        let runtime_scope = match scope {
            DiffScope::WorkingTree => GitDiffScope::WorkingTree,
            DiffScope::Branch => GitDiffScope::Branch,
            DiffScope::Turn(_) => return,
        };
        let key = (
            session.clone(),
            scope,
            base.clone(),
            options.revision,
            options.ignore_ws,
        );
        if self.loading_key.as_ref() == Some(&key)
            || self.git_preview.as_ref().is_some_and(|preview| {
                preview.session == session
                    && preview.scope == scope
                    && preview.base == base
                    && preview.revision == options.revision
                    && preview.ignore_ws == options.ignore_ws
            })
        {
            return;
        }
        self.loading_key = Some(key.clone());
        let workspace_store = self.workspace_store.clone();
        cx.spawn(async move |this, cx| {
            let result = workspace_store
                .update(cx, |store, cx| {
                    store.load_git_diff(&cwd, runtime_scope, base.as_deref(), options.ignore_ws, cx)
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                if panel.loading_key.as_ref() == Some(&key) {
                    panel.git_preview = Some(GitPreview {
                        session,
                        scope,
                        base: key.2.clone(),
                        revision: options.revision,
                        ignore_ws: options.ignore_ws,
                        result,
                    });
                    panel.loading_key = None;
                    cx.changed();
                }
            });
        })
        .detach();
    }

    fn request_rendered_files(
        &mut self,
        key: RenderKey,
        changes: Vec<FileChange>,
        texts: Vec<GitFileText>,
        cwd: PathBuf,
        appearance: RenderAppearance,
        cx: &mut ModelCx<Self>,
    ) {
        if self.render_loading_key.as_ref() == Some(&key) {
            return;
        }
        let reusable = self
            .cache
            .as_ref()
            .filter(|cache| {
                cache.session == key.session
                    && cache.scope == key.scope
                    && cache.revision == key.revision
            })
            .map(|cache| cache.fallback_texts.clone())
            .unwrap_or_default();
        self.render_loading_key = Some(key.clone());
        let workspace_store = self.workspace_store.clone();
        cx.spawn(async move |this, cx| {
            let mut fallback_texts = changes
                .iter()
                .map(|change| reusable.get(&change.path).cloned())
                .collect::<Vec<_>>();
            for first in (0..changes.len()).step_by(4) {
                if !this
                    .update(cx, |panel, _cx| {
                        panel.render_loading_key.as_ref() == Some(&key)
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                let reads = changes
                    .iter()
                    .enumerate()
                    .skip(first)
                    .take(4)
                    .filter_map(|(index, change)| {
                        if change.diff.as_deref().is_none_or(is_binary_patch)
                            || reusable.contains_key(&change.path)
                            || texts.get(index).is_some_and(|text| text.new.is_some())
                        {
                            return None;
                        }
                        let path = PathBuf::from(&change.path);
                        let path = if path.is_absolute() {
                            path
                        } else {
                            cwd.join(path)
                        };
                        let task = workspace_store
                            .update(cx, |store, cx| store.read_file_preview(path, cx));
                        Some((index, task))
                    })
                    .collect::<Vec<_>>();
                for (index, task) in reads {
                    fallback_texts[index] = Some(match task.await {
                        Ok(bytes) => String::from_utf8(bytes).map_err(|_| NoContext::NotText),
                        Err(error) => Err(NoContext::Unreadable(error.to_string())),
                    });
                }
            }
            if !this
                .update(cx, |panel, _cx| {
                    panel.render_loading_key.as_ref() == Some(&key)
                })
                .unwrap_or(false)
            {
                return;
            }
            let sources = changes
                .iter()
                .zip(&fallback_texts)
                .filter_map(|(change, text)| Some((change.path.clone(), text.clone()?)))
                .collect();
            let files = crate::session::background(async move {
                changes
                    .iter()
                    .enumerate()
                    .map(|(index, change)| {
                        render_file(
                            change,
                            texts.get(index),
                            fallback_texts[index].as_ref(),
                            RenderFileContext {
                                cwd: &cwd,
                                options: DiffOptions {
                                    ignore_ws: key.ignore_ws,
                                    show_invisibles: key.show_invisibles,
                                },
                                theme: &appearance.theme,
                                colors: &appearance.colors,
                                whitespace_style: &appearance.whitespace_style,
                            },
                        )
                    })
                    .unzip::<_, _, Vec<_>, Vec<_>>()
            })
            .await;
            let (files, no_context) = files;
            let _ = this.update(cx, |panel, cx| {
                if panel.render_loading_key.as_ref() == Some(&key) {
                    let previous = panel
                        .cache
                        .take()
                        .filter(|cache| cache.session == key.session && cache.scope == key.scope);
                    let list = match previous {
                        Some(DiffCache { mut list, .. }) => {
                            list.replace_files(files);
                            list
                        }
                        None => DiffList::new(files, Vec::new(), cx),
                    };
                    panel.cache = Some(DiffCache {
                        session: key.session.clone(),
                        scope: key.scope,
                        revision: key.revision,
                        dark: key.dark,
                        ignore_ws: key.ignore_ws,
                        show_invisibles: key.show_invisibles,
                        list,
                        fallback_texts: sources,
                        no_context,
                    });
                    panel.render_loading_key = None;
                    panel.apply_pending_file_focus(&key.session, key.scope, cx);
                    cx.changed();
                }
            });
        })
        .detach();
    }

    fn ensure_cache(&mut self, cx: &mut ModelCx<Self>) -> bool {
        let pending_focus = self
            .workspace_store
            .read(cx)
            .pending_diff_focus_for(self.session_id.as_deref());
        if let Some(request) = pending_focus {
            if self.session_id.as_deref() == Some(request.session.as_str()) {
                self.scopes
                    .insert(request.session.clone(), DiffScope::Turn(request.turn));
            } else {
                self.workspace_store.update(cx, |store, cx| {
                    store.discard_diff_focus_for(self.session_id.as_deref(), cx);
                });
            }
        }
        let dark = cx.theme().mode.is_dark();
        let (session, scope, revision, cwd) = {
            let store = self.workspace_store.read(cx);
            let Some(active) = store.diff_active_state_for(self.session_id.as_deref(), cx) else {
                self.cache = None;
                return false;
            };
            let session = active.session;
            let Some(scope) = self.selected_scope(&session, cx) else {
                self.cache = None;
                return false;
            };
            (
                session,
                scope,
                store.diff_refresh_generation_for(self.session_id.as_deref()),
                active.cwd,
            )
        };
        if self
            .cache
            .as_ref()
            .is_some_and(|cache| cache.session != session || cache.scope != scope)
        {
            self.cache = None;
        }
        if self
            .render_loading_key
            .as_ref()
            .is_some_and(|key| key.session != session || key.scope != scope)
        {
            self.render_loading_key = None;
        }
        if matches!(scope, DiffScope::WorkingTree | DiffScope::Branch) {
            let base = (scope == DiffScope::Branch)
                .then(|| self.bases.get(&session).cloned())
                .flatten();
            self.request_git_preview(
                session.clone(),
                cwd.clone(),
                scope,
                base.clone(),
                GitPreviewOptions {
                    revision,
                    ignore_ws: self.ignore_ws,
                },
                cx,
            );
            let Some(_) = self.git_preview.as_ref().filter(|preview| {
                preview.session == session
                    && preview.scope == scope
                    && preview.base == base
                    && preview.revision == revision
                    && preview.ignore_ws == self.ignore_ws
            }) else {
                return self
                    .cache
                    .as_ref()
                    .is_some_and(|c| !c.list.files.is_empty());
            };
        }

        let fresh = self.cache.as_ref().is_none_or(|c| {
            c.session != session
                || c.scope != scope
                || c.revision != revision
                || c.dark != dark
                || c.ignore_ws != self.ignore_ws
                || c.show_invisibles != self.show_invisibles
        });
        if fresh {
            let appearance = RenderAppearance::of(cx);
            let (changes, texts) = match scope {
                DiffScope::Turn(turn) => {
                    let changes = self
                        .workspace_store
                        .read(cx)
                        .with_diff_turn_changes_for(
                            self.session_id.as_deref(),
                            turn,
                            |changes, _| changes.to_vec(),
                            cx,
                        )
                        .unwrap_or_default();
                    (changes, Vec::new())
                }
                DiffScope::WorkingTree | DiffScope::Branch => {
                    let preview = self
                        .git_preview
                        .as_ref()
                        .expect("matching git preview checked above");
                    (preview.result.changes.clone(), preview.result.texts.clone())
                }
            };
            self.request_rendered_files(
                RenderKey {
                    session,
                    scope,
                    revision,
                    dark,
                    ignore_ws: self.ignore_ws,
                    show_invisibles: self.show_invisibles,
                },
                changes,
                texts,
                cwd,
                appearance,
                cx,
            );
            return false;
        }
        self.apply_pending_file_focus(&session, scope, cx);
        self.cache
            .as_ref()
            .is_some_and(|c| !c.list.files.is_empty())
    }

    fn render_tab_strip(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let chrome = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref());
        let panel_open = chrome.right_panel_open;
        let expanded = chrome.right_panel_expanded;
        let active = chrome.right_tab;
        let hosts_caption = self.at_window_corner
            && window_caption::hosts_caption_for_state(
                window_caption::CaptionSurface::RightPanel,
                panel_open,
                active,
            );
        let store = self.workspace_store.clone();
        let store_close = self.workspace_store.clone();
        let session_expand = self.session_id.clone();
        let session_close = self.session_id.clone();
        let select_tab = clone_move!(store = self.workspace_store, session_id = self.session_id => move |tab, cx: &mut ClientUi| {
            store.update(cx, |store, cx| {
                store.set_right_tab_for(session_id.as_deref(), tab, cx)
            });
        });
        let agents = {
            let store = self.workspace_store.read(cx);
            self.session_id.as_deref().and_then(|id| {
                let agents = Agents::of(store, id, cx);
                (!agents.is_empty() || active == RightTab::Agents).then(|| agents.count())
            })
        };
        let count = self.session_id.as_deref().map_or(0, |id| {
            self.workspace_store
                .read(cx)
                .pull_requests(id)
                .iter()
                .filter(|link| link.visible())
                .count()
        });
        let build_tabs = move |icon_only| {
            let select_diff = select_tab.clone();
            let select_plan = select_tab.clone();
            let select_pr = select_tab.clone();
            let select_agents = select_tab.clone();
            let tabs = TabBar::new("right-panel-tabs")
                .underline()
                .hairline(false)
                .aria_label(t!("panel_tabs"))
                .icon_only(icon_only)
                .fill_width()
                .item(
                    TabItem::new("diff-tab", ts!("title"))
                        .icon(IconName::File)
                        .selected(active == RightTab::Diff)
                        .on_activate(move |_, _, cx| select_diff(RightTab::Diff, cx)),
                )
                .item(
                    TabItem::new("plan-tab", tr_s!("tasks.tab"))
                        .icon(IconName::Map)
                        .selected(active == RightTab::Plan)
                        .on_activate(move |_, _, cx| select_plan(RightTab::Plan, cx)),
                );
            let tabs = if let Some(listed) = agents {
                tabs.item(
                    TabItem::new("agents-tab", tr_s!("agents.title"))
                        .icon(IconName::Bot)
                        .selected(active == RightTab::Agents)
                        .count(listed)
                        .on_activate(move |_, _, cx| select_agents(RightTab::Agents, cx)),
                )
            } else {
                tabs
            };
            tabs.item(
                TabItem::new("pull-requests-tab", tr_s!("pull_requests.title"))
                    .icon(IconName::GitPullRequest)
                    .selected(active == RightTab::PullRequests)
                    .count(count)
                    .on_activate(move |_, _, cx| select_pr(RightTab::PullRequests, cx)),
            )
        };
        let measured = self.tab_icons.get();
        let icons = measured.map(|icons| {
            self.motion
                .transition("tab-icons", if icons { 1f32 } else { 0. }, window, cx)
        });
        let tab_icons = self.tab_icons.clone();
        let panel = cx.owner_id();
        let subject = {
            let store = self.workspace_store.read(cx);
            self.lead
                .as_deref()
                .zip(self.session_id.as_deref())
                .map(|(lead, agent)| {
                    let title = Agents::of(store, lead, cx).title(store, agent);
                    ts!("agent_subject", title = title.as_str())
                })
        };
        let subject = self
            .motion
            .shown("diff-subject", subject, window, cx)
            .map(|shown| {
                let label = shown.value.clone();
                shown.fold_across(
                    material::chip_surface(cx.theme().secondary, cx.theme().foreground, cx)
                        .dbg("diff-subject")
                        .flex_shrink(1.)
                        .min_width(0.0)
                        .max_width(SUBJECT_WIDEST)
                        .child(fade_box(label)),
                )
            });
        let shown = measured.unwrap_or(false);
        let opacity = icons.unwrap_or(if shown { 1. } else { 0. });
        let layer = |icon_only: bool| {
            let opacity = if icon_only { opacity } else { 1. - opacity };
            block()
                .id(if icon_only {
                    "tabs-icons"
                } else {
                    "tabs-labelled"
                })
                .opacity(opacity)
                .disabled(icon_only != shown)
                .when(icon_only != shown, |b| {
                    b.pointer_events(fuju::PointerEvents::None)
                })
                .child(build_tabs(icon_only))
        };
        let tabs = block()
            .layout_children(TabWidths)
            .clip()
            .child(layer(false))
            .child(layer(true))
            .on_children_layout(move |layers, _, cx| {
                if let [full, available] = layers {
                    let narrow = full.width > available.width + 0.25;
                    if tab_icons.replace(Some(narrow)) != Some(narrow) {
                        cx.redraw(panel);
                    }
                }
            })
            .grow_min()
            .height(material::bar_height(material::Bar::Toolbar, false))
            .margin_bottom(-1.)
            .self_end();
        let kind = if hosts_caption {
            material::Bar::Strip
        } else {
            material::Bar::Toolbar
        };
        kids!(
            material::bar_divider_below(material::bar("right-panel-header", kind, false, cx), cx)
                .when(hosts_caption, |strip| strip.pad_right(0.0)),
            tabs,
            ..subject,
            window_caption::drag_region(crate::window_drag_area(
                "right-panel-tabs-drag",
                block()
                    .fixed()
                    .width(cx.theme().tokens.spacing.sm)
                    .fill_height(),
                window,
                cx,
            )),
            material::toolbar_icon_button(
                "diff-expand",
                if expanded {
                    IconName::Minimize
                } else {
                    IconName::Maximize
                },
                if expanded {
                    t!("restore_width")
                } else {
                    t!("expand_width")
                },
                false,
            )
            .dbg("diff-expand")
            .fixed()
            .on_activate(update_cb!(store => |store, cx| {
                store.toggle_diff_expanded_for(session_expand.as_deref(), cx);
            })),
            material::toolbar_icon_button("diff-close", IconName::Close, t!("close"), false)
                .dbg("diff-close")
                .fixed()
                .on_activate(update_cb!(store_close => |store, cx| {
                    store.close_right_panel_for(session_close.as_deref(), cx);
                })),
            ..hosts_caption.then(|| window_caption::caption_controls(window, cx))
        )
        .widget()
    }

    fn compact(&self, cx: &ClientUi) -> bool {
        self.window_state.read(cx).compact
    }

    fn on_view_option(&mut self, option: &DiffViewOption, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.apply_view_option(*option, cx);
    }

    fn on_selection_menu(
        &mut self,
        action: &DiffSelectionMenu,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(list) = self.cache.as_ref().map(|cache| &cache.list) else {
            return;
        };
        if list.selection.is_none() {
            return;
        }
        match action {
            DiffSelectionMenu::CopyLines => {
                let text = list.selected_lines();
                if !text.is_empty() {
                    cx.copy_text(text);
                }
            }
            DiffSelectionMenu::AddComment => self.start_comment(window, cx),
        }
    }

    fn start_comment(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.comment_input =
            Some(cx.model(|cx| InputState::new(window, cx).placeholder(t!("comment_placeholder"))));
        self.remeasure_lists();
        cx.changed();
    }

    fn absolute_file_path(&self, file: &RenderedFile, cx: &ClientUi) -> String {
        let path = Path::new(&file.path);
        if path.is_absolute() {
            return file.path.clone();
        }
        match self
            .workspace_store
            .read(cx)
            .diff_active_state_for(self.session_id.as_deref(), cx)
        {
            Some(active) => active.cwd.join(path).to_string_lossy().into_owned(),
            None => file.path.clone(),
        }
    }

    fn apply_view_option(&mut self, option: DiffViewOption, cx: &mut ModelCx<Self>) {
        match option {
            DiffViewOption::Split => {
                self.workspace_store.update(cx, |store, cx| {
                    let split = store.diff_split_for(self.session_id.as_deref());
                    store.set_diff_split_for(self.session_id.as_deref(), !split, cx);
                });
                self.remeasure_lists();
            }
            DiffViewOption::Wrap => {
                self.workspace_store.update(cx, |store, cx| {
                    store.toggle_diff_wrap_for(self.session_id.as_deref(), cx)
                });
                self.remeasure_lists();
            }
            DiffViewOption::Whitespace => {
                self.ignore_ws = !self.ignore_ws;
                self.git_preview = None;
            }
            DiffViewOption::Invisibles => {
                self.show_invisibles = !self.show_invisibles;
            }
        }
        cx.changed();
    }

    fn render_toolbar(&self, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        let active_state = self
            .workspace_store
            .read(cx)
            .diff_active_state_for(self.session_id.as_deref(), cx);
        let session = active_state
            .as_ref()
            .map(|active| active.session.clone())
            .unwrap_or_default();
        let selected_scope = self.selected_scope(&session, cx);
        let turns: Rc<[usize]> = self
            .workspace_store
            .read(cx)
            .diff_turns_for(self.session_id.as_deref(), cx)
            .into_iter()
            .rev()
            .collect();
        let label = match selected_scope {
            Some(DiffScope::Turn(turn)) => {
                ts!("turn", count = self.turn_number(&session, turn, cx))
            }
            Some(DiffScope::WorkingTree) => ts!("working_tree"),
            Some(DiffScope::Branch) => ts!("branch_changes"),
            None => ts!("no_changes"),
        };
        let muted = cx.theme().muted_foreground;
        let panel = cx.owner();
        let session_selector = session.clone();

        let trigger = Button::new("diff-turn-select")
            .ghost_outline_compact()
            .child(kids!(
                hstack()
                    .gap_sm(cx)
                    .items_center()
                    .text_body(compact, cx)
                    .font_medium(),
                fade_text(label),
                Icon::new(IconName::ChevronDown).ink(muted)
            ));

        let selector =
            Popover::new("diff-turn-popover")
                .trigger(trigger)
                .content(move |_, _, cx| {
                    let panel_for = panel.clone();
                    let session_for = session_selector.clone();
                    let scope_row =
                        |id: &'static str,
                         label: smol_str::SmolStr,
                         scope: DiffScope,
                         cx: &mut crate::session::ModelCx<crate::widgets::popover::PopoverState>| {
                            let panel = panel_for.clone();
                            let session = session_for.clone();
                            kids!(menu_row(
                                id.into(),
                                label.clone(),
                                selected_scope == Some(scope),
                                compact,
                                cx,
                            ), block().grow().child(fade_text(label)), if selected_scope == Some(scope) => Icon::new(IconName::Check))
                            .on_activate({
                                let popover = cx.owner();
                                move |_, window, cx| {
                                    panel.update(cx, |this, cx| {
                                        this.scopes.insert(session.clone(), scope);
                                        this.cache = None;
                                        this.workspace_store.update(cx, |store, cx| {
                                            store.discard_diff_focus_for(
                                                this.session_id.as_deref(),
                                                cx,
                                            );
                                        });
                                        cx.changed();
                                    });
                                    popover.update(cx, |state, cx| state.dismiss(window, cx));
                                }
                            })
                        };
                    let turn_rows = (!turns.is_empty()).then(|| {
                        let turns = turns.clone();
                        let panel = panel.clone();
                        let session = session_selector.clone();
                        let popover = cx.owner();
                        crate::scroll::VirtualList::uniform(
                            "diff-turn-items",
                            turns.len(),
                            move |range, _, cx| {
                                range
                                    .map(|index| {
                                        let turn = turns[index];
                                        block().pad_bottom(2.0).child(turn_row(
                                            turn,
                                            selected_scope == Some(DiffScope::Turn(turn)),
                                            compact,
                                            &panel,
                                            &session,
                                            &popover,
                                            cx,
                                        ))
                                    })
                                    .collect()
                            },
                        )
                        .fill_width()
                        .min_height(0.0)
                    });
                    kids!(vstack()
                        .id("diff-turn-list")
                        .role(Role::Menu)
                        .aria_label(t!("scope_menu"))
                        .min_width(190.)
                        .max_height(320.)
                        .pad_top(4.0)
                        .pad_x(4.0)
                        .pad_bottom(if turn_rows.is_some() {
                            cx.theme().tokens.spacing.xxs
                        } else {
                            cx.theme().tokens.spacing.xs
                        })
                        .gap(2.0), scope_row(
                            "diff-scope-working",
                            t!("working_tree").into(),
                            DiffScope::WorkingTree,
                            cx,
                        ), scope_row(
                            "diff-scope-branch",
                            t!("branch_changes").into(),
                            DiffScope::Branch,
                            cx,
                        ), block()
                                .fixed()
                                .pad_x(8.0)
                                .pad_top(8.0)
                                .pad_bottom(4.0)
                                .text_caption(cx)
                                .child(fade_text(t!("turns"))), ..turn_rows)
                });

        let branch_scope = selected_scope == Some(DiffScope::Branch);
        let base_selector = {
            let mut branches: Rc<[String]> = self
                .git_preview
                .as_ref()
                .map(|preview| preview.result.branches.as_slice().into())
                .unwrap_or_default();
            if branches.is_empty() {
                branches = active_state
                    .as_ref()
                    .map(|active| active.branches.as_slice().into())
                    .unwrap_or_default();
            }
            let current = self
                .bases
                .get(&session)
                .cloned()
                .or_else(|| {
                    self.git_preview
                        .as_ref()
                        .and_then(|p| p.result.base.clone())
                })
                .unwrap_or_default();
            let panel = cx.owner();
            let session_base = session.clone();
            let current_label = current.clone();
            let current: Rc<str> = current.into();
            let trigger = Button::new("diff-base-select")
                .ghost_outline_compact()
                .label(current_label)
                .icon(IconName::ChevronDown);
            Popover::new("diff-base-popover")
                .trigger(trigger)
                .content(move |_, _, cx| {
                    let branches = branches.clone();
                    let current = current.clone();
                    let panel = panel.clone();
                    let session = session_base.clone();
                    let popover = cx.owner();
                    let branch_count = branches.len();
                    let widest = branches
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, branch)| branch.chars().count())
                        .map_or(0, |(index, _)| index);
                    block()
                        .id("diff-base-list")
                        .role(Role::Menu)
                        .aria_label(t!("base_branches"))
                        .child(
                            crate::scroll::VirtualList::uniform(
                                "diff-base-items",
                                branch_count,
                                move |range, _, cx| {
                                    range
                                        .map(|index| {
                                            let branch = &branches[index];
                                            let panel = panel.clone();
                                            let session = session.clone();
                                            let popover = popover.clone();
                                            block().pad_bottom(2.0).child(base_row(
                                                index,
                                                branch,
                                                *branch == *current,
                                                compact,
                                                move |chosen, window, cx| {
                                                    panel.update(cx, |this, cx| {
                                                        this.bases.insert(session.clone(), chosen);
                                                        this.cache = None;
                                                        this.git_preview = None;
                                                        cx.changed();
                                                    });
                                                    popover.update(cx, |state, cx| {
                                                        state.dismiss(window, cx)
                                                    });
                                                },
                                                cx,
                                            ))
                                        })
                                        .collect()
                                },
                            )
                            .width_from_row(widest)
                            .min_width(180.)
                            .max_height(280.)
                            .pad_top(4.0)
                            .pad_x(4.0)
                            .pad_bottom(if branch_count == 0 {
                                cx.theme().tokens.spacing.xs
                            } else {
                                cx.theme().tokens.spacing.xxs
                            }),
                        )
                })
                .widget()
        };
        let base_selector =
            crate::motion::sampled_fade_if("diff-base-selector", branch_scope, |_, _| {
                base_selector
            });

        let store = self.workspace_store.read(cx);
        let wrap_on = store.diff_word_wrap_for(self.session_id.as_deref());
        let split_on = store.diff_split_for(self.session_id.as_deref());
        let options = view_toggles(
            [
                DiffViewOption::Split,
                DiffViewOption::Wrap,
                DiffViewOption::Whitespace,
                DiffViewOption::Invisibles,
            ],
            [
                "diff-view-split",
                "diff-wrap",
                "diff-whitespace",
                "diff-invisibles",
            ],
            split_on,
            wrap_on,
            self.ignore_ws,
            self.show_invisibles,
        );
        let mut toolbar =
            material::bar("diff-toolbar", material::Bar::Toolbar, compact, cx).child(selector);
        if compact {
            toolbar = toolbar.child(base_selector).spacer().child(
                material::toolbar_icon_button(
                    "diff-view-options",
                    IconName::Ellipsis,
                    tr!("mobile.more_actions"),
                    true,
                )
                .dropdown_menu(move |mut menu, _, _| {
                    for (option, _, _, on, label) in &options {
                        menu = menu.menu_with_check(label.clone(), *on, *option);
                    }
                    menu
                }),
            );
        } else {
            toolbar = toolbar.spacer();
            for (option, id, icon, on, label) in options {
                toolbar = toolbar.child(
                    material::toolbar_icon_button(id, icon, label, false)
                        .selected(on)
                        .on_activate(
                            cx.handler(move |this, _, _, cx| this.apply_view_option(option, cx)),
                        ),
                );
            }
            toolbar = toolbar.child(base_selector);
        }
        toolbar.widget()
    }

    fn review_excerpt(&self, selection: &LineSelection) -> String {
        let Some(file) = self.cache.as_ref().and_then(|cache| {
            cache
                .list
                .files
                .iter()
                .find(|file| file.path == selection.file)
        }) else {
            return String::new();
        };
        let start = selection.row_start.min(selection.row_end);
        let end = selection.row_start.max(selection.row_end);
        let selected = file
            .all_rows
            .iter()
            .enumerate()
            .filter(|(index, _)| *index >= start && *index <= end)
            .map(|(_, row)| (row.kind, row.old, row.new, row.source(selection.side)))
            .collect::<Vec<_>>();
        let old_start = selected.iter().find_map(|(_, old, _, _)| *old).unwrap_or(0);
        let new_start = selected.iter().find_map(|(_, _, new, _)| *new).unwrap_or(0);
        let old_count = selected
            .iter()
            .filter(|(kind, ..)| *kind != RowKind::Added)
            .count();
        let new_count = selected
            .iter()
            .filter(|(kind, ..)| *kind != RowKind::Removed)
            .count();
        let mut lines = vec![format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@"
        )];
        lines.extend(selected.into_iter().map(|(kind, _, _, text)| {
            let marker = match kind {
                RowKind::Added => '+',
                RowKind::Removed => '-',
                RowKind::Context => ' ',
            };
            format!("{marker}{text}")
        }));
        lines.join("\n")
    }

    fn submit_comment(&mut self, cx: &mut ModelCx<Self>) {
        let Some(selection) = self
            .cache
            .as_ref()
            .and_then(|cache| cache.list.selection.clone())
        else {
            return;
        };
        let Some(input) = self.comment_input.as_ref() else {
            return;
        };
        let text = input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let (section_id, section_title) = match self
            .cache
            .as_ref()
            .map(|cache| (cache.scope, cache.session.as_str()))
        {
            Some((DiffScope::Turn(turn), session)) => {
                let number = self.turn_number(session, turn, cx);
                (format!("turn:{number}"), format!("Turn {number}"))
            }
            Some((DiffScope::WorkingTree, _)) => {
                ("unstaged".to_string(), "Working tree".to_string())
            }
            Some((DiffScope::Branch, _)) => ("branch".to_string(), "Branch changes".to_string()),
            None => ("diff".to_string(), "Review".to_string()),
        };
        let comment = ReviewComment::new(
            selection.file.clone(),
            selection.line_start,
            selection.line_end,
            selection.side,
            text,
            self.review_excerpt(&selection),
            section_id,
            section_title,
            selection.start_index,
            selection.end_index,
        );
        let session_id = self.session_id.clone().unwrap_or_default();
        self.workspace_store.update(cx, |store, _cx| {
            store.add_review_comment_for(session_id, comment);
        });
        if let Some(cache) = self.cache.as_mut() {
            cache.list.selection = None;
        }
        self.comment_input = None;
        self.remeasure_lists();
        cx.changed();
    }

    fn render_body(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let loading = self.cache.is_none()
            && (self.loading_key.is_some() || self.render_loading_key.is_some());
        let fade = crate::motion::CrossFade::binary("diff-loading", !loading, window, cx).fill();
        let column = |body: Widget| block().fill().vertical().child(body).widget();
        let mut layers = Vec::new();
        if fade.shows(0) {
            layers.push((0, column(self.render_status(ts!("loading"), cx))));
        }
        if !loading {
            layers.push((1, column(self.render_loaded(window, cx))));
        }
        fade.render(layers).grow_min_h().fill_width().widget()
    }

    fn render_loaded(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let Some(cache) = self.cache.as_ref() else {
            if self.loading_key.is_some() || self.render_loading_key.is_some() {
                return self.render_status(ts!("loading"), cx);
            }
            return self.render_empty(cx);
        };
        let viewport = if cache.list.files.is_empty() {
            self.render_empty(cx)
        } else {
            let store = self.workspace_store.read(cx);
            let split = store.diff_split_for(self.session_id.as_deref());
            let wrap = store.diff_word_wrap_for(self.session_id.as_deref());
            render_list(self, "diff-body", split, wrap, window, cx)
        };
        let mut content = vstack()
            .full_min_h()
            .pad_x(self.motion.transition(
                "page-inset",
                if self.compact(cx) {
                    material::COMPACT_PAGE_INSET
                } else {
                    0.
                },
                window,
                cx,
            ))
            .child(viewport);

        let preview = self
            .git_preview
            .as_ref()
            .filter(|preview| preview.session == cache.session && preview.scope == cache.scope);
        let truncated = preview
            .is_some_and(|preview| preview.result.truncated)
            .then(|| ts!("truncated"));
        let error = preview.and_then(|preview| preview.result.error.clone());
        let partial = match cache.scope {
            DiffScope::Turn(turn) => self
                .workspace_store
                .read(cx)
                .with_diff_turn_changes_for(
                    self.session_id.as_deref(),
                    turn,
                    |_, completeness| completeness == agent::ChangeCompleteness::Partial,
                    cx,
                )
                .unwrap_or_default(),
            DiffScope::WorkingTree | DiffScope::Branch => false,
        }
        .then(|| ts!("turn_partial"));
        for (id, notice) in [
            ("diff-turn-partial", partial),
            ("diff-truncated", truncated),
            ("diff-error", error),
        ] {
            if let Some(fold) = crate::motion::fold_opt(id, notice, window, cx, |notice, _, cx| {
                render_notice(notice.clone(), cx)
            }) {
                content = content.child(fold);
            }
        }

        content.widget()
    }

    fn render_status(&self, message: String, cx: &mut ModelCx<Self>) -> Widget {
        vstack()
            .grow()
            .items_center()
            .justify_center()
            .muted_fg(cx)
            .child(message)
            .widget()
    }

    fn render_comment_ui(
        &self,
        file: &str,
        old: Option<u32>,
        new: Option<u32>,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let mut rows = self
            .observed_review_comments
            .iter()
            .filter(|comment| {
                comment.file == file
                    && match comment.side {
                        ReviewSide::Old => old,
                        ReviewSide::New => new,
                    } == Some(comment.line_end)
            })
            .map(|comment| {
                kids!(
                    material::card(cx)
                        .horizontal()
                        .items_center()
                        .min_width(crate::scene::fraction(1.))
                        .font_family(cx.theme().font_family.clone())
                        .text_xs_tok(cx),
                    block()
                        .absolute()
                        .left(0.)
                        .top(6.)
                        .bottom(6.)
                        .width(2.)
                        .pill()
                        .background(cx.theme().primary),
                    Icon::empty().path("icons/pencil.svg"),
                    comment.text.clone()
                )
                .widget()
            })
            .collect::<Vec<_>>();
        let selection = self
            .cache
            .as_ref()
            .and_then(|cache| cache.list.selection.as_ref())
            .filter(|selection| {
                selection.file == file
                    && match selection.side {
                        ReviewSide::Old => old,
                        ReviewSide::New => new,
                    } == Some(selection.line_end)
            });
        if selection.is_some() {
            if let Some(input) = &self.comment_input {
                rows.push(
                    kids!(
                        material::card(cx)
                            .min_width(crate::scene::fraction(1.))
                            .font_family(cx.theme().font_family.clone()),
                        Input::new(input).appearance(false),
                        hstack().justify_end().child(
                            Button::new("diff-submit-comment")
                                .primary_sm()
                                .label(t!("submit_comment"))
                                .on_activate(cx.handler(|this, _, _, cx| {
                                    this.submit_comment(cx);
                                })),
                        )
                    )
                    .widget(),
                );
            } else {
                rows.push(super::list::selection_row(
                    "diff-add-comment",
                    t!("add_comment").into(),
                    None,
                    cx.handler(|this, _, window, cx| {
                        this.start_comment(window, cx);
                    }),
                    cx,
                ));
            }
        }
        rows
    }

    fn render_empty(&self, cx: &mut ModelCx<Self>) -> Widget {
        vstack()
            .dbg("diff-empty")
            .grow_min_h()
            .items_center()
            .justify_center()
            .gap(4.0)
            .child(
                block()
                    .text_body(self.compact(cx), cx)
                    .muted_fg(cx)
                    .child(t!("empty")),
            )
            .widget()
    }
}

fn menu_row(
    id: crate::scene::ViewKey,
    label: smol_str::SmolStr,
    selected: bool,
    compact: bool,
    cx: &ClientUi,
) -> Block {
    material::accessible_clickable(
        material::menu_item_frame(
            compact,
            material::ItemFill::highlight(selected, cx.theme().muted),
            cx,
        ),
        id,
        Role::MenuItem,
        label,
        cx,
    )
    .aria_selected(selected)
    .fixed()
    .fill_width()
    .items_center()
    .text_body(compact, cx)
    .pointer()
}

fn turn_row(
    turn: usize,
    selected: bool,
    compact: bool,
    panel: &Model<DiffPanel>,
    session: &str,
    popover: &Model<PopoverState>,
    cx: &ClientUi,
) -> impl IntoWidget {
    let panel = panel.clone();
    let session = session.to_string();
    let popover = popover.clone();
    let number = panel.read(cx).turn_number(&session, turn, cx);
    let label: smol_str::SmolStr = t!("turn", count = number).into();
    kids!(menu_row(
        ("diff-turn-item", turn).into(),
        label.clone(),
        selected,
        compact,
        cx,
    ), fade_flex(label), if selected => Icon::new(IconName::Check))
    .on_activate(move |_, window, cx| {
        panel.update(cx, |this, cx| {
            this.scopes.insert(session.clone(), DiffScope::Turn(turn));
            this.cache = None;
            this.workspace_store.update(cx, |store, cx| {
                store.select_diff_turn_for(this.session_id.as_deref(), turn, cx);
            });
            cx.changed();
        });
        popover.update(cx, |st, cx| st.dismiss(window, cx));
    })
}

fn base_row(
    index: usize,
    branch: &str,
    selected: bool,
    compact: bool,
    on_pick: impl Fn(String, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> impl IntoWidget {
    let chosen = branch.to_string();
    kids!(menu_row(
        ("diff-base-item", index).into(),
        ts!("base_branch", branch = branch).into(),
        selected,
        compact,
        cx,
    ), fade_flex(branch.to_string()), if selected => Icon::new(IconName::Check))
    .on_activate(move |_, window, cx| on_pick(chosen.clone(), window, cx))
}

impl DiffListHost for DiffPanel {
    fn diff_list(&self) -> Option<&DiffList> {
        self.cache.as_ref().map(|cache| &cache.list)
    }

    fn diff_list_mut(&mut self) -> Option<&mut DiffList> {
        self.cache.as_mut().map(|cache| &mut cache.list)
    }

    fn expand_gap(
        &mut self,
        file: usize,
        lines: Range<u32>,
        direction: ExpandDir,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(list) = self.diff_list_mut() {
            list.expand(file, lines, direction);
        }
        self.comment_input = None;
        cx.changed();
    }

    fn gap_state(&self, file: usize, expandable: bool) -> GapState {
        if expandable {
            return GapState::Expandable;
        }
        GapState::Fixed(
            self.cache
                .as_ref()
                .and_then(|cache| cache.no_context.get(file)?.as_ref())
                .map(NoContext::describe),
        )
    }

    fn file_menu(&self, file: usize, cx: &ClientUi) -> FileMenu {
        let path = self
            .diff_list()
            .and_then(|list| list.files.get(file))
            .map(|file| self.absolute_file_path(file, cx))
            .unwrap_or_default();
        let cwd = self
            .workspace_store
            .read(cx)
            .diff_active_state_for(self.session_id.as_deref(), cx)
            .map(|active| active.cwd);
        Rc::new(move |menu, _, _| menu.path_items(&path, cwd.as_deref()))
    }

    fn row_extras(
        &self,
        file: usize,
        old: Option<u32>,
        new: Option<u32>,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let Some(path) = self
            .diff_list()
            .and_then(|list| list.files.get(file))
            .map(|file| file.path.clone())
        else {
            return Vec::new();
        };
        self.render_comment_ui(&path, old, new, cx)
    }

    fn review_comment_menu(&self, _cx: &ClientUi) -> Option<(bool, smol_str::SmolStr)> {
        Some((self.comment_input.is_none(), t!("add_comment").into()))
    }
}

impl Component for DiffPanel {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.ensure_cache(cx);
        let tab = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref())
            .right_tab;
        let compact = self.compact(cx);
        let strip = self
            .motion
            .swap("tab-strip", usize::from(!compact), 2, window, cx);
        let strip_layer = strip
            .shows(1)
            .then(|| (1, self.render_tab_strip(window, cx)));
        let root = vstack()
            .fill()
            .min_width(0.0)
            .fg(cx)
            .on_action(cx.handler(Self::on_view_option))
            .on_action(cx.handler(Self::on_selection_menu))
            .child(block().fixed().child(strip.render(strip_layer)));
        let layer = match tab {
            RightTab::Diff | RightTab::Preview => 0,
            RightTab::PullRequests => 1,
            RightTab::Plan => 2,
            RightTab::Agents => 3,
        };
        let fade = crate::motion::CrossFade::new("right-tab-body", layer, 4, window, cx).fill();
        let body = || vstack().full_min_h();
        let mut layers = Vec::new();
        if fade.shows(0) {
            layers.push((
                0,
                kids!(
                    body().dbg("diff-tab-body"),
                    {
                        let toolbar =
                            self.motion
                                .swap("toolbar", usize::from(compact), 2, window, cx);
                        let layers = [(0, false), (1, true)]
                            .into_iter()
                            .filter(|(layer, _)| toolbar.shows(*layer))
                            .map(|(layer, compact)| (layer, self.render_toolbar(compact, cx)))
                            .collect::<Vec<_>>();
                        toolbar.render(layers)
                    },
                    self.render_body(window, cx)
                )
                .widget(),
            ));
        }
        for (index, view) in [
            (1, self.pull_requests.clone().widget()),
            (2, self.plan.clone().widget()),
            (3, self.agents.clone().widget()),
        ] {
            if fade.shows(index) {
                layers.push((index, body().child(view).widget()));
            }
        }
        root.child(fade.render(layers).grow_min_h())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::list::build_list_items_with;
    use crate::test_client::ScriptedHost;
    use agent::FileChangeKind;
    use tcode_protocol::{ProtocolError, Query, QueryResponse};

    fn test_panel(cx: &mut crate::test_frames::TestPage) -> (ScriptedHost, Model<DiffPanel>) {
        let host = ScriptedHost::unseeded(crate::store::WorkspaceAttachment::Local, cx);
        let ws = cx.model(|_| WindowState::default());
        let panel = cx.model(|cx| DiffPanel::new(host.store.clone(), ws, None, cx));
        (host, panel)
    }

    fn render_key() -> RenderKey {
        RenderKey {
            session: "thread".into(),
            scope: DiffScope::WorkingTree,
            revision: 1,
            dark: true,
            ignore_ws: false,
            show_invisibles: false,
        }
    }

    fn appearance() -> RenderAppearance {
        RenderAppearance {
            theme: HighlightTheme::dark(fuju::Color::WHITE),
            colors: DiffColors {
                added_word_bg: fuju::Color::hsla(0.3, 0.8, 0.5, 0.3),
                removed_word_bg: fuju::Color::hsla(0., 0.8, 0.5, 0.28),
            },
            whitespace_style: RunStyle::default(),
        }
    }

    #[test]
    fn supplied_added_text_and_binary_changes_render_without_fallback_reads() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (host, panel) = test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.request_rendered_files(
                render_key(),
                vec![
                    FileChange {
                        path: "/workspace/added.rs".into(),
                        kind: FileChangeKind::Create,
                        diff: Some("@@ -0,0 +1 @@\n+fn added() {}\n".into()),
                    },
                    FileChange {
                        path: "/workspace/image.png".into(),
                        kind: FileChangeKind::Modify,
                        diff: None,
                    },
                    FileChange {
                        path: "/workspace/binary.dat".into(),
                        kind: FileChangeKind::Modify,
                        diff: Some("diff --git a/binary.dat b/binary.dat\nindex abc..def 100644\nBinary files a/binary.dat and b/binary.dat differ\n".into()),
                    },
                ],
                vec![
                    GitFileText {
                        old: None,
                        new: Some("fn added() {}\n".into()),
                    },
                    GitFileText::default(),
                    GitFileText::default(),
                ],
                PathBuf::from("/workspace"),
                appearance(),
                cx,
            );
        });
        cx.flush();
        for (_, query) in host.queries() {
            assert!(
                !matches!(query, Query::ReadFilePreview { .. }),
                "supplied added-file text and binary changes need no fallback file read"
            );
        }
        panel.read_with(cx, |panel, _| {
            let cache = panel
                .cache
                .as_ref()
                .expect("files render without host file replies");
            assert_eq!(cache.list.files.len(), 3);
            assert_eq!(
                cache.list.files[2].notice,
                Some(super::super::model::FileNotice::Binary)
            );
            assert!(cache.list.files[2].all_rows.is_empty());
            assert_eq!(cache.list.files[0].added, Some(1));
        });
    }

    #[test]
    fn an_oversized_fallback_preview_keeps_the_stored_patch() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (host, panel) = test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.request_rendered_files(
                render_key(),
                (0..2)
                    .map(|index| FileChange {
                        path: format!("file-{index}.rs"),
                        kind: FileChangeKind::Modify,
                        diff: Some("@@ -1 +1 @@\n-old\n+new\n".into()),
                    })
                    .collect(),
                Vec::new(),
                PathBuf::from("/workspace"),
                appearance(),
                cx,
            )
        });
        loop {
            cx.flush();
            if panel.read_with(cx, |panel, _| panel.cache.is_some()) {
                break;
            }
            let reads: Vec<_> = host
                .queries()
                .into_iter()
                .filter_map(|(id, q)| match q {
                    Query::ReadFilePreview { path } => Some((id, path)),
                    _ => None,
                })
                .collect();
            assert!(
                !reads.is_empty(),
                "loading waits for outstanding host previews"
            );
            for (id, path) in reads {
                host.reply_query(
                    id,
                    if path.ends_with("file-1.rs") {
                        Err(ProtocolError::new(
                            "file_too_large",
                            "preview exceeds the host limit",
                        ))
                    } else {
                        Ok(QueryResponse::FileBytes(b"new\n".to_vec()))
                    },
                );
            }
        }
        panel.read_with(cx, |panel, _| {
            let files = &panel.cache.as_ref().unwrap().list.files;
            let oversized = &files[1];
            assert_eq!((oversized.added, oversized.removed), (Some(1), Some(1)));
            assert!(
                !oversized.expandable,
                "an oversized preview never invents unseen context"
            );
        });
    }

    #[test]
    fn out_of_workspace_turn_change_renders_from_stored_diff_without_file_text() {
        let path = "/tmp/tcode-outside-workspace.rs";
        let change = FileChange {
            path: path.into(),
            kind: FileChangeKind::Modify,
            diff: Some("@@ -1 +1 @@\n-fn old_value() {}\n+fn new_value() {}\n".into()),
        };
        let colors = DiffColors {
            added_word_bg: fuju::Color::hsla(0.3, 0.8, 0.5, 0.3),
            removed_word_bg: fuju::Color::hsla(0., 0.8, 0.5, 0.28),
        };

        let (file, _) = render_file(
            &change,
            None,
            None,
            RenderFileContext {
                cwd: Path::new("/workspace/repository"),
                options: DiffOptions {
                    ignore_ws: false,
                    show_invisibles: false,
                },
                theme: &HighlightTheme::dark(fuju::Color::WHITE),
                colors: &colors,
                whitespace_style: &RunStyle::default(),
            },
        );

        assert_eq!(file.path, path);
        assert_eq!(file.added, Some(1));
        assert_eq!(file.removed, Some(1));
        assert_eq!(file.all_rows.len(), 2);
        let items = build_list_items_with(std::slice::from_ref(&file), &[]);
        for rows in [&items.unified, &items.split] {
            let content = rows
                .iter()
                .filter_map(|row| match row {
                    super::super::rows::DisplayRow::Code { left, right, .. } => Some((
                        left.map(|ix| file.all_rows[ix].source_text.as_str()),
                        right.map(|ix| file.all_rows[ix].source_text.as_str()),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(
                content
                    .iter()
                    .any(|(old, _)| *old == Some("fn old_value() {}"))
            );
            assert!(
                content
                    .iter()
                    .any(|(_, new)| *new == Some("fn new_value() {}"))
            );
        }
    }
}

struct TabWidths;

impl fuju::Element for TabWidths {
    fn layout(&mut self, limits: fuju::Limits, children: &mut fuju::LayoutChildren) -> fuju::Size {
        let natural = children.measure(0, fuju::Limits::UNBOUNDED);
        let size = limits.constrain(natural);
        let full = fuju::Size::new(size.width.max(natural.width), size.height);
        children.measure(0, fuju::Limits::tight(full));
        children.place(0, full.into());
        children.measure(1, fuju::Limits::tight(size));
        children.place(1, size.into());
        size
    }
}
