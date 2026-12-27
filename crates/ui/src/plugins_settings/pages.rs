use super::*;

crate::tr_scope!("providers.plugins.");
impl PluginsSettingsPanel {
    pub(super) fn overview(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.available_tabs(cx);
        let manages = tabs.iter().any(|tab| *tab != Tab::Tcode);
        let rows: Vec<AnyElement> = tabs
            .into_iter()
            .map(|tab| {
                let Tab::Harness(kind) = tab else {
                    return self.root_row(
                        "plugins-tcode".into(),
                        ts!("tcode_tab"),
                        self.tcode_summary(cx),
                        tab,
                        cx,
                    );
                };
                let accounts = self.accounts(kind, cx);
                let installed = rows(&accounts, false, PluginScope::User).len();
                let id = format!(
                    "plugins-harness-{}",
                    tcode_core::settings::provider_key(kind)
                );
                let subtitle = t!(
                    "harness_summary",
                    accounts = crate::i18n::counted(
                        "providers.plugins.summary_accounts_one",
                        "providers.plugins.summary_accounts",
                        accounts.len(),
                    ),
                    plugins = crate::i18n::counted(
                        "providers.plugins.summary_plugins_one",
                        "providers.plugins.summary_plugins",
                        installed,
                    )
                );
                self.root_row(
                    id.into(),
                    kind.display_name().to_owned(),
                    subtitle.into_owned(),
                    tab,
                    cx,
                )
            })
            .collect();
        kids!(v_flex()
            .w_full()
            .gap_lg(cx), if !self.touch => material::group_caption(tr!("settings.plugins_section"), cx), if !rows.is_empty() => material::grouped(rows, cx), if !manages => note_card(ts!("no_providers"), cx), ..self.other_harnesses(cx))
            .into_any_element()
    }

    fn root_row(
        &self,
        id: SharedString,
        title: String,
        subtitle: String,
        tab: Tab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        kids!(
            material::list_row(id.clone(), title.clone().into(), cx).dbg(id),
            kids!(
                v_flex().grow_min(),
                crate::typography::body(title, self.touch, cx),
                crate::typography::secondary(subtitle, self.touch, cx)
            ),
            crate::muted_icon(IconName::ChevronRight, cx)
        )
        .on_click(cx.listener(move |this, _, _, cx| this.open(Page::Tab, tab, cx)))
        .into_any_element()
    }

    fn tcode_summary(&self, cx: &App) -> String {
        let plugins = self.store.read(cx).tcode_plugins();
        let on = plugins.iter().filter(|plugin| plugin.on).count();
        ts!("tcode_summary", on = on, count = plugins.len())
    }

    pub(super) fn tcode_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let plugins = self.store.read(cx).tcode_plugins().to_vec();
        let rows: Vec<AnyElement> = plugins
            .into_iter()
            .map(|plugin| self.tcode_row(plugin, cx))
            .collect();
        let tells_harnesses = self.harnesses(cx).is_empty();
        let bar = if self.touch {
            self.back_bar(tr_s!("settings.plugins"), true, cx)
                .into_any_element()
        } else {
            self.tabs(Tab::Tcode, cx).into_any_element()
        };
        kids!(v_flex().w_full().gap(if self.touch {
                cx.theme().tokens.spacing.lg
            } else {
                material::section_gap(cx)
            }), bar, material::grouped(rows, cx), if tells_harnesses => note_card(ts!("no_providers"), cx), ..tells_harnesses.then(|| self.other_harnesses(cx)).flatten())
        .into_any_element()
    }

    fn tcode_row(
        &self,
        plugin: tcode_protocol::TcodePluginStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tcode_protocol::TcodePluginStatus { id, on } = plugin;
        let settings = self.store.read(cx).settings_ref();
        let stored = settings.tcode_plugins.contains_key(&id);
        let follows_control = crate::chat::tcode_plugins::follows_control(&id);
        let overridden = match follows_control {
            Some(false) => !on,
            Some(true) | None => stored,
        };
        let follows = (follows_control == Some(true) && !stored).then(|| {
            if settings.control.enabled {
                ts!("follows_control_on")
            } else {
                ts!("follows_control_off")
            }
        });
        let (name, summary) = crate::chat::tcode_plugins::words(&id, on)
            .unwrap_or_else(|| (id.clone().into(), ts!("tcode_unknown").into()));
        let row_id = ss!("tcode-plugin-{id}");
        let reset_to = id.clone();
        let reset = crate::settings_rows::reset_action(
            ss!("reset-{row_id}"),
            overridden,
            cx.listener(move |this, _, _, cx| this.switch_plugin(&reset_to, None, cx)),
        );
        crate::settings_rows::ToggleRow::new(
            row_id,
            name,
            on,
            self.touch,
            cx.listener(move |this, on: &bool, _, cx| this.switch_plugin(&id, Some(*on), cx)),
        )
        .description(summary)
        .note(follows.map(SharedString::from))
        .reset(reset)
        .into_any_element()
    }

    fn switch_plugin(&self, id: &str, enabled: Option<bool>, cx: &mut Context<Self>) {
        let patch = tcode_core::settings::SettingsPatch::TcodePlugin {
            id: id.to_owned(),
            enabled,
        };
        self.store
            .update(cx, |store, _| store.patch_settings(patch));
    }

    pub(super) fn other_harnesses(&self, cx: &App) -> Option<AnyElement> {
        let profiles = self.store.read(cx).enabled_profiles();
        let rows: Vec<AnyElement> = ProviderKind::NATIVE
            .into_iter()
            .filter(|kind| profiles.iter().any(|profile| profile.kind == *kind))
            .filter_map(|kind| {
                let unmanaged = plugins_of(self.store.read(cx), kind).unmanaged?;
                let name = kind.display_name();
                let line = match unmanaged {
                    UnmanagedPluginsKind::EditorOnly => {
                        t!("unmanaged.editor_only", name = name)
                    }
                };
                let id = format!("plugins-other-{}", tcode_core::settings::provider_key(kind));
                Some(
                    kids!(
                        material::group_row_stacked(cx)
                            .debug_selector(move || id.clone())
                            .gap_0p5(),
                        crate::typography::body(name, self.touch, cx),
                        crate::typography::secondary(line.into_owned(), self.touch, cx,)
                    )
                    .into_any_element(),
                )
            })
            .collect();
        (!rows.is_empty()).then(|| {
            kids!(
                v_flex().w_full(),
                material::group_caption(t!("other_harnesses"), cx,),
                material::grouped(rows, cx)
            )
            .into_any_element()
        })
    }

    pub(super) fn back_bar(
        &self,
        label: String,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        h_flex().w_full().child(
            Button::new_dbg("plugins-back")
                .ghost()
                .when(!compact, |button| button.small())
                .icon(IconName::ChevronLeft)
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
        )
    }

    pub(super) fn tabs(&self, selected: Tab, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let tabs = self
            .available_tabs(cx)
            .into_iter()
            .map(|tab| {
                let open = cx.listener(move |this, _, _, cx| this.open(Page::Tab, tab, cx));
                let Tab::Harness(harness) = tab else {
                    return TabItem::new("plugins-tab-tcode", ts!("tcode_tab"))
                        .selected(tab == selected)
                        .on_click(open);
                };
                let installed = rows(&self.accounts(harness, cx), false, PluginScope::User).len();
                let key = tcode_core::settings::provider_key(harness);
                TabItem::new(ss!("plugins-tab-{key}"), harness.display_name())
                    .count(installed)
                    .selected(tab == selected)
                    .on_click(open)
            })
            .collect::<Vec<_>>();
        TabBar::new("plugins-harness-tabs")
            .underline()
            .w_full()
            .aria_label(tr!("settings.plugins"))
            .items(tabs)
    }

    pub(super) fn harness_page(
        &mut self,
        kind: ProviderKind,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let management = plugins_of(self.store.read(cx), kind);
        let accounts = self.accounts(kind, cx);
        let columns: Vec<Account> = if accounts.len() > MAX_COLUMNS && !compact {
            let shown = self
                .column
                .as_ref()
                .and_then(|id| accounts.iter().find(|account| account.id == *id))
                .or(accounts.first())
                .cloned();
            shown.into_iter().collect()
        } else {
            accounts.clone()
        };
        let user_rows = rows(&columns, false, PluginScope::User);
        let managed_rows = rows(&columns, false, PluginScope::Managed);
        let has_project = management.scopes.contains(&PluginScope::Project);
        let project = has_project.then(|| self.project(cx)).flatten();

        let mut page = v_flex().w_full().gap(if compact {
            cx.theme().tokens.spacing.lg
        } else {
            material::section_gap(cx)
        });
        if self.touch {
            page = page.child(self.back_bar(tr_s!("settings.plugins"), self.touch, cx));
        } else {
            page = page.child(self.tabs(Tab::Harness(kind), cx));
        }
        page = page.child(self.harness_header(kind, &accounts, compact, window, cx));
        if accounts.len() > MAX_COLUMNS && !compact {
            page = page.child(self.column_switcher(&accounts, &columns, cx));
        }
        page = page.children(self.failures(&accounts, kind, cx));

        let caption = t_if!(
            home_path_of(self.store.read(cx), kind),
            "user_scope",
            "user_scope_shared"
        )
        .into_owned();
        let note = (!management.supports(PluginActionKind::Enable))
            .then(|| ts!("no_enablement", name = kind.display_name()));
        let listing = columns.iter().all(|account| {
            account.user.is_none()
                || (account.loading()
                    && account
                        .user
                        .as_ref()
                        .is_some_and(|catalog| catalog.entries.is_empty()))
        });
        let body = if user_rows.is_empty() {
            if listing {
                note_card(ts!("listing"), cx)
            } else if columns
                .iter()
                .any(|account| account.user.as_ref().is_some_and(stopped))
            {
                note_card(ts!("stopped"), cx)
            } else {
                self.empty_user(kind, &accounts, cx)
            }
        } else {
            self.plugin_rows(
                &columns,
                user_rows,
                false,
                PluginScope::User,
                kind,
                compact,
                window,
                cx,
            )
        };
        page = page.child(self.section(caption, None, &columns, compact, body, note, cx));

        if has_project {
            page = page.child(self.project_section(kind, &columns, project, compact, window, cx));
        }
        if !managed_rows.is_empty() {
            let body = self.plugin_rows(
                &columns,
                managed_rows,
                false,
                PluginScope::Managed,
                kind,
                compact,
                window,
                cx,
            );
            page = page.child(self.section(
                ts!("managed_scope"),
                None,
                &columns,
                compact,
                body,
                None,
                cx,
            ));
        }
        if management.marketplaces {
            page = page.child(self.marketplaces(&columns, &accounts, compact, cx));
        }
        if !self.touch {
            page = page.children(self.other_harnesses(cx));
        }
        page.into_any_element()
    }

    pub(super) fn harness_header(
        &self,
        kind: ProviderKind,
        accounts: &[Account],
        compact: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let chips: Vec<_> = accounts
            .iter()
            .map(|account| {
                let state: AnyElement = if account.loading() {
                    Spinner::new().xsmall().color(muted).into_any_element()
                } else if account.failure().is_some() {
                    Icon::new(IconName::TriangleAlert)
                        .xsmall()
                        .text_color(cx.theme().danger_foreground)
                        .into_any_element()
                } else {
                    crate::empty()
                };
                let id = format!("plugins-account-{}", account.id);
                kids!(
                    material::chip_surface(cx.theme().secondary, cx.theme().foreground, cx)
                        .debug_selector(move || id.clone()),
                    material::status_dot(account.color),
                    fade_text(account.name.clone()),
                    state
                )
            })
            .collect();
        let listing: Vec<String> = accounts
            .iter()
            .filter(|account| account.loading())
            .map(|account| account.id.clone())
            .collect();
        let refresh = if listing.is_empty() {
            Button::new_dbg("plugins-refresh")
                .ghost_sm()
                .icon(IconName::RotateCcw)
                .tooltip(t!("refresh", name = kind.display_name()))
                .on_click(cx.listener(move |this, _, _, cx| this.relist(kind, cx)))
        } else {
            Button::new_dbg("plugins-stop-listing")
                .ghost_sm()
                .icon(IconName::Square)
                .tooltip(t!("stop_listing", name = kind.display_name()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |store, _| {
                        for profile_id in &listing {
                            store.stop_plugin_listing(profile_id.clone());
                        }
                    })
                }))
        };
        let management = plugins_of(self.store.read(cx), kind);
        let installs = management.supports(PluginActionKind::Install);
        let browse = installs.then(|| {
            self.install_button("plugins-browse", kind, accounts, compact, cx)
                .dbg("plugins-browse")
        });
        let description = crate::typography::secondary(
            if !home_path_of(self.store.read(cx), kind) {
                ts!("where_kept_shared", name = kind.display_name())
            } else if management.scopes.contains(&PluginScope::Project) {
                ts!("where_kept_project")
            } else {
                ts!("where_kept")
            },
            self.touch,
            cx,
        );
        if compact {
            kids!(
                v_flex().w_full().gap_2(),
                kids!(
                    h_flex().w_full().gap_2(),
                    ..browse.map(|b| div().flex_1().child(b)),
                    refresh
                ),
                description,
                h_flex().w_full().flex_wrap().gap_1p5().children(chips)
            )
            .into_any_element()
        } else {
            kids!(
                h_flex().w_full().items_start().gap_3(),
                kids!(
                    v_flex().grow_min().gap_2(),
                    description,
                    h_flex().w_full().flex_wrap().gap_1p5().children(chips)
                ),
                refresh,
                ..browse
            )
            .into_any_element()
        }
    }

    pub(super) fn column_switcher(
        &self,
        accounts: &[Account],
        columns: &[Account],
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let shown = columns.first().map(|account| account.id.clone());
        let items = accounts.iter().map(|account| {
            let id = account.id.clone();
            TabItem::new(ss!("plugins-column-{id}"), account.name.clone())
                .selected(shown.as_ref() == Some(&account.id))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.column = Some(id.clone());
                    cx.notify();
                }))
        });
        TabBar::new("plugins-columns")
            .segmented()
            .items(items.collect::<Vec<_>>())
    }
}
