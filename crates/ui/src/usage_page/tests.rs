use super::*;
use crate::test_client::{ScriptedHost, push_query};
use crate::test_frames::draw_settled;
use gpui::{TestAppContext, VisualTestContext};
use tcode_core::usage::UsageTokens;
use tcode_protocol::{ClientPayload, ModelUsage, Query, QueryResponse, decode_client_line};

fn open<'a>(
    hosts: &[&ScriptedHost],
    cx: &'a mut TestAppContext,
) -> (Entity<UsagePage>, &'a mut VisualTestContext) {
    let stores: Vec<_> = hosts.iter().map(|host| host.store.clone()).collect();
    let (page, cx) = cx.add_window_view(|_, cx| {
        let window_state = cx.new(|_| WindowState::default());
        let mut page = UsagePage::new(window_state, cx);
        let current = stores[0].clone();
        page.set_hosts(stores, &current, cx);
        page
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_settled(cx);
    (page, cx)
}

fn asked(host: &ScriptedHost) -> Vec<(u64, Vec<u64>)> {
    std::iter::from_fn(|| host.outgoing.try_recv().ok())
        .map(|line| decode_client_line(&line).expect("client line"))
        .filter_map(|line| match line.payload {
            ClientPayload::Query(Query::UsageReport { boundaries_ms }) => {
                Some((line.id, boundaries_ms))
            }
            _ => None,
        })
        .collect()
}

fn totals(output: u64) -> UsageTotals {
    UsageTotals {
        tokens: UsageTokens {
            output: Some(output),
            ..Default::default()
        },
        sessions: 1,
        cost: None,
    }
}

fn report(boundaries: &[u64], used_bucket: usize, output: u64) -> UsageReport {
    let mut buckets = vec![UsageTotals::default(); boundaries.len() - 1];
    buckets[used_bucket] = totals(output);
    UsageReport {
        total: totals(output),
        models: vec![ModelUsage {
            provider: agent::ProviderKind::Codex,
            model_provider: None,
            model: Some("model".into()),
            usage: totals(output),
        }],
        buckets,
        ..Default::default()
    }
}

fn answer(host: &ScriptedHost, id: u64, report: UsageReport, cx: &mut VisualTestContext) {
    push_query(
        &host.incoming,
        id,
        Ok(QueryResponse::UsageReport(Box::new(report))),
    );
    draw_settled(cx);
}

#[gpui::test]
fn all_time_takes_the_finest_step_that_reaches_every_machines_first_record(
    cx: &mut TestAppContext,
) {
    let desk = ScriptedHost::local(cx);
    let laptop = ScriptedHost::remote_at(47, cx);
    let (page, cx) = open(&[&desk, &laptop], cx);
    page.update(cx, |page, cx| {
        page.choose_view(View::Tokens, cx);
        page.choose_period(Period::All, cx);
    });
    draw_settled(cx);
    let (id, days) = asked(&desk).pop().expect("the first machine is asked");
    answer(&desk, id, report(&days, 80, 5), cx);
    assert!(asked(&desk).is_empty(), "the days hold its first record");

    let (id, same) = asked(&laptop).pop().expect("the second machine is asked");
    assert_eq!(same, days);
    answer(&laptop, id, report(&days, 0, 7), cx);
    let (desk_id, weeks) = asked(&desk).pop().expect("both are asked again");
    let (laptop_id, same) = asked(&laptop).pop().expect("both are asked again");
    assert_eq!(same, weeks);
    assert!(weeks[1] < days[1], "the new step reaches further back");

    answer(&desk, desk_id, report(&weeks, 80, 5), cx);
    answer(&laptop, laptop_id, report(&weeks, 40, 7), cx);
    assert!(asked(&desk).is_empty() && asked(&laptop).is_empty());
}

#[gpui::test]
fn several_machines_are_summed_and_each_keeps_a_line(cx: &mut TestAppContext) {
    let desk = ScriptedHost::local(cx);
    let laptop = ScriptedHost::remote_at(47, cx);
    let boundaries = [0, 10, 20];
    let (desk_report, laptop_report) = (report(&boundaries, 0, 5), report(&boundaries, 1, 7));
    cx.update(|cx| {
        let (desk_name, laptop_name) = ("Desk".into(), "Laptop".into());
        let parts = [
            report::Part {
                store: &desk.store,
                name: &desk_name,
                report: &desk_report,
            },
            report::Part {
                store: &laptop.store,
                name: &laptop_name,
                report: &laptop_report,
            },
        ];
        let sheet = report::Sheet::new(&parts, &boundaries, false, cx);
        assert_eq!(sheet.total.tokens.total(), 12);
        assert_eq!(sheet.total.sessions, 2);
        let buckets: Vec<_> = sheet.buckets.iter().map(|b| b.tokens.total()).collect();
        assert_eq!(buckets, [5, 7]);
        let lines: Vec<_> = sheet
            .lines
            .iter()
            .map(|line| (line.name.as_ref(), line.usage.tokens.total()))
            .collect();
        assert_eq!(lines, [("Desk", 5), ("Laptop", 7)]);
        let models = sheet.models();
        assert_eq!(models.len(), 1, "one model on two machines is one row");
        assert_eq!(models[0].usage.tokens.total(), 12);
    });
}
