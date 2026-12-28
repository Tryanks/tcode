use super::*;

const HISTORY_ACTIVITY_HEIGHT: f32 = 24.;

impl TimelineView {
    pub(in crate::chat) fn render_timeline_list(
        &mut self,
        cwd: &Path,
        cx: &mut Context<Self>,
    ) -> gpui::List {
        let (last_user_id, last_assistant_id) = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| latest_message_ids(&timeline.entries),
                cx,
            )
            .unwrap_or_default();

        let highlighted_turn = self.highlighted_turn.and_then(|turn| {
            let first = self
                .workspace_store
                .read(cx)
                .absolute_turn_for(self.session_id.as_deref(), 0);
            turn.checked_sub(first)
        });
        let item_count = self.rows.len();
        let item_cwd = cwd.to_path_buf();
        let following = self.list_state.is_following_tail();
        let reservation = self.history_placeholder_height;
        let history_wanted = self.session_id.as_deref().is_some_and(|session_id| {
            history_screens_covered(&self.list_state, self.leading_space()).is_some_and(|screens| {
                self.workspace_store
                    .read(cx)
                    .wants_history_page(session_id, screens)
            })
        });
        let activity_top = {
            let top = self.list_state.logical_scroll_top();
            let height = self.list_state.viewport_bounds().size.height;
            let foot = reservation - px(HISTORY_ACTIVITY_HEIGHT);
            if top.item_ix == 0 {
                (top.offset_in_item - px(TIMELINE_EDGE_PADDING)
                    + (height - px(HISTORY_ACTIVITY_HEIGHT)) / 2.)
                    .clamp(px(0.), foot.max(px(0.)))
            } else {
                foot
            }
        };
        list(
            self.list_state.clone(),
            cx.processor(move |this, index: usize, window, cx| {
                let Some(row) = this.rows.get(index).cloned() else {
                    return crate::empty();
                };
                let own_range = match &row.part {
                    RowPart::WorkLogHeader { run } => run.clone(),
                    _ => row.entry_range.clone(),
                };
                let Some((turn, own, trailer)) = this.workspace_store.read(cx).with_timeline_for(
                    this.session_id.as_deref(),
                    |timeline| {
                        let entries = &timeline.entries;
                        let trailer = if row.last_in_turn {
                            let start = entries.partition_point(|entry| entry.turn < row.turn);
                            let len =
                                entries[start..].partition_point(|entry| entry.turn == row.turn);
                            entries[start..start + len].to_vec()
                        } else {
                            Vec::new()
                        };
                        (
                            timeline.turns[row.turn].clone(),
                            entries[own_range].to_vec(),
                            trailer,
                        )
                    },
                    cx,
                ) else {
                    return crate::empty();
                };
                let now = cx.background_executor().now();
                let (above, below) = this.rows_motion.leaving(row.identity, now);
                let gone = |left: Vec<crate::motion::list_rows::Left<'_, LeftRow>>| {
                    left.into_iter()
                        .map(|left| (left.key, left.value.clone(), left.progress))
                        .collect::<Vec<_>>()
                };
                let (above, below) = (gone(above), gone(below));
                if !above.is_empty() || !below.is_empty() {
                    window.request_animation_frame();
                }
                let rem = gpui::rems(0.25).to_pixels(window.rem_size());
                let mut fold = |(key, left): (u64, LeftRow),
                                progress: f32,
                                above: bool,
                                window: &mut Window,
                                cx: &mut Context<Self>| {
                    let motion = this.motion.clone();
                    this.motion = motion.scope(format!("leaving-{key}"));
                    let content = this
                        .render_row(
                            (
                                &left.row,
                                &left.turn,
                                &item_cwd,
                                &left.own,
                                &[],
                                1.,
                                (last_user_id.as_deref(), last_assistant_id.as_deref()),
                            ),
                            window,
                            cx,
                        )
                        .content;
                    this.motion = motion;
                    RowGlide::leaving(
                        ("timeline-row-leaving", key),
                        progress,
                        div()
                            .w_full()
                            .map(|fold| if above { fold.pb(rem) } else { fold.pt(rem) })
                            .child(content),
                    )
                    .owned(&this.motion)
                    .into_any_element()
                };
                let above: Vec<_> = above
                    .into_iter()
                    .map(|(key, left, progress)| fold((key, left), progress, true, window, cx))
                    .collect();
                this.row_folds = below
                    .into_iter()
                    .map(|(key, left, progress)| fold((key, left), progress, false, window, cx))
                    .collect();
                let moving = !cx.reduce_motion() && this.capture.is_none();
                let entering = moving
                    .then(|| this.rows_motion.entering(row.identity, now))
                    .flatten();
                let opening = entering
                    .filter(|(arrival, _)| arrival.arrival != Arrival::Appended)
                    .map_or(1., |(_, progress)| progress);
                let (trailer_glide, trailer_gap) = match entering {
                    Some((arrival, progress)) if arrival.note => (Glide::Enter(progress), 1.),
                    _ => (Glide::Rest, opening),
                };
                let rendered = this.render_row(
                    (
                        &row,
                        &turn,
                        &item_cwd,
                        &own,
                        &trailer,
                        trailer_gap,
                        (last_user_id.as_deref(), last_assistant_id.as_deref()),
                    ),
                    window,
                    cx,
                );
                let below = std::mem::take(&mut this.row_folds);
                let arrival = |row: &TimelineRow| {
                    moving
                        .then(|| this.rows_motion.entering(row.identity, now))
                        .flatten()
                };
                let revealing = (moving && following)
                    .then(|| own.last().and_then(|entry| this.md_states.get(&entry.id)))
                    .flatten()
                    .and_then(|md| md.state.read(cx).unrevealed(now));
                let below_arrival = this
                    .rows
                    .get(index + 1)
                    .and_then(arrival)
                    .filter(|(next, _)| next.arrival == Arrival::Appended)
                    .map(|(_, progress)| progress);
                if entering.is_some() || below_arrival.is_some() {
                    window.request_animation_frame();
                }
                let glide = match entering {
                    Some((_, progress)) => Glide::Enter(progress),
                    None if revealing.is_some()
                        || moving
                            && turn.running
                            && following
                            && (index + 1 == item_count || below_arrival.is_some()) =>
                    {
                        Glide::Tail {
                            content: row.content,
                        }
                    }
                    None => Glide::Rest,
                };
                let padding = below_arrival.unwrap_or(1.) * opening;
                let strip = this.layout.strip;
                let edge_below = |next: Option<&TimelineRow>| match next {
                    None => px(TIMELINE_EDGE_PADDING) + strip,
                    Some(next) if next.turn != row.turn => px(TURN_GAP),
                    Some(next)
                        if matches!(next.part, RowPart::WorkLogActivity | RowPart::WorkLogLive) =>
                    {
                        rem
                    }
                    Some(_) => px(SEGMENT_GAP),
                };
                let inserted = |row: &TimelineRow| {
                    arrival(row)
                        .filter(|(arrival, _)| arrival.arrival == Arrival::Inserted)
                        .map(|(_, progress)| progress)
                };
                let mut edge = edge_below(this.rows.get(index + 1));
                if let Some(progress) = this.rows.get(index + 1).and_then(inserted) {
                    let before = edge_below(
                        this.rows[index + 1..]
                            .iter()
                            .find(|row| inserted(row).is_none()),
                    );
                    edge = before + (edge - before) * progress;
                }
                if rendered.hollow {
                    edge = (edge - px(SEGMENT_GAP)).max(px(0.));
                }
                if let Some((_, until)) = revealing {
                    this.rows_motion.hold(row.identity, until);
                }
                let trailer = rendered.trailer.map(|trailer| {
                    RowGlide::new(
                        ("timeline-trailer-glide", row.identity),
                        trailer_glide,
                        trailer,
                    )
                    .owned(&this.motion)
                });
                let highlighted = highlighted_turn == Some(row.turn);
                let highlight = cx.theme().list_active;
                let highlight = this.motion.transition(
                    format!("timeline-highlight-{}", row.identity),
                    if highlighted {
                        highlight
                    } else {
                        highlight.opacity(0.)
                    },
                    window,
                    cx,
                );
                let history_activity = (index == 0)
                    .then(|| {
                        let loading = history_wanted
                            || this
                                .workspace_store
                                .read(cx)
                                .history_loading_for(this.session_id.as_deref());
                        this.motion
                            .shown("history-activity", loading.then_some(()), window, cx)
                    })
                    .flatten();
                let unreadable = (index == 0)
                    .then(|| this.compose_unreadable_banner(row.turn, cx))
                    .flatten();
                let painted = this.painted_rows.clone();
                let (left, right) = this.column_insets(cx);
                let overhang = this.layout.overhang;
                kids!(v_flex()
                    .id(("timeline-row", row.identity))
                    .debug_selector(move || format!("timeline-row-{index}"))
                    .on_prepaint(move |_, _, _| {
                        painted.set(Some(
                            painted.get().map_or((index, index + 1), |(start, end)| {
                                (start.min(index), end.max(index + 1))
                            }),
                        ));
                    })
                    .relative()
                    .w_full()
                    .items_center()
                    .pl(left)
                    .pr(right)
                    .when(highlight.a > 0., |item| {
                        item.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .right(overhang)
                                .rounded(crate::material::radius_card(cx))
                                .bg(highlight),
                        )
                    })
                    .when(highlighted, |item| {
                        item.capture_any_mouse_down(
                            cx.listener(|this, _, _, cx| this.dismiss_highlight(cx)),
                        )
                    })
                    .when(index == 0, |item| item.pt(px(TIMELINE_EDGE_PADDING)))
                    .pb(padding * edge), if index == 0 && reservation > px(0.) => div()
                                .w_full()
                                .h(reservation)
                                .flex_none()
                                .relative()
                                .children(history_activity.map(|shown| {
                                    shown.fade(
                                        div()
                                            .id("history-activity")
                                            .absolute()
                                            .top(activity_top)
                                            .w_full()
                                            .h(px(HISTORY_ACTIVITY_HEIGHT))
                                            .center()
                                            .child(
                                                crate::widgets::spinner::Spinner::new()
                                                    .xsmall()
                                                    .color(cx.theme().muted_foreground),
                                            ),
                                    )
                                })), kids!(div()
                            .full_min()
                            .max_w(px(CONTENT_MAX_WIDTH))
                            .flex()
                            .flex_col(), ..unreadable
                                    .map(|banner| div().w_full().pb(px(SEGMENT_GAP)).child(banner)), ..above, RowGlide::new(
                                    ("timeline-row-glide", row.identity),
                                    glide,
                                    rendered.content,
                                )
                                .withheld(revealing.map_or(px(0.), |(height, _)| height))
                                .owned(&this.motion), ..below, ..trailer))
                    .into_any_element()
            }),
        )
        .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
        .grow_min_h()
    }
}

impl TimelineView {
    pub(super) fn render_compact_draft_empty(
        &self,
        cwd: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.workspace_store.read(cx);
        let project = store
            .projects()
            .into_iter()
            .find(|project| project.root == cwd)
            .map(|project| project.name)
            .unwrap_or_else(|| {
                cwd.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let composer = store.composer_state_for(self.session_id.as_deref(), cx);
        let model = composer
            .active_model
            .as_ref()
            .map(|active| {
                let name = composer
                    .active_model_spec
                    .as_ref()
                    .map(|spec| spec.display_name.clone())
                    .or_else(|| active.model.clone())
                    .unwrap_or_default();
                let provider = crate::settings::provider_label(active.provider);
                if name.is_empty() {
                    provider.to_string()
                } else {
                    format!("{provider} · {name}")
                }
            })
            .unwrap_or_default();
        crate::material::empty_state(
            Icon::empty().path("icons/message-square.svg"),
            tr!("mobile.draft_empty_title", project = project),
            tr!("mobile.draft_empty_body", model = model),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn render_scroll_pill(
        &self,
        shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let compact = self.window_state.read(cx).compact;
        let back = compact && self.reading_origin.is_some();
        let shown = self.motion.shown_if(
            "scroll-to-end-pill",
            shown || (back && !self.at_end()),
            window,
            cx,
        )?;
        let end = Button::new("scroll-to-end")
            .motion(&self.motion)
            .dbg("scroll-to-end")
            .on_click(cx.listener(|this, _, _, cx| {
                this.reading_origin = None;
                this.located = None;
                this.list_scroll
                    .scroll_to(&this.list_state, crate::motion::ScrollTarget::End, cx);
                cx.notify();
            }));
        let corner = div().absolute().bottom(px(12.) + self.layout.strip);
        Some(if compact {
            let radius = px(crate::material::TOUCH_TARGET / 2.);
            let button = end
                .ghost()
                .with_size(px(crate::material::TOUCH_TARGET))
                .rounded(radius)
                .icon_aria_tip(IconName::ChevronDown, tr_s!("chat.scroll_end"));
            corner
                .right(self.column_insets(cx).1)
                .child(shown.fade(floating_backing(radius, cx).child(button)))
                .into_any_element()
        } else {
            let button = end
                .outline_sm()
                .icon(IconName::ChevronDown)
                .label(tr!("chat.scroll_end"));
            let backing = floating_backing(crate::material::radius_button(cx), cx);
            corner
                .left_0()
                .right(self.layout.shift)
                .flex()
                .justify_center()
                .child(shown.fade(backing.child(button)))
                .into_any_element()
        })
    }

    pub(super) fn render_directory_pill(
        &self,
        shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let compact = self.window_state.read(cx).compact;
        let back = self.reading_origin.is_some();
        let directory = self.has_directory(cx);
        let shown = self.motion.shown(
            "message-directory-pill",
            (compact && (back || (shown && directory))).then_some((directory, back)),
            window,
            cx,
        )?;
        let (directory, back) = shown.value;
        let radius = px(crate::material::TOUCH_TARGET / 2.);
        let pill = floating_backing(radius, cx)
            .flex()
            .items_center()
            .when(directory, |pill| {
                pill.child(
                    crate::material::toolbar_icon_button(
                        "open-message-directory",
                        IconName::ListOrdered,
                        tr_s!("chat.message_directory"),
                        true,
                    )
                    .rounded(radius)
                    .dbg("open-message-directory")
                    .on_click(cx.listener(|this, _, window, cx| this.open_directory(window, cx))),
                )
            })
            .when(back, |pill| {
                pill.child(
                    Button::new("return-to-reading")
                        .dbg("return-to-reading")
                        .ghost()
                        .touch(true)
                        .rounded(radius)
                        .icon(IconName::Undo2)
                        .label(tr!("chat.directory_origin"))
                        .on_click(cx.listener(|this, _, _, cx| this.return_to_reading(cx))),
                )
            });
        Some(
            div()
                .absolute()
                .bottom(px(12.) + self.layout.strip)
                .left(self.column_insets(cx).0)
                .child(shown.fade(pill))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tests::*;
    use crate::test_frames::draw_settled;
    use crate::window_state::WindowState;
    use gpui::{
        FocusHandle, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, size,
    };
    use tcode_core::session::TurnMeta;

    fn turns() -> Timeline {
        let mut timeline = synthetic_markdown_timeline(3);
        timeline.turns.push(TurnMeta::default());
        timeline.entries.extend([
            at_turn(entry("user-3", user_item("Where is it documented?")), 3),
            at_turn(command("command-0"), 3),
            at_turn(
                entry(
                    "assistant-3",
                    assistant("[Example](https://example.com) has the details."),
                ),
                3,
            ),
        ]);
        timeline
    }

    struct Panes {
        chat: Entity<ChatView>,
        other: FocusHandle,
    }

    impl Render for Panes {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            h_flex()
                .size_full()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.chat.read(cx).frame()),
                )
                .child(
                    div()
                        .id("other-pane")
                        .track_focus(&self.other)
                        .w(px(200.))
                        .h_full(),
                )
        }
    }

    fn open(cx: &mut TestAppContext) -> (TwoThreads, Entity<Panes>, &mut VisualTestContext) {
        open_on(turns(), cx)
    }

    fn open_on(
        timeline: Timeline,
        cx: &mut TestAppContext,
    ) -> (TwoThreads, Entity<Panes>, &mut VisualTestContext) {
        let threads = seed_two_threads(cx, timeline, single_assistant_timeline("other", "Other"));
        cx.update(|cx| cx.set_reduce_motion(true));
        let store = threads.store.clone();
        let window_state = cx.new(|_| WindowState::default());
        let (panes, cx) = cx.add_window_view(|window, cx| Panes {
            chat: cx.new(|cx| {
                ChatView::new(store, window_state, Some(threads.first.clone()), window, cx)
            }),
            other: cx.focus_handle(),
        });
        cx.simulate_resize(size(px(1_224.), px(900.)));
        cx.update(|window, _| window.activate_window());
        draw_settled(cx);
        let chat = panes.read_with(cx, |panes, _| panes.chat.clone());
        chat.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
        draw_settled(cx);
        (threads, panes, cx)
    }

    fn jump(threads: &TwoThreads, turn: usize, cx: &mut VisualTestContext) {
        let thread = threads.first.clone();
        threads.store.update(cx, |store, cx| {
            store.show_thread_at_turn(thread, turn, cx);
        });
        draw_settled(cx);
    }

    fn marked(panes: &Entity<Panes>, cx: &mut VisualTestContext) -> Option<usize> {
        panes.read_with(cx, |panes, cx| {
            panes.chat.read(cx).timeline.read(cx).highlighted_turn
        })
    }

    fn first_row_of(
        panes: &Entity<Panes>,
        turn: usize,
        cx: &mut VisualTestContext,
    ) -> gpui::Bounds<Pixels> {
        let index = panes.read_with(cx, |panes, cx| {
            rows_of_turn(&panes.chat.read(cx).timeline.read(cx).rows, turn).start
        });
        cx.debug_bounds(format!("timeline-row-{index}").leak())
            .expect("the turn's first row is on screen")
    }

    fn click(position: gpui::Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_click(position, Modifiers::default());
        draw_settled(cx);
    }

    #[gpui::test]
    fn a_press_inside_the_jumped_to_turn_lets_its_mark_go(cx: &mut TestAppContext) {
        let (threads, panes, cx) = open(cx);

        jump(&threads, 1, cx);
        assert_eq!(marked(&panes, cx), Some(1));
        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3), "the mark did not move");
        cx.executor().advance_clock(Duration::from_secs(60));
        draw_settled(cx);
        click(first_row_of(&panes, 1, cx).center(), cx);
        assert_eq!(
            marked(&panes, cx),
            Some(3),
            "time or a click on another turn let the mark go"
        );

        let link = cx
            .debug_bounds("markdown-block-0")
            .expect("the answer's link");
        click(point(link.left() + px(8.), link.center().y), cx);
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
        assert_eq!(
            marked(&panes, cx),
            None,
            "a click on the link kept the mark"
        );
        cx.executor().advance_clock(Duration::from_secs(1));
        draw_settled(cx);
        assert_eq!(marked(&panes, cx), None, "the mark came back");

        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3));
        let header = cx
            .debug_bounds("worklog-header-3-command-0")
            .expect("the turn's work log");
        click(header.center(), cx);
        assert!(
            cx.debug_bounds("activity-row-command-0").is_some(),
            "the work log did not open"
        );
        assert_eq!(
            marked(&panes, cx),
            None,
            "a click on the work log kept the mark"
        );

        jump(&threads, 3, cx);
        let (start, end) = (
            point(link.left() + px(80.), link.center().y),
            point(link.left() + px(160.), link.center().y),
        );
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        let selected = panes.read_with(cx, |panes, cx| {
            panes
                .chat
                .read(cx)
                .timeline
                .read(cx)
                .selection
                .read(cx)
                .selected_text(cx)
        });
        assert!(!selected.is_empty(), "the drag selected nothing");
        assert_eq!(marked(&panes, cx), None);
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn a_quote_in_a_sent_message_marks_the_passage_it_quotes(cx: &mut TestAppContext) {
        let reply = "Tea is made by steeping the leaves in hot water.";
        let passage = "steeping the leaves";
        let start = reply.find(passage).expect("the passage is in the reply");
        let source = tcode_core::quote::QuoteSource {
            entry_id: "assistant-0".into(),
            turn: 0,
            span: start..start + passage.len(),
        };
        let asked = format!(
            "{} for how long?",
            tcode_core::quote::link(passage, &source)
        );
        let mut timeline = Timeline::default();
        timeline.turns = vec![TurnMeta::default(); 2];
        timeline.entries.extend([
            entry("user-0", user_item("How is tea made?")),
            entry("assistant-0", assistant(reply)),
            at_turn(entry("user-1", user_item(&asked)), 1),
            at_turn(entry("assistant-1", assistant("A few minutes.")), 1),
        ]);
        let (threads, panes, cx) = open_on(timeline, cx);
        let marked_passage = |cx: &mut VisualTestContext| {
            panes.read_with(cx, |panes, cx| {
                let timeline = panes.chat.read(cx).timeline.read(cx);
                let reply = &timeline.md_states["assistant-0"].state;
                reply.read(cx).highlight_top().is_some()
            })
        };
        assert!(!marked_passage(cx));

        let chip = cx.debug_bounds("quote-chip").expect("the quote");
        click(chip.center(), cx);

        assert!(marked_passage(cx), "the quoted passage was not marked");
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn a_passage_selected_in_a_reply_is_offered_to_the_field_and_kept_from_the_bar_over_it(
        cx: &mut TestAppContext,
    ) {
        let (threads, panes, cx) = open(cx);
        let reply = cx.debug_bounds("markdown-block-0").expect("a reply");
        let (start, end) = (
            point(reply.left() + px(80.), reply.center().y),
            point(reply.left() + px(160.), reply.center().y),
        );
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("offered-quote").is_some(),
            "the passage being selected was not offered in the field"
        );
        assert!(
            cx.debug_bounds("edit-menu-quote").is_none(),
            "the bar came up before the selection was let go"
        );
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_settled(cx);

        let quote = cx
            .debug_bounds("edit-menu-quote")
            .expect("the bar over the selection");
        click(quote.center(), cx);
        let selected = panes.read_with(cx, |panes, cx| {
            let timeline = panes.chat.read(cx).timeline.read(cx);
            timeline.selection.read(cx).has_selection()
        });
        assert!(!selected, "quoting left the passage selected");
        assert!(
            cx.debug_bounds("composer-quote").is_some(),
            "the quote left the field with the selection"
        );
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn a_passage_selected_in_one_thread_is_not_offered_in_the_next(cx: &mut TestAppContext) {
        let (mut threads, panes, cx) = open(cx);
        let chat = panes.read_with(cx, |panes, _| panes.chat.clone());
        let reply = cx.debug_bounds("markdown-block-0").expect("a reply");
        let (start, end) = (
            point(reply.left() + px(80.), reply.center().y),
            point(reply.left() + px(160.), reply.center().y),
        );
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        assert!(cx.debug_bounds("offered-quote").is_some());

        let second = threads.second.clone();
        threads.bind(&chat, &second, cx);
        draw_settled(cx);

        assert!(cx.debug_bounds("chat-composer").is_some());
        assert!(
            cx.debug_bounds("offered-quote").is_none(),
            "the other thread's passage stayed in the field"
        );
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn the_jumped_to_turn_mark_goes_when_the_keyboard_is_used(cx: &mut TestAppContext) {
        let (mut threads, panes, cx) = open(cx);
        let chat = panes.read_with(cx, |panes, _| panes.chat.clone());

        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3));
        cx.simulate_keystrokes("a");
        draw_settled(cx);
        assert_eq!(
            marked(&panes, cx),
            None,
            "typing in the composer kept the mark"
        );
        jump(&threads, 3, cx);
        cx.simulate_keystrokes("backspace");
        draw_settled(cx);
        assert_eq!(
            marked(&panes, cx),
            None,
            "deleting in the composer kept the mark"
        );

        jump(&threads, 3, cx);
        let composer = cx.debug_bounds("chat-composer").expect("the composer");
        click(
            point(composer.left() + px(80.), composer.top() + px(24.)),
            cx,
        );
        assert_eq!(
            marked(&panes, cx),
            None,
            "a click on the composer kept the mark"
        );

        jump(&threads, 3, cx);
        let other = panes.read_with(cx, |panes, _| panes.other.clone());
        cx.update(|window, cx| window.focus(&other, cx));
        draw_settled(cx);
        assert_eq!(
            marked(&panes, cx),
            None,
            "focusing another pane kept the mark"
        );

        chat.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3));
        cx.deactivate_window();
        draw_settled(cx);
        assert_eq!(
            marked(&panes, cx),
            None,
            "moving to another window kept the mark"
        );

        cx.update(|window, _| window.activate_window());
        chat.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3));
        let first = threads.first.clone();
        threads.store.update(cx, |store, cx| {
            store.toggle_terminal_panel_for(first, cx);
            cx.notify();
        });
        draw_settled(cx);
        let drawer = chat.read_with(cx, |chat, _| chat.terminal_drawer());
        assert!(
            cx.update(|window, cx| {
                gpui::Focusable::focus_handle(drawer.read(cx), cx).contains_focused(window, cx)
            }),
            "the terminal did not take the keyboard"
        );
        assert_eq!(
            marked(&panes, cx),
            None,
            "the terminal taking the keyboard kept the mark"
        );

        chat.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
        jump(&threads, 3, cx);
        assert_eq!(marked(&panes, cx), Some(3));
        let second = threads.second.clone();
        threads.bind(&chat, &second, cx);
        draw_settled(cx);
        assert_eq!(marked(&panes, cx), None, "another thread kept the mark");
        threads.shutdown(cx);
    }

    #[gpui::test]
    fn the_mark_stays_on_its_turn_as_history_is_read_in_above(cx: &mut TestAppContext) {
        let mut thread = ScriptedThread::new(cx, qa_turns(20, 8), 4 * 16, false);
        let store = thread.store.clone();
        let (view, cx) = thread.open(cx);
        thread.settle_pages(cx);
        let first_held = |cx: &mut VisualTestContext| {
            store.read_with(cx, |store, _| store.absolute_turn_for(Some(THREAD), 0))
        };
        let turn = first_held(cx) + 1;

        store.update(cx, |store, cx| {
            store.show_thread_at_turn(THREAD.into(), turn, cx);
        });
        let marked = |cx: &mut VisualTestContext| {
            view.read_with(cx, |chat, _| chat.timeline())
                .read_with(cx, |chat, _| chat.highlighted_turn)
        };
        thread.settle_pages(cx);
        assert!(
            first_held(cx) + 1 < turn,
            "no page was read in above the turn"
        );
        assert!(marked(cx).is_some());

        draw_settled(cx);
        let bubble = cx
            .debug_bounds(format!("user-bubble-user-{turn}").leak())
            .expect("the turn jumped to stays on screen");
        cx.simulate_click(bubble.center(), Modifiers::default());
        draw_settled(cx);
        assert_eq!(
            marked(cx),
            None,
            "the turn jumped to was no longer the one marked"
        );
    }
}
