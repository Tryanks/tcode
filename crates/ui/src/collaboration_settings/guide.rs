use super::*;

pub(super) struct GuideEditor {
    store: Model<WorkspaceStore>,
    model: ModelRef,
    pub(super) lead: Option<ModelRef>,
    text: Model<TextareaState>,
    written: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl GuideEditor {
    pub(super) fn new(
        store: Model<WorkspaceStore>,
        model: ModelRef,
        lead: Option<ModelRef>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let stored = store
            .read(cx)
            .settings_ref()
            .model_guide(&model)
            .map(|guide| guide.text.clone())
            .unwrap_or_default();
        let text = cx.model(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 16)
                .default_value(stored)
        });
        let subscriptions = vec![
            cx.subscribe(&text, |this: &mut Self, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    this.commit(value, cx);
                }
            }),
            cx.subscribe_in(
                &store,
                window,
                |this: &mut Self, _, change: &StoreChange, window, cx| {
                    if change.topic == TopicKind::Settings {
                        this.follow(window, cx);
                        cx.changed();
                    }
                },
            ),
        ];
        Self {
            store,
            model,
            lead,
            text,
            written: None,
            _subscriptions: subscriptions,
        }
    }

    fn stored(&self, cx: &ClientUi) -> Option<ModelGuide> {
        self.store
            .read(cx)
            .settings_ref()
            .model_guide(&self.model)
            .cloned()
    }

    fn commit(&mut self, value: String, cx: &mut ModelCx<Self>) {
        let stored = self.stored(cx);
        let held = stored
            .as_ref()
            .map(|guide| guide.text.clone())
            .unwrap_or_default();
        if self.written.as_ref().unwrap_or(&held) == &value {
            return;
        }
        self.written = Some(value.clone());
        let guide = ModelGuide {
            model: self.model.clone(),
            text: value,
            thread_id: stored.as_ref().and_then(|guide| guide.thread_id.clone()),
            researched_at: stored.as_ref().and_then(|guide| guide.researched_at),
        };
        self.store.update(cx, |store, _| {
            store.patch_settings(tcode_protocol::SettingsPatch::ModelGuide(guide))
        });
    }

    fn follow(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let held = self.stored(cx).map(|guide| guide.text).unwrap_or_default();
        let input = self.text.read(cx);
        if input.value() == held
            || crate::scene::Focusable::focus_handle(input, cx).is_focused(window)
        {
            return;
        }
        self.written = Some(held.clone());
        self.text
            .update(cx, |input, cx| input.set_value(held, window, cx));
    }
}

impl Component for GuideEditor {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let key = cx.owner_id().as_u64() as usize;
        let guide = self.stored(cx);
        let has = guide
            .as_ref()
            .is_some_and(|guide| !guide.text.trim().is_empty());
        let now_secs = self.store.read(cx).host_now_secs(cx);
        let thread_link = guide
            .as_ref()
            .and_then(|guide| guide.thread_id.clone())
            .map(|thread_id| {
                let store = self.store.clone();
                Button::new(("collaboration-guide-thread", key))
                    .ghost_xs()
                    .label(t!("guide.open_thread"))
                    .on_activate(move |_, window, cx| {
                        crate::shell::open_thread(&store, thread_id.clone(), window, cx);
                    })
            });
        let research_button = self.lead.clone().map(|lead| {
            let (store, model) = (self.store.clone(), self.model.clone());
            let on = model_name(self.store.read(cx), &lead);
            Button::new(("collaboration-guide-research", key))
                .dbg("collaboration-guide-research")
                .outline_xs()
                .icon(Icon::empty().path("icons/sparkles.svg"))
                .label(t_if!(has, "guide.research_again", "guide.research"))
                .tooltip(t!("guide.on_lead", model = on))
                .on_activate(move |_, window, cx| {
                    research(&store, model.clone(), lead.clone(), window, cx);
                })
        });
        kids!(
            vstack().fill_width().gap_sm(cx),
            Textarea::new(&self.text).placeholder(t!("guide.placeholder")),
            kids!(
                hstack()
                    .fill_width()
                    .flex_wrap()
                    .gap(8.0)
                    .items_center()
                    .text_secondary(compact, cx)
                    .fg(cx),
                guide_state(guide.as_ref(), now_secs, compact, cx)
            )
            .spacer()
            .children(thread_link)
            .children(research_button)
        )
    }
}
