use super::compact::back_button;
use super::*;

impl AppShell {
    fn hosts_body(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let pairing = self.destination(cx) == Destination::Pair;
        let fade = crate::motion::CrossFade::new("hosts-body", usize::from(pairing), 2, window, cx);
        let layers: Vec<(usize, Widget)> = (0..2)
            .filter(|layer| fade.shows(*layer))
            .map(|layer| {
                let surface = self.hosts_surface(layer == 1, window, cx);
                (layer, vstack().fill().child(surface).widget())
            })
            .collect();
        fade.fill()
            .render(layers)
            .grow_min_h()
            .fill_width()
            .widget()
    }

    pub(super) fn hosts_surface(
        &mut self,
        pairing: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let hosts = self.hosts.clone();
        hosts.update(cx, |panel, cx| {
            if pairing {
                panel.render_pair(window, cx)
            } else {
                panel.render_hosts(window, cx)
            }
        })
    }

    fn render_hosts_header(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let pairing = self.destination(cx) == Destination::Pair;
        let title: SmolStr = if pairing {
            tr!("hosts.pair.page_title").into()
        } else {
            tr!("hosts.title").into()
        };
        let gap = cx.theme().tokens.spacing.xs;
        let back = crate::motion::shown_if("hosts-back-shown", pairing, window, cx).map(|shown| {
            shown.fold_across_gap(
                gap,
                back_button("hosts-back", Destination::Hosts.back_label())
                    .dbg("hosts-back")
                    .on_activate(cx.handler(|this, _, _, cx| {
                        this.window_state
                            .update(cx, |state, cx| state.close_pair(cx));
                    })),
            )
        });
        let title = block().grow_min().child(crate::motion::cross_fade(
            "hosts-title",
            title,
            window,
            cx,
            |title, _, cx| crate::material::bar_title(title.clone(), cx).widget(),
        ));
        let actions = (!pairing)
            .then(|| self.hosts.update(cx, |panel, cx| panel.header_actions(cx)))
            .flatten();
        crate::settings_rows::content_header(
            "hosts-header",
            kids!(hstack().grow_min().gap(gap), ..back, title, ..actions),
            "hosts-close",
            tr!("hosts.close"),
            &self.window_state,
            cx,
        )
        .widget()
    }

    fn render_page_dialog(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let sidebar = self.sidebar.clone();
        let (route, dialog) = self.window_state.update(cx, |state, cx| {
            let route = state.route();
            let page = (route != Route::Chat).then_some(route);
            let state_handle = cx.owner();
            crate::overlay::PageDialog::sample(
                &mut state.page_dialog,
                page,
                sidebar.read(cx).page_origin(route),
                window,
                cx,
                move |cx| {
                    state_handle.update(cx, |state, cx| state.back(cx));
                },
            )
        })?;
        Some(
            match route {
                Route::Usage => dialog
                    .page_size(840., 880.)
                    .children(self.usage_page(window, cx)),
                Route::Settings => {
                    let page = self.settings_link(cx)?.settings_page.clone();
                    dialog.page_size(960., 680.).child(kids!(
                        vstack()
                            .fill()
                            .dbg("settings-route")
                            .background(crate::material::content_surface(cx)),
                        crate::settings_page::popup_header(&page, cx),
                        crate::settings_page::machine_body(&page, page.clone(), window, cx)
                    ))
                }
                Route::Hosts => {
                    let header = self.render_hosts_header(window, cx);
                    let body = self.hosts_body(window, cx);
                    dialog.page_size(560., 480.).child(kids!(
                        vstack()
                            .fill()
                            .dbg("hosts-route")
                            .background(crate::material::content_surface(cx)),
                        header,
                        body
                    ))
                }
                Route::Chat => unreachable!("chat is the workspace"),
            }
            .widget(),
        )
    }

    pub(super) fn render_wide(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let attached = self.column.is_some();
        let frame = self.attachments.sample("attachments", attached, window, cx);
        let layers: Vec<_> = frame
            .scenes()
            .map(|scene| {
                if *scene == attached {
                    self.render_workspace(window, cx)
                } else {
                    crate::scene::block().widget()
                }
            })
            .collect();
        frame.render(layers).widget()
    }

    fn render_workspace(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        if self.column.is_none() {
            let page = match self.destination(cx) {
                Destination::Pair => self.render_pair_page(window, cx),
                Destination::Hosts => self.render_hosts_page(window, cx),
                _ => self.render_threads_page(window, cx),
            };
            return block()
                .id("app-shell")
                .fill()
                .background(cx.theme().background)
                .fg(cx)
                .child(vstack().id("hosts").fill().child(page))
                .widget();
        }
        if let Some(column) = &self.column
            && column.sidebar_overlay_visible
        {
            let bounds = fuju::Rect {
                width: column.sidebar_width.get(),
                ..window.viewport_size().into()
            };
            self.update_sidebar_overlay(bounds, window, cx);
        }
        let page = self.render_page_dialog(window, cx);
        let palette_open = self.window_state.read(cx).palette_mounted();
        let fullscreen = window.is_fullscreen();
        let collapsed = DevicePreferences::sidebar_collapsed(cx);
        let column = self.column.as_mut().expect("checked above");
        if !collapsed || page.is_some() {
            column.sidebar_overlay_visible = false;
        }
        for pane in column.all_panes(cx) {
            ThreadPanel::sync_preview(&pane, cx);
        }
        let split = column.split.clone();
        let glide = column.panel_glide.sample(
            &[
                crate::motion::resize_glide::Panel::sized(column.sidebar_width.get(), !collapsed)
                    .kept(),
                crate::motion::resize_glide::Panel::flex(true),
            ],
            true,
            &split,
            window,
            cx,
        );

        let chat_panel = Pane::new(
            glide.range(1, crate::widgets::split::MIN_PANE..f32::MAX),
            glide.hold(
                1,
                self.layout_part("chat", self.render_chat_column(collapsed, window, cx)),
            ),
        );
        let column = self.column.as_ref().expect("checked above");
        let remembered_sidebar = column.sidebar_width.clone();
        let sidebar = block()
            .id("sidebar-focus-scope")
            .focus_target(&column.sidebar_focus)
            .fill()
            .child(self.layout_part("sidebar", block().fill().child(self.sidebar.clone())));
        let overlay_width = column.sidebar_width.get();
        let overlay_visible = column.sidebar_overlay_visible;
        let palette = self.palette.clone();
        let sidebar_docked = glide.shows(0);
        let overlay_visible = overlay_visible && !sidebar_docked;
        let (docked_sidebar, overlay_sidebar) = match sidebar_docked {
            true => (Some(sidebar), None),
            false => (None, Some(sidebar)),
        };
        let overlay_in = crate::motion::step(
            "sidebar-hover-overlay-in",
            if overlay_visible { 1. } else { 0. },
            window,
            cx,
        );
        let overlay_leaving = !overlay_visible && overlay_in > 0. && collapsed;
        let workspace = kids!(
            self.sidebar_overlay_presence(overlay_width,cx),
            Split::new("workspace-panels",crate::scene::Axis::Horizontal,&split,
                Pane::new(glide.range(0,SIDEBAR_MIN_WIDTH..380.),
                    docked_sidebar.map(|sidebar|glide.hold(0,sidebar))).preferred(overlay_width),
                Some(chat_panel))
                .on_reset(move |state,cx|{
                    if !collapsed{state.update(cx,|state,cx|state.set(0,SIDEBAR_WIDTH,cx));}
                })
                .on_resize(move |state,cx|{
                    if !collapsed && let Some(size)=state.read(cx).sizes().first(){remembered_sidebar.set(*size);}
                }),
            if collapsed => block().absolute().left(0.).top(0.).width(SIDEBAR_HOVER_EDGE).fill_height().on_input(false, |_,_,_,_|{})
        )
        .when_some(
            overlay_sidebar.filter(|_| overlay_visible || overlay_leaving),
            |this, sidebar| {
                this.child(kids!(crate::material::floating_panel(
                            block().id("sidebar-hover-overlay"),
                            crate::material::Side::Left,
                            cx,
                        )
                        .dbg("sidebar-hover-overlay")
                        .absolute()
                        .left(0. - overlay_width * (1. - overlay_in))
                        .top(0.0)
                        .fill_height()
                        .width(overlay_width).intercept_pointer()
                        , sidebar, if overlay_leaving => crate::motion::shield()))
            },
        )
        .widget();

        kids!(
            block().fill(),
            kids!(self.shell_root(fullscreen, cx), block()
                    .id("workspace")
                    .grow()
                    .full_min_h()
                    .clip()
                    .dbg("chat-route")
                    .child(workspace), if palette_open => palette),
            ..page
        )
        .widget()
    }

    fn shell_root(&self, fullscreen: bool, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        Self::bind_shell_actions(
            block()
                .id("app-shell")
                .fill()
                .when(fullscreen, |this| {
                    this.background(crate::material::opaque_canvas(cx))
                })
                .fg(cx),
            cx,
        )
    }

    fn sidebar_overlay_presence(&self, width: f32, cx: &ModelCx<Self>) -> crate::scene::Block {
        let shell = cx.weak();
        let update = move |bounds: fuju::Rect,
                           inside: Option<bool>,
                           window: &mut Surface,
                           cx: &mut ClientUi| {
            let _ = shell.update(cx, |shell, cx| {
                if let (Some(presence), Some(column)) = (inside, &mut shell.column) {
                    column.sidebar_pointer_in_window = presence;
                }
                shell.update_sidebar_overlay(fuju::Rect { width, ..bounds }, window, cx);
            });
        };
        let on_move = update.clone();
        let on_exit = update.clone();
        block()
            .fill()
            .on_input(true, move |event, info, window, cx| {
                if matches!(
                    event,
                    fuju::Event::PointerMove(_)
                        | fuju::Event::Drag {
                            phase: fuju::DragPhase::Over | fuju::DragPhase::Enter,
                            ..
                        }
                ) {
                    on_move(info.bounds, Some(true), window, cx);
                }
            })
            .on_input(false, move |event, info, window, cx| {
                if matches!(
                    event,
                    fuju::Event::Hover(false)
                        | fuju::Event::Drag {
                            phase: fuju::DragPhase::Leave,
                            ..
                        }
                ) {
                    on_exit(info.bounds, Some(false), window, cx);
                }
            })
            .on_layout(move |bounds, w, cx| update(bounds, None, w, cx))
    }

    pub(super) fn update_sidebar_overlay(
        &mut self,
        bounds: fuju::Rect,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let held = self.sidebar.read(cx).holds_overlay(cx);
        let Some(column) = &mut self.column else {
            return;
        };
        let pointer = column.sidebar_pointer_in_window && !window.last_input_was_touch();
        let visible = DevicePreferences::sidebar_collapsed(cx)
            && self.window_state.read(cx).route() == Route::Chat
            && ((pointer
                && fuju::Rect {
                    width: SIDEBAR_HOVER_EDGE,
                    ..bounds
                }
                .contains(window.mouse_position()))
                || (column.sidebar_overlay_visible
                    && ((pointer && bounds.contains(window.mouse_position()))
                        || held
                        || column.sidebar_focus.contains_focused(window, cx))));
        if column.sidebar_overlay_visible != visible {
            column.sidebar_overlay_visible = visible;
            cx.changed();
        }
    }
}
