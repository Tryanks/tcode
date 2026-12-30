use super::*;

impl PluginsSettingsPanel {
    pub(super) fn marketplaces(
        &self,
        columns: &[Account],
        accounts: &[Account],
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut names: Vec<ProviderPluginMarketplace> = Vec::new();
        for account in columns {
            for marketplace in account
                .user
                .iter()
                .flat_map(|catalog| &catalog.marketplaces)
            {
                if !names.iter().any(|known| known.name == marketplace.name) {
                    names.push(marketplace.clone());
                }
            }
        }
        let names_empty = names.is_empty();
        let listing = names_empty
            && columns.iter().all(|account| {
                account
                    .user
                    .as_ref()
                    .is_none_or(|catalog| catalog.loading && catalog.marketplaces.is_empty())
            });
        let success = cx.theme().success_foreground;
        let muted = cx.theme().muted_foreground;
        let mut rows: Vec<AnyElement> = names
            .into_iter()
            .map(|marketplace| {
                let cells = columns.iter().map(|account| {
                    let catalog = account.user.as_ref();
                    let added = catalog.is_some_and(|catalog| {
                        catalog.marketplaces.iter().any(|known| known.name == marketplace.name)
                    });
                    let can_add = catalog.is_some_and(|catalog| {
                        catalog.marketplace_actions.contains(&MarketplaceAction::Add)
                    });
                    let pending = account.pending(&marketplace.name) || account.pending(&marketplace.source);
                    let id = format!("plugin-marketplace-{}-{}", account.id, marketplace.name);
                    let content: AnyElement = if pending {
                        Spinner::new().small().color(muted).into_any_element()
                    } else if added {
                        div()
                            .text_secondary(self.touch, cx)
                            .text_color(success)
                            .child(fade_text(tr!("providers.plugins.added")))
                            .into_any_element()
                    } else if can_add {
                        let (profile_id, source) = (account.id.clone(), marketplace.source.clone());
                        let store = self.store.clone();
                        Button::new(ss!("{id}-add"))
                            .outline()
                            .small()
                            .disabled(account.busy())
                            .label(tr!("providers.plugins.add"))
                            .on_click(move |_, _, cx| {
                                let (profile_id, source) = (profile_id.clone(), source.clone());
                                store.update(cx, |store, _| {
                                    store.add_provider_marketplace(profile_id, source, None)
                                });
                            })
                            .into_any_element()
                    } else {
                        div().text_color(muted).child("—").into_any_element()
                    };
                    let cell = div().debug_selector(move || id.clone());
                    if compact {
                        cell.w_full()
                            .child(
                                kids!(h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center(), material::status_dot(account.color), fade_flex(account.name.clone()), content),
                            )
                            .into_any_element()
                    } else {
                        cell.w(px(CELL_WIDTH)).flex().justify_center().child(content).into_any_element()
                    }
                });
                let removals: Vec<(String, RemoveMarketplace)> = columns
                    .iter()
                    .filter(|account| {
                        account.user.as_ref().is_some_and(|catalog| {
                            catalog.marketplace_actions.iter().any(|action| {
                                matches!(action, MarketplaceAction::Remove { marketplace: name, .. } if *name == marketplace.name)
                            })
                        })
                    })
                    .map(|account| {
                        (
                            tr_s!("providers.plugins.menu.remove_marketplace", name = account.name),
                            RemoveMarketplace {
                                profile_id: account.id.clone(),
                                name: marketplace.name.clone(),
                            },
                        )
                    })
                    .collect();
                let menu: AnyElement = if removals.is_empty() {
                    div().w(px(MENU_WIDTH)).into_any_element()
                } else {
                    div()
                        .w(px(MENU_WIDTH))
                        .flex_none()
                        .child(
                            Button::new(ss!("plugin-marketplace-menu-{}", marketplace.name))
                                .ghost_xs()
                                .icon(IconName::Ellipsis)
                                .dropdown_menu(move |mut menu, _, _| {
                                    for (label, action) in &removals {
                                        menu = menu.menu(label.clone(), action.clone());
                                    }
                                    menu
                                }),
                        )
                        .into_any_element()
                };
                let describe = kids!(v_flex()
                    .grow_min()
                    .gap_0p5(), kids!(h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2(), crate::typography::body(fade_text(marketplace.name.clone()), self.touch, cx), material::semantic_chip(
                                source_kind_label(marketplace.kind),
                                cx.theme().muted,
                                muted,
                                cx,
                            )), crate::typography::meta_mono(marketplace.source.clone(), self.touch, cx));
                if compact {
                    kids!(material::group_row_stacked(cx)
                        .gap_2(), kids!(h_flex().w_full().items_start().gap_2(), describe, menu), ..cells)
                        .into_any_element()
                } else {
                    kids!(material::group_row_stacked(cx)
                        .flex_row()
                        .items_center()
                        .gap_3(), Icon::new(IconName::Puzzle).text_color(muted), describe, h_flex().flex_none().children(cells), menu)
                        .into_any_element()
                }
            })
            .collect();
        let can_add = accounts.iter().any(|account| {
            account.user.as_ref().is_some_and(|catalog| {
                catalog
                    .marketplace_actions
                    .contains(&MarketplaceAction::Add)
            })
        });
        if can_add {
            let accounts = accounts.to_vec();
            rows.push(
                material::group_row(cx)
                    .child(
                        Button::new_dbg("plugin-marketplace-add")
                            .ghost_sm()
                            .icon(IconName::Plus)
                            .label(tr!("providers.plugins.add_marketplace"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_add_source(
                                    AddedSource::Marketplace,
                                    accounts.clone(),
                                    None,
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .into_any_element(),
            );
        }
        let body = if listing {
            note_card(tr_s!("providers.plugins.listing"), cx)
        } else if names_empty
            && columns
                .iter()
                .any(|account| account.user.as_ref().is_some_and(stopped))
        {
            note_card(tr_s!("providers.plugins.stopped"), cx)
        } else if rows.is_empty() {
            note_card(tr_s!("providers.plugins.no_marketplaces"), cx)
        } else {
            material::grouped(rows, cx).into_any_element()
        };
        self.section(
            tr_s!("providers.plugins.marketplaces"),
            None,
            columns,
            compact,
            body,
            None,
            cx,
        )
    }

    pub(super) fn browse_page(
        &mut self,
        kind: ProviderKind,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accounts = self.accounts(kind, cx);
        self.sync_browse(&accounts, cx);
        let page = match &self.browse.answer {
            Some(Ok(page)) => page.clone(),
            _ => Rc::default(),
        };
        let filter = self
            .browse
            .marketplace
            .clone()
            .filter(|name| page.marketplaces.iter().any(|known| known.name == *name));
        let chips = std::iter::once((None, tr_s!("providers.plugins.all"), page.total))
            .chain(
                page.marketplaces
                    .iter()
                    .map(|known| (Some(known.name.clone()), known.name.clone(), known.count)),
            )
            .map(|(name, label, count)| {
                let id = format!("plugins-filter-{}", name.as_deref().unwrap_or("all"));
                let selected = filter == name;
                TabItem::new(SharedString::from(id), label)
                    .count(count as usize)
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browse.marketplace = name.clone();
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let listing = self.browse.answer.is_none()
            || accounts
                .iter()
                .any(|account| account.user.as_ref().is_none_or(|catalog| catalog.loading));
        let body = if let Some(Err(error)) = &self.browse.answer {
            self.browse_failure(error.clone(), cx)
        } else if page.offers.is_empty() {
            note_card(
                if listing && page.total == 0 {
                    tr!("providers.plugins.listing")
                } else if page.total == 0 {
                    tr!("providers.plugins.no_available")
                } else {
                    tr!("providers.plugins.no_matches")
                }
                .into_owned(),
                cx,
            )
        } else {
            let rows: Vec<AnyElement> = page
                .offers
                .iter()
                .map(|offer| self.browse_row(kind, &accounts, offer, compact, window, cx))
                .collect();
            material::grouped(rows, cx).into_any_element()
        };
        let more = (page.matched as usize > page.offers.len()).then(|| {
            h_flex().w_full().justify_center().child(
                Button::new_dbg("plugins-browse-more")
                    .ghost_sm()
                    .label(tr!("providers.plugins.show_more"))
                    .disabled(self.browse.task.is_some())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(asked) = this.browse.asked.clone() {
                            let limit = asked.limit + BROWSE_PAGE;
                            this.ask_browse(BrowseRequest { limit, ..asked }, cx);
                        }
                    })),
            )
        });
        kids!(
            v_flex().w_full().gap_3(),
            self.back_bar(kind.display_name().to_string(), compact, cx),
            crate::typography::title(
                tr!("providers.plugins.browse_title", name = kind.display_name()),
                cx,
            ),
            Input::new(&self.search).placeholder(tr!("providers.plugins.search")),
            TabBar::new("plugins-filters").segmented().items(chips),
            body,
            ..more
        )
        .into_any_element()
    }

    fn sync_browse(&mut self, accounts: &[Account], cx: &mut Context<Self>) {
        let mut request = BrowseRequest {
            accounts: accounts.to_vec(),
            project: self.project_root(cx),
            search: self.search.read(cx).value().trim().to_string(),
            marketplace: self.browse.marketplace.clone(),
            limit: BROWSE_PAGE,
        };
        if let Some(asked) = &self.browse.asked {
            if asked.search == request.search && asked.marketplace == request.marketplace {
                request.limit = asked.limit;
            }
            if *asked == request {
                return;
            }
        }
        self.ask_browse(request, cx);
    }

    fn ask_browse(&mut self, request: BrowseRequest, cx: &mut Context<Self>) {
        let profile_ids = request
            .accounts
            .iter()
            .map(|account| account.id.clone())
            .collect();
        let BrowseRequest {
            project,
            search,
            marketplace,
            limit,
            ..
        } = request.clone();
        self.browse.asked = Some(request);
        let query = self.store.update(cx, |store, cx| {
            store.browse_plugins(profile_ids, project, search, marketplace, limit, cx)
        });
        self.browse.task = Some(cx.spawn(async move |this, cx| {
            let answer = query.await.map(Rc::new);
            _ = this.update(cx, |this, cx| {
                this.browse.answer = Some(answer);
                this.browse.task = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn browse_failure(&self, error: String, cx: &mut Context<Self>) -> AnyElement {
        material::notice(material::StatusTone::Danger, cx)
            .dbg("plugins-browse-failed")
            .child(kids!(
                h_flex().w_full().items_start().gap_3(),
                kids!(
                    v_flex().grow_min().gap_1(),
                    crate::typography::body(tr!("providers.plugins.browse_failed"), false, cx),
                    crate::typography::meta_mono(verbatim(error, cx), false, cx)
                ),
                Button::new_dbg("plugins-browse-retry")
                    .outline()
                    .small()
                    .label(tr!("providers.plugins.retry"))
                    .disabled(self.browse.task.is_some())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(asked) = this.browse.asked.clone() {
                            this.ask_browse(asked, cx);
                        }
                    }))
            ))
            .into_any_element()
    }

    pub(super) fn browse_row(
        &mut self,
        kind: ProviderKind,
        accounts: &[Account],
        offer: &PluginOffer,
        compact: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = &offer.entry;
        let muted = cx.theme().muted_foreground;
        let installed_in: Vec<&Account> = accounts
            .iter()
            .filter(|account| {
                offer
                    .accounts
                    .iter()
                    .any(|offered| offered.profile_id == account.id && offered.installed)
            })
            .collect();
        let installable = accounts
            .iter()
            .any(|account| !install_scopes(offer, &account.id).is_empty());
        let pending = accounts.iter().any(|account| account.pending(&entry.id));
        let row_id = format!("plugin-available-{}", entry.id);
        let install: Option<AnyElement> = installable.then(|| {
            let open = self
                .install
                .as_ref()
                .is_some_and(|draft| draft.entry_id == entry.id);
            let offer = Rc::new(offer.clone());
            let drafted = offer.clone();
            let accounts_for = accounts.to_vec();
            let trigger = Button::new_dbg(ss!("plugin-install-open-{}", entry.id))
                .outline()
                .small()
                .label(tr!("providers.plugins.install_more"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.begin_install(&drafted, &accounts_for, cx)
                }));
            let panel = cx.entity();
            let accounts = accounts.to_vec();
            let popover = Popover::new(ss!("plugin-install-{}", entry.id))
                .open(open)
                .anchor(gpui::Anchor::TopRight)
                .on_open_change({
                    let panel = panel.clone();
                    move |open, _, cx| {
                        if !*open {
                            panel.update(cx, |this, cx| {
                                this.install = None;
                                cx.notify();
                            });
                        }
                    }
                })
                .trigger(trigger);
            let popover = if self.touch {
                popover.bottom_sheet(tr!("providers.plugins.install_title", name = entry.name))
            } else {
                popover
            };
            let touch = self.touch;
            popover
                .content(move |_, _, cx| install_body(&panel, kind, &accounts, &offer, touch, cx))
                .into_any_element()
        });
        let badges = installed_in.iter().map(|account| {
            material::status_chip(
                material::StatusTone::Success,
                tr!("providers.plugins.installed_in", name = account.name),
                cx,
            )
        });
        kids!(material::group_row_stacked(cx)
            .id_dbg(SharedString::from(row_id))
            .flex_row()
            .items_start()
            .gap_3(), if !compact => Icon::new(IconName::Puzzle).text_color(muted).mt_0p5(), kids!(v_flex()
                    .grow_min()
                    .gap_0p5()
                    .child(
                        kids!(h_flex()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap_2(), fade_box(entry.name.clone())
                                    .text_body(self.touch, cx)
                                    .font_medium(), source_chip(entry, cx), ..badges, if pending => Spinner::new().xsmall().color(muted)),
                    )
                    .when_some(entry.description.clone(), |col, description| {
                        col.child(crate::typography::secondary(description, self.touch, cx))
                    }), ..components_line(entry, self.touch, cx), if entry.source.kind == PluginSourceKind::Command => div()
                                .text_secondary(self.touch, cx)
                                .text_color(cx.theme().warning_foreground)
                                .child(tr!("providers.plugins.command_source"))), ..install.map(|install| div().flex_none().child(install)))
            .into_any_element()
    }
}
