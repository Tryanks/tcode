use super::super::*;

crate::tr_scope!("composer.");
impl Composer {
    pub(in super::super) fn menu_visible(&self, cx: &App) -> bool {
        let Some(trigger) = self.active_trigger.as_ref() else {
            return false;
        };
        if self.menu_dismissed {
            return false;
        }
        trigger.kind == TriggerKind::Path || !self.menu_rows(cx).0.is_empty()
    }

    pub(in super::super) fn recompute_trigger(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let state = self.input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let trigger = detect_composer_trigger(&text, cursor);
        let key = trigger
            .as_ref()
            .map(|t| format!("{:?}\u{1}{}", t.kind, t.query));
        if key != self.menu_last_key {
            self.menu_highlight = 0;
            self.menu_dismissed = false;
            self.menu_last_key = key;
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
                let threads = self.thread_rows(&trigger.query, cx);
                let agents = self.agent_rows(&trigger.query, cx);
                let file_group =
                    (!threads.is_empty() || !agents.is_empty()).then_some("composer.group_files");
                let files = filter_entries(entries, &trigger.query, FILE_MENU_ROW_CAP)
                    .into_iter()
                    .map(|e| MenuRow {
                        primary: e.basename.clone(),
                        secondary: e.parent.clone(),
                        icon: if e.is_dir {
                            MenuIcon::Folder
                        } else {
                            MenuIcon::File
                        },
                        accept: MenuAccept::InsertPath(e.rel_path.clone()),
                        group: file_group,
                    });
                let rows = threads.into_iter().chain(agents).chain(files).collect();
                let loading = self.workspace_loading && self.workspace.is_none();
                (rows, empty, loading)
            }
            TriggerKind::Skill => {
                let composer = self.composer_state(cx);
                let commands = &composer.provider_commands;
                let rows =
                    filter_provider_commands(commands, ProviderCommandKind::Skill, &trigger.query)
                        .into_iter()
                        .map(|c| MenuRow {
                            primary: format!("${}", c.name),
                            secondary: c.description.clone().unwrap_or_default(),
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
                let compact_offered = compact_offered(&composer);
                let goal_offered = goal_offered(&composer).is_some();
                let side_questions_offered = side_questions_offered(&composer);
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
                    .filter(|(name, _, _)| fuzzy_score(&trigger.query, name).is_some())
                    .map(|(name, desc, accept)| MenuRow {
                        primary: format!("/{name}"),
                        secondary: tr_s!(desc, provider = harness),
                        icon: MenuIcon::Command,
                        accept,
                        group: Some("composer.group_builtin"),
                    })
                    .collect();
                let commands = &composer.provider_commands;
                rows.extend(
                    filter_provider_commands(
                        commands,
                        ProviderCommandKind::Command,
                        &trigger.query,
                    )
                    .into_iter()
                    .filter(|c| !(compact_offered && c.name == "compact"))
                    .filter(|c| !(goal_offered && c.name == "goal"))
                    .filter(|c| !(side_questions_offered && c.name == "btw"))
                    .map(|c| MenuRow {
                        primary: format!("/{}", c.name),
                        secondary: c.description.clone().unwrap_or_default(),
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

    fn thread_rows(&self, query: &str, cx: &App) -> Vec<MenuRow> {
        let store = self.workspace_store.read(cx);
        let Some(session_id) = self.session_id.as_deref() else {
            return Vec::new();
        };
        if !self.reads_threads(cx) || query.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<_> = store
            .flat_sessions()
            .into_iter()
            .filter(|meta| meta.id != session_id && meta.draft_text.is_none())
            .filter_map(|meta| Some((fuzzy_score(query, &meta.title)?, meta)))
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored
            .into_iter()
            .take(THREAD_MENU_ROW_CAP)
            .map(|(_, meta)| MenuRow {
                secondary: meta
                    .project_id
                    .as_deref()
                    .and_then(|id| store.project(id))
                    .map(|project| project.name.clone())
                    .unwrap_or_default(),
                primary: meta.title,
                icon: MenuIcon::Thread,
                accept: MenuAccept::InsertThread(meta.id),
                group: Some("control.reference.group"),
            })
            .collect()
    }

    fn agent_rows(&self, query: &str, cx: &App) -> Vec<MenuRow> {
        use tcode_core::agent_mention::{
            AgentMentionCandidate, AgentMentionRef, rank_agent_mentions,
        };
        use tcode_core::control::{AgentAccess, ModelGrant};
        use tcode_core::settings::{Settings, provider_key};

        if !self.reads_threads(cx) || query.is_empty() {
            return Vec::new();
        }
        let store = self.workspace_store.read(cx);
        let settings = store.settings_ref();
        let control_agents = &settings.control.agents;

        struct AgentRowCandidate {
            primary: String,
            secondary: String,
            link_label: String,
            target: AgentMentionRef,
            profile_id: Option<String>,
            provider_name: String,
            profile_name: Option<String>,
            acp_agent_name: Option<String>,
            favorite: bool,
            is_default: bool,
        }

        let mut candidates: Vec<AgentRowCandidate> = Vec::new();
        let collaboration = self
            .composer_state(cx)
            .active_model
            .as_ref()
            .and_then(|model| model.collaboration_id.as_deref())
            .and_then(|id| settings.collaboration(id));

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
                let is_builtin = Settings::is_builtin_profile_id(profile_key);
                let custom_profile = (!is_builtin).then(|| profile_key.to_owned());
                let profile_display = store.provider_profile_display_name(profile_key);
                let profile_short = store.provider_profile_short_name(profile_key);
                let resolved = store
                    .picker_models_for_profile(profile_key)
                    .into_iter()
                    .find(|m| m.id == member.model.model);
                let model_name = resolved
                    .as_ref()
                    .map_or_else(|| member.model.model.clone(), |m| m.name.clone());
                let link_label = if custom_profile.is_some() {
                    format!("{model_name} ({profile_short})")
                } else {
                    model_name.clone()
                };
                candidates.push(AgentRowCandidate {
                    primary: model_name,
                    secondary: profile_display.clone(),
                    link_label,
                    target: AgentMentionRef {
                        provider: member.model.provider,
                        profile_id: custom_profile.clone(),
                        acp_agent_id: None,
                        model: Some(member.model.model.clone()),
                    },
                    profile_id: custom_profile,
                    provider_name: provider_label(member.model.provider).to_owned(),
                    profile_name: Some(profile_display),
                    acp_agent_name: None,
                    favorite: resolved.is_some_and(|m| m.favorite),
                    is_default: false,
                });
            }
        } else {
            let enabled = store.enabled_profiles();
            for kind in ProviderKind::NATIVE {
                for profile in enabled.iter().filter(|p| p.kind == kind) {
                    let Some(access) = control_agents.agent(&profile.id) else {
                        continue;
                    };
                    let is_builtin = Settings::is_builtin_profile_id(&profile.id);
                    let custom_profile = (!is_builtin).then(|| profile.id.clone());
                    let profile_display = store.provider_profile_display_name(&profile.id);
                    let profile_short = store.provider_profile_short_name(&profile.id);
                    let models = store.picker_models_for_profile(&profile.id);
                    let catalog = store.profile_catalog(&profile.id);
                    if !models.is_empty() {
                        for model in models {
                            if !access.allows_model(Some(&model.id)) {
                                continue;
                            }
                            let is_default = catalog
                                .iter()
                                .any(|spec| spec.id == model.id && spec.is_default);
                            let link_label = if custom_profile.is_some() {
                                format!("{} ({profile_short})", model.name)
                            } else {
                                model.name.clone()
                            };
                            candidates.push(AgentRowCandidate {
                                primary: model.name,
                                secondary: profile_display.clone(),
                                link_label,
                                target: AgentMentionRef {
                                    provider: kind,
                                    profile_id: custom_profile.clone(),
                                    acp_agent_id: None,
                                    model: Some(model.id),
                                },
                                profile_id: custom_profile.clone(),
                                provider_name: provider_label(kind).to_owned(),
                                profile_name: Some(profile_display.clone()),
                                acp_agent_name: None,
                                favorite: model.favorite,
                                is_default,
                            });
                        }
                    } else if matches!(access, AgentAccess::Every)
                        || matches!(access, AgentAccess::Granted(grant) if grant.models == ModelGrant::Every)
                    {
                        candidates.push(AgentRowCandidate {
                            primary: profile_display.clone(),
                            secondary: provider_label(kind).to_owned(),
                            link_label: profile_display.clone(),
                            target: AgentMentionRef {
                                provider: kind,
                                profile_id: custom_profile.clone(),
                                acp_agent_id: None,
                                model: None,
                            },
                            profile_id: custom_profile,
                            provider_name: provider_label(kind).to_owned(),
                            profile_name: Some(profile_display),
                            acp_agent_name: None,
                            favorite: false,
                            is_default: false,
                        });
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
                    candidates.push(AgentRowCandidate {
                        primary: agent.name.clone(),
                        secondary: "ACP".to_owned(),
                        link_label: agent.name.clone(),
                        target: AgentMentionRef {
                            provider: ProviderKind::Acp,
                            profile_id: None,
                            acp_agent_id: Some(agent.id),
                            model: None,
                        },
                        profile_id: None,
                        provider_name: "ACP".to_owned(),
                        profile_name: None,
                        acp_agent_name: Some(agent.name),
                        favorite: false,
                        is_default: false,
                    });
                } else {
                    for model in acp_models {
                        let link_label = format!("{} · {}", agent.name, model.name);
                        candidates.push(AgentRowCandidate {
                            primary: model.name,
                            secondary: agent.name.clone(),
                            link_label,
                            target: AgentMentionRef {
                                provider: ProviderKind::Acp,
                                profile_id: None,
                                acp_agent_id: Some(agent.id.clone()),
                                model: Some(model.id),
                            },
                            profile_id: None,
                            provider_name: "ACP".to_owned(),
                            profile_name: None,
                            acp_agent_name: Some(agent.name.clone()),
                            favorite: model.favorite,
                            is_default: false,
                        });
                    }
                }
            }
        }

        rank_agent_mentions(&candidates, query, |c| AgentMentionCandidate {
            model_name: c.primary.clone(),
            model_id: c.target.model.clone(),
            provider_key: provider_key(c.target.provider),
            provider_name: c.provider_name.clone(),
            profile_name: c.profile_name.clone(),
            acp_agent_name: c.acp_agent_name.clone(),
            acp_agent_id: c.target.acp_agent_id.clone(),
            favorite: c.favorite,
            is_default: c.is_default,
        })
        .into_iter()
        .map(|index| {
            let candidate = &candidates[index];
            MenuRow {
                primary: candidate.primary.clone(),
                secondary: candidate.secondary.clone(),
                icon: MenuIcon::Agent {
                    provider: candidate.target.provider,
                    profile_id: candidate.profile_id.clone(),
                },
                accept: MenuAccept::InsertAgent {
                    target: candidate.target.clone(),
                    label: candidate.link_label.clone(),
                },
                group: Some("control.agent_reference.group"),
            }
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
        self.input.update(cx, |state, cx| {
            state.set_selected_range(trigger.range.clone(), cx);
            state.replace(replacement.clone(), window, cx);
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
            MenuAccept::InsertPath(path) => {
                let link = format!("{} ", serialize_composer_file_link(path));
                self.replace_trigger(&link, window, cx);
            }
            MenuAccept::InsertThread(id) => {
                let link = format!("{} ", serialize_composer_thread_link(id, &row.primary));
                self.replace_trigger(&link, window, cx);
            }
            MenuAccept::InsertAgent { target, label } => {
                let link = format!("{} ", serialize_composer_agent_link(target, label));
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
                    Some(composer.update(cx, |this, cx| {
                        render_menu_row(&row, usize::MAX, false, compact, &this.workspace_store, cx)
                            .into_any_element()
                    }))
                }
            };
            let rows: Rc<[MenuRow]> = rows.into();
            crate::scroll::VirtualList::measured(
                "composer-trigger-rows",
                count,
                cx.processor(move |this, index: usize, _, cx| {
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
                                &this.workspace_store,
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
        MenuAccept::InsertAgent { target, .. } => Some(target.to_url()),
        _ => None,
    };
    crate::hash_key(&(&row.primary, &row.secondary, row.group, target))
}

fn render_menu_row(
    row: &MenuRow,
    index: usize,
    is_active: bool,
    compact: bool,
    workspace_store: &Entity<WorkspaceStore>,
    cx: &mut Context<Composer>,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let icon = match &row.icon {
        MenuIcon::File => Icon::empty().path("icons/file.svg").text_color(muted),
        MenuIcon::Folder => Icon::empty()
            .path("icons/folder-closed.svg")
            .text_color(muted),
        MenuIcon::Command => Icon::empty().path("icons/box.svg").text_color(muted),
        MenuIcon::Skill => Icon::empty().path("icons/ruler.svg").text_color(muted),
        MenuIcon::Thread => Icon::new(IconName::MessageSquare).text_color(muted),
        MenuIcon::Agent {
            provider,
            profile_id,
        } => profile_glyph(workspace_store.read(cx), *provider, profile_id.as_deref()),
    };
    let accessible_label = ts!(
        "trigger_option",
        primary = row.primary.clone(),
        secondary = row.secondary.clone()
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
    .cursor_pointer(), icon, div().flex_none().child(fade_text(row.primary.clone())), if !row.secondary.is_empty() => div()
                .grow_clip()
                .text_color(muted)
                .child(fade_text(row.secondary.clone())))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::LiveHost;
    use gpui::{TestAppContext, VisualTestContext, size};

    fn composer_window(
        cwd: std::path::PathBuf,
        cx: &mut TestAppContext,
    ) -> (Entity<Composer>, LiveHost, &mut VisualTestContext) {
        let mut live = LiveHost::new(cx, "trigger-menu-test", |_, _| {});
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
        ] {
            cx.simulate_keystrokes("secondary-a backspace");
            cx.simulate_input(text);
            cx.update(|window, cx| _ = window.draw(cx));
            assert_eq!(cx.debug_bounds("menu-row-0").is_some(), visible, "{text:?}");
        }
    }

    #[gpui::test]
    fn picking_compact_inserts_the_command_without_running_it(cx: &mut TestAppContext) {
        let (composer, _host, cx) = composer_window(std::env::temp_dir(), cx);
        cx.simulate_input("/comp");
        cx.update(|window, cx| _ = window.draw(cx));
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
}
