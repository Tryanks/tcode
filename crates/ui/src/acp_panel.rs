use crate::overlay::DialogActions;
use crate::scene::RowList;
use crate::scene::list;
use crate::session::{Focus, Subscription};
use crate::ui_prelude::*;
use crate::widgets::button::ButtonVariant;
use crate::widgets::input::{Input, InputState};
use crate::widgets::scrollbar::Scrollbar;
use std::rc::Rc;

use tcode_protocol::AcpMarketplaceItem;

use crate::material;
use crate::store::{TopicKind, WorkspaceStore, observe_store_topics};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelView {
    Home,
    CustomAcp,
}

pub struct AcpPanel {
    store: Model<WorkspaceStore>,
    view: PanelView,
    search: Model<InputState>,
    custom_name: Model<InputState>,
    custom_command: Model<InputState>,
    custom_args: Model<InputState>,
    custom_args_error: Option<String>,
    market_list: RowList,
    market_ids: Vec<String>,
    market_rows: crate::motion::list_rows::ListRows<(), AcpMarketplaceItem>,
    market_flip: crate::motion::ListFlip,
    focus_handle: Focus,
    _subscriptions: Vec<Subscription>,
}

impl AcpPanel {
    pub fn new(store: Model<WorkspaceStore>, window: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
        let input = |placeholder: &str, window: &mut Surface, cx: &mut ModelCx<Self>| {
            cx.model(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()))
        };
        let search = cx.model(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            observe_store_topics(&store, &[TopicKind::Providers], cx),
            cx.observe(&search, |_, _, cx| cx.changed()),
        ];
        Self {
            store,
            view: PanelView::Home,
            search,
            custom_name: input(&tr!("providers.acp.name_placeholder"), window, cx),
            custom_command: input("node", window, cx),
            custom_args: input("/path/to/agent.js --acp", window, cx),
            custom_args_error: None,
            market_list: RowList::new(0, 120.),
            market_rows: crate::motion::list_rows::ListRows::over(crate::motion::KEYSTROKE),
            market_flip: Default::default(),
            market_ids: Vec::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn prepare_to_open(&mut self, cx: &mut ModelCx<Self>) {
        self.view = PanelView::Home;
        self.store
            .update(cx, |store, _| store.refresh_acp_registry());
        cx.changed();
    }

    fn navigate(&mut self, view: PanelView, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.view != view {
            self.view = view;
            self.focus_handle.focus(window, cx);
            cx.changed();
        }
    }

    fn render_market_row(
        &self,
        agent: &AcpMarketplaceItem,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let id = agent.id.clone();
        let state = crate::motion::CrossFade::new(
            ss!("acp-install-state-{id}"),
            if agent.installed {
                0
            } else if !agent.supported {
                1
            } else {
                2
            },
            3,
            window,
            cx,
        );
        let mut layers = Vec::new();
        if state.shows(0) {
            layers.push((
                0,
                material::status_chip(
                    material::StatusTone::Success,
                    tr!("providers.acp.installed"),
                    cx,
                )
                .widget(),
            ));
        }
        if state.shows(1) {
            layers.push((
                1,
                material::semantic_chip(
                    tr!("providers.acp.unsupported"),
                    cx.theme().muted,
                    cx.theme().muted_foreground,
                    cx,
                )
                .widget(),
            ));
        }
        if state.shows(2) {
            layers.push((
                2,
                Button::new(ss!("acp-install-{}", agent.id))
                    .outline_xs()
                    .loading(agent.installing)
                    .label(tr!("providers.acp.install"))
                    .on_activate(cx.handler(clone_move!(id => move |this, _, _, cx| {
                        let id = id.clone();
                        this.store.update(cx, |store, _cx| {
                            store.install_acp_agent(id);
                        });
                    })))
                    .widget(),
            ));
        }
        kids!(material::group_row(cx)
            .id(ss!("acp-market-row-{id}"))
            .items_start()
            , crate::material::row_hover(0., cx), Icon::empty().path("icons/box.svg").muted_fg(cx), kids!(vstack()
                    .grow_min()
                    .gap(2.0), kids!(hstack()
                            .gap(8.0)
                            .items_center(), crate::typography::title(fade_text(agent.name.clone()), cx), if !agent.version.is_empty() => crate::typography::meta_mono(
                                    format!("v{}", agent.version),
                                    false,
                                    cx,
                                )), crate::typography::secondary(
                        agent.description.clone(),
                        false,
                        cx,
                    )), state.render(layers).fixed())
            .widget()
    }

    fn render_marketplace(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let market: Rc<Vec<AcpMarketplaceItem>> = Rc::new(
            self.store
                .read(cx)
                .acp_marketplace_items()
                .into_iter()
                .filter(|agent| {
                    query.is_empty()
                        || agent.name.to_lowercase().contains(&query)
                        || agent.id.to_lowercase().contains(&query)
                        || agent.description.to_lowercase().contains(&query)
                })
                .collect(),
        );
        let row_key = crate::hash_key::<str>;
        let keys: Rc<[u64]> = market.iter().map(|agent| row_key(&agent.id)).collect();
        if !market.iter().map(|agent| &agent.id).eq(&self.market_ids) {
            if !self.market_ids.is_empty() {
                let old_keys: Vec<u64> = self.market_ids.iter().map(|id| row_key(id)).collect();
                let everything = self.store.read(cx).acp_marketplace_items();
                let old_items: Vec<Option<AcpMarketplaceItem>> = self
                    .market_ids
                    .iter()
                    .map(|id| everything.iter().find(|agent| agent.id == *id).cloned())
                    .collect();
                self.market_flip.replace(
                    &self.market_list,
                    |index| old_keys.get(index).copied(),
                    &keys,
                    window,
                );
                self.market_rows.replace(
                    &old_keys,
                    &keys,
                    |_, _| Some(()),
                    |index| old_items.get(index).cloned().flatten(),
                    cx,
                );
            }
            self.market_ids = market.iter().map(|agent| agent.id.clone()).collect();
            self.market_list.reset(market.len());
        }
        self.market_rows
            .settle_list(&self.market_list, &keys, window, cx);
        let store = self.store.read(cx);
        let error = store.acp_registry_error();
        let notice = if !store.may_operate() {
            Some((tr_s!("providers.acp.owner_only"), false))
        } else if !store.acp_registry_loaded() {
            error.clone().map(|error| (error, true))
        } else if !market.is_empty() {
            None
        } else if store.acp_marketplace_items().is_empty() {
            Some((tr_s!("providers.acp.empty"), false))
        } else {
            Some((tr_s!("providers.acp.no_matches"), false))
        };
        let stale = error.filter(|_| notice.is_none());
        let state = crate::motion::CrossFade::new(
            "acp-market-state",
            if notice.is_some() {
                0
            } else if !store.acp_registry_loaded() {
                1
            } else {
                2
            },
            3,
            window,
            cx,
        )
        .fill();
        let notice =
            crate::motion::shown("acp-market-error", notice, window, cx).map(|notice| notice.value);
        let stale = crate::motion::shown("acp-market-stale", stale, window, cx);
        let mut layers = Vec::new();
        if let Some((notice, failed)) = notice.filter(|_| state.shows(0)) {
            layers.push((
                0,
                material::empty_row(notice, cx)
                    .when(failed, |row| row.ink(cx.theme().danger_foreground))
                    .widget(),
            ));
        }
        if state.shows(1) {
            layers.push((
                1,
                material::empty_row(tr_s!("providers.acp.loading"), cx).widget(),
            ));
        }
        if state.shows(2) {
            layers.push((
                2,
                crate::scroll::page_viewport(
                    "acp-market-bounce",
                    &self.market_list,
                    list(
                        self.market_list.clone(),
                        cx.processor(move |this, ix: usize, window, cx| {
                            let row = this.render_market_row(&market[ix], window, cx);
                            let key = keys[ix];
                            let around = this.market_rows.around(key, cx);
                            let mut left: Vec<(String, Widget)> = around
                                .above
                                .iter()
                                .chain(&around.below)
                                .map(|(_, agent, _)| {
                                    (agent.id.clone(), this.render_market_row(agent, window, cx))
                                })
                                .collect();
                            let row = around.draw(
                                "acp-market-row",
                                key,
                                crate::motion::list_rows::Glide::Rest,
                                row,
                                |agent, _| {
                                    left.iter()
                                        .position(|(id, _)| *id == agent.id)
                                        .map(|at| left.remove(at).1)
                                        .unwrap_or_else(|| crate::scene::block().widget())
                                },
                                window,
                            );
                            this.market_flip.row(ix, ("acp-market-row", key), row)
                        }),
                    )
                    .fill(),
                )
                .widget(),
            ));
        }
        let rows = state.render(layers).fill();
        kids!(
            vstack()
                .fill_width()
                .grow_min_h()
                .gap(12.0)
                .child(Input::new(&self.search).placeholder(tr!("providers.acp.search")))
                .when_some(stale, |panel, stale| {
                    panel.child(
                        stale.fade(
                            block()
                                .text_secondary(false, cx)
                                .ink(cx.theme().danger_foreground)
                                .child(stale.value.clone()),
                        ),
                    )
                }),
            kids!(
                vstack()
                    .fill_width()
                    .grow_min_h()
                    .round(material::radius_card(cx))
                    .background(cx.theme().muted),
                rows,
                Scrollbar::vertical(&self.market_list).id("acp-market-scrollbar")
            ),
            hstack().fill_width().child(
                Button::new_dbg("acp-custom-open")
                    .ghost_sm()
                    .icon(IconName::Plus)
                    .label(tr!("providers.acp.custom"))
                    .on_activate(cx.handler(|this, _, window, cx| {
                        this.navigate(PanelView::CustomAcp, window, cx);
                    })),
            )
        )
        .widget()
    }

    fn render_custom(&self, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let (name, command, args) = (
            self.custom_name.clone(),
            self.custom_command.clone(),
            self.custom_args.clone(),
        );
        kids!(
            vstack().fill_width().gap(12.0),
            Button::new("acp-custom-back")
                .ghost_xs()
                .icon(IconName::ArrowLeft)
                .label(tr!("settings.back"))
                .on_activate(cx.handler(|this, _, window, cx| {
                    this.navigate(PanelView::Home, window, cx);
                })),
            crate::typography::title(tr!("providers.acp.custom"), cx),
            crate::typography::secondary(tr!("providers.acp.custom_help"), false, cx,),
            Input::new(&self.custom_name),
            Input::new(&self.custom_command),
            Input::new(&self.custom_args)
        )
        .when_some(self.custom_args_error.clone(), |form, error| {
            form.child(
                block()
                    .text_secondary(false, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(tr!("providers.acp.args_unreadable", error = error)),
            )
        })
        .child(
            DialogActions::new()
                .fill_width()
                .child(
                    Button::new("acp-custom-cancel")
                        .ghost_xs()
                        .label(tr!("settings.cancel"))
                        .on_activate(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("acp-custom-add")
                        .with_variant(ButtonVariant::Primary)
                        .xsmall()
                        .label(tr!("providers.acp.add"))
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            let name = name.read(cx).value().to_string();
                            let command = command.read(cx).value().to_string();
                            if name.trim().is_empty() || command.trim().is_empty() {
                                return;
                            }
                            let args =
                                match tcode_core::settings::split_args(&args.read(cx).value()) {
                                    Ok(args) => args,
                                    Err(error) => {
                                        this.custom_args_error = Some(error);
                                        cx.changed();
                                        return;
                                    }
                                };
                            this.custom_args_error = None;
                            this.store.update(cx, |store, _cx| {
                                store.add_custom_acp_agent(name, command, args);
                            });
                            window.close_dialog(cx);
                        })),
                ),
        )
    }
}

impl Component for AcpPanel {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        const PAGES: [PanelView; 2] = [PanelView::Home, PanelView::CustomAcp];
        let current = PAGES.iter().position(|page| *page == self.view);
        let pages = crate::motion::CrossFade::new(
            "acp-panel-page",
            current.unwrap_or_default(),
            PAGES.len(),
            window,
            cx,
        )
        .fill();
        let mut layers = Vec::new();
        for (index, page) in PAGES.into_iter().enumerate() {
            if !pages.shows(index) {
                continue;
            }
            layers.push((
                index,
                match page {
                    PanelView::Home => vstack()
                        .full_min_h()
                        .child(self.render_marketplace(window, cx))
                        .widget(),
                    PanelView::CustomAcp => self.render_custom(cx).widget(),
                },
            ));
        }
        vstack()
            .full_min_h()
            .focus_target(&self.focus_handle)
            .child(pages.render(layers).fill())
    }
}
