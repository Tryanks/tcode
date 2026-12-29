use super::*;
use tcode_client::host::WorkspaceScope;

impl AppShell {
    pub(super) fn navigation_snapshot(&self, cx: &App) -> NavigationSnapshot {
        let thread = self.page_thread(cx);
        let panel = self
            .pending_navigation_restore
            .as_ref()
            .map(|pending| pending.panel)
            .unwrap_or_else(|| {
                if self.panel_shows_terminal {
                    NavigationPanel::Terminal
                } else {
                    match thread.as_ref().and_then(|thread| {
                        let store = self.link_of(&thread.host)?.store.read(cx);
                        Some(store.panel_state_for(Some(&thread.session_id)).right_tab)
                    }) {
                        Some(RightTab::Plan) => NavigationPanel::Plan,
                        Some(RightTab::Agents) => NavigationPanel::Agents,
                        Some(RightTab::PullRequests) => NavigationPanel::PullRequests,
                        Some(RightTab::Preview) => NavigationPanel::Preview,
                        _ => NavigationPanel::Diff,
                    }
                }
            });
        NavigationSnapshot {
            history: self.window_state.read(cx).history().to_vec(),
            thread,
            panel,
        }
    }

    pub(super) fn schedule_navigation_save(&mut self, cx: &mut Context<Self>) {
        if self.navigation.is_none() {
            return;
        }
        if let Some(pending) = &self.pending_navigation_restore
            && self.page_thread(cx).as_ref() == Some(&pending.thread)
        {
            return;
        }
        let snapshot = self.navigation_snapshot(cx);
        let navigation = self.navigation.as_mut().expect("enabled above");
        if navigation.scheduled.as_ref() == Some(&snapshot) {
            return;
        }
        navigation.scheduled = Some(snapshot.clone());
        navigation.task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            if let Ok(snapshot) = serde_json::to_value(snapshot) {
                cx.update(|cx| DevicePreferences::save_navigation(snapshot, cx));
            }
        }));
    }

    fn withhold_arriving_thread(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_navigation_restore else {
            return;
        };
        if pending.withheld
            || self.navigation.is_none()
            || self.page_thread(cx).as_ref() != Some(&pending.thread)
        {
            return;
        }
        let Some(link) = self.link_of(&pending.thread.host) else {
            return;
        };
        let session = Some(pending.thread.session_id.as_str());
        let store = link.store.read(cx);
        if store.session_status_for(session, cx).is_none()
            && store.session_plan_for(session, cx).is_none()
            && store.with_timeline_for(session, |_| (), cx).is_none()
        {
            return;
        }
        let mut checkpoint = self.navigation_snapshot(cx);
        checkpoint.without_thread();
        if let Ok(checkpoint) = serde_json::to_value(checkpoint) {
            DevicePreferences::save_navigation(checkpoint, cx);
        }
        if let Some(pending) = &mut self.pending_navigation_restore {
            pending.withheld = true;
        }
    }

    pub(super) fn reconcile_navigation_restore(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.withhold_arriving_thread(cx);
        let Some(pending) = &self.pending_navigation_restore else {
            return;
        };
        let Some(store) = self
            .link_of(&pending.thread.host)
            .map(|link| link.store.clone())
        else {
            self.pending_navigation_restore = None;
            return;
        };
        let shown = self
            .page_thread(cx)
            .filter(|shown| *shown == pending.thread);
        if !store.read(cx).index_hydrated() {
            if shown.is_none() {
                self.pending_navigation_restore = None;
            }
            return;
        }
        let session_id = &pending.thread.session_id;
        if !store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .any(|meta| meta.id == *session_id && meta.archived_at.is_none())
        {
            if store.read(cx).family_unread(session_id) {
                return;
            }
            let pending = self
                .pending_navigation_restore
                .take()
                .expect("checked above");
            if shown.is_some() {
                store.update(cx, |store, cx| {
                    store.close_thread(&pending.thread.session_id, cx)
                });
            }
            self.window_state
                .update(cx, |state, cx| state.drop_thread_pages(cx));
            self.find_moved_thread(
                &store,
                pending.thread.session_id,
                None,
                |_, _, _, _| {},
                window,
                cx,
            );
            return;
        }
        if shown.is_none() {
            self.pending_navigation_restore = None;
            return;
        }
        if store.read(cx).chat_loading_for(Some(session_id), cx) {
            return;
        }
        let pending = self
            .pending_navigation_restore
            .take()
            .expect("checked above");
        if pending.panel_open {
            self.show_panel(pending.panel.id(), cx);
        } else {
            let tab = match pending.panel {
                NavigationPanel::Plan => RightTab::Plan,
                NavigationPanel::Agents => RightTab::Agents,
                NavigationPanel::PullRequests => RightTab::PullRequests,
                NavigationPanel::Preview => RightTab::Preview,
                _ => RightTab::Diff,
            };
            store.update(cx, |store, cx| {
                store.set_right_tab_for(Some(&pending.thread.session_id), tab, cx)
            });
        }
        self.schedule_navigation_save(cx);
    }

    fn with_device<R>(&self, cx: &App, f: impl FnOnce(&crate::workspace::Device<'_>) -> R) -> R {
        let preference = DevicePreferences::workspace(cx);
        let fixed_machine = self.client.fixed_machine();
        let last_host_id = fixed_machine.then(|| self.client.last_host_id()).flatten();
        f(&self.machines.read(cx).device(
            preference.as_ref(),
            self.setup.local.is_some(),
            fixed_machine,
            last_host_id.as_deref(),
        ))
    }

    fn linked_targets(&self, cx: &App) -> Vec<AttachmentTarget> {
        self.with_device(cx, |device| device.linked())
    }

    pub(super) fn arrange_workspace(
        &self,
        change: impl FnOnce(&mut tcode_client::host::WorkspacePreference),
        cx: &mut App,
    ) {
        if self.client.load_hosts().is_err() {
            return;
        }
        DevicePreferences::arrange_workspace(cx, |workspace| {
            let arranged = workspace.get_or_insert_with(Default::default);
            change(arranged);
        });
    }

    pub(super) fn open_workspace(
        &mut self,
        initial: Option<AttachmentTarget>,
        returning: Option<HostKey>,
        with_local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = initial.as_ref().map(AttachmentTarget::key);
        if let Some(asked) = &asked {
            self.set_hidden(asked.name(), false, cx);
        }
        for target in self.linked_targets(cx) {
            if with_local || target != AttachmentTarget::Local {
                self.open_target(target, window, cx);
            }
        }
        self.sync_hosts(cx);
        let opened = |key: &HostKey| self.link_of(key).is_some();
        let asked = asked.filter(opened);
        let host = asked
            .clone()
            .or(returning.filter(opened))
            .or_else(|| {
                self.client
                    .last_host_id()
                    .map(HostKey::Remote)
                    .filter(opened)
            })
            .or_else(|| self.first_host(None, cx));
        let Some(host) = host else {
            self.window_state
                .update(cx, |state, cx| state.leave_workspace(cx));
            cx.notify();
            return;
        };
        if let Some(asked) = asked {
            self.reveal(&asked, cx);
        }
        self.enter_workspace(host, window, cx);
        cx.notify();
    }

    fn first_host(&self, except: Option<&Entity<WorkspaceStore>>, cx: &App) -> Option<HostKey> {
        let visible = &self.machines.read(cx).view().visible;
        let left: Vec<HostKey> = self
            .links
            .iter()
            .filter(|link| Some(&link.store) != except)
            .map(Link::key)
            .collect();
        visible
            .iter()
            .find(|host| left.contains(host))
            .or(left.first())
            .cloned()
    }

    fn enter_workspace(&mut self, host: HostKey, window: &mut Window, cx: &mut Context<Self>) {
        self.show_column(host.clone(), window, cx);
        self.window_state
            .update(cx, |state, cx| state.enter_workspace(cx));
        self.show_pending_session(&host, cx);
    }

    fn reread_machines(&self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.machines
            .update(cx, |machines, _| machines.reread(client.as_ref()));
        for host in self.machines.read(cx).hosts().to_vec() {
            if let Some(link) = self.link_of(&HostKey::Remote(host.host_id.clone())) {
                link.store
                    .update(cx, |store, cx| store.retitle_host(host.title(), cx));
            }
        }
    }

    pub(super) fn on_saved_hosts_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let known: Vec<String> = self
            .machines
            .read(cx)
            .local_groups()
            .iter()
            .map(|group| group.id.clone())
            .collect();
        self.reread_machines(cx);
        self.reconcile_links(None, window, cx);
        let joined = self
            .machines
            .read(cx)
            .local_groups()
            .iter()
            .find(|group| !known.contains(&group.id))
            .cloned();
        if let Some(joined) = joined {
            self.show_joined(joined, cx);
        }
        self.hosts.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn show_joined(&mut self, joined: tcode_client::host::LocalGroup, cx: &mut Context<Self>) {
        if !joined.direct {
            self.select_scope(
                WorkspaceScope::Group {
                    group_id: joined.id,
                },
                None,
                cx,
            );
            return;
        }
        let other = self.links.iter().map(Link::key).find(|key| {
            self.machines
                .read(cx)
                .hosts()
                .iter()
                .any(|host| host.host_id == key.name() && host.group(&joined.id).is_some())
        });
        if let Some(HostKey::Remote(host_id)) = other {
            self.select_scope(WorkspaceScope::Host { host_id }, None, cx);
        }
    }

    fn reconcile_links(
        &mut self,
        focus: Option<HostKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.linked_targets(cx);
        let gone: Vec<HostKey> = self
            .links
            .iter()
            .filter(|link| {
                !targets
                    .iter()
                    .any(|target| same_target(&link.target, target))
            })
            .map(Link::key)
            .collect();
        for host in gone {
            self.close_link(&host, window, cx);
        }
        for target in targets {
            if target != AttachmentTarget::Local && self.link_of(&target.key()).is_none() {
                self.open_target(target, window, cx);
            }
        }
        self.order_links(cx);
        self.sync_hosts(cx);
        if self.column.is_none()
            && let Some(host) = focus
                .filter(|host| self.link_of(host).is_some())
                .or_else(|| self.first_host(None, cx))
        {
            self.blur_navigation(window, cx);
            self.enter_workspace(host, window, cx);
        }
    }

    pub(super) fn leave_refusing(
        &mut self,
        store: &Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let host = store.read(cx).host_key();
        if self.client.fixed_machine()
            || !store.read(cx).closed_to_devices()
            || self.link_of(&host).is_none_or(|link| link.store != *store)
            || !self
                .machines
                .update(cx, |machines, _| machines.refuse(host.name()))
        {
            return false;
        }
        self.reconcile_links(None, window, cx);
        self.hosts.update(cx, |_, cx| cx.notify());
        cx.notify();
        true
    }

    pub(super) fn ask_again(
        &mut self,
        host: &HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .machines
            .update(cx, |machines, _| machines.readmit(host.name()))
        {
            self.reconcile_links(Some(host.clone()), window, cx);
        }
    }

    pub(super) fn link_host(
        &mut self,
        target: AttachmentTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let host = target.key();
        self.set_hidden(host.name(), false, cx);
        self.reread_machines(cx);
        self.machines
            .update(cx, |machines, _| machines.readmit(host.name()));
        if self
            .link_of(&host)
            .is_some_and(|link| refused(&link.store, cx) || !same_target(&link.target, &target))
        {
            self.close_link(&host, window, cx);
        }
        if self.link_of(&host).is_none() {
            self.open_target(target, window, cx);
        }
        self.reconcile_links(Some(host.clone()), window, cx);
        self.link_of(&host).is_some()
    }

    pub(super) fn open_host(
        &mut self,
        target: AttachmentTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = target.key();
        if self.link_host(target, window, cx) {
            self.select_machine(Some(host.clone()), cx);
            self.show_host_section(&host, cx);
        }
        cx.notify();
    }

    pub(super) fn open_paired(
        &mut self,
        paired: tcode_client::pairing::PairedHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known: Vec<String> = {
            let machines = self.machines.read(cx);
            machines
                .hosts()
                .iter()
                .flat_map(|host| &host.groups)
                .map(|group| group.id.clone())
                .chain(machines.local_groups().iter().map(|group| group.id.clone()))
                .collect()
        };
        let joined = paired
            .groups
            .iter()
            .find(|group| !group.direct && !known.contains(&group.id))
            .map(|group| group.id.clone());
        let host = HostKey::Remote(paired.host_id.clone());
        if self.link_host(AttachmentTarget::Remote(Box::new(paired)), window, cx) {
            let scope = joined
                .map(|group_id| WorkspaceScope::Group { group_id })
                .or_else(|| self.scope_showing(&host, cx));
            if let Some(scope) = scope {
                self.select_scope(scope, None, cx);
            }
            self.show_host_section(&host, cx);
        }
        cx.notify();
    }

    fn scope_showing(&self, host: &HostKey, cx: &App) -> Option<WorkspaceScope> {
        let view = self.machines.read(cx).view();
        self.with_device(cx, |device| view.showing(device, host))
    }

    fn select_scope(
        &mut self,
        scope: WorkspaceScope,
        machine: Option<HostKey>,
        cx: &mut Context<Self>,
    ) {
        self.arrange_workspace(
            |workspace| {
                workspace.scope = Some(scope);
                workspace.machine = machine.map(String::from);
            },
            cx,
        );
        self.sync_scope(cx);
        cx.notify();
    }

    pub(super) fn choose_scope(&mut self, scope: WorkspaceScope, cx: &mut Context<Self>) {
        match scope {
            WorkspaceScope::Local => self.select_machine(Some(HostKey::Local), cx),
            scope => self.select_scope(scope, None, cx),
        }
    }

    pub(super) fn select_machine(&mut self, machine: Option<HostKey>, cx: &mut Context<Self>) {
        let view = self.machines.read(cx).view();
        let kept = view.selected.clone();
        let scope = match &machine {
            Some(host) if !view.holds(host) => self.scope_showing(host, cx).unwrap_or(kept),
            _ => kept,
        };
        self.select_scope(scope, machine, cx);
    }

    pub(super) fn reveal(&mut self, host: &HostKey, cx: &mut Context<Self>) {
        let view = self.machines.read(cx).view();
        if view.visible.contains(host) {
            return;
        }
        let scope = if view.holds(host) {
            Some(view.selected.clone())
        } else {
            self.scope_showing(host, cx)
        };
        if let Some(scope) = scope {
            self.select_scope(scope, None, cx);
        }
    }

    fn set_hidden(&self, host_id: &str, hidden: bool, cx: &mut App) {
        if crate::machines::hidden(host_id, cx) != hidden {
            self.arrange_workspace(
                |workspace| crate::workspace::set_hidden(workspace, host_id, hidden),
                cx,
            );
        }
    }

    pub(super) fn hide_host(
        &mut self,
        host_id: &str,
        hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_hidden(host_id, hidden, cx);
        self.reconcile_links(None, window, cx);
        self.hosts.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn close_links(&mut self, cx: &mut Context<Self>) {
        for link in &mut self.links {
            link.close(cx);
        }
        self.links.clear();
        self.pending_navigation_restore = None;
        if let Some(column) = self.column.take() {
            for pane in column.all_panes(cx) {
                pane.update(cx, |pane, cx| pane.release_preview(cx));
            }
        }
        self.sync_hosts(cx);
        cx.notify();
    }

    pub(super) fn close_link(
        &mut self,
        host: &HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.links.iter().position(|link| link.key() == *host) else {
            return;
        };
        if self.links.len() == 1 {
            self.close_links(cx);
            self.window_state
                .update(cx, |state, cx| state.leave_workspace(cx));
            return;
        }
        let mut link = self.links.remove(at);
        link.close(cx);
        self.close_panes_of(&link.store, window, cx);
        self.sync_hosts(cx);
        cx.notify();
    }

    pub(super) fn close_panes_of(
        &mut self,
        store: &Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(column) = &self.column else {
            return;
        };
        if self
            .pending_navigation_restore
            .as_ref()
            .is_some_and(|pending| pending.thread.host == store.read(cx).host_key())
        {
            self.pending_navigation_restore = None;
        }
        let on_page = column.page().read(cx).store() == store;
        if on_page {
            self.drop_leads(0, cx);
            self.release_leaving(cx);
        }
        let Some(column) = &self.column else {
            return;
        };
        let panes = column.panes(cx);
        let mut remaining = panes.len();
        let gone: Vec<_> = panes
            .into_iter()
            .filter(|pane| pane.read(cx).store() == store)
            .collect();
        for pane in &gone {
            pane.update(cx, |pane, cx| pane.release_preview(cx));
            if remaining > 1 {
                if let Some(column) = self.column.as_mut()
                    && column.zoom.pane() == Some(pane)
                {
                    column.zoom.zoom_out();
                }
                self.glide_out(pane, cx);
                remaining -= 1;
                continue;
            }
            let Some(link) = self
                .first_host(Some(store), cx)
                .and_then(|host| self.link_of(&host))
            else {
                return;
            };
            let (store, preview) = (link.store.clone(), link.preview.clone());
            self.rehost(pane, &store, &preview, window, cx);
            self.fill_empty_column(&store, cx);
        }
        self.replace_current_pane(cx);
        if on_page {
            self.window_state
                .update(cx, |state, cx| state.drop_thread_pages(cx));
        }
    }

    pub(super) fn order_links(&mut self, cx: &App) {
        let order: Vec<HostKey> = self
            .linked_targets(cx)
            .iter()
            .map(AttachmentTarget::key)
            .collect();
        self.links.sort_by_key(|link| {
            order
                .iter()
                .position(|member| *member == link.key())
                .unwrap_or(order.len())
        });
    }

    pub(super) fn show_host_section(&mut self, host: &HostKey, cx: &mut Context<Self>) {
        self.window_state
            .update(cx, |state, cx| state.leave_hosts(cx));
        self.reveal(host, cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.reveal_host(host, cx));
    }

    pub(super) fn sync_hosts(&self, cx: &mut Context<Self>) {
        let keyed = self
            .links
            .iter()
            .map(|link| (link.key(), link.store.clone()))
            .collect();
        self.machines
            .update(cx, |machines, _| machines.set_stores(keyed));
        let stores: Vec<_> = self.links.iter().map(|link| link.store.clone()).collect();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_hosts(stores.clone(), cx));
        self.palette
            .update(cx, |palette, cx| palette.set_stores(stores.clone(), cx));
        for link in &self.links {
            link.settings_page
                .update(cx, |page, cx| page.set_hosts(stores.clone(), cx));
        }
        self.hosts
            .update(cx, |hosts, cx| hosts.set_stores(stores, cx));
        self.sync_scope(cx);
    }

    pub(super) fn sync_scope(&self, cx: &mut Context<Self>) {
        let linked: Vec<HostKey> = self.links.iter().map(Link::key).collect();
        let view = self.with_device(cx, |device| {
            let view = crate::scope::ScopeView::of(device, &linked);
            for link in &self.links {
                let group = match &view.selected {
                    WorkspaceScope::Group { group_id }
                        if crate::scope::in_group(device, &link.key(), group_id) =>
                    {
                        Some(group_id.clone())
                    }
                    _ => None,
                };
                if let Some(connection) = link.link() {
                    connection.set_group(group);
                }
            }
            view
        });
        self.machines
            .update(cx, |machines, _| machines.set_view(view.clone()));
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_scope_view(view, cx));
    }

    pub(super) fn start_local(
        &mut self,
        target: &AttachmentTarget,
        cx: &mut Context<Self>,
    ) -> Result<Option<tcode_client::host::Transport>, ()> {
        let (AttachmentTarget::Local, Some(start)) = (target, &self.setup.local) else {
            return Ok(None);
        };
        match start(cx) {
            Ok(transport) => {
                self.hosts
                    .update(cx, |hosts, cx| hosts.set_local_failure(None, cx));
                Ok(Some(transport))
            }
            Err(reason) => {
                log::error!("the local host is unavailable: {reason}");
                self.hosts
                    .update(cx, |hosts, cx| hosts.set_local_failure(Some(reason), cx));
                cx.notify();
                Err(())
            }
        }
    }

    pub(super) fn open_target(
        &mut self,
        target: AttachmentTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<HostKey> {
        let local = self.start_local(&target, cx).ok()?;
        self.open_link(target, local, window, cx)
    }

    pub(super) fn show_pending_session(&self, host: &HostKey, cx: &mut Context<Self>) {
        let Some(store) = self.link_of(host).map(|link| link.store.clone()) else {
            return;
        };
        let pending = store
            .read(cx)
            .pending_sessions()
            .first()
            .map(|(id, _)| id.clone());
        if let Some(id) = pending {
            store.update(cx, |store, cx| store.show_thread(id, cx));
        }
    }

    pub(super) fn open_link(
        &mut self,
        target: AttachmentTarget,
        local: Option<tcode_client::host::Transport>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<HostKey> {
        let name = match &target {
            AttachmentTarget::Local => crate::tr_s!("hosts.this_computer"),
            AttachmentTarget::Remote(host) => host.title().to_owned(),
        };
        let open = match Attachment::open(target, local, self.client.clone(), cx) {
            Ok(open) => open?,
            Err(error) => {
                window.notify_error(
                    crate::tr!("errors.outbox_unreadable", host = name, error = error),
                    cx,
                );
                return None;
            }
        };
        let host = open.target.key();
        let store = open.store.clone();
        let preview =
            cx.new(|cx| PreviewPanel::new(store.clone(), self.window_state.clone(), window, cx));
        let mut subscriptions = vec![
            cx.observe_in(&store, window, |this, store, window, cx| {
                this.host_changed(&store, window, cx)
            }),
            cx.subscribe_in(
                &store,
                window,
                |this, store, event: &RuntimeEvent, w, cx| {
                    this.present_app_event(store, event, w, cx);
                },
            ),
            cx.subscribe_in(&store, window, |this, store, shown: &ShowThread, w, cx| {
                this.show_thread(store, shown, w, cx);
            }),
            cx.subscribe_in(
                &store,
                window,
                |this, store, ended: &tcode_protocol::EndedProjectMove, w, cx| {
                    this.present_project_move_ended(store, ended, w, cx);
                },
            ),
            cx.subscribe_in(
                &store,
                window,
                |this, store, change: &StoreChange, window, cx| match change.topic {
                    TopicKind::Settings => Self::adopt_device_preferences(store, window, cx),
                    TopicKind::Index => this.fill_empty_column(store, cx),
                    _ => {}
                },
            ),
        ];
        subscriptions.extend(PreviewPanel::observe_native_fade(&preview, cx));
        #[cfg(preview_backend)]
        let preview_pump = {
            let requests = store.read(cx).remote_preview_requests();
            let preview = preview.clone();
            let store = store.downgrade();
            cx.spawn_in(window, async move |_, cx| {
                let waiting =
                    std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::<
                        u64,
                        async_channel::Receiver<_>,
                    >::new()));
                while let Ok(envelope) = requests.recv().await {
                    let (request_id, session_id, request, part) = match envelope.event {
                        tcode_protocol::ServerEvent::PreviewRequest {
                            request_id,
                            session_id,
                            request,
                            part,
                        } => (request_id, session_id, request, part.unwrap_or_default()),
                        tcode_protocol::ServerEvent::PreviewRequestCancelled { request_id } => {
                            if let Some(receiver) = waiting.borrow_mut().remove(&request_id) {
                                receiver.close();
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    let (reply, receiver) = async_channel::bounded(1);
                    waiting.borrow_mut().insert(request_id, receiver.clone());
                    if store
                        .read_with(cx, |store, _| !store.renders_preview(&session_id))
                        .unwrap_or(true)
                    {
                        let _ = reply.try_send(Err(
                            "the preview moved to another client; call the tool again".into(),
                        ));
                    } else if preview
                        .update_in(cx, |panel, window, cx| {
                            panel.handle_op(session_id, request, part, reply, window, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                    let store = store.clone();
                    let waiting = waiting.clone();
                    cx.spawn(async move |cx| {
                        let response = receiver.recv().await;
                        if waiting.borrow_mut().remove(&request_id).is_none() {
                            return;
                        }
                        let response = response
                            .unwrap_or_else(|_| Err("preview panel dropped request".into()));
                        let _ =
                            store.update(cx, |store, _| store.preview_reply(request_id, response));
                    })
                    .detach();
                }
            })
        };
        self.links.push(Link {
            target: open.target.clone(),
            store: store.clone(),
            open: Some(open),
            preview,
            settings_page: cx
                .new(|cx| SettingsPage::new(store.clone(), self.window_state.clone(), window, cx)),
            stamped: false,
            connected: false,
            attention: Default::default(),
            cut_off: Default::default(),
            #[cfg(preview_backend)]
            _tasks: vec![preview_pump],
            #[cfg(not(preview_backend))]
            _tasks: Vec::new(),
            _subscriptions: subscriptions,
        });
        self.mark_on_screen(&store, cx);
        Some(host)
    }

    pub(super) fn show_column(
        &mut self,
        host: HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link_of(&host) else {
            return;
        };
        let (store, preview) = (link.store.clone(), link.preview.clone());
        let sidebar_width = self.column.as_ref().map_or_else(
            || Rc::new(Cell::new(px(SIDEBAR_WIDTH))),
            |column| column.sidebar_width.clone(),
        );
        let thread_panel = self.new_pane(&store, &preview, window, cx);
        let shell = cx.entity().downgrade();
        let drop_landing = Rc::new(Cell::new(None));
        let drop_target: crate::panes::DropTarget = Rc::new({
            let drop_landing = drop_landing.clone();
            move |window, cx| {
                let target = shell.upgrade()?.read(cx).drop_target(window, cx);
                drop_landing.set(target);
                target
            }
        });
        let split_handle_held = crate::panes::HandleHeld::default();
        let even_split: crate::panes::EvenSplit = Rc::new({
            let shell = cx.entity().downgrade();
            move |axis, at, window, cx| {
                if let Some(shell) = shell.upgrade() {
                    shell.update(cx, |shell, cx| shell.even_split(axis, at, window, cx));
                }
            }
        });
        let thread_panes = cx.new(|cx| {
            let mut area = DockArea::new("thread-panes", None, window, cx).with_renderer(Rc::new(
                crate::panes::ThreadPanes::new(drop_target, split_handle_held.clone(), even_split),
            ));
            area.set_center(DockLayout::tabs().panel(thread_panel.clone()), window, cx);
            area
        });
        let sidebar_focus = cx.focus_handle();
        let mut subscriptions = vec![cx.subscribe_in(
            &thread_panes,
            window,
            |this, _, event: &DockEvent, window, cx| {
                if let DockEvent::DragDrop { item, target } = event
                    && let Some(thread) = crate::sidebar::thread_carried(item)
                {
                    this.drop_thread(thread.clone(), *target, window, cx);
                }
                if matches!(event, DockEvent::LayoutChanged) {
                    cx.notify();
                }
            },
        )];
        subscriptions.push(cx.observe(&self.sidebar, |this, _, cx| {
            if this
                .column
                .as_ref()
                .is_some_and(|column| column.sidebar_overlay_visible)
            {
                cx.notify();
            }
        }));
        subscriptions.push(cx.on_focus_out(&sidebar_focus, window, |_, _, _, cx| cx.notify()));
        self.column = Some(Column {
            thread_panes,
            glides: Default::default(),
            window_seen: None,
            zoom: Default::default(),
            layout_swap: Default::default(),
            thread_body: Default::default(),
            thread_body_shown: None,
            leads: Vec::new(),
            leaving: Vec::new(),
            split_handle_held,
            drop_landing,
            held_split: None,
            current_pane: thread_panel,
            handed: HashMap::new(),
            split: cx.new(|_| ResizableState::default()),
            panel_glide: crate::motion::resize_glide::ResizeGlide::new(
                "workspace-panels",
                gpui::Axis::Horizontal,
            ),
            sidebar_width,
            sidebar_overlay_visible: false,
            sidebar_focus,
            sidebar_pointer_in_window: true,
            _subscriptions: subscriptions,
        });
        self.remember_host(cx);
    }

    pub(super) fn remember_host(&self, cx: &App) {
        let (client, Some(column)) = (&self.client, &self.column) else {
            return;
        };
        let host_id = match column.current_pane.read(cx).host(cx) {
            HostKey::Local => None,
            HostKey::Remote(host_id) => Some(host_id),
        };
        if client.last_host_id() != host_id {
            client.set_last_host_id(host_id.as_deref());
        }
    }

    pub(super) fn replace_current_pane(&mut self, cx: &mut Context<Self>) {
        let Some(column) = self.column.as_mut() else {
            return;
        };
        let panes = column.panes(cx);
        if !panes.contains(&column.current_pane)
            && let Some(first) = panes.first()
        {
            column.current_pane = first.clone();
            self.remember_host(cx);
        }
    }

    pub(super) fn new_pane(
        &self,
        store: &Entity<WorkspaceStore>,
        preview: &Entity<PreviewPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ThreadPanel> {
        let drawer = self.drawer_over(store, preview, None, cx);
        let chat =
            cx.new(|cx| ChatView::new(store.clone(), self.window_state.clone(), None, window, cx));
        let shell = cx.entity().downgrade();
        cx.new(|cx| {
            ThreadPanel::new(
                chat,
                drawer,
                move |pane, _, cx| {
                    _ = shell.update(cx, |shell, cx| shell.pane_entered(pane, cx));
                },
                window,
                cx,
            )
        })
    }

    pub(super) fn drawer_over(
        &self,
        store: &Entity<WorkspaceStore>,
        preview: &Entity<PreviewPanel>,
        session_id: Option<&str>,
        cx: &mut App,
    ) -> crate::panes::Drawer {
        crate::panes::Drawer::new(
            store.clone(),
            self.window_state.clone(),
            preview.clone(),
            session_id,
            cx,
        )
    }

    pub(super) fn rehost(
        &self,
        pane: &Entity<ThreadPanel>,
        store: &Entity<WorkspaceStore>,
        preview: &Entity<PreviewPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drawer = self.drawer_over(store, preview, None, cx);
        let chat =
            cx.new(|cx| ChatView::new(store.clone(), self.window_state.clone(), None, window, cx));
        pane.update(cx, |pane, cx| {
            pane.replace_chat(chat, None, cx);
            pane.set_drawer(drawer, cx);
        });
        self.remember_host(cx);
    }

    pub(super) fn reconcile_panes(
        &mut self,
        store: &Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let compact = self.compact(cx);
        if compact {
            self.reconcile_leads(store, cx);
        }
        let Some(column) = &self.column else {
            return;
        };
        let panes = column.panes(cx);
        let current_pane = column.current_pane.clone();
        let (moved, closed): (Vec<_>, Vec<_>) = panes
            .iter()
            .filter_map(|pane| {
                let session_id = pane.read(cx).session_id()?.to_owned();
                (pane.read(cx).store() == store && !store.read(cx).is_thread_open(&session_id))
                    .then(|| {
                        let machine = store
                            .read(cx)
                            .moved_thread_machine(&session_id)
                            .map(str::to_owned);
                        (pane.clone(), session_id, machine)
                    })
            })
            .partition(|(_, _, machine)| machine.is_some());
        for (pane, session_id, machine) in moved {
            if let Some(machine) = machine {
                if let Some(project) = store
                    .read(cx)
                    .moved_draft_project(&session_id)
                    .map(str::to_owned)
                {
                    self.pane_draft_moved(&pane, machine, project, window, cx);
                } else {
                    self.pane_thread_moved(&pane, &session_id, machine, window, cx);
                }
            }
        }
        let mut closed: Vec<_> = closed.into_iter().map(|(pane, _, _)| pane).collect();
        closed.sort_by_key(|pane| *pane == current_pane);
        let mut remaining = panes.len();
        for pane in closed {
            if remaining == 1 || (compact && pane == current_pane) {
                let left = pane.read(cx).session_id().map(str::to_owned);
                let follows = left.is_some_and(|left| {
                    store.update(cx, |store, cx| store.show_after_left(&left, cx))
                });
                if !follows {
                    self.drop_leads(0, cx);
                    pane.update(cx, |pane, cx| pane.set_session(None, cx));
                    store.update(cx, |store, cx| store.open_fallback_draft(cx));
                }
            } else {
                if let Some(column) = self.column.as_mut()
                    && column.zoom.pane() == Some(&pane)
                {
                    column.zoom.zoom_out();
                }
                self.glide_out(&pane, cx);
                remaining -= 1;
            }
        }
        self.replace_current_pane(cx);
    }

    pub(super) fn pane_entered(&mut self, pane: Entity<ThreadPanel>, cx: &mut Context<Self>) {
        if self
            .column
            .as_ref()
            .is_none_or(|column| !column.panes(cx).contains(&pane))
        {
            return;
        }
        self.set_current_pane(&pane, cx);
        cx.notify();
    }

    pub(super) fn set_current_pane(&mut self, pane: &Entity<ThreadPanel>, cx: &mut Context<Self>) {
        let Some(column) = self.column.as_mut() else {
            return;
        };
        if column.current_pane != *pane {
            column.current_pane = pane.clone();
            self.remember_host(cx);
            self.moved_on(cx);
        }
    }

    pub(super) fn moved_on(&self, cx: &mut Context<Self>) {
        for link in &self.links {
            link.store.update(cx, |store, _| store.selection_moved_on());
        }
    }

    pub(super) fn bind_pane(
        &mut self,
        pane: &Entity<ThreadPanel>,
        thread: &ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(column) = &self.column else {
            return;
        };
        let Some(link) = self.link_of(&thread.host) else {
            return;
        };
        let (store, preview) = (link.store.clone(), link.preview.clone());
        let panes = column.panes(cx);
        let session_id = thread.session_id.as_str();
        store.update(cx, |store, cx| {
            if !store.is_thread_open(session_id) {
                store.open_thread(session_id, cx);
                cx.notify();
            }
        });
        let left = pane.read(cx).thread(cx);
        if left.as_ref() == Some(thread) {
            return;
        }
        let left_store = pane.read(cx).store().clone();
        let rehosted = left_store != store;
        let held = rehosted && pane.focus_handle(cx).contains_focused(window, cx);
        if rehosted {
            self.rehost(pane, &store, &preview, window, cx);
        }
        pane.update(cx, |pane, cx| {
            pane.set_session(Some(session_id.to_owned()), cx)
        });
        if held || (left.is_none() && pane.focus_handle(cx).is_focused(window)) {
            pane.read(cx)
                .chat()
                .update(cx, |chat, cx| chat.focus_composer(window, cx));
        }
        if let Some(left) = left
            && left_store.read(cx).is_thread_open(&left.session_id)
            && !drawn_beside(&panes, &left, cx)
        {
            left_store.update(cx, |store, cx| store.close_thread(&left.session_id, cx));
        }
    }

    pub(super) fn place(
        &self,
        thread: &ThreadKey,
        replacing: Option<&str>,
        cx: &App,
    ) -> Option<Entity<ThreadPanel>> {
        let column = self.column.as_ref()?;
        let panes = column.panes(cx);
        self.pane_showing(thread, cx)
            .or_else(|| {
                panes
                    .iter()
                    .find(|pane| shows_beside(pane, thread, cx))
                    .cloned()
            })
            .or_else(|| {
                let replacing = ThreadKey {
                    host: thread.host.clone(),
                    session_id: replacing?.to_owned(),
                };
                self.pane_showing(&replacing, cx)
            })
            .or_else(|| {
                panes
                    .contains(&column.current_pane)
                    .then(|| column.current_pane.clone())
            })
            .or_else(|| panes.first().cloned())
    }

    pub(super) fn fill_empty_column(
        &mut self,
        store: &Entity<WorkspaceStore>,
        cx: &mut Context<Self>,
    ) {
        let Some(column) = &self.column else {
            return;
        };
        if column.current_pane.read(cx).store() != store
            || !store.read(cx).index_hydrated()
            || column.panes(cx).iter().any(|pane| {
                pane.read(cx).session_id().is_some() || pane.read(cx).shows_moved_away()
            })
        {
            return;
        }
        store.update(cx, |store, cx| store.open_fallback_draft(cx));
    }

    pub(super) fn host_changed(
        &mut self,
        store: &Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.leave_refusing(store, window, cx) {
            return;
        }
        let host = store.read(cx).host_key();
        self.reconcile_panes(store, window, cx);
        self.reconcile_pending_moved(&host, window, cx);
        self.reconcile_pending_drafts(&host, window, cx);
        if let Some(link) = self.links.iter_mut().find(|link| link.key() == host)
            && link.attention.update(store, cx)
        {
            crate::attention::request(window);
        }
        self.present_cut_off(store, window, cx);
        let connected = store.read(cx).connection_state().is_connected();
        if let Some(link) = self.link_of_mut(&host)
            && std::mem::replace(&mut link.connected, connected) != connected
            && connected
        {
            self.stamp_connected(&host, cx);
        }
        self.reconcile_navigation_restore(window, cx);
        self.schedule_navigation_save(cx);
        cx.notify();
    }

    pub(super) fn show_thread(
        &mut self,
        store: &Entity<WorkspaceStore>,
        shown: &ShowThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.column.is_none() {
            return;
        }
        if shown.asked {
            self.moved_on(cx);
            self.window_state
                .update(cx, |state, cx| state.close_settings(cx));
            let host = store.read(cx).host_key();
            self.reveal(&host, cx);
        }
        let thread = store.read(cx).thread_key(&shown.session_id);
        if self.compact(cx) {
            self.unwind_leads(&thread, cx);
        }
        let from = shown.beside.as_ref().and_then(|from| {
            let from = ThreadKey {
                host: thread.host.clone(),
                session_id: from.clone(),
            };
            self.pane_showing(&from, cx)
        });
        if let Some(from) = from
            && self.open_in_new_pane(
                thread.clone(),
                &from,
                &[gpui_base::Placement::Right],
                window,
                cx,
            )
        {
            return;
        }
        if let Some(pane) = self.place(&thread, shown.replacing.as_deref(), cx) {
            self.show_in_pane(&pane, &thread, shown.asked, window, cx);
        }
    }

    pub(super) fn show_in_pane(
        &mut self,
        pane: &Entity<ThreadPanel>,
        thread: &ThreadKey,
        asked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending_navigation_restore
            .as_ref()
            .is_some_and(|pending| pending.thread != *thread)
        {
            self.pending_navigation_restore = None;
        }
        let compact = self.compact(cx);
        let beside = shows_beside(pane, thread, cx);
        if !beside {
            self.bind_pane(pane, thread, window, cx);
        }
        let chat = pane.read(cx).chat();
        let Some(column) = self.column.as_mut() else {
            return;
        };
        if column.zoom.pane().is_some_and(|zoomed| zoomed != pane) {
            column.zoom.zoom_out();
        }
        self.set_current_pane(pane, cx);
        self.blur_navigation(window, cx);
        self.window_state
            .update(cx, |state, cx| state.leave_route_for_chat(cx));
        if asked && compact {
            self.go(Destination::Thread, cx);
        }
        let unheld = window.focused(cx).is_none()
            && self
                .column
                .as_ref()
                .is_some_and(|column| column.panes(cx).len() == 1);
        if asked || unheld {
            chat.update(cx, |chat, cx| {
                if beside {
                    chat.focus_side(window, cx);
                } else {
                    chat.focus_composer(window, cx);
                }
            });
        }
        self.schedule_navigation_save(cx);
        cx.notify();
    }

    pub(super) fn stamp_connected(&mut self, host: &HostKey, cx: &mut Context<Self>) {
        let Some(link) = self.link_of_mut(host) else {
            return;
        };
        let AttachmentTarget::Remote(host) = &link.target else {
            return;
        };
        if std::mem::replace(&mut link.stamped, true) {
            return;
        }
        cx.global::<crate::remote::ClientAttachment>()
            .host()
            .stamp_connected(&host.host_id, crate::time::now_secs(cx));
    }

    pub(super) fn adopt_device_preferences(
        store: &Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = store.read(cx);
        if !store.scope().is_full() || !store.settings_hydrated() {
            return;
        }
        if DevicePreferences::adopt(&store.settings(), cx) {
            crate::settings::apply_locale(DevicePreferences::language(cx).as_deref());
            crate::theme::apply_theme(DevicePreferences::theme(cx), window, cx);
        }
    }
}
