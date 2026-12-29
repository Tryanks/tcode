use super::*;
use crate::material::{MachineFace, machine_square};

impl SettingsPage {
    pub(super) fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.host_permissions = None;
        if !self.section_applies(section, cx) {
            self.leave_inapplicable_section(cx);
            Self::return_to_settings_root(&self.window_state, cx);
            cx.notify();
            return;
        }
        self.section = section;
        self.sync_holds(cx);
        self.window_state.update(cx, |state, cx| {
            if state.compact {
                state.go(crate::window_state::Destination::SettingsSection, cx);
            }
        });
        cx.notify();
    }

    pub(crate) fn section_title(&self, cx: &App) -> SharedString {
        if self.section == Section::ProjectThreadRules
            && self.window_state.read(cx).destination()
                != crate::window_state::Destination::SettingsThreadRules
        {
            return Section::Threads.label();
        }
        if self.section == Section::SourceControlHost {
            return match &self.source_control_host {
                Some(editor)
                    if self.window_state.read(cx).destination()
                        == crate::window_state::Destination::SettingsSourceControlHost =>
                {
                    editor.read(cx).host.clone().into()
                }
                _ => Section::SourceControl.label(),
            };
        }
        if self.section == Section::ProjectThreadRules
            && let Some(editor) = &self.project_rules_editor
        {
            return editor.read(cx).project.name.clone().into();
        }
        if self.section == Section::Harness {
            if self.window_state.read(cx).destination()
                != crate::window_state::Destination::SettingsHarness
            {
                return Section::Providers.label();
            }
            if let Some(page) = &self.harness_page {
                return crate::harness_dialog::harness_name(
                    self.store.read(cx),
                    page.read(cx).harness(),
                )
                .into();
            }
        }
        if self.section == Section::Collaboration
            && self.window_state.read(cx).destination()
                == crate::window_state::Destination::SettingsCollaboration
            && let Some(title) = self.collaborations_panel.read(cx).page_title(cx)
        {
            return title;
        }
        self.section.label()
    }

    fn nav_item(
        &self,
        section: Section,
        popover: Option<&Entity<gpui_base::PopoverState>>,
        cx: &mut Context<Self>,
    ) -> TabItem {
        let popover = popover.cloned();
        let item = TabItem::new(section.id(), section.label())
            .selected(self.section == section)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_section(section, cx);
                if let Some(popover) = &popover {
                    popover.update(cx, |state, cx| state.dismiss(window, cx));
                }
            }));
        if self.offers_update(section, cx) {
            item.trailing(|_, cx| {
                about::update_dot(cx)
                    .mr_1()
                    .dbg("settings-nav-about-update")
                    .into_any_element()
            })
        } else {
            item
        }
    }

    fn offers_update(&self, section: Section, cx: &App) -> bool {
        section == Section::About && about::update_offered(self.store.read(cx), cx)
    }

    pub(crate) fn machine_title(&self, cx: &mut App) -> Option<SharedString> {
        (self.subject(cx) == Subject::OtherMachine)
            .then(|| crate::machines::host_title(&self.store, cx))
    }

    pub(super) fn section_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity();
        gpui_base::h_flex()
            .flex_none()
            .px(cx.theme().tokens.spacing.md)
            .pt(cx.theme().tokens.spacing.sm)
            .child(
                crate::widgets::Popover::new("settings-navigation")
                    .trigger(
                        Button::new("settings-section")
                            .ghost_sm()
                            .label(self.section_title(cx))
                            .icon(IconName::ChevronDown),
                    )
                    .content(move |_, window, cx| {
                        let popover = cx.entity();
                        let height = window.viewport_size().height
                            - px(crate::window_caption::CAPTION_STRIP_HEIGHT) * 4.;
                        page.update(cx, |page, cx| {
                            div()
                                .max_h(height)
                                .flex()
                                .child(page.render_nav(Some(&popover), cx))
                        })
                    }),
            )
    }

    pub(super) fn render_nav(
        &self,
        popover: Option<&Entity<gpui_base::PopoverState>>,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let spacing = cx.theme().tokens.spacing;
        let items = self
            .sections(cx)
            .into_iter()
            .map(|section| self.nav_item(section, popover, cx))
            .collect::<Vec<_>>();
        v_flex()
            .id("settings-nav-scroll")
            .flex_none()
            .max_h_full()
            .p(spacing.sm)
            .overflow_y_scroll()
            .child(
                TabBar::new("settings-nav-tabs")
                    .list()
                    .aria_label(tr!("settings.title"))
                    .items(items),
            )
    }

    pub(crate) fn render_compact_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self
            .sections(cx)
            .into_iter()
            .map(|section| self.compact_section_row(section, cx))
            .collect::<Vec<_>>();
        crate::scroll::page_viewport(
            "settings-section-bounce",
            &self.section_scroll,
            div()
                .id("settings-section-list")
                .grow_min_h()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&self.section_scroll)
                .child(
                    v_flex()
                        .w_full()
                        .px(px(crate::material::COMPACT_PAGE_INSET))
                        .children(rows),
                ),
        )
        .into_any_element()
    }

    pub(super) fn compact_section_row(
        &self,
        section: Section,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = section.label();
        kids!(
            crate::material::flat_row(
                crate::material::accessible_clickable(
                    gpui_base::h_flex(),
                    section.id(),
                    Role::Button,
                    label.clone(),
                    cx,
                ),
                true,
                cx,
            )
            .debug_selector(move || section.id().into())
            .cursor_pointer()
            .text_body(true, cx)
            .font_weight(gpui::FontWeight::MEDIUM),
            div().flex_1().child(fade_text(label)),
            if self.offers_update(section, cx) => about::update_dot(cx).dbg("settings-nav-about-update"),
            crate::muted_icon(IconName::ChevronRight, cx)
        )
        .on_click(cx.listener(move |this, _, _, cx| this.select_section(section, cx)))
        .into_any_element()
    }
}

struct MachineTab {
    host: HostKey,
    title: SharedString,
    note: Option<SharedString>,
    connection: Option<SharedString>,
    face: MachineFace,
}

fn machine_tab(store: &Entity<WorkspaceStore>, cx: &mut App) -> MachineTab {
    let host = store.read(cx).host_key();
    let (own_name, icon) = match &host {
        HostKey::Local => (
            crate::machines::own_name(store, cx),
            crate::machines::group_machines(store, cx)
                .into_iter()
                .find(|machine| machine.this_machine)
                .and_then(|machine| machine.icon),
        ),
        HostKey::Remote(id) => (
            None,
            crate::machines::saved(id, cx).and_then(|saved| saved.icon),
        ),
    };
    let this_machine = crate::machines::host_title(store, cx);
    let (title, note) = match own_name {
        Some(name) => (name.into(), Some(this_machine)),
        None => (this_machine, None),
    };
    let face = match (icon, &host) {
        (None, HostKey::Local) => MachineFace::Glyph(IconName::Laptop),
        (icon, _) => MachineFace::named(&title, icon.as_deref()),
    };
    MachineTab {
        connection: (host != HostKey::Local)
            .then(|| crate::remote::connection_label(store.read(cx), cx).into()),
        host,
        title,
        note,
        face,
    }
}

fn machines(page: &Entity<SettingsPage>, cx: &mut App) -> Option<(Vec<MachineTab>, HostKey)> {
    let (hosts, shown) = {
        let page = page.read(cx);
        if page.capabilities.fixed_machine {
            return None;
        }
        let shown = match page.subject(cx) {
            Subject::ThisDevice => HostKey::Local,
            Subject::ThisMachine | Subject::OtherMachine => page.store.read(cx).host_key(),
        };
        (page.hosts.clone(), shown)
    };
    let mut tabs = hosts
        .iter()
        .map(|store| machine_tab(store, cx))
        .collect::<Vec<_>>();
    match tabs.iter().position(|tab| tab.host == HostKey::Local) {
        Some(this_machine) => tabs[..=this_machine].rotate_right(1),
        None => tabs.insert(
            0,
            MachineTab {
                host: HostKey::Local,
                title: tr!("settings.this_device").into(),
                note: None,
                connection: None,
                face: MachineFace::Glyph(IconName::Smartphone),
            },
        ),
    }
    (tabs.len() > 1).then_some((tabs, shown))
}

pub(crate) fn machine_body(
    page: &Entity<SettingsPage>,
    body: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let clip = v_flex().grow_min_h().overflow_hidden();
    let Some((tabs, shown)) = machines(page, cx) else {
        return clip.child(body);
    };
    let order = tabs.into_iter().map(|tab| tab.host).collect::<Vec<_>>();
    let place = |host: &HostKey| order.iter().position(|tab| tab == host);
    let from = window.use_keyed_state("settings-machine-from", cx, |_, _| (shown.clone(), 1f32));
    let (last, side) = from.read(cx).clone();
    let side = if last == shown {
        side
    } else {
        let side = if place(&shown) < place(&last) {
            -1.
        } else {
            1.
        };
        from.update(cx, |from, _| *from = (shown.clone(), side));
        side
    };
    let entering = crate::motion::Clock::Element.entered(
        "settings-machine-body",
        shown,
        &crate::motion::Curve::STEP,
        window,
        cx,
    );
    let offset = MACHINE_TRAVEL * side * (1. - entering);
    clip.child(
        v_flex()
            .relative()
            .grow_min_h()
            .left(offset)
            .right(-offset)
            .opacity(entering)
            .child(body),
    )
}

const MACHINE_TRAVEL: Pixels = px(32.);

pub(crate) fn machine_tabs(
    page: &Entity<SettingsPage>,
    compact: bool,
    cx: &mut App,
) -> Option<TabBar> {
    let (tabs, shown) = machines(page, cx)?;
    let (hosts, window_state) = {
        let page = page.read(cx);
        (page.hosts.clone(), page.window_state.clone())
    };
    Some(
        TabBar::new("settings-machines")
            .compact(compact)
            .map(|tabs| {
                if compact {
                    tabs.outlined()
                        .edge_fades(crate::material::content_surface(cx))
                        .px(px(crate::material::COMPACT_PAGE_INSET))
                } else {
                    tabs.folder().edge_fades(cx.theme().muted)
                }
            })
            .aria_label(tr!("settings.choose_host"))
            .items(tabs.into_iter().map(|tab| {
                let window_state = window_state.clone();
                let host = tab.host.clone();
                let linked = hosts.iter().any(|store| store.read(cx).host_key() == host);
                TabItem::new(ss!("settings-machine-{}", host.name()), tab.title)
                    .selected(host == shown)
                    .when_some(tab.note, TabItem::note)
                    .when_some(tab.connection, TabItem::tooltip)
                    .leading(move |_, cx| {
                        machine_square(&tab.face, px(20.), cx)
                            .bg(crate::material::content_surface(cx))
                            .into_any_element()
                    })
                    .on_click(move |_, _, cx| {
                        if linked {
                            crate::shell::choose_settings_host(host.clone(), cx);
                        } else {
                            window_state.update(cx, |state, cx| {
                                state.settings_host = Some(host.clone());
                                cx.notify();
                            });
                        }
                    })
            })),
    )
}

pub(crate) fn popup_header(page: &Entity<SettingsPage>, cx: &mut App) -> gpui::Div {
    let tabs = machine_tabs(page, false, cx);
    let joined = tabs.is_some();
    let title = match tabs {
        Some(tabs) => tabs.into_any_element(),
        None => crate::material::bar_title(tr!("settings.title"), cx).into_any_element(),
    };
    let window_state = page.read(cx).window_state.clone();
    let bar = crate::settings_rows::content_header(
        "settings-header",
        div().grow_min().child(title),
        "settings-close",
        tr!("settings.close"),
        &window_state,
        cx,
    );
    div()
        .relative()
        .flex_none()
        .when(joined, |strip| {
            strip.bg(cx.theme().muted).child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(cx.theme().border),
            )
        })
        .child(bar.when(joined, |bar| bar.h_auto().pl(px(10.))))
}
