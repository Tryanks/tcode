use super::*;
use tcode_core::usage::UsageCost;
use tcode_protocol::{ModelUsage, UsageUnavailable};

fn tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.)
    } else {
        crate::context_meter::format_tokens(Some(n))
    }
}

fn dollars(n: f64) -> String {
    if n > 0. && n < 0.01 {
        "<$0.01".into()
    } else {
        format!("${n:.2}")
    }
}

fn unpriced(cost: UsageCost, total: u64) -> String {
    let mut label = ts!("unpriced", count = cost.unpriced_records);
    if total > 0 {
        label.push_str(&format!(
            " · {:.1}%",
            100. * cost.unpriced_tokens as f64 / total as f64
        ));
    }
    label
}

impl View {
    pub(super) fn amount(self, row: &UsageTotals) -> f64 {
        if self == Self::Cost {
            row.cost.map_or(0., UsageCost::total_usd)
        } else {
            row.tokens.total() as f64
        }
    }

    pub(super) fn display(self, row: &UsageTotals) -> String {
        if self == Self::Cost {
            match row.cost {
                None => ts!("no_cost"),
                Some(c) if c.unpriced_records > 0 && c.total_usd() == 0. => ts!("unknown_cost"),
                Some(c) => dollars(c.total_usd()),
            }
        } else {
            tokens(row.tokens.total())
        }
    }
}

struct Row {
    label: String,
    model: Option<String>,
    usage: UsageTotals,
}

pub(super) struct Part<'a> {
    pub(super) store: &'a Model<WorkspaceStore>,
    pub(super) name: &'a SmolStr,
    pub(super) report: &'a UsageReport,
}

pub(super) struct Line<'a> {
    pub(super) name: SmolStr,
    pub(super) usage: &'a UsageTotals,
    pub(super) buckets: &'a [UsageTotals],
}

pub(super) struct Sheet<'a> {
    parts: &'a [Part<'a>],
    pub(super) boundaries: &'a [u64],
    pub(super) total: UsageTotals,
    pub(super) buckets: Vec<UsageTotals>,
    pub(super) lines: Vec<Line<'a>>,
}

const FEWEST_BUCKETS: usize = 7;

pub(super) fn used(bucket: &UsageTotals) -> bool {
    bucket.sessions > 0 || bucket.tokens.total() > 0
}

fn add(sum: &mut UsageTotals, part: &UsageTotals) {
    sum.tokens.accumulate(part.tokens);
    sum.sessions += part.sessions;
    if let Some(cost) = part.cost {
        sum.cost.get_or_insert_default().accumulate(cost);
    }
}

impl<'a> Sheet<'a> {
    pub(super) fn new(
        parts: &'a [Part<'a>],
        boundaries: &'a [u64],
        since_first_use: bool,
        cx: &ClientUi,
    ) -> Self {
        let mut total = UsageTotals::default();
        let mut buckets = vec![UsageTotals::default(); boundaries.len().saturating_sub(1)];
        for part in parts {
            add(&mut total, &part.report.total);
            for (sum, bucket) in buckets.iter_mut().zip(&part.report.buckets) {
                add(sum, bucket);
            }
        }
        let skip = if since_first_use {
            buckets
                .iter()
                .position(used)
                .unwrap_or_default()
                .min(buckets.len().saturating_sub(FEWEST_BUCKETS))
        } else {
            0
        };
        buckets.drain(..skip);
        let since = |buckets: &'a [UsageTotals]| buckets.get(skip..).unwrap_or_default();
        let lines = match parts {
            [part] => {
                let store = part.store.read(cx);
                part.report
                    .accounts
                    .iter()
                    .map(|account| Line {
                        name: store
                            .provider_profile_display_name(&account.profile_id)
                            .into(),
                        usage: &account.usage,
                        buckets: since(&account.buckets),
                    })
                    .collect()
            }
            parts => parts
                .iter()
                .map(|part| Line {
                    name: part.name.clone(),
                    usage: &part.report.total,
                    buckets: since(&part.report.buckets),
                })
                .collect(),
        };
        Self {
            parts,
            boundaries: &boundaries[skip..],
            total,
            buckets,
            lines,
        }
    }

    pub(super) fn models(&self) -> Vec<ModelUsage> {
        let mut models: Vec<ModelUsage> = Vec::new();
        for model in self.parts.iter().flat_map(|part| &part.report.models) {
            let same = models.iter_mut().find(|known| {
                known.provider == model.provider
                    && known.model_provider == model.model_provider
                    && known.model == model.model
            });
            match same {
                Some(known) => add(&mut known.usage, &model.usage),
                None => models.push(model.clone()),
            }
        }
        models
    }
}

impl UsagePage {
    pub(super) fn report(&self, narrow: bool, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        let hosts: Vec<_> = self
            .shown(cx)
            .into_iter()
            .map(|store| {
                let name = crate::machines::host_title(&store, cx);
                (store, name)
            })
            .collect();
        let several = hosts.len() > 1;
        let on = |name: &SmolStr, text: String| {
            if several {
                format!("{name} · {text}")
            } else {
                text
            }
        };
        let mut scanning = false;
        let mut loading = false;
        let mut failures = vstack().gap(4.0);
        let mut pricing = vstack().gap(4.0);
        let mut sources = vstack().gap(4.0).text_secondary(narrow, cx);
        let mut parts = Vec::new();
        for (store, name) in &hosts {
            let host = store.read(cx);
            if !host.host_takes(BuildVersion::takes_usage_reports) {
                failures = failures.child(on(name, ts!("upgrade")));
                continue;
            }
            if let Some(scan) = host.usage_scan() {
                if let Some(at) = scan.completed_at {
                    let when = crate::time::humanize_ago(host.host_now_secs(cx).saturating_sub(at));
                    sources = sources.child(on(name, ts!("updated", when = when)));
                } else {
                    scanning = true;
                }
                for source in &scan.sources {
                    let UsageSourceStatus::Unavailable(reason) = source.status else {
                        continue;
                    };
                    let account = source.profile_id.as_deref().map_or_else(
                        || source.provider.display_name().to_string(),
                        |id| host.provider_profile_display_name(id),
                    );
                    let why = match reason {
                        UsageUnavailable::NoLogs => t!("no_logs"),
                        UsageUnavailable::AccountApiOnly => t!("api_only"),
                        UsageUnavailable::NoLogLocation => t!("no_location"),
                        UsageUnavailable::SharedDirectory => t!("shared"),
                        UsageUnavailable::Unreadable => t!("unreadable"),
                        UsageUnavailable::Storage => t!("storage"),
                    };
                    sources = sources.child(on(name, format!("{account} · {why}")));
                }
            }
            let report = self
                .histories
                .get(&host.host_key())
                .and_then(|history| history.report.as_ref());
            let report = match report {
                None => {
                    loading = true;
                    continue;
                }
                Some(Err(error)) => {
                    failures = failures
                        .child(on(name, ts!("unavailable")))
                        .child(error.clone());
                    continue;
                }
                Some(Ok(report)) => report,
            };
            if report.total.cost.is_none() {
                pricing = pricing.child(on(name, ts!("no_cost")));
            } else if let Some(prices) = report.pricing {
                let status = match prices.fetched_at {
                    Some(at) => {
                        let when =
                            crate::time::humanize_ago(host.host_now_secs(cx).saturating_sub(at));
                        if prices.failed {
                            ts!("stale", when = when)
                        } else {
                            ts!("fetched", when = when)
                        }
                    }
                    None if prices.failed => ts!("failed"),
                    None => ts!("never"),
                };
                pricing = pricing.child(crate::typography::caption(on(name, status), cx));
            }
            parts.push(Part {
                store,
                name,
                report,
            });
        }
        if matches!(self.period, Period::Days(90) | Period::All) {
            sources = sources.child(t!("retention"));
        }
        let sources = sources.children(self.unreachable(cx));
        let progress = if scanning {
            Some(t!("scanning"))
        } else if loading {
            Some(t!("loading"))
        } else {
            None
        };
        let body = vstack()
            .gap(12.0)
            .children(progress.map(|progress| {
                hstack()
                    .gap(8.0)
                    .text_caption(cx)
                    .child(crate::widgets::spinner::Spinner::new().xsmall())
                    .child(progress)
            }))
            .child(failures);
        if parts.is_empty() {
            return body.child(sources);
        }
        let sheet = Sheet::new(&parts, &self.boundaries, self.period == Period::All, cx);
        let mut body = body;
        if self.view == View::Cost {
            let Some(cost) = sheet.total.cost else {
                return body.child(pricing).child(sources);
            };
            let mut note = ts!("estimate");
            if cost.unpriced_records > 0 {
                note.push_str(&format!(
                    " {}",
                    ts!(
                        "excluded",
                        part = unpriced(cost, sheet.total.tokens.total())
                    )
                ));
            }
            body = body
                .child(crate::typography::secondary(note, narrow, cx))
                .child(pricing);
        }
        if parts.iter().all(|part| part.report.accounts.is_empty()) {
            return body
                .when(!scanning && !loading, |body| body.child(t!("no_data")))
                .child(sources);
        }
        let chart = self.trend(&sheet, narrow, cx);
        let breakdown = self.breakdown(&sheet.total, narrow, cx);
        let tabs = switch(
            "usage-group",
            self.group,
            [
                (Group::Models, ts!("models")),
                (Group::Projects, ts!("projects")),
                (Group::Time, ts!("time")),
            ],
            Choices::Segments,
            |this, group, cx| {
                this.group = group;
                cx.changed();
            },
            cx,
        );
        body.child(chart)
            .child(breakdown)
            .child(hstack().pad_top(4.0).child(tabs))
            .child(self.details(&sheet, narrow, cx))
            .child(sources)
    }

    fn breakdown(&self, total: &UsageTotals, narrow: bool, cx: &ClientUi) -> crate::scene::Block {
        let t = total.tokens;
        let mut parts = vec![
            (
                ts!("input"),
                t.uncached_input,
                total.cost.map(|c| c.input_usd),
            ),
            (
                ts!("read"),
                t.cache_read,
                total.cost.map(|c| c.cache_read_usd),
            ),
            (
                ts!("write"),
                t.cache_write,
                total.cost.map(|c| c.cache_write_usd),
            ),
            (ts!("output"), t.output, total.cost.map(|c| c.output_usd)),
        ];
        if self.view == View::Cost
            && let Some(c) = total.cost
            && c.unsplit_usd > 0.
        {
            parts.push((ts!("unsplit"), None, Some(c.unsplit_usd)));
        }
        let mut bar = hstack().fill_width().height(6.).pill().clip();
        let mut labels = hstack().fill_width().flex_wrap().gap_y(8.0);
        let sum = self.view.amount(total);
        let width = crate::scene::fraction(if narrow { 0.5 } else { 1. / parts.len() as f32 });
        for (i, (label, count, cost)) in parts.into_iter().enumerate() {
            let color = cx.theme().series(i);
            let (value, display) = if self.view == View::Cost {
                (cost.unwrap_or_default(), cost.map(dollars))
            } else {
                (count.unwrap_or_default() as f64, count.map(tokens))
            };
            if value > 0. && sum > 0. {
                bar = bar.child(
                    block()
                        .fill_height()
                        .width(crate::scene::fraction((value / sum) as f32))
                        .background(color),
                );
            }
            labels = labels.child(kids!(
                vstack().width(width).gap(4.0),
                kids!(
                    hstack().gap(4.0).text_caption(cx),
                    block().size(7.).pill().background(color),
                    label
                ),
                block()
                    .text_meta_mono(narrow, cx)
                    .child(display.unwrap_or_else(|| ts!("missing")))
            ));
        }
        kids!(vstack().gap(8.0), labels, bar)
    }

    fn details(&self, sheet: &Sheet, narrow: bool, cx: &ClientUi) -> crate::scene::Block {
        let mut rows: Vec<Row> = match self.group {
            Group::Models => sheet
                .models()
                .into_iter()
                .map(|m| {
                    let model = m
                        .model
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned);
                    let provider = m
                        .model_provider
                        .as_deref()
                        .unwrap_or_else(|| m.provider.display_name());
                    let name = model.clone().unwrap_or_else(|| ts!("unknown_model"));
                    Row {
                        label: format!("{name} · {provider}"),
                        model,
                        usage: m.usage,
                    }
                })
                .collect(),
            Group::Projects => sheet
                .parts
                .iter()
                .flat_map(|part| part.report.projects.iter().map(move |p| (part, p)))
                .map(|(part, p)| {
                    let name = p.project_id.as_deref().map_or_else(
                        || ts!("unassigned"),
                        |id| {
                            part.store
                                .read(cx)
                                .project(id)
                                .map_or_else(|| id.to_owned(), |p| p.name.clone())
                        },
                    );
                    Row {
                        label: if sheet.parts.len() > 1 {
                            format!("{name} · {}", part.name)
                        } else {
                            name
                        },
                        model: None,
                        usage: p.usage.clone(),
                    }
                })
                .collect(),
            Group::Time => sheet
                .boundaries
                .iter()
                .zip(&sheet.buckets)
                .rev()
                .map(|(&at, usage)| Row {
                    label: self.bucket_label(at, true),
                    model: None,
                    usage: usage.clone(),
                })
                .collect(),
        };
        if self.group != Group::Time {
            rows.sort_by(|a, b| {
                self.view
                    .amount(&b.usage)
                    .total_cmp(&self.view.amount(&a.usage))
            });
        }
        let priced_on = match sheet.parts {
            [part] if self.view == View::Cost => Some(part.store).filter(|store| {
                let host = store.read(cx);
                host.can_manage_host() && host.settings_hydrated()
            }),
            _ => None,
        };
        let mut table = vstack().fill_width();
        for (index, row) in rows.into_iter().enumerate() {
            let usage = &row.usage;
            let mut label = vstack().grow_min().child(fade_text(row.label));
            if self.view == View::Cost
                && let Some(cost) = usage.cost
                && cost.unpriced_records > 0
            {
                label = label.child(crate::typography::caption(
                    unpriced(cost, usage.tokens.total()),
                    cx,
                ));
            }
            let edit = row.model.zip(priced_on).map(|(model, host)| {
                let host = host.clone();
                let custom = host
                    .read(cx)
                    .settings_ref()
                    .usage_prices_per_million_usd
                    .contains_key(&model);
                Button::new(("usage-price", index))
                    .outline_xs()
                    .label(t_if!(custom, "edit_price", "set_price"))
                    .on_activate(move |_, window, cx| {
                        prices::open(host.clone(), model.clone(), window, cx)
                    })
            });
            let amount = block()
                .text_meta_mono(narrow, cx)
                .child(self.view.display(usage));
            let sessions = block()
                .text_caption(cx)
                .child(ts!("sessions", count = usage.sessions));
            let line = kids!(hstack().fill_width().gap(8.0).pad_y(8.0), label, ..edit,
                if !narrow => sessions.width(115.).text_right(),
                amount.width(if narrow {78.} else {105.}).text_right());
            table = table.child(line.border_bottom(1.).border_color(cx.theme().border));
        }
        table
    }
}
