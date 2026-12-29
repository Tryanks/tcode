use super::*;

pub(super) fn shelf_section<R>(
    rows: &[R],
    top: usize,
    shelved: impl Fn(&R) -> bool,
) -> Option<std::ops::Range<usize>> {
    let header = rows.get(..=top)?.iter().rposition(|row| !shelved(row))?;
    let below = &rows[header + 1..];
    let count = below.iter().take_while(|row| shelved(row)).count();
    Some(header..header + 1 + count)
}

pub(super) fn keep_in_view(list: &ListState, header: Option<usize>) {
    if let Some(item_ix) = header.filter(|header| *header <= list.logical_scroll_top().item_ix) {
        list.scroll_to(gpui::ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
    }
}

impl SessionsSidebar {
    pub(super) fn reveal_selected_settled(&mut self, cx: &mut Context<Self>) {
        let selected = self.current_row(cx);
        if selected == self.last_selected {
            return;
        }
        let found = selected.as_ref().and_then(|thread| {
            let store = self.store_of(&thread.host)?;
            let meta = store.read(cx).thread_meta(&thread.session_id)?.clone();
            Some((store, meta))
        });
        if selected.is_some() && found.is_none() {
            return;
        }
        let host = selected.as_ref().map(|thread| thread.host.clone());
        self.last_selected = selected;
        let (Some((store, meta)), Some(host)) = (found, host) else {
            return;
        };
        if meta.is_settled()
            && let Some(project_id) = meta.project_id.clone()
        {
            let shelf = Shelf::Project(ProjectKey {
                host,
                project_id: project_id.clone(),
            });
            if self.expanded_settled.insert(shelf.clone()) {
                self.settled_limits.remove(&shelf);
            }
            if store.read(cx).is_project_collapsed(&project_id) {
                store.update(cx, |store, cx| {
                    store.toggle_project_collapsed(project_id, cx)
                });
            }
        }
        self.compact_model_dirty = true;
    }

    pub(super) fn reveal_pinned_row(
        &mut self,
        list: &ListState,
        scroll: &crate::motion::ListScroll,
        row: Option<(usize, bool)>,
        cx: &App,
    ) {
        match row {
            Some((index, true)) => {
                scroll.reveal(list, index, cx);
                self.reveal_pinned = None;
            }
            Some((_, false)) => {}
            None => self.reveal_pinned = None,
        }
    }

    pub(super) fn limit_settled_rows(&self, shelf: &Shelf, rows: &mut Vec<Listed>) {
        let open = self.expanded_settled.contains(shelf);
        let limit = if self.fold_shown(&fold_key(Fold::Shelf, &self.shelf_name(shelf)), open) {
            self.settled_limits.get(shelf).copied().unwrap_or(10)
        } else {
            0
        };
        let mut index = 0;
        rows.retain(|(host, meta)| {
            let keep = index < limit || self.is_selected(host, &meta.id);
            index += 1;
            keep
        });
    }

    pub(super) fn shelf_factors(
        &self,
        shelf: &Shelf,
        rows: &[Listed],
        more: bool,
    ) -> (Vec<f32>, f32) {
        let open = self.expanded_settled.contains(shelf);
        let progress = self.fold_progress(&fold_key(Fold::Shelf, &self.shelf_name(shelf)), open);
        let count = rows
            .iter()
            .filter(|(host, meta)| !self.is_selected(host, &meta.id))
            .count()
            + usize::from(more);
        let mut index = 0;
        let factors = rows
            .iter()
            .map(|(host, meta)| {
                if self.is_selected(host, &meta.id) {
                    return 1.;
                }
                index += 1;
                fold_factor(progress, index - 1, count)
            })
            .collect();
        (factors, fold_factor(progress, index, count))
    }

    pub(super) fn settled_more_count(&self, shelf: &Shelf, hidden: usize) -> Option<usize> {
        let open = self.expanded_settled.contains(shelf);
        (self.fold_shown(&fold_key(Fold::Shelf, &self.shelf_name(shelf)), open) && hidden > 0)
            .then(|| hidden.min(25))
    }

    pub(super) fn render_settled_more(
        &self,
        shelf: &Shelf,
        count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let key = self.shelf_name(shelf);
        let shelf = shelf.clone();
        let compact = self.compact(cx);
        selectable_row(
            crate::material::accessible_clickable(
                h_flex(),
                ss!("settled-more-{key}"),
                Role::Button,
                tr!("sidebar.show_more_settled", count = count),
                cx,
            ),
            false,
            compact,
            cx,
        )
        .debug_selector(move || format!("settled-more-{key}"))
        .w_full()
        .text_secondary(compact, cx)
        .cursor_pointer()
        .child(Icon::new(IconName::Plus))
        .child(fade_text(tr!("sidebar.show_more_settled", count = count)))
        .on_click(cx.listener(move |this, _, _, cx| {
            *this.settled_limits.entry(shelf.clone()).or_insert(10) += 25;
            this.compact_model_dirty = true;
            cx.notify();
        }))
        .into_any_element()
    }

    pub(super) fn render_active_empty(&self, cx: &App) -> gpui::AnyElement {
        empty_row(tr!("sidebar.active_empty"), cx).into_any_element()
    }

    fn keep_settled_header(&self, shelf: &Shelf, cx: &App) {
        if self.compact(cx) {
            let header = self.compact_model.as_ref().and_then(|model| {
                model.rows.iter().position(
                    |row| matches!(row, CompactListRow::Settled { shelf: of, .. } if of == shelf),
                )
            });
            keep_in_view(&self.compact_list_state, header);
            return;
        }
        let (list, keys, name) = match shelf {
            Shelf::Recent => (&self.flat_list_state, &self.flat_row_keys, String::new()),
            Shelf::Project(_) => (
                &self.grouped_list_state,
                &self.grouped_row_keys,
                self.shelf_name(shelf),
            ),
        };
        let header = keys
            .iter()
            .position(|(kind, id)| *kind == "settled" && *id == name);
        keep_in_view(list, header);
    }

    pub(super) fn render_settled_header(
        &self,
        shelf: &Shelf,
        count: usize,
        scope: Option<&ProjectKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let expanded = self.expanded_settled.contains(shelf);
        let key = self.shelf_name(shelf);
        let color = match &self.drag {
            None => cx.theme().muted_foreground,
            Some(drag) if drag.target(scope) == Some(ThreadSection::Settled) => cx.theme().primary,
            Some(_) => cx.theme().sidebar_foreground,
        };
        let color = crate::motion::step((ss!("settled-{key}"), "color"), color, window, cx);
        let turned = self.fold_progress(&fold_key(Fold::Shelf, &key), expanded);
        let shelf = shelf.clone();
        let compact = self.compact(cx);
        let spacing = &cx.theme().tokens.spacing;
        let inset = if compact {
            px(COMPACT_PAGE_INSET)
        } else {
            spacing.sm
        };
        crate::material::accessible_clickable(
            h_flex(),
            ss!("settled-{key}"),
            Role::Button,
            tr!("sidebar.settled"),
            cx,
        )
        .aria_expanded(expanded)
        .debug_selector(move || format!("settled-{key}"))
        .w_full()
        .h(px(bar_height(Bar::Section, compact)))
        .px(inset)
        .gap(spacing.sm)
        .text_caption(cx)
        .text_color(color)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.expanded_settled.remove(&shelf) {
                this.keep_settled_header(&shelf, cx);
            } else {
                this.settled_limits.remove(&shelf);
                this.expanded_settled.insert(shelf.clone());
            }
            this.compact_model_dirty = true;
            cx.notify();
        }))
        .child(collapse_chevron(turned, cx).text_color(color))
        .child(fade_text(tr!("sidebar.settled")))
        .child(count.to_string())
        .into_any_element()
    }
}
