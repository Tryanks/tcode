use super::*;

crate::tr_scope!("providers.plugins.");
pub(super) fn install_body(
    panel: &Model<PluginsSettingsPanel>,
    kind: ProviderKind,
    accounts: &[Account],
    offer: &PluginOffer,
    compact: bool,
    cx: &mut ClientUi,
) -> Widget {
    let this = panel.read(cx);
    let Some(draft) = this.install.as_ref() else {
        return crate::empty();
    };
    let project = this.project(cx);
    let entry_id = draft.entry_id.clone();
    let chosen = draft.accounts.clone();
    let scope = draft.scope;
    let muted = cx.theme().muted_foreground;
    let offered: Vec<PluginScope> = plugins_of(this.store.read(cx), kind)
        .scopes
        .iter()
        .copied()
        .filter(|scope| {
            let mut ticked = accounts
                .iter()
                .filter(|account| chosen.contains(&account.id))
                .peekable();
            ticked.peek().is_some()
                && ticked.all(|account| install_scopes(offer, &account.id).contains(scope))
        })
        .collect();
    let scope = if offered.contains(&scope) {
        scope
    } else {
        offered.first().copied().unwrap_or(scope)
    };
    let project_name = project
        .as_ref()
        .map(|project| project.name.clone())
        .unwrap_or_default();
    let account_rows = accounts.iter().map(|account| {
        let scopes = install_scopes(offer, &account.id);
        let id = account.id.clone();
        let panel = panel.clone();
        let selector = format!("plugin-install-account-{}", account.id);
        let reason = scopes.is_empty().then(|| {
            offer
                .entry
                .source
                .marketplace
                .as_ref()
                .map(|marketplace| {
                    ts!(
                        "no_marketplace",
                        name = account.name,
                        marketplace = marketplace
                    )
                })
                .unwrap_or_else(|| ts!("not_offered", name = account.name))
        });
        kids!(
            vstack().test_id(move || selector.clone()).gap(2.0),
            kids!(
                hstack().gap(8.0).items_center(),
                material::status_dot(account.color),
                Checkbox::new(ss!("plugin-install-account-{}", account.id))
                    .label(account.name.clone())
                    .checked(chosen.contains(&account.id))
                    .disabled(scopes.is_empty())
                    .on_activate(move |checked, _, cx| {
                        let checked = *checked;
                        let id = id.clone();
                        panel.update(cx, |this, cx| {
                            if let Some(draft) = this.install.as_mut() {
                                if checked {
                                    draft.accounts.insert(id);
                                } else {
                                    draft.accounts.remove(&id);
                                }
                            }
                            cx.changed();
                        });
                    })
            ),
            ..reason.map(|reason| {
                block()
                    .pad_left(20.0)
                    .text_secondary(compact, cx)
                    .ink(muted)
                    .child(reason)
            })
        )
    });
    let scope_label = |scope: PluginScope| match scope {
        PluginScope::Project => ts!("install_scope.project", project = project_name),
        PluginScope::Local => ts!("install_scope.local", project = project_name),
        _ => ts!("install_scope.user"),
    };
    let scope_help = match scope {
        PluginScope::Project => t!("install_scope.project_help"),
        PluginScope::Local => t!("install_scope.local_help"),
        _ => t!("install_scope.user_help"),
    };
    let scopes = (offered.len() > 1).then(|| {
        let choices = offered.iter().map(|option| {
            let option = *option;
            let panel = panel.clone();
            Choice::new(
                ss!("plugin-install-scope-{}", scope_key(option)),
                scope_label(option),
            )
            .selected(option == scope)
            .on_select(move |_, cx| {
                panel.update(cx, |this, cx| {
                    if let Some(draft) = this.install.as_mut() {
                        draft.scope = option;
                    }
                    cx.changed();
                });
            })
        });
        kids!(
            vstack().gap(4.0),
            crate::typography::caption(t!("scope_title"), cx),
            ChoiceGroup::new("plugin-install-scopes")
                .compact(compact)
                .choices(choices.collect::<Vec<_>>()),
            block()
                .text_secondary(compact, cx)
                .ink(muted)
                .child(scope_help.into_owned())
        )
    });
    let commands: Vec<Widget> = accounts
        .iter()
        .filter(|account| chosen.contains(&account.id))
        .filter_map(|account| {
            let op = PluginOp::Install {
                id: entry_id.clone(),
                scope,
                accept_command: None,
            };
            let line = agent::plugin_op_command(kind, account.binary.as_deref(), &op)?;
            let selector = format!("plugin-install-command-{}", account.id);
            Some(
                kids!(
                    vstack().test_id(move || selector.clone()).gap(2.0),
                    crate::typography::code(verbatim(line, cx), cx),
                    block()
                        .text_secondary(compact, cx)
                        .ink(muted)
                        .child(t!("runs_as", name = account.name))
                )
                .widget(),
            )
        })
        .collect();
    let count = chosen.len();
    let confirm_panel = panel.clone();
    let cancel_panel = panel.clone();
    kids!(vstack()
        .id("plugin-install-body")
        .map_view(|col| {
            if compact {
                col.fill_width()
            } else {
                col.width(380.)
            }
        })
        .pad(12.0)
        .gap(12.0), if !compact => block()
                    .text_body(false, cx)
                    .font_medium()
                    .child(t!("install_title", name = offer.entry.name)), kids!(vstack()
                .gap(6.0), crate::typography::caption(t!("install_accounts"), cx), ..account_rows), ..scopes, if !commands.is_empty() => material::card(cx).fill_width().gap(8.0).children(commands), kids!(hstack()
                .fill_width()
                .justify_end()
                .gap(8.0), if !compact => Button::new("plugin-install-cancel")
                            .ghost()
                            .label(tr!("settings.cancel"))
                            .on_activate(move |_, _, cx| {
                                cancel_panel.update(cx, |this, cx| {
                                    this.install = None;
                                    cx.changed();
                                })
                            }), Button::new_dbg("plugin-install-confirm")
                        .primary()
                        .when(compact, |button| button.fill_width())
                        .disabled(count == 0)
                        .label(if count > 1 {
                            ts!("install_to_count", count = count)
                        } else {
                            ts!("action.install")
                        })
                        .on_activate(move |_, _, cx| {
                            confirm_panel.update(cx, |this, cx| {
                                if let Some(draft) = this.install.as_mut() {
                                    draft.scope = scope;
                                }
                                this.confirm_install(cx)
                            })
                        })))
        .widget()
}

pub(super) fn note_row(text: String, cx: &ClientUi) -> Widget {
    material::group_row_stacked(cx)
        .justify_center()
        .text_secondary(false, cx)
        .muted_fg(cx)
        .child(text)
        .widget()
}

pub(super) fn stopped(catalog: &ProviderPluginCatalog) -> bool {
    catalog.state
        == PluginCatalogState::Stale {
            reason: PluginStaleReason::Stopped,
        }
}

pub(super) fn note_card(text: String, cx: &ClientUi) -> Widget {
    material::grouped(vec![note_row(text, cx)], cx).widget()
}

pub(super) fn source_chip(
    entry: &ProviderPluginEntry,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget {
    let label = match (&entry.source.marketplace, entry.source.kind) {
        (Some(marketplace), PluginSourceKind::Unknown) => marketplace.clone(),
        (Some(marketplace), kind) => format!("{marketplace} · {}", source_kind_label(kind)),
        (None, kind) => source_kind_label(kind),
    };
    material::semantic_chip(label, cx.theme().muted, cx.theme().muted_foreground, cx)
}

pub(super) fn components_line(
    entry: &ProviderPluginEntry,
    compact: bool,
    cx: &ClientUi,
) -> Option<Widget> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(declared) = &entry.declared {
        for (key, names) in [
            ("skills", &declared.skills),
            ("agents", &declared.agents),
            ("hooks", &declared.hooks),
            ("mcp_servers", &declared.mcp_servers),
            ("lsp_servers", &declared.lsp_servers),
            ("apps", &declared.apps),
        ] {
            if let Some(names) = names.as_ref().filter(|names| !names.is_empty()) {
                parts.push(format!(
                    "{} {}",
                    tr!(format!("providers.plugins.declared.{key}")),
                    names.len()
                ));
            }
        }
        if let Some(untrusted) = declared
            .untrusted_hooks
            .as_ref()
            .filter(|hooks| !hooks.is_empty())
        {
            parts.push(format!(
                "{} {}",
                t!("declared.untrusted_hooks"),
                untrusted.len()
            ));
        }
    }
    if let Some(cost) = &entry.always_on {
        parts.push(ts!("always_on", cost = cost));
    }
    (!parts.is_empty()).then(|| {
        block()
            .text_secondary(compact, cx)
            .muted_fg(cx)
            .child(parts.join(" · "))
            .widget()
    })
}

pub(super) fn details(rcx: RowCtx<'_>, cx: &ClientUi) -> impl crate::scene::IntoWidget {
    let RowCtx {
        columns,
        row,
        project,
        scope,
        ..
    } = rcx;
    let entry = &row.entry;
    let muted = cx.theme().muted_foreground;
    let mut col = vstack().fill_width().pad_top(8.0).gap(8.0);
    if let Some(declared) = &entry.declared {
        for (key, names) in [
            ("skills", &declared.skills),
            ("agents", &declared.agents),
            ("hooks", &declared.hooks),
            ("untrusted_hooks", &declared.untrusted_hooks),
            ("mcp_servers", &declared.mcp_servers),
            ("lsp_servers", &declared.lsp_servers),
            ("apps", &declared.apps),
        ] {
            let Some(names) = names else {
                continue;
            };
            col = col.child(kids!(
                hstack()
                    .fill_width()
                    .items_start()
                    .gap(8.0)
                    .text_secondary(false, cx),
                block()
                    .width(96.)
                    .fixed()
                    .ink(muted)
                    .child(fade_text(tr!(format!("providers.plugins.declared.{key}")))),
                block().grow_min().child(if names.is_empty() {
                    ts!("none_declared")
                } else {
                    names.join(", ")
                })
            ));
        }
    }
    for (account, cell) in columns.iter().zip(&row.cells) {
        let Some(cell) = cell else {
            continue;
        };
        let scopes: Vec<PluginScope> = if project {
            vec![PluginScope::Project, PluginScope::Local]
        } else {
            vec![scope]
        };
        for scope in scopes {
            let Some(installation) = installation(cell, scope) else {
                continue;
            };
            col = col.child(kids!(
                vstack().fill_width().gap(2.0).text_secondary(false, cx),
                kids!(
                    hstack().gap(6.0).items_center(),
                    material::status_dot(account.color),
                    fade_text(account.name.clone()),
                    block().ink(muted).child(fade_text(scope_label(scope))),
                    ..installation
                        .version
                        .clone()
                        .map(|version| { crate::typography::meta_mono(version, false, cx) })
                ),
                ..installation.location.as_ref().map(|location| {
                    block()
                        .pad_left(12.0)
                        .text_meta_mono(false, cx)
                        .child(location.display().to_string())
                })
            ));
        }
        for (key, text) in &cell.diagnostics {
            col = col.child(kids!(
                vstack().fill_width().gap(2.0),
                crate::typography::caption(
                    format!("{} · {}", diagnostic_label(key), account.name),
                    cx,
                ),
                material::card(cx)
                    .fill_width()
                    .text_code(cx)
                    .child(verbatim(text.clone(), cx))
            ));
        }
    }
    col
}

pub(super) fn challenge_body(
    challenge: &PluginChallenge,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget {
    let muted = cx.theme().muted_foreground;
    let field = |label: SmolStr, value: String| {
        kids!(
            vstack().fill_width().gap(2.0),
            crate::typography::caption(label, cx),
            block()
                .fill_width()
                .text_code(cx)
                .child(verbatim(value, cx))
        )
    };
    let body = match &challenge.kind {
        PluginChallengeKind::AcceptCommand {
            command,
            sha256,
            mode,
        } => kids!(
            vstack().fill_width().gap(12.0).when_some(
                challenge.native_text.clone(),
                |col, text| {
                    col.child(
                        material::card(cx)
                            .fill_width()
                            .text_code(cx)
                            .child(verbatim(text, cx)),
                    )
                }
            ),
            field(ts!("challenge.command").into(), command.clone()),
            field(ts!("challenge.sha256").into(), sha256.clone())
        )
        .when_some(mode.clone(), |col, mode| {
            col.child(field(ts!("challenge.mode").into(), mode))
        }),
        PluginChallengeKind::ConfirmDestructive { uninstalls } => kids!(
            vstack().fill_width().gap(8.0).text_body(false, cx),
            {
                if uninstalls.is_empty() {
                    t!("challenge.destructive_none")
                } else {
                    t!("challenge.destructive_body")
                }
            },
            ..uninstalls.iter().map(|id| {
                let selector = format!("plugin-challenge-uninstall-{id}");
                block()
                    .test_id(move || selector.clone())
                    .pad_left(12.0)
                    .child(verbatim(id.clone(), cx))
            })
        )
        .when_some(challenge.native_text.clone(), |col, text| {
            col.child(block().ink(muted).child(verbatim(text, cx)))
        }),
    };
    block()
        .id("plugin-challenge-body")
        .fill_width()
        .max_height(360.)
        .overflow_y_scroll_area()
        .child(body)
}

pub(super) fn verbatim(text: String, cx: &ClientUi) -> impl crate::scene::IntoWidget {
    block()
        .fill_width()
        .font_family(cx.theme().mono_font_family.clone())
        .child(text)
}

pub(super) fn scope_key(scope: PluginScope) -> &'static str {
    match scope {
        PluginScope::User => "user",
        PluginScope::Project => "project",
        PluginScope::Local => "local",
        PluginScope::Managed => "managed",
        PluginScope::Session => "session",
    }
}

pub(super) fn scope_label(scope: PluginScope) -> String {
    tr_s!(format!("providers.plugins.scope.{}", scope_key(scope)))
}

pub(super) fn source_kind_label(kind: PluginSourceKind) -> String {
    match kind {
        PluginSourceKind::Official => t!("source.official"),
        PluginSourceKind::ThirdParty => t!("source.third_party"),
        PluginSourceKind::LocalPath => t!("source.local_path"),
        PluginSourceKind::Git => t!("source.git"),
        PluginSourceKind::Npm => t!("source.npm"),
        PluginSourceKind::Command => t!("source.command"),
        PluginSourceKind::Unknown => t!("source.unknown"),
    }
    .into_owned()
}

pub(super) fn diagnostic_label(key: &str) -> String {
    match key {
        "details" | "details_error" | "message" | "update_outcome" | "old_version"
        | "new_version" | "install_policy" | "auth_policy" | "availability" | "disabled_reason"
        | "apps_needing_auth" => tr_s!(format!("providers.plugins.diagnostic.{key}")),
        other => other.to_string(),
    }
}

pub(super) fn plugins_of(
    store: &WorkspaceStore,
    kind: ProviderKind,
) -> tcode_protocol::PluginsDescription {
    crate::harness_dialog::describe(store, &crate::harness_dialog::HarnessId::Native(kind))
        .map(|description| description.plugins)
        .unwrap_or_default()
}

pub(super) fn home_path_of(store: &WorkspaceStore, kind: ProviderKind) -> bool {
    crate::harness_dialog::describe(store, &crate::harness_dialog::HarnessId::Native(kind))
        .is_some_and(|description| description.home_path)
}
