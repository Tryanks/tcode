use super::*;

impl SettingsPage {
    pub(super) fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.host_permissions = None;
        if !self.section_applies(&section, cx) {
            self.section = Section::General;
            self.sync_holds(cx);
            Self::return_to_settings_root(&self.window_state, cx);
            cx.notify();
            return;
        }
        self.section = section;
        self.sync_holds(cx);
        if section.advanced() {
            self.advanced_expanded = Some(true);
        }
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
        self.section.label()
    }

    pub(super) fn nav_item(&self, section: Section, cx: &mut Context<Self>) -> TabItem {
        let item = TabItem::new(section.id(), section.label())
            .icon(section.icon())
            .selected(self.section == section)
            .on_click(cx.listener(move |this, _, _, cx| this.select_section(section, cx)));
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

    pub(super) fn group_caption(&self, group: SectionGroup, cx: &mut Context<Self>) -> AnyElement {
        let (label, selector) = match group {
            SectionGroup::Device => (tr_s!("settings.this_device"), "settings-device-caption"),
            SectionGroup::Machine if self.settings_hosts(cx).len() > 1 => {
                return self.host_selector(cx);
            }
            SectionGroup::Machine => {
                let name = crate::machines::own_name(&self.store, cx);
                let label = self.store.read(cx).space_label().unwrap_or_else(|| {
                    name.map_or_else(
                        || tr_s!("settings.machine_settings_fallback"),
                        |name| tr_s!("settings.machine_settings", name = name),
                    )
                });
                (label, "settings-machine-caption")
            }
        };
        crate::material::group_caption(label, cx)
            .debug_selector(move || selector.into())
            .into_any_element()
    }

    pub(super) fn host_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.store.read(cx).host_key();
        let options = self
            .settings_hosts(cx)
            .into_iter()
            .map(|store| {
                let label = crate::machines::host_title(store, cx);
                let host = store.read(cx).host_key();
                SelectRowOption {
                    id: format!("settings-host-{}", host.name()).into(),
                    label,
                    description: None,
                    selected: host == shown,
                    value: host,
                }
            })
            .collect();
        let label = tr!(
            "settings.machine_settings",
            name = crate::machines::host_title(&self.store, cx)
        );
        let trigger = Button::new_dbg("settings-host-selector")
            .text()
            .xsmall()
            .aria_label(tr!("settings.choose_host"))
            .child(kids!(
                gpui_base::h_flex().gap_1().text_caption(cx),
                fade_text(label),
                crate::muted_icon(IconName::ChevronDown, cx)
            ));
        gpui_base::h_flex()
            .pl(px(crate::material::CARD_INSET))
            .pb(cx.theme().tokens.spacing.sm)
            .child(crate::settings_rows::select_menu(
                trigger,
                "settings-host-popover",
                "settings-host-menu",
                200.,
                tr!("settings.choose_host").into(),
                options,
                self.window_state.read(cx).compact,
                |host, _, cx| crate::shell::choose_settings_host(host, cx),
                cx,
            ))
            .into_any_element()
    }

    pub(crate) fn fade_rail(this: &Entity<Self>, opacity: f32, cx: &mut App) {
        if this.read(cx).rail_opacity != opacity {
            this.update(cx, |page, _| page.rail_opacity = opacity);
        }
    }

    pub(super) fn advanced_expanded(&self) -> bool {
        self.advanced_expanded
            .unwrap_or(!self.capabilities.folds_advanced())
    }

    pub(super) fn advanced_toggle(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let spacing = &cx.theme().tokens.spacing;
        gpui_base::h_flex()
            .pl(px(crate::material::CARD_INSET))
            .pt(spacing.sm)
            .pb(spacing.sm)
            .child(AdvancedToggle {
                expanded: self.advanced_expanded(),
                on_click: Rc::new(cx.listener(|this, _, _, cx| {
                    this.advanced_expanded = Some(!this.advanced_expanded());
                    cx.notify();
                })),
            })
    }

    pub(super) fn back_row(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        crate::material::bar(
            "settings-back-bar",
            crate::material::Bar::Toolbar,
            false,
            cx,
        )
        .child(kids!(
            crate::material::selectable_row(
                crate::material::accessible_clickable(
                    gpui_base::h_flex(),
                    "settings-back",
                    Role::Button,
                    tr!("settings.back"),
                    cx,
                ),
                false,
                false,
                cx,
            )
            .flex_1()
            .text_body(false, cx)
            .text_color(cx.theme().sidebar_foreground)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.window_state
                    .update(cx, |state, cx| state.close_settings(cx));
            })),
            crate::muted_icon(IconName::ArrowLeft, cx),
            fade_text(tr!("settings.back"))
        ))
    }

    pub(super) fn render_nav(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let spacing = cx.theme().tokens.spacing;
        let mark = Rc::new(crate::widgets::tabs::Glide::new(
            &"settings-rail".into(),
            Some(crate::widgets::tabs::item_key(&self.section.id().into())),
            window,
            cx,
        ));
        let mut tabs = v_flex()
            .relative()
            .flex_none()
            .px(spacing.sm)
            .gap(spacing.xxs)
            .child(mark.rail(cx));
        for (index, group) in [SectionGroup::Device, SectionGroup::Machine]
            .into_iter()
            .enumerate()
        {
            let sections = SECTIONS
                .iter()
                .copied()
                .filter(|section| section.group() == group && self.section_applies(section, cx))
                .collect::<Vec<_>>();
            if sections.is_empty() {
                continue;
            }
            tabs = tabs.child(
                div()
                    .when(index > 0, |caption| caption.pt(spacing.md))
                    .child(self.group_caption(group, cx)),
            );
            let plain = sections
                .iter()
                .copied()
                .filter(|section| !section.advanced())
                .map(|section| self.nav_item(section, cx))
                .collect::<Vec<_>>();
            tabs = tabs.child(
                TabBar::new(if group == SectionGroup::Device {
                    "settings-nav-tabs"
                } else {
                    "settings-machine-tabs"
                })
                .rail()
                .shared_mark(mark.clone())
                .aria_label(tr!("settings.title"))
                .items(plain),
            );
            if sections.iter().any(|section| section.advanced()) {
                tabs = kids!(
                    tabs,
                    self.advanced_toggle(cx),
                    crate::widgets::Collapsible::new(
                        "settings-advanced-tabs-fold",
                        self.advanced_expanded(),
                    )
                    .motion(&self.motion)
                    .w_full()
                    .content(
                        TabBar::new("settings-advanced-tabs")
                            .rail()
                            .shared_mark(mark.clone())
                            .aria_label(tr!("settings.advanced"))
                            .items(
                                sections
                                    .into_iter()
                                    .filter(|section| section.advanced())
                                    .map(|section| self.nav_item(section, cx))
                                    .collect::<Vec<_>>(),
                            ),
                    )
                );
            }
        }
        let seam = crate::window_seam::insets_along(
            "settings-rail-seam",
            gpui::Edges {
                right: false,
                ..gpui::Edges::all(true)
            },
            window,
            cx,
        );
        kids!(
            v_flex()
                .flex_none()
                .w(px(NAV_WIDTH) + seam.left)
                .h_full()
                .pt(seam.top)
                .pb(seam.bottom)
                .pl(seam.left)
                .opacity(self.rail_opacity)
                .bg(cx.theme().sidebar),
            window_drag_area(
                "settings-nav-drag",
                crate::material::bar("settings-nav-strip", crate::material::Bar::Strip, false, cx,)
                    .pl(window_caption::traffic_light_inset(window, cx).max(spacing.sm)),
                window,
                cx,
            )
            .child(crate::material::brand_wordmark(cx)),
            v_flex()
                .id("settings-nav-scroll")
                .grow_min_h()
                .overflow_y_scroll()
                .child(tabs),
            div().flex_none().child(self.back_row(cx))
        )
    }

    pub(crate) fn render_compact_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let advanced_expanded = self.advanced_expanded();
        let mut column = v_flex()
            .w_full()
            .p(px(crate::material::COMPACT_PAGE_INSET))
            .gap(crate::material::section_gap(cx));
        for group in [SectionGroup::Device, SectionGroup::Machine] {
            let rows = |advanced: bool, cx: &mut Context<Self>| {
                SECTIONS
                    .iter()
                    .copied()
                    .filter(|section| {
                        section.group() == group
                            && section.advanced() == advanced
                            && self.section_applies(section, cx)
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|section| self.compact_section_row(section, cx))
                    .collect::<Vec<_>>()
            };
            let plain = rows(false, cx);
            let advanced = rows(true, cx);
            if plain.is_empty() && advanced.is_empty() {
                continue;
            }
            let mut card = v_flex().w_full().child(self.group_caption(group, cx));
            if !plain.is_empty() {
                card = card.child(crate::material::grouped(plain, cx));
            }
            if !advanced.is_empty() {
                card = kids!(
                    card,
                    self.advanced_toggle(cx),
                    crate::widgets::Collapsible::new(
                        "settings-advanced-list-fold",
                        advanced_expanded,
                    )
                    .motion(&self.motion)
                    .w_full()
                    .content(crate::material::grouped(advanced, cx))
                );
            }
            column = column.child(card);
        }
        crate::scroll::page_viewport(
            "settings-section-bounce",
            &self.section_scroll,
            div()
                .id("settings-section-list")
                .grow_min_h()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&self.section_scroll)
                .child(column),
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
            crate::material::list_row(section.id(), label.clone(), cx)
                .debug_selector(move || section.id().into())
                .text_body(true, cx),
            Icon::new(section.icon()).muted_fg(cx),
            div().flex_1().child(fade_text(label)),
            if self.offers_update(section, cx) => about::update_dot(cx).dbg("settings-nav-about-update"),
            crate::muted_icon(IconName::ChevronRight, cx)
        )
        .on_click(cx.listener(move |this, _, _, cx| this.select_section(section, cx)))
        .into_any_element()
    }
}
