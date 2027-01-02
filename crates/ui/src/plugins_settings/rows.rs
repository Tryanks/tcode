use super::*;

#[derive(Clone, Copy)]
pub(super) struct RowCtx<'a> {
    pub(super) columns: &'a [Account],
    pub(super) row: &'a Row,
    pub(super) project: bool,
    pub(super) scope: PluginScope,
    pub(super) kind: ProviderKind,
}

impl PluginsSettingsPanel {
    pub(super) fn failures(
        &self,
        accounts: &[Account],
        kind: ProviderKind,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let mut notices = Vec::new();
        for account in accounts {
            let errors: Vec<String> = account
                .failure()
                .into_iter()
                .chain(
                    [&account.user, &account.project]
                        .into_iter()
                        .flatten()
                        .flat_map(|catalog| catalog.errors.iter().cloned()),
                )
                .collect();
            let failed = account.failure().is_some();
            let stopped = !failed && account.stopped();
            if errors.is_empty() && !stopped {
                continue;
            }
            let tone = if failed {
                material::StatusTone::Danger
            } else {
                material::StatusTone::Warning
            };
            let id = format!("plugins-failure-{}", account.id);
            notices.push(
                material::notice(tone, cx)
                    .test_id(move || id.clone())
                    .child(
                        kids!(hstack()
                            .fill_width()
                            .items_start()
                            .gap(12.0), kids!(vstack()
                                    .grow_min()
                                    .gap(4.0), crate::typography::body(
                                        if failed {
                                            tr_s!(
                                                "providers.plugins.list_failed",
                                                name = account.name
                                            )
                                        } else if stopped {
                                            tr_s!(
                                                "providers.plugins.list_stopped",
                                                name = account.name
                                            )
                                        } else {
                                            tr_s!(
                                                "providers.plugins.catalog_errors",
                                                name = account.name
                                            )
                                        },
                                        false,
                                        cx,
                                    ), ..errors.into_iter().map(|error| {
                                        crate::typography::meta_mono(verbatim(error, cx), false, cx)
                                    })), if failed || stopped => Button::new(ss!("plugins-retry-{}", account.id))
                                        .outline()
                                        .small()
                                        .label(tr!("providers.plugins.retry"))
                                        .on_activate(
                                            cx.handler(move |this, _, _, cx| {
                                                this.relist(kind, cx)
                                            }),
                                        )),
                    )
                    .widget(),
            );
        }
        notices
    }

    pub(super) fn install_button(
        &self,
        id: &'static str,
        kind: ProviderKind,
        accounts: &[Account],
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Button {
        let management = plugins_of(self.store.read(cx), kind);
        let by_source = management.source_install;
        let accounts = accounts.to_vec();
        let project = management
            .scopes
            .contains(&PluginScope::Project)
            .then(|| self.project_root(cx))
            .flatten();
        Button::new(id)
            .primary()
            .when(!compact, |button| button.small())
            .when(compact, |button| button.fill_width())
            .icon(if by_source {
                IconName::Plus
            } else {
                IconName::Search
            })
            .label(if by_source {
                tr_s!("providers.plugins.add_package")
            } else {
                tr_s!("providers.plugins.browse")
            })
            .on_activate(cx.handler(move |this, _, window, cx| {
                if by_source {
                    this.open_add_source(
                        AddedSource::Package,
                        accounts.clone(),
                        project.clone(),
                        window,
                        cx,
                    );
                } else {
                    this.open(Page::Browse, Tab::Harness(kind), cx);
                }
            }))
    }

    pub(super) fn empty_user(
        &self,
        kind: ProviderKind,
        accounts: &[Account],
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let installs = plugins_of(self.store.read(cx), kind).supports(PluginActionKind::Install);
        material::grouped(
            vec![
                kids!(material::group_row_stacked(cx)
                .items_center()
                .gap(8.0), block().text_secondary(self.touch, cx).muted_fg(cx).child(tr!(
                    "providers.plugins.no_installed",
                    name = kind.display_name()
                )), if installs => self.install_button(
                        "plugins-empty-browse",
                        kind,
                        accounts,
                        false,
                        cx,
                    ))
                .widget(),
            ],
            cx,
        )
        .widget()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn section(
        &self,
        caption: String,
        lead: Option<Widget>,
        columns: &[Account],
        compact: bool,
        body: Widget,
        note: Option<String>,
        cx: &ClientUi,
    ) -> Widget {
        let headings = (!compact).then(|| {
            kids!(
                hstack().fixed(),
                ..columns.iter().map(|account| {
                    kids!(
                        hstack().width(CELL_WIDTH).justify_center().gap(4.0).clip(),
                        material::status_dot(account.color),
                        block()
                            .clip_min()
                            .text_caption(cx)
                            .child(fade_text(account.name.clone()))
                    )
                }),
                block().width(MENU_WIDTH)
            )
        });
        kids!(
            vstack().fill_width(),
            kids!(
                hstack()
                    .fill_width()
                    .items_center()
                    .pad_left(material::CARD_INSET)
                    .pad_right(material::CARD_INSET)
                    .pad_bottom(cx.theme().tokens.spacing.sm)
                    .gap(8.0),
                kids!(
                    hstack()
                        .grow_min()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .text_caption(cx),
                    caption,
                    ..lead
                ),
                ..headings
            ),
            body,
            ..note.map(|note| {
                block()
                    .pad_top(8.0)
                    .pad_left(material::CARD_INSET)
                    .text_secondary(self.touch, cx)
                    .muted_fg(cx)
                    .child(note)
            })
        )
        .widget()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn plugin_rows(
        &mut self,
        columns: &[Account],
        rows: Vec<Row>,
        project: bool,
        scope: PluginScope,
        kind: ProviderKind,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let id = format!("plugin-rows-{}", scope_key(scope));
        let rows = rows
            .into_iter()
            .map(|row| (SmolStr::from(row.entry.id.clone()), Rc::new(row)));
        if compact {
            let cards =
                crate::motion::keyed(SmolStr::from(id), rows, window, cx, |_, row, window, cx| {
                    let rcx = RowCtx {
                        columns,
                        row,
                        project,
                        scope,
                        kind,
                    };
                    block()
                        .fill_width()
                        .pad_bottom(12.0)
                        .child(self.plugin_card(rcx, window, cx))
                        .widget()
                });
            return cards.render(vstack().fill_width()).widget();
        }
        let rows = crate::settings_rows::grouped_keyed(
            SmolStr::from(id),
            rows,
            window,
            cx,
            |_, row, window, cx| {
                self.plugin_row(
                    RowCtx {
                        columns,
                        row,
                        project,
                        scope,
                        kind,
                    },
                    window,
                    cx,
                )
            },
        );
        material::group(cx).child(rows).widget()
    }

    pub(super) fn plugin_summary(
        &self,
        row: &Row,
        scope: PluginScope,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let entry = &row.entry;
        let expanded = self.expanded.contains(&entry.id);
        let id = entry.id.clone();
        let toggle_id = format!("plugin-details-{}-{}", scope_key(scope), entry.id);
        let muted = cx.theme().muted_foreground;
        kids!(
            vstack()
                .grow_min()
                .gap(2.0)
                .child(kids!(
                    hstack()
                        .id(SmolStr::from(toggle_id.clone()))
                        .test_id(move || toggle_id.clone())
                        .fill_width()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .pointer()
                        .on_activate(cx.handler(move |this, _, _, cx| {
                            if !this.expanded.remove(&id) {
                                this.expanded.insert(id.clone());
                            }
                            cx.changed();
                        })),
                    fade_box(entry.name.clone())
                        .text_body(self.touch, cx)
                        .font_medium(),
                    source_chip(entry, cx),
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .xsmall()
                    .ink(muted)
                ),)
                .when_some(entry.description.clone(), |col, description| {
                    col.child(crate::typography::secondary(description, self.touch, cx))
                }),
            ..components_line(entry, self.touch, cx),
            ..entry.errors.iter().map(|error| {
                block()
                    .text_secondary(self.touch, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(verbatim(error.clone(), cx))
            })
        )
        .widget()
    }

    pub(super) fn plugin_row(
        &self,
        rcx: RowCtx<'_>,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let RowCtx {
            columns,
            row,
            project,
            scope,
            ..
        } = rcx;
        let row_id = format!("plugin-row-{}-{}", scope_key(scope), row.entry.id);
        let differ = row.versions_differ(scope);
        let right: Widget = if project {
            self.project_switches(rcx, cx)
        } else {
            hstack()
                .fixed()
                .items_start()
                .children(columns.iter().zip(&row.cells).map(|(account, cell)| {
                    block()
                        .width(CELL_WIDTH)
                        .horizontal()
                        .justify_center()
                        .child(self.cell(
                            account,
                            cell.as_ref(),
                            &row.entry,
                            scope,
                            differ,
                            false,
                            cx,
                        ))
                }))
                .widget()
        };
        let expanded = self.expanded.contains(&row.entry.id);
        let summary = self.plugin_summary(row, scope, cx);
        let readiness = project.then(|| self.readiness(rcx, cx));
        kids!(
            material::group_row_stacked(cx).id_dbg(row_id).gap(8.0),
            kids!(
                hstack().fill_width().items_start().gap(12.0),
                crate::muted_icon(IconName::Puzzle, cx).margin_top(2.0),
                summary,
                right,
                self.row_menu(rcx, cx)
            ),
            ..readiness,
            Collapsible::new(ss!("plugin-more-{}", row.entry.id), expanded)
                .motion(&self.motion)
                .fill_width()
                .content(details(rcx, cx))
        )
        .widget()
    }

    pub(super) fn plugin_card(
        &self,
        rcx: RowCtx<'_>,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let RowCtx {
            columns,
            row,
            project,
            scope,
            ..
        } = rcx;
        let row_id = format!("plugin-row-{}-{}", scope_key(scope), row.entry.id);
        let differ = row.versions_differ(scope);
        let expanded = self.expanded.contains(&row.entry.id);
        let mut lines = vec![
            kids!(
                material::group_row_stacked(cx).gap(4.0),
                kids!(
                    hstack().fill_width().items_start().gap(8.0),
                    self.plugin_summary(row, scope, cx),
                    self.row_menu(rcx, cx)
                ),
                Collapsible::new(ss!("plugin-more-{}", row.entry.id), expanded)
                    .motion(&self.motion)
                    .fill_width()
                    .content(details(rcx, cx))
            )
            .widget(),
        ];
        if project {
            lines.push(
                kids!(
                    material::group_row(cx),
                    block()
                        .grow_min()
                        .text_body(self.touch, cx)
                        .child(fade_text(tr!("providers.plugins.this_project_shared"))),
                    self.project_switches(rcx, cx)
                )
                .widget(),
            );
            lines.push(
                material::group_row_stacked(cx)
                    .child(self.readiness(rcx, cx))
                    .widget(),
            );
        } else {
            for (account, cell) in columns.iter().zip(&row.cells) {
                lines.push(
                    kids!(
                        material::group_row(cx)
                            .when(self.touch, |row| row.min_height(material::TOUCH_TARGET))
                            .gap(8.0),
                        material::status_dot(account.color),
                        block()
                            .grow_clip()
                            .text_body(self.touch, cx)
                            .child(fade_text(account.name.clone())),
                        self.cell(account, cell.as_ref(), &row.entry, scope, differ, true, cx,)
                    )
                    .widget(),
                );
            }
        }
        block()
            .id_dbg(row_id)
            .fill_width()
            .child(material::grouped(lines, cx))
            .widget()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cell(
        &self,
        account: &Account,
        entry: Option<&ProviderPluginEntry>,
        described: &ProviderPluginEntry,
        scope: PluginScope,
        differ: bool,
        inline: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = cx.theme().muted_foreground;
        let cell_id = format!("plugin-cell-{}-{}", account.id, described.id);
        let busy = account.busy();
        let lines = if inline {
            hstack().items_center().gap(8.0)
        } else {
            vstack().items_center().gap(2.0)
        };
        let lines = lines.dbg(cell_id.clone());
        let Some(catalog) = account.user.as_ref() else {
            return lines.child(Spinner::new().small().color(muted)).widget();
        };
        let Some(entry) = entry else {
            if catalog.loading && catalog.entries.is_empty() {
                return lines.child(Spinner::new().small().color(muted)).widget();
            }
            let reason = match described.source.marketplace.as_deref() {
                Some(marketplace)
                    if !catalog
                        .marketplaces
                        .iter()
                        .any(|known| known.name == marketplace) =>
                {
                    tr!(
                        "providers.plugins.no_marketplace",
                        name = account.name,
                        marketplace = marketplace
                    )
                }
                _ => tr!("providers.plugins.not_offered", name = account.name),
            };
            return lines
                .child(
                    block()
                        .id(ss!("{cell_id}-none"))
                        .ink(muted)
                        .child("—")
                        .with_tooltip({
                            let reason = reason.into_owned();
                            move |_, _| Tooltip::new(reason.clone())
                        }),
                )
                .widget();
        };
        let installed = installation(entry, scope);
        let pending = account.pending(&entry.id);
        let enable = PluginAction::Enable { scope };
        let disable = PluginAction::Disable { scope };
        let toggles = offers(entry, enable) || offers(entry, disable);
        let control: Widget = if pending {
            Spinner::new().small().color(muted).widget()
        } else if installed.is_some() && toggles {
            let on = scope_enabled(entry, scope);
            let (account_id, entry_id) = (account.id.clone(), entry.id.clone());
            let action = if on { disable } else { enable };
            block()
                .dbg(format!("plugin-switch-{}-{}", account.id, entry.id))
                .child(
                    Switch::new(ss!("plugin-switch-{}-{}", account.id, entry.id))
                        .checked(on)
                        .disabled(busy || !offers(entry, action))
                        .tooltip(account.name.clone())
                        .on_activate(cx.handler(move |this, checked: &bool, _, cx| {
                            let action = if *checked { enable } else { disable };
                            this.run(&account_id, &entry_id, action, None, cx);
                        })),
                )
                .widget()
        } else if installed.is_some() {
            material::semantic_chip(
                tr!("providers.plugins.installed_state"),
                cx.theme().muted,
                muted,
                cx,
            )
            .widget()
        } else if offers(entry, PluginAction::Install { scope }) {
            let (account_id, entry_id) = (account.id.clone(), entry.id.clone());
            Button::new_dbg(ss!("plugin-install-{}-{}", account.id, entry.id))
                .outline()
                .small()
                .disabled(busy)
                .label(tr!("providers.plugins.action.install"))
                .on_activate(cx.handler(move |this, _, _, cx| {
                    this.run(
                        &account_id,
                        &entry_id,
                        PluginAction::Install { scope },
                        None,
                        cx,
                    )
                }))
                .widget()
        } else {
            block().ink(muted).child("—").widget()
        };
        let version = installed.and_then(|installation| installation.version.clone());
        let fact: Option<Widget> = match (&entry.latest_version, installed) {
            (Some(latest), Some(_)) => Some(
                block()
                    .text_token(&cx.theme().tokens.typography.xs)
                    .ink(cx.theme().primary)
                    .child(fade_text(tr!("providers.plugins.latest", version = latest)))
                    .widget(),
            ),
            (None, Some(_)) if differ => Some(
                block()
                    .text_token(&cx.theme().tokens.typography.xs)
                    .ink(cx.theme().warning_foreground)
                    .child(fade_text(tr!("providers.plugins.versions_differ")))
                    .widget(),
            ),
            (_, None) if !inline => Some(
                block()
                    .text_token(&cx.theme().tokens.typography.xs)
                    .ink(muted)
                    .child(fade_text(tr!("providers.plugins.not_installed")))
                    .widget(),
            ),
            _ => None,
        };
        let update = PluginAction::Update { scope };
        let update_button = (entry.latest_version.is_some() && offers(entry, update) && !pending)
            .then(|| {
                let (account_id, entry_id) = (account.id.clone(), entry.id.clone());
                Button::new(ss!("plugin-update-{}-{}", account.id, entry.id))
                    .outline()
                    .xsmall()
                    .disabled(busy)
                    .label(tr!("providers.plugins.action.update"))
                    .on_activate(cx.handler(move |this, _, _, cx| {
                        this.run(&account_id, &entry_id, update, None, cx)
                    }))
            });
        let version = version.map(|version| crate::typography::meta_mono(version, inline, cx));
        if inline {
            kids!(lines, ..fact, ..version, ..update_button, control).widget()
        } else {
            kids!(lines, control, ..version, ..fact, ..update_button).widget()
        }
    }
}
