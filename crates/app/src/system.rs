use std::{cell::OnceCell, io, path::PathBuf, rc::Rc};

use fuju::native::winit::{
    dpi::LogicalSize,
    window::{Window, WindowAttributes},
};
use tcode_ui::session::{ClientUi, SystemRequest};

#[cfg_attr(target_os = "macos", path = "system/macos.rs")]
#[cfg_attr(target_os = "linux", path = "system/linux.rs")]
#[cfg_attr(windows, path = "system/windows.rs")]
mod platform;

enum Action {
    Open(String),
    #[cfg(target_os = "macos")]
    Show,
    #[cfg(target_os = "macos")]
    Quit,
}

#[derive(Clone, Default)]
pub(crate) struct Services(Rc<OnceCell<platform::Integration>>);

impl Services {
    pub(crate) fn install(&self, window: &Window, cx: &mut ClientUi) {
        let (events, actions) = async_channel::unbounded();
        self.0
            .get_or_init(|| platform::Integration::install(window, events));
        cx.spawn(async move |cx| {
            while let Ok(action) = actions.recv().await {
                cx.update(|cx| match action {
                    Action::Open(tag) => {
                        crate::MainWindow::show(cx);
                        cx.defer(move |cx| cx.notification_clicked(&tag));
                    }
                    #[cfg(target_os = "macos")]
                    Action::Show => crate::MainWindow::show(cx),
                    #[cfg(target_os = "macos")]
                    Action::Quit => crate::request_quit(cx),
                });
            }
        })
        .detach();
    }

    pub(crate) fn send(&self, request: SystemRequest) {
        let result = match request {
            SystemRequest::Url(url) => open::that_detached(url),
            SystemRequest::Open(path) => open::that_detached(path),
            SystemRequest::Reveal(path) => platform::reveal(&path),
            SystemRequest::Bell => return platform::bell(),
            SystemRequest::Notify(notification) => {
                if let Some(desktop) = self.0.get() {
                    desktop.notify(notification);
                }
                return;
            }
            SystemRequest::Withdraw(tag) => {
                if let Some(desktop) = self.0.get() {
                    desktop.withdraw(&tag);
                }
                return;
            }
        };
        if let Err(error) = result {
            log::error!("could not open the requested location: {error}");
        }
    }
}

pub(crate) fn accessory(enabled: bool) {
    #[cfg(target_os = "macos")]
    platform::accessory(enabled);
    #[cfg(not(target_os = "macos"))]
    let _ = enabled;
}

pub(crate) fn restart(path: PathBuf) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if path.extension().is_some_and(|ext| ext == "app") {
        return tcode_services::process::command("/usr/bin/open")
            .arg("-n")
            .arg(path)
            .spawn()
            .map(drop);
    }
    tcode_services::process::command(path).spawn().map(drop)
}

pub(crate) fn attributes(
    size: Option<(u32, u32)>,
    maximized: bool,
    glass: bool,
) -> WindowAttributes {
    let (w, h) = size.unwrap_or((tcode_ui::DEFAULT_WINDOW_WIDTH as u32, 800));
    let attrs = Window::default_attributes()
        .with_visible(false)
        .with_min_inner_size(LogicalSize::new(360., 480.))
        .with_inner_size(LogicalSize::new(w.max(360), h.max(480)))
        .with_maximized(maximized)
        .with_transparent(glass);
    #[cfg(target_os = "macos")]
    {
        use fuju::native::winit::platform::macos::WindowAttributesExtMacOS as _;
        attrs
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
    }
    #[cfg(windows)]
    {
        use fuju::native::winit::{
            platform::windows::{IconExtWindows as _, WindowAttributesExtWindows as _},
            window::Icon,
        };
        let icon = Icon::from_resource(1, None).ok();
        attrs
            .with_decorations(false)
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
    }
    #[cfg(target_os = "linux")]
    {
        use fuju::native::winit::platform::{
            wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11,
        };
        let attrs = WindowAttributesExtX11::with_name(attrs, crate::APP_ID, "Tcode");
        WindowAttributesExtWayland::with_name(attrs, crate::APP_ID, "Tcode").with_blur(glass)
    }
}

pub(crate) fn fonts() -> io::Result<Vec<fuju::Typeface>> {
    #[cfg(target_os = "linux")]
    {
        use tcode_ui::assets::{
            DM_SANS, LILEX_BOLD, LILEX_BOLD_ITALIC, LILEX_ITALIC, LILEX_REGULAR,
        };
        [
            DM_SANS,
            LILEX_REGULAR,
            LILEX_BOLD,
            LILEX_ITALIC,
            LILEX_BOLD_ITALIC,
        ]
        .into_iter()
        .map(fuju::Typeface::parse)
        .collect()
    }
    #[cfg(not(target_os = "linux"))]
    Ok(Vec::new())
}
