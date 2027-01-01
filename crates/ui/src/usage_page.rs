crate::tr_scope!("usage.");

mod chart;
mod display;
mod glance;
mod limits;
mod prices;
mod report;
#[cfg(test)]
mod tests;

pub(crate) use glance::UsageGlance;

use crate::device::DevicePreferences;
use crate::scene::Interactive as _;
use crate::scene::Scroller;
use crate::session::{Subscription, Task};
use crate::settings_rows::{self, SelectRowOption};
use crate::store::{HostKey, TopicKind, WorkspaceStore, observe_store_topics};
use crate::ui_prelude::*;
use crate::widgets::tabs::{TabBar, TabItem};
use crate::window_state::{UsageRequest, WindowState};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeDelta, Timelike};
use std::collections::{BTreeMap, HashMap, HashSet};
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
    All,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Day,
    Week,
    Month,
}

const ALL_TIME_EDGES: u32 = 90;

impl Step {
    fn coarser(self) -> Option<Self> {
        match self {
            Self::Day => Some(Self::Week),
            Self::Week => Some(Self::Month),
            Self::Month => None,
        }
    }

    fn all_time(self, today: NaiveDate) -> Vec<u64> {
        let tomorrow = today.succ_opt().unwrap();
        let edge = |n: u32| match self {
            Self::Day => tomorrow - chrono::Days::new(u64::from(n)),
            Self::Week => tomorrow - chrono::Days::new(7 * u64::from(n)),
            Self::Month => {
                today.with_day(1).unwrap() + chrono::Months::new(1) - chrono::Months::new(n)
            }
        };
        std::iter::once(0)
            .chain((0..ALL_TIME_EDGES).rev().map(|n| day_start(edge(n))))
            .collect()
    }
}

fn day_start(date: NaiveDate) -> u64 {
    let midnight = date.and_time(chrono::NaiveTime::MIN);
    (0..1440)
        .find_map(|minute| {
            (midnight + TimeDelta::minutes(minute))
                .and_local_timezone(Local)
                .earliest()
        })
        .expect("a local calendar day")
        .timestamp_millis() as u64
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
    fn boundaries(self, step: Step, now: DateTime<Local>) -> Vec<u64> {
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
                    .map(|n| day_start(end - chrono::Days::new(u64::from(n))))
                    .collect()
            }
            Self::All => step.all_time(now.date_naive()),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Hours => ts!("hours"),
            Self::Days(count) => ts!("days", count = count),
            Self::All => ts!("all"),
        }
    }
}

#[derive(Default)]
struct History {
    scan: Option<UsageScan>,
    prices: BTreeMap<String, UsagePrice>,
    query: Option<Task<()>>,
    report: Option<Result<Box<UsageReport>, String>>,
}

pub(crate) struct UsagePage {
    window_state: Model<WindowState>,
    hosts: Vec<Model<WorkspaceStore>>,
    only: Option<HostKey>,
    _hosts: Vec<Subscription>,
    _device: Subscription,
    motion: crate::motion::owned::Owned,
    period: Period,
    step: Step,
    boundaries: Vec<u64>,
    view: View,
    group: Group,
    scroll: Scroller,
    histories: HashMap<HostKey, History>,
    limits_read: HashSet<HostKey>,
}

impl UsagePage {
    pub(crate) fn new(window_state: Model<WindowState>, cx: &mut ModelCx<Self>) -> Self {
        let last = DevicePreferences::usage_page(cx)
            .and_then(|last| serde_json::from_value::<LastShown>(last).ok())
            .unwrap_or(LastShown {
                view: View::Limits,
                period: Period::Days(7),
            });
        let device = DevicePreferences::entity(cx);
        Self {
            window_state,
            hosts: Vec::new(),
            only: None,
            _hosts: Vec::new(),
            _device: cx.observe(&device, |_, _, cx| cx.changed()),
            motion: Default::default(),
            period: last.period,
            step: Step::Day,
            boundaries: Vec::new(),
            view: last.view,
            group: Group::Models,
            scroll: Scroller::new(),
            histories: HashMap::new(),
            limits_read: HashSet::new(),
        }
    }

    pub(crate) fn set_hosts(
        &mut self,
        mut hosts: Vec<Model<WorkspaceStore>>,
        current: &Model<WorkspaceStore>,
        cx: &mut ModelCx<Self>,
    ) {
        hosts.sort_by_key(|store| store != current);
        if self.hosts == hosts {
            return;
        }
        self._hosts = hosts
            .iter()
            .map(|store| {
                observe_store_topics(
                    store,
                    &[
                        TopicKind::Providers,
                        TopicKind::Settings,
                        TopicKind::Index,
                        TopicKind::Scope,
                    ],
                    cx,
                )
            })
            .collect();
        self.hosts = hosts;
        if self.chosen(cx).is_none() {
            self.only = None;
        }
        cx.changed();
    }

    fn chosen(&self, cx: &ClientUi) -> Option<&Model<WorkspaceStore>> {
        let only = self.only.as_ref()?;
        self.hosts
            .iter()
            .find(|store| store.read(cx).host_key() == *only)
    }

    fn shown(&self, cx: &ClientUi) -> Vec<Model<WorkspaceStore>> {
        let hosts = match self.chosen(cx) {
            Some(only) => std::slice::from_ref(only),
            None => self.hosts.as_slice(),
        };
        hosts
            .iter()
            .filter(|store| {
                let host = store.read(cx);
                host.scope().is_full() && !crate::sidebar::host_down(host)
            })
            .cloned()
            .collect()
    }

    fn unreachable(&self, cx: &mut ClientUi) -> Vec<String> {
        if self.only.is_some() {
            return Vec::new();
        }
        self.hosts
            .iter()
            .filter_map(|store| {
                let host = store.read(cx);
                if !host.scope().is_full() || !crate::sidebar::host_down(host) {
                    return None;
                }
                let state = crate::remote::connection_label(host, cx);
                Some(format!(
                    "{} · {state}",
                    crate::machines::host_title(store, cx)
                ))
            })
            .collect()
    }

    pub(crate) fn show(&mut self, request: UsageRequest, cx: &mut ModelCx<Self>) {
        self.choose_host(Some(request.host), cx);
        if request.limits {
            self.view = View::Limits;
        }
        cx.changed();
    }

    fn choose_view(&mut self, view: View, cx: &mut ModelCx<Self>) {
        self.view = view;
        self.scroll.set_offset(Default::default());
        self.remember(cx);
        cx.changed();
    }

    fn choose_period(&mut self, period: Period, cx: &mut ModelCx<Self>) {
        if self.period == period {
            return;
        }
        self.period = period;
        self.step = Step::Day;
        self.divide(cx);
        self.scroll.set_offset(Default::default());
        self.remember(cx);
        cx.changed();
    }

    fn remember(&self, cx: &mut ModelCx<Self>) {
        let last = LastShown {
            view: self.view,
            period: self.period,
        };
        match serde_json::to_value(last) {
            Ok(last) => DevicePreferences::set_usage_page(last, cx),
            Err(error) => log::error!("could not remember the usage view: {error}"),
        }
    }

    fn choose_host(&mut self, host: Option<HostKey>, cx: &mut ModelCx<Self>) {
        if self.only == host {
            return;
        }
        self.only = host;
        if self.period == Period::All {
            self.step = Step::Day;
            self.divide(cx);
        }
        self.scroll.set_offset(Default::default());
        cx.changed();
    }

    fn divide(&mut self, cx: &ClientUi) {
        let boundaries = self
            .period
            .boundaries(self.step, crate::time::now_local(cx));
        if boundaries == self.boundaries {
            return;
        }
        self.boundaries = boundaries;
        for history in self.histories.values_mut() {
            history.report = None;
            history.query = None;
        }
    }

    fn sync(&mut self, refresh: bool, cx: &mut ModelCx<Self>) {
        for store in &self.hosts {
            let host = store.read(cx);
            if !host.has_full_scope() || crate::sidebar::host_down(host) {
                let key = host.host_key();
                self.histories.remove(&key);
                self.limits_read.remove(&key);
            }
        }
        let mut shown = self.shown(cx);
        shown.retain(|store| store.read(cx).has_full_scope());
        if self.view == View::Limits {
            for store in shown {
                let host = store.read(cx);
                if host.can_manage_host() && self.limits_read.insert(host.host_key()) {
                    store.update(cx, |store, _| store.refresh_provider_usage());
                }
            }
            return;
        }
        let now = crate::time::now_local(cx).timestamp_millis() as u64;
        let ended = self.boundaries.last().is_none_or(|end| now >= *end);
        if ended || refresh {
            self.divide(cx);
        }
        for store in shown {
            self.sync_history(&store, ended, refresh, cx);
        }
    }

    fn sync_history(
        &mut self,
        store: &Model<WorkspaceStore>,
        ended: bool,
        refresh: bool,
        cx: &mut ModelCx<Self>,
    ) {
        let host = store.read(cx);
        let key = host.host_key();
        if !host.host_takes(BuildVersion::takes_usage_reports) {
            self.histories.remove(&key);
            return;
        }
        let first = !self.histories.contains_key(&key);
        let history = self.histories.entry(key.clone()).or_default();
        let prices = &host.settings_ref().usage_prices_per_million_usd;
        let current = history.scan.as_ref() == host.usage_scan() && history.prices == *prices;
        if history.query.is_some() || (history.report.is_some() && !refresh && !ended && current) {
            return;
        }
        history.scan = host.usage_scan().cloned();
        history.prices.clone_from(prices);
        if (first || refresh) && host.can_manage_host() {
            store.update(cx, |store, _| store.scan_usage());
        }
        let boundaries = self.boundaries.clone();
        let query = store.update(cx, |store, cx| store.usage_report(boundaries, cx));
        history.query = Some(cx.spawn(async move |this, cx| {
            let report = query.await;
            let _ = this.update(cx, |this, cx| this.answered(&key, report, cx));
        }));
    }

    fn answered(
        &mut self,
        host: &HostKey,
        report: Result<Box<UsageReport>, String>,
        cx: &mut ModelCx<Self>,
    ) {
        let reaches_back = self.period == Period::All
            && report
                .as_ref()
                .is_ok_and(|report| report.buckets.first().is_some_and(report::used));
        if reaches_back && let Some(step) = self.step.coarser() {
            self.step = step;
            self.divide(cx);
        } else if let Some(history) = self.histories.get_mut(host) {
            history.report = Some(report);
            history.query = None;
        }
        cx.changed();
    }

    fn loading(&self, cx: &ClientUi) -> bool {
        self.shown(cx).iter().any(|store| {
            self.histories
                .get(&store.read(cx).host_key())
                .is_some_and(|history| history.query.is_some())
        })
    }

    fn host_choice(&self, cx: &mut ModelCx<Self>) -> Option<crate::widgets::Popover> {
        let compact = self.window_state.read(cx).compact;
        let hosts = self
            .hosts
            .iter()
            .filter(|store| {
                let host = store.read(cx);
                host.scope().is_full()
                    && (self.only == Some(host.host_key()) || !crate::sidebar::host_down(host))
            })
            .cloned()
            .collect::<Vec<_>>();
        if hosts.len() < 2 {
            return None;
        }
        let mut options = vec![SelectRowOption {
            id: "usage-host-all".into(),
            label: tr!("sidebar.scope_all_machines").into(),
            description: None,
            selected: self.only.is_none(),
            value: None,
        }];
        options.extend(hosts.iter().map(|store| {
            let host = store.read(cx).host_key();
            SelectRowOption {
                id: ss!("usage-host-{}", host.name()),
                label: crate::machines::host_title(store, cx),
                description: None,
                selected: self.only.as_ref() == Some(&host),
                value: Some(host),
            }
        }));
        let label = options
            .iter()
            .find(|option| option.selected)
            .map(|option| option.label.clone())
            .unwrap_or_default();
        let name = block().clip_min().child(fade_text(label));
        let chevron = muted_icon(IconName::ChevronDown, cx);
        let trigger = Button::new_dbg("usage-host").aria_label(t!("choose_host"));
        let trigger = if compact {
            trigger.text().xsmall().touch(true).child(kids!(
                hstack()
                    .gap(4.0)
                    .text_caption(cx)
                    .max_width(COMPACT_HOST_WIDTH),
                name,
                chevron
            ))
        } else {
            trigger.ghost_outline_compact().child(kids!(
                hstack().gap(4.0).max_width(WIDE_HOST_WIDTH),
                name,
                chevron
            ))
        };
        let page = cx.owner().downgrade();
        Some(settings_rows::select_menu(
            trigger,
            "usage-host-popover",
            "usage-host-menu",
            200.,
            t!("choose_host").into(),
            options,
            compact,
            move |host, _, cx| {
                let _ = page.update(cx, |page, cx| page.choose_host(host, cx));
            },
            cx,
        ))
    }

    pub(crate) fn nav_actions(&self, cx: &mut ModelCx<Self>) -> Vec<Widget> {
        let limits = self.view == View::Limits;
        let shown = self.shown(cx);
        let loading = if limits {
            shown.iter().any(|store| {
                let host = store.read(cx);
                account_profiles(host)
                    .iter()
                    .any(|profile| host.usage_checking(&profile.id))
            })
        } else {
            self.loading(cx)
        };
        let writable = shown.iter().any(|store| store.read(cx).can_manage_host());
        let refresh = crate::material::toolbar_icon_button(
            "usage-refresh",
            Icon::empty().path("icons/rotate-ccw.svg"),
            t!("refresh"),
            true,
        )
        .loading(loading)
        .disabled(limits && !writable)
        .on_activate(cx.handler(|this, _, _, cx| {
            if this.view == View::Limits {
                for store in this.shown(cx) {
                    if store.read(cx).can_manage_host() {
                        store.update(cx, |store, _| store.refresh_provider_usage());
                    }
                }
            } else {
                this.sync(true, cx);
            }
            cx.changed();
        }));
        self.host_choice(cx)
            .map(IntoWidget::widget)
            .into_iter()
            .chain([refresh.widget()])
            .collect()
    }

    fn view_choice(&self, choices: Choices, cx: &mut ModelCx<Self>) -> Widget {
        switch(
            "usage-view",
            self.view,
            [
                (View::Limits, ts!("limits")),
                (View::Tokens, ts!("tokens")),
                (View::Cost, ts!("cost")),
            ],
            choices,
            Self::choose_view,
            cx,
        )
    }

    fn period_choice(&self, choices: Choices, cx: &mut ModelCx<Self>) -> Option<Widget> {
        (self.view != View::Limits).then(|| {
            switch(
                "usage-period",
                self.period,
                [
                    Period::Hours,
                    Period::Days(7),
                    Period::Days(30),
                    Period::Days(90),
                    Period::All,
                ]
                .map(|p| (p, p.label())),
                choices,
                Self::choose_period,
                cx,
            )
        })
    }

    fn compact_controls(&self, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        kids!(
            vstack().fill_width().gap(8.0),
            self.view_choice(Choices::TouchSegments, cx),
            ..self.period_choice(Choices::TouchSegments, cx)
        )
    }

    fn controls(&self, narrow: bool, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        let choices = if narrow {
            Choices::Menu
        } else {
            Choices::Segments
        };
        kids!(
            hstack().fill_width().gap(8.0).items_center(),
            crate::material::bar_title(t!("title"), cx),
            ..self.host_choice(cx),
            self.view_choice(choices, cx),
            ..self.period_choice(choices, cx),
            if self.view != View::Limits => Button::new("usage-refresh")
                .ghost_sm()
                .icon(Icon::empty().path("icons/rotate-ccw.svg"))
                .tooltip(t!("refresh"))
                .loading(self.loading(cx))
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.sync(true, cx);
                    cx.changed();
                }))
        )
    }
}

const COMPACT_HOST_WIDTH: f32 = 104.;
const WIDE_HOST_WIDTH: f32 = 160.;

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
    select: fn(&mut UsagePage, T, &mut ModelCx<UsagePage>),
    cx: &mut ModelCx<UsagePage>,
) -> Widget {
    if form == Choices::Menu {
        let label = choices
            .iter()
            .find(|(v, _)| *v == current)
            .unwrap()
            .1
            .clone();
        let page = cx.owner().downgrade();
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
        .widget();
    }
    TabBar::new(id)
        .segmented()
        .compact(form == Choices::TouchSegments)
        .items(choices.into_iter().enumerate().map(|(i, (value, label))| {
            TabItem::new((id, i), label)
                .selected(value == current)
                .on_activate(cx.handler(move |this, _, _, cx| select(this, value, cx)))
        }))
        .widget()
}

impl Component for UsagePage {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        crate::time::redraw_each_minute("usage-clock", window, cx);
        self.sync(false, cx);
        let compact = self.window_state.read(cx).compact;
        let narrow = compact || window.viewport_size().width < 760.;
        let header = if compact {
            self.compact_controls(cx)
                .pad_x(crate::material::COMPACT_PAGE_INSET)
                .pad_y(8.0)
                .widget()
        } else {
            settings_rows::content_header(
                "usage-header",
                block().grow_min().child(self.controls(narrow, cx)),
                "usage-close",
                t!("close"),
                &self.window_state,
                cx,
            )
            .widget()
        };
        let body = if self.shown(cx).is_empty() {
            let host = self.chosen(cx).or(self.hosts.first());
            vstack().children(host.map(|store| {
                let host = store.read(cx);
                if host.scope().is_full() {
                    crate::remote::connection_label(host, cx)
                } else {
                    tr_s!("member.unavailable")
                }
            }))
        } else if self.view == View::Limits {
            self.limits(window, cx)
        } else {
            self.report(narrow, cx)
        };
        let body = body.when(self.view == View::Limits, |body| {
            body.child(
                self.display_settings(cx)
                    .pad_top(crate::material::section_gap(cx)),
            )
        });
        let scroll = crate::scroll::page_viewport(
            "usage-scroll-bounce",
            &self.scroll,
            block()
                .id("usage-scroll")
                .grow_min_h()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    body.fill_width()
                        .pad_x(if compact {
                            crate::material::COMPACT_PAGE_INSET
                        } else {
                            cx.theme().tokens.spacing.xl
                        })
                        .pad_y(16.0)
                        .text_body(compact, cx),
                ),
        );
        kids!(
            vstack()
                .fill_width()
                .when(!compact, |page| page.fill_height())
                .grow_min_h()
                .background(crate::material::content_surface(cx)),
            header,
            scroll
        )
    }
}
