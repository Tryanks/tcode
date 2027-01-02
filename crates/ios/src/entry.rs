use std::{borrow::Cow, cell::OnceCell, ffi::c_void};

use fuju::{
    Touch,
    native::{
        NativeEvent, WindowSpec,
        raw_window_handle::{HasWindowHandle as _, RawWindowHandle},
        run_windows,
    },
};
use tcode_ui::{
    ShellOptions,
    session::{AsyncUi, ClientUi, Page, Surface},
};

thread_local! {
    static APPLICATION: OnceCell<AsyncUi> = const { OnceCell::new() };
}

unsafe extern "C" {
    fn tcode_ios_host_paste(x: f32, y: f32, width: f32, height: f32);
    fn tcode_ios_host_attach(view: *mut c_void, paste_target: *mut c_void);
}

fn update<R>(f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> Option<R> {
    APPLICATION.with(|slot| slot.get()?.with_surface(f).ok())
}

pub(crate) fn refresh_windows() {
    update(|window, _| window.refresh());
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_appearance_changed(dark: u8) {
    update(|_, cx| {
        cx.native(move |host| {
            let colors = if dark == 0 {
                fuju::ColorScheme::Light
            } else {
                fuju::ColorScheme::Dark
            };
            host.app
                .update_window(|info| info.preferences.colors = colors);
            host.window.request_redraw();
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_start() {
    std::panic::set_hook(Box::new(|panic| eprintln!("Tcode iOS panic: {panic}")));
    let fonts = tcode_ui::assets::bundled_fonts().expect("Tcode fonts");
    let chrome = std::rc::Rc::new(crate::host::Chrome::default());
    let mut frame = fuju::Rect::default();
    let window = WindowSpec::new_with_fonts("Tcode", &fonts, |ui| {
        let chrome = chrome.clone();
        let page = Page::native(ui, move |request| chrome.system(request));
        APPLICATION.with(|slot| {
            let _ = slot.set(page.update(|_, cx| cx.page()));
        });
        let (host, system_locale) = crate::host::native_host();
        tcode_ui::run_shell(
            ui,
            &page,
            host,
            ShellOptions {
                theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                system_locale,
                ..Default::default()
            }
            .with_bundled_monospace(),
        );
    })
    .expect("Fuju window")
    .on_event(move |window, event| {
        match event {
            NativeEvent::Opened => {
                if let Ok(handle) = window.window.window_handle()
                    && let RawWindowHandle::UiKit(view) = handle.as_raw()
                {
                    let target = window
                        .ios_paste_target()
                        .map_or(std::ptr::null_mut(), |p| p.as_ptr());
                    // SAFETY: Both UIKit objects belong to this live window on the main thread.
                    unsafe { tcode_ios_host_attach(view.ui_view.as_ptr(), target) }
                }
            }
            NativeEvent::Presented => {
                use fuju::native::winit::platform::ios::{StatusBarStyle, WindowExtIOS as _};
                if let Some(dark) = chrome.dark.take() {
                    window.window.set_preferred_status_bar_style(if dark {
                        StatusBarStyle::LightContent
                    } else {
                        StatusBarStyle::DarkContent
                    });
                }
                let bounds = chrome
                    .paste
                    .get()
                    .and_then(|id| window.app.geometry(id))
                    .filter(|geometry| geometry.arranged && !geometry.visible.is_empty())
                    .map(|geometry| geometry.visible)
                    .unwrap_or_default();
                if frame != bounds {
                    frame = bounds;
                    // SAFETY: The presentation hook runs on the main thread and passes only coordinates.
                    unsafe {
                        tcode_ios_host_paste(frame.x, frame.y, frame.width, frame.height);
                    }
                }
            }
            NativeEvent::Resumed => crate::host::tcode_ios_network_changed(),
            _ => {}
        }
        false
    });
    if let Err(error) = run_windows(vec![window]) {
        eprintln!("Cannot open iOS window: {error}");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_can_swipe_back() -> u8 {
    u8::from(update(tcode_ui::can_swipe_back).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_edge_back(phase: u8, travel: f32, velocity: f32) {
    let phase = match phase {
        0 => Touch::Start,
        1 => Touch::Move,
        2 => Touch::End,
        _ => Touch::Cancel,
    };
    update(|window, cx| tcode_ui::update_edge_back(phase, travel, velocity, window, cx));
}
