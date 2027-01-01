use super::*;
use crate::settings_page::SettingsPage;
use crate::test_client::{ScriptedHost, add_root_view};
use crate::test_frames::{Driver, TestPage};
use crate::test_frames::{click, draw_settled, resize};
use agent::{ModelSpec, OptionDescriptor, OptionRole, ProviderKind, SelectOption};
use tcode_protocol::{
    Command, ProvidersStatus, Query, QueryResponse, ServerEvent, SettingsPatch, Topic,
};

fn host_with_models(cx: &mut TestPage) -> ScriptedHost {
    let host = ScriptedHost::local(cx);
    let model = |id: &str| ModelSpec {
        id: id.into(),
        display_name: id.into(),
        is_default: false,
        options: vec![OptionDescriptor::Select {
            id: "effort".into(),
            label: "Effort".into(),
            options: ["low", "high"]
                .map(|level| SelectOption::new(level, level))
                .to_vec(),
            default_value: Some("low".into()),
            role: OptionRole::Effort,
            apply: Default::default(),
            recommended: None,
            permissive: None,
            minimum: None,
        }],
        hears: false,
    };
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(ProvidersStatus {
            model_catalogs: [(
                ProviderKind::ClaudeCode,
                vec![model("strong"), model("fast")],
            )]
            .into(),
            ..Default::default()
        })),
    );
    host
}

fn open_settings<'a>(
    host: &ScriptedHost,
    templates: &Templates,
    cx: &'a mut TestPage,
) -> &'a mut Driver {
    cx.flush();
    let store = host.store.clone();
    let window_state = cx.model(|_| WindowState::default());
    let (page, cx) = add_root_view(cx, move |window, cx| {
        cx.model(|cx| SettingsPage::new(store, window_state, window, cx))
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    resize(cx, 1200., 1200.);
    page.update(cx, |page, cx| page.open_section("collaboration", cx));
    draw_settled(cx);
    for (id, query) in host.queries() {
        if matches!(query, Query::CollaborationTemplates) {
            host.reply_query(
                id,
                Ok(QueryResponse::CollaborationTemplates(templates.clone())),
            );
        }
    }
    draw_settled(cx);
    cx
}

fn saved_collaborations(host: &ScriptedHost) -> Vec<Collaboration> {
    host.commands()
        .into_iter()
        .filter_map(|(_, command)| match command {
            Command::PatchSettings {
                patch: SettingsPatch::SaveCollaboration(saved),
            } => Some(saved),
            _ => None,
        })
        .collect()
}

fn scheme(value: serde_json::Value) -> Collaboration {
    serde_json::from_value(value).unwrap()
}

fn seed_team(host: &ScriptedHost) {
    host.seed_settings(tcode_core::settings::Settings {
        collaborations: vec![scheme(serde_json::json!({
            "id": "scheme", "name": "Scheme",
            "lead": {"provider": "claude_code", "model": "strong"},
            "lead_mandate": "Decide.",
            "members": [{"id": "m1", "provider": "claude_code", "model": "strong"}],
        }))],
        ..Default::default()
    });
}

#[test]
fn team_templates_are_opt_in_and_suggest_assignments_for_the_chosen_models() {
    let cx = &mut crate::test_frames::TestPage::new();
    let host = host_with_models(cx);
    let mut templates = Templates::bundled();
    templates.plans.push(PlanTemplate {
        id: "docs".into(),
        name: "Documentation review".into(),
        lead: "Check the docs.".into(),
        members: Vec::new(),
    });
    let plan = templates.plans.iter().find(|p| p.id == SWARM).unwrap();
    let cx = open_settings(&host, &templates, cx);

    click(cx, "collaboration-new-team");
    click(cx, "collaboration-lead-pick");
    click(cx, "settings-model-option-0");
    click(cx, "collaboration-save");
    let [blank]: [Collaboration; 1] = saved_collaborations(&host)
        .try_into()
        .expect("saved a blank team");
    assert!(blank.lead_mandate.is_empty());
    assert!(blank.members.is_empty());
    click(cx, "collaboration-back");

    for count in [1, 2] {
        if count == 1 {
            click(cx, "collaboration-swarm");
        } else {
            click(cx, "collaboration-new");
            click(cx, "collaboration-plan-swarm");
        }
        click(cx, "collaboration-lead-pick");
        click(cx, "settings-model-option-0");
        click(cx, "collaboration-member-add");
        for _ in 0..count {
            click(cx, "settings-model-option-0");
        }
        click(cx, "collaboration-member-add");
        click(cx, "collaboration-save");
        let saved = saved_collaborations(&host);
        assert_eq!(saved.len(), 1, "save with {count} collaborators");
        let team = &saved[0];
        assert_eq!(team.name, "Swarm");
        assert_eq!(team.lead_mandate, plan.lead);
        assert_eq!(team.members.len(), count);
        if count == 1 {
            assert_eq!(
                team.members[0].mandate,
                format!("{}\n{}", plan.members[0].mandate, plan.members[1].mandate)
            );
            host.seed_settings(tcode_core::settings::Settings {
                collaborations: saved,
                ..Default::default()
            });
        } else {
            assert_eq!(team.members[0].mandate, plan.members[0].mandate);
            assert_eq!(team.members[1].mandate, plan.members[1].mandate);
        }
        click(cx, "collaboration-back");
        draw_settled(cx);
    }

    click(cx, "collaboration-new");
    click(cx, "collaboration-plan-docs");
    click(cx, "collaboration-lead-pick");
    click(cx, "settings-model-option-0");
    click(cx, "collaboration-save");
    let [docs]: [Collaboration; 1] = saved_collaborations(&host)
        .try_into()
        .expect("saved a team from a repository template");
    assert_eq!(docs.name, "Documentation review");
    assert_eq!(docs.lead_mandate, "Check the docs.");
}

#[test]
fn a_scheme_made_dual_keeps_both_kinds_while_open_and_saves_two_models() {
    let cx = &mut crate::test_frames::TestPage::new();
    let host = host_with_models(cx);
    seed_team(&host);
    let cx = open_settings(&host, &Templates::bundled(), cx);
    click(cx, "collaboration-row-scheme");
    let convert = |cx: &mut Driver| {
        click(cx, "collaboration-more-trigger");
        click(cx, "collaboration-convert");
    };

    convert(cx);
    click(cx, "collaboration-executor-pick");
    click(cx, "settings-model-option-1");
    click(cx, "collaboration-effort-executor");
    click(cx, "collaboration-effort-row-1");
    click(cx, "collaboration-effort-executor");
    click(cx, "collaboration-effort-row-2");
    convert(cx);
    assert!(cx.bounds("collaboration-member-0").is_some());
    convert(cx);
    click(cx, "collaboration-save");

    let saved = saved_collaborations(&host);
    let executor = saved[0].members[0].id.clone();
    assert_eq!(
        saved,
        [scheme(serde_json::json!({
            "id": "scheme", "name": "Scheme", "kind": "dual",
            "lead": {"provider": "claude_code", "model": "strong"},
            "members": [{
                "id": executor,
                "provider": "claude_code", "model": "fast", "efforts": ["high"],
            }],
        }))]
    );
}

#[test]
fn an_edit_left_unsaved_is_still_there_to_save_after_leaving_the_plan() {
    let cx = &mut crate::test_frames::TestPage::new();
    let host = host_with_models(cx);
    seed_team(&host);
    let cx = open_settings(&host, &Templates::bundled(), cx);

    click(cx, "collaboration-row-scheme");
    click(cx, "collaboration-lead-pick");
    click(cx, "settings-model-option-1");
    click(cx, "collaboration-back");
    assert!(saved_collaborations(&host).is_empty());

    click(cx, "collaboration-row-scheme");
    click(cx, "collaboration-save");
    let [saved]: [Collaboration; 1] = saved_collaborations(&host)
        .try_into()
        .expect("saved the plan once");
    assert_eq!(saved.lead.model, "fast");
}

#[test]
fn starting_a_thread_from_a_plan_opens_a_draft_that_uses_it() {
    let cx = &mut crate::test_frames::TestPage::new();
    let host = host_with_models(cx);
    seed_team(&host);
    let cx = open_settings(&host, &Templates::bundled(), cx);
    click(cx, "collaboration-row-scheme");
    host.commands();

    click(cx, "collaboration-start");
    let [(draft, Command::StartScratchDraft)]: [(u64, Command); 1] =
        host.commands().try_into().expect("asked for one draft")
    else {
        panic!("a host without projects starts a scratch draft");
    };
    host.ack(
        draft,
        Ok(tcode_protocol::CommandResponse::SessionId(Some(
            "draft".into(),
        ))),
    );
    cx.flush();
    assert!(host.commands().into_iter().any(|(_, command)| matches!(
        command,
        Command::SetActiveCollaboration { session_id, collaboration_id }
            if session_id == "draft" && collaboration_id == "scheme"
    )));
}
