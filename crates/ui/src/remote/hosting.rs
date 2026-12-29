use crate::ui_prelude::*;
use std::path::PathBuf;

use gpui::{BorrowAppContext as _, Global};
use tcode_client::HostLink;
use tcode_core::settings::{Settings, TraverseInstance, TraverseSetting};
use tcode_protocol::{
    Command, HostingAction, HostingState, MachineRoles, ProtocolError, SettingsPatch,
    TraverseSourceStatus,
};
use tcode_traverse::manifest::ManifestSource;
use tcode_traverse::{DeviceInfo, HostConfig, HostMux, TraverseHost};

use super::access::AccessSection;
use super::spaces::{SpacesObserver, this_machine};
use crate::material::{group_row, group_row_stacked};
use crate::settings_rows::{ToggleRow, row_labels, settings_group};
use crate::store::WorkspaceStore;
use crate::widgets::input::{Input, InputEvent, InputState};

pub struct RemoteController {
    mux: HostMux,
    host: Option<TraverseHost>,
    data_dir: PathBuf,
    bind_port: Option<u16>,
    local_settings_link: HostLink,
    local_settings: Settings,
    open_failure: Option<String>,
    update_way: Option<tcode_protocol::UpdateWay>,
}

impl Global for RemoteController {}

impl RemoteController {
    pub fn new(
        mux: HostMux,
        data_dir: PathBuf,
        bind_port: Option<u16>,
        local_settings_link: HostLink,
        local_settings: Settings,
    ) -> Self {
        Self {
            mux,
            host: None,
            data_dir,
            bind_port,
            local_settings_link,
            local_settings,
            open_failure: None,
            update_way: None,
        }
    }

    pub fn set_update_way(&mut self, way: tcode_protocol::UpdateWay) {
        if let Some(host) = &self.host {
            host.set_update_way(way.clone());
        }
        self.update_way = Some(way);
    }

    pub fn local_settings(&self) -> &Settings {
        &self.local_settings
    }

    pub fn machine_name(&self) -> String {
        self.local_settings
            .remote_host_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(machine_name)
    }

    fn save_hosting_settings(&mut self, traverse: TraverseSetting, name: Option<String>) {
        self.local_settings.traverse = traverse.clone();
        self.local_settings.remote_host_name = name.clone();
        for patch in [
            SettingsPatch::Traverse(traverse),
            SettingsPatch::RemoteHostName(name),
        ] {
            if let Err(error) = self
                .local_settings_link
                .dispatch(Command::PatchSettings { patch })
            {
                log::error!(
                    "could not persist local hosting settings: {}",
                    error.message
                );
            }
        }
    }

    pub fn is_hosting(&self) -> bool {
        self.host.as_ref().is_some_and(TraverseHost::is_running)
    }

    pub fn endpoint_id(&self) -> Option<String> {
        self.host.as_ref().map(TraverseHost::endpoint_id)
    }

    pub fn start_hosting(
        &mut self,
        traverse: &TraverseSetting,
        host_name: String,
    ) -> Result<(), String> {
        let host = match &self.host {
            Some(host) => host,
            None => {
                let opened = traverse_sources(traverse).and_then(|traverse| {
                    TraverseHost::open(
                        self.mux.clone(),
                        HostConfig {
                            host_name,
                            data_dir: self.data_dir.clone(),
                            traverse,
                            open_by_default: false,
                            bind_port: self.bind_port,
                        },
                    )
                    .map_err(|error| start_failed(error.kind(), &error.to_string()))
                });
                self.open_failure = opened.as_ref().err().cloned();
                let host = opened?;
                host.set_own_interfaces(tcode_protocol::OwnInterfaces {
                    window: true,
                    browser: false,
                });
                if let Some(way) = &self.update_way {
                    host.set_update_way(way.clone());
                }
                self.host.insert(host)
            }
        };
        host.settle()
            .map_err(|error| start_failed(error.kind(), &error.to_string()))
    }

    fn reconfigure(&self, traverse: &TraverseSetting, host_name: String) -> Result<(), String> {
        let Some(host) = &self.host else {
            return Ok(());
        };
        host.reconfigure(host_name, traverse_sources(traverse)?)
            .map_err(|error| start_failed(error.kind(), &error.to_string()))
    }

    pub fn start_failure(&self) -> Option<String> {
        self.open_failure.clone().or_else(|| {
            let failure = self.host.as_ref()?.start_failure()?;
            Some(start_failed(failure.kind, &failure.message))
        })
    }

    pub fn stop_hosting(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    pub fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        self.host
            .as_ref()
            .map(TraverseHost::traverse_status)
            .unwrap_or_default()
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.host
            .as_ref()
            .map(TraverseHost::devices)
            .unwrap_or_default()
    }

    pub fn hosting(&self, action: HostingAction) -> Result<HostingState, String> {
        self.host
            .as_ref()
            .ok_or_else(|| tr_s!("spaces.not_hosting"))?
            .hosting(action)
            .map_err(hosting_failure)
    }

    pub fn traverse_events(&self) -> Option<async_channel::Receiver<Vec<TraverseSourceStatus>>> {
        self.host.as_ref().map(TraverseHost::traverse_events)
    }

    pub fn hosting_events(&self) -> Option<async_channel::Receiver<HostingState>> {
        self.host.as_ref().map(TraverseHost::hosting_events)
    }

    pub fn hosting_handle(&self) -> Option<tcode_traverse::host::HostingHandle> {
        self.host.as_ref().map(TraverseHost::hosting_handle)
    }
}

fn start_failed(kind: std::io::ErrorKind, message: &str) -> String {
    let reason = match kind {
        std::io::ErrorKind::AddrInUse => tr_s!("remote.host.port_in_use"),
        _ => message.to_owned(),
    };
    tr_s!("remote.host.start_failed", reason = reason)
}

pub(super) fn hosting_failure(error: ProtocolError) -> String {
    if error.code == tcode_traverse::host::PORT_IN_USE {
        start_failed(std::io::ErrorKind::AddrInUse, &error.message)
    } else {
        error.message
    }
}

fn traverse_sources(setting: &TraverseSetting) -> Result<Vec<ManifestSource>, String> {
    setting
        .enabled()
        .map(|instance| match instance {
            TraverseInstance::Official => Ok(ManifestSource::Official),
            TraverseInstance::Custom { url } => custom_traverse_url(url)
                .map(ManifestSource::Custom)
                .ok_or_else(|| tr_s!("remote.traverse.invalid_url")),
        })
        .collect()
}

pub(super) fn custom_traverse_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

pub fn machine_name() -> String {
    tcode_traverse::native_host::default_device_name()
}

pub(super) fn field_row(compact: bool, cx: &App) -> gpui::Div {
    if compact {
        group_row_stacked(cx)
    } else {
        group_row(cx).flex_wrap()
    }
}

pub(super) fn reflowing_field_row(
    id: impl Into<SharedString>,
    labels: impl IntoElement,
    field: impl FnOnce(&crate::settings_rows::FlipRow, &App) -> AnyElement,
    compact: bool,
    motion: &crate::motion::owned::Owned,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let row = crate::settings_rows::flip_row_in(motion, id, compact, window, cx);
    let field = field(&row, cx);
    let layout = kids!(field_row(compact, cx), labels, row.part("field", field));
    row.render(layout)
}

const FIELD_LABEL_BASIS: f32 = 200.;

pub(super) fn field_labels(
    title: SharedString,
    description: Option<SharedString>,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    row_labels(title, description, None, compact, cx)
        .when(!compact, |labels| labels.flex_basis(px(FIELD_LABEL_BASIS)))
}

pub(super) fn apply_hosting_settings(
    traverse: TraverseSetting,
    name: Option<String>,
    cx: &mut App,
) -> Result<(), String> {
    cx.update_global::<RemoteController, _>(|controller, _| {
        controller.save_hosting_settings(traverse.clone(), name);
        controller.reconfigure(&traverse, controller.machine_name())
    })
}

pub(super) fn new_invitation() -> super::access::NewInvitation {
    std::rc::Rc::new(|window, cx| {
        let Some(spaces) = super::spaces::local(cx) else {
            return;
        };
        let task = spaces.update(cx, |spaces, cx| {
            spaces.act_hosting(HostingAction::NewInvitation, cx)
        });
        super::report("remote.failed", task, window, cx);
    })
}

pub struct HostingPanel {
    host_name_input: Entity<InputState>,
    access: Entity<AccessSection>,
    observer: SpacesObserver,
    motion: crate::motion::owned::Owned,
    _subscriptions: [gpui::Subscription; 2],
}

impl HostingPanel {
    pub fn new(store: Entity<WorkspaceStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = cx
            .try_global::<RemoteController>()
            .and_then(|controller| controller.local_settings().remote_host_name.clone())
            .unwrap_or_default();
        let host_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(machine_name())
                .default_value(saved)
        });
        let subscription = cx.subscribe_in(
            &host_name_input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.apply_name(cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        let follow = cx.observe_global_in::<RemoteController>(window, |this, window, cx| {
            let saved = cx
                .global::<RemoteController>()
                .local_settings()
                .remote_host_name
                .clone()
                .unwrap_or_default();
            crate::settings_rows::follow_input(&this.host_name_input, &saved, window, cx);
        });
        Self {
            host_name_input,
            access: cx.new(|_| AccessSection::new(store, this_machine, false)),
            observer: SpacesObserver::default(),
            motion: Default::default(),
            _subscriptions: [subscription, follow],
        }
    }

    fn typed_name(&self, cx: &App) -> Option<String> {
        let typed = self.host_name_input.read(cx).value().trim().to_owned();
        (!typed.is_empty()).then_some(typed)
    }

    fn set_accepting(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spaces) = super::spaces::local(cx) {
            let roles = spaces.read(cx).roles().map(|(roles, _)| roles);
            let access = MachineRoles {
                invisible: !accept,
                ..roles.unwrap_or(MachineRoles::fresh())
            };
            let task = spaces.update(cx, |spaces, cx| {
                spaces.act_hosting(HostingAction::SetAccess(access), cx)
            });
            super::report("remote.failed", task, window, cx);
        }
        cx.notify();
    }

    fn apply_name(&mut self, cx: &mut Context<Self>) {
        let Some(controller) = cx.try_global::<RemoteController>() else {
            return;
        };
        let name = self.typed_name(cx);
        if name == controller.local_settings().remote_host_name {
            return;
        }
        let traverse = controller.local_settings().traverse.clone();
        let _ = apply_hosting_settings(traverse, name, cx);
        cx.notify();
    }

    fn render_machine(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let failure = cx
            .try_global::<RemoteController>()
            .and_then(RemoteController::start_failure)
            .map(SharedString::from);
        let accepting = super::spaces::local(cx)
            .and_then(|spaces| spaces.read(cx).roles())
            .is_some_and(|(roles, _)| !roles.invisible);
        let mut rows = vec![
            ToggleRow::new(
                "remote-hosting",
                tr!("remote.host.title"),
                accepting,
                compact,
                cx.listener(|this, checked: &bool, window, cx| {
                    this.set_accepting(*checked, window, cx);
                }),
            )
            .error(failure)
            .into_any_element(),
        ];
        let labels = field_labels(
            tr!("remote.host_name.title").into(),
            Some(tr_s!("remote.host_name.description").into()),
            compact,
            cx,
        );
        let input = self.host_name_input.clone();
        rows.push(reflowing_field_row(
            "remote-host-name",
            labels,
            |row, cx| {
                row.field(Input::new(&input), cx)
                    .min_w_0()
                    .flex_shrink(1.)
                    .into_any_element()
            },
            compact,
            &self.motion,
            window,
            cx,
        ));
        settings_group(tr!("remote.host.section"), rows, cx).into_any_element()
    }
}

impl Render for HostingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let spaces = super::spaces::local(cx);
        self.observer.watch(spaces.as_ref(), cx);
        let hosting = spaces.is_some();
        let gap = crate::material::section_gap(cx);
        let access = crate::motion::shown_if("remote-access-gap", hosting, window, cx)
            .map(|shown| shown.fold(div().h(gap)));
        kids!(
            v_flex().full_min(),
            self.render_machine(compact, window, cx),
            ..access,
            self.access.clone()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_machine_name_saved_on_one_page_shows_on_another(cx: &mut TestAppContext) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        let root = crate::store::tests::scratch_root("hosting-name");
        let (controller, _mux, link, _rx, _tx) = crate::test_client::remote_controller(&root, None);
        cx.update(crate::test_client::init);
        cx.update(|cx| cx.set_global(controller));
        let pages: Vec<gpui::WindowHandle<HostingPanel>> = (0..2)
            .map(|_| {
                cx.add_window(|window, cx| {
                    let store = cx.new(|cx| {
                        WorkspaceStore::new_attached(
                            link.clone(),
                            crate::store::WorkspaceAttachment::Local,
                            None,
                            None,
                            cx,
                        )
                    });
                    HostingPanel::new(store, window, cx)
                })
            })
            .collect();
        pages[0]
            .update(cx, |panel, window, cx| {
                panel.host_name_input.update(cx, |input, cx| {
                    input.set_value("Studio", window, cx);
                    cx.emit(InputEvent::Blur);
                });
            })
            .unwrap();
        cx.run_until_parked();
        pages[1]
            .update(cx, |panel, _, cx| {
                assert_eq!(panel.host_name_input.read(cx).value(), "Studio");
            })
            .unwrap();
    }
}
