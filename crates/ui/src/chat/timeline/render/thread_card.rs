use crate::ui_prelude::*;
use agent::{ItemStatus, ProviderKind};
use gpui::Role;
use gpui_base::StyledExt as _;
use std::rc::Rc;
use tcode_core::mention::MentionRef;
use tcode_core::session::TimelineEntry;

use super::super::TimelineView;
use crate::chat::components::callback_card::{Fold, appended_footer};
use crate::chat::model::one_line;
use crate::chat::tools::{self, subagent::Started};
use crate::material::event_card;
use crate::store::SubThreadState;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::chat) enum Opens {
    Agent(String),
    Thread(String),
    Elsewhere { machine: String, thread: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::chat) enum Mark {
    Bot,
    Profile(ProviderKind, Option<String>),
    Provider(ProviderKind),
}

#[derive(Debug, PartialEq)]
pub(in crate::chat) struct Brief {
    pub(in crate::chat) text: String,
    pub(in crate::chat) footer: Option<&'static str>,
}

#[derive(Debug, PartialEq)]
pub(in crate::chat) struct ThreadCard {
    pub(in crate::chat) mark: Mark,
    pub(in crate::chat) title: String,
    pub(in crate::chat) provider: Option<String>,
    pub(in crate::chat) machine: Option<String>,
    pub(in crate::chat) state: SubThreadState,
    pub(in crate::chat) failure: Option<String>,
    pub(in crate::chat) brief: Option<Brief>,
    pub(in crate::chat) notes: Vec<String>,
    pub(in crate::chat) opens: Option<Opens>,
    copy: Vec<(String, String)>,
}

fn brief(start: &tools::threads::Start<'_>, provider: Option<ProviderKind>) -> Option<Brief> {
    let text = start.message.filter(|text| !text.trim().is_empty())?;
    let appended = start.subagent && provider.is_some_and(|provider| provider.caps().mcp_servers);
    Some(Brief {
        text: text.to_owned(),
        footer: appended.then_some(tcode_core::notice::CHILD_REPORT_FOOTER),
    })
}

fn attention(store: &crate::store::WorkspaceStore, id: &str) -> Option<crate::store::Attention> {
    if store.pending_approval_for(id) {
        Some(crate::store::Attention::Approval)
    } else if store.pending_user_input_for(id) {
        Some(crate::store::Attention::Answer)
    } else {
        None
    }
}

impl TimelineView {
    pub(in crate::chat) fn thread_card(
        &self,
        entry: &TimelineEntry,
        cx: &App,
    ) -> Option<ThreadCard> {
        let mut copy = Vec::new();
        Some(match tools::subagent::card(entry)? {
            Started::Native {
                agent_type,
                description,
                status,
                summary,
            } => {
                tools::copy(&mut copy, "tools.copy_task", description);
                if let Some(summary) = summary {
                    tools::copy(&mut copy, "tools.copy_summary", summary);
                }
                let title = Some(one_line(description))
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| agent_type.to_owned());
                ThreadCard {
                    mark: Mark::Bot,
                    provider: Some(agent_type.trim().to_owned())
                        .filter(|kind| !kind.is_empty() && *kind != title),
                    machine: None,
                    title,
                    state: SubThreadState::of_item(
                        status,
                        self.runs_in_background(entry, status, cx),
                        None,
                    ),
                    failure: summary
                        .filter(|_| status == ItemStatus::Failed)
                        .and_then(tools::window::first_line),
                    brief: None,
                    notes: Vec::new(),
                    opens: tools::subagent::child_thread(self, entry, cx).map(Opens::Agent),
                    copy,
                }
            }
            Started::Thread(start) if start.machine.is_some() => self.machine_card(start, cx)?,
            Started::Thread(start) => {
                let store = self.workspace_store.read(cx);
                let meta = start
                    .thread_id
                    .as_deref()
                    .and_then(|id| store.thread_meta(id));
                if meta.is_none()
                    && let Some(machine) = self.moved_away(start.thread_id.as_deref(), cx)
                {
                    return self.machine_card(
                        tools::threads::Start {
                            machine: Some(&machine),
                            ..start
                        },
                        cx,
                    );
                }
                let requested = start
                    .provider
                    .and_then(tcode_core::settings::provider_from_key);
                let mark = match (meta, requested) {
                    (Some(meta), _) => Mark::Profile(meta.provider, meta.profile_id.clone()),
                    (None, Some(provider)) => Mark::Provider(provider),
                    (None, None) => Mark::Bot,
                };
                let harness = match (meta, requested) {
                    (Some(meta), _) => Some(store.harness_name_of(meta)),
                    (None, provider) => provider.map(|provider| provider.display_name().into()),
                };
                let state = match &start.thread_id {
                    Some(id) if !start.running => SubThreadState::of(
                        store.agent_status(id).as_ref(),
                        meta,
                        attention(store, id),
                        false,
                        start.subagent,
                    ),
                    _ => SubThreadState::Starting,
                };
                let title = meta
                    .map(|meta| one_line(&meta.title))
                    .filter(|title| !title.is_empty())
                    .or(start.title.clone())
                    .or_else(|| start.message.map(one_line))
                    .unwrap_or_default();
                if let Some(message) = start.message {
                    tools::copy(&mut copy, "chat.copy_text", message);
                }
                tools::copy(
                    &mut copy,
                    "chat.copy_output",
                    start.output.unwrap_or_default(),
                );
                if let Some(id) = &start.thread_id {
                    let link = crate::address::absolute(
                        MentionRef::thread(id.clone()),
                        Some(&self.workspace_store),
                        cx,
                    );
                    tools::copy(&mut copy, "tools.copy_link", &link.url());
                }
                ThreadCard {
                    brief: brief(&start, meta.map(|meta| meta.provider).or(requested)),
                    mark,
                    title,
                    provider: harness,
                    machine: None,
                    state,
                    failure: None,
                    notes: Vec::new(),
                    opens: start.thread_id.clone().map(if start.subagent {
                        Opens::Agent
                    } else {
                        Opens::Thread
                    }),
                    copy,
                }
            }
        })
    }

    fn moved_away(&self, thread: Option<&str>, cx: &App) -> Option<String> {
        let (thread, lead) = (thread?, self.session_id.as_deref()?);
        self.workspace_store
            .read(cx)
            .thread_meta(lead)?
            .remote_children
            .iter()
            .find(|child| child.thread_id == thread)
            .map(|child| child.machine.clone())
    }

    fn machine_card(&self, start: tools::threads::Start<'_>, cx: &App) -> Option<ThreadCard> {
        let mut copy = Vec::new();
        let machine = crate::machines::machine(start.machine?, cx);
        let there = machine.store.as_ref().map(|store| store.read(cx));
        let meta = there.and_then(|store| store.thread_meta(start.thread_id.as_deref()?));
        let requested = start
            .provider
            .and_then(tcode_core::settings::provider_from_key);
        let mark = match (meta, requested) {
            (Some(meta), _) => Mark::Profile(meta.provider, meta.profile_id.clone()),
            (None, Some(provider)) => Mark::Provider(provider),
            (None, None) => Mark::Bot,
        };
        let harness = match (there.zip(meta), requested) {
            (Some((store, meta)), _) => Some(store.harness_name_of(meta)),
            (None, provider) => provider.map(|provider| provider.display_name().into()),
        };
        let title = meta
            .map(|meta| one_line(&meta.title))
            .filter(|title| !title.is_empty())
            .or(start.title.clone())
            .or_else(|| start.message.map(one_line))
            .unwrap_or_default();
        let record = start.thread_id.as_deref().and_then(|thread| {
            let lead = self.session_id.as_deref()?;
            self.workspace_store
                .read(cx)
                .thread_meta(lead)?
                .remote_children
                .iter()
                .find(|child| child.machine == machine.id && child.thread_id == thread)
                .cloned()
        });
        let (state, mut notes) = match (&start.thread_id, &record) {
            (Some(_), Some(child)) if !start.running => {
                let standing = crate::machines::standing(child, &machine, cx);
                let live = there.filter(|_| machine.connected);
                (
                    SubThreadState::of_remote(
                        child,
                        standing,
                        live.and_then(|store| store.agent_status(&child.thread_id))
                            .as_ref(),
                        live.and_then(|store| store.thread_meta(&child.thread_id)),
                        live.and_then(|store| attention(store, &child.thread_id)),
                    ),
                    crate::machines::notes(child, standing, &machine, cx),
                )
            }
            (Some(_), None) if !start.running => (
                SubThreadState::of(None, None, None, false, start.subagent),
                Vec::new(),
            ),
            _ => (SubThreadState::Starting, Vec::new()),
        };
        if machine.invisible {
            notes.push(crate::machines::invisible_note(&machine.name));
        }
        if let Some(message) = start.message {
            tools::copy(&mut copy, "chat.copy_text", message);
        }
        tools::copy(
            &mut copy,
            "chat.copy_output",
            start.output.unwrap_or_default(),
        );
        if let Some(link) = &start.link {
            tools::copy(&mut copy, "tools.copy_link", link);
        }
        Some(ThreadCard {
            mark,
            title,
            provider: harness,
            machine: Some(machine.name.clone()),
            state,
            failure: None,
            brief: brief(&start, meta.map(|meta| meta.provider).or(requested)),
            notes,
            opens: start
                .thread_id
                .clone()
                .filter(|_| !machine.invisible)
                .map(|thread| Opens::Elsewhere {
                    machine: machine.id.clone(),
                    thread,
                }),
            copy,
        })
    }

    pub(super) fn compose_thread_card(
        &mut self,
        turn: usize,
        entry: &TimelineEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(card) = self.thread_card(entry, cx) else {
            return crate::empty();
        };
        let id = entry.id.clone();
        let radius = px(event_card::RADIUS);
        let icon = match &card.mark {
            Mark::Bot => Icon::new(IconName::Bot),
            Mark::Profile(provider, profile) => crate::provider_card::profile_glyph(
                self.workspace_store.read(cx),
                *provider,
                profile.as_deref(),
            ),
            Mark::Provider(provider) => crate::provider_card::provider_glyph(*provider),
        };
        let native = matches!(
            &entry.content,
            tcode_core::session::EntryContent::Item(agent::ItemContent::Subagent { .. })
        );
        let action = match card.state {
            SubThreadState::Background if native => Some(self.background_link(&id, cx)),
            SubThreadState::Working if native && self.moves_to_background(cx) => {
                Some(self.move_to_background(&id))
            }
            _ => None,
        };
        let status = self.motion.cross_fade_part(
            format!("thread-card-status-{id}"),
            card.state,
            window,
            cx,
            |state, _, cx| state.chip(cx),
        );
        let label = format!("{}, {}", card.title, card.state.label());
        let theme = cx.theme();
        let header = kids!(
            event_card::comment_header(cx),
            event_card::avatar(icon, cx),
            kids!(
                h_flex().grow_min().gap_1p5().items_center(),
                div()
                    .min_w_0()
                    .flex_shrink_1()
                    .text_token(&theme.tokens.typography.sm)
                    .font_medium()
                    .child(fade_text(card.title)),
                ..card
                    .machine
                    .map(|machine| crate::material::chip(machine, cx).flex_none()),
                ..card.provider.map(|provider| {
                    div()
                        .min_w_0()
                        .flex_shrink_1()
                        .text_color(theme.muted_foreground)
                        .child(fade_text(provider))
                })
            ),
            div()
                .flex_none()
                .dbg(format!("thread-card-status-{id}"))
                .child(status),
            ..action
        );
        let failure = card.failure.map(|line| {
            event_card::under_header(event_card::Beat::Body).child(
                div()
                    .clip_min()
                    .text_token(&theme.tokens.typography.sm)
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.danger_foreground)
                    .dbg(format!("thread-card-failure-{id}"))
                    .child(fade_text(line)),
            )
        });
        let notes = (!card.notes.is_empty()).then(|| {
            event_card::under_header(event_card::Beat::Body).child(
                div()
                    .min_w_0()
                    .text_token(&theme.tokens.typography.sm)
                    .text_color(theme.muted_foreground)
                    .dbg(format!("thread-card-notes-{id}"))
                    .children(card.notes.iter().map(|note| div().child(note.clone()))),
            )
        });
        let layer = card.opens.is_some().then(|| {
            self.hover
                .layer(format!("thread-card-{id}"), theme.accent, radius)
        });
        let brief = card.brief.map(|brief| {
            event_card::under_header(event_card::Beat::Body)
                .child(self.thread_brief(turn, &id, brief, window, cx))
        });
        let surface = kids!(
            event_card::comment_card(cx).relative(),
            ..layer,
            header,
            ..failure,
            ..brief,
            ..notes
        );
        let origin = ss!("thread-card-{id}");
        let surface = match card.opens.clone() {
            Some(opens) => {
                let store = self.workspace_store.clone();
                let host = self.agent_host(cx);
                let origin = origin.clone();
                crate::material::accessible_clickable(
                    surface,
                    ss!("thread-card-{id}"),
                    Role::Button,
                    label,
                    cx,
                )
                .dbg(format!("thread-card-{id}"))
                .with_text_tooltip(tr!("tools.open_thread"))
                .rounded(radius)
                .cursor_pointer()
                .on_click(move |_, window, cx| match &opens {
                    Opens::Agent(child) => crate::agents_panel::open_agent(
                        &store,
                        child.clone(),
                        host.clone(),
                        Some(origin.clone()),
                        window,
                        cx,
                    ),
                    Opens::Thread(thread) => crate::address::open_thread(
                        &MentionRef::thread(thread.clone()),
                        Some(&store),
                        window,
                        cx,
                    ),
                    Opens::Elsewhere { machine, thread } => {
                        crate::machines::open_thread(machine, thread, None, window, cx);
                    }
                })
                .into_any_element()
            }
            None => surface.dbg(format!("thread-card-{id}")).into_any_element(),
        };
        let copy = card.copy;
        let surface = h_flex()
            .id(ss!("thread-card-menu-{id}"))
            .w_full()
            .child(surface)
            .context_menu(move |menu, _, _| {
                copy.iter()
                    .cloned()
                    .fold(menu, |menu, (label, text)| menu.menu(label, CopyText(text)))
            })
            .into_any_element();
        let surface = self.ringed_when_located(&id, radius, surface, window, cx);
        match card.opens {
            Some(Opens::Agent(_)) => self
                .side_origins
                .mark(origin, radius, surface)
                .into_any_element(),
            _ => surface,
        }
    }

    fn thread_brief(
        &self,
        turn: usize,
        id: &str,
        brief: Brief,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("thread-brief-{id}");
        let footer_key = format!("thread-brief-footer-{id}");
        let expanded = self.expanded.contains(&key);
        let footer_expanded = self.expanded.contains(&footer_key);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let label: SharedString = tr!("chat.brief").into();
        let timeline = cx.weak_entity();
        let toggle = move |key: String| -> event_card::Toggle {
            let timeline = timeline.clone();
            Rc::new(move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let _ = timeline.update(cx, |this, cx| this.toggle_expanded(turn, &key, cx));
            })
        };
        let preview = (!expanded).then(|| {
            div()
                .min_w_0()
                .flex_shrink_1()
                .text_body(false, cx)
                .text_color(theme.foreground)
                .child(fade_text(one_line(&brief.text)))
        });
        let on_toggle = toggle(key.clone());
        let row = kids!(
            crate::material::accessible_clickable(
                h_flex(),
                ss!("{key}-toggle"),
                Role::Button,
                label.clone(),
                cx,
            )
            .aria_expanded(expanded)
            .dbg(key.clone())
            .full_min()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .on_click(move |event, window, cx| on_toggle(event, window, cx)),
            div()
                .flex_none()
                .text_xs_tok(cx)
                .text_color(muted)
                .child(label),
            ..preview,
            crate::widgets::Chevron::owned_icon(
                &self.motion,
                ss!("{key}-chevron"),
                expanded,
                window,
                cx,
            )
            .flex_none()
            .size(px(13.))
            .text_color(muted)
        );
        let footer = brief.footer.map(|footer| Fold {
            key: footer_key.clone(),
            label: tr!("chat.brief_footer").into(),
            text: footer.into(),
            expanded: footer_expanded,
            on_toggle: toggle(footer_key),
        });
        let (text, motion) = (brief.text, self.motion.clone());
        let image_host = self.workspace_store.read(cx).image_host();
        let body = self
            .motion
            .fold_if(key.clone(), expanded, window, cx, move |window, cx| {
                let state = window.use_keyed_state(ss!("{key}-markdown"), cx, |_, cx| {
                    crate::markdown::MarkdownState::new(&text, cx)
                });
                state.update(cx, |state, cx| state.set_text(&text, cx));
                kids!(
                    v_flex()
                        .w_full()
                        .pt(event_card::Beat::Fold.space())
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    div()
                        .w_full()
                        .text_body(false, cx)
                        .text_color(cx.theme().foreground)
                        .child(
                            crate::markdown::MarkdownView::new(&state)
                                .selectable(true)
                                .compact_headings(true)
                                .image_host(image_host)
                        ),
                    ..footer.map(|footer| {
                        div()
                            .w_full()
                            .pt(event_card::Beat::Meta.space())
                            .child(appended_footer(footer, &motion, window, cx))
                    })
                )
            });
        kids!(v_flex().w_full(), row, ..body).into_any_element()
    }
}
