use super::*;
use tcode_core::usage::UsageCost;
use tcode_protocol::UsageUnavailable;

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

struct Row<'a> {
    label: String,
    name: Option<&'a str>,
    usage: &'a UsageTotals,
}

impl UsagePage {
    pub(super) fn report(&self, narrow: bool, cx: &mut Context<Self>) -> gpui::Div {
        let store = self.store.read(cx);
        let scan = store.usage_scan();
        let scanning = scan.is_some_and(|s| s.completed_at.is_none());
        let mut body = v_flex().gap_3();
        if scanning {
            body = body.child(
                h_flex()
                    .gap_2()
                    .text_caption(cx)
                    .child(crate::widgets::spinner::Spinner::new().xsmall())
                    .child(t!("scanning")),
            );
        }
        let mut sources = v_flex().gap_1().text_secondary(narrow, cx);
        if let Some(scan) = scan {
            if let Some(at) = scan.completed_at {
                sources = sources.child(ts!(
                    "updated",
                    when = crate::time::humanize_ago(store.host_now_secs(cx).saturating_sub(at))
                ));
            }
            for source in &scan.sources {
                let UsageSourceStatus::Unavailable(reason) = source.status else {
                    continue;
                };
                let name = source.profile_id.as_deref().map_or_else(
                    || source.provider.display_name().to_string(),
                    |id| store.provider_profile_display_name(id),
                );
                let why = match reason {
                    UsageUnavailable::NoLogs => t!("no_logs"),
                    UsageUnavailable::AccountApiOnly => t!("api_only"),
                    UsageUnavailable::NoLogLocation => t!("no_location"),
                    UsageUnavailable::SharedDirectory => t!("shared"),
                    UsageUnavailable::Unreadable => t!("unreadable"),
                    UsageUnavailable::Storage => t!("storage"),
                };
                sources = sources.child(format!("{name} · {why}"));
            }
        }
        if self.period == Period::Days(90) {
            sources = sources.child(t!("retention"));
        }
        let report = match &self.history.report {
            None => return body.child(t!("loading")).child(sources),
            Some(Err(error)) => {
                return body
                    .child(t!("unavailable"))
                    .child(error.clone())
                    .child(sources);
            }
            Some(Ok(report)) => report,
        };
        if self.view == View::Cost {
            let Some(cost) = report.total.cost else {
                return body.child(t!("no_cost")).child(sources);
            };
            let mut note = ts!("estimate");
            if cost.unpriced_records > 0 {
                note.push_str(&format!(
                    " {}",
                    ts!(
                        "excluded",
                        part = unpriced(cost, report.total.tokens.total())
                    )
                ));
            }
            body = body.child(crate::typography::secondary(note, narrow, cx));
            if let Some(pricing) = report.pricing {
                let status = match pricing.fetched_at {
                    Some(at) => {
                        let when =
                            crate::time::humanize_ago(store.host_now_secs(cx).saturating_sub(at));
                        if pricing.failed {
                            ts!("stale", when = when)
                        } else {
                            ts!("fetched", when = when)
                        }
                    }
                    None if pricing.failed => ts!("failed"),
                    None => ts!("never"),
                };
                body = body.child(crate::typography::caption(status, cx));
            }
        }
        if report.accounts.is_empty() {
            return body
                .when(!scanning, |body| body.child(t!("no_data")))
                .child(sources);
        }
        let total = &report.total;
        let mut accounts = report.accounts.iter().collect::<Vec<_>>();
        accounts.sort_by(|a, b| {
            self.view
                .amount(&b.usage)
                .total_cmp(&self.view.amount(&a.usage))
        });
        let hero = kids!(
            v_flex().gap_1().flex_none(),
            div()
                .text_title(cx)
                .text_size(px(30.))
                .line_height(px(36.))
                .child(self.view.display(total)),
            div()
                .text_caption(cx)
                .child(ts!("sessions", count = total.sessions))
        );
        let ranking =
            v_flex()
                .gap_1()
                .children(accounts.iter().enumerate().map(|(rank, account)| {
                    kids!(
                        h_flex().gap_2().w_full(),
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(cx.theme().series(rank)),
                        div().grow_min().child(fade_text(
                            store.provider_profile_display_name(&account.profile_id)
                        )),
                        div()
                            .text_meta_mono(narrow, cx)
                            .child(self.view.display(&account.usage))
                    )
                }));
        let overview = if narrow {
            kids!(v_flex().gap_2(), hero, ranking)
        } else {
            kids!(
                h_flex().justify_between().gap_4(),
                hero,
                ranking.w(px(300.))
            )
        };
        let chart = self.trend(report, narrow, cx);
        let breakdown = self.breakdown(total, narrow, cx);
        let tabs = switch(
            "usage-group",
            self.group,
            [
                (Group::Models, ts!("models")),
                (Group::Projects, ts!("projects")),
                (Group::Time, ts!("time")),
            ],
            false,
            |this, group, cx| {
                this.group = group;
                cx.notify();
            },
            cx,
        );
        body.child(overview)
            .child(chart)
            .child(breakdown)
            .child(h_flex().pt_1().child(tabs))
            .child(self.details(report, narrow, cx))
            .child(sources)
    }

    fn breakdown(&self, total: &UsageTotals, narrow: bool, cx: &App) -> gpui::Div {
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
        let mut bar = h_flex().w_full().h(px(6.)).rounded_full().overflow_hidden();
        let mut labels = h_flex().w_full().flex_wrap().gap_y_2();
        let sum = self.view.amount(total);
        let width = gpui::relative(if narrow { 0.5 } else { 1. / parts.len() as f32 });
        for (i, (label, count, cost)) in parts.into_iter().enumerate() {
            let color = cx.theme().series(i);
            let (value, display) = if self.view == View::Cost {
                (cost.unwrap_or_default(), cost.map(dollars))
            } else {
                (count.unwrap_or_default() as f64, count.map(tokens))
            };
            if value > 0. && sum > 0. {
                bar = bar.child(
                    div()
                        .h_full()
                        .w(gpui::relative((value / sum) as f32))
                        .bg(color),
                );
            }
            labels = labels.child(kids!(
                v_flex().w(width).gap_1(),
                kids!(
                    h_flex().gap_1().text_caption(cx),
                    div().size(px(7.)).rounded_full().bg(color),
                    label
                ),
                div()
                    .text_meta_mono(narrow, cx)
                    .child(display.unwrap_or_else(|| ts!("missing")))
            ));
        }
        kids!(v_flex().gap_2(), labels, bar)
    }

    fn details(&self, report: &UsageReport, narrow: bool, cx: &App) -> gpui::Div {
        let store = self.store.read(cx);
        let mut rows: Vec<_> = match self.group {
            Group::Models => report
                .models
                .iter()
                .map(|m| {
                    let name = m.model.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    let provider = m
                        .model_provider
                        .as_deref()
                        .unwrap_or_else(|| m.provider.display_name());
                    Row {
                        label: format!("{} · {provider}", name.unwrap_or(&t!("unknown_model"))),
                        name,
                        usage: &m.usage,
                    }
                })
                .collect(),
            Group::Projects => report
                .projects
                .iter()
                .map(|p| Row {
                    label: p.project_id.as_deref().map_or_else(
                        || ts!("unassigned"),
                        |id| {
                            store
                                .project(id)
                                .map_or_else(|| id.to_owned(), |p| p.name.clone())
                        },
                    ),
                    name: None,
                    usage: &p.usage,
                })
                .collect(),
            Group::Time => self
                .history
                .boundaries
                .iter()
                .zip(&report.buckets)
                .rev()
                .map(|(&at, usage)| Row {
                    label: self.bucket_label(at, true),
                    name: None,
                    usage,
                })
                .collect(),
        };
        if self.group != Group::Time {
            rows.sort_by(|a, b| {
                self.view
                    .amount(b.usage)
                    .total_cmp(&self.view.amount(a.usage))
            });
        }
        let can_edit =
            self.view == View::Cost && store.can_manage_host() && store.settings_hydrated();
        let mut table = v_flex().w_full();
        for (index, row) in rows.into_iter().enumerate() {
            let usage = row.usage;
            let mut label = v_flex().grow_min().child(fade_text(row.label));
            if self.view == View::Cost
                && let Some(cost) = usage.cost
                && cost.unpriced_records > 0
            {
                label = label.child(crate::typography::caption(
                    unpriced(cost, usage.tokens.total()),
                    cx,
                ));
            }
            let edit = row.name.filter(|_| can_edit).map(|model| {
                let model = model.to_owned();
                let host = self.store.clone();
                let custom = self.history.prices.contains_key(&model);
                Button::new(("usage-price", index))
                    .outline_xs()
                    .label(t_if!(custom, "edit_price", "set_price"))
                    .on_click(move |_, window, cx| {
                        prices::open(host.clone(), model.clone(), window, cx)
                    })
            });
            let amount = div()
                .text_meta_mono(narrow, cx)
                .child(self.view.display(usage));
            let sessions = div()
                .text_caption(cx)
                .child(ts!("sessions", count = usage.sessions));
            let line = kids!(h_flex().w_full().gap_2().py_2(), label, ..edit,
                if !narrow => sessions.w(px(115.)).text_right(),
                amount.w(px(if narrow {78.} else {105.})).text_right());
            table = table.child(line.border_b_1().border_color(cx.theme().border));
        }
        table
    }
}
