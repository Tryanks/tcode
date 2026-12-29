use super::*;

macro_rules! on_action {
    ($( $name:ident ($act:ty) |$this:ident, $a:ident, $w:ident, $cx:ident| $body:expr );* $(;)?) => {
        $(
            pub(super) fn $name(&mut self, $a: &$act, $w: &mut Window, $cx: &mut Context<Self>) {
                #[allow(unused_variables)]
                let $this = self;
                $body
            }
        )*
    };
}

macro_rules! on_store_action {
    ($( $name:ident ($act:ty $(, .$field:ident)*) |$store:ident, $this:ident, $a:ident, $w:ident, $cx:ident| $body:expr );* $(;)?) => {
        $(
            pub(super) fn $name(&mut self, $a: &$act, $w: &mut Window, $cx: &mut Context<Self>) {
                if let Some($store) = self.store_of(&$a.0 $(.$field)*) {
                    #[allow(unused_variables)]
                    let $this = self;
                    $body
                }
            }
        )*
    };
}

impl SessionsSidebar {
    on_action! {
        on_add_project(AddProject) |this, a, w, cx| this.add_project(&a.0, w, cx);
        on_host_settings(HostSettings) |this, a, _w, cx| {
            let host = a.0.clone();
            this.window_state.update(cx, |s, cx| s.open_settings_on(host, cx));
        };
        on_manage_hosts(ManageHosts) |this, _a, _w, cx| {
            this.window_state.update(cx, |s, cx| s.go(Destination::Hosts, cx));
        };
        on_select_scope(SelectScope) |this, a, w, cx| {
            scope_rows::request(crate::remote::HostRequest::Scope(a.0.clone()), w, cx);
        };
        on_select_machine(SelectMachine) |this, a, w, cx| {
            scope_rows::request(crate::remote::HostRequest::Machine(Some(a.0.clone())), w, cx);
        };
        on_copy_id(ThreadCopyId) |this, a, _w, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(a.0.session_id.clone()));
        };
        on_export_jsonl(ThreadExportJsonl) |this, a, w, cx| this.prompt_export(&a.0, ThreadExportFormat::Jsonl, w, cx);
        on_export_markdown(ThreadExportMarkdown) |this, a, w, cx| this.prompt_export(&a.0, ThreadExportFormat::Markdown, w, cx);
        on_settle(ThreadSettle) |this, a, w, cx| this.settle_thread(&a.0, w, cx);
        on_archive(ThreadArchive) |this, a, w, cx| {
            let title = this.thread_title(&a.0, cx).unwrap_or_default();
            this.archive_thread(&a.0, &title, w, cx);
        };
        on_delete(ThreadDelete) |this, a, w, cx| {
            let title = this.thread_title(&a.0, cx).unwrap_or_default();
            this.delete_thread(&a.0, &title, w, cx);
        };
        on_new_space_and_share(spaces::NewSpaceAndShare) |this, a, w, cx| {
            if let Some(share) = this.share_target(&a.0, Some(&a.1), cx) {
                spaces::new_space_and_share(share.spaces, share.project_id, share.project_name, w, cx);
            }
        };
    }

    on_store_action! {
        on_sort_projects(SortProjects) |store, _this, _a, _w, cx| store.update(cx, |s, cx| s.cycle_project_sort(cx));
        on_link_pull_request(ThreadLinkPullRequest, .host) |store, _this, a, w, cx| crate::pull_requests::open_link_dialog(store, a.0.session_id.clone(), w, cx);
        on_regenerate_title(ThreadRegenerateTitle, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.regenerate_session_title(a.0.session_id.clone()));
        on_stop_title(ThreadStopTitle, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.cancel_title_generation(a.0.session_id.clone()));
        on_move_to_project(ThreadMoveToProject, .host) |store, _this, a, w, cx| crate::move_thread_dialog::open(store, a.0.session_id.clone(), w, cx);
        on_merge_worktree(ThreadMergeWorktree, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.merge_worktree(a.0.session_id.clone()));
        on_mark_unread(ThreadMarkUnread, .host) |store, _this, a, _w, cx| {
            let id = a.0.session_id.clone();
            store.update(cx, |s, cx| s.mark_session_unread(id, cx));
        };
        on_auto_settle(ThreadAutoSettle, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.set_auto_settle(a.0.session_id.clone(), a.1));
        on_follow_up(ThreadFollowUp, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.set_follow_up(a.0.session_id.clone(), a.1));
        on_park(ThreadPark, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.set_parked(a.0.session_id.clone(), a.1));
        on_make_active(ThreadMakeActive, .host) |store, _this, a, _w, cx| store.update(cx, |s, _| s.make_session_active(a.0.session_id.clone()));
        on_project_thread_rules(ProjectThreadRules, .host) |store, _this, a, w, cx| {
            if let Some(p) = store.read(cx).project(&a.0.project_id).cloned() {
                crate::settings_page::thread_behavior::open_project_rules(store, p, w, cx);
            }
        };
        on_change_project_icon(ChangeProjectIcon, .host) |store, _this, a, w, cx| {
            let project = store.read(cx).project(&a.0.project_id).cloned();
            if let Some(p) = project { crate::project_icon::open(store, p, w, cx); }
        };
        on_change_project_root(ChangeProjectRoot, .host) |store, _this, a, w, cx| crate::change_project_root_dialog::open(store, a.0.project_id.clone(), w, cx);
        on_move_project_to_machine(MoveProjectToMachine, .host) |store, _this, a, w, cx| crate::move_project_dialog::open(store, a.0.project_id.clone(), w, cx);
        on_project_reveal(ProjectReveal, .host) |store, _this, a, _w, cx| {
            if let Some(root) = store.read(cx).project_root(&a.0.project_id) {
                crate::host_file::reveal(&root, cx);
            }
        };
    }

    pub(super) fn add_project(
        &mut self,
        host: &HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(store) = self.store_of(host) {
            crate::add_project_dialog::open(store, window, cx);
        }
    }

    pub(super) fn toggle_project(&mut self, project: &ProjectKey, cx: &mut Context<Self>) {
        let Some(store) = self.store_of(&project.host) else {
            return;
        };
        if !store.read(cx).is_project_collapsed(&project.project_id) {
            self.expanded_groups.remove(project);
        }
        store.update(cx, |store, cx| {
            store.toggle_project_collapsed(project.project_id.clone(), cx);
        });
        cx.notify();
    }

    pub(super) fn on_filter_project(
        &mut self,
        action: &FilterProject,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_filter = action.0.clone();
        self.expanded_settled.clear();
        self.settled_limits.clear();
        self.compact_model_dirty = true;
        self.window_state
            .update(cx, |state, cx| state.leave_route_for_chat(cx));
        cx.notify();
    }

    pub(super) fn toggle_host(&mut self, host: &HostKey, cx: &mut Context<Self>) {
        let collapsed = DevicePreferences::host_collapsed(host, cx);
        DevicePreferences::set_host_collapsed(host, !collapsed, cx);
        self.compact_model_dirty = true;
        cx.notify();
    }

    pub(crate) fn lists_hosts(&self, hosts: &[HostKey]) -> bool {
        self.hosts.iter().map(|host| &host.key).eq(hosts)
    }

    pub(crate) fn reveal_host(&mut self, host: &HostKey, cx: &mut Context<Self>) {
        if DevicePreferences::host_collapsed(host, cx) {
            self.toggle_host(host, cx);
        }
    }

    pub(super) fn thread_title(&self, thread: &ThreadKey, cx: &App) -> Option<String> {
        let store = self.store_of(&thread.host)?;
        store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .find(|meta| meta.id == thread.session_id)
            .map(|meta| meta.title.clone())
    }

    pub(super) fn on_rename(
        &mut self,
        action: &ThreadRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = action.0.clone();
        let title = self.thread_title(&thread, cx).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(&title, window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_rename(window, cx),
                InputEvent::Blur => this.cancel_rename(cx),
                _ => {}
            },
        );
        self.renaming = Some(RenameState {
            thread,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    pub(super) fn on_fork(
        &mut self,
        action: &ThreadFork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&action.0.host) else {
            return;
        };
        let id = action.0.session_id.clone();
        crate::chat::confirm_fork(crate::chat::ForkOf::Thread, window, cx, move |cx| {
            store.update(cx, |store, cx| store.fork_thread(id.clone(), cx));
        });
    }

    pub(super) fn is_renaming(&self, thread: &ThreadKey) -> bool {
        self.renaming
            .as_ref()
            .is_some_and(|rename| rename.thread == *thread)
    }

    pub(super) fn commit_rename(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.renaming.take() {
            let value = state.input.read(cx).value().to_string();
            if let Some(store) = self.store_of(&state.thread.host) {
                store.update(cx, |store, _cx| {
                    store.rename_session(state.thread.session_id, value);
                });
            }
            cx.notify();
        }
    }

    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn on_copy_path(
        &mut self,
        action: &ThreadCopyPath,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&action.0.host) else {
            return;
        };
        if let Some(meta) = store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .find(|m| m.id == action.0.session_id)
        {
            let path = meta.cwd.to_string_lossy().into_owned();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path));
        }
    }

    pub(super) fn prompt_export(
        &self,
        thread: &ThreadKey,
        format: ThreadExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let Some(cwd) = store
            .read(cx)
            .thread_meta(&thread.session_id)
            .map(|meta| meta.cwd.clone())
        else {
            return;
        };
        crate::thread_export::prompt_thread_export(
            store,
            thread.session_id.clone(),
            cwd,
            format,
            window,
            cx,
        );
    }

    pub(super) fn on_stop_watches(
        &mut self,
        action: &ThreadStopWatches,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(store) = self.store_of(&action.0.host) {
            store.update(cx, |store, _| {
                let session_id = action.0.session_id.clone();
                let watched = store.watched_threads(&session_id);
                store.stop_watching_threads(session_id, watched)
            });
        }
    }

    pub(super) fn settle_thread(
        &mut self,
        thread: &ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let id = thread.session_id.as_str();
        let pin = store
            .read(cx)
            .thread_meta(id)
            .filter(|meta| meta.pinned_at.is_some())
            .map(|meta| Command::PinSession {
                session_id: id.to_owned(),
                order_key: meta.pin_order.clone(),
            });
        let undo = std::iter::once(Command::UnsettleSession {
            session_id: id.to_owned(),
        })
        .chain(pin)
        .collect();
        self.perform_lifecycle(
            &thread.host,
            vec![Command::SettleSession {
                session_id: id.to_owned(),
            }],
            Some((UndoKind::Settle, undo)),
            window,
            cx,
        );
    }

    pub(super) fn perform_lifecycle(
        &mut self,
        host: &HostKey,
        commands: Vec<Command>,
        undo: Option<(UndoKind, Vec<Command>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(host) else {
            return;
        };
        let reopen = match commands.first() {
            Some(Command::ArchiveSession { session_id })
                if crate::shell::pane_shows(&store.read(cx).thread_key(session_id), cx) =>
            {
                Some(session_id.clone())
            }
            _ => None,
        };
        let host = host.clone();
        let sessions: Vec<String> = commands
            .iter()
            .filter_map(|command| command.session_id().map(str::to_owned))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            for command in commands {
                let settling = matches!(command, Command::SettleSession { .. });
                let pinning = matches!(command, Command::PinSession { .. });
                let swiped = match &command {
                    Command::SettleSession { session_id }
                    | Command::UnsettleSession { session_id } => Some(ThreadKey {
                        host: host.clone(),
                        session_id: session_id.clone(),
                    }),
                    _ => None,
                };
                let Ok(request) =
                    cx.update(|_, cx| store.update(cx, |store, cx| store.command(command, cx)))
                else {
                    return;
                };
                if let Err(error) = request.await {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.lifecycle_answered(&host, &sessions, false, cx);
                        if pinning {
                            this.reveal_pinned = None;
                        }
                        if let Some(thread) = swiped {
                            this.row_swipe_refused(&thread);
                        }
                        cx.notify();
                        let message = if settling && error.code == "thread_busy" {
                            tr_s!("sidebar.settle_refused")
                        } else {
                            error.message
                        };
                        window.push_notification(Notification::warning(message), cx)
                    });
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.lifecycle_answered(&host, &sessions, true, cx)
            });
            if let Some((kind, commands)) = undo {
                let _ = this.update_in(cx, |this, window, cx| {
                    let store = store.read(cx);
                    let harnesses = store
                        .sidebar_sessions()
                        .iter()
                        .filter(|meta| sessions.contains(&meta.id))
                        .map(|meta| store.harness_name_of(meta))
                        .collect();
                    this.push_lifecycle_undo(
                        kind,
                        UndoEntry {
                            host,
                            commands,
                            reopen,
                        },
                        harnesses,
                        window,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub(super) fn push_lifecycle_undo(
        &mut self,
        kind: UndoKind,
        entry: UndoEntry,
        harnesses: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = window.has_notification::<ThreadUndo>(cx);
        if !live
            || self
                .lifecycle_undo
                .as_ref()
                .is_none_or(|undo| undo.kind != kind)
        {
            self.lifecycle_undo = Some(LifecycleUndo {
                kind,
                entries: vec![],
                harnesses: vec![],
            });
        }
        let undo = self.lifecycle_undo.as_mut().unwrap();
        undo.entries.push(entry);
        for harness in harnesses {
            if !undo.harnesses.contains(&harness) {
                undo.harnesses.push(harness);
            }
        }
        let count = undo.entries.len();
        let named = if undo.harnesses.is_empty() {
            tr_s!("providers.harness.unnamed")
        } else {
            crate::i18n::join_list(&undo.harnesses)
        };
        let title = match (kind, count) {
            (UndoKind::DiscardDraft, 1) => tr!("sidebar.undo_draft_deleted_one"),
            (UndoKind::DiscardDraft, _) => {
                tr!("sidebar.undo_draft_deleted", count = count)
            }
            (UndoKind::Settle, 1) => tr!("sidebar.undo_settled_one", harness = named),
            (UndoKind::Unpin, 1) => tr!("sidebar.undo_unpinned_one"),
            (UndoKind::Archive, 1) => tr!("sidebar.undo_archived_one"),
            (UndoKind::Settle, _) => {
                tr!("sidebar.undo_settled", count = count, harnesses = named)
            }
            (UndoKind::Unpin, _) => tr!("sidebar.undo_unpinned", count = count),
            (UndoKind::Archive, _) => tr!("sidebar.undo_archived", count = count),
        }
        .into_owned();
        let weak = cx.entity().downgrade();
        window.push_notification(
            Notification::new()
                .id::<ThreadUndo>()
                .message(title)
                .action(move |_, window, cx| {
                    let weak = weak.clone();
                    let button = Button::new("undo-thread-lifecycle")
                        .small()
                        .label(tr!("sidebar.undo"))
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.undo_lifecycle(window, cx));
                        });
                    if crate::window_seam::window_is_compact(window, cx) {
                        button.ghost()
                    } else {
                        button.outline().when_some(
                            crate::widgets::kbd::Kbd::binding_for_action(
                                &ThreadUndo,
                                Some("TcodeShell"),
                                window,
                            ),
                            |button, kbd| button.child(kbd),
                        )
                    }
                })
                .autohide(true),
            cx,
        );
    }

    pub(crate) fn undo_lifecycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.has_notification::<ThreadUndo>(cx) {
            self.lifecycle_undo = None;
            return;
        }
        let Some(undo) = self.lifecycle_undo.take() else {
            return;
        };
        window.remove_notification::<ThreadUndo>(cx);
        let entries: Vec<_> = undo
            .entries
            .into_iter()
            .rev()
            .filter_map(|entry| Some((self.store_of(&entry.host)?, entry)))
            .collect();
        cx.spawn_in(window, async move |_, cx| {
            for (store, entry) in entries {
                for command in entry.commands {
                    let Ok(request) =
                        cx.update(|_, cx| store.update(cx, |store, cx| store.command(command, cx)))
                    else {
                        return;
                    };
                    if let Err(error) = request.await {
                        let _ = cx.update(|window, cx| {
                            window.notify_error(
                                tr!("sidebar.undo_failed", reason = error.message),
                                cx,
                            )
                        });
                        return;
                    }
                }
                if let Some(id) = entry.reopen {
                    store.update(cx, |store, cx| store.put_back_thread(id, cx));
                }
            }
        })
        .detach();
    }

    pub(super) fn discard_draft(
        &mut self,
        thread: &ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let session_id = thread.session_id.clone();
        let reopen = store
            .read(cx)
            .is_thread_open(&session_id)
            .then(|| session_id.clone());
        store.update(cx, |store, _| {
            store.delete_session(session_id.clone(), false)
        });
        self.push_lifecycle_undo(
            UndoKind::DiscardDraft,
            UndoEntry {
                host: thread.host.clone(),
                commands: vec![Command::RestoreDraft { session_id }],
                reopen,
            },
            Vec::new(),
            window,
            cx,
        );
    }

    pub(super) fn on_project_archive_all(
        &mut self,
        action: &ProjectArchiveAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&action.0.host) else {
            return;
        };
        let session_ids: Vec<String> = store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .filter(|meta| {
                meta.project_id.as_deref() == Some(action.0.project_id.as_str())
                    && meta.archived_at.is_none()
            })
            .map(|meta| meta.id.clone())
            .collect();
        if session_ids.is_empty() {
            return;
        }
        let count = session_ids.len();
        window.confirm_dialog(
            cx,
            crate::overlay::ConfirmSpec::new(
                tr!("sidebar.archive_all_title"),
                crate::i18n::counted(
                    "sidebar.archive_all_description_one",
                    "sidebar.archive_all_description",
                    count,
                ),
                tr!("sidebar.archive_all_action"),
                move |window, cx| {
                    let requests: Vec<_> = session_ids
                        .iter()
                        .map(|session_id| {
                            store.update(cx, |store, cx| {
                                store.command(
                                    Command::ArchiveSession {
                                        session_id: session_id.clone(),
                                    },
                                    cx,
                                )
                            })
                        })
                        .collect();
                    window
                        .spawn(cx, async move |cx| {
                            let mut refused: Vec<(String, usize)> = Vec::new();
                            for request in requests {
                                if let Err(error) = request.await {
                                    match refused
                                        .iter_mut()
                                        .find(|(reason, _)| *reason == error.message)
                                    {
                                        Some((_, count)) => *count += 1,
                                        None => refused.push((error.message, 1)),
                                    }
                                }
                            }
                            let _ = cx.update(|window, cx| {
                                for (reason, count) in refused {
                                    window.push_notification(
                                        Notification::warning(tr!(
                                            if count == 1 {
                                                "sidebar.archive_all_refused_one"
                                            } else {
                                                "sidebar.archive_all_refused"
                                            },
                                            count = count,
                                            reason = reason
                                        )),
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    true
                },
            ),
        );
    }

    pub(super) fn on_project_delete(
        &mut self,
        action: &ProjectDelete,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(store) = self.store_of(&action.0.host) {
            confirm_remove_project(store, action.0.project_id.clone(), window, cx);
        }
    }

    pub(super) fn share_target(
        &self,
        host: &HostKey,
        project_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<ShareTarget> {
        let project_id = project_id?;
        let store = self.store_of(host)?;
        let project_name = store.read(cx).project(project_id)?.name.clone();
        Some(ShareTarget {
            spaces: spaces::for_store(&store, cx)?,
            host: host.clone(),
            project_id: project_id.to_owned(),
            project_name,
        })
    }

    pub(super) fn shared_badge(
        &self,
        project: &ProjectKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let names = self
            .store_of(&project.host)
            .and_then(|store| spaces::for_store(&store, cx))
            .map(|spaces| spaces.read(cx).sharing(&project.project_id))
            .filter(|names| !names.is_empty());
        let name = self.name(&project.host, &project.project_id);
        crate::motion::fade_opt(
            ss!("shared-badge-{name}"),
            names,
            window,
            cx,
            |names, _, cx| spaces::shared_badge(&name, names, cx).into_any_element(),
        )
    }

    pub(super) fn on_toggle_share(
        &mut self,
        action: &spaces::ToggleShare,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stores: Vec<_> = self.hosts.iter().map(|host| host.store.clone()).collect();
        let spaces = stores.iter().find_map(|store| {
            spaces::for_store(store, cx).filter(|spaces| {
                spaces
                    .read(cx)
                    .spaces()
                    .iter()
                    .any(|space| space.id == action.space_id)
            })
        });
        if let Some(spaces) = spaces {
            spaces::toggle_share(&spaces, action, window, cx);
        }
    }

    pub(super) fn archive_thread(
        &mut self,
        thread: &ThreadKey,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let sidebar = cx.entity().downgrade();
        let commands = |session_id: &str| {
            (
                vec![Command::ArchiveSession {
                    session_id: session_id.to_owned(),
                }],
                Some((
                    UndoKind::Archive,
                    vec![Command::UnarchiveSession {
                        session_id: session_id.to_owned(),
                    }],
                )),
            )
        };
        if store.read(cx).settings().skip_delete_confirmation {
            let (archive, undo) = commands(&thread.session_id);
            self.perform_lifecycle(&thread.host, archive, undo, window, cx);
            return;
        }
        let title = title.to_string();
        let thread = thread.clone();
        window.confirm_dialog(
            cx,
            crate::overlay::ConfirmSpec::new(
                tr!("sidebar.archive_title"),
                tr!("sidebar.archive_description", title = title),
                tr!("sidebar.archive_action"),
                move |window, cx| {
                    let _ = sidebar.update(cx, |this, cx| {
                        let (archive, undo) = commands(&thread.session_id);
                        this.perform_lifecycle(&thread.host, archive, undo, window, cx)
                    });
                    true
                },
            ),
        );
    }

    pub(super) fn delete_thread(
        &mut self,
        thread: &ThreadKey,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let session_id = thread.session_id.clone();
        let draft = store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .any(|meta| meta.id == session_id && meta.draft_text.is_some());
        if draft {
            self.discard_draft(thread, window, cx);
            return;
        }
        let skip = store.read(cx).settings().skip_delete_confirmation;
        if skip {
            proceed_delete(store, session_id, window, cx);
            return;
        }
        confirm_delete(
            store,
            session_id,
            title.to_string(),
            tr!("sidebar.delete_action").into(),
            window,
            cx,
        );
    }
}
