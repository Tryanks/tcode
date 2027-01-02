use super::*;

impl SettingsPage {
    pub(super) fn render_archived(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let groups = self.store.read(cx).archived_groups();
        let failure = self.store.read(cx).archived_failure().map(str::to_owned);
        let slot = if !groups.is_empty() {
            "list"
        } else if failure.is_some() {
            "failed"
        } else if self.store.read(cx).archived_loading() {
            "loading"
        } else {
            "empty"
        };
        let mut groups = Some(groups).filter(|groups| !groups.is_empty());
        let body =
            crate::motion::cross_fade("archived-body", slot, window, cx, |slot, window, cx| {
                match *slot {
                    "list" => match groups.take() {
                        Some(groups) => self.render_archived_list(groups, window, cx).widget(),
                        None => crate::empty(),
                    },
                    slot => kids!(
                        vstack().gap(crate::material::section_gap(cx)),
                        crate::material::group_caption(tr!("settings.archived_section"), cx,),
                        (if slot == "loading" {
                            crate::material::empty_row(tr!("settings.archived_loading"), cx)
                        } else if slot == "failed" {
                            crate::material::empty_row(
                                tr!(
                                    "settings.archived_failed",
                                    error = failure.clone().unwrap_or_default()
                                ),
                                cx,
                            )
                        } else {
                            crate::material::empty_state(
                                Icon::new(IconName::Inbox),
                                tr!("settings.archived_empty"),
                                String::new(),
                                cx,
                            )
                        })
                    )
                    .widget(),
                }
            });
        vstack().child(body)
    }

    pub(super) fn render_archived_list(
        &mut self,
        groups: Vec<tcode_core::project::ProjectGroup>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let full = self.store.read(cx).may_operate();

        let flat: Vec<((SmolStr, SmolStr), SessionMeta)> = groups
            .into_iter()
            .flat_map(|group| {
                let project = (
                    SmolStr::from(group.project.id),
                    SmolStr::from(group.project.name),
                );
                group
                    .sessions
                    .into_iter()
                    .map(move |meta| (project.clone(), meta))
            })
            .collect();
        let total = flat.len();
        let (page, start, end) = page_bounds(total, self.archived_page, ARCHIVED_PER_PAGE);
        self.archived_page = page;

        let now = self.store.read(cx).host_now_secs(cx);
        let gap = crate::material::section_gap(cx);
        let col = kids!(
            vstack(),
            kids!(crate::scene::hstack()
            .items_center()
            .gap(8.0)
            .child(crate::typography::secondary(
                fade_text(tr!(
                    "settings.archived_range",
                    from = start + 1,
                    to = end,
                    count = total
                )),
                self.window_state.read(cx).compact,
                cx,
            ))
            .spacer(), Button::new("archived-prev")
                    .outline_sm()
                    .label(tr!("settings.archived_prev"))
                    .disabled(page == 0)
                    .on_activate(cx.handler(|this, _, _, cx| {
                        this.archived_page = this.archived_page.saturating_sub(1);
                        cx.changed();
                    })), Button::new("archived-next")
                    .outline_sm()
                    .label(tr!("settings.archived_next"))
                    .disabled(end >= total)
                    .on_activate(cx.handler(|this, _, _, cx| {
                        this.archived_page += 1;
                        cx.changed();
                    })), if full => Button::new("archived-delete-all")
                        .danger()
                        .small()
                        .label(tr!("settings.archived_delete_all"))
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            this.confirm_delete_all_archived(window, cx);
                        }))),
            block().pad_top(gap).child(crate::material::group_caption(
                tr!("settings.archived_section"),
                cx,
            ))
        );
        let mut projects: Vec<(SmolStr, (SmolStr, Vec<SessionMeta>))> = Vec::new();
        for ((project_id, project_name), meta) in &flat[start..end] {
            match projects.last_mut() {
                Some((id, (_, sessions))) if id == project_id => sessions.push(meta.clone()),
                _ => projects.push((
                    project_id.clone(),
                    (project_name.clone(), vec![meta.clone()]),
                )),
            }
        }
        let compact = self.window_state.read(cx).compact;
        let projects = crate::motion::keyed(
            "archived-projects",
            projects,
            window,
            cx,
            |project_id, (project_name, sessions), window, cx| {
                let rows = sessions
                    .iter()
                    .map(|meta| (SmolStr::from(meta.id.clone()), meta.clone()));
                let rows = crate::motion::keyed(
                    ss!("archived-rows-{project_id}"),
                    rows,
                    window,
                    cx,
                    |_, meta, _, cx| self.archived_row(meta, now, full, compact, cx),
                );
                kids!(
                    vstack().pad_top(gap),
                    crate::material::group_caption(project_name.clone(), cx),
                    rows.render(crate::material::group(cx))
                )
                .widget()
            },
        );
        col.child(projects.render(vstack().fill_width()))
    }

    pub(super) fn archived_row(
        &self,
        meta: &SessionMeta,
        now: u64,
        full: bool,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let created = tr!(
            "settings.archived_created",
            when = humanize_ago(now.saturating_sub(meta.created_at))
        );
        let desc = match meta.archived_at {
            Some(archived_at) => format!(
                "{} · {created}",
                tr!(
                    "settings.archived_at",
                    when = humanize_ago(now.saturating_sub(archived_at))
                ),
            ),
            None => created.into_owned(),
        };
        let id_unarchive = meta.id.clone();
        let id_delete = meta.id.clone();
        let title = meta.title.clone();
        let row =
            crate::settings_rows::flip_row(&self.motion, format!("archived-{}", meta.id), compact);
        let layout = row.row(
            crate::settings_rows::row_labels(
                meta.title.clone(),
                Some(desc.into()),
                None,
                compact,
                cx,
            ),
            crate::scene::hstack()
                .fixed()
                .gap(8.0)
                .when(!self.store.read(cx).view_only(), |row| {
                    row.child(
                        Button::new(ss!("unarchive-{}", meta.id))
                            .outline()
                            .small()
                            .label(tr!("settings.unarchive"))
                            .on_activate(cx.handler(move |this, _, _, cx| {
                                let id = id_unarchive.clone();
                                this.store.update(cx, |store, _cx| {
                                    store.unarchive_session(id);
                                });
                            })),
                    )
                })
                .when(full, |row| {
                    row.child(
                        Button::new(ss!("delete-perm-{}", meta.id))
                            .danger()
                            .small()
                            .label(tr!("settings.delete_permanently"))
                            .on_activate(cx.handler(move |this, _, window, cx| {
                                this.confirm_delete_archived(&id_delete, &title, window, cx);
                            })),
                    )
                }),
            cx,
        );
        row.render(layout)
    }

    pub(super) fn confirm_delete_archived(
        &self,
        session_id: &str,
        title: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        crate::sidebar::confirm_delete(
            self.store.clone(),
            session_id.to_string(),
            title.to_string(),
            tr!("settings.delete_permanently").into(),
            window,
            cx,
        );
    }

    pub(super) fn confirm_delete_all_archived(&self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(deletion) = self.store.read(cx).archived_deletion() else {
            return;
        };
        let (title, description) = if deletion.unarchived == 0 {
            (
                tr!(
                    "settings.archived_delete_all_title",
                    count = deletion.archived
                ),
                tr!("settings.archived_delete_all_description"),
            )
        } else {
            (
                tr!(
                    "settings.archived_delete_all_tree_title",
                    count = deletion.archived,
                    unarchived = deletion.unarchived
                ),
                tr!(
                    "settings.archived_delete_all_tree_description",
                    total = deletion.archived + deletion.unarchived
                ),
            )
        };
        let store = self.store.clone();
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(
                title,
                description,
                tr!("settings.delete_permanently"),
                move |_, cx| {
                    store.update(cx, |store, _| store.delete_archived(deletion.clone()));
                    true
                },
            )
            .danger(),
        );
    }
}
