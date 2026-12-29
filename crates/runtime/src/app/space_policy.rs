use super::*;
use tcode_protocol::{SpaceApproval, SpacePolicy};

pub(crate) fn policy_error(message: impl Into<String>) -> ProtocolError {
    ProtocolError::new("space_policy", message)
}

pub(super) fn refused_in_space(tool: &str, why: &str) -> String {
    format!("refused: `{tool}` {why} in this space")
}

impl AppState {
    pub(super) fn current_meta(&self, session_id: &str) -> Option<&SessionMeta> {
        self.resident(session_id)
            .map(|session| &session.meta)
            .or_else(|| self.sessions.by_id(session_id))
    }

    pub(super) fn may_use_terminals(&self, principal: &tcode_protocol::Principal) -> bool {
        match principal {
            tcode_protocol::Principal::Space {
                space_id, policy, ..
            } => {
                self.space_policies
                    .get(space_id)
                    .unwrap_or(policy)
                    .terminals
            }
            _ => true,
        }
    }

    pub(super) fn setup_allowed(
        &self,
        policy: &SpacePolicy,
        meta: &SessionMeta,
    ) -> Result<(), ProtocolError> {
        let acp_default = meta
            .acp_agent_id
            .as_deref()
            .and_then(|id| self.acp_default_model(id));
        self.model_allowed(
            policy,
            meta.provider,
            meta.profile_id.as_deref(),
            meta.model.as_deref().or(acp_default),
        )?;
        let profile = meta.effective_profile_id();
        if meta.provider == ProviderKind::Acp
            && !policy
                .agent(profile)
                .is_some_and(|access| access.allows_acp_agent(meta.acp_agent_id.as_deref()))
        {
            return Err(policy_error("this space does not allow that ACP agent"));
        }
        let class = agent::session_approval_class(meta.provider, &meta.option_selections);
        if !policy.allows_class(class) {
            return Err(policy_error(approval_refusal(policy.approval)));
        }
        let Some(other) = meta.dual.as_ref().map(|dual| &dual.other) else {
            return Ok(());
        };
        self.setup_allowed(
            policy,
            &SessionMeta {
                option_selections: other.option_selections.clone(),
                profile_id: other.profile_id.clone(),
                ..SessionMeta::new(other.provider, meta.cwd.clone(), other.model.clone())
            },
        )
    }

    pub(super) fn session_runs_under(
        &self,
        policy: &SpacePolicy,
        session: &ActiveSession,
    ) -> Result<(), ProtocolError> {
        self.setup_allowed(policy, &session.meta)?;
        if matches!(session.runtime, Runtime::Live(_)) && session.restart_required() {
            let mut live = session.meta.clone();
            live.model = session.live_model.clone();
            live.profile_id = session.live_profile_id.clone();
            live.option_selections = session.live_option_selections.clone();
            self.setup_allowed(policy, &live)?;
        }
        Ok(())
    }

    pub(super) fn session_setup_allowed(
        &self,
        policy: &SpacePolicy,
        session_id: &str,
    ) -> Result<(), ProtocolError> {
        match self.resident(session_id) {
            Some(session) => self.session_runs_under(policy, session),
            None => self.setup_allowed(
                policy,
                self.sessions
                    .by_id(session_id)
                    .ok_or_else(|| policy_error("unknown thread"))?,
            ),
        }
    }

    pub(super) fn model_allowed(
        &self,
        policy: &SpacePolicy,
        provider: ProviderKind,
        profile_id: Option<&str>,
        model: Option<&str>,
    ) -> Result<(), ProtocolError> {
        let profile = profile_id.unwrap_or_else(|| Settings::builtin_profile_id(provider));
        let access = policy.agent(profile).ok_or_else(|| {
            policy_error(format!(
                "this space does not allow {}",
                self.settings.profile_display_name(profile)
            ))
        })?;
        let model = model
            .map(str::to_owned)
            .or_else(|| self.default_model_id(provider));
        if access.allows_model(model.as_deref()) {
            Ok(())
        } else {
            Err(policy_error(format!(
                "this space does not allow the model {}",
                model.as_deref().unwrap_or("the profile's default")
            )))
        }
    }

    pub(super) fn collaboration_allowed(
        &self,
        policy: &SpacePolicy,
        collaboration: &tcode_core::collaboration::Collaboration,
    ) -> Result<(), ProtocolError> {
        let executor = collaboration.dual_models().map(|(_, executor)| executor);
        [Some(&collaboration.lead), executor]
            .into_iter()
            .flatten()
            .try_for_each(|model| {
                self.model_allowed(
                    policy,
                    model.provider,
                    model.profile_id.as_deref(),
                    Some(&model.model),
                )
            })
    }

    pub(super) fn option_allowed(
        &self,
        policy: &SpacePolicy,
        provider: ProviderKind,
        id: &str,
        value: Option<&serde_json::Value>,
    ) -> Result<(), ProtocolError> {
        if !agent::option_governs_approvals(provider, id) {
            return Ok(());
        }
        let value = match value {
            Some(value) => value.as_str().map(str::to_owned),
            None => match agent::permission_control(provider) {
                Some(agent::OptionDescriptor::Select { default_value, .. }) => default_value,
                _ => None,
            },
        };
        let class = value
            .and_then(|value| agent::approval_class(provider, id, &value))
            .unwrap_or(agent::ApprovalClass::Unrestricted);
        if policy.allows_class(class) {
            Ok(())
        } else {
            Err(policy_error(approval_refusal(policy.approval)))
        }
    }

    pub(super) fn refresh_policy_holds(&mut self, session_id: &str) {
        let Some(session) = self.resident(session_id) else {
            return;
        };
        let holds: Vec<(u64, bool)> = session
            .queue
            .iter()
            .map(|message| (message.id, self.queued_held(session, message)))
            .collect();
        if let Some(session) = self.resident_mut(session_id) {
            for (id, held) in holds {
                if let Some(message) = session.queue.iter_mut().find(|m| m.id == id) {
                    message.space_held = held;
                }
            }
        }
    }

    pub(crate) fn space_policy_changed(&mut self, cx: &mut HostCx) {
        let ids: Vec<String> = self
            .residents
            .live
            .iter()
            .chain(self.residents.parked.iter())
            .filter(|(_, session)| !session.queue.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.refresh_policy_holds(&id);
            if self.dispatch_next_queued(&id, cx).is_err() {
                self.report_error(RuntimeError::ProcessGone, cx);
            }
        }
    }

    fn message_space<'a>(
        session: &'a ActiveSession,
        message: &'a QueuedMessage,
    ) -> Option<&'a str> {
        match message.origin {
            MessageOrigin::Human => message.space.as_deref(),
            MessageOrigin::Agent | MessageOrigin::Server => {
                message.space.as_deref().or(session.turn_space.as_deref())
            }
        }
    }

    pub(super) fn queued_held(&self, session: &ActiveSession, message: &QueuedMessage) -> bool {
        Self::message_space(session, message).is_some_and(|space| {
            self.space_policies
                .get(space)
                .is_none_or(|policy| self.session_runs_under(policy, session).is_err())
        })
    }

    pub(crate) fn release_policy_holds(&mut self, session_id: &str, cx: &mut HostCx) {
        let holding = self
            .resident(session_id)
            .is_some_and(|session| session.queue.iter().any(|message| message.space_held));
        if holding && self.dispatch_next_queued(session_id, cx).is_err() {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    pub(super) fn enter_turn_space(&mut self, session_id: &str, space: Option<String>) {
        let policy = space.as_deref().map(|id| {
            self.space_policies
                .get(id)
                .cloned()
                .unwrap_or_else(SpacePolicy::new_space)
        });
        let Some(session) = self.resident_mut(session_id) else {
            return;
        };
        session.turn_space = space;
        session.turn_policy = policy;
        self.apply_turn_tools(session_id);
    }

    fn apply_turn_tools(&self, session_id: &str) {
        let policy = self.turn_policy(session_id);
        if let Some(tokens) = &self.mcp.computer_use.tokens {
            if policy.is_some_and(|policy| !policy.computer_use) {
                tokens.suspend(session_id);
            } else {
                tokens.resume(session_id);
            }
        }
        if let Some(tokens) = &self.mcp.preview.tokens {
            if policy.is_some_and(|policy| !policy.preview) {
                tokens.suspend(session_id);
            } else {
                tokens.resume(session_id);
            }
        }
    }

    pub(super) fn turn_policy(&self, session_id: &str) -> Option<&SpacePolicy> {
        self.resident(session_id)?.turn_policy.as_ref()
    }

    pub(super) fn decline_for_space(
        &mut self,
        session_id: &str,
        request: &agent::ApprovalRequest,
    ) -> bool {
        if matches!(request.kind, agent::ApprovalKind::Plan { .. })
            || self
                .turn_policy(session_id)
                .is_none_or(|policy| policy.approval != SpaceApproval::ReviewedOnly)
        {
            return false;
        }
        let decision = request
            .options
            .iter()
            .find(|option| option.kind == agent::ApprovalOptionKind::RejectOnce)
            .map_or(agent::ApprovalDecision::Cancel, |option| {
                agent::ApprovalDecision::Option(option.id.clone())
            });
        match self.respond_session_approval(session_id, request.id.clone(), decision) {
            Ok(()) => true,
            Err(error) => {
                log::warn!("could not decline {session_id}'s approval for its space: {error}");
                false
            }
        }
    }

    pub(super) fn turn_space_of(&self, thread_id: &str) -> Option<String> {
        self.resident(thread_id)?.turn_space.clone()
    }

    pub(crate) fn store_turn_scopes(&mut self, cx: &mut HostCx) {
        let entered: Vec<(String, Option<String>, Option<Reach>)> = self
            .residents
            .values()
            .filter(|session| {
                (session.continuing
                    || session.turn_in_flight
                    || session.delivery_in_flight.is_some())
                    && (session.meta.turn_space != session.turn_space
                        || session.turn_reach.is_some()
                            && session.meta.turn_reach != session.turn_reach)
            })
            .map(|session| {
                (
                    session.meta.id.clone(),
                    session.turn_space.clone(),
                    session
                        .turn_reach
                        .clone()
                        .or_else(|| session.meta.turn_reach.clone()),
                )
            })
            .collect();
        for (id, space, reach) in entered {
            self.mutate_resident_meta(&id, false, cx, |meta| {
                meta.turn_space = space;
                meta.turn_reach = reach;
            });
        }
    }

    pub(super) fn fit_to_policy(
        &self,
        policy: &SpacePolicy,
        meta: &mut SessionMeta,
    ) -> Result<(), ProtocolError> {
        let fit = |provider, selections: &mut Vec<OptionSelection>| {
            if !policy.allows_class(agent::session_approval_class(provider, selections))
                && let Some(selection) =
                    permission_where(provider, |class| policy.allows_class(class))
            {
                selections.retain(|chosen| chosen.id != selection.id);
                selections.push(selection);
            }
        };
        fit(meta.provider, &mut meta.option_selections);
        if let Some(dual) = &mut meta.dual {
            fit(dual.other.provider, &mut dual.other.option_selections);
        }
        self.setup_allowed(policy, meta)
    }

    pub(crate) fn fit_draft_to_space(&mut self, session_id: &str, cx: &mut HostCx) {
        let Some(policy) = cx
            .space
            .as_deref()
            .and_then(|space| self.space_policies.get(space))
            .cloned()
        else {
            return;
        };
        let Some(meta) = self.current_meta(session_id).cloned() else {
            return;
        };
        if self.setup_allowed(&policy, &meta).is_ok() {
            return;
        }
        let runs = self
            .model_allowed(
                &policy,
                meta.provider,
                meta.profile_id.as_deref(),
                meta.model.as_deref(),
            )
            .is_ok()
            && policy.allows_provider(meta.provider);
        if !runs && let Some(choice) = self.scoped_provider_choices(&policy).into_iter().next() {
            let model = choice
                .models
                .iter()
                .find(|model| model.is_default)
                .or(choice.models.first())
                .map(|model| model.id.clone());
            let builtin = choice
                .profile_id
                .as_deref()
                .is_some_and(Settings::is_builtin_profile_id);
            self.set_active_model(
                session_id,
                choice.provider,
                model,
                choice.profile_id.filter(|_| !builtin),
                cx,
            );
        }
        let Some(meta) = self.current_meta(session_id) else {
            return;
        };
        let class = agent::session_approval_class(meta.provider, &meta.option_selections);
        if !policy.allows_class(class)
            && let Some(selection) =
                permission_where(meta.provider, |class| policy.allows_class(class))
        {
            self.set_active_option(session_id, &selection.id, Some(selection.value), cx);
        }
    }
}

pub(super) fn permission_where(
    provider: ProviderKind,
    fits: impl Fn(agent::ApprovalClass) -> bool,
) -> Option<OptionSelection> {
    let agent::OptionDescriptor::Select {
        id,
        options,
        default_value,
        recommended,
        ..
    } = agent::permission_control(provider)?
    else {
        return None;
    };
    let value = recommended
        .into_iter()
        .chain(default_value)
        .chain(options.into_iter().map(|option| option.value))
        .find(|value| agent::approval_class(provider, &id, value).is_some_and(&fits))?;
    Some(OptionSelection {
        id,
        value: serde_json::Value::String(value),
    })
}

fn approval_refusal(approval: SpaceApproval) -> &'static str {
    match approval {
        SpaceApproval::Any => "this space allows any permission mode",
        SpaceApproval::NoUnrestricted => {
            "this space does not allow a permission mode that runs everything unasked"
        }
        SpaceApproval::ReviewedOnly => {
            "this space allows only permission modes in which the agent's harness settles approvals itself"
        }
    }
}
