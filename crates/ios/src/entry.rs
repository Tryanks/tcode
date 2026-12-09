use std::borrow::Cow;
use std::cell::OnceCell;
use std::rc::Rc;

use gpui::{Application, ApplicationHandle, WindowBackgroundAppearance, WindowOptions};
use tcode_client::host::ClientHost;
use tcode_ui::{ShellOptions, ShellSetup};

thread_local! {
    static APPLICATION: OnceCell<ApplicationHandle> = const { OnceCell::new() };
}

fn update_app(f: impl FnOnce(&mut gpui::App)) {
    APPLICATION.with(|slot| {
        if let Some(app) = slot.get() {
            app.to_async().update(f);
        }
    });
}

pub(crate) fn refresh_windows() {
    update_app(|cx| cx.refresh_windows());
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_start() {
    APPLICATION.with(|slot| {
        if slot.get().is_some() {
            return;
        }
        std::panic::set_hook(Box::new(|panic| log::error!("GPUI iOS panic: {panic}")));
        let handle = Application::with_platform(gpui_ios::platform())
            .with_assets(tcode_ui::assets::Assets)
            .run_embedded(|cx| {
                let (native_host, system_locale) = crate::host::native_host(cx);
                let host: Rc<dyn ClientHost> = native_host;
                tcode_ui::run_shell(
                    cx,
                    host.clone(),
                    ShellOptions {
                        window: WindowOptions {
                            window_bounds: None,
                            titlebar: None,
                            window_background: WindowBackgroundAppearance::Opaque,
                            ..Default::default()
                        },
                        theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                        activate: true,
                        system_locale,
                        lifecycle: Some(gpui_ios::platform()),
                        setup: ShellSetup {
                            initial: tcode_ui::last_host_target(host.as_ref()),
                            initial_pairing_error: None,
                            local: None,
                            local_failure: None,
                            local_settings: None,
                            restore_navigation: true,
                            reopen: None,
                        },
                        ..Default::default()
                    }
                    .with_bundled_monospace(),
                );
            });
        if slot.set(handle).is_err() {
            log::warn!("tcode's embedded GPUI application was already started");
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_can_swipe_back() -> u8 {
    APPLICATION.with(|slot| {
        slot.get()
            .is_some_and(|app| app.update(tcode_ui::can_swipe_back))
            .into()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_edge_back(phase: u8, travel: f32, velocity: f32) {
    let phase = match phase {
        0 => gpui::TouchPhase::Started,
        1 => gpui::TouchPhase::Moved,
        2 => gpui::TouchPhase::Ended,
        _ => gpui::TouchPhase::Cancelled,
    };
    update_app(|cx| tcode_ui::update_edge_back(phase, travel, velocity, cx));
}
