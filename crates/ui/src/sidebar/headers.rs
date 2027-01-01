use super::*;

crate::tr_scope!("sidebar.");
impl SessionsSidebar {
    pub(super) fn render_app_row(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget {
        let traffic_lights = crate::window_caption::traffic_light_inset(window, cx);
        window_drag_area(
            "sidebar-app-row-drag",
            bar("sidebar-app-row", Bar::Strip, false, cx)
                .when(traffic_lights > 0., |strip| strip.pad_left(traffic_lights)),
            window,
            cx,
        )
        .child(crate::material::brand_wordmark(cx))
        .spacer()
    }

    pub(super) fn render_search_row(&self, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let shortcut = crate::widgets::kbd::Kbd::new(fuju::KeyInput {
            modifiers: cx.primary_modifier(),
            key: "k".into(),
            ..Default::default()
        });
        block().fixed().pad_x(8.0).pad_bottom(4.0).child(
            self.search_field("sidebar-search", t!("search").into(), false, cx)
                .child(block().fixed().child(shortcut)),
        )
    }

    pub(super) fn search_field(
        &self,
        id: &'static str,
        label: SmolStr,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let theme = cx.theme();
        let (fill, hover, placeholder) = (theme.muted, theme.list_hover, theme.muted_foreground);
        let gap = theme.tokens.spacing.sm;
        let radius = crate::material::radius_input(cx);
        kids!(
            crate::material::accessible_clickable(hstack(), id, Role::Button, label.clone(), cx)
                .dbg(id)
                .height(crate::material::input_height(compact))
                .pad_x(crate::material::selectable_row_inset(compact))
                .gap(gap)
                .items_center()
                .round(radius)
                .background(fill)
                .text_body(compact, cx)
                .ink(placeholder)
                .pointer()
                .when(compact, |field| field.active(|s| s.opacity(0.8)))
                .child(crate::motion::hover_layer(
                    None,
                    hover.opacity(0.),
                    hover,
                    radius,
                    crate::material::HOVER.into(),
                ))
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.window_state
                        .update(cx, |state, cx| state.open_palette(cx));
                })),
            Icon::new(IconName::Search).fixed(),
            fade_flex(label)
        )
    }

    pub(super) fn render_layout_toggle(
        &self,
        layout: SidebarLayout,
        cx: &mut ModelCx<Self>,
    ) -> Button {
        let tooltip = match layout {
            SidebarLayout::Flat => t!("layout_grouped"),
            SidebarLayout::Grouped => t!("layout_flat"),
        };
        crate::material::toolbar_icon_button(
            "toggle-sidebar-layout",
            IconName::LayoutDashboard,
            tooltip.clone(),
            self.compact(cx),
        )
        .aria_label(tooltip)
        .on_activate(move |_, _, cx| {
            let next = match layout {
                SidebarLayout::Flat => SidebarLayout::Grouped,
                SidebarLayout::Grouped => SidebarLayout::Flat,
            };
            DevicePreferences::set_sidebar_layout(next, cx);
        })
    }

    pub(super) fn add_project_button(&self, cx: &mut ModelCx<Self>) -> Button {
        Button::new("add-project")
            .ghost_xs()
            .compact()
            .icon(Icon::empty().path("icons/folder-plus.svg").muted_fg(cx))
            .tooltip(t!("add_project"))
    }

    pub(super) fn render_projects_header(&self, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let sole = self
            .sole_host()
            .map(|host| (host.key.clone(), host.store.clone()));
        bar("sidebar-projects-header", Bar::Section, false, cx)
            .items_center()
            .justify_end()
            .children(
                self.scope_dropdown(cx)
                    .map(|scopes| block().grow().min_width(0.0).child(scopes)),
            )
            .child(
                kids!(
                    hstack().gap_xxs(cx),
                    ..sole.as_ref().map(|(_, store)| {
                        let sort_label =
                            crate::settings::project_sort_label(store.read(cx).project_sort());
                        let sort = store.clone();
                        Button::new("sort-projects")
                            .ghost_xs()
                            .compact()
                            .icon(IconName::SortAscending)
                            .tooltip(t!("sort", mode = sort_label))
                            .on_activate(move |_, _, cx| {
                                sort.update(cx, |store, cx| {
                                    store.cycle_project_sort(cx);
                                });
                            })
                    }),
                    self.render_layout_toggle(SidebarLayout::Grouped, cx)
                )
                .when_some(
                    sole.filter(|(_, store)| store.read(cx).may_operate()),
                    |row, (host, quick_chat)| {
                        kids!(
                            row,
                            Button::new("quick-chat-grouped")
                                .ghost_xs()
                                .compact()
                                .icon(IconName::Plus)
                                .tooltip(t!("quick_chat"))
                                .on_activate(move |_, _, cx| {
                                    quick_chat.update(cx, |store, cx| store.start_scratch_draft(cx))
                                }),
                            self.add_project_button(cx).on_activate(cx.handler(
                                move |this, _, window, cx| this.add_project(&host, window, cx),
                            ))
                        )
                    },
                ),
            )
    }

    fn start_flat_thread(&self, cx: &mut ModelCx<Self>) {
        let target = match self.project_scope() {
            Some(filter) => crate::store::DraftTarget {
                host: filter.host.clone(),
                project_id: Some(filter.project_id.clone()),
            },
            None if let Some(host) = self.sole_host()
                && let Some(project) = host.store.read(cx).sole_project() =>
            {
                crate::store::DraftTarget {
                    host: host.key.clone(),
                    project_id: Some(project.id.clone()),
                }
            }
            None => {
                let hosts = self.shown_hosts();
                let stores = hosts.iter().map(|host| host.store.read(cx));
                let Some(target) = crate::store::DraftTarget::most_recent(stores) else {
                    return;
                };
                target
            }
        };
        if let Some(store) = self.store_of(&target.host) {
            store.update(cx, |store, cx| store.start_draft_in(target.project_id, cx));
        }
    }

    pub(super) fn render_flat_header(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget {
        let sectioned = self.sectioned();
        let active_filter = self.project_scope().cloned();
        let filter_icon_color = crate::motion::step(
            "sidebar-filter-icon",
            if active_filter.is_some() {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            },
            window,
            cx,
        );
        let hosts: Vec<_> = self
            .shown_hosts()
            .into_iter()
            .map(|host| host.store.read(cx))
            .filter(|store| !sectioned || link_up(store))
            .collect();
        let filter_hosts: Vec<_> = hosts
            .iter()
            .map(|store| (store.host_key(), store.host_title(), store.projects()))
            .collect();
        let filter_for_menu = active_filter.clone();
        let filter_button = Button::new("filter-sidebar-project")
            .ghost_xs()
            .compact()
            .icon(Icon::new(IconName::Folder).ink(filter_icon_color))
            .tooltip(t!("filter_project"))
            .dropdown_menu(move |menu, _window, _cx| {
                let mut menu = menu.menu_with_check(
                    ts!("all_projects"),
                    filter_for_menu.is_none(),
                    FilterProject(None),
                );
                for (host, title, projects) in &filter_hosts {
                    menu = host_section(menu, sectioned, title);
                    for project in projects {
                        let key = ProjectKey {
                            host: host.clone(),
                            project_id: project.id.clone(),
                        };
                        menu = menu.menu_with_check(
                            project.name.clone(),
                            filter_for_menu.as_ref() == Some(&key),
                            FilterProject(Some(key)),
                        );
                    }
                }
                menu
            });

        let new_thread = hosts
            .iter()
            .any(|store| {
                store.can_start_thread(sectioned)
                    && active_filter.as_ref().is_none_or(|filter| {
                        filter.host == store.host_key()
                            && store.project(&filter.project_id).is_some()
                    })
            })
            .then(|| {
                let tooltip = active_filter
                    .as_ref()
                    .filter(|_| sectioned)
                    .and_then(|filter| self.store_of(&filter.host))
                    .map_or_else(
                        || t!("create_thread"),
                        |store| t!("create_thread_on", host = store.read(cx).host_title()),
                    );
                Button::new_dbg("new-flat-thread")
                    .ghost_xs()
                    .compact()
                    .icon(IconName::Plus)
                    .tooltip(tooltip)
                    .on_activate(cx.handler(|this, _, _, cx| this.start_flat_thread(cx)))
            });

        let full: Vec<_> = hosts
            .iter()
            .filter(|store| store.may_operate())
            .map(|store| (store.host_key(), store.host_title()))
            .collect();
        let add_project = match full.as_slice() {
            [] => None,
            [(host, _)] if !sectioned => {
                let host = host.clone();
                Some(
                    self.add_project_button(cx)
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            this.add_project(&host, window, cx)
                        }))
                        .widget(),
                )
            }
            _ => Some(
                self.add_project_button(cx)
                    .dropdown_menu(move |menu, _window, _cx| {
                        full.iter().fold(menu, |menu, (host, title)| {
                            menu.menu(title.clone(), AddProject(host.clone()))
                        })
                    })
                    .widget(),
            ),
        };

        bar("sidebar-flat-header", Bar::Section, false, cx)
            .items_center()
            .justify_end()
            .children(
                self.scope_dropdown(cx)
                    .map(|scopes| block().grow().min_width(0.0).child(scopes)),
            )
            .child(kids!(
                hstack().gap_xxs(cx),
                filter_button,
                self.render_layout_toggle(SidebarLayout::Flat, cx),
                ..new_thread,
                ..add_project
            ))
    }

    pub(super) fn render_group_header(
        &self,
        host: &HostKey,
        group: &ProjectGroup,
        flags: &HashMap<String, ThreadFlags>,
        collapsed: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let Some(store) = self.store_of(host) else {
            return crate::empty();
        };
        let project = ProjectKey {
            host: host.clone(),
            project_id: group.project.id.clone(),
        };
        let name_id = self.name(host, &project.project_id).into_owned();
        let has_unread = group.sessions.iter().any(|meta| {
            meta.parent_session_id.is_none()
                && flags.get(&meta.id).is_some_and(|flags| flags.unread)
        });
        let group_key = format!("group-{name_id}");

        let share = self.share_target(host, Some(&project.project_id), cx);
        let header_toggle = project.clone();
        let plus_cwd = group.project.root.clone();
        let plus_project_id = project.project_id.clone();
        let menu_project = project.clone();
        let view_only = store.read(cx).view_only();
        let quick_chat = group.project.quick_chat;
        let name = crate::project_icon::group_label(&group.project);
        let header_label = if quick_chat {
            name.clone()
        } else {
            ts!("project", name = name.clone())
        };
        let new_thread_label: SmolStr = t_if!(quick_chat, "quick_chat", "create_thread").into();
        let plus_id = crate::scene::ViewKey::from(ss!("new-thread-{name_id}"));
        let (plus_focus, plus_focused) =
            crate::motion::focus_ring::focus_reveal(&plus_id, true, window, cx);
        let hover = self
            .hover_progress(&group_key, window, cx)
            .max(plus_focused);
        let unread_dot =
            crate::motion::shown_if(ss!("project-unread-{name_id}"), has_unread, window, cx).map(
                |shown| {
                    shown.fade(
                        block()
                            .opacity(1. - hover)
                            .child(block().size(6.).pill().background(cx.theme().primary)),
                    )
                },
            );
        let header = kids!(
            selectable_row(
                crate::material::accessible_clickable(
                    hstack(),
                    ss!("project-header-{name_id}"),
                    Role::Button,
                    header_label,
                    cx,
                ),
                false,
                false,
                cx,
            )
            .aria_expanded(!collapsed)
            .dbg(if quick_chat {
                "quick-chats-header".into()
            } else {
                format!("project-header-{name_id}")
            })
            .text_body(false, cx)
            .pointer()
            .on_activate(cx.handler(move |this, _, _, cx| {
                this.toggle_project(&header_toggle, cx);
            })),
            collapse_chevron(
                self.fold_progress(&fold_key(Fold::Project, &name_id), !collapsed),
                cx,
            ),
            crate::project_icon::artwork(store.read(cx).image_host(), &group.project, 16.,),
            sidebar_label(name)
                .font_medium()
                .ink(cx.theme().sidebar_foreground),
            ..self.shared_badge(&project, window, cx),
            ..unread_dot
        )
        .when(!view_only, |header| {
            let store = store.clone();
            header.child(
                Button::new(plus_id)
                    .dbg(format!("new-thread-{name_id}"))
                    .focus_target(&plus_focus)
                    .ghost_xs()
                    .icon(crate::muted_icon(IconName::Plus, cx))
                    .aria_tooltip(new_thread_label)
                    .opacity(hover)
                    .on_activate(move |_, _, cx| {
                        cx.stop_propagation();
                        let cwd = plus_cwd.clone();
                        let project_id = plus_project_id.clone();
                        store.update(cx, |store, cx| {
                            if quick_chat {
                                store.start_scratch_draft(cx);
                            } else {
                                store.start_draft(project_id, cwd, cx);
                            }
                        });
                    }),
            )
        });
        let header = self.track_hover(header, &group_key);
        if quick_chat {
            return header.widget();
        }
        let moving = store.read(cx).project_move(&project.project_id).cloned();
        let move_line =
            moving.map(|status| self.render_project_move(&store, &project, &name_id, &status, cx));
        let header = header
            .context_menu(move |menu, _window, cx| {
                match ProjectMenu::of(&store, menu_project.clone(), share.clone(), cx) {
                    Some(project) => project.build(menu, cx),
                    None => menu,
                }
            })
            .touch(false)
            .reveals(&self.hover, group_key)
            .widget();
        match move_line {
            Some(line) => kids!(vstack().fill_width(), header, line).widget(),
            None => header,
        }
    }

    pub(super) fn render_project_move(
        &self,
        store: &Model<WorkspaceStore>,
        project: &ProjectKey,
        name_id: &str,
        status: &tcode_protocol::ProjectMoveStatus,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let machine =
            crate::machines::machine_in_groups(std::slice::from_ref(store), &status.machine, cx)
                .name;
        let line = crate::move_project_dialog::status_line(
            status,
            &machine,
            crate::move_project_dialog::LineForm::Row,
        );
        let open = project.clone();
        kids!(
            vstack()
                .id_dbg(ss!("project-move-{name_id}"))
                .role(Role::Button)
                .aria_label(line.clone())
                .fill_width()
                .pad_left(THREAD_INDENT)
                .pad_right(8.0)
                .pad_bottom(4.0)
                .gap(4.0)
                .pointer()
                .on_activate(cx.handler(move |this, _, window, cx| {
                    if let Some(store) = this.store_of(&open.host) {
                        crate::move_project_dialog::open_progress(
                            store,
                            open.project_id.clone(),
                            window,
                            cx,
                        );
                    }
                })),
            crate::typography::secondary(fade_text(line), false, cx),
            crate::move_project_dialog::status_bar(ss!("project-move-bar-{name_id}"), status, cx,)
                .xsmall()
        )
        .widget()
    }

    pub(super) fn render_host_caption(
        &self,
        host: &HostKey,
        collapsed: bool,
        first: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let Some(store) = self.store_of(host) else {
            return crate::empty();
        };
        let title = match host {
            HostKey::Local => crate::machines::own_name(&store, cx)
                .map(|name| ss!("{name} · {}", tr!("hosts.this_computer"))),
            HostKey::Remote(_) => None,
        }
        .unwrap_or_else(|| crate::machines::host_title(&store, cx));
        let store = store.read(cx);
        let view_only = store.view_only();
        let menu = HostMenu {
            host: host.clone(),
            projects: store.may_operate().then(|| {
                store
                    .projects()
                    .into_iter()
                    .map(|project| {
                        let key = ProjectKey {
                            host: host.clone(),
                            project_id: project.id,
                        };
                        (key, project.name)
                    })
                    .collect()
            }),
            sort: crate::settings::project_sort_label(store.project_sort()),
        };
        let compact = self.compact(cx);
        let id = host.name();
        let group = format!("host-{id}");
        let menu_id = crate::scene::ViewKey::from(ss!("host-menu-{id}"));
        let (menu_focus, menu_focused) =
            crate::motion::focus_ring::focus_reveal(&menu_id, true, window, cx);
        let reveal = if compact {
            1.
        } else {
            self.hover_progress(&group, window, cx).max(menu_focused)
        };
        let menu = Button::new(menu_id)
            .focus_target(&menu_focus)
            .ghost_xs()
            .icon(crate::muted_icon(IconName::Ellipsis, cx))
            .aria_label(tr!("hosts.actions", name = title.clone()))
            .opacity(reveal)
            .dropdown_menu(move |popup, _, _| menu.build(popup))
            .touch(compact);
        let mark_id = ss!("host-view-only-{id}");
        let mark = crate::motion::shown_if(mark_id.clone(), view_only, window, cx)
            .map(|shown| shown.fade(view_only_mark(mark_id, compact, cx)));
        let open = self.fold_progress(&fold_key(Fold::Host, id), !collapsed);
        let toggle = host.clone();
        let spacing = &cx.theme().tokens.spacing;
        let (above, inset) = if compact {
            (spacing.md, COMPACT_PAGE_INSET)
        } else {
            (spacing.xs, spacing.sm)
        };
        let above = if first { 0. } else { above };
        let caption = kids!(
            crate::material::accessible_clickable(
                hstack(),
                ss!("host-caption-{id}"),
                Role::Button,
                t!("host", name = title.clone()),
                cx,
            )
            .dbg(format!("host-caption-{id}"))
            .fill_width()
            .items_center()
            .gap(spacing.xs)
            .pad_x(inset)
            .text_caption(cx)
            .aria_expanded(!collapsed)
            .pointer()
            .on_activate(cx.handler(move |this, _, _, cx| this.toggle_host(&toggle, cx))),
            block().min_width(0.0).clip().child(fade_text(title)),
            collapse_chevron(open, cx)
                .xsmall()
                .opacity(reveal.max(1. - open)),
            ..mark,
            block().grow(),
            block()
                .fixed()
                .on_press(crate::scene::PointerButton::Primary, |_, _, cx| cx
                    .stop_propagation())
                .child(menu)
        );
        block()
            .fill_width()
            .pad_top(above)
            .child(self.track_hover(caption, &group))
            .widget()
    }

    pub(super) fn render_grouped_row(
        &self,
        index: usize,
        row: &GroupedListRow,
        lists: &[HostLists],
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let item = vstack().fill_width().pad_x(8.0).when(
            index > 0 && matches!(row, GroupedListRow::Project { .. }),
            |item| item.pad_top(2.),
        );
        let project = |host: &usize, group: &usize| {
            let of = &lists[*host];
            (of, &of.groups[*group].project)
        };
        match row {
            GroupedListRow::Host { host, collapsed } => item
                .child(self.render_host_caption(
                    &lists[*host].host,
                    *collapsed,
                    index == 0,
                    window,
                    cx,
                ))
                .widget(),
            GroupedListRow::Project {
                host,
                group,
                collapsed,
            } => {
                let of = &lists[*host];
                item.child(self.render_group_header(
                    &of.host,
                    &of.groups[*group],
                    &of.flags,
                    *collapsed,
                    window,
                    cx,
                ))
                .widget()
            }
            GroupedListRow::Thread(row) => {
                let Some(of) = lists.iter().find(|of| of.host == row.host) else {
                    return item.widget();
                };
                item.child({
                    let thread = self.render_thread(row, &of.flags, window, cx);
                    drag_ghost::slot(arrange::thread_slot(&row.name), thread, window, cx)
                })
                .widget()
            }
            GroupedListRow::ToggleThreads {
                host,
                group,
                expanded,
                label,
            } => {
                let (of, project) = project(host, group);
                let name = self.name(&of.host, &project.id).into_owned();
                let toggle = ProjectKey {
                    host: of.host.clone(),
                    project_id: project.id.clone(),
                };
                item.child(
                    block()
                        .fill_width()
                        .pad_left(THREAD_INDENT)
                        .pad_y(4.0)
                        .child(
                            Button::new_dbg(ss!("show-more-{name}"))
                                .text()
                                .text_secondary(self.compact(cx), cx)
                                .pad_x(8.0)
                                .pad_y(4.0)
                                .label(label.clone())
                                .aria_expanded(*expanded)
                                .on_activate(cx.handler(move |this, _, _, cx| {
                                    if !this.expanded_groups.remove(&toggle) {
                                        this.expanded_groups.insert(toggle.clone());
                                    }
                                    cx.changed();
                                })),
                        ),
                )
                .widget()
            }
            GroupedListRow::Settled { host, group, count } => {
                let (of, project) = project(host, group);
                let shelf = Shelf::Project(ProjectKey {
                    host: of.host.clone(),
                    project_id: project.id.clone(),
                });
                item.child(self.render_settled_header(&shelf, *count, None, window, cx))
                    .widget()
            }
            GroupedListRow::SettledMore { host, group, count } => {
                let (of, project) = project(host, group);
                let shelf = Shelf::Project(ProjectKey {
                    host: of.host.clone(),
                    project_id: project.id.clone(),
                });
                item.child(self.render_settled_more(&shelf, *count, cx))
                    .widget()
            }
            GroupedListRow::Hint(hint) => item
                .pad_bottom(8.0)
                .child(empty_row(hint.clone(), cx))
                .widget(),
        }
    }

    pub(super) fn thread_row_state(
        &self,
        store: &WorkspaceStore,
        row: &ListedThread,
        flags: &HashMap<String, ThreadFlags>,
        row_key: String,
    ) -> ThreadRowState {
        let meta = &row.meta;
        let thread = row.key();
        let own_flags = flags.get(&meta.id).cloned().unwrap_or_default();
        ThreadRowState {
            renaming: self
                .renaming
                .as_ref()
                .filter(|rename| rename.thread == thread)
                .map(|rename| rename.input.clone()),
            thread,
            name: row.name.clone(),
            row_key,
            waiting_for_approval: own_flags.waiting_for_approval,
            waiting_for_input: own_flags.waiting_for_input,
            settle_blocked: own_flags.settle_blocked,
            background: own_flags.background,
            failed: own_flags.failed && own_flags.wakes.scheduled_at.is_none(),
            cut_off: own_flags.cut_off,
            wakes: own_flags.wakes,
            waiting_agent: own_flags.waiting_agent,
            native_asking: own_flags.native_asking,
            auto_settle_enabled: meta.auto_settle_disabled_at.is_none(),
            is_worktree: meta.worktree.is_some(),
            show_unread: own_flags.unread && !own_flags.working,
            menu_can_fork: own_flags.forks,
            title_generating: store.title_generating(&meta.id),
            draft: meta.draft_text.is_some(),
            draft_kept: meta
                .draft_text
                .as_ref()
                .is_some_and(|text| !text.is_empty()),
        }
    }
}

pub(super) fn view_only_mark(id: SmolStr, compact: bool, cx: &ClientUi) -> impl IntoWidget {
    block()
        .fixed()
        .dbg(id.as_str())
        .text_secondary(compact, cx)
        .child(tr!("machines.access.mark"))
}
