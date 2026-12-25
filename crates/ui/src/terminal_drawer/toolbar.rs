use super::*;

struct TerminalTab {
    id: u64,
    label: String,
    exited: bool,
    exit_code: Option<i32>,
    by_model: bool,
    bell: bool,
}

impl TerminalDrawer {
    pub(super) fn render_header(
        &self,
        terminals: &[(u64, Rc<crate::store::ClientTerminal>)],
        active_id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_base::Toolbar {
        let status = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx);
        let tabs = terminals
            .iter()
            .map(|(id, terminal)| {
                terminal.watch_label(cx);
                let told =
                    status.and_then(|status| status.terminals.iter().find(|tab| tab.id == *id));
                TerminalTab {
                    id: *id,
                    label: terminal.label(),
                    exited: terminal.exited(),
                    exit_code: told.and_then(|told| told.exit_code),
                    by_model: told.is_some_and(|told| told.by_model),
                    bell: self.bell_tabs.contains(id),
                }
            })
            .collect::<Vec<_>>();
        let compact = crate::window_seam::window_is_compact(window, cx);
        let tab_strip = self.render_tab_strip(&tabs, active_id, compact, cx);
        self.render_toolbar(tab_strip, &tabs, active_id, compact, window, cx)
    }

    fn render_tab_strip(
        &self,
        tabs: &[TerminalTab],
        active_id: Option<u64>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> TabBar {
        let mut tab_strip = TabBar::new("terminal-tab-list")
            .underline()
            .hairline(false)
            .compact(compact)
            .label_max_w(px(160.))
            .aria_label(t!("tabs"))
            .grow_min()
            .mb(px(-1.));
        for tab in tabs {
            let (id, label) = (tab.id, &tab.label);
            let (exit_code, by_model) = (tab.exit_code, tab.by_model);
            let selected = active_id == Some(id);
            let close_id = id;
            tab_strip = tab_strip.item(
                TabItem::new(("terminal-tab", id), label.clone())
                    .aria_label(by_model.then(|| ss!("{label} · {}", t!("by_model"))))
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.activate_terminal_for(
                                this.session_id.clone().unwrap_or_default(),
                                id,
                            )
                        });
                    }))
                    .when_some(exit_code, |item, code| {
                        item.marks(move |_, cx| {
                            div()
                                .dbg(format!("terminal-tab-exit-{id}"))
                                .flex_none()
                                .text_token(&cx.theme().tokens.typography.xs)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr!("tools.exit_code", code = code))
                                .into_any_element()
                        })
                    })
                    .when(by_model, |item| {
                        item.outline(crate::material::StatusTone::Info.mark(cx))
                            .tooltip(t!("by_model").into())
                    })
                    .trailing({
                        let drawer = cx.entity().downgrade();
                        let bell = tab.bell;
                        move |window, cx| {
                            let drawer = drawer.clone();
                            kids!(
                                h_flex(),
                                ..crate::motion::shown_if(("terminal-bell", id), bell, window, cx,)
                                    .map(|shown| {
                                        shown.fold_across(
                                            div()
                                                .pr(cx.theme().tokens.spacing.xxs)
                                                .text_token(&cx.theme().tokens.typography.xs)
                                                .text_color(
                                                    crate::material::StatusTone::Warning.mark(cx),
                                                )
                                                .child("●"),
                                        )
                                    }),
                                Button::new(("terminal-tab-close", close_id))
                                    .ghost_compact()
                                    .xsmall()
                                    .icon(crate::muted_icon(IconName::Close, cx))
                                    .tooltip(t!("close_tab"))
                                    .on_click(move |_, _, cx| {
                                        _ = drawer.update(cx, |this, cx| {
                                            this.workspace_store.update(cx, |store, cx| {
                                                store.close_terminal_for(
                                                    this.session_id.clone().unwrap_or_default(),
                                                    close_id,
                                                    cx,
                                                )
                                            });
                                        });
                                    })
                            )
                            .into_any_element()
                        }
                    })
                    .context_menu({
                        let can_split = self
                            .workspace_store
                            .read(cx)
                            .session_status_for(self.session_id.as_deref(), cx)
                            .is_some_and(|status| status.terminal_split_available);
                        move |menu, _, _| {
                            let item = |kind| TerminalTabMenu { id, kind };
                            menu.when(by_model, |menu| menu.label(ts!("by_model")).separator())
                                .menu(ts!("restart"), item(TerminalTabMenuKind::Restart))
                                .menu_with_enable(
                                    ts!("split_horizontal"),
                                    item(TerminalTabMenuKind::SplitHorizontal),
                                    can_split,
                                )
                                .menu_with_enable(
                                    ts!("split_vertical"),
                                    item(TerminalTabMenuKind::SplitVertical),
                                    can_split,
                                )
                                .separator()
                                .menu(ts!("close_tab"), item(TerminalTabMenuKind::Close))
                        }
                    }),
            );
        }
        tab_strip
    }

    fn render_toolbar(
        &self,
        tab_strip: TabBar,
        tabs: &[TerminalTab],
        active_id: Option<u64>,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_base::Toolbar {
        let at_limit = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| status.terminal_limit_reached);
        let can_split = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| status.terminal_split_available);
        let active_exited = tabs
            .iter()
            .any(|tab| Some(tab.id) == active_id && tab.exited);
        let new_tooltip = if at_limit {
            t!("max_reached", count = MAX_TERMINALS_PER_SESSION)
        } else {
            t!("new")
        };
        let mut header = material::bar_divider_below(
            material::bar("terminal-toolbar", material::Bar::Toolbar, compact, cx),
            cx,
        )
        .child(tab_strip);
        if compact {
            header = kids!(
                header,
                material::toolbar_icon_button("terminal-new", IconName::Plus, new_tooltip, true,)
                    .flex_none()
                    .disabled(at_limit)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.new_terminal_for(this.session_id.clone().unwrap_or_default())
                        });
                    })),
                material::toolbar_icon_button(
                    "terminal-overflow",
                    IconName::Ellipsis,
                    tr!("mobile.more_actions"),
                    true,
                )
                .flex_none()
                .dropdown_menu(move |menu, _, _| {
                    menu.menu_with_enable(
                        ts!("split_horizontal"),
                        TerminalOverflow::SplitHorizontal,
                        can_split,
                    )
                    .menu_with_enable(
                        ts!("split_vertical"),
                        TerminalOverflow::SplitVertical,
                        can_split,
                    )
                    .menu_with_enable(ts!("restart"), TerminalOverflow::Restart, active_exited)
                    .separator()
                    .menu(ts!("close"), TerminalOverflow::Close)
                })
            );
        } else {
            let gap = cx.theme().tokens.spacing.xs;
            let restart =
                crate::motion::shown_if("terminal-restart-shown", active_exited, window, cx);
            header = kids!(
                header.when_some(restart, |this, shown| {
                    this.child(
                        shown.fold_across_gap(
                            gap,
                            Button::new("terminal-restart")
                                .flex_none()
                                .ghost_sm()
                                .label(t!("restart"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workspace_store.update(cx, |store, cx| {
                                        store.restart_active_terminal_for(
                                            this.session_id.clone().unwrap_or_default(),
                                            cx,
                                        )
                                    });
                                })),
                        ),
                    )
                }),
                Button::new("terminal-split-horizontal")
                    .flex_none()
                    .ghost_sm_compact()
                    .label("↔")
                    .disabled(!can_split)
                    .tooltip(t!("split_horizontal"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.split_terminal_for(
                                this.session_id.clone().unwrap_or_default(),
                                TerminalSplitDirection::Horizontal,
                            )
                        });
                    })),
                Button::new("terminal-split-vertical")
                    .flex_none()
                    .ghost_sm_compact()
                    .label("↕")
                    .disabled(!can_split)
                    .tooltip(t!("split_vertical"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.split_terminal_for(
                                this.session_id.clone().unwrap_or_default(),
                                TerminalSplitDirection::Vertical,
                            )
                        });
                    })),
                Button::new("terminal-new")
                    .flex_none()
                    .ghost_sm_compact()
                    .label("+")
                    .disabled(at_limit)
                    .tooltip(new_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workspace_store.update(cx, |store, _cx| {
                            store.new_terminal_for(this.session_id.clone().unwrap_or_default())
                        });
                    })),
                material::toolbar_icon_button(
                    "terminal-close-drawer",
                    IconName::Close,
                    t!("close"),
                    false,
                )
                .flex_none()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.workspace_store.update(cx, |store, cx| {
                        store.close_terminal_panel_for(
                            this.session_id.clone().unwrap_or_default(),
                            cx,
                        )
                    });
                }))
            );
        }
        header
    }
}
