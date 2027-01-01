use super::*;
use crate::material::{MachineFace, machine_square};

impl SettingsPage {
    pub(super) fn select_section(&mut self, section: Section, cx: &mut ModelCx<Self>) {
        self.host_permissions = None;
        if !self.section_applies(section, cx) {
            self.leave_inapplicable_section(cx);
            Self::return_to_settings_root(&self.window_state, cx);
            cx.changed();
            return;
        }
        self.section = section;
        self.sync_holds(cx);
        self.window_state.update(cx, |state, cx| {
            if state.compact {
                state.go(crate::window_state::Destination::SettingsSection, cx);
            }
        });
        cx.changed();
    }

    pub(crate) fn section_title(&self, cx: &ClientUi) -> SmolStr {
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
        popover: Option<&Model<crate::widgets::popover::PopoverState>>,
        cx: &mut ModelCx<Self>,
    ) -> TabItem {
        let popover = popover.cloned();
        let item = TabItem::new(section.id(), section.label())
            .icon(section.icon())
            .selected(self.section == section)
            .on_activate(cx.handler(move |this, _, window, cx| {
                this.select_section(section, cx);
                if let Some(popover) = &popover {
                    popover.update(cx, |state, cx| state.dismiss(window, cx));
                }
            }));
        if self.offers_update(section, cx) {
            item.trailing(|_, cx| {
                about::update_dot(cx)
                    .margin_right(4.0)
                    .dbg("settings-nav-about-update")
                    .widget()
            })
        } else {
            item
        }
    }

    fn offers_update(&self, section: Section, cx: &ClientUi) -> bool {
        section == Section::About && about::update_offered(self.store.read(cx), cx)
    }

    pub(crate) fn machine_title(&self, cx: &mut ClientUi) -> Option<SmolStr> {
        (self.subject(cx) == Subject::OtherMachine)
            .then(|| crate::machines::host_title(&self.store, cx))
    }

    pub(super) fn section_menu(&self, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let page = cx.owner();
        crate::scene::hstack()
            .fixed()
            .pad_x(cx.theme().tokens.spacing.md)
            .pad_top(cx.theme().tokens.spacing.sm)
            .child(
                crate::widgets::Popover::new("settings-navigation")
                    .trigger(
                        Button::new("settings-section")
                            .ghost_sm()
                            .label(self.section_title(cx))
                            .icon(IconName::ChevronDown),
                    )
                    .content(move |_, window, cx| {
                        let popover = cx.owner();
                        let height = window.viewport_size().height
                            - (crate::window_caption::CAPTION_STRIP_HEIGHT) * 4.;
                        page.update(cx, |page, cx| {
                            block()
                                .max_height(height)
                                .horizontal()
                                .child(page.render_nav(Some(&popover), cx))
                        })
                    }),
            )
    }

    pub(super) fn render_nav(
        &self,
        popover: Option<&Model<crate::widgets::popover::PopoverState>>,
        cx: &mut ModelCx<Self>,
    ) -> impl crate::scene::IntoWidget {
        let spacing = cx.theme().tokens.spacing;
        let items = self
            .sections(cx)
            .into_iter()
            .map(|section| self.nav_item(section, popover, cx))
            .collect::<Vec<_>>();
        vstack()
            .id("settings-nav-scroll")
            .fixed()
            .max_height(crate::scene::fraction(1.))
            .pad(spacing.sm)
            .overflow_y_scroll()
            .child(
                TabBar::new("settings-nav-tabs")
                    .list()
                    .aria_label(tr!("settings.title"))
                    .items(items),
            )
    }

    pub(crate) fn render_compact_list(&self, cx: &mut ModelCx<Self>) -> Widget {
        let rows = self
            .sections(cx)
            .into_iter()
            .map(|section| self.compact_section_row(section, cx))
            .collect::<Vec<_>>();
        crate::scroll::page_viewport(
            "settings-section-bounce",
            &self.section_scroll,
            block()
                .id("settings-section-list")
                .grow_min_h()
                .overflow_y_scroll()
                .track_scroll(&self.section_scroll)
                .child(vstack().fill_width().children(rows)),
        )
        .widget()
    }

    pub(super) fn compact_section_row(&self, section: Section, cx: &mut ModelCx<Self>) -> Widget {
        let label = section.label();
        let row = kids!(
            crate::material::list_row(section.id(), label.clone(), cx)
                .test_id(move || section.id().into())
                .text_body(true, cx)
                .font_weight(500),
            crate::muted_icon(section.icon(), cx),
            block().grow().child(fade_text(label)),
            if self.offers_update(section, cx) => about::update_dot(cx).dbg("settings-nav-about-update"),
            crate::muted_icon(IconName::ChevronRight, cx)
        )
        .on_activate(cx.handler(move |this, _, _, cx| this.select_section(section, cx)));
        kids!(
            vstack().fill_width(),
            crate::material::row_hairline(crate::material::COMPACT_PAGE_INSET, cx),
            row
        )
        .widget()
    }
}

struct MachineTab {
    host: HostKey,
    title: SmolStr,
    note: Option<SmolStr>,
    connection: Option<SmolStr>,
    face: MachineFace,
}

fn machine_tab(store: &Model<WorkspaceStore>, cx: &mut ClientUi) -> MachineTab {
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

fn machines(page: &Model<SettingsPage>, cx: &mut ClientUi) -> Option<(Vec<MachineTab>, HostKey)> {
    let (hosts, shown) = {
        let page = page.read(cx);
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
    page: &Model<SettingsPage>,
    body: impl IntoWidget,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Block {
    let clip = vstack().grow_min_h().clip();
    let Some((tabs, shown)) = machines(page, cx) else {
        return clip.child(body);
    };
    let order = tabs.into_iter().map(|tab| tab.host).collect::<Vec<_>>();
    let place = |host: &HostKey| order.iter().position(|tab| tab == host);
    let from = window.local("settings-machine-from", cx, |_, _| (shown.clone(), 1f32));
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
        vstack()
            .grow_min_h()
            .left(offset)
            .right(-offset)
            .opacity(entering)
            .child(body),
    )
}

const MACHINE_TRAVEL: f32 = 32.;

pub(crate) fn machine_tabs(
    page: &Model<SettingsPage>,
    compact: bool,
    cx: &mut ClientUi,
) -> Option<TabBar> {
    let (tabs, shown) = machines(page, cx)?;
    let (hosts, window_state) = {
        let page = page.read(cx);
        (page.hosts.clone(), page.window_state.clone())
    };
    Some(
        TabBar::new("settings-machines")
            .compact(compact)
            .map_view(|tabs| {
                if compact {
                    tabs.outlined()
                        .edge_fades(crate::material::content_surface(cx))
                        .pad_x(crate::material::COMPACT_PAGE_INSET)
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
                        machine_square(&tab.face, 20., cx)
                            .background(crate::material::content_surface(cx))
                            .widget()
                    })
                    .on_activate(move |_, _, cx| {
                        if linked {
                            crate::shell::choose_settings_host(host.clone(), cx);
                        } else {
                            window_state.update(cx, |state, cx| {
                                state.settings_host = Some(host.clone());
                                cx.changed();
                            });
                        }
                    })
            })),
    )
}

pub(crate) fn popup_header(page: &Model<SettingsPage>, cx: &mut ClientUi) -> crate::scene::Block {
    let tabs = machine_tabs(page, false, cx);
    let joined = tabs.is_some();
    let title = match tabs {
        Some(tabs) => tabs.widget(),
        None => crate::material::bar_title(tr!("settings.title"), cx).widget(),
    };
    let window_state = page.read(cx).window_state.clone();
    let bar = crate::settings_rows::content_header(
        "settings-header",
        block().grow_min().child(title),
        "settings-close",
        tr!("settings.close"),
        &window_state,
        cx,
    );
    block()
        .fixed()
        .when(joined, |strip| {
            strip.background(cx.theme().muted).child(
                block()
                    .absolute()
                    .left(0.0)
                    .right(0.0)
                    .bottom(0.0)
                    .height(1.)
                    .background(cx.theme().border),
            )
        })
        .child(bar.when(joined, |bar| {
            bar.height(crate::scene::Length::Auto).pad_left(10.)
        }))
}
