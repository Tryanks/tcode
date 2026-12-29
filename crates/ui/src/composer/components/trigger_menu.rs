use super::super::*;
use crate::store::ThreadKey;
use gpui_base::input::InputHitArea;
use tcode_core::project::SessionMeta;

crate::tr_scope!("composer.");

fn mentionable(meta: &SessionMeta, session_id: &str) -> bool {
    meta.id != session_id && meta.draft_text.is_none()
}

impl Composer {
    pub(in super::super) fn menu_visible(&self, cx: &App) -> bool {
        let Some(trigger) = self.active_trigger.as_ref() else {
            return false;
        };
        if self.menu_dismissed || self.recording_take(cx) {
            return false;
        }
        trigger.kind == TriggerKind::Path || !self.menu_rows(cx).0.is_empty()
    }

    pub(in super::super) fn recompute_trigger(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let state = self.input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let trigger = detect_composer_trigger(&text, cursor, &tcode_core::mention::mentions(&text));
        if trigger != self.active_trigger {
            self.menu_highlight = 0;
            self.menu_dismissed = false;
        }
        let token = |trigger: &Option<ComposerTrigger>| {
            trigger
                .as_ref()
                .map(|trigger| (trigger.kind, trigger.range.start))
        };
        if token(&trigger) != token(&self.active_trigger) {
            self.menu_settled_shown = false;
        }
        if let Some(trigger) = trigger.as_ref().filter(|t| t.kind == TriggerKind::Path) {
            self.ensure_workspace(cx);
            if !trigger.query.is_empty()
                && self.active_trigger.as_ref() != Some(trigger)
                && self.reads_threads(cx)
            {
                let query = trigger.query.clone();
                self.workspace_store
                    .update(cx, |store, cx| store.find_settled(query, cx))
                    .detach();
            }
        }
        self.active_trigger = trigger;
        self.trigger_text_len = text.len();
    }

    pub(in super::super) fn ensure_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.composer_state(cx).active_cwd.clone() else {
            return;
        };
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        if self.workspace_loading || self.workspace.as_ref().is_some_and(|(c, _)| *c == cwd) {
            return;
        }
        self.workspace_loading = true;
        let store = self.workspace_store.clone();
        let walked = store.update(cx, |store, cx| store.list_workspace_for(&session_id, cx));
        cx.spawn_then(walked, move |this, walked, cx| {
            this.workspace = Some((cwd, walked));
            this.workspace_loading = false;
            cx.notify();
        });
    }

    pub(in super::super) fn menu_rows(&self, cx: &App) -> (Vec<MenuRow>, String, bool) {
        let Some(trigger) = self.active_trigger.as_ref() else {
            return (Vec::new(), String::new(), false);
        };
        match trigger.kind {
            TriggerKind::Path => {
                let (entries, empty) = match self.workspace.as_ref().map(|(_, listed)| listed) {
                    Some(Err(reason)) => (&[][..], ts!("files_failed", reason = reason)),
                    Some(Ok(listing)) => (listing.entries.as_slice(), ts!("no_files")),
                    None => (&[][..], ts!("no_files")),
                };
                let (threads, settled) = self.thread_rows(&trigger.query, cx);
                let agents = self.agent_rows(&trigger.query, cx);
                let projects = self.project_rows(&trigger.query, cx);
                let named = !threads.is_empty()
                    || !agents.is_empty()
                    || !projects.is_empty()
                    || !settled.is_empty();
                let settled = if self.menu_settled_shown || settled.is_empty() {
                    settled
                } else {
                    vec![MenuRow {
                        primary: crate::i18n::counted(
                            "composer.settled_found_one",
                            "composer.settled_found",
                            settled.len(),
                        ),
                        secondary: String::new(),
                        machine: None,
                        icon: MenuIcon::Fold,
                        accept: MenuAccept::ShowSettled,
                        group: None,
                    }]
                };
                let file_group = named.then_some("composer.group_files");
                let files = filter_entries(entries, &trigger.query, FILE_MENU_ROW_CAP)
                    .into_iter()
                    .map(|e| MenuRow {
                        primary: e.basename.clone(),
                        secondary: e.parent.clone(),
                        machine: None,
                        icon: MenuIcon::Mention(path_mention(&e.rel_path, e.is_dir)),
                        accept: MenuAccept::InsertMention {
                            target: path_mention(&e.rel_path, e.is_dir),
                            label: e.basename.clone(),
                        },
                        group: file_group,
                    });
                let rows = threads
                    .into_iter()
                    .chain(agents)
                    .chain(projects)
                    .chain(files)
                    .chain(settled)
                    .collect();
                let loading = self.workspace_loading && self.workspace.is_none();
                (rows, empty, loading)
            }
            TriggerKind::Skill => {
                let composer = self.composer_state(cx);
                let commands = &composer.provider_commands;
                let rows = filter_provider_commands(commands, ProviderCommandKind::Skill, trigger)
                    .into_iter()
                    .map(|c| MenuRow {
                        primary: format!("${}", c.name),
                        secondary: c.description.clone().unwrap_or_default(),
                        machine: None,
                        icon: MenuIcon::Skill,
                        accept: MenuAccept::InsertSkill(c.name.clone()),
                        group: Some("composer.group_skills"),
                    })
                    .collect();
                (rows, String::new(), false)
            }
            TriggerKind::SlashCommand | TriggerKind::SlashModel => {
                let composer = self.composer_state(cx);
                let harness = self
                    .workspace_store
                    .read(cx)
                    .harness_name_for(self.session_id.as_deref(), cx);
                let leading = trigger.range.start == 0;
                let compact_offered = leading && compact_offered(&composer);
                let goal_offered = leading && goal_offered(&composer).is_some();
                let side_questions_offered = leading && side_questions_offered(&composer);
                let mut builtins: Vec<(&str, &str, MenuAccept)> = vec![
                    (
                        "model",
                        "composer.cmd_model_desc",
                        MenuAccept::OpenModelPicker,
                    ),
                    ("later", "composer.cmd_later_desc", MenuAccept::InsertLater),
                ];
                if compact_offered {
                    builtins.push((
                        "compact",
                        "composer.cmd_compact_desc",
                        MenuAccept::InsertCommand("compact".into()),
                    ));
                }
                if goal_offered {
                    builtins.push(("goal", "composer.cmd_goal_desc", MenuAccept::InsertGoal));
                }
                if side_questions_offered {
                    builtins.push((
                        "btw",
                        "composer.cmd_btw_desc",
                        MenuAccept::InsertSideQuestion,
                    ));
                }
                let mut rows: Vec<MenuRow> = builtins
                    .into_iter()
                    .filter(|(name, _, _)| leading && fuzzy_score(&trigger.query, name).is_some())
                    .map(|(name, desc, accept)| MenuRow {
                        primary: format!("/{name}"),
                        secondary: tr_s!(desc, provider = harness),
                        machine: None,
                        icon: MenuIcon::Command,
                        accept,
                        group: Some("composer.group_builtin"),
                    })
                    .collect();
                let commands = &composer.provider_commands;
                rows.extend(
                    filter_provider_commands(commands, ProviderCommandKind::Command, trigger)
                        .into_iter()
                        .filter(|c| !(compact_offered && c.name == "compact"))
                        .filter(|c| !(goal_offered && c.name == "goal"))
                        .filter(|c| !(side_questions_offered && c.name == "btw"))
                        .map(|c| MenuRow {
                            primary: format!("/{}", c.name),
                            secondary: c.description.clone().unwrap_or_default(),
                            machine: None,
                            icon: MenuIcon::Command,
                            accept: MenuAccept::InsertCommand(c.name.clone()),
                            group: Some("composer.group_provider"),
                        }),
                );
                (rows, String::new(), false)
            }
        }
    }

    fn reads_threads(&self, cx: &App) -> bool {
        self.session_id.as_deref().is_some_and(|session_id| {
            self.workspace_store
                .read(cx)
                .session_status_for(Some(session_id), cx)
                .and_then(|status| status.control.as_ref())
                .is_some_and(|control| control.tools_offered)
        })
    }

    pub(crate) fn thread_for_drop<'a>(
        &self,
        thread: &ThreadKey,
        window: &Window,
        cx: &'a App,
    ) -> Option<&'a SessionMeta> {
        if !self.card_bounds.get().contains(&window.mouse_position())
            || !self.interactive(cx)
            || self.recording_take(cx)
            || !self.reads_threads(cx)
        {
            return None;
        }
        let home = self
            .mention_stores(cx)
            .into_iter()
            .find(|store| store.read(cx).host_key() == thread.host)?;
        let meta = home.read(cx).thread_meta(&thread.session_id)?;
        let mentionable = match home == self.workspace_store {
            true => mentionable(meta, self.session_id.as_deref()?),
            false => meta.draft_text.is_none(),
        };
        (tcode_core::thread_sort::in_roster(meta) && mentionable).then_some(meta)
    }

    pub(crate) fn insert_dropped_thread(
        &mut self,
        thread: &ThreadKey,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(home) = self
            .mention_stores(cx)
            .into_iter()
            .find(|store| store.read(cx).host_key() == thread.host)
        else {
            return;
        };
        let target = crate::address::written(
            MentionRef::thread(thread.session_id.clone()),
            &home,
            Some(&self.workspace_store),
            cx,
        );
        let link = tcode_core::mention::link(title, &target);
        self.input.update(cx, |input, cx| {
            let at = match input.hit_test(window.mouse_position()).map(|hit| hit.area) {
                Some(InputHitArea::Text { offset, .. }) => offset,
                _ => input.cursor(),
            };
            crate::widgets::input::commit_marked_text(input, window, cx);
            let lead = match input.value()[..at].chars().next_back() {
                Some(before) if !before.is_whitespace() => " ",
                _ => "",
            };
            input.set_selected_range(at..at, cx);
            input.replace(format!("{lead}{link} "), window, cx);
        });
        self.focus(window, cx);
    }

    fn mention_stores(&self, cx: &App) -> Vec<Entity<WorkspaceStore>> {
        std::iter::once(self.workspace_store.clone())
            .chain(crate::address::peers(&self.workspace_store, cx))
            .collect()
    }

    fn mention_row(
        &self,
        target: MentionRef,
        home: &Entity<WorkspaceStore>,
        (primary, label): (String, String),
        secondary: String,
        group: &'static str,
        cx: &App,
    ) -> MenuRow {
        let elsewhere = (*home != self.workspace_store)
            .then(|| crate::address::machine_of(home, cx))
            .flatten()
            .map(|machine| crate::machines::machine(&machine, cx).name);
        MenuRow {
            primary,
            secondary,
            machine: elsewhere,
            icon: MenuIcon::Mention(crate::address::written(target.clone(), home, None, cx)),
            accept: MenuAccept::InsertMention {
                target: crate::address::written(target, home, Some(&self.workspace_store), cx),
                label,
            },
            group: Some(group),
        }
    }

    fn thread_rows(&self, query: &str, cx: &App) -> (Vec<MenuRow>, Vec<MenuRow>) {
        let Some(session_id) = self.session_id.as_deref() else {
            return Default::default();
        };
        if !self.reads_threads(cx) || query.is_empty() {
            return Default::default();
        }
        let mut scored: Vec<_> = self
            .mention_stores(cx)
            .into_iter()
            .flat_map(|home| {
                let own = home == self.workspace_store;
                home.read(cx)
                    .flat_sessions()
                    .into_iter()
                    .filter(move |meta| match own {
                        true => mentionable(meta, session_id),
                        false => meta.draft_text.is_none(),
                    })
                    .filter_map(|meta| Some((fuzzy_score(query, &meta.title)?, meta)))
                    .map(move |(score, meta)| (score, meta, home.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        scored.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
        let (settled, open): (Vec<_>, Vec<_>) = scored
            .into_iter()
            .map(|(_, meta, home)| (meta, home))
            .partition(|(meta, _)| meta.is_settled());
        let rows = |threads: Vec<(SessionMeta, Entity<WorkspaceStore>)>, cap, group| {
            threads
                .into_iter()
                .take(cap)
                .map(|(meta, home)| {
                    let project = meta
                        .project_id
                        .as_deref()
                        .and_then(|id| home.read(cx).project(id))
                        .map(|project| project.name.clone())
                        .unwrap_or_default();
                    self.mention_row(
                        MentionRef::thread(meta.id),
                        &home,
                        (meta.title.clone(), meta.title),
                        project,
                        group,
                        cx,
                    )
                })
                .collect::<Vec<_>>()
        };
        (
            rows(open, THREAD_MENU_ROW_CAP, "control.reference.group"),
            rows(
                settled,
                crate::store::FOUND_SETTLED as usize,
                "composer.group_settled",
            ),
        )
    }

    fn agent_rows(&self, query: &str, cx: &App) -> Vec<MenuRow> {
        use tcode_core::mention::{AgentCandidate, rank_agents};
        use tcode_core::settings::provider_key;

        if !self.reads_threads(cx) || query.is_empty() {
            return Vec::new();
        }
        let own = self.workspace_store.read(cx);
        if !own.scope().is_full() {
            return Vec::new();
        }
        let collaboration = self
            .composer_state(cx)
            .active_model
            .as_ref()
            .and_then(|model| model.collaboration_id.as_deref())
            .and_then(|id| own.settings_ref().collaboration(id))
            .filter(|collaboration| !collaboration.is_dual());
        let candidates: Vec<(AgentChoice, Entity<WorkspaceStore>)> = match collaboration {
            Some(collaboration) => agent_choices(own, Some(collaboration))
                .into_iter()
                .map(|choice| (choice, self.workspace_store.clone()))
                .collect(),
            None => self
                .mention_stores(cx)
                .into_iter()
                .flat_map(|home| {
                    agent_choices(home.read(cx), None)
                        .into_iter()
                        .map(move |choice| (choice, home.clone()))
                })
                .collect(),
        };
        rank_agents(&candidates, query, |(c, _)| AgentCandidate {
            model_name: c.primary.clone(),
            model_id: c.target.model().map(str::to_owned),
            provider_key: provider_key(c.target.provider()),
            provider_name: c.provider_name.clone(),
            profile_name: c.profile_name.clone(),
            acp_agent_name: c.acp_agent_name.clone(),
            acp_agent_id: match &c.target {
                AgentTarget::Acp { agent_id, .. } => Some(agent_id.clone()),
                AgentTarget::Collaboration(id) => Some(id.clone()),
                _ => None,
            },
            favorite: c.favorite,
            is_default: c.is_default,
        })
        .into_iter()
        .map(|index| {
            let (choice, home) = &candidates[index];
            self.mention_row(
                MentionRef::Agent {
                    target: choice.target.clone(),
                    machine: None,
                },
                home,
                (choice.primary.clone(), choice.label.clone()),
                choice.secondary.clone(),
                "control.agent_reference.group",
                cx,
            )
        })
        .collect()
    }

    fn project_rows(&self, query: &str, cx: &App) -> Vec<MenuRow> {
        if !self.reads_threads(cx) || query.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<_> = self
            .mention_stores(cx)
            .into_iter()
            .flat_map(|home| {
                home.read(cx)
                    .projects()
                    .into_iter()
                    .filter_map(|project| Some((fuzzy_score(query, &project.name)?, project)))
                    .map(move |(score, project)| (score, project, home.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        scored.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
        scored
            .into_iter()
            .take(PROJECT_MENU_ROW_CAP)
            .map(|(_, project, home)| {
                self.mention_row(
                    MentionRef::Project {
                        id: project.id.clone(),
                        machine: None,
                    },
                    &home,
                    (project.name.clone(), project.name),
                    project.root.to_string_lossy().into_owned(),
                    "composer.group_projects",
                    cx,
                )
            })
            .collect()
    }

    pub(in super::super) fn replace_trigger(
        &mut self,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(trigger) = self.active_trigger.clone() else {
            return;
        };
        let replacement = replacement.to_string();
        let text_len = self.trigger_text_len;
        self.input.update(cx, |state, cx| {
            let range = match crate::widgets::input::marked_range(state, window, cx) {
                Some(marked) => {
                    range_around_composition(trigger.range, text_len, marked, state.text().len())
                }
                None => trigger.range,
            };
            crate::widgets::input::commit_marked_text(state, window, cx);
            state.set_selected_range(range, cx);
            state.replace(replacement, window, cx);
        });
    }

    pub(in super::super) fn accept_menu(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (rows, _, _) = self.menu_rows(cx);
        let Some(row) = rows.get(index).cloned() else {
            return;
        };
        match &row.accept {
            MenuAccept::InsertMention { target, label } => {
                let link = format!("{} ", tcode_core::mention::link(label, target));
                self.replace_trigger(&link, window, cx);
            }
            MenuAccept::InsertSkill(name) => self.replace_trigger(&format!("${name} "), window, cx),
            MenuAccept::InsertCommand(name) => {
                self.replace_trigger(&format!("/{name} "), window, cx)
            }
            MenuAccept::InsertLater => self.replace_trigger("/later ", window, cx),
            MenuAccept::InsertGoal => self.replace_trigger("/goal ", window, cx),
            MenuAccept::InsertSideQuestion => self.replace_trigger("/btw ", window, cx),
            MenuAccept::OpenModelPicker => {
                self.replace_trigger("", window, cx);
                self.model_picker_token = self.model_picker_token.wrapping_add(1);
            }
            MenuAccept::ShowSettled => {
                self.menu_settled_shown = true;
                cx.notify();
                return;
            }
        }
        self.active_trigger = None;
        self.menu_dismissed = true;
        cx.notify();
    }

    pub(in super::super) fn trigger_menu(&self, cx: &App) -> Option<TriggerMenu> {
        if !self.menu_visible(cx) {
            return None;
        }
        let (rows, empty_text, loading) = self.menu_rows(cx);
        let highlight = self.menu_highlight.min(rows.len().saturating_sub(1));
        Some(TriggerMenu {
            rows,
            empty_text,
            loading,
            highlight,
            note: self.workspace_note(),
        })
    }

    fn workspace_note(&self) -> Option<String> {
        if self.active_trigger.as_ref()?.kind != TriggerKind::Path {
            return None;
        }
        let Some((_, Ok(listing))) = self.workspace.as_ref() else {
            return None;
        };
        let truncated = listing
            .truncated
            .then(|| ts!("files_truncated", count = listing.entries.len()));
        let unreadable = listing.unreadable.first().map(|reason| {
            ts!(
                "files_unreadable",
                count = listing.unreadable.len(),
                reason = reason
            )
        });
        let note: Vec<String> = truncated.into_iter().chain(unreadable).collect();
        (!note.is_empty()).then(|| note.join("\n"))
    }

    pub(in super::super) fn render_trigger_menu(
        &self,
        menu: &TriggerMenu,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let TriggerMenu {
            rows,
            empty_text,
            loading,
            highlight,
            note,
        } = menu.clone();

        let compact = self.compact;
        let harness = self
            .workspace_store
            .read(cx)
            .harness_name_for(self.session_id.as_deref(), cx);
        let list = if rows.is_empty() {
            let text: gpui::SharedString = if loading {
                t!("searching").into()
            } else {
                empty_text.into()
            };
            let (motion, key) = (self.motion.clone(), self.motion_key("trigger-empty"));
            crate::motion::Sampled::new(move |window, cx| {
                motion.cross_fade(key, text, window, cx, |text, _, cx| {
                    crate::material::empty_row(text.clone(), cx).into_any_element()
                })
            })
            .into_any_element()
        } else {
            let mut last_group: Option<&'static str> = None;
            let headers: Vec<Option<&'static str>> = rows
                .iter()
                .map(|row| {
                    let group = row.group.filter(|group| last_group != Some(*group));
                    if group.is_some() {
                        last_group = group;
                    }
                    group
                })
                .collect();
            let count = rows.len();
            let keys: Rc<[u64]> = rows.iter().map(menu_row_key).collect();
            {
                let mut seen = self.menu_rows_seen.borrow_mut();
                for (key, row) in keys.iter().zip(&rows) {
                    seen.entry(*key).or_insert_with(|| row.clone());
                }
            }
            let leaving = {
                let seen = self.menu_rows_seen.clone();
                let composer = cx.entity();
                move |key: u64, _: &mut Window, cx: &mut App| {
                    let row = seen.borrow().get(&key).cloned()?;
                    Some(composer.update(cx, |_, cx| {
                        render_menu_row(&row, usize::MAX, false, compact, cx).into_any_element()
                    }))
                }
            };
            let rows: Rc<[MenuRow]> = rows.into();
            crate::scroll::VirtualList::measured(
                "composer-trigger-rows",
                count,
                cx.processor(move |_, index: usize, _, cx| {
                    div().when(index + 1 < count, |row| row.pb_0p5()).child(
                        v_flex()
                            .gap_0p5()
                            .when_some(headers[index], |col, group| {
                                col.child(
                                    div()
                                        .px_2()
                                        .pt_1p5()
                                        .pb_0p5()
                                        .text_caption(cx)
                                        .child(fade_text(tr!(group, provider = harness))),
                                )
                            })
                            .child(render_menu_row(
                                &rows[index],
                                index,
                                index == highlight,
                                compact,
                                cx,
                            )),
                    )
                }),
            )
            .reveal(Some(highlight))
            .keyed(keys, crate::motion::KEYSTROKE, leaving)
            .w_full()
            .max_h(px(286.))
            .p_1()
            .into_any_element()
        };

        crate::material::overlay_contour(div(), cx)
            .rounded(crate::material::radius_overlay(cx))
            .id("composer-trigger-menu")
            .role(Role::ListBox)
            .aria_label(t!("trigger_results"))
            .w_full()
            .child(list)
            .when_some(note, |menu, note| {
                menu.child(div().px_3().pb_1p5().text_caption(cx).child(note))
            })
            .into_any_element()
    }
}

fn menu_row_key(row: &MenuRow) -> u64 {
    let target = match &row.accept {
        MenuAccept::InsertMention { target, .. } => Some(target.url()),
        MenuAccept::ShowSettled => return crate::hash_key(&"settled-fold"),
        _ => None,
    };
    crate::hash_key(&(
        &row.primary,
        &row.secondary,
        &row.machine,
        row.group,
        target,
    ))
}

fn render_menu_row(
    row: &MenuRow,
    index: usize,
    is_active: bool,
    compact: bool,
    cx: &mut Context<Composer>,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let icon = match &row.icon {
        MenuIcon::Command => Icon::empty().path("icons/box.svg").text_color(muted),
        MenuIcon::Skill => Icon::empty().path("icons/ruler.svg").text_color(muted),
        MenuIcon::Fold => Icon::new(IconName::ChevronRight).text_color(muted),
        MenuIcon::Mention(target) => crate::mention_chip::icon(target, None, cx),
    };
    let secondary = match &row.machine {
        Some(machine) if row.secondary.is_empty() => machine.clone(),
        Some(machine) => format!("{} · {machine}", row.secondary),
        None => row.secondary.clone(),
    };
    let accessible_label = ts!(
        "trigger_option",
        primary = row.primary.clone(),
        secondary = secondary
    );
    kids!(crate::material::menu_item_frame(
        compact,
        crate::material::ItemFill::highlight(is_active, cx.theme().list_active),
        cx,
    )
    .id(("menu-row", index))
    .dbg(format!("menu-row-{index}"))
    .role(Role::ListBoxOption)
    .aria_label(accessible_label)
    .aria_selected(is_active)
    .when(is_active, |row| row.aria_active_descendant())
    .flex_none()
    .w_full()
    .items_center()
    .text_body(compact, cx)
    .cursor_pointer(), icon, div()
                .dbg(format!("menu-row-{index}-title"))
                .clip_min()
                .when(row.icon == MenuIcon::Fold, |title| title.text_color(muted))
                .child(fade_text(row.primary.clone())), if !row.secondary.is_empty() => div()
                .when(row.machine.is_none(), |secondary| secondary.grow_clip())
                .when(row.machine.is_some(), |secondary| secondary.clip_min())
                .text_color(muted)
                .child(fade_text(row.secondary.clone())), if let Some(machine) = row.machine.clone() => div()
                .flex_none()
                .text_color(muted)
                .child(if row.secondary.is_empty() { machine } else { format!("· {machine}") }))
    .on_mouse_move(cx.listener(move |this, _, _, cx| {
        if this.menu_highlight != index {
            this.menu_highlight = index;
            cx.notify();
        }
    }))
    .on_click(cx.listener(move |this, _, window, cx| {
        this.accept_menu(index, window, cx);
    }))
}

#[derive(Clone, PartialEq)]
pub(in super::super) struct TriggerMenu {
    rows: Vec<MenuRow>,
    empty_text: String,
    loading: bool,
    highlight: usize,
    note: Option<String>,
}

fn range_around_composition(
    trigger: std::ops::Range<usize>,
    text_len: usize,
    marked: std::ops::Range<usize>,
    composed_len: usize,
) -> std::ops::Range<usize> {
    let moved = |offset: usize| (offset + composed_len).saturating_sub(text_len);
    let ends_before_trigger = marked.end <= moved(trigger.start);
    if ends_before_trigger {
        moved(trigger.start)..moved(trigger.end)
    } else if marked.start <= trigger.end {
        trigger.start..moved(trigger.end).max(marked.end)
    } else {
        trigger
    }
}

fn path_mention(rel_path: &str, is_dir: bool) -> MentionRef {
    let mut path = rel_path.to_owned();
    if is_dir && !path.ends_with('/') {
        path.push('/');
    }
    MentionRef::DecodedPath(path)
}

struct AgentChoice {
    primary: String,
    secondary: String,
    label: String,
    target: AgentTarget,
    provider_name: String,
    profile_name: Option<String>,
    acp_agent_name: Option<String>,
    favorite: bool,
    is_default: bool,
}

fn agent_choices(
    store: &WorkspaceStore,
    collaboration: Option<&tcode_core::collaboration::Collaboration>,
) -> Vec<AgentChoice> {
    use tcode_core::settings::Settings;
    type Candidate = AgentChoice;

    let settings = store.settings_ref();
    let control_agents = &settings.control.agents;
    let mut candidates: Vec<Candidate> = Vec::new();

    let model_candidate = |profile_id: &str,
                           model_id: String,
                           model_name: String,
                           favorite: bool,
                           is_default: bool| {
        let is_builtin = Settings::is_builtin_profile_id(profile_id);
        let custom = (!is_builtin).then(|| profile_id.to_owned());
        let display = store.provider_profile_display_name(profile_id);
        let short = store.provider_profile_short_name(profile_id);
        let label = if is_builtin {
            model_name.clone()
        } else {
            format!("{model_name} · {short}")
        };
        let provider = settings
            .resolved_profile(profile_id)
            .map(|profile| profile.kind)
            .unwrap_or(ProviderKind::ClaudeCode);
        Candidate {
            primary: model_name,
            secondary: display.clone(),
            label,
            target: AgentTarget::Model(tcode_core::collaboration::ModelRef {
                provider,
                profile_id: custom,
                model: model_id,
            }),
            provider_name: provider_label(provider).to_owned(),
            profile_name: Some(display),
            acp_agent_name: None,
            favorite,
            is_default,
        }
    };

    if let Some(collaboration) = collaboration {
        let enabled = store.enabled_profiles();
        for member in &collaboration.members {
            let profile_key = member.model.profile();
            if !enabled.iter().any(|p| p.id == profile_key) {
                continue;
            }
            let Some(access) = control_agents.agent(profile_key) else {
                continue;
            };
            if !access.allows_model(Some(&member.model.model)) {
                continue;
            }
            let resolved = store
                .picker_models_for_profile(profile_key)
                .into_iter()
                .find(|m| m.id == member.model.model);
            let name = resolved
                .as_ref()
                .map_or_else(|| member.model.model.clone(), |m| m.name.clone());
            candidates.push(model_candidate(
                profile_key,
                member.model.model.clone(),
                name,
                resolved.is_some_and(|m| m.favorite),
                false,
            ));
        }
        return candidates;
    }

    let enabled = store.enabled_profiles();
    for kind in ProviderKind::NATIVE {
        for profile in enabled.iter().filter(|p| p.kind == kind) {
            let Some(access) = control_agents.agent(&profile.id) else {
                continue;
            };
            let models = store.picker_models_for_profile(&profile.id);
            let catalog = store.profile_catalog(&profile.id);
            if models.is_empty() {
                if access.allows_model(None) {
                    let display = store.provider_profile_display_name(&profile.id);
                    let is_builtin = Settings::is_builtin_profile_id(&profile.id);
                    candidates.push(Candidate {
                        primary: display.clone(),
                        secondary: provider_label(kind).to_owned(),
                        label: display.clone(),
                        target: AgentTarget::HarnessDefault {
                            provider: kind,
                            profile_id: (!is_builtin).then(|| profile.id.clone()),
                        },
                        provider_name: provider_label(kind).to_owned(),
                        profile_name: Some(display),
                        acp_agent_name: None,
                        favorite: false,
                        is_default: false,
                    });
                }
                continue;
            }
            for model in models {
                if !access.allows_model(Some(&model.id)) {
                    continue;
                }
                let is_default = catalog
                    .iter()
                    .any(|spec| spec.id == model.id && spec.is_default);
                candidates.push(model_candidate(
                    &profile.id,
                    model.id,
                    model.name,
                    model.favorite,
                    is_default,
                ));
            }
        }
    }

    let acp_access = control_agents.agent(Settings::builtin_profile_id(ProviderKind::Acp));
    for agent in store
        .settings_installed_acp_agents()
        .into_iter()
        .filter(|agent| {
            agent.enabled
                && agent.offered_for_new_sessions()
                && acp_access.is_some_and(|a| a.allows_acp_agent(Some(&agent.id)))
        })
    {
        let acp_models = store.picker_models_for_acp(&agent.id);
        if acp_models.is_empty() {
            candidates.push(Candidate {
                primary: agent.name.clone(),
                secondary: provider_label(ProviderKind::Acp).to_owned(),
                label: agent.name.clone(),
                target: AgentTarget::Acp {
                    agent_id: agent.id,
                    model: None,
                },
                provider_name: provider_label(ProviderKind::Acp).to_owned(),
                profile_name: None,
                acp_agent_name: Some(agent.name),
                favorite: false,
                is_default: false,
            });
            continue;
        }
        for model in acp_models {
            candidates.push(Candidate {
                primary: model.name.clone(),
                secondary: agent.name.clone(),
                label: format!("{} · {}", agent.name, model.name),
                target: AgentTarget::Acp {
                    agent_id: agent.id.clone(),
                    model: Some(model.id),
                },
                provider_name: provider_label(ProviderKind::Acp).to_owned(),
                profile_name: None,
                acp_agent_name: Some(agent.name.clone()),
                favorite: model.favorite,
                is_default: false,
            });
        }
    }

    for collaboration in &settings.collaborations {
        let lead = collaboration.lead.profile();
        if control_agents.agent(lead).is_none() {
            continue;
        }
        candidates.push(Candidate {
            primary: collaboration.name.clone(),
            secondary: if collaboration.is_dual() {
                crate::collaboration_settings::summary(store, collaboration)
            } else {
                ts!("collaboration_members", count = collaboration.members.len())
            },
            label: collaboration.name.clone(),
            target: AgentTarget::Collaboration(collaboration.id.clone()),
            provider_name: ts!("collaboration_kind"),
            profile_name: None,
            acp_agent_name: Some(collaboration.name.clone()),
            favorite: collaboration.favorite,
            is_default: false,
        });
    }

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::LiveHost;
    use gpui::{TestAppContext, VisualTestContext, size};

    fn composer_window(
        cwd: std::path::PathBuf,
        cx: &mut TestAppContext,
    ) -> (Entity<Composer>, LiveHost, &mut VisualTestContext) {
        let mut live = LiveHost::new(cx, "trigger-menu-test", |store, _| {
            let entry = |name: &str, kind, inline| agent::ProviderCommand {
                name: name.into(),
                description: None,
                kind,
                inline,
            };
            store
                .save_commands(
                    &tcode_services::store::CommandsCacheKey::Native {
                        provider: ProviderKind::ClaudeCode,
                        home: None,
                    },
                    &[
                        entry("review", ProviderCommandKind::Command, true),
                        entry("setup", ProviderCommandKind::Command, false),
                        entry("review", ProviderCommandKind::Skill, true),
                        entry("start", ProviderCommandKind::Skill, false),
                    ],
                )
                .unwrap();
        });
        let session_id = live.start_draft(cx, "trigger-menu", cwd);
        let store = live.store.clone();
        store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
        live.wait_until(cx, "selected conversation", |cx| {
            store.read_with(cx, |store, cx| {
                store.baseline_ready()
                    && !store.chat_loading_for(store.sole_thread().as_deref(), cx)
            })
        });
        let (composer, cx) =
            cx.add_window_view(|window, cx| Composer::new(store, Some(session_id), window, cx));
        cx.simulate_resize(size(px(800.), px(600.)));
        composer.update_in(cx, |composer, window, cx| {
            window.focus(&composer.input.read(cx).focus_handle(cx), cx);
        });
        (composer, live, cx)
    }

    #[gpui::test]
    fn unmatched_command_and_skill_tokens_open_no_menu(cx: &mut TestAppContext) {
        let (_composer, _host, cx) = composer_window(std::env::temp_dir(), cx);
        for (text, visible) in [
            ("/mod", true),
            ("/nosuchcommand", false),
            ("$HOME", false),
            ("/Users/me/notes.md", false),
            ("/setup", true),
            ("$start", true),
            ("请 /setup", false),
            ("请 $start", false),
            ("请 /model", false),
            ("请 /comp", false),
            ("请 /later", false),
            ("请 /Users/me", false),
            ("https://review", false),
            ("请 /rev", true),
            ("请 $rev", true),
        ] {
            cx.simulate_keystrokes("secondary-a backspace");
            cx.simulate_input(text);
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(cx.debug_bounds("menu-row-0").is_some(), visible, "{text:?}");
        }
    }

    #[gpui::test]
    fn picking_an_inline_command_replaces_only_the_trigger(cx: &mut TestAppContext) {
        let (composer, _host, cx) = composer_window(std::env::temp_dir(), cx);
        cx.simulate_input("请检查\n内容");
        cx.simulate_keystrokes("left left");
        cx.simulate_input("/");
        crate::test_frames::draw_settled(cx);
        crate::test_frames::click(cx, "menu-row-0");
        composer.read_with(cx, |composer, cx| {
            assert_eq!(composer.input.read(cx).value(), "请检查\n/review 内容");
        });
    }

    #[gpui::test]
    fn picking_compact_inserts_the_command_without_running_it(cx: &mut TestAppContext) {
        let (composer, _host, cx) = composer_window(std::env::temp_dir(), cx);
        cx.simulate_input("/comp");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| {
            window.dispatch_action(
                Box::new(gpui_base::input::Enter {
                    secondary: false,
                    shift: false,
                }),
                cx,
            )
        });
        composer.read_with(cx, |composer, cx| {
            assert_eq!(composer.input.read(cx).value(), "/compact ");
        });
    }

    #[gpui::test]
    fn arrow_keys_move_the_highlighted_mention(cx: &mut TestAppContext) {
        let cwd = crate::store::tests::scratch_root("trigger-menu-files");
        std::fs::create_dir_all(&cwd).unwrap();
        for index in 0..3 {
            std::fs::write(cwd.join(format!("file-{index:02}.rs")), "").unwrap();
        }
        let (composer, mut host, cx) = composer_window(cwd.clone(), cx);
        cx.simulate_input("@file");
        host.driver
            .settle_until(cx, "the files of the thread's directory", |cx| {
                cx.debug_bounds("menu-row-2").is_some()
            });
        cx.simulate_keystrokes("down down up");
        cx.update(|window, cx| {
            window.dispatch_action(
                Box::new(gpui_base::input::Enter {
                    secondary: false,
                    shift: false,
                }),
                cx,
            )
        });
        let draft = composer.read_with(cx, |composer, cx| composer.input.read(cx).value());
        assert!(draft.contains("file-01.rs"), "{draft}");
        let _ = std::fs::remove_dir_all(cwd);
    }

    #[gpui::test]
    fn a_pick_replaces_the_whole_trigger_wherever_a_word_is_being_composed(
        cx: &mut TestAppContext,
    ) {
        let (composer, _host, cx) = composer_window(std::env::temp_dir(), cx);
        for (caret_back, composed, draft) in [
            ("", "act", "/compact "),
            ("left left", "yi", "/compact "),
            ("left left left left left", "你", "你/compact "),
        ] {
            cx.simulate_keystrokes("secondary-a backspace");
            cx.simulate_input("/comp");
            cx.simulate_keystrokes(caret_back);
            cx.update(|window, cx| {
                let input = composer.read(cx).input.clone();
                input.update(cx, |state, cx| {
                    gpui::EntityInputHandler::replace_and_mark_text_in_range(
                        state, None, composed, None, window, cx,
                    );
                });
            });
            crate::test_frames::draw_settled(cx);
            crate::test_frames::click(cx, "menu-row-0");
            composer.read_with(cx, |composer, cx| {
                assert_eq!(composer.input.read(cx).value(), draft, "{caret_back:?}");
            });
        }
    }
}
