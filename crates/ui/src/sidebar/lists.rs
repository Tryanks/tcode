use super::*;

struct LinkNotice {
    line: SmolStr,
    refused: bool,
}

impl SessionsSidebar {
    pub(super) fn want_settled(&mut self, cx: &mut ModelCx<Self>) {
        if self.expanded_settled.is_empty() {
            return;
        }
        let lists = self.thread_lists(cx);
        let filter = self.project_scope().cloned();
        for shelf in &self.expanded_settled {
            let rows = self.settled_limits.get(shelf).copied().unwrap_or(10);
            for lists in lists.iter().filter(|lists| !lists.down) {
                let project = match shelf {
                    Shelf::Recent => match host_scope(filter.as_ref(), &lists.host) {
                        Some(project) => project,
                        None => continue,
                    },
                    Shelf::Project(project) if project.host == lists.host => {
                        Some(project.project_id.as_str())
                    }
                    Shelf::Project(_) => continue,
                };
                let scope = settled_scope(project, &lists.hidden);
                if let Some(store) = self.store_of(&lists.host) {
                    store.update(cx, |store, cx| store.want_settled(&scope, rows, cx));
                }
            }
        }
    }

    pub(super) fn thread_lists(&mut self, cx: &ClientUi) -> ThreadLists {
        let lists = self.host_lists(cx);
        self.shown_hosts()
            .into_iter()
            .filter_map(|host| lists.iter().find(|lists| lists.host == host.key).cloned())
            .collect()
    }

    pub(super) fn host_lists(&mut self, cx: &ClientUi) -> ThreadLists {
        let cached = self.host_lists.take().unwrap_or_default();
        let hides_down = self.hides_down();
        let down = |host: &SidebarHost| hides_down && !link_up(host.store.read(cx));
        let hidden = |host: &SidebarHost| {
            host.spaces_observer
                .watched()
                .map(|spaces| spaces.read(cx).hidden_from_threads())
                .unwrap_or_default()
        };
        let current = |host: &SidebarHost, lists: &HostLists| {
            lists.host == host.key
                && lists.revision == host.store.read(cx).thread_list_revision()
                && lists.down == down(host)
                && *lists.hidden == hidden(host)
        };
        if cached.len() == self.hosts.len()
            && self
                .hosts
                .iter()
                .zip(cached.iter())
                .all(|(host, lists)| current(host, lists))
        {
            self.host_lists = Some(cached.clone());
            return cached;
        }
        self.compact_model_dirty = true;
        let lists: ThreadLists = self
            .hosts
            .iter()
            .map(|host| {
                let kept = cached.iter().find(|lists| current(host, lists));
                kept.cloned().unwrap_or_else(|| {
                    let store = host.store.read(cx);
                    let revision = store.thread_list_revision();
                    if down(host) {
                        return HostLists {
                            host: host.key.clone(),
                            revision,
                            down: true,
                            groups: Rc::default(),
                            flat: Rc::default(),
                            settled: Rc::default(),
                            flags: Rc::default(),
                            hidden: Rc::default(),
                        };
                    }
                    HostLists {
                        host: host.key.clone(),
                        revision,
                        down: false,
                        groups: Rc::new(store.grouped_sessions()),
                        flat: Rc::new(store.flat_sessions()),
                        settled: Rc::new(store.settled_held()),
                        flags: Rc::new(session_flags(store.sidebar_sessions(), store)),
                        hidden: Rc::new(hidden(host)),
                    }
                })
            })
            .collect();
        self.host_lists = Some(lists.clone());
        lists
    }

    pub(super) fn shown_hosts(&self) -> Vec<&SidebarHost> {
        match &self.scope_view {
            None => self.hosts.iter().collect(),
            Some(view) => view
                .visible
                .iter()
                .filter_map(|key| self.hosts.iter().find(|host| host.key == *key))
                .collect(),
        }
    }

    pub(super) fn sectioned(&self) -> bool {
        self.shown_hosts().len() > 1
    }

    fn hides_down(&self) -> bool {
        self.sectioned() || self.machine_selected()
    }

    fn machine_selected(&self) -> bool {
        self.scope_view
            .as_ref()
            .is_some_and(|view| view.machine.is_some())
    }

    pub(super) fn sole_host(&self) -> Option<&SidebarHost> {
        match self.shown_hosts()[..] {
            [host] => Some(host),
            _ => None,
        }
    }

    pub(super) fn project_scope(&self) -> Option<&ProjectKey> {
        self.project_filter.as_ref().filter(|project| {
            self.shown_hosts()
                .iter()
                .any(|host| host.key == project.host)
        })
    }

    pub(super) fn full_scope(&self, cx: &ClientUi) -> bool {
        self.shown_hosts()
            .iter()
            .any(|host| host.store.read(cx).scope().is_full())
    }

    pub(super) fn store_of(&self, host: &HostKey) -> Option<Model<WorkspaceStore>> {
        self.hosts
            .iter()
            .find(|listed| listed.key == *host)
            .map(|listed| listed.store.clone())
    }

    pub(super) fn name<'a>(&self, host: &HostKey, id: &'a str) -> Cow<'a, str> {
        named(self.hosts.len(), host, id)
    }

    pub(super) fn thread_named(&self, name: &str) -> Option<ThreadKey> {
        self.hosts.iter().find_map(|host| {
            let session_id = name.strip_prefix(self.name(&host.key, "").as_ref())?;
            Some(ThreadKey {
                host: host.key.clone(),
                session_id: session_id.to_owned(),
            })
        })
    }

    pub(super) fn shelf_name(&self, shelf: &Shelf) -> String {
        match shelf {
            Shelf::Recent => "recent".into(),
            Shelf::Project(project) => self.name(&project.host, &project.project_id).into_owned(),
        }
    }

    pub(super) fn listed(&self, (host, meta): Listed) -> ListedThread {
        ListedThread {
            host: host.clone(),
            meta: meta.clone(),
            name: self.name(host, &meta.id).into_owned(),
        }
    }

    pub(super) fn selected_on(&self, host: &HostKey) -> Option<&str> {
        self.last_selected
            .as_ref()
            .filter(|selected| selected.host == *host)
            .map(|selected| selected.session_id.as_str())
    }

    pub(super) fn is_selected(&self, host: &HostKey, id: &str) -> bool {
        self.last_selected
            .as_ref()
            .is_some_and(|selected| selected.host == *host && selected.session_id == id)
    }

    pub(super) fn thread_rows<'a>(
        &self,
        lists: &'a [HostLists],
        scope: Option<&ProjectKey>,
        shelf: &Shelf,
    ) -> ThreadRows<'a> {
        let mut settled_count = 0;
        let hosts = lists
            .iter()
            .filter_map(|lists| {
                let project = host_scope(scope, &lists.host)?;
                settled_count += lists.settled.count(&settled_scope(project, &lists.hidden));
                let threads = project_threads(
                    &lists.flat,
                    project,
                    &lists.hidden,
                    &lists.settled,
                    self.selected_on(&lists.host),
                );
                let host = self.arranged(&lists.host, scope, threads);
                Some(tagged_sections(&lists.host, host))
            })
            .collect();
        let ThreadSections {
            pinned,
            active,
            mut settled,
        } = merged(hosts, lists);
        let settled_count = settled_count.max(settled.len());
        self.limit_settled_rows(shelf, &mut settled);
        ThreadRows {
            pinned,
            active,
            settled_hidden_count: settled_count - settled.len(),
            settled,
            settled_count,
        }
    }

    pub(super) fn grouped_rows(
        &self,
        lists: &[HostLists],
        cx: &ClientUi,
    ) -> Vec<(GroupedListRow, f32)> {
        let mut rows = self.grouped_rows_folding(lists, cx);
        rows.retain(|(_, factor)| *factor >= 0.);
        rows
    }

    pub(super) fn grouped_rows_folding(
        &self,
        lists: &[HostLists],
        cx: &ClientUi,
    ) -> Vec<(GroupedListRow, f32)> {
        let mut rows = Vec::new();
        let sectioned = lists.len() > 1;
        for (host, of) in lists.iter().enumerate() {
            let Some(store) = self.store_of(&of.host) else {
                continue;
            };
            let store = store.read(cx);
            let host_collapsed = DevicePreferences::host_collapsed(&of.host, cx);
            let host_key = fold_key(Fold::Host, of.host.name());
            let captioned = sectioned && !of.groups.is_empty();
            if captioned {
                rows.push((
                    GroupedListRow::Host {
                        host,
                        collapsed: host_collapsed,
                    },
                    1.,
                ));
                if !self.fold_shown(&host_key, !host_collapsed) {
                    continue;
                }
            }
            let host_start = rows.len();
            for (group, project) in of.groups.iter().enumerate() {
                let project_id = &project.project.id;
                let name = self.name(&of.host, project_id);
                let key = ProjectKey {
                    host: of.host.clone(),
                    project_id: project_id.clone(),
                };
                let collapsed = store.is_project_collapsed(project_id);
                rows.push((
                    GroupedListRow::Project {
                        host,
                        group,
                        collapsed,
                    },
                    1.,
                ));
                let project_key = fold_key(Fold::Project, &name);
                if !self.fold_shown(&project_key, !collapsed) {
                    continue;
                }
                let start = rows.len();
                let (active, settled, count) =
                    project_group_threads(project, &of.settled, self.selected_on(&of.host));
                let expanded = self.expanded_groups.contains(&key);
                let more_key = fold_key(Fold::More, &name);
                let shown = if self.fold_shown(&more_key, expanded) {
                    active.len()
                } else {
                    THREADS_COLLAPSED_LIMIT
                };
                let more = self.fold_progress(&more_key, expanded);
                let extra = active.len().saturating_sub(THREADS_COLLAPSED_LIMIT);
                rows.extend(active.iter().take(shown).enumerate().map(|(index, meta)| {
                    let factor = match index.checked_sub(THREADS_COLLAPSED_LIMIT) {
                        Some(index) => fold_factor(more, index, extra),
                        None => 1.,
                    };
                    let row = self.listed((&of.host, meta));
                    (GroupedListRow::Thread(Box::new(row)), factor)
                }));
                if let Some(label) = thread_list_toggle_label(active.len(), expanded) {
                    rows.push((
                        GroupedListRow::ToggleThreads {
                            host,
                            group,
                            expanded,
                            label: label.into(),
                        },
                        1.,
                    ));
                }
                let count = count.max(settled.len());
                if count > 0 {
                    rows.push((GroupedListRow::Settled { host, group, count }, 1.));
                    let shelf = Shelf::Project(key);
                    let mut listed: Vec<Listed> = tagged(&of.host, settled).collect();
                    self.limit_settled_rows(&shelf, &mut listed);
                    let hidden = count - listed.len();
                    let more = self.settled_more_count(&shelf, hidden);
                    let (factors, more_factor) =
                        self.shelf_factors(&shelf, &listed, more.is_some());
                    rows.extend(listed.into_iter().zip(factors).map(|(row, factor)| {
                        (GroupedListRow::Thread(Box::new(self.listed(row))), factor)
                    }));
                    if let Some(count) = more {
                        rows.push((
                            GroupedListRow::SettledMore { host, group, count },
                            more_factor,
                        ));
                    }
                }
                let progress = self.fold_progress(&project_key, !collapsed);
                apply_fold_range(&mut rows[start..], |row| &mut row.1, progress);
            }
            if captioned {
                let progress = self.fold_progress(&host_key, !host_collapsed);
                apply_fold_range(&mut rows[host_start..], |row| &mut row.1, progress);
            }
        }
        rows
    }

    pub(super) fn navigation_threads(&mut self, cx: &mut ModelCx<Self>) -> Vec<ThreadKey> {
        if self.compact(cx) {
            return self
                .compact_model(None, cx)
                .rows
                .iter()
                .filter_map(|row| match row {
                    CompactListRow::Thread(row) => Some(row.state.thread.clone()),
                    _ => None,
                })
                .collect();
        }

        let lists = self.thread_lists(cx);
        let mut threads = Vec::new();
        match DevicePreferences::sidebar_layout(cx) {
            SidebarLayout::Flat => {
                let rows = self.thread_rows(&lists, self.project_scope(), &Shelf::Recent);
                threads.extend(
                    rows.pinned
                        .into_iter()
                        .chain(rows.active)
                        .chain(rows.settled)
                        .map(|(host, meta)| ThreadKey {
                            host: host.clone(),
                            session_id: meta.id.clone(),
                        }),
                );
            }
            SidebarLayout::Grouped => {
                threads.extend(
                    self.grouped_rows(&lists, cx)
                        .into_iter()
                        .filter_map(|(row, _)| match row {
                            GroupedListRow::Thread(row) => Some(row.key()),
                            _ => None,
                        }),
                );
            }
        }
        threads
    }

    pub(crate) fn navigate_thread(
        &mut self,
        action: &crate::shortcut::NavigateThread,
        current: Option<&ThreadKey>,
        cx: &mut ModelCx<Self>,
    ) -> bool {
        use crate::shortcut::NavigateThread;

        let threads = self.navigation_threads(cx);
        if threads.is_empty() {
            return false;
        }
        let active = current.and_then(|thread| {
            let store = self.store_of(&thread.host)?;
            Some(ThreadKey {
                host: thread.host.clone(),
                session_id: store.read(cx).roster_row(&thread.session_id),
            })
        });
        let current = threads.iter().position(|id| Some(id) == active.as_ref());
        let index = match action {
            NavigateThread::Index(index) => *index,
            NavigateThread::Next => current.map_or(0, |index| (index + 1) % threads.len()),
            NavigateThread::Previous => current.map_or(threads.len() - 1, |index| {
                (index + threads.len() - 1) % threads.len()
            }),
        };
        if let Some(thread) = threads.get(index)
            && let Some(store) = self.store_of(&thread.host)
        {
            self.compact_model_dirty = true;
            store.update(cx, |store, cx| {
                store.show_thread(thread.session_id.clone(), cx);
            });
            cx.changed();
            return true;
        }
        false
    }

    pub(super) fn compact(&self, cx: &crate::session::ClientUi) -> bool {
        self.window_state.read(cx).compact
    }

    pub(super) fn hover_progress(
        &self,
        group: &str,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        self.hover.reveal(group, window, cx)
    }

    pub(super) fn fold_shown(&self, key: &str, open: bool) -> bool {
        open || self.fold_progress(key, open) > 0.
    }

    pub(super) fn fold_progress(&self, key: &str, open: bool) -> f32 {
        self.folds
            .get(key)
            .copied()
            .unwrap_or(if open { 1. } else { 0. })
    }

    pub(super) fn sample_folds(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let compact = self.compact(cx);
        let layout = DevicePreferences::sidebar_layout(cx);
        let lists = self.thread_lists(cx);
        let mut targets = Vec::new();
        match layout {
            SidebarLayout::Flat => targets.push((
                fold_key(Fold::Shelf, "recent"),
                self.expanded_settled.contains(&Shelf::Recent),
            )),
            SidebarLayout::Grouped => {
                let groups: usize = lists.iter().map(|lists| lists.groups.len()).sum();
                let sectioned = self.sectioned();
                let headers = !compact || groups > 1 || sectioned;
                for lists in lists.iter() {
                    let Some(store) = self.store_of(&lists.host) else {
                        continue;
                    };
                    if sectioned {
                        targets.push((
                            fold_key(Fold::Host, lists.host.name()),
                            !DevicePreferences::host_collapsed(&lists.host, cx),
                        ));
                    }
                    for group in lists.groups.iter() {
                        let id = group.project.id.as_str();
                        let name = self.name(&lists.host, id);
                        let project = ProjectKey {
                            host: lists.host.clone(),
                            project_id: id.to_owned(),
                        };
                        let collapsed = store.read(cx).is_project_collapsed(id)
                            && (headers || group.project.quick_chat);
                        targets.push((fold_key(Fold::Project, &name), !collapsed));
                        targets.push((
                            fold_key(Fold::More, &name),
                            self.expanded_groups.contains(&project),
                        ));
                        targets.push((
                            fold_key(Fold::Shelf, &name),
                            self.expanded_settled.contains(&Shelf::Project(project)),
                        ));
                    }
                }
            }
        }
        let filter = self
            .project_scope()
            .map(|project| self.name(&project.host, &project.project_id));
        let shown: Vec<&str> = lists.iter().map(|lists| lists.host.name()).collect();
        let scope = format!("{layout:?}-{filter:?}-{shown:?}-{compact}");
        let mut folds = HashMap::with_capacity(targets.len());
        let mut moving = false;
        for (key, open) in targets {
            let target = if open { 1. } else { 0. };
            let progress =
                crate::motion::step(crate::ss!("fold-{scope}-{key}"), target, window, cx);
            moving |= progress != target || self.folds.get(&key) != Some(&progress);
            folds.insert(key, progress);
        }
        self.folds = folds;
        let rescoped = self.fold_scope.as_deref() != Some(scope.as_str());
        self.folding = moving && !rescoped;
        self.fold_scope = Some(scope);
        if moving {
            self.compact_model_dirty = true;
        }
    }

    pub(super) fn fold_row(
        &mut self,
        id: impl Into<crate::scene::ViewKey>,
        factor: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
        render: impl FnOnce(&mut Self, &mut Surface, &mut ModelCx<Self>) -> crate::scene::Widget,
    ) -> crate::scene::Widget {
        let row = render(self, window, cx);
        crate::motion::fold(id, factor.clamp(0., 1.), row)
    }

    pub(super) fn threads_loading(&self, cx: &ClientUi) -> bool {
        let sectioned = self.sectioned();
        let hosts = self.shown_hosts();
        !hosts.is_empty()
            && hosts.iter().all(|host| {
                let store = host.store.read(cx);
                store.threads_loading() && !(sectioned && host_down(store))
            })
    }

    fn link_notice(&self, cx: &ClientUi) -> Option<LinkNotice> {
        let hosts = self.shown_hosts();
        if hosts.iter().any(|host| link_up(host.store.read(cx))) {
            return None;
        }
        if self.machine_selected()
            && let [host] = hosts[..]
        {
            let store = host.store.read(cx);
            return Some(LinkNotice {
                line: crate::remote::connection_label_beside_pair_again(store, cx).into(),
                refused: crate::remote::connection_failure(store.connection_state())
                    == Some(tcode_client::ConnectionFailure::AuthenticationRejected),
            });
        }
        if !hosts.is_empty() && (!self.sectioned() || self.threads_loading(cx)) {
            return None;
        }
        let offline = hosts.iter().all(|host| {
            matches!(
                host.store.read(cx).connection_state(),
                tcode_client::ConnectionState::Offline { .. }
            )
        });
        Some(LinkNotice {
            line: if offline {
                tr!("remote.path.offline")
            } else {
                tr!("remote.state.reconnecting")
            }
            .into(),
            refused: false,
        })
    }

    fn render_link_notice(
        &self,
        notice: LinkNotice,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let compact = self.compact(cx);
        let spacing = &cx.theme().tokens.spacing;
        kids!(
            vstack()
                .dbg("sidebar-link-state")
                .grow_min_h()
                .items_center()
                .justify_center()
                .gap(spacing.md)
                .pad(spacing.lg),
            block()
                .text_secondary(compact, cx)
                .text_center()
                .child(notice.line),
            if notice.refused => Button::new_dbg("sidebar-pair-again")
                .primary()
                .when(!compact, |button| button.small())
                .label(tr!("hosts.pair_again"))
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.window_state
                        .update(cx, |state, cx| state.go(Destination::Pair, cx));
                }))
        )
        .widget()
    }

    pub(super) fn loading_body(
        &mut self,
        loaded: impl FnOnce(&mut Self, &mut Surface, &mut ModelCx<Self>) -> crate::scene::Widget,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let loading = self.threads_loading(cx);
        if let Some(notice) = self.link_notice(cx) {
            let pending =
                (loading || !self.compact(cx)).then(|| self.pending_thread_rows(window, cx));
            return kids!(
                vstack().grow_min_h(),
                ..pending,
                self.render_link_notice(notice, cx)
            )
            .widget();
        }
        if loading
            && self
                .shown_hosts()
                .iter()
                .any(|host| !host.store.read(cx).is_remote())
        {
            return block().grow().widget();
        }
        let skeleton = loading
            && self
                .shown_hosts()
                .iter()
                .all(|host| host.store.read(cx).pending_sessions().is_empty());
        let leaving = crate::motion::shown_if("sidebar-loading-skeleton", skeleton, window, cx);
        let arriving = crate::motion::step(
            ("sidebar-loaded", "opacity"),
            if loading { 0. } else { 1. },
            window,
            cx,
        );
        if skeleton {
            return crate::material::loading_skeleton(cx);
        }
        if loading {
            return self.pending_thread_rows(window, cx);
        }
        vstack()
            .grow_min_h()
            .child(
                vstack()
                    .grow_min_h()
                    .opacity(arriving)
                    .child(loaded(self, window, cx)),
            )
            .when_some(leaving, |body, leaving| {
                body.child(
                    block()
                        .fill_abs()
                        .child(leaving.fade(crate::material::loading_skeleton(cx))),
                )
            })
            .widget()
    }

    pub(super) fn track_hover<R: crate::scene::Container>(&self, row: R, group: &str) -> R {
        row.child(self.hover.hitbox(group.to_owned()))
    }
    pub(crate) fn holds_overlay(&self, cx: &ClientUi) -> bool {
        self.renaming.is_some()
            || (self.drag.is_some() && cx.has_active_drag())
            || [&self.flat_list_state, &self.grouped_list_state]
                .iter()
                .any(|list| list.dragging())
    }
}
