crate::tr_scope!("usage.");

mod chart;
mod display;
mod glance;
mod limits;
mod prices;
mod report;

pub(crate) use glance::UsageGlance;

use crate::device::DevicePreferences;
use crate::settings_rows::{self, SelectRowOption};
use crate::store::{HostKey, TopicKind, WorkspaceStore, observe_store_topics};
use crate::ui_prelude::*;
use crate::widgets::tabs::{TabBar, TabItem};
use crate::window_state::{UsageRequest, WindowState};
use chrono::{DateTime, Local, TimeDelta, Timelike};
use gpui::{ScrollHandle, Subscription, Task};
use gpui_base::InteractiveElementExt as _;
use std::collections::BTreeMap;
use tcode_core::settings::UsagePrice;
use tcode_protocol::{BuildVersion, UsageReport, UsageScan, UsageSourceStatus, UsageTotals};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum View {
    Tokens,
    Cost,
    Limits,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Models,
    Projects,
    Time,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Period {
    Hours,
    Days(u32),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LastShown {
    view: View,
    period: Period,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choices {
    Menu,
    Segments,
    TouchSegments,
}

impl Period {
    fn boundaries(self, now: DateTime<Local>) -> Vec<u64> {
        match self {
            Self::Hours => {
                let end = now.timestamp() - i64::from(now.minute() * 60 + now.second()) + 3600;
                (0..=24)
                    .rev()
                    .map(|n| ((end - n * 3600) * 1000) as u64)
                    .collect()
            }
            Self::Days(days) => {
                let end = now.date_naive().succ_opt().unwrap();
                (0..=days)
                    .rev()
                    .map(|n| {
                        let date = end - chrono::Days::new(u64::from(n));
                        let midnight = date.and_time(chrono::NaiveTime::MIN);
                        (0..1440)
                            .find_map(|minute| {
                                (midnight + TimeDelta::minutes(minute))
                                    .and_local_timezone(Local)
                                    .earliest()
                            })
                            .expect("a local calendar day")
                            .timestamp_millis() as u64
                    })
                    .collect()
            }
        }
    }

    fn label(self) -> String {
        match self {
            Self::Hours => ts!("hours"),
            Self::Days(count) => ts!("days", count = count),
        }
    }
}

#[derive(Default)]
struct History {
    scan: Option<UsageScan>,
    prices: BTreeMap<String, UsagePrice>,
    boundaries: Vec<u64>,
    query: Option<Task<()>>,
    report: Option<Result<Box<UsageReport>, String>>,
}

pub(crate) struct UsagePage {
    window_state: Entity<WindowState>,
    hosts: Vec<Entity<WorkspaceStore>>,
    store: Entity<WorkspaceStore>,
    _subscription: Subscription,
    _device: Subscription,
    motion: crate::motion::owned::Owned,
    period: Period,
    view: View,
    group: Group,
    scroll: ScrollHandle,
    history: History,
    refreshed_limits: bool,
}

impl UsagePage {
    pub(crate) fn new(
        store: Entity<WorkspaceStore>,
        window_state: Entity<WindowState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let last = DevicePreferences::usage_page(cx)
            .and_then(|last| serde_json::from_value::<LastShown>(last).ok())
            .unwrap_or(LastShown {
                view: if window_state.read(cx).compact {
                    View::Limits
                } else {
                    View::Tokens
                },
                period: Period::Days(7),
            });
        let device = DevicePreferences::entity(cx);
        Self {
            window_state,
            hosts: Vec::new(),
            _device: cx.observe(&device, |_, _, cx| cx.notify()),
            motion: Default::default(),
            _subscription: observe_store_topics(
                &store,
                &[
                    TopicKind::Providers,
                    TopicKind::Settings,
                    TopicKind::Index,
                    TopicKind::Scope,
                ],
                cx,
            ),
            store,
            period: last.period,
            view: last.view,
            group: Group::Models,
            scroll: ScrollHandle::new(),
            history: History::default(),
            refreshed_limits: false,
        }
    }

    pub(crate) fn set_hosts(&mut self, hosts: Vec<Entity<WorkspaceStore>>, cx: &mut Context<Self>) {
        if !hosts.contains(&self.store)
            && let Some(first) = hosts.first()
        {
            self.switch_host(first.clone(), cx);
        }
        self.hosts = hosts;
    }

    pub(crate) fn show(&mut self, request: UsageRequest, cx: &mut Context<Self>) {
        if let Some(store) = self
            .hosts
            .iter()
            .find(|store| store.read(cx).host_key() == request.host)
        {
            self.switch_host(store.clone(), cx);
        }
        if request.limits {
            self.view = View::Limits;
        }
        cx.notify();
    }

    fn choose_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.scroll.set_offset(Default::default());
        self.remember(cx);
        cx.notify();
    }

    fn choose_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.period == period {
            return;
        }
        self.period = period;
        self.history.boundaries = period.boundaries(crate::time::now_local(cx));
        self.history.report = None;
        self.history.query = None;
        self.scroll.set_offset(Default::default());
        self.remember(cx);
        cx.notify();
    }

    fn remember(&self, cx: &mut Context<Self>) {
        let last = LastShown {
            view: self.view,
            period: self.period,
        };
        match serde_json::to_value(last) {
            Ok(last) => DevicePreferences::set_usage_page(last, cx),
            Err(error) => log::error!("could not remember the usage view: {error}"),
        }
    }

    fn switch_host(&mut self, store: Entity<WorkspaceStore>, cx: &mut Context<Self>) {
        if self.store == store {
            return;
        }
        let mut page = Self::new(store, self.window_state.clone(), cx);
        page.view = self.view;
        page.group = self.group;
        page.period = self.period;
        page.hosts = std::mem::take(&mut self.hosts);
        *self = page;
        cx.notify();
    }

    fn sync(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !store.has_full_scope() || crate::sidebar::host_down(store) {
            self.history = History::default();
            self.refreshed_limits = false;
            return;
        }
        if self.view == View::Limits && !self.refreshed_limits && store.can_manage_host() {
            self.refreshed_limits = true;
            self.store
                .update(cx, |store, _| store.refresh_provider_usage());
        }
        let store = self.store.read(cx);
        if !store.host_takes(BuildVersion::takes_usage_reports) {
            self.history = History::default();
            return;
        }
        let history = &mut self.history;
        let first = history.boundaries.is_empty();
        let now = crate::time::now_local(cx);
        let time_changed = history
            .boundaries
            .last()
            .is_none_or(|end| now.timestamp_millis() as u64 >= *end);
        let prices = &store.settings_ref().usage_prices_per_million_usd;
        if history.query.is_some() {
            return;
        }
        if history.report.is_some()
            && !refresh
            && !time_changed
            && history.scan.as_ref() == store.usage_scan()
            && history.prices == *prices
        {
            return;
        }
        history.scan = store.usage_scan().cloned();
        history.prices.clone_from(prices);
        if time_changed || refresh {
            let boundaries = self.period.boundaries(now);
            if boundaries != history.boundaries {
                history.report = None;
                history.boundaries = boundaries;
            }
        }
        if (first || refresh) && store.can_manage_host() {
            self.store.update(cx, |store, _| store.scan_usage());
        }
        let query = self.store.update(cx, |store, cx| {
            store.usage_report(history.boundaries.clone(), cx)
        });
        history.query = Some(cx.spawn(async move |this, cx| {
            let report = query.await;
            let _ = this.update(cx, |this, cx| {
                this.history.report = Some(report);
                this.history.query = None;
                cx.notify();
            });
        }));
    }

    fn host_choice(&self, cx: &mut Context<Self>) -> Option<crate::widgets::Popover> {
        let compact = self.window_state.read(cx).compact;
        let hosts = self
            .hosts
            .iter()
            .filter(|store| {
                let host = store.read(cx);
                host.scope().is_full()
                    && (*store == &self.store || !crate::sidebar::host_down(host))
            })
            .collect::<Vec<_>>();
        let page = cx.entity().downgrade();
        (hosts.len() > 1).then(|| {
            settings_rows::host_selector(
                hosts,
                &self.store,
                crate::machines::host_title(&self.store, cx),
                compact,
                move |host, _, cx| {
                    let _ = page.update(cx, |this, cx| {
                        if let Some(store) =
                            this.hosts.iter().find(|s| s.read(cx).host_key() == host)
                        {
                            this.switch_host(store.clone(), cx);
                        }
                    });
                },
                cx,
            )
        })
    }

    pub(crate) fn nav_actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = self.store.read(cx);
        let limits = self.view == View::Limits;
        let loading = if limits {
            account_profiles(store)
                .iter()
                .any(|profile| store.usage_checking(&profile.id))
        } else {
            self.history.query.is_some()
        };
        let refresh = crate::material::toolbar_icon_button(
            "usage-refresh",
            Icon::empty().path("icons/rotate-ccw.svg"),
            t!("refresh"),
            true,
        )
        .loading(loading)
        .disabled(limits && !store.can_manage_host())
        .on_click(cx.listener(|this, _, _, cx| {
            if this.view == View::Limits {
                this.store
                    .update(cx, |store, _| store.refresh_provider_usage());
            } else {
                this.sync(true, cx);
            }
            cx.notify();
        }));
        self.host_choice(cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain([refresh.into_any_element()])
            .collect()
    }

    fn view_choice(&self, choices: Choices, cx: &mut Context<Self>) -> AnyElement {
        let limits = (View::Limits, ts!("limits"));
        let tokens = (View::Tokens, ts!("tokens"));
        let cost = (View::Cost, ts!("cost"));
        let views = if choices == Choices::TouchSegments {
            [limits, tokens, cost]
        } else {
            [tokens, cost, limits]
        };
        switch(
            "usage-view",
            self.view,
            views,
            choices,
            Self::choose_view,
            cx,
        )
    }

    fn period_choice(&self, choices: Choices, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.view != View::Limits).then(|| {
            switch(
                "usage-period",
                self.period,
                [
                    Period::Hours,
                    Period::Days(7),
                    Period::Days(30),
                    Period::Days(90),
                ]
                .map(|p| (p, p.label())),
                choices,
                Self::choose_period,
                cx,
            )
        })
    }

    fn compact_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        kids!(
            v_flex().w_full().gap_2(),
            self.view_choice(Choices::TouchSegments, cx),
            ..self.period_choice(Choices::TouchSegments, cx)
        )
    }

    fn controls(&self, narrow: bool, cx: &mut Context<Self>) -> gpui::Div {
        let choices = if narrow {
            Choices::Menu
        } else {
            Choices::Segments
        };
        kids!(
            h_flex().w_full().gap_2().items_center(),
            crate::material::bar_title(t!("title"), cx),
            ..self.host_choice(cx),
            ..self.period_choice(choices, cx),
            self.view_choice(choices, cx),
            if self.view != View::Limits => Button::new("usage-refresh")
                .ghost_sm()
                .icon(Icon::empty().path("icons/rotate-ccw.svg"))
                .tooltip(t!("refresh"))
                .loading(self.history.query.is_some())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sync(true, cx);
                    cx.notify();
                }))
        )
    }
}

fn account_profiles(store: &WorkspaceStore) -> Vec<tcode_core::settings::ResolvedProfile> {
    store
        .enabled_profiles()
        .into_iter()
        .filter(|profile| profile.supports_account_usage())
        .collect()
}

fn switch<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    current: T,
    choices: [(T, String); N],
    form: Choices,
    select: fn(&mut UsagePage, T, &mut Context<UsagePage>),
    cx: &mut Context<UsagePage>,
) -> AnyElement {
    if form == Choices::Menu {
        let label = choices
            .iter()
            .find(|(v, _)| *v == current)
            .unwrap()
            .1
            .clone();
        let page = cx.entity().downgrade();
        let trigger = Button::new(id)
            .ghost_outline_compact()
            .label(label.clone())
            .child(muted_icon(IconName::ChevronDown, cx));
        return settings_rows::select_menu(
            trigger,
            ss!("{id}-popover"),
            ss!("{id}-menu"),
            132.,
            label.into(),
            choices
                .into_iter()
                .enumerate()
                .map(|(i, (value, label))| SelectRowOption {
                    value,
                    label: label.into(),
                    selected: current == value,
                    id: ss!("{id}-{i}"),
                    description: None,
                })
                .collect(),
            true,
            move |value, _, cx| {
                let _ = page.update(cx, |page, cx| select(page, value, cx));
            },
            cx,
        )
        .into_any_element();
    }
    TabBar::new(id)
        .segmented()
        .compact(form == Choices::TouchSegments)
        .items(choices.into_iter().enumerate().map(|(i, (value, label))| {
            TabItem::new((id, i), label)
                .selected(value == current)
                .on_click(cx.listener(move |this, _, _, cx| select(this, value, cx)))
        }))
        .into_any_element()
}

impl Render for UsagePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::time::redraw_each_minute("usage-clock", window, cx);
        self.sync(false, cx);
        let compact = self.window_state.read(cx).compact;
        let narrow = compact || window.viewport_size().width < px(760.);
        let header = if compact {
            self.compact_controls(cx)
                .px(px(crate::material::COMPACT_PAGE_INSET))
                .py_2()
                .into_any_element()
        } else {
            settings_rows::content_header(
                "usage-header",
                div().grow_min().child(self.controls(narrow, cx)),
                "usage-close",
                t!("close"),
                &self.window_state,
                cx,
            )
            .into_any_element()
        };
        let store = self.store.read(cx);
        let body = if !store.scope().is_full() {
            v_flex().child(tr!("member.unavailable"))
        } else if crate::sidebar::host_down(store) {
            v_flex().child(crate::remote::connection_label(store, cx))
        } else if self.view == View::Limits {
            self.limits(window, cx)
        } else if !store.host_takes(BuildVersion::takes_usage_reports) {
            v_flex().child(t!("upgrade"))
        } else {
            self.report(narrow, cx)
        };
        let body = body.when(self.view == View::Limits, |body| {
            body.child(
                self.display_settings(cx)
                    .pt(crate::material::section_gap(cx)),
            )
        });
        let scroll = crate::scroll::page_viewport(
            "usage-scroll-bounce",
            &self.scroll,
            div()
                .id("usage-scroll")
                .grow_min_h()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&self.scroll)
                .child(
                    body.w_full()
                        .px(if compact {
                            px(crate::material::COMPACT_PAGE_INSET)
                        } else {
                            cx.theme().tokens.spacing.xl
                        })
                        .py_4()
                        .text_body(compact, cx),
                ),
        );
        kids!(
            v_flex()
                .w_full()
                .when(!compact, |page| page.h_full())
                .grow_min_h()
                .bg(crate::material::content_surface(cx)),
            header,
            scroll
        )
    }
}
