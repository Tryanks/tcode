use super::*;
use tcode_core::collaboration::{self, ModelRef};

impl AppState {
    pub fn set_active_collaboration(
        &mut self,
        target_id: &str,
        collaboration_id: &str,
        cx: &mut HostCx,
    ) {
        let Some(collaboration) = self.settings.collaboration(collaboration_id).cloned() else {
            return;
        };
        let held = self
            .resident(target_id)
            .filter(|active| {
                !active.draft
                    && active.meta.dual.is_some()
                    && active.meta.collaboration_id.as_deref() == Some(collaboration_id)
            })
            .map(ActiveSession::between_turns);
        if let Some(between_turns) = held
            && collaboration.is_dual()
        {
            if between_turns {
                self.refresh_pair(target_id, cx);
            }
            return;
        }
        let lead = collaboration.lead.clone();
        self.set_active_model(
            target_id,
            lead.provider,
            Some(lead.model),
            lead.profile_id,
            cx,
        );
        let Some(mut meta) = self.resident(target_id).map(|active| active.meta.clone()) else {
            return;
        };
        meta.collaboration_id = Some(collaboration_id.to_owned());
        self.form_pair(&mut meta, &collaboration);
        if let Some(active) = self.resident_mut(target_id) {
            active.meta = meta;
        }
        self.refresh_collaboration_briefs();
        self.refresh_control_access();
        self.preview_draft_or_persist_active(target_id, cx);
    }

    pub(crate) fn set_collaboration(
        &mut self,
        target_id: &str,
        collaboration_id: Option<String>,
        cx: &mut HostCx,
    ) {
        let dual = self
            .resident(target_id)
            .is_some_and(|active| active.meta.dual.is_some());
        if dual {
            self.dissolve_pair(target_id, cx);
        }
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        if active.meta.collaboration_id == collaboration_id && !dual {
            return;
        }
        active.meta.collaboration_id = collaboration_id;
        self.refresh_collaboration_briefs();
        self.preview_draft_or_persist_active(target_id, cx);
    }

    pub(super) fn collaboration_name(&self, id: &str) -> String {
        self.settings
            .collaboration(id)
            .map_or_else(|| id.to_owned(), |collaboration| collaboration.name.clone())
    }

    pub(super) fn collaboration_brief(&self, meta: &SessionMeta) -> Option<String> {
        if let Some(dual) = &meta.dual {
            return self
                .control_server_offered(meta)
                .then(|| tcode_core::dual::brief(dual.role).to_owned());
        }
        let collaboration = self
            .settings
            .collaboration(meta.collaboration_id.as_deref()?)?;
        if collaboration.is_dual()
            || !self.control_offered(meta)
            || meta.provider.caps().instruction_channel == agent::InstructionChannel::None
        {
            return None;
        }
        Some(collaboration::brief(
            collaboration,
            &self.collaboration_templates.lead,
            |model| self.model_names(model),
            |model| {
                self.settings
                    .model_guide(model)
                    .map(|guide| guide.text.clone())
            },
        ))
    }

    fn model_names(&self, model: &ModelRef) -> (String, String) {
        let name = self
            .models_for(model.provider)
            .iter()
            .find(|spec| spec.id == model.model)
            .map_or_else(|| model.model.clone(), |spec| spec.display_name.clone());
        (name, self.settings.profile_display_name(model.profile()))
    }

    pub(super) fn refresh_collaboration_briefs(&mut self) {
        let briefs: Vec<(String, Option<String>)> = self
            .residents
            .live
            .values()
            .chain(self.residents.parked.values())
            .map(|session| {
                (
                    session.meta.id.clone(),
                    self.collaboration_brief(&session.meta),
                )
            })
            .collect();
        for (id, brief) in briefs {
            if let Some(session) = self.resident_mut(&id) {
                session.collaboration_brief = brief;
            }
        }
    }

    pub(super) fn control_agents_allow(
        &self,
        provider: ProviderKind,
        profile_id: Option<&str>,
        acp_agent_id: Option<&str>,
        model: Option<&str>,
    ) -> Result<(), String> {
        let profile = profile_id.unwrap_or_else(|| Settings::builtin_profile_id(provider));
        let scope = &self.settings.control.agents;
        let refused = |what: String| {
            Err(format!(
                "refused: Settings → Control does not let tcode_control start threads on {what}; \
                 list_providers lists what it may"
            ))
        };
        let Some(access) = scope.agent(profile) else {
            return refused(self.settings.profile_display_name(profile));
        };
        if provider == ProviderKind::Acp {
            return if access.allows_acp_agent(acp_agent_id) {
                Ok(())
            } else {
                refused(format!(
                    "the ACP agent {}",
                    acp_agent_id.unwrap_or_default()
                ))
            };
        }
        let model = model
            .map(str::to_owned)
            .or_else(|| self.default_model_id(provider));
        if access.allows_model(model.as_deref()) {
            Ok(())
        } else {
            refused(format!(
                "the model {} of {}",
                model.as_deref().unwrap_or("the profile's default"),
                self.settings.profile_display_name(profile)
            ))
        }
    }

    pub fn research_model(
        &self,
        model: ModelRef,
        lead: ModelRef,
        cx: &HostCx,
    ) -> HostTask<Result<String, ProtocolError>> {
        let given = lead.provider.caps().mcp_servers && self.settings.control.enabled;
        let draft = self.start_scratch_draft(cx);
        let host = cx.clone();
        cx.spawn_background(async move {
            if !given {
                return Err(ProtocolError::new("collaboration_needs_control", "The decision model writes a guide through tcode_control, which this thread would not be given."));
            }
            let id = draft.await?;
            let opened = id.clone();
            host.enqueue_and_wait(move |app, cx| {
                app.set_collaboration(&opened, None, cx);
                app.set_active_model(
                    &opened,
                    lead.provider,
                    Some(lead.model),
                    lead.profile_id,
                    cx,
                );
                if let Some(draft) = app.resident_mut(&opened) {
                    draft.meta.guide_for = Some(model);
                }
            })
            .await
            .map_err(|()| ProtocolError::new("transport_closed", "Host stopped before opening the thread."))?;
            Ok(id)
        })
    }

    pub fn collaboration_templates(&self) -> collaboration::Templates {
        self.collaboration_templates.clone()
    }

    pub fn refresh_collaboration_templates(
        &mut self,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let fetched = cx.unblock(tcode_services::collaboration_templates::fetch);
        let cache = tcode_services::collaboration_templates::cache_path(self.store.root());
        let host_cx = cx.clone();
        cx.spawn_background(async move {
            let unfetched = |message: String| ProtocolError {
                code: "templates_unfetched".into(),
                message,
            };
            let (text, templates) = fetched.await.map_err(unfetched)?;
            host_cx
                .enqueue_and_wait(move |state, cx| {
                    if templates.updated_at <= state.collaboration_templates.updated_at {
                        return Ok(());
                    }
                    state.collaboration_templates = templates;
                    state.refresh_collaboration_briefs();
                    let written = cx.unblock(move || std::fs::write(&cache, text));
                    HostCx::spawn_detached(cx, async move {
                        if let Err(error) = written.await {
                            log::warn!("could not keep the collaboration templates: {error}");
                        }
                    });
                    Ok(())
                })
                .await
                .map_err(|()| unfetched("The host stopped before the templates arrived.".into()))?
        })
    }
}
