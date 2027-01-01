use super::*;
use crate::motion::drag_ghost;
use crate::scene::DragMove;
use crate::scene::PointerButton;
use crate::session::WeakModel;
use tcode_core::thread_sort::{active_rank, order_key_between, plan_reorder, thread_section};

const BOUNDARY_LABEL_HEIGHT: f32 = 18.;
const EMPTY_TARGET_HEIGHT: f32 = 36.;
const ARRANGE_HANDLE_SIZE: f32 = 44.;

#[derive(Clone)]
pub(super) struct DraggedThread {
    thread: ThreadKey,
    name: String,
    arranges: bool,
    from: ThreadSection,
    scope: Option<ProjectKey>,
    title: SmolStr,
    can_settle: bool,
    compact: bool,
}

pub(super) struct ThreadDrag {
    pub(super) thread: ThreadKey,
    arranges: bool,
    from: ThreadSection,
    scope: Option<ProjectKey>,
    gap: Option<(ThreadSection, usize)>,
    active_slot: usize,
    others: ThreadSections<String>,
    over: Option<ThreadSection>,
    home: (Option<(ThreadSection, usize)>, Option<ThreadSection>),
    can_settle: bool,
    auto_scroll: crate::scroll::EdgeScroll,
}

pub(super) struct Landing {
    pub(super) thread: ThreadKey,
    from: ThreadSection,
    scope: Option<ProjectKey>,
    gap: (ThreadSection, usize),
    taken: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DragAction {
    Pin,
    Unpin,
    Settle,
    Unsettle,
}

impl DragAction {
    pub(super) fn icon(self) -> IconName {
        match self {
            Self::Pin => IconName::Pin,
            Self::Unpin => IconName::PinOff,
            Self::Settle => IconName::CircleCheck,
            Self::Unsettle => IconName::Undo2,
        }
    }

    pub(super) fn label(self) -> Cow<'static, str> {
        match self {
            Self::Pin => tr!("sidebar.pin"),
            Self::Unpin => tr!("sidebar.unpin"),
            Self::Settle => tr!("sidebar.settle"),
            Self::Unsettle => tr!("sidebar.unsettle"),
        }
    }
}

#[derive(Clone)]
pub(super) enum DropZone {
    Row {
        thread: ThreadKey,
        section: ThreadSection,
    },
    Start(ThreadSection),
    Settled,
}

impl ThreadDrag {
    fn gap_at(&self, section: ThreadSection, index: usize) -> (ThreadSection, usize) {
        match section {
            ThreadSection::Active => (section, self.active_slot),
            _ => (section, index),
        }
    }

    fn action(&self) -> Option<DragAction> {
        use ThreadSection::*;
        match (self.from, self.over?) {
            (Settled, Settled) => None,
            (_, Settled) => self.can_settle.then_some(DragAction::Settle),
            (Pinned, Pinned) | (Active, Active) => None,
            (_, Pinned) => Some(DragAction::Pin),
            (Pinned, Active) => Some(DragAction::Unpin),
            (Settled, Active) => Some(DragAction::Unsettle),
        }
    }

    fn preview<'a>(
        &self,
        host: &HostKey,
        scope: Option<&ProjectKey>,
        sections: ThreadSections<&'a SessionMeta>,
    ) -> ThreadSections<&'a SessionMeta> {
        match self
            .gap
            .filter(|_| self.thread.host == *host && self.scope.as_ref() == scope)
        {
            Some(gap) => moved(sections, &self.thread.session_id, self.from, gap),
            None => sections,
        }
    }

    pub(super) fn target(&self, scope: Option<&ProjectKey>) -> Option<ThreadSection> {
        self.over.filter(|over| {
            self.scope.as_ref() == scope && (*over != ThreadSection::Settled || self.can_settle)
        })
    }
}

fn moved<'a>(
    mut sections: ThreadSections<&'a SessionMeta>,
    id: &str,
    from: ThreadSection,
    (section, index): (ThreadSection, usize),
) -> ThreadSections<&'a SessionMeta> {
    let rows = sections.section_mut(from);
    let Some(position) = rows.iter().position(|meta| meta.id == id) else {
        return sections;
    };
    let meta = rows.remove(position);
    let to = sections.section_mut(section);
    to.insert(index.min(to.len()), meta);
    sections
}

pub(super) fn thread_slot(name: &str) -> SmolStr {
    format!("thread-{name}").into()
}

fn carried_thread(
    sidebar: &WeakModel<SessionsSidebar>,
    title: &SmolStr,
    compact: bool,
    lift: f32,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Widget {
    let action = sidebar
        .upgrade()
        .and_then(|sidebar| sidebar.read(cx).drag.as_ref()?.action());
    if compact {
        let badge = crate::motion::cross_fade_part(
            "thread-drag-action",
            action,
            window,
            cx,
            |action, _, cx| {
                block()
                    .text_secondary(true, cx)
                    .ink(cx.theme().primary)
                    .children(action.map(DragAction::label).map(crate::widgets::fade_text))
                    .widget()
            },
        );
        return drag_ghost::lifted(vstack(), lift)
            .fill_width()
            .height(super::row::PHONE_ROW_HEIGHT)
            .justify_center()
            .pad_x(super::row::PHONE_ROW_INSET)
            .pad_y(cx.theme().tokens.spacing.sm)
            .round(crate::material::radius_overlay(cx))
            .background(cx.theme().list_active)
            .child(
                block()
                    .text_body(true, cx)
                    .line_clamp(2)
                    .fg(cx)
                    .child(title.clone()),
            )
            .child(badge)
            .widget();
    }
    let badge = crate::motion::cross_fade_part(
        "thread-drag-action",
        action,
        window,
        cx,
        |action, _, cx| {
            let Some(action) = *action else {
                return crate::empty();
            };
            hstack()
                .id("thread-drag-badge")
                .role(Role::Status)
                .aria_label(action.label())
                .fixed()
                .height(20.)
                .pad_x(6.)
                .gap(4.0)
                .items_center()
                .round(crate::material::radius_chip(cx))
                .border(1.)
                .border_color(cx.theme().primary.opacity(0.4))
                .background(cx.theme().primary.opacity(0.1))
                .text_token(&cx.theme().tokens.typography.xs)
                .font_medium()
                .ink(cx.theme().primary)
                .child(Icon::new(action.icon()))
                .child(fade_text(action.label()))
                .widget()
        },
    );
    drag_ghost::lifted(super::row::desktop_row_surface(true, cx).horizontal(), lift)
        .fill_width()
        .background(cx.theme().list_active)
        .ink(cx.theme().sidebar_foreground)
        .child(sidebar_label(title.clone()).text_body(false, cx))
        .child(block().fixed().child(badge))
        .widget()
}

impl SessionsSidebar {
    fn in_project_view(&self, cx: &ClientUi) -> bool {
        crate::device::DevicePreferences::sidebar_layout(cx) == SidebarLayout::Grouped
            && self.window_state.read(cx).destination() != Destination::ArrangeThreads
    }

    pub(super) fn list_scope(&self, cx: &ClientUi) -> Option<ProjectKey> {
        if self.window_state.read(cx).destination() == Destination::ArrangeThreads {
            self.arrange_scope.clone()
        } else if self.compact(cx) {
            None
        } else {
            self.project_scope().cloned()
        }
    }

    fn scoped_sections(
        &self,
        host: &HostKey,
        scope: Option<&ProjectKey>,
        cx: &ClientUi,
    ) -> ThreadSections<(SessionMeta, bool)> {
        let (sessions, held) = self
            .store_of(host)
            .map(|store| {
                let store = store.read(cx);
                (store.flat_sessions(), store.settled_held())
            })
            .unwrap_or_default();
        let mut sections = partition_threads(&sessions);
        let project = host_scope(scope, host);
        let shelf = settled_scope(project.flatten(), &HashSet::new());
        sections.settled.retain(|meta| held.reached(&shelf, meta));
        let scoped = |rows: &Vec<&SessionMeta>| {
            rows.iter()
                .map(|meta| {
                    let inside = project.is_some_and(|project| {
                        project.is_none_or(|id| meta.project_id.as_deref() == Some(id))
                    });
                    ((*meta).clone(), inside)
                })
                .collect()
        };
        ThreadSections {
            pinned: scoped(&sections.pinned),
            active: scoped(&sections.active),
            settled: scoped(&sections.settled),
        }
    }

    pub(super) fn dragged_thread(
        &self,
        meta: &SessionMeta,
        state: &ThreadRowState,
        cx: &ClientUi,
    ) -> Option<DraggedThread> {
        let store = self.store_of(&state.thread.host)?;
        let store = store.read(cx);
        (state.renaming.is_none() && !store.view_only()).then(|| DraggedThread {
            thread: state.thread.clone(),
            name: state.name.clone(),
            arranges: store.may_operate() && !self.in_project_view(cx),
            from: thread_section(meta),
            scope: self.list_scope(cx),
            title: meta.title.clone().into(),
            can_settle: !store.settle_blocked_for(&meta.id),
            compact: self.compact(cx),
        })
    }

    pub(super) fn drag_source<E: crate::scene::Interactive>(
        element: E,
        dragged: DraggedThread,
        cx: &ModelCx<Self>,
    ) -> E {
        let sidebar = cx.owner().downgrade();
        element.drag_source(dragged.thread.clone(), move |_, grab, window, cx| {
            Self::begin_drag(sidebar.clone(), &dragged, grab, window, cx)
        })
    }

    pub(super) fn arranged<'a>(
        &self,
        host: &HostKey,
        scope: Option<&ProjectKey>,
        sections: ThreadSections<&'a SessionMeta>,
    ) -> ThreadSections<&'a SessionMeta> {
        if let Some(drag) = &self.drag {
            return drag.preview(host, scope, sections);
        }
        match self
            .landing
            .as_ref()
            .filter(|landing| landing.thread.host == *host && landing.scope.as_ref() == scope)
        {
            Some(landing) => moved(
                sections,
                &landing.thread.session_id,
                landing.from,
                landing.gap,
            ),
            None => sections,
        }
    }

    pub(super) fn lifecycle_answered(
        &mut self,
        host: &HostKey,
        sessions: &[String],
        taken: bool,
        cx: &mut ModelCx<Self>,
    ) {
        if !self.landing.as_ref().is_some_and(|landing| {
            landing.thread.host == *host && sessions.contains(&landing.thread.session_id)
        }) {
            return;
        }
        match self.store_of(host).filter(|_| taken) {
            Some(store) => {
                let revision = store.read(cx).thread_list_revision();
                self.landing.as_mut().expect("checked above").taken = Some(revision);
            }
            None => self.landing = None,
        }
        cx.changed();
    }

    pub(crate) fn dragged_session(&self) -> Option<&ThreadKey> {
        self.drag.as_ref().map(|drag| &drag.thread)
    }

    fn begin_drag(
        sidebar: WeakModel<Self>,
        dragged: &DraggedThread,
        grab: fuju::Point,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let _ = sidebar.update(cx, |this, cx| {
            this.landing = None;
            let thread = &dragged.thread;
            let sections = this.scoped_sections(&thread.host, dragged.scope.as_ref(), cx);
            let gap = (dragged.arranges && dragged.from != ThreadSection::Settled)
                .then(|| {
                    sections
                        .section(dragged.from)
                        .iter()
                        .filter(|(_, inside)| *inside)
                        .position(|(meta, _)| meta.id == thread.session_id)
                        .map(|index| (dragged.from, index))
                })
                .flatten();
            let others = |section| {
                sections
                    .section(section)
                    .iter()
                    .filter(|(meta, inside)| *inside && meta.id != thread.session_id)
                    .map(|(meta, _)| meta.id.clone())
                    .collect()
            };
            let over = dragged.arranges.then_some(dragged.from);
            let active_slot = this
                .store_of(&thread.host)
                .zip(
                    sections
                        .section(dragged.from)
                        .iter()
                        .find(|(meta, _)| meta.id == thread.session_id),
                )
                .map_or(0, |(store, (meta, _))| {
                    let store = store.read(cx);
                    let mut standing = store.standing(meta);
                    if dragged.from == ThreadSection::Settled {
                        standing.last_activity_at = Some(u64::MAX);
                    }
                    let rank = (active_rank(meta, standing), &meta.id);
                    sections
                        .active
                        .iter()
                        .filter(|(other, inside)| *inside && other.id != meta.id)
                        .filter(|(other, _)| {
                            (active_rank(other, store.standing(other)), &other.id) < rank
                        })
                        .count()
                });
            this.drag = Some(ThreadDrag {
                thread: thread.clone(),
                arranges: dragged.arranges,
                from: dragged.from,
                scope: dragged.scope.clone(),
                gap,
                active_slot,
                others: ThreadSections {
                    pinned: others(ThreadSection::Pinned),
                    active: others(ThreadSection::Active),
                    settled: vec![],
                },
                over,
                home: (gap, over),
                can_settle: dragged.can_settle,
                auto_scroll: Default::default(),
            });
            this.compact_model_dirty = true;
            cx.changed();
        });
        crate::haptics::threshold();
        let (title, compact) = (dragged.title.clone(), dragged.compact);
        drag_ghost::lift(
            thread_slot(&dragged.name),
            grab,
            move |lift, window, cx| carried_thread(&sidebar, &title, compact, lift, window, cx),
            window,
            cx,
        )
    }

    pub(super) fn clear_finished_drag(&mut self, cx: &ClientUi) {
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        let Some(host) = self
            .landing
            .as_ref()
            .map(|landing| landing.thread.host.clone())
        else {
            return;
        };
        let lists = self.host_lists(cx);
        let (Some(of), Some(store)) = (
            lists.iter().find(|lists| lists.host == host),
            self.store_of(&host),
        ) else {
            self.landing = None;
            return;
        };
        let revision = store.read(cx).thread_list_revision();
        let landing = self.landing.as_ref().expect("checked above");
        let (section, index) = landing.gap;
        let listed = host_scope(landing.scope.as_ref(), &host).is_some_and(|project| {
            project_threads(&of.flat, project, &of.hidden, &of.settled, None)
                .section(section)
                .iter()
                .position(|meta| meta.id == landing.thread.session_id)
                == Some(index)
        });
        if listed || landing.taken.is_some_and(|taken| taken != revision) {
            self.landing = None;
        }
    }

    pub(super) fn drop_zone(
        &self,
        element: crate::scene::Block,
        zone: DropZone,
        scope: Option<ProjectKey>,
        cx: &ModelCx<Self>,
    ) -> crate::scene::Block {
        element.on_drag_move::<ThreadKey>(cx.handler(move |this, event: &DragMove, _, cx| {
            if !event.leaving && event.bounds.contains(event.position) {
                let lower = event.position.y > event.bounds.center().y;
                this.drag_over(&zone, scope.as_ref(), lower, cx);
            }
        }))
    }

    fn drag_over(
        &mut self,
        zone: &DropZone,
        scope: Option<&ProjectKey>,
        lower: bool,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(dragged) = self
            .drag
            .as_ref()
            .filter(|drag| drag.arranges)
            .map(|drag| drag.thread.clone())
        else {
            return;
        };
        let among_own = match zone {
            DropZone::Row { thread, section }
                if thread.host != dragged.host && *section != ThreadSection::Settled =>
            {
                let lists = self.thread_lists(cx);
                let rows = self.thread_rows(&lists, scope, &Shelf::Recent);
                let rows = match section {
                    ThreadSection::Pinned => rows.pinned,
                    _ => rows.active,
                };
                Some(
                    rows.iter()
                        .take_while(|(host, meta)| {
                            **host != thread.host || meta.id != thread.session_id
                        })
                        .filter(|(host, meta)| {
                            **host == dragged.host && meta.id != dragged.session_id
                        })
                        .count(),
                )
            }
            _ => None,
        };
        let drag = self.drag.as_ref().expect("checked above");
        let (mut gap, mut over) = (drag.gap, drag.over);
        if drag.scope.as_ref() != scope {
            over = None;
        } else {
            match zone {
                DropZone::Settled
                | DropZone::Row {
                    section: ThreadSection::Settled,
                    ..
                } => over = Some(ThreadSection::Settled),
                DropZone::Start(section) => {
                    gap = Some(drag.gap_at(*section, 0));
                    over = Some(*section);
                }
                DropZone::Row { thread, .. } if *thread == drag.thread => {
                    over = Some(gap.map_or(drag.from, |(section, _)| section));
                }
                DropZone::Row { thread, section } => {
                    let index = match among_own {
                        Some(index) => Some(index),
                        None => drag
                            .others
                            .section(*section)
                            .iter()
                            .position(|other| *other == thread.session_id)
                            .map(|index| index + usize::from(lower)),
                    };
                    if let Some(index) = index {
                        gap = Some(drag.gap_at(*section, index));
                        over = Some(*section);
                    }
                }
            }
        }
        let drag = self.drag.as_mut().expect("checked above");
        if (drag.gap, drag.over) != (gap, over) {
            crate::haptics::selection();
            drag.gap = gap;
            drag.over = over;
            self.compact_model_dirty = true;
            cx.changed();
        }
    }

    pub(super) fn drag_left_list(&mut self, event: &DragMove, cx: &mut ModelCx<Self>) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if !event.leaving && event.bounds.contains(event.position)
            || (drag.gap, drag.over) == drag.home
        {
            return;
        }
        (drag.gap, drag.over) = drag.home;
        self.compact_model_dirty = true;
        cx.changed();
    }

    pub(super) fn drag_auto_scroll(&mut self, event: &DragMove, cx: &mut ModelCx<Self>) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let position = event.position;
        let delta =
            (!event.leaving && event.bounds.x <= position.x && position.x <= event.bounds.right())
                .then(|| crate::scroll::EdgeScroll::speed(position.y, event.bounds))
                .flatten();
        drag.auto_scroll.set(delta, cx, |delta, this, cx| {
            if let Some(list) = this.drag_list(cx) {
                list.scroll_by(delta);
                cx.changed();
            }
        });
    }

    fn drag_list(&self, cx: &ClientUi) -> Option<RowList> {
        self.drag.as_ref()?;
        Some(
            if self.window_state.read(cx).destination() == Destination::ArrangeThreads {
                self.arrange_list_state.clone()
            } else {
                self.flat_list_state.clone()
            },
        )
    }

    pub(super) fn drop_thread(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        cx.changed();
        let gap = match (drag.over, drag.gap) {
            (Some(ThreadSection::Settled), _) => {
                (drag.action() == Some(DragAction::Settle)).then(|| {
                    self.settle_thread(&drag.thread, window, cx);
                    (ThreadSection::Settled, 0)
                })
            }
            (Some(over), Some((section, index))) if over == section => self
                .place_thread(
                    &drag.thread,
                    section,
                    index,
                    drag.scope.as_ref(),
                    window,
                    cx,
                )
                .then_some((section, index)),
            _ => None,
        };
        self.landing = gap.map(|gap| Landing {
            thread: drag.thread,
            from: drag.from,
            scope: drag.scope,
            gap,
            taken: None,
        });
    }

    fn place_thread(
        &mut self,
        thread: &ThreadKey,
        to: ThreadSection,
        index: usize,
        scope: Option<&ProjectKey>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> bool {
        let id = thread.session_id.as_str();
        let Some(meta) = self
            .store_of(&thread.host)
            .and_then(|store| store.read(cx).thread_meta(id).cloned())
        else {
            return false;
        };
        let from = thread_section(&meta);
        let session_id = id.to_owned();
        if to != ThreadSection::Pinned {
            let (command, undo) = match from {
                ThreadSection::Pinned => (
                    Command::UnpinSession {
                        session_id: session_id.clone(),
                    },
                    Some((
                        UndoKind::Unpin,
                        vec![Command::PinSession {
                            session_id,
                            order_key: meta.pin_order.clone(),
                        }],
                    )),
                ),
                ThreadSection::Settled => (Command::UnsettleSession { session_id }, None),
                ThreadSection::Active => return false,
            };
            self.perform_lifecycle(&thread.host, vec![command], undo, window, cx);
            return true;
        }
        let sections = self.scoped_sections(&thread.host, scope, cx);
        let rows = &sections.pinned;
        if from == to
            && rows
                .iter()
                .filter(|(_, inside)| *inside)
                .position(|(meta, _)| meta.id == id)
                == Some(index)
        {
            return false;
        }
        let others: Vec<_> = rows.iter().filter(|(meta, _)| meta.id != id).collect();
        let mut ordered: Vec<(&str, Option<&str>)> = others
            .iter()
            .filter(|(_, inside)| *inside)
            .map(|(meta, _)| (meta.id.as_str(), meta.pin_order.as_deref()))
            .collect();
        ordered.insert(index.min(ordered.len()), (id, meta.pin_order.as_deref()));
        let hidden: Vec<&str> = others
            .iter()
            .filter(|(_, inside)| !*inside)
            .filter_map(|(meta, _)| meta.pin_order.as_deref())
            .collect();
        let mut moved_key = None;
        let mut commands = vec![];
        for (session_id, order_key) in plan_reorder(&ordered, &hidden, id) {
            if session_id == id {
                moved_key = Some(order_key);
            } else {
                commands.push(Command::ReorderPinned {
                    session_id,
                    order_key,
                });
            }
        }
        if from == ThreadSection::Pinned {
            commands.splice(
                0..0,
                moved_key.map(|order_key| Command::ReorderPinned {
                    session_id,
                    order_key,
                }),
            );
        } else {
            commands.insert(
                0,
                Command::PinSession {
                    session_id,
                    order_key: moved_key,
                },
            );
        }
        if commands.is_empty() {
            return false;
        }
        self.perform_lifecycle(&thread.host, commands, None, window, cx);
        true
    }

    fn thread_meta(&self, thread: &ThreadKey, cx: &ClientUi) -> Option<SessionMeta> {
        let store = self.store_of(&thread.host)?;
        store.read(cx).thread_meta(&thread.session_id).cloned()
    }

    pub(super) fn move_bounds(&self, thread: &ThreadKey, cx: &ClientUi) -> Option<(bool, bool)> {
        let meta = self.thread_meta(thread, cx)?;
        let section = thread_section(&meta);
        if section != ThreadSection::Pinned || self.in_project_view(cx) {
            return None;
        }
        let scope = self.list_scope(cx);
        let sections = self.scoped_sections(&thread.host, scope.as_ref(), cx);
        let rows: Vec<_> = sections
            .section(section)
            .iter()
            .filter(|(_, inside)| *inside)
            .collect();
        let index = rows
            .iter()
            .position(|(other, _)| other.id == thread.session_id)?;
        Some((index > 0, index + 1 < rows.len()))
    }

    pub(super) fn on_move(
        &mut self,
        action: &ThreadMove,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let thread = &action.0;
        let Some(meta) = self.thread_meta(thread, cx) else {
            return;
        };
        let section = thread_section(&meta);
        if section != ThreadSection::Pinned {
            return;
        }
        let scope = self.list_scope(cx);
        let sections = self.scoped_sections(&thread.host, scope.as_ref(), cx);
        let Some(index) = sections
            .section(section)
            .iter()
            .filter(|(_, inside)| *inside)
            .position(|(other, _)| other.id == meta.id)
        else {
            return;
        };
        let Some(index) = (if action.1 {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        }) else {
            return;
        };
        self.place_thread(thread, section, index, scope.as_ref(), window, cx);
    }

    pub(super) fn on_pin(
        &mut self,
        action: &ThreadPin,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let thread = &action.0;
        let Some(store) = self.store_of(&thread.host) else {
            return;
        };
        let first = store
            .read(cx)
            .flat_sessions()
            .into_iter()
            .filter(|meta| thread_section(meta) == ThreadSection::Pinned)
            .filter_map(|meta| meta.pin_order)
            .min();
        if crate::device::DevicePreferences::sidebar_layout(cx) == SidebarLayout::Flat {
            self.reveal_pinned = Some(thread.clone());
        }
        self.perform_lifecycle(
            &thread.host,
            vec![Command::PinSession {
                session_id: thread.session_id.clone(),
                order_key: order_key_between(None, first.as_deref()),
            }],
            None,
            window,
            cx,
        );
    }

    pub(super) fn on_unpin(
        &mut self,
        action: &ThreadUnpin,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.unpin_thread(&action.0, window, cx);
    }

    pub(super) fn unpin_thread(
        &mut self,
        thread: &ThreadKey,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(meta) = self.thread_meta(thread, cx) else {
            return;
        };
        let id = thread.session_id.as_str();
        self.perform_lifecycle(
            &thread.host,
            vec![Command::UnpinSession {
                session_id: id.to_owned(),
            }],
            Some((
                UndoKind::Unpin,
                vec![Command::PinSession {
                    session_id: id.to_owned(),
                    order_key: meta.pin_order,
                }],
            )),
            window,
            cx,
        );
    }

    pub(super) fn on_arrange(
        &mut self,
        action: &ThreadArrange,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.arrange_scope = (crate::device::DevicePreferences::sidebar_layout(cx)
            == SidebarLayout::Grouped)
            .then(|| self.thread_meta(&action.0, cx))
            .flatten()
            .and_then(|meta| meta.project_id)
            .map(|project_id| ProjectKey {
                host: action.0.host.clone(),
                project_id,
            });
        self.arrange_settled_expanded = false;
        self.window_state
            .update(cx, |state, cx| state.go(Destination::ArrangeThreads, cx));
    }

    pub(super) fn render_drag_boundary(
        &self,
        section: ThreadSection,
        empty: bool,
        scope: Option<ProjectKey>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let drag = self.drag.as_ref().filter(|drag| drag.scope == scope);
        let targeted = drag.map(|drag| drag.target(scope.as_ref()) == Some(section));
        let id = ss!("drag-boundary-{section:?}");
        let shown = crate::motion::shown(id.clone(), targeted.filter(|_| !empty), window, cx);
        let target = crate::motion::shown(
            ss!("drag-boundary-target-{section:?}"),
            targeted.filter(|_| empty).map(|_| ()),
            window,
            cx,
        );
        let lit = crate::motion::step(
            (id, "lit"),
            if targeted == Some(true) { 1. } else { 0. },
            window,
            cx,
        );
        let seam = shown.map(|shown| self.render_seam_label(section, lit, shown, cx));
        let Some(target) = target else {
            return seam.unwrap_or_else(crate::empty);
        };
        let color = crate::theme::mix(cx.theme().sidebar_foreground, cx.theme().primary, lit);
        let label = match section {
            ThreadSection::Pinned => tr!("sidebar.pinned"),
            _ => tr!("sidebar.active"),
        };
        let target_row = block().fill_width().pad_y(4.0).child(
            hstack()
                .height(EMPTY_TARGET_HEIGHT - 8.)
                .pad_x(8.0)
                .items_center()
                .round(crate::material::radius_chip(cx))
                .border(1.)
                .border_dashed()
                .border_color(cx.theme().primary)
                .text_caption(cx)
                .ink(color)
                .child(fade_text(label)),
        );
        block()
            .fill_width()
            .child(self.drop_zone(
                block().fill_width().child(target.fold(target_row)),
                DropZone::Start(section),
                scope,
                cx,
            ))
            .children(seam)
            .widget()
    }

    fn render_seam_label(
        &self,
        section: ThreadSection,
        lit: f32,
        shown: crate::motion::Shown<bool>,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let label = match section {
            ThreadSection::Pinned => tr!("sidebar.pinned"),
            _ => tr!("sidebar.active"),
        };
        let theme = cx.theme();
        let rule = crate::theme::mix(theme.border, theme.primary.opacity(0.5), lit);
        let text = crate::theme::mix(theme.muted_foreground, theme.primary, lit);
        block()
            .fill_width()
            .height(0.0)
            .child(
                block()
                    .pointer_events(fuju::PointerEvents::None)
                    .absolute()
                    .top(-BOUNDARY_LABEL_HEIGHT / 2.)
                    .left(0.0)
                    .right(0.0)
                    .child(
                        shown.fade(
                            hstack()
                                .fill_width()
                                .height(BOUNDARY_LABEL_HEIGHT)
                                .gap(4.0)
                                .items_center()
                                .child(block().fixed().width(8.0).height(1.).background(rule))
                                .child(crate::material::semantic_chip(label, theme.muted, text, cx))
                                .child(block().grow().height(1.).background(rule)),
                        ),
                    ),
            )
            .widget()
    }

    pub(crate) fn render_arrange(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        self.clear_finished_drag(cx);
        let scope = self.arrange_scope.clone();
        let lists = self.thread_lists(cx);
        let sections = merged(
            lists
                .iter()
                .filter_map(|lists| {
                    let project = host_scope(scope.as_ref(), &lists.host)?;
                    let host = self.arranged(
                        &lists.host,
                        scope.as_ref(),
                        project_threads(&lists.flat, project, &lists.hidden, &lists.settled, None),
                    );
                    Some(tagged_sections(&lists.host, host))
                })
                .collect(),
            &lists,
        );
        let tag = |rows: Vec<Listed>| -> Vec<ListedThread> {
            rows.into_iter().map(|row| self.listed(row)).collect()
        };
        let sections = ThreadSections {
            pinned: tag(sections.pinned),
            active: tag(sections.active),
            settled: tag(sections.settled),
        };
        let mut rows: Vec<ArrangeRow> = vec![
            ArrangeRow::Caption(ThreadSection::Pinned, sections.pinned.len()),
            ArrangeRow::PinnedEmpty(sections.pinned.is_empty()),
        ];
        rows.extend(
            sections
                .pinned
                .iter()
                .map(|row| ArrangeRow::Thread(Box::new(row.clone()))),
        );
        rows.push(ArrangeRow::Caption(
            ThreadSection::Active,
            sections.active.len(),
        ));
        rows.extend(
            sections
                .active
                .iter()
                .map(|row| ArrangeRow::Thread(Box::new(row.clone()))),
        );
        let open = self.arrange_settled_expanded;
        let settled_fold = crate::motion::step(
            ("arrange-settled", "fold"),
            if open { 1. } else { 0. },
            window,
            cx,
        );
        let mut folds = vec![1.; rows.len()];
        if !sections.settled.is_empty() {
            rows.push(ArrangeRow::Settled(sections.settled.len()));
            folds.push(1.);
            if open || settled_fold > 0. {
                let count = sections.settled.len();
                for (index, row) in sections.settled.iter().enumerate() {
                    let factor = fold_factor(settled_fold, index, count);
                    if factor >= 0. {
                        rows.push(ArrangeRow::Thread(Box::new(row.clone())));
                        folds.push(factor);
                    }
                }
            }
        }
        self.arrange_settled_fold = settled_fold;
        let keys: Vec<String> = rows.iter().map(ArrangeRow::key).collect();
        if keys != self.arrange_row_keys {
            replace_gliding_rows(
                &self.arrange_list_state,
                &self.arrange_flip,
                |index| self.arrange_row_keys.get(index).cloned(),
                keys.iter().cloned(),
                window,
            );
            self.arrange_row_keys = keys;
        }
        let projects: HashMap<ProjectKey, String> = self
            .hosts
            .iter()
            .flat_map(|host| {
                host.store.read(cx).projects().into_iter().map(|project| {
                    let key = ProjectKey {
                        host: host.key.clone(),
                        project_id: project.id,
                    };
                    (key, project.name)
                })
            })
            .collect();
        let rows = Rc::new(rows);
        let projects = Rc::new(projects);
        let (sticky, sticky_projects) = (rows.clone(), projects.clone());
        let flip = self.arrange_flip.clone();
        vstack()
            .fill()
            .child(
                block()
                    .dbg("arrange-title")
                    .fixed()
                    .pad_x(COMPACT_PAGE_INSET)
                    .pad_top(cx.theme().tokens.spacing.sm)
                    .text_token(&cx.theme().tokens.typography.xl)
                    .font_semibold()
                    .child(fade_text(tr!("sidebar.arrange_title"))),
            )
            .child(
                block()
                    .fixed()
                    .pad_x(COMPACT_PAGE_INSET)
                    .pad_y(cx.theme().tokens.spacing.sm)
                    .text_secondary(true, cx)
                    .child(tr!("sidebar.arrange_hint")),
            )
            .child(
                block()
                    .id("arrange-thread-list")
                    .grow_min_h()
                    .on_drop(
                        cx.handler(|this, _: &ThreadKey, window, cx| this.drop_thread(window, cx)),
                    )
                    .on_drag_move::<ThreadKey>(
                        cx.handler(|this, event: &DragMove, _, cx| {
                            this.drag_auto_scroll(event, cx)
                        }),
                    )
                    .child(crate::scroll::sticky_header(
                        "arrange-settled-sticky",
                        &self.arrange_list_state,
                        list(
                            self.arrange_list_state.clone(),
                            cx.processor(move |this, index: usize, window, cx| {
                                let factor = folds.get(index).copied().unwrap_or(1.);
                                let key = ss!("arrange-{}", rows[index].key());
                                let folded = this.fold_row(
                                    ss!("{key}-fold"),
                                    factor,
                                    window,
                                    cx,
                                    |this, window, cx| {
                                        this.render_arrange_row(&rows[index], &projects, window, cx)
                                    },
                                );
                                flip.row(index, key, folded)
                            }),
                        )
                        .fill(),
                        cx.processor(move |this, top: usize, window, cx| {
                            let section = shelf_section(&sticky, top, |row| {
                                matches!(row, ArrangeRow::Thread(_))
                            })?;
                            let row = &sticky[section.start];
                            (matches!(row, ArrangeRow::Settled(_)) && this.arrange_settled_expanded)
                                .then(|| StickyHeader {
                                    element: this.render_arrange_row(
                                        row,
                                        &sticky_projects,
                                        window,
                                        cx,
                                    ),
                                    section,
                                })
                        }),
                    )),
            )
            .widget()
    }

    fn render_arrange_row(
        &self,
        row: &ArrangeRow,
        projects: &HashMap<ProjectKey, String>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let scope = self.arrange_scope.clone();
        let target = self
            .drag
            .as_ref()
            .and_then(|drag| drag.target(scope.as_ref()));
        let mut caption_color = |section: ThreadSection| {
            crate::motion::step(
                (ss!("arrange-caption-{section:?}"), "color"),
                if target == Some(section) {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                },
                window,
                cx,
            )
        };
        match row {
            ArrangeRow::Caption(section, count) => {
                let label = match section {
                    ThreadSection::Pinned => tr!("sidebar.pinned_count", count = count),
                    _ => tr!("sidebar.active_count", count = count),
                };
                let color = caption_color(*section);
                let caption =
                    crate::material::list_caption(label.into_owned().into(), true, cx).ink(color);
                self.drop_zone(caption, DropZone::Start(*section), scope, cx)
                    .widget()
            }
            ArrangeRow::PinnedEmpty(empty) => {
                let Some(shown) =
                    crate::motion::shown_if("arrange-pinned-empty", *empty, window, cx)
                else {
                    return crate::empty();
                };
                let row = crate::material::empty_row(tr!("sidebar.arrange_pinned_empty"), cx);
                self.drop_zone(
                    block().fill_width().child(shown.fold(row)),
                    DropZone::Start(ThreadSection::Pinned),
                    scope,
                    cx,
                )
                .widget()
            }
            ArrangeRow::Settled(count) => {
                let expanded = self.arrange_settled_expanded;
                let color = caption_color(ThreadSection::Settled);
                let header = crate::material::accessible_clickable(
                    hstack(),
                    "arrange-settled",
                    Role::Button,
                    tr!("sidebar.settled"),
                    cx,
                )
                .aria_expanded(expanded)
                .dbg("arrange-settled")
                .fill_width()
                .height(bar_height(Bar::Section, true))
                .gap_sm(cx)
                .pad_x(COMPACT_PAGE_INSET)
                .items_center()
                .text_caption(cx)
                .ink(color)
                .pointer()
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.arrange_settled_expanded = !this.arrange_settled_expanded;
                    if !this.arrange_settled_expanded {
                        let header = this
                            .arrange_row_keys
                            .iter()
                            .position(|key| key == "settled");
                        keep_in_view(&this.arrange_list_state, header);
                    }
                    cx.changed();
                }))
                .child(collapse_chevron(self.arrange_settled_fold, cx).ink(color))
                .child(fade_text(tr!("sidebar.settled_count", count = count)));
                self.drop_zone(
                    block().fill_width().child(header),
                    DropZone::Settled,
                    scope,
                    cx,
                )
                .widget()
            }
            ArrangeRow::Thread(listed) => {
                let zone = DropZone::Row {
                    thread: listed.key(),
                    section: thread_section(&listed.meta),
                };
                let row = self.render_arrange_thread(listed, projects, cx);
                let element = block().fill_width().child(drag_ghost::slot(
                    thread_slot(&listed.name),
                    row,
                    window,
                    cx,
                ));
                self.drop_zone(element, zone, scope, cx).widget()
            }
        }
    }

    fn render_arrange_thread(
        &self,
        listed: &ListedThread,
        projects: &HashMap<ProjectKey, String>,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let Some(store) = self.store_of(&listed.host) else {
            return crate::empty();
        };
        let meta = &listed.meta;
        let name = listed.name.clone();
        let project = meta
            .project_id
            .as_ref()
            .and_then(|id| {
                projects.get(&ProjectKey {
                    host: listed.host.clone(),
                    project_id: id.clone(),
                })
            })
            .cloned();
        let host_name = self
            .sectioned()
            .then(|| store.read(cx).host_title().to_string());
        let project = match (project, host_name) {
            (Some(project), Some(host)) => Some(format!("{project} · {host}")),
            (project, host) => project.or(host),
        };
        let state = self.thread_row_state(
            store.read(cx),
            listed,
            &HashMap::new(),
            format!("arrange-thread-{name}"),
        );
        let handle = crate::material::accessible_clickable(
            block(),
            ss!("arrange-handle-{name}"),
            Role::Button,
            tr!("sidebar.arrange_handle", title = meta.title.clone()),
            cx,
        )
        .dbg(format!("arrange-handle-{name}"))
        .fixed()
        .size(ARRANGE_HANDLE_SIZE)
        .center()
        .cursor(fuju::Cursor::Grab)
        .on_press(PointerButton::Primary, |_, _, cx| cx.stop_propagation())
        .child(Icon::new(IconName::GripVertical).size(20.).muted_fg(cx));
        let handle = match self
            .dragged_thread(meta, &state, cx)
            .filter(|dragged| dragged.arranges)
        {
            Some(dragged) => Self::drag_source(handle, dragged, cx),
            None => handle,
        };
        crate::material::list_row(ss!("arrange-row-{name}"), meta.title.clone().into(), cx)
            .pad_right(cx.theme().tokens.spacing.xs)
            .child(
                vstack()
                    .grow_min()
                    .gap_xxs(cx)
                    .child(
                        block()
                            .text_body(true, cx)
                            .line_clamp(2)
                            .ink(if meta.is_settled() {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().foreground
                            })
                            .child(meta.title.clone()),
                    )
                    .when_some(project, |column, project| {
                        column.child(
                            block()
                                .text_secondary(true, cx)
                                .clip()
                                .child(fade_text(project)),
                        )
                    }),
            )
            .child(handle)
            .widget()
    }
}

enum ArrangeRow {
    Caption(ThreadSection, usize),
    PinnedEmpty(bool),
    Thread(Box<ListedThread>),
    Settled(usize),
}

impl ArrangeRow {
    fn key(&self) -> String {
        match self {
            Self::Caption(section, _) => format!("caption-{section:?}"),
            Self::PinnedEmpty(_) => "pinned-empty".into(),
            Self::Thread(row) => format!("thread-{}", row.name),
            Self::Settled(_) => "settled".into(),
        }
    }
}
