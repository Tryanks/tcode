use super::*;

impl ChatView {
    pub(super) fn render_empty_state(&self, cx: &mut ModelCx<Self>) -> Widget {
        if !self.workspace_store.read(cx).scope().is_full() {
            return crate::material::empty_state(
                Icon::new(IconName::Folder),
                tr!("member.empty_title"),
                tr!("member.empty_description"),
                cx,
            )
            .widget();
        }
        if self.workspace_store.read(cx).view_only() {
            return crate::material::empty_state(
                Icon::new(IconName::Folder),
                tr!("machines.access.mark"),
                tr!(
                    "machines.access.composer",
                    machine = self.workspace_store.read(cx).host_title()
                ),
                cx,
            )
            .widget();
        }
        if self.window_state.read(cx).compact {
            return crate::material::empty_state(
                Icon::new(IconName::Folder),
                tr!("mobile.projects_empty"),
                tr!("mobile.projects_help"),
                cx,
            )
            .widget();
        }
        block().grow().widget()
    }
}

const RECENT_THREADS: usize = 3;

impl ChatView {
    pub(super) fn location(&self, cx: &ClientUi) -> Option<tcode_core::project::Project> {
        let store = self.workspace_store.read(cx);
        let id = self.session_id.as_deref()?;
        let project_id = store
            .session_status_for(Some(id), cx)
            .and_then(|status| status.project_id.clone())
            .or_else(|| store.thread_meta(id)?.project_id.clone())?;
        store.project(&project_id).cloned()
    }

    pub(super) fn open_project_picker(&self, cx: &mut ModelCx<Self>) {
        let from = crate::store::DraftTarget {
            host: self.workspace_store.read(cx).host_key(),
            project_id: self
                .location(cx)
                .filter(|project| !project.quick_chat)
                .map(|project| project.id),
        };
        self.window_state
            .update(cx, |state, cx| state.open_project_picker(Some(from), cx));
    }

    pub(super) fn slogan_seed(&mut self) -> u64 {
        *self.slogan_seed.get_or_insert_with(|| {
            use std::hash::{BuildHasher as _, Hasher as _};
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        })
    }

    pub(super) fn render_new_thread_page(
        &mut self,
        composer: Widget,
        shift: f32,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let seed = self.slogan_seed();
        let project = self.location(cx);
        let image_host = self.workspace_store.read(cx).image_host();
        let muted = cx.theme().muted_foreground;
        let slogan = &cx.theme().tokens.typography.xl;
        let words = |text: &str| {
            block()
                .text_token(slogan)
                .font_weight(600)
                .fg(cx)
                .child(fade_text(text.trim().to_owned()))
        };
        let picker = |id: &'static str, lead: Widget, label: Widget| {
            Button::new(id)
                .motion(&self.motion)
                .test_id(move || id.into())
                .ghost()
                .outline()
                .chip()
                .aria_label(tr!("chat.choose_project"))
                .child(kids!(
                    hstack().gap(6.0).items_center(),
                    lead,
                    label,
                    Icon::new(IconName::ChevronDown).size(12.0).ink(muted)
                ))
                .on_activate(cx.handler(|this, _, _, cx| this.open_project_picker(cx)))
        };

        let add_project = self.workspace_store.read(cx).may_operate().then(|| {
            Button::new("new-thread-add-project")
                .motion(&self.motion)
                .ghost()
                .chip()
                .aria_label(tr!("sidebar.add_project"))
                .child(kids!(
                    hstack().gap(6.0).items_center(),
                    Icon::empty()
                        .path("icons/folder-plus.svg")
                        .size(14.0)
                        .ink(muted),
                    crate::typography::body(fade_text(tr!("sidebar.add_project")), false, cx,)
                ))
                .on_activate(cx.handler(|this, _, window, cx| {
                    crate::add_project_dialog::open(this.workspace_store.clone(), window, cx);
                }))
        });
        let title = hstack()
            .flex_wrap()
            .justify_center()
            .items_center()
            .gap(8.0)
            .dbg("new-thread-title");
        let hero = vstack()
            .fill_width()
            .items_center()
            .gap(12.0)
            .pad_bottom(20.0)
            .pad_x(CONTENT_MIN_PADDING)
            .pad_right(CONTENT_MIN_PADDING + shift);
        let hero = match project.as_ref().filter(|project| !project.quick_chat) {
            None => kids!(
                hero,
                title.child(words(&tr!(crate::i18n::variant_key(
                    "chat.slogan_quick",
                    seed
                )))),
                kids!(
                    hstack().items_center().gap(8.0),
                    picker(
                        "new-thread-kind",
                        Icon::empty()
                            .path("icons/message-square.svg")
                            .size(14.0)
                            .ink(muted)
                            .widget(),
                        crate::typography::body(fade_text(tr!("sidebar.quick_chat")), false, cx,)
                            .widget(),
                    ),
                    ..add_project
                )
            ),
            Some(project) => {
                let sentence = tr_s!(crate::i18n::variant_key("chat.slogan_project", seed));
                let (before, after) = sentence
                    .split_once("%{project}")
                    .unwrap_or((sentence.as_str(), ""));
                hero.child(
                    kids!(title, if !before.trim().is_empty() => words(before), picker(
                            "new-thread-project",
                            crate::project_icon::artwork(image_host, project, 18.),
                            words(&project.name).widget(),
                        ), if !after.trim().is_empty() => words(after)),
                )
            }
        };

        kids!(
            vstack()
                .id_dbg("new-thread-page")
                .grow_min_h()
                .fill_width()
                .justify_center()
                .pad_bottom(48.),
            hero,
            composer,
            ..self.render_recent_threads(project.as_ref(), shift, cx)
        )
        .widget()
    }

    fn render_recent_threads(
        &self,
        project: Option<&tcode_core::project::Project>,
        shift: f32,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let store = self.workspace_store.read(cx);
        let current = self.session_id.as_deref();
        let threads: Vec<_> = store
            .grouped_sessions()
            .into_iter()
            .find(|group| match project {
                Some(project) => group.project.id == project.id,
                None => group.project.quick_chat,
            })?
            .sessions
            .into_iter()
            .filter(|meta| Some(meta.id.as_str()) != current)
            .take(RECENT_THREADS)
            .collect();
        if threads.is_empty() {
            return None;
        }
        let now = self.workspace_store.read(cx).host_now_secs(cx);
        let rows = threads.into_iter().map(|meta| {
            let id = meta.id.clone();
            kids!(
                crate::material::accessible_clickable(
                    crate::material::selectable_row(hstack(), false, false, cx)
                        .fill_width()
                        .gap(12.0)
                        .pointer()
                        .dbg(format!("new-thread-recent-{}", meta.id)),
                    ss!("new-thread-recent-{}", meta.id),
                    Role::Button,
                    meta.title.clone(),
                    cx,
                )
                .on_activate(cx.handler(move |this, _, _, cx| {
                    let id = id.clone();
                    this.workspace_store
                        .update(cx, |store, cx| store.show_thread(id, cx));
                })),
                block()
                    .grow_clip()
                    .text_body(false, cx)
                    .fg(cx)
                    .child(fade_text(meta.title.clone())),
                block().fixed().text_secondary(false, cx).child(fade_text(
                    crate::time::humanize_ago(now.saturating_sub(meta.updated_at)),
                ))
            )
            .widget()
        });
        Some(
            hstack()
                .fill_width()
                .justify_center()
                .pad_x(CONTENT_MIN_PADDING)
                .pad_right(CONTENT_MIN_PADDING + shift)
                .child(kids!(
                    vstack()
                        .fill_width()
                        .max_width(CONTENT_MAX_WIDTH)
                        .min_width(0.0)
                        .pad_top(8.0)
                        .gap(2.0)
                        .dbg("new-thread-recent"),
                    block()
                        .pad_x(crate::material::selectable_row_inset(false))
                        .pad_bottom(4.0)
                        .text_caption(cx)
                        .child(fade_text(tr!("chat.continue_recent"))),
                    ..rows
                ))
                .widget(),
        )
    }
}
