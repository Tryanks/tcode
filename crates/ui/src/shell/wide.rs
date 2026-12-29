use super::compact::back_button;
use super::*;

impl AppShell {
    fn hosts_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pairing = self.destination(cx) == Destination::Pair;
        let fade = crate::motion::CrossFade::new("hosts-body", usize::from(pairing), 2, window, cx);
        let layers: Vec<(usize, AnyElement)> = (0..2)
            .filter(|layer| fade.shows(*layer))
            .map(|layer| {
                let surface = self.hosts_surface(layer == 1, window, cx);
                (
                    layer,
                    v_flex().size_full().child(surface).into_any_element(),
                )
            })
            .collect();
        fade.fill()
            .render(layers)
            .grow_min_h()
            .w_full()
            .into_any_element()
    }

    pub(super) fn hosts_surface(
        &mut self,
        pairing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .departing
            .as_ref()
            .is_some_and(|departing| departing.hosts_withheld)
        {
            return div().flex_1().into_any_element();
        }
        let hosts = self.hosts.clone();
        hosts.update(cx, |panel, cx| {
            if pairing {
                panel.render_pair(window, cx)
            } else {
                panel.render_hosts(window, cx)
            }
        })
    }

    fn render_hosts_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pairing = self.destination(cx) == Destination::Pair;
        let title: SharedString = if pairing {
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.window_state
                            .update(cx, |state, cx| state.close_pair(cx));
                    })),
            )
        });
        let title = div().grow_min().child(crate::motion::cross_fade(
            "hosts-title",
            title,
            window,
            cx,
            |title, _, cx| crate::material::bar_title(title.clone(), cx).into_any_element(),
        ));
        crate::settings_rows::content_header(
            "hosts-header",
            kids!(h_flex().grow_min().gap(gap), ..back, title),
            "hosts-close",
            tr!("hosts.close"),
            &self.window_state,
            cx,
        )
        .into_any_element()
    }

    fn render_page_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sidebar = self.sidebar.clone();
        let (route, dialog) = self.window_state.update(cx, |state, cx| {
            let route = state.route();
            let page = (route != Route::Chat).then_some(route);
            let state_handle = cx.entity();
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
                    .page_size(px(840.), px(580.))
                    .child(self.usage_page(window, cx)),
                Route::Settings => {
                    let page = self.settings_link(cx)?.settings_page.clone();
                    dialog.page_size(px(960.), px(680.)).child(kids!(
                        v_flex()
                            .size_full()
                            .dbg("settings-route")
                            .bg(crate::material::content_surface(cx)),
                        crate::settings_page::popup_header(&page, cx),
                        crate::settings_page::machine_body(&page, page.clone(), window, cx)
                    ))
                }
                Route::Hosts => {
                    let header = self.render_hosts_header(window, cx);
                    let body = self.hosts_body(window, cx);
                    dialog.page_size(px(560.), px(480.)).child(kids!(
                        v_flex()
                            .size_full()
                            .dbg("hosts-route")
                            .bg(crate::material::content_surface(cx)),
                        header,
                        body
                    ))
                }
                Route::Chat => unreachable!("chat is the workspace"),
            }
            .into_any_element(),
        )
    }

    pub(super) fn render_wide(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let route = self.window_state.read(cx).route();
        let frame = self
            .attachments
            .sample("attachments", self.scene_key, window, cx);
        let keys: Vec<u64> = frame.scenes().copied().collect();
        self.departed
            .retain(|departed| keys.contains(&departed.key));
        let hosts_withheld = self.column.is_none() || route == Route::Hosts;
        let mut layers = Vec::with_capacity(keys.len());
        for key in keys {
            if key == self.scene_key {
                layers.push(self.render_workspace(window, cx));
                continue;
            }
            let Some(ix) = self.departed.iter().position(|left| left.key == key) else {
                layers.push(gpui::Empty.into_any_element());
                continue;
            };
            let mut left = self.departed.remove(ix);
            if left.column.as_ref().is_some_and(|column| {
                column
                    .all_panes(cx)
                    .iter()
                    .any(|pane| pane.focus_handle(cx).contains_focused(window, cx))
            }) {
                window.blur(cx);
            }
            std::mem::swap(&mut self.column, &mut left.column);
            std::mem::swap(&mut self.links, &mut left.links);
            std::mem::swap(&mut self.sidebar, &mut left.sidebar);
            self.departing = Some(Departing {
                destination: left.destination,
                hosts_withheld,
            });
            layers.push(self.render_workspace(window, cx));
            self.departing = None;
            std::mem::swap(&mut self.column, &mut left.column);
            std::mem::swap(&mut self.links, &mut left.links);
            std::mem::swap(&mut self.sidebar, &mut left.sidebar);
            self.departed.insert(ix, left);
        }
        frame.render(layers).into_any_element()
    }

    fn render_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.column.is_none() {
            let page = match self.destination(cx) {
                Destination::Pair => self.render_pair_page(window, cx),
                Destination::Hosts => self.render_hosts_page(window, cx),
                _ => self.render_threads_page(window, cx),
            };
            return div()
                .id("app-shell")
                .size_full()
                .bg(cx.theme().background)
                .fg(cx)
                .child(v_flex().id("hosts").size_full().child(page))
                .into_any_element();
        }
        let page = if self.departing.is_none() {
            self.render_page_dialog(window, cx)
        } else {
            None
        };
        let palette_open = self.window_state.read(cx).palette_mounted() && self.departing.is_none();
        let fullscreen = window.is_fullscreen();
        let collapsed = DevicePreferences::sidebar_collapsed(cx);
        let column = self.column.as_mut().expect("checked above");
        if !collapsed || page.is_some() {
            column.sidebar_overlay_visible = false;
        }
        if self.departing.is_none() {
            for pane in column.all_panes(cx) {
                ThreadPanel::sync_preview(&pane, cx);
            }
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

        let chat_panel = resizable_panel()
            .size_range(glide.range(1, gpui_base::PANEL_MIN_SIZE..Pixels::MAX))
            .child(glide.hold(
                1,
                self.layout_part("chat", self.render_chat_column(collapsed, window, cx)),
            ));
        let column = self.column.as_ref().expect("checked above");
        let remembered_sidebar = column.sidebar_width.clone();
        let sidebar = div()
            .id("sidebar-focus-scope")
            .track_focus(&column.sidebar_focus)
            .size_full()
            .child(self.layout_part("sidebar", self.sidebar.clone()));
        let overlay_width = column.sidebar_width.get();
        let overlay_visible = column.sidebar_overlay_visible;
        let palette = self.palette.clone();
        let group = h_resizable("workspace-panels")
            .with_state(&split)
            .with_handle_appearance(crate::widgets::handle_reset::appearance({
                let (split, remembered_sidebar) = (split.clone(), remembered_sidebar.clone());
                move |_, window, cx| {
                    if collapsed {
                        return;
                    }
                    let width = px(SIDEBAR_WIDTH);
                    split.update(cx, |state, cx| state.resize_panel(0, width, window, cx));
                    remembered_sidebar.set(width);
                }
            }))
            .on_resize(move |state, _, cx| {
                if !collapsed && let Some(size) = state.read(cx).sizes().first() {
                    remembered_sidebar.set(*size);
                }
            });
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
            div().relative().size_full(),
            kids!(
                group,
                resizable_panel()
                    .fixed()
                    .size(overlay_width)
                    .size_range(glide.range(0, px(SIDEBAR_MIN_WIDTH)..px(380.)))
                    .when_some(docked_sidebar, |panel, sidebar| {
                        panel.child(glide.hold(0, sidebar))
                    }),
                chat_panel
            ),
            self.sidebar_overlay_presence(overlay_width, collapsed, cx)
        )
        .when_some(
            overlay_sidebar.filter(|_| overlay_visible || overlay_leaving),
            |this, sidebar| {
                this.child(kids!(crate::material::floating_panel(
                            div().id("sidebar-hover-overlay"),
                            crate::material::Side::Left,
                            cx,
                        )
                        .dbg("sidebar-hover-overlay")
                        .absolute()
                        .left(px(0.) - overlay_width * (1. - overlay_in))
                        .top_0()
                        .h_full()
                        .w(overlay_width)
                        .occlude(), sidebar, if overlay_leaving => crate::motion::shield()))
            },
        )
        .into_any_element();

        kids!(
            div().size_full(),
            kids!(self.shell_root(fullscreen, cx), div()
                    .id("workspace")
                    .flex_1()
                    .full_min_h()
                    .overflow_hidden()
                    .dbg("chat-route")
                    .child(workspace), if palette_open => palette),
            ..page
        )
        .into_any_element()
    }

    fn shell_root(&self, fullscreen: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        Self::bind_shell_actions(
            div()
                .id("app-shell")
                .size_full()
                .when(fullscreen, |this| {
                    this.bg(crate::material::opaque_canvas(cx))
                })
                .fg(cx),
            cx,
        )
    }

    pub(super) fn sidebar_overlay_presence(
        &self,
        width: Pixels,
        collapsed: bool,
        cx: &Context<Self>,
    ) -> impl gpui::IntoElement {
        let shell = cx.entity().downgrade();
        canvas(
            move |bounds, window, _| {
                let edge = gpui::Bounds::new(
                    bounds.origin,
                    gpui::size(px(SIDEBAR_HOVER_EDGE), bounds.size.height),
                );
                window.insert_hitbox(
                    edge,
                    if collapsed {
                        HitboxBehavior::BlockMouse
                    } else {
                        HitboxBehavior::Normal
                    },
                )
            },
            move |bounds, edge, window, cx| {
                let panel = gpui::Bounds::new(bounds.origin, gpui::size(width, bounds.size.height));
                let update = Rc::new(
                    move |presence: Option<bool>, window: &mut Window, cx: &mut App| {
                        let _ = shell.update(cx, |shell, cx| {
                            if let Some(presence) = presence
                                && let Some(column) = &mut shell.column
                            {
                                column.sidebar_pointer_in_window = presence;
                            }
                            shell.update_sidebar_overlay(panel, &edge, window, cx);
                        });
                    },
                );
                window.defer(cx, {
                    let update = update.clone();
                    move |window, cx| update(None, window, cx)
                });
                window.on_mouse_event({
                    let update = update.clone();
                    move |_: &gpui::MouseMoveEvent, phase, window, cx| {
                        if phase.capture() {
                            update(Some(true), window, cx);
                        }
                    }
                });
                window.on_mouse_event({
                    let update = update.clone();
                    move |event: &gpui::FileDropEvent, phase, window, cx| {
                        if phase.capture() && matches!(event, gpui::FileDropEvent::Exited) {
                            update(Some(false), window, cx);
                        }
                    }
                });
                window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, window, cx| {
                    if phase.capture() {
                        update(Some(false), window, cx);
                    }
                });
            },
        )
        .fill_abs()
    }

    pub(super) fn update_sidebar_overlay(
        &mut self,
        bounds: gpui::Bounds<Pixels>,
        edge: &gpui::Hitbox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self.sidebar.read(cx).holds_overlay(cx);
        let Some(column) = &mut self.column else {
            return;
        };
        let pointer = column.sidebar_pointer_in_window && !window.last_input_was_touch();
        let visible = DevicePreferences::sidebar_collapsed(cx)
            && self.window_state.read(cx).route() == Route::Chat
            && ((pointer && edge.is_hovered_at(window.mouse_position(), window))
                || (column.sidebar_overlay_visible
                    && ((pointer && bounds.contains(&window.mouse_position()))
                        || held
                        || column.sidebar_focus.contains_focused(window, cx))));
        if column.sidebar_overlay_visible != visible {
            column.sidebar_overlay_visible = visible;
            cx.notify();
        }
    }
}
