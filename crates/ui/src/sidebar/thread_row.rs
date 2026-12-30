use super::*;

crate::tr_scope!("sidebar.");
fn open_beside_menu(
    menu: crate::widgets::menu::PopupMenu,
    id: &ThreadKey,
    separator: bool,
    window: &Window,
    cx: &App,
) -> crate::widgets::menu::PopupMenu {
    let open_beside = crate::shell::pane_controls(window, cx)
        .map(|panes| panes.split_right || crate::shell::shown_in_pane(id, cx));
    menu.when_some(open_beside, |menu, enabled| {
        let menu = menu.menu_with_enable(
            tr_s!("panes.open_beside"),
            crate::panes::OpenInNewPane(id.clone()),
            enabled,
        );
        if separator { menu.separator() } else { menu }
    })
}

impl SessionsSidebar {
    pub(crate) fn set_shown(this: &Entity<Self>, shown: ShownThreads, cx: &mut App) {
        if this.read(cx).shown != shown {
            this.update(cx, |sidebar, cx| {
                sidebar.shown = shown;
                cx.notify();
            });
        }
    }

    pub(crate) fn hovered_thread(&self) -> Option<ThreadKey> {
        let row = self.hover.hovered()?;
        let thread = row
            .strip_prefix("flat-thread-")
            .or_else(|| row.strip_prefix("thread-"))?;
        self.thread_named(thread)
    }

    pub(super) fn pane_glyph(
        &self,
        state: &ThreadRowState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyElement> {
        let row = &state.thread;
        let map = self.shown.cells(row).next().map(|_| self.shown.map.clone());
        let id = ss!("pane-glyph-{}", state.name);
        let shown = crate::motion::shown(id.clone(), map, window, cx)?;
        let (filled, other) = {
            let theme = cx.theme();
            (
                theme.sidebar_foreground,
                theme.muted_foreground.opacity(0.35),
            )
        };
        let mut glyph = div()
            .relative()
            .flex_none()
            .w(px(GLYPH_WIDTH))
            .h(px(GLYPH_HEIGHT));
        for cell in shown.value.iter() {
            let fill = crate::motion::step(
                (id.clone(), format!("cell-{}", cell.pane.as_u64())),
                if cell.row.as_ref() == Some(row) {
                    filled
                } else {
                    other
                },
                window,
                cx,
            );
            let edge = |share: f32, length: f32| (share * length * 2.).round() / 2.;
            let rect = cell.rect;
            let left = edge(rect.origin.x, GLYPH_WIDTH) + 0.5;
            let right = edge(rect.origin.x + rect.size.width, GLYPH_WIDTH) - 0.5;
            let top = edge(rect.origin.y, GLYPH_HEIGHT) + 0.5;
            let bottom = edge(rect.origin.y + rect.size.height, GLYPH_HEIGHT) - 0.5;
            glyph = glyph.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px((right - left).max(0.)))
                    .h(px((bottom - top).max(0.)))
                    .rounded(px(1.))
                    .bg(fill),
            );
        }
        Some(shown.fold_across_gap(ROW_GAP, glyph))
    }

    pub(super) fn current_row(&self, cx: &App) -> Option<ThreadKey> {
        let thread = crate::shell::current_thread(cx)?;
        let store = self.store_of(&thread.host)?;
        let session_id = store.read(cx).roster_row(&thread.session_id);
        Some(ThreadKey {
            host: thread.host,
            session_id,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn thread_clickable_row(
        &self,
        base: gpui::Div,
        meta: &SessionMeta,
        state: &ThreadRowState,
        light: RowLight,
        pinned: bool,
        details: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> crate::material::Clickable<gpui::Div> {
        let thread = state.thread.clone();
        let row_id = ss!("{}-row", state.row_key);
        let fill = crate::motion::step(
            (row_id.clone(), "selected-fill"),
            row::row_fill(light, pinned, cx),
            window,
            cx,
        );
        let places: Vec<_> = self
            .shown
            .cells(&state.thread)
            .map(MapCell::place)
            .collect();
        let head = if places.is_empty() {
            t!("thread", title = meta.title.clone())
        } else {
            t!(
                "thread_in_pane",
                title = meta.title.clone(),
                place = crate::i18n::join_list(places)
            )
        }
        .into_owned();
        let label = if details.is_empty() {
            head
        } else {
            crate::i18n::join_list(std::iter::once(head).chain(details))
        };
        let row =
            crate::material::accessible_clickable(base.bg(fill), row_id, Role::Button, label, cx)
                .text_body(false, cx)
                .aria_selected(light == RowLight::Current)
                .dbg(format!("sidebar-thread-{}", state.name))
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if this.is_renaming(&thread) {
                            return;
                        }
                        if event.modifiers().alt && !this.compact(cx) {
                            window.dispatch_action(
                                Box::new(crate::panes::OpenInNewPane(thread.clone())),
                                cx,
                            );
                            return;
                        }
                        let Some(store) = this.store_of(&thread.host) else {
                            return;
                        };
                        this.compact_model_dirty = true;
                        store.update(cx, |store, cx| {
                            store.show_thread(thread.session_id.clone(), cx);
                        });
                        cx.notify();
                    }),
                );
        let row = self.track_hover(row, &state.row_key);
        let row = match self
            .dragged_thread(meta, state, cx)
            .filter(|_| !self.compact(cx))
        {
            Some(dragged) => Self::drag_source(row, dragged, cx),
            None => row,
        };
        row.when(state.waiting_for_approval, |row| {
            row.with_text_tooltip(t!("waiting_approval_tooltip"))
        })
        .when(
            state.waiting_for_input && !state.waiting_for_approval,
            |row| row.with_text_tooltip(t!("waiting_input_tooltip")),
        )
    }

    pub(super) fn rename_input(
        &self,
        input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .grow_min()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.cancel_rename(cx)))
            .child(Input::new(input))
    }

    pub(super) fn thread_title_or_input(
        &self,
        meta: &SessionMeta,
        state: &ThreadRowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let title = if let Some(input) = &state.renaming {
            self.rename_input(input, cx).into_any_element()
        } else {
            sidebar_label(meta.title.clone())
                .flex_auto()
                .text_body(false, cx)
                .text_color(if meta.is_settled() {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().sidebar_foreground
                })
                .into_any_element()
        };
        h_flex()
            .flex_auto()
            .min_w_0()
            .gap(px(6.))
            .child(title)
            .when_some(
                Self::fading_spinner(
                    format!("title-spinner-{}", state.row_key),
                    state.title_generating,
                    window,
                    cx,
                ),
                |row, spinner| row.child(spinner),
            )
    }

    pub(super) fn fading_spinner(
        id: String,
        spinning: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyElement> {
        crate::motion::fade_if(id, spinning, window, cx, |_, cx| {
            Spinner::new().color(cx.theme().muted_foreground)
        })
    }

    pub(super) fn follow_up_glyph(
        meta: &SessionMeta,
        name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyElement> {
        let shown = crate::motion::shown_if(
            ss!("follow-up-shown-{name}"),
            meta.follow_up.is_some(),
            window,
            cx,
        )?;
        Some(
            shown.fold_across_gap(
                ROW_GAP,
                div()
                    .id(ss!("follow-up-{name}"))
                    .flex_none()
                    .child(crate::muted_icon(IconName::Bell, cx))
                    .with_text_tooltip(tr!("control.follow_up.marker")),
            ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn pr_badge(
        store: &Entity<WorkspaceStore>,
        meta: &SessionMeta,
        name: &str,
        show: bool,
        gap: gpui::Pixels,
        slot: &'static str,
        quiet: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyElement> {
        let links = show
            .then(|| meta.pull_requests.clone())
            .filter(|links| crate::pull_requests::badge_label(links, cx).is_some());
        let shown = crate::motion::shown(ss!("{slot}-{name}"), links, window, cx)?;
        let badge =
            crate::pull_requests::sidebar_badge(&shown.value, &meta.id, store.clone(), quiet, cx)?;
        Some(shown.fold_across_gap(gap, badge))
    }

    pub(super) fn pin_glyph(
        &self,
        meta: &SessionMeta,
        state: &ThreadRowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if meta.pinned_at.is_none() || meta.is_settled() {
            return None;
        }
        let thread = state.thread.clone();
        let label = t!("unpin_tooltip");
        let button_id = gpui::ElementId::from(ss!("unpin-thread-{}", state.name));
        let (focus, focused) =
            crate::motion::focus_ring::focus_reveal(&button_id, true, window, cx);
        let hover = self.hover_progress(&state.row_key, window, cx).max(focused);
        Some(kids!(
            div().relative().flex_none().size(px(20.)).center(),
            div()
                .opacity(1. - hover)
                .child(crate::muted_icon(IconName::Pin, cx)),
            Button::new(button_id)
                .track_focus(&focus)
                .ghost_xs()
                .icon(crate::muted_icon(IconName::PinOff, cx))
                .aria_tooltip(label)
                .cursor_default()
                .absolute()
                .top_0()
                .left_0()
                .opacity(hover)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.unpin_thread(&thread, window, cx);
                }))
        ))
    }

    pub(super) fn status_dot(
        name: &str,
        show_unread: bool,
        renaming: bool,
        status: Option<(gpui::Hsla, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let dot = (!renaming)
            .then(|| show_unread.then(|| (cx.theme().primary, false)).or(status))
            .flatten();
        faded_status(
            format!("status-dot-{name}"),
            dot,
            window,
            cx,
            |(color, breathes), _, _| row::lamp(*color, *breathes),
        )
    }

    pub(super) fn status_word(
        state: &ThreadRowState,
        status: Option<&row::RowStatus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let name = &state.name;
        let word = faded_status(
            format!("status-word-{name}"),
            status.map(|status| (SharedString::from(status.verb()), status.color(cx))),
            window,
            cx,
            |(label, color), _, cx| {
                div()
                    .clip_min()
                    .text_secondary(false, cx)
                    .text_color(*color)
                    .child(fade_text(label.clone()))
                    .into_any_element()
            },
        )?;
        let keeps = keeps_going(state, cx);
        Some(
            div()
                .id(ss!("thread-status-{name}"))
                .when_some(keeps, |word, keeps| word.with_text_tooltip(keeps))
                .when(state.failed && !state.waiting(), |word| {
                    word.with_text_tooltip(t!("failed_tooltip"))
                })
                .child(word),
        )
    }

    pub(super) fn thread_context_menu(
        &self,
        row: crate::material::Clickable<gpui::Div>,
        meta: &SessionMeta,
        state: &ThreadRowState,
        running: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let section = tcode_core::thread_sort::thread_section(meta);
        let settled = section == ThreadSection::Settled;
        let Some(store) = self.store_of(&state.thread.host) else {
            return row.into_any_element();
        };
        let project = meta.project_id.clone().map(|project_id| ProjectKey {
            host: state.thread.host.clone(),
            project_id,
        });
        let share = self.share_target(&state.thread.host, meta.project_id.as_deref(), cx);
        let full = store.read(cx).may_operate();
        let view_only = store.read(cx).view_only();
        let sidebar = cx.entity().downgrade();
        let thread = state.thread.clone();
        let can_fork = state.menu_can_fork;
        let is_worktree = state.is_worktree;
        let title_generating = state.title_generating;
        let settle_blocked = state.settle_blocked;
        let auto_settle_enabled = state.auto_settle_enabled;
        let follow_up = meta.follow_up.is_some();
        let parked = meta.parked_at.is_some();
        let watching = state.wakes.notify > 0;
        let hover = self.hover.clone();
        let row_key = state.row_key.clone();
        let draft = state.draft;
        let menu = row
            .context_menu(move |menu, window, cx| {
                let id = thread.clone();
                let project = project
                    .clone()
                    .and_then(|project| ProjectMenu::of(&store, project, share.clone(), cx));
                let in_project = |menu: crate::widgets::menu::PopupMenu, cx: &App| match project {
                    Some(project) => project.fold_into(menu, cx),
                    None => menu,
                };
                if draft {
                    let menu = open_beside_menu(menu, &id, false, window, cx).when(full, |menu| {
                        menu.menu_element(ThreadDelete(id.clone()), |_, cx| {
                            div()
                                .text_color(cx.theme().danger_foreground)
                                .child(fade_text(t!("ctx_delete")))
                        })
                    });
                    return in_project(menu, cx);
                }
                let copies = |menu: crate::widgets::menu::PopupMenu| {
                    menu.menu(ts!("ctx_copy_path"), ThreadCopyPath(id.clone()))
                        .menu(ts!("ctx_copy_id"), ThreadCopyId(id.clone()))
                        .separator()
                        .menu(ts!("ctx_export_jsonl"), ThreadExportJsonl(id.clone()))
                        .menu(ts!("ctx_export_markdown"), ThreadExportMarkdown(id.clone()))
                };
                if view_only {
                    let menu = copies(open_beside_menu(menu, &id, true, window, cx));
                    return in_project(menu, cx);
                }
                let moves = sidebar
                    .upgrade()
                    .filter(|_| !settled && full)
                    .and_then(|sidebar| sidebar.read(cx).move_bounds(&id, cx));
                let menu = open_beside_menu(menu, &id, true, window, cx)
                    .menu(ts!("ctx_rename"), ThreadRename(id.clone()))
                    .when(title_generating, |menu| {
                        menu.menu(ts!("ctx_stop_title"), ThreadStopTitle(id.clone()))
                    })
                    .when(!title_generating, |menu| {
                        menu.menu(
                            ts!("ctx_regenerate_title"),
                            ThreadRegenerateTitle(id.clone()),
                        )
                    })
                    .menu(ts!("ctx_mark_unread"), ThreadMarkUnread(id.clone()))
                    .separator()
                    .menu_boxed(
                        if section == ThreadSection::Pinned {
                            ts!("ctx_unpin")
                        } else {
                            ts!("ctx_pin")
                        },
                        if section == ThreadSection::Pinned {
                            Box::new(ThreadUnpin(id.clone())) as Box<dyn Action>
                        } else {
                            Box::new(ThreadPin(id.clone()))
                        },
                    )
                    .menu_with_enable_boxed(
                        if settled {
                            ts!("ctx_unsettle")
                        } else {
                            ts!("ctx_settle")
                        },
                        if settled {
                            Box::new(ThreadMakeActive(id.clone())) as Box<dyn Action>
                        } else {
                            Box::new(ThreadSettle(id.clone()))
                        },
                        settled || !settle_blocked,
                    )
                    .menu(
                        if follow_up {
                            tr!("control.follow_up.remove")
                        } else {
                            tr!("control.follow_up.add")
                        }
                        .into_owned(),
                        ThreadFollowUp(id.clone(), !follow_up),
                    )
                    .menu(
                        if parked {
                            tr!("control.follow_up.unpark")
                        } else {
                            tr!("control.follow_up.park")
                        }
                        .into_owned(),
                        ThreadPark(id.clone(), !parked),
                    )
                    .when(watching, |menu| {
                        menu.menu(ts!("ctx_stop_watches"), ThreadStopWatches(id.clone()))
                    })
                    .submenu_with_detail(
                        t!("ctx_auto_settle"),
                        Some(
                            if auto_settle_enabled {
                                t!("ctx_auto_settle_enabled")
                            } else {
                                t!("ctx_auto_settle_disabled")
                            }
                            .into(),
                        ),
                        |menu| {
                            menu.menu_with_check(
                                t!("ctx_auto_settle_enabled"),
                                auto_settle_enabled,
                                ThreadAutoSettle(id.clone(), true),
                            )
                            .menu_with_check(
                                t!("ctx_auto_settle_disabled"),
                                !auto_settle_enabled,
                                ThreadAutoSettle(id.clone(), false),
                            )
                        },
                    )
                    .submenu(ts!("ctx_reorder"), |menu| {
                        menu.when_some(moves, |menu, (up, down)| {
                            menu.menu_with_enable(
                                ts!("ctx_move_up"),
                                ThreadMove(id.clone(), false),
                                up,
                            )
                            .menu_with_enable(
                                ts!("ctx_move_down"),
                                ThreadMove(id.clone(), true),
                                down,
                            )
                        })
                        .when(compact, |menu| {
                            menu.menu(ts!("ctx_arrange"), ThreadArrange(id.clone()))
                        })
                    })
                    .separator()
                    .when(can_fork, |menu| {
                        menu.menu(ts!("ctx_fork"), ThreadFork(id.clone()))
                    })
                    .when(is_worktree, |menu| {
                        menu.menu(ts!("ctx_merge_worktree"), ThreadMergeWorktree(id.clone()))
                    })
                    .when(!is_worktree, |menu| {
                        menu.menu(ts!("ctx_move_thread"), ThreadMoveToProject(id.clone()))
                    })
                    .menu(
                        tr_s!("pull_requests.link_menu"),
                        ThreadLinkPullRequest(id.clone()),
                    )
                    .submenu(ts!("ctx_copy_export"), copies)
                    .separator()
                    .menu_with_enable(ts!("archive"), ThreadArchive(id.clone()), !running)
                    .when(full, |menu| {
                        menu.menu_element(ThreadDelete(id.clone()), |_, cx| {
                            div()
                                .text_color(cx.theme().danger_foreground)
                                .child(fade_text(t!("ctx_delete")))
                        })
                    });
                in_project(menu, cx)
            })
            .touch(compact);
        if compact {
            menu.into_any_element()
        } else {
            menu.reveals(&hover, row_key).into_any_element()
        }
    }

    pub(super) fn render_thread(
        &self,
        listed: &ListedThread,
        flags: &HashMap<String, ThreadFlags>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(store) = self.store_of(&listed.host) else {
            return crate::empty();
        };
        let meta = &listed.meta;
        let working = flags.get(&meta.id).is_some_and(|flags| flags.working);
        let state = self.thread_row_state(
            store.read(cx),
            listed,
            flags,
            format!("thread-{}", listed.name),
        );
        let light = self.shown.light(&state.thread);
        let name = state.name.clone();
        let is_worktree = state.is_worktree;
        let show_unread = state.show_unread;
        let status = row::RowStatus::of(&state, working);

        let row = self
            .thread_clickable_row(
                selectable_row(h_flex(), light == RowLight::Current, false, cx),
                meta,
                &state,
                light,
                false,
                Vec::new(),
                window,
                cx,
            )
            .pl(px(THREAD_INDENT))
            .children(Self::status_dot(
                &name,
                show_unread,
                state.renaming.is_some(),
                status
                    .as_ref()
                    .map(|status| (status.dot(cx), status.breathes())),
                window,
                cx,
            ));

        let row = if state.renaming.is_some() {
            row.child(self.thread_title_or_input(meta, &state, window, cx))
        } else {
            kids!(row, if is_worktree => Icon::empty().path("icons/git-branch.svg").muted_fg(cx), kids!(h_flex()
                    .grow_min(), self.thread_title_or_input(meta, &state, window, cx)
                            .flex_initial(), ..Self::status_word(&state, status.as_ref(), window, cx)
                            .map(|word| word.flex_shrink(1000.).clip_min().pl(ROW_GAP))), ..Self::follow_up_glyph(meta, &name, window, cx), ..self.pin_glyph(meta, &state, window, cx), ..Self::pr_badge(
                &store,
                meta,
                &name,
                state.renaming.is_none(),
                ROW_GAP,
                "pr-badge-row",
                false,
                window,
                cx,
            ), ..self.pane_glyph(&state, window, cx))
            .when_some(
                crate::motion::shown_if(ss!("thread-time-{name}"), !working, window, cx),
                |row, shown| {
                    let slot = self.render_flat_thread_right_slot(
                        meta,
                        &state,
                        project_view_timestamp(meta),
                        !state.settle_blocked,
                        window,
                        cx,
                    );
                    row.child(shown.fold_across_gap(
                        ROW_GAP,
                        div().flex_none().text_secondary(false, cx).child(slot),
                    ))
                },
            )
        };

        self.thread_context_menu(row, meta, &state, working, false, cx)
    }

    pub(super) fn render_flat_thread_right_slot(
        &self,
        meta: &SessionMeta,
        state: &ThreadRowState,
        timestamp: u64,
        offers_settle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let action_id = state.thread.clone();
        let row_key = state.row_key.as_str();
        let settled = meta.is_settled();
        let ago = self
            .store_of(&state.thread.host)
            .map(|store| humanize_ago(store.read(cx).host_now_secs(cx).saturating_sub(timestamp)));
        let discards = state.draft_kept;
        let view_only = self
            .store_of(&state.thread.host)
            .is_some_and(|store| store.read(cx).view_only());
        let action_on_hover =
            !view_only && (discards || (!state.draft && (settled || offers_settle)));
        let label = if discards {
            t!("delete_draft_tooltip")
        } else {
            t_if!(settled, "unsettle_tooltip", "settle_tooltip")
        };
        let button_id = gpui::ElementId::from(ss!("settle-flat-thread-{}", state.name));
        let (focus, focused) =
            crate::motion::focus_ring::focus_reveal(&button_id, true, window, cx);
        let hover = if action_on_hover {
            self.hover_progress(row_key, window, cx).max(focused)
        } else {
            0.
        };
        kids!(div()
        .relative()
        .flex_none()
        .h(px(20.))
        .min_w(px(20.)), h_flex()
                .h_full()
                .items_center()
                .whitespace_nowrap()
                .opacity(1. - hover)
                .children(ago.map(crate::widgets::fade_text)), if action_on_hover => Button::new(button_id)
                    .track_focus(&focus)
                    .ghost_xs()
                    .icon(
                        Icon::new(if discards {
                            IconName::Trash
                        } else if settled {
                            IconName::Undo2
                        } else {
                            IconName::CircleCheck
                        })
                        .muted_fg(cx),
                    )
                    .aria_label(label.clone())
                    .tooltip(label)
                    .cursor_default()
                    .absolute()
                    .right_0()
                    .top_0()
                    .opacity(hover)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if discards {
                            this.discard_draft(&action_id, window, cx);
                        } else if settled {
                            this.on_make_active(
                                &ThreadMakeActive(action_id.clone()),
                                window,
                                cx,
                            );
                        } else {
                            this.on_settle(&ThreadSettle(action_id.clone()), window, cx);
                        }
                    })))
    }

    pub(super) fn render_flat_thread(
        &self,
        listed: &ListedThread,
        flags: &HashMap<String, ThreadFlags>,
        project_name: Option<String>,
        host_name: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(store) = self.store_of(&listed.host) else {
            return crate::empty();
        };
        let meta = &listed.meta;
        let own_flags = flags.get(&meta.id);
        let working = own_flags.is_some_and(|flags| flags.working);
        let state = self.thread_row_state(
            store.read(cx),
            listed,
            flags,
            format!("flat-thread-{}", listed.name),
        );
        let light = self.shown.light(&state.thread);
        let shows = row::RowShows::of(
            store.read(cx),
            meta,
            &state,
            working,
            project_name.map(SharedString::from),
            host_name,
        );
        let time = self
            .render_flat_thread_right_slot(
                meta,
                &state,
                shown_timestamp(
                    meta,
                    own_flags.map(|flags| flags.standing).unwrap_or_default(),
                ),
                !state.settle_blocked,
                window,
                cx,
            )
            .into_any_element();
        let lines = self.row_lines(&store, meta, &state, &shows, time, false, window, cx);
        let row = self
            .thread_clickable_row(
                row::desktop_row_surface(light == RowLight::Current, cx),
                meta,
                &state,
                light,
                shows.pinned,
                shows.details(),
                window,
                cx,
            )
            .items_stretch()
            .justify_center()
            .child(lines);

        self.thread_context_menu(row, meta, &state, working, false, cx)
    }
}
