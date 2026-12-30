use super::*;
use crate::motion::STEP;

const NAV_CONTROL_WIDTH: f32 = 104.;

fn page_surface(window: &mut Window, cx: &mut App) -> Div {
    crate::window_seam::inset_from_seam(
        v_flex()
            .size_full()
            .bg(crate::material::content_surface(cx)),
        "page-seam",
        gpui::Edges::all(true),
        window,
        cx,
    )
}

fn nav_heading(
    title: SharedString,
    subtitle: Option<AnyElement>,
    directory: Option<Entity<crate::chat::TimelineView>>,
    cx: &App,
) -> AnyElement {
    let heading = v_flex()
        .min_w_0()
        .px(cx.theme().tokens.spacing.sm)
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .max_w_full()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .clip_min()
                        .text_title(cx)
                        .child(fade_text(title.clone())),
                )
                .when(directory.is_some(), |row| {
                    row.child(
                        Icon::new(IconName::ListOrdered)
                            .size(px(14.))
                            .text_color(cx.theme().muted_foreground),
                    )
                }),
        )
        .children(subtitle);
    match directory {
        None => heading.into_any_element(),
        Some(timeline) => crate::material::accessible_clickable(
            heading,
            "thread-message-directory",
            gpui::Role::Button,
            format!("{title}, {}", tr!("chat.message_directory")),
            cx,
        )
        .dbg("thread-message-directory")
        .h_full()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            timeline.update(cx, |view, cx| view.open_directory(window, cx))
        })
        .into_any_element(),
    }
}

fn nav_bar(
    back: Option<AnyElement>,
    heading: AnyElement,
    actions: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    debug_assert!(
        actions.len() <= 3,
        "navigation bar allows at most three trailing actions"
    );
    let traffic_lights = window_caption::traffic_light_inset(window, cx);
    let hosts_caption = window_caption::compact_hosts_caption();
    let (dense, tight) = (cx.theme().tokens.spacing.sm, cx.theme().tokens.spacing.xs);
    let strip = crate::material::bar("compact-nav", crate::material::Bar::Strip, false, cx)
        .px_0()
        .gap(Pixels::ZERO)
        .pl(traffic_lights);
    kids!(
        v_flex()
            .flex_none()
            .w_full()
            .bg(crate::material::content_surface(cx)),
        kids!(
            window_drag_area("compact-nav-drag", strip, window, cx),
            nav_side(kids!(
                h_flex()
                    .when(traffic_lights == Pixels::ZERO, |side| side.pl(dense))
                    .pr(tight),
                ..back,
                window_caption::drag_region(div().flex_1().h_full())
            )),
            heading,
            nav_side(kids!(
                h_flex()
                    .justify_end()
                    .gap(tight)
                    .when(!hosts_caption, |side| side.pr(dense)),
                window_caption::drag_region(div().flex_1().h_full()),
                ..actions,
                ..hosts_caption.then(|| window_caption::caption_controls(window, cx))
            ))
        ),
        crate::material::faded_hairline(cx)
    )
}

fn nav_side(content: Div) -> Div {
    h_flex().flex_1().flex_basis(px(0.)).h_full().child(
        content
            .flex_1()
            .min_w(px(NAV_CONTROL_WIDTH))
            .h_full()
            .items_center(),
    )
}

pub(super) fn back_button(
    id: &'static str,
    parent: SharedString,
) -> crate::widgets::button::Button {
    use crate::widgets::button::{Button, ButtonVariants as _};
    Button::new(id)
        .ghost()
        .touch(true)
        .icon(Icon::empty().path("icons/chevron-left.svg"))
        .label(parent)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn nav_icon_button(
    id: impl Into<ElementId>,
    aria_label: impl Into<SharedString>,
    icon: IconName,
) -> crate::widgets::button::Button {
    crate::material::toolbar_icon_button(id, icon, aria_label, true)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn nav_action(control: impl IntoElement) -> AnyElement {
    div()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(control)
        .into_any_element()
}

fn nav_subtitle(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .max_w_full()
        .clip_min()
        .text_secondary(true, cx)
        .child(fade_text(text.into()))
        .into_any_element()
}

fn compact_label(key: &str) -> String {
    tr_s!(format!("mobile.{key}"))
}

fn ensure_leased_open(store: &Entity<WorkspaceStore>, lease: &str, open: &str, cx: &mut App) {
    store.update(cx, |store, cx| {
        store.lease_timeline(lease);
        if !store.is_thread_open(open) {
            store.open_thread(open, cx);
        }
    });
}

fn down_label(store: &WorkspaceStore, cx: &App) -> Option<String> {
    let up = matches!(
        store.connection_state(),
        tcode_client::ConnectionState::Connected { .. }
            | tcode_client::ConnectionState::Syncing { .. }
    );
    (store.is_remote() && !up).then(|| crate::remote::connection_label(store, cx))
}

fn subtitle(parts: impl Iterator<Item = String>) -> Option<SharedString> {
    let parts: Vec<String> = parts.collect();
    (!parts.is_empty()).then(|| parts.join(" · ").into())
}

impl AppShell {
    pub(super) fn top_thread_page(&self, cx: &App) -> Option<EntityId> {
        if !self.compact(cx) || self.pending_navigation_restore.is_some() {
            return None;
        }
        let at = self
            .mounted
            .iter()
            .rposition(|destination| *destination == Destination::Thread)?;
        let page = self.nav.read(cx).views().nth(at)?.entity_id();
        Some(page)
    }

    pub(super) fn open_over_lead(
        &mut self,
        thread: ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(page) = self.top_thread_page(cx) else {
            return false;
        };
        if self
            .column
            .as_ref()
            .is_none_or(|column| column.page().read(cx).host(cx) != thread.host)
            || !matches!(
                self.destination(cx),
                Destination::Thread | Destination::Panel
            )
            || self.pane_showing(&thread, cx).is_some()
        {
            return false;
        }
        let window_state = self.window_state.clone();
        let Some(column) = &mut self.column else {
            return false;
        };
        let pane = column.page().clone();
        let store = pane.read(cx).store().clone();
        let Some(lead) = pane.read(cx).thread(cx) else {
            return false;
        };
        if column.leads.iter().any(|kept| kept.thread == thread) {
            return false;
        }
        let session_id = thread.session_id;
        ensure_leased_open(&store, &lead.session_id, &session_id, cx);
        let state = window_state.clone();
        let chat =
            cx.new(|cx| ChatView::new(store.clone(), state, Some(session_id.clone()), window, cx));
        let lead_chat = pane.update(cx, |pane, cx| pane.replace_chat(chat, None, cx));
        column.leads.push(ThreadPage {
            page,
            frame: lead_chat.read(cx).frame(),
            chat: lead_chat,
            thread: lead,
        });
        store.update(cx, |store, cx| store.show_thread(session_id, cx));
        window_state.update(cx, |state, cx| state.stack_thread(cx));
        true
    }

    pub(super) fn keep_lead_beneath(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.top_thread_page(cx) else {
            return;
        };
        if self.destination(cx) != Destination::Thread
            || self.mounted.last() != Some(&Destination::Thread)
            || self
                .column
                .as_ref()
                .is_none_or(|column| !column.leads.is_empty())
        {
            return;
        }
        let Some((store, lead)) = self.agent_lead(cx) else {
            return;
        };
        ensure_leased_open(&store, &lead, &lead, cx);
        let thread = store.read(cx).thread_key(&lead);
        let window_state = self.window_state.clone();
        let state = window_state.clone();
        let chat = cx.new(|cx| ChatView::new(store, state, Some(lead), window, cx));
        if let Some(column) = &mut self.column {
            column.leads.push(ThreadPage {
                page,
                frame: chat.read(cx).frame(),
                chat,
                thread,
            });
        }
        window_state.update(cx, |state, cx| state.stack_thread(cx));
        self.sync_nav(NavMotion::Immediate, cx);
    }

    pub(super) fn pop_lead(&mut self, cx: &mut Context<Self>) {
        let top = self.nav.read(cx).current().map(AnyView::entity_id);
        let window_state = self.window_state.clone();
        let Some(column) = &mut self.column else {
            return;
        };
        let Some(lead) = column.leads.pop() else {
            return;
        };
        let pane = column.page().clone();
        let store = pane.read(cx).store().clone();
        let agent = pane.read(cx).thread(cx);
        if let Some(agent) = &agent {
            store.update(cx, |store, _| store.lease_timeline(&agent.session_id));
        }
        let chat = pane.update(cx, |pane, cx| pane.replace_chat(lead.chat, None, cx));
        store.update(cx, |store, cx| {
            store.selection_moved_on();
            store.release_timeline(&lead.thread.session_id, cx);
            if let Some(agent) = &agent
                && store.is_thread_open(&agent.session_id)
            {
                store.close_thread(&agent.session_id, cx);
            }
        });
        if let (Some(page), Some(thread)) = (top, agent) {
            column.leaving.push(ThreadPage {
                page,
                frame: chat.read(cx).frame(),
                chat,
                thread,
            });
        }
        window_state.update(cx, |state, cx| state.unstack_threads(1, cx));
    }

    pub(super) fn drop_leads(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(column) = &mut self.column else {
            return;
        };
        let dropped = column.leads.split_off(at.min(column.leads.len()));
        if dropped.is_empty() {
            return;
        }
        for lead in &dropped {
            let shown = self.pane_showing(&lead.thread, cx).is_some();
            let session_id = lead.thread.session_id.as_str();
            lead.chat
                .read(cx)
                .workspace_store()
                .clone()
                .update(cx, |store, cx| {
                    if !shown && store.is_thread_open(session_id) {
                        store.close_thread(session_id, cx);
                    }
                    store.release_timeline(session_id, cx);
                });
        }
        self.window_state
            .update(cx, |state, cx| state.unstack_threads(dropped.len(), cx));
        self.sync_nav(NavMotion::Immediate, cx);
    }

    pub(super) fn reconcile_leads(
        &mut self,
        store: &Entity<WorkspaceStore>,
        cx: &mut Context<Self>,
    ) {
        let Some(column) = &self.column else {
            return;
        };
        if let Some(closed) = column.leads.iter().position(|lead| {
            lead.chat.read(cx).workspace_store() == store
                && !store.read(cx).is_thread_open(&lead.thread.session_id)
        }) {
            self.drop_leads(closed, cx);
        }
    }

    pub(super) fn unwind_leads(&mut self, thread: &ThreadKey, cx: &mut Context<Self>) {
        let Some(column) = &self.column else {
            return;
        };
        if column.leads.is_empty() || column.page().read(cx).thread(cx).as_ref() == Some(thread) {
            return;
        }
        match column.leads.iter().rposition(|lead| lead.thread == *thread) {
            Some(at) => {
                self.drop_leads(at + 1, cx);
                self.pop_lead(cx);
            }
            None => self.drop_leads(0, cx),
        }
    }

    pub(super) fn release_leaving(&mut self, cx: &mut Context<Self>) {
        let Some(column) = &mut self.column else {
            return;
        };
        for left in column.leaving.drain(..) {
            left.chat
                .read(cx)
                .workspace_store()
                .clone()
                .update(cx, |store, cx| {
                    store.release_timeline(&left.thread.session_id, cx)
                });
        }
    }

    pub(super) fn compact_thread_body(
        &mut self,
        kept: Option<Entity<crate::chat::ChatFrame>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(frame) = kept {
            return crate::motion::Scene::default()
                .sample("compact-thread-body", ThreadBody::Chat, window, cx)
                .render([frame.into_any_element()])
                .into_any_element();
        }
        let pending = self.pending_navigation_restore.is_some();
        let Some(column) = &mut self.column else {
            return crate::empty();
        };
        let wanted = if pending {
            ThreadBody::Skeleton
        } else {
            ThreadBody::Chat
        };
        let chat = column.chat(cx);
        let chat_frame = column.page().read(cx).frame();
        let holding = column
            .thread_body_shown
            .filter(|shown| *shown != wanted && wanted != ThreadBody::Skeleton)
            .filter(|_| !chat.read(cx).appears(cx));
        let current = holding.unwrap_or(wanted);
        column.thread_body_shown = Some(current);
        ChatView::set_held(&chat, holding.is_some(), cx);
        if holding.is_some() {
            window.request_animation_frame();
        }
        let frame = column
            .thread_body
            .sample("compact-thread-body", current, window, cx);
        let layers: Vec<AnyElement> = frame
            .scenes()
            .map(|key| match key {
                ThreadBody::Skeleton => crate::material::loading_skeleton(cx),
                ThreadBody::Chat => chat_frame.clone().into_any_element(),
            })
            .collect();
        frame
            .render(layers)
            .when(holding.is_some(), |body| {
                body.child(kids!(
                    div().fill_abs().opacity(0.),
                    chat_frame.clone(),
                    crate::motion::shield()
                ))
            })
            .into_any_element()
    }

    pub(super) fn agent_lead(&self, cx: &App) -> Option<(Entity<WorkspaceStore>, String)> {
        let page = self.column.as_ref()?.page().read(cx);
        let store = page.store().clone();
        let active = page.session_id()?.to_owned();
        let parent = {
            let store = store.read(cx);
            let sessions = store.sidebar_sessions();
            let parent = sessions
                .iter()
                .find(|meta| meta.id == active)?
                .parent_session_id
                .clone()?;
            sessions
                .iter()
                .any(|meta| meta.id == parent)
                .then_some(parent)?
        };
        Some((store, parent))
    }

    pub(super) fn back_control(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let label = self.window_state.read(cx).parent()?.back_label();
        Some(self.back_action(label, cx))
    }

    pub(super) fn back_action(
        &mut self,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        back_button("compact-back", label)
            .dbg("compact-back")
            .on_click(cx.listener(|this, _, window, cx| {
                this.back(window, cx);
            }))
            .into_any_element()
    }

    pub(super) fn machines_action(&self, cx: &mut Context<Self>) -> AnyElement {
        nav_icon_button("compact-machines", tr_s!("hosts.title"), IconName::Monitor)
            .dbg("compact-machines")
            .on_click(cx.listener(|this, _, _, cx| this.go(Destination::Hosts, cx)))
            .into_any_element()
    }

    pub(super) fn palette_action(&self, cx: &mut Context<Self>) -> AnyElement {
        nav_icon_button(
            "compact-open-palette",
            tr_s!("sidebar.search"),
            IconName::Search,
        )
        .dbg("compact-open-palette")
        .on_click(cx.listener(|this, _, window, cx| {
            this.on_toggle_palette(&TogglePalette, window, cx);
        }))
        .into_any_element()
    }

    pub(super) fn render_hosts_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let body = self.hosts_surface(false, window, cx);
        let actions = self.hosts.update(cx, |panel, cx| panel.header_actions(cx));
        kids!(
            page_surface(window, cx).dbg("hosts-page"),
            nav_bar(
                back,
                nav_heading(tr!("hosts.title").into(), None, None, cx),
                self.column
                    .as_ref()
                    .map(|_| self.palette_action(cx))
                    .into_iter()
                    .chain(actions)
                    .collect(),
                window,
                cx,
            ),
            body
        )
        .into_any_element()
    }

    pub(super) fn render_pair_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let body = self.hosts_surface(true, window, cx);
        kids!(
            page_surface(window, cx),
            nav_bar(
                back,
                nav_heading(tr!("hosts.pair.page_title").into(), None, None, cx),
                vec![],
                window,
                cx,
            ),
            body
        )
        .into_any_element()
    }

    pub(super) fn open_requested_settings_section(&mut self, cx: &mut Context<Self>) {
        let Some(section) = self.window_state.read(cx).pending_settings_section.clone() else {
            return;
        };
        if crate::settings_page::section_of_this_device(&section) {
            self.window_state
                .update(cx, |state, _| state.settings_host = Some(HostKey::Local));
        }
        let Some(page) = self
            .settings_link(cx)
            .map(|link| link.settings_page.clone())
        else {
            return;
        };
        self.window_state
            .update(cx, |state, _| state.pending_settings_section = None);
        page.update(cx, |page, cx| page.open_section(&section, cx));
        if let Some(target) = self
            .window_state
            .update(cx, |state, _| state.pending_collaboration.take())
        {
            page.update(cx, |page, cx| page.open_collaboration(target, cx));
        }
    }

    pub(super) fn render_usage_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.usage_page(window, cx);
        let actions = page
            .as_ref()
            .map(|page| page.update(cx, |page, cx| page.nav_actions(cx)))
            .into_iter()
            .flatten()
            .map(nav_action)
            .collect();
        kids!(
            page_surface(window, cx),
            nav_bar(
                self.back_control(cx),
                nav_heading(tr!("usage.title").into(), None, None, cx),
                actions,
                window,
                cx
            ),
            ..page
        )
        .into_any_element()
    }

    pub(super) fn render_settings_page(
        &mut self,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let Some(settings) = self
            .settings_link(cx)
            .map(|link| link.settings_page.clone())
        else {
            return crate::empty();
        };
        let detail = destination != Destination::Settings;
        let title = if destination == Destination::SettingsSection
            && self.destination(cx) == Destination::SettingsThreadRules
        {
            tr!("settings.threads").into()
        } else if destination == Destination::SettingsSection
            && self.destination(cx) == Destination::SettingsSourceControlHost
        {
            tr!("settings.source_control").into()
        } else if destination == Destination::SettingsSection
            && self.destination(cx) == Destination::SettingsHarness
        {
            tr!("settings.providers").into()
        } else if destination == Destination::SettingsSection
            && self.destination(cx) == Destination::SettingsCollaboration
        {
            tr!("collaborations.title").into()
        } else if detail {
            settings.read(cx).section_title(cx)
        } else {
            tr!("settings.title").into()
        };
        let machine = if detail {
            settings.update(cx, |page, cx| page.machine_title(cx))
        } else {
            None
        };
        let machines = (!detail)
            .then(|| crate::settings_page::machine_tabs(&settings, true, cx))
            .flatten()
            .map(|tabs| {
                div()
                    .flex_none()
                    .pb(cx.theme().tokens.spacing.sm)
                    .child(tabs)
            });
        let body = settings.update(cx, |page, cx| {
            if detail {
                page.render_compact_section(destination, window, cx)
            } else {
                page.render_compact_list(cx)
            }
        });
        let body = if detail {
            body
        } else {
            crate::settings_page::machine_body(&settings, body, window, cx).into_any_element()
        };
        kids!(
            page_surface(window, cx),
            nav_bar(
                back,
                nav_heading(
                    title,
                    machine.map(|machine| nav_subtitle(machine, cx)),
                    None,
                    cx
                ),
                vec![self.palette_action(cx)],
                window,
                cx,
            ),
            ..machines,
            body
        )
        .into_any_element()
    }

    pub(super) fn render_arrange_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.current_link(cx).is_none() {
            return crate::empty();
        }
        let sidebar = self.sidebar.clone();
        use crate::widgets::button::{Button, ButtonVariants as _};
        let done = div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("arrange-done")
                    .ghost()
                    .label(tr!("sidebar.arrange_done"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.back(window, cx);
                    })),
            )
            .into_any_element();
        let body = sidebar.update(cx, |sidebar, cx| sidebar.render_arrange(window, cx));
        kids!(
            page_surface(window, cx).dbg("compact-arrange-page"),
            nav_bar(
                None,
                nav_heading("".into(), None, None, cx),
                vec![done],
                window,
                cx
            ),
            body
        )
        .into_any_element()
    }

    pub(super) fn render_threads_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let Some(link) = self.current_link(cx) else {
            let body = self.no_hosts(cx);
            return kids!(
                page_surface(window, cx).dbg("compact-threads-page"),
                nav_bar(
                    back,
                    nav_heading(tr!("mobile.threads").into(), None, None, cx),
                    vec![],
                    window,
                    cx,
                ),
                body
            )
            .into_any_element();
        };
        let scopes = self
            .sidebar
            .update(cx, |sidebar, cx| sidebar.scope_dropdown(cx));
        let store = link.store.read(cx);
        let (title, subtitle): (SharedString, Option<SharedString>) =
            match store.remote_host_name().filter(|_| self.links.len() == 1) {
                Some(_) => (
                    store.machine_label().into(),
                    subtitle(
                        down_label(store, cx)
                            .into_iter()
                            .chain(store.view_only().then(|| tr_s!("machines.access.mark"))),
                    ),
                ),
                None => (tr!("mobile.threads").into(), None),
            };
        let sidebar = self.sidebar.clone();
        let back = back.or_else(|| scopes.is_none().then(|| self.machines_action(cx)));
        let new_thread = nav_icon_button(
            "compact-new-thread",
            compact_label("new_thread"),
            IconName::Plus,
        )
        .dbg("compact-new-thread")
        .on_click(cx.listener(|this, _, _, cx| this.start_thread(cx)))
        .into_any_element();
        let visible = self.visible_links(cx);
        let starts = visible
            .iter()
            .any(|link| link.store.read(cx).can_start_thread(visible.len() > 1));
        let stores = visible.iter().map(|link| link.store.clone()).collect();
        self.usage_glance
            .update(cx, |glance, cx| glance.set_hosts(stores, cx));
        let actions = starts
            .then_some(new_thread)
            .into_iter()
            .chain([nav_action(self.usage_glance.clone())])
            .chain([kids!(
                div().relative(),
                nav_icon_button(
                    "compact-settings",
                    compact_label("settings"),
                    IconName::Settings,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.window_state
                        .update(cx, |state, cx| state.open_settings(cx));
                })),
                if self.offers_update(cx) => crate::settings_page::about::update_dot(cx)
                    .absolute()
                    .top_2()
                    .right_2()
            )
            .into_any_element()])
            .collect();
        kids!(
            page_surface(window, cx).dbg("compact-threads-page"),
            nav_bar(
                back,
                scopes.unwrap_or_else(|| {
                    nav_heading(
                        title,
                        subtitle.map(|subtitle| nav_subtitle(subtitle, cx)),
                        None,
                        cx,
                    )
                }),
                actions,
                window,
                cx,
            ),
            div()
                .grow_min_h()
                .child(self.layout_part("sidebar", sidebar))
        )
        .into_any_element()
    }

    pub(super) fn no_hosts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::widgets::button::{Button, ButtonVariants as _};
        let pairs = !self.client.fixed_machine();
        kids!(
            v_flex()
                .dbg("no-hosts")
                .grow_min_h()
                .items_center()
                .justify_center()
                .gap_md(cx)
                .px(px(crate::material::COMPACT_PAGE_INSET)),
            crate::typography::title(tr!("mobile.no_hosts"), cx),
            div()
                .text_secondary(self.compact(cx), cx)
                .text_center()
                .child(tr!("mobile.no_hosts_help")),
            kids!(h_flex()
            .gap_sm(cx), if pairs => Button::new_dbg("no-hosts-pair")
                        .primary()
                        .label(tr!("hosts.pair.page_title"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.go(Destination::Pair, cx);
                        })), Button::new_dbg("no-hosts-machines")
                    .ghost()
                    .outline()
                    .label(tr!("hosts.title"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.go(Destination::Hosts, cx);
                    })))
        )
    }

    pub(super) fn on_start_draft_for_project(
        &mut self,
        action: &StartDraftForProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.link_of(&action.0.host).map(|link| link.store.clone()) else {
            if let HostKey::Remote(machine) = &action.0.host {
                self.open_machine_project(machine.clone(), action.0.project_id.clone(), window, cx);
            }
            return;
        };
        if !store.read(cx).index_hydrated() {
            self.await_draft(action.0.host.clone(), action.0.project_id.clone(), cx);
            return;
        }
        store.update(cx, |store, cx| {
            store.start_draft_in(Some(action.0.project_id.clone()), cx)
        });
    }

    pub(super) fn on_quick_chat(
        &mut self,
        action: &QuickChat,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = self.link_of(&action.0) {
            link.store
                .update(cx, |store, cx| store.start_scratch_draft(cx));
        }
    }

    fn start_thread(&mut self, cx: &mut Context<Self>) {
        if let [link] = self.visible_links(cx).as_slice()
            && let Some(project) = link.store.read(cx).sole_project().cloned()
        {
            link.store.update(cx, |store, cx| {
                store.start_draft(project.id, project.root, cx)
            });
            return;
        }
        self.window_state
            .update(cx, |state, cx| state.open_project_picker(None, cx));
    }

    pub(super) fn render_thread_page(
        &mut self,
        page: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kept = self
            .column
            .as_ref()
            .and_then(|column| column.thread_page(page))
            .cloned();
        let beneath = self
            .nav
            .read(cx)
            .views()
            .position(|view| view.entity_id() == page)
            .and_then(|at| self.mounted.get(at.checked_sub(1)?))
            .copied();
        let back = self.back_action(beneath.unwrap_or(Destination::Thread).back_label(), cx);
        let body =
            self.compact_thread_body(kept.as_ref().map(|kept| kept.frame.clone()), window, cx);
        let link = match &kept {
            Some(kept) => self.link_of(&kept.thread.host),
            None => self.current_link(cx),
        };
        let Some(link) = link else {
            return crate::empty();
        };
        let store = link.store.read(cx);
        let active = match &kept {
            Some(kept) => store.chat_active_session_for(Some(&kept.thread.session_id), cx),
            None => store.chat_active_session_for(
                self.page_thread(cx)
                    .map(|thread| thread.session_id)
                    .as_deref(),
                cx,
            ),
        };
        let project = active
            .as_ref()
            .and_then(|(_, cwd, _)| {
                store
                    .projects()
                    .into_iter()
                    .find(|project| project.root == *cwd)
            })
            .map(|project| project.name);
        let subtitle = if store.scope().is_full() {
            let host = (self.links.len() > 1).then(|| store.host_title().to_string());
            subtitle(project.into_iter().chain(host).chain(down_label(store, cx)))
        } else {
            Some(store.machine_label().into())
        };
        let directory = active
            .as_ref()
            .filter(|(_, _, draft)| !draft)
            .and_then(|_| {
                let chat = match &kept {
                    Some(kept) => kept.chat.clone(),
                    None => self.column.as_ref()?.chat(cx),
                };
                let timeline = chat.read(cx).timeline();
                timeline.read(cx).has_directory(cx).then_some(timeline)
            });
        let title = active
            .map(|(title, _, draft)| {
                if draft {
                    compact_label("new_thread")
                } else {
                    title
                }
            })
            .unwrap_or_else(|| {
                compact_label(if self.pending_navigation_restore.is_some() {
                    "thread"
                } else {
                    "new_thread"
                })
            });
        kids!(
            page_surface(window, cx).dbg("compact-thread-page"),
            nav_bar(
                Some(back),
                nav_heading(
                    title.into(),
                    subtitle.map(|subtitle| nav_subtitle(subtitle, cx)),
                    directory,
                    cx
                ),
                vec![
                    self.palette_action(cx),
                    nav_icon_button("compact-panels", tr_s!("chat.panels"), IconName::PanelRight)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_panels(cx);
                        }))
                        .into_any_element(),
                ],
                window,
                cx,
            ),
            div().grow_min_h().child(self.layout_part("chat", body))
        )
        .into_any_element()
    }

    pub(super) fn render_panel_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let Some(column) = &self.column else {
            return crate::empty();
        };
        let Some(link) = self.current_link(cx) else {
            return crate::empty();
        };
        let store = link.store.read(cx);
        let session = self.page_thread(cx).map(|thread| thread.session_id);
        let panel = store.panel_state_for(session.as_deref());
        let selected_panel = self
            .pending_navigation_restore
            .as_ref()
            .map(|pending| pending.panel.id());
        let terminal = selected_panel.map_or(self.panel_shows_terminal, |id| id == "terminal");
        let show_agents = session.as_deref().is_some_and(|id| {
            !crate::agents_panel::Agents::of(store, id, cx).is_empty()
                || panel.right_tab == RightTab::Agents
                || selected_panel == Some("agents")
        });
        let show_preview = store.offers_preview();
        let composer = store.composer_state_for(session.as_deref(), cx);
        let checkout = composer
            .checkout
            .filter(|_| !composer.conversation_read_only);
        let workspace_store = link.store.clone();
        let page_pane = column.page().clone();
        page_pane.update(cx, |pane, cx| {
            pane.select_compact_preview(
                self.pending_navigation_restore.is_none()
                    && !terminal
                    && panel.right_tab == RightTab::Preview,
                window,
                cx,
            );
        });
        let shell = cx.entity();
        let segments = [
            ("terminal", tr_s!("terminal.title"), terminal),
            (
                "diff",
                tr_s!("diff.title"),
                selected_panel.map_or(!terminal && panel.right_tab == RightTab::Diff, |id| {
                    id == "diff"
                }),
            ),
            (
                "plan",
                tr_s!("tasks.tab"),
                selected_panel.map_or(!terminal && panel.right_tab == RightTab::Plan, |id| {
                    id == "plan"
                }),
            ),
            (
                "agents",
                tr_s!("agents.title"),
                selected_panel.map_or(!terminal && panel.right_tab == RightTab::Agents, |id| {
                    id == "agents"
                }),
            ),
            (
                "pr",
                tr_s!("pull_requests.title"),
                selected_panel.map_or(
                    !terminal && panel.right_tab == RightTab::PullRequests,
                    |id| id == "pr",
                ),
            ),
            (
                "preview",
                tr_s!("preview.title"),
                selected_panel.map_or(!terminal && panel.right_tab == RightTab::Preview, |id| {
                    id == "preview"
                }),
            ),
        ]
        .into_iter()
        .filter(|(id, _, _)| (*id != "preview" || show_preview) && (*id != "agents" || show_agents))
        .map(|(id, label, selected)| {
            let shell = shell.clone();
            TabItem::new(ss!("compact-panel-{id}"), label)
                .selected(selected)
                .on_click(move |_, _, cx| {
                    shell.update(cx, |shell, cx| shell.show_panel(id, cx));
                })
        })
        .collect::<Vec<_>>();
        let segments = TabBar::new("compact-panel-track")
            .segmented()
            .compact(true)
            .items(segments);

        let current = if self.pending_navigation_restore.is_some() {
            0
        } else if terminal {
            1
        } else if panel.right_tab == RightTab::Preview {
            2
        } else {
            3
        };
        let fade = crate::motion::CrossFade::new("compact-panel-body", current, 4, window, cx);
        let layers: Vec<(usize, AnyElement)> = (0..4)
            .filter(|layer| fade.shows(*layer))
            .map(|layer| {
                let body = match layer {
                    0 => crate::material::loading_skeleton(cx),
                    1 => column
                        .chat(cx)
                        .read(cx)
                        .terminal_drawer()
                        .into_any_element(),
                    2 => page_pane
                        .update(cx, |pane, cx| pane.drawer_preview(window, cx))
                        .into_any_element(),
                    _ => page_pane
                        .update(cx, |pane, cx| pane.drawer_tabs(cx))
                        .into_any_element(),
                };
                (layer, body)
            })
            .collect();
        let body = fade.fill().render(layers).size_full();
        let checkout =
            crate::motion::shown("compact-panel-checkout", checkout, window, cx).map(|shown| {
                let row = crate::composer::checkout_row(
                    &workspace_store,
                    session.as_deref(),
                    &shown.value,
                    true,
                    crate::composer::CheckoutRowAt::PanelsHead,
                    cx,
                );
                shown.fold(
                    div()
                        .dbg("compact-panel-checkout")
                        .w_full()
                        .px(px(crate::material::COMPACT_PAGE_INSET))
                        .pb(cx.theme().tokens.spacing.sm)
                        .child(row),
                )
            });

        kids!(
            page_surface(window, cx),
            nav_bar(
                back,
                nav_heading(tr!("chat.panels").into(), None, None, cx),
                vec![],
                window,
                cx,
            ),
            div()
                .flex_none()
                .px(px(crate::material::COMPACT_PAGE_INSET))
                .py(cx.theme().tokens.spacing.sm)
                .child(segments),
            ..checkout,
            div().grow_min_h().child(body)
        )
        .into_any_element()
    }

    pub(super) fn render_pull_request_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let Some(column) = &self.column else {
            return crate::empty();
        };
        let view = column.chat(cx).read(cx).pull_request_view(cx);
        let session = self.page_thread(cx).map(|thread| thread.session_id);
        let key = session.as_deref().and_then(|session| {
            self.current_link(cx)?
                .store
                .read(cx)
                .open_pull_request(session)
                .cloned()
        });
        if let (Some(session), Some(key)) = (session, key) {
            view.update(cx, |view, cx| view.show(session, key, cx));
        } else if self.destination(cx) == Destination::PullRequest {
            let window_state = self.window_state.clone();
            window.defer(cx, move |_, cx| {
                window_state.update(cx, |state, cx| state.back(cx));
            });
        }
        let (title, actions) = view.update(cx, |view, cx| (view.nav_title(), view.nav_actions(cx)));
        kids!(
            page_surface(window, cx),
            nav_bar(
                back,
                nav_heading(title, None, None, cx),
                actions,
                window,
                cx
            ),
            div().grow_min_h().child(view)
        )
        .into_any_element()
    }

    pub(super) fn render_terminal_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = self.back_control(cx);
        let Some(column) = &self.column else {
            return crate::empty();
        };
        let chat = column.chat(cx);
        let wanted = chat.read(cx).wants_terminal_page(cx).is_some();
        let page = chat.update(cx, |chat, cx| chat.terminal_page(window, cx));
        if !wanted && self.destination(cx) == Destination::Terminal {
            let window_state = self.window_state.clone();
            window.defer(cx, move |_, cx| {
                window_state.update(cx, |state, cx| state.back(cx));
            });
        }
        let (title, body) = page.unwrap_or_else(|| (tr!("terminal.title").into(), crate::empty()));
        kids!(
            page_surface(window, cx),
            nav_bar(back, nav_heading(title, None, None, cx), vec![], window, cx),
            div().grow_min_h().child(body)
        )
        .into_any_element()
    }

    pub(super) fn open_panels(&mut self, cx: &mut Context<Self>) {
        let showing = self.current_link(cx).is_some_and(|link| {
            let session = self.page_thread(cx).map(|thread| thread.session_id);
            let panel = link.store.read(cx).panel_state_for(session.as_deref());
            if self.panel_shows_terminal {
                panel.terminal_open
            } else {
                panel.right_panel_open
            }
        });
        if !showing {
            self.show_panel(
                if self.panel_shows_terminal {
                    "terminal"
                } else {
                    "diff"
                },
                cx,
            );
        }
        self.go(Destination::Panel, cx);
    }

    pub(super) fn show_panel(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if let Some(pending) = &mut self.pending_navigation_restore {
            pending.panel = match id {
                "terminal" => NavigationPanel::Terminal,
                "plan" => NavigationPanel::Plan,
                "agents" => NavigationPanel::Agents,
                "pr" => NavigationPanel::PullRequests,
                "preview" => NavigationPanel::Preview,
                _ => NavigationPanel::Diff,
            };
            pending.panel_open = true;
        }
        let Some(store) = self.store(cx) else {
            return;
        };
        let session = self.page_thread(cx).map(|thread| thread.session_id);
        let panel = store.read(cx).panel_state_for(session.as_deref());
        self.panel_shows_terminal = id == "terminal";
        store.update(cx, |store, cx| match id {
            "terminal" => {
                if !panel.terminal_open
                    && let Some(session) = &session
                {
                    store.toggle_terminal_panel_for(session.clone(), cx);
                }
            }
            tab => {
                let tab = match tab {
                    "plan" => RightTab::Plan,
                    "agents" => RightTab::Agents,
                    "pr" => RightTab::PullRequests,
                    "preview" => RightTab::Preview,
                    _ => RightTab::Diff,
                };
                if !(panel.right_panel_open && panel.right_tab == tab)
                    && let Some(session) = &session
                {
                    store.toggle_tab_panel_for(session, tab, cx);
                }
            }
        });
        self.schedule_navigation_save(cx);
        cx.notify();
    }

    pub(super) fn begin_edge_back(
        &mut self,
        origin: gpui::Point<Pixels>,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .page_back
            .as_ref()
            .is_some_and(|page| page.target.is_some())
        {
            return;
        }
        let sheet = crate::overlay::active_sheet(window, cx);
        self.page_back = if sheet.is_none()
            && self.compact(cx)
            && !crate::window_seam::keyboard_covers_window(window)
        {
            let mut views = self.nav.read(cx).views().cloned().collect::<Vec<_>>();
            views.pop().and_then(|current| {
                views.pop().map(|previous| PageBack {
                    previous,
                    current,
                    progress: 0.,
                    target: None,
                })
            })
        } else {
            None
        };
        self.back_swipe = Some(BackSwipe {
            origin,
            progress: crate::edge_back::BackProgress {
                width,
                ..Default::default()
            },
            sheet,
            last_moved_at: cx.background_executor().now(),
            finished: false,
        });
    }

    pub(super) fn move_edge_back(
        &mut self,
        phase: TouchPhase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(swipe) = &mut self.back_swipe else {
            return;
        };
        if swipe.finished {
            return;
        }
        let ended = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        let commit = phase == TouchPhase::Ended && swipe.progress.commits();
        let progress = swipe.progress.progress();
        if let Some(sheet) = &swipe.sheet {
            let close = sheet.update(cx, |sheet, cx| {
                sheet.dragging = !ended;
                sheet.progress = if ended {
                    if commit { 1. } else { 0. }
                } else {
                    progress
                };
                App::notify(cx, sheet.parent);
                sheet.close.clone()
            });
            if commit {
                close(window, cx);
            }
        } else if let Some(page) = &mut self.page_back {
            page.progress = progress;
            if ended {
                page.target = Some(if commit { 1. } else { 0. });
            }
        } else if commit {
            self.back(window, cx);
        }
        if ended && let Some(swipe) = &mut self.back_swipe {
            swipe.finished = true;
        }
        cx.notify();
    }

    pub(super) fn swipe_back_stack(
        &self,
        stack: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shell = cx.entity().downgrade();
        div().relative().size_full().children([
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hitbox, window, _| {
                    window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, window, cx| {
                        if !phase.capture() {
                            return;
                        }
                        let gpui::ScrollDelta::Pixels(delta) = event.delta else {
                            return;
                        };
                        let Some(shell) = shell.upgrade() else { return };
                        shell.update(cx, |shell, cx| {
                            if delta.y != px(0.) {
                                shell.move_edge_back(TouchPhase::Cancelled, window, cx);
                                return;
                            }
                            if event.touch_phase == TouchPhase::Started {
                                shell.back_swipe = None;
                                if (crate::overlay::active_sheet(window, cx).is_none()
                                    && (!hitbox.should_handle_scroll(window)
                                        || gpui_base::GlobalState::is_in_deferred_context(cx)
                                        || shell.window_state.read(cx).palette_mounted()
                                        || !shell.compact(cx)
                                        || shell.nav.read(cx).depth() <= 1))
                                    || !bounds.contains(&event.position)
                                    || event.position.x - bounds.left()
                                        > crate::edge_back::EDGE_WIDTH
                                {
                                    return;
                                }
                                shell.begin_edge_back(
                                    event.position,
                                    bounds.size.width,
                                    window,
                                    cx,
                                );
                            }
                            let Some(swipe) = shell.back_swipe.as_mut() else {
                                return;
                            };
                            if event.position != swipe.origin {
                                return;
                            }
                            cx.stop_propagation();
                            if swipe.finished {
                                return;
                            }
                            let now = cx.background_executor().now();
                            swipe.progress.travel += delta.x;
                            if event.touch_phase == TouchPhase::Moved && delta.x != px(0.) {
                                let elapsed = now.duration_since(swipe.last_moved_at).as_secs_f32();
                                swipe.progress.velocity = f32::from(delta.x) / elapsed.max(0.001);
                                swipe.last_moved_at = now;
                            }
                            if !matches!(
                                event.touch_phase,
                                TouchPhase::Ended | TouchPhase::Cancelled
                            ) {
                                shell.move_edge_back(event.touch_phase, window, cx);
                            }
                            let Some(swipe) = shell.back_swipe.as_mut() else {
                                return;
                            };
                            if matches!(
                                event.touch_phase,
                                TouchPhase::Ended | TouchPhase::Cancelled
                            ) {
                                if now.duration_since(swipe.last_moved_at)
                                    > Duration::from_millis(100)
                                {
                                    swipe.progress.velocity = 0.;
                                }
                                let origin = swipe.origin;
                                shell.move_edge_back(event.touch_phase, window, cx);
                                if event.touch_phase == TouchPhase::Ended {
                                    crate::edge_back::catch_fling(origin, window, cx);
                                }
                            }
                        });
                    });
                },
            )
            .fill_abs()
            .into_any_element(),
            stack.into_any_element(),
        ])
    }

    pub(super) fn render_compact(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.nav.read(cx).is_empty() {
            self.sync_nav(NavMotion::Immediate, cx);
        }
        if self.pages_changing.take() {
            window.request_animation_frame();
        } else {
            self.keep_lead_beneath(window, cx);
            self.release_leaving(cx);
        }
        let width = window.viewport_size().width;
        if self.page_back.is_none() {
            crate::edge_back::settle("page-edge-back", 0., true, window, cx);
        }
        let interactive = self.page_back.as_ref().map(|page| {
            let progress = crate::edge_back::settle(
                "page-edge-back",
                page.target.unwrap_or(page.progress),
                page.target.is_none(),
                window,
                cx,
            );
            (
                page.previous.clone(),
                page.current.clone(),
                progress,
                page.target,
            )
        });
        let interactive = interactive.and_then(|(previous, current, progress, target)| {
            if target == Some(progress) {
                self.page_back = None;
                if target == Some(1.) {
                    self.back(window, cx);
                    self.sync_nav(NavMotion::Immediate, cx);
                }
                None
            } else {
                Some((previous, current, progress))
            }
        });
        let stack = if let Some((previous, current, progress)) = interactive {
            let offset = crate::edge_back::BackProgress::offset(progress, width);
            let underneath = (offset - width) * 0.25;
            kids!(
                div().relative().size_full().overflow_hidden(),
                kids!(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(underneath)
                        .right(-underneath),
                    previous,
                    div()
                        .fill_abs()
                        .bg(gpui::black().opacity(0.15 * (1. - progress)))
                ),
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(offset)
                    .right(-offset)
                    .child(current),
                div().fill_abs().occlude()
            )
            .into_any_element()
        } else {
            let pages_changing = self.pages_changing.clone();
            NavStack::new(&self.nav)
                .size_full()
                .overflow_hidden()
                .transition(Transition::new(STEP))
                .item(move |page, _, _| {
                    if page.phase() == PresencePhase::Exiting {
                        pages_changing.set(true);
                    }
                    let rest = 1. - page.progress();
                    let (offset, opacity) = match (page.phase(), page.operation()) {
                        (PresencePhase::Entering, Some(NavOperation::Pop)) => {
                            (width * -0.25 * rest, 1.)
                        }
                        (PresencePhase::Entering, Some(_)) => (width * rest, page.progress()),
                        (PresencePhase::Exiting, Some(NavOperation::Pop)) => {
                            (width * page.progress(), 1.)
                        }
                        (PresencePhase::Exiting, Some(_)) => (width * -0.25 * page.progress(), 1.),
                        _ => (px(0.), 1.),
                    };
                    crate::motion::faded::faded(
                        opacity,
                        page.left(offset).right(px(0.) - offset).opacity(opacity),
                    )
                    .into_any_element()
                })
                .into_any_element()
        };
        kids!(Self::bind_shell_actions(
            v_flex()
                .id("app-shell")
                .relative()
                .size_full()
                .bg(crate::material::content_surface(cx))
                .fg(cx)
                .text_token(&cx.theme().tokens.typography.md),
            cx,
        ), stack, if self.current_link(cx).is_some() => self.palette.clone())
        .into_any_element()
    }
}
