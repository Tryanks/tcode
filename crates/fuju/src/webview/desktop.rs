use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use wry::{WebView, WebViewBuilder};

impl Bounds {
    fn native(self) -> wry::Rect {
        use wry::dpi::{PhysicalPosition, PhysicalSize};
        wry::Rect {
            position: PhysicalPosition::new(self.left, self.top).into(),
            size: PhysicalSize::new(
                self.right.abs_diff(self.left),
                self.bottom.abs_diff(self.top),
            )
            .into(),
        }
    }

    #[cfg(target_os = "windows")]
    fn place(self, page: &WebView) -> Result<(), String> {
        use wry::WebViewExtWindows;
        page.set_bounds(self.native()).map_err(|e| e.to_string())?;
        self.clip_window(page.hwnd())
    }

    #[cfg(target_os = "windows")]
    fn clip_window(self, hwnd: windows::Win32::Foundation::HWND) -> Result<(), String> {
        use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
        let [l, t, r, b] = self.viewport;
        let partial = self.viewport != [self.left, self.top, self.right, self.bottom];
        // Clip the child HWND, leaving the WebView2 document at full size.
        // SetWindowRgn takes ownership of a region only on success.
        unsafe {
            let region = if partial {
                let rect = CreateRectRgn(
                    l.saturating_sub(self.left),
                    t.saturating_sub(self.top),
                    r.saturating_sub(self.left),
                    b.saturating_sub(self.top),
                );
                if rect.is_invalid() {
                    return Err("Cannot allocate a browser clipping region".into());
                }
                Some(rect)
            } else {
                None
            };
            if SetWindowRgn(hwnd, region, true) == 0 {
                if let Some(rect) = region {
                    let _ = DeleteObject(rect.into());
                }
                return Err("Cannot clip the browser window".into());
            }
        }
        Ok(())
    }
}

#[cfg(target_vendor = "apple")]
mod apple {
    use super::*;
    #[cfg(target_os = "ios")]
    use wry::WebViewExtIOS;
    #[cfg(target_os = "macos")]
    use wry::WebViewExtMacOS;

    unsafe extern "C" {
        fn fj_web_place(view: *const std::ffi::c_void, edges: *const i32, scale: f64) -> bool;
        fn fj_web_detach(view: *const std::ffi::c_void);
    }

    impl Page {
        pub(super) fn place(&self, bounds: Option<Bounds>) -> Result<(), String> {
            let view = self.engine.webview();
            let edges = bounds.map(|b| {
                let [l, t, r, bottom] = b.viewport;
                [b.left, b.top, b.right, b.bottom, l, t, r, bottom]
            });
            let ptr = edges.as_ref().map_or(std::ptr::null(), |e| e.as_ptr());
            let scale = f64::from(bounds.map_or(1., |b| b.scale));
            // Both view and coordinates stay borrowed on UIKit/AppKit's
            // main thread for the duration of this call. Null hides the host.
            if unsafe { fj_web_place(std::ptr::from_ref(&*view).cast(), ptr, scale) } {
                Ok(())
            } else {
                Err("Cannot place the browser view".into())
            }
        }
    }

    impl Drop for Page {
        fn drop(&mut self) {
            let view = self.engine.webview();
            // Remove the clipping parent before Wry drops its child.
            unsafe { fj_web_detach(std::ptr::from_ref(&*view).cast()) };
        }
    }
}

pub(super) struct Page {
    pub(super) engine: Rc<WebView>,
    #[cfg(target_os = "linux")]
    pub(super) host: super::linux::Host,
    ready: Arc<AtomicBool>,
    source: Source,
    bounds: Option<Bounds>,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl Drop for Page {
    fn drop(&mut self) {
        if Rc::strong_count(&self.engine) > 1 {
            #[cfg(target_os = "windows")]
            let _ = self.engine.set_visible(false);
            #[cfg(target_os = "linux")]
            self.host.detach(&self.engine);
        }
    }
}

impl Page {
    pub(super) fn open(window: &Window, bounds: Bounds, req: &Request) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        super::linux::prepare(window)?;
        let source = &req.source;
        let events = &req.listeners;
        let ready = Arc::new(AtomicBool::new(false));
        let state = ready.clone();
        let navigation = events.clone();
        let popup = events.clone();
        let download = events.clone();
        let mut builder = WebViewBuilder::new()
            .with_visible(false)
            .with_focused(false)
            .with_devtools(false)
            .with_bounds(bounds.native())
            .with_navigation_handler(move |url| {
                if navigable(&url) {
                    return true;
                }
                navigation.emit(WebEvent::Blocked(url));
                false
            })
            .with_new_window_req_handler(move |url, _| {
                popup.emit(WebEvent::Blocked(url));
                wry::NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, _| {
                download.emit(WebEvent::Blocked(url));
                false
            });
        if let Some(agent) = &req.options.user_agent {
            builder = builder.with_user_agent(agent);
        }
        if !req.options.initialization_script.is_empty() {
            builder = builder.with_initialization_script(&req.options.initialization_script);
        }
        if !events.0.is_empty() {
            let title = events.clone();
            let load = events.clone();
            let message = events.clone();
            builder = builder
                .with_document_title_changed_handler(move |s| title.emit(WebEvent::Title(s)))
                .with_on_page_load_handler(move |event, url| {
                    state.store(
                        matches!(event, wry::PageLoadEvent::Finished),
                        Ordering::Release,
                    );
                    load.emit(match event {
                        wry::PageLoadEvent::Started => WebEvent::Started(url),
                        wry::PageLoadEvent::Finished => WebEvent::Finished(url),
                    })
                })
                .with_ipc_handler(move |request| {
                    message.emit(WebEvent::Message {
                        url: request.uri().to_string(),
                        text: request.into_body(),
                    })
                });
        }
        if let Some(configure) = &req.configure {
            builder = configure(builder)?;
        }
        builder = match source {
            Source::Url(url) => builder.with_url(url.as_ref()),
            Source::Html(html) => builder.with_html(html.as_ref()),
        };
        #[cfg(target_os = "linux")]
        let (engine, host) = super::linux::Host::create(window, req, builder, bounds)?;
        #[cfg(not(target_os = "linux"))]
        let engine = builder.build_as_child(window).map_err(|e| e.to_string())?;
        Ok(Self {
            engine: Rc::new(engine),
            #[cfg(target_os = "linux")]
            host,
            ready,
            source: source.clone(),
            bounds: None,
        })
    }

    pub(super) fn show(&mut self, bounds: Option<Bounds>) -> Result<(), String> {
        if self.bounds == bounds {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        self.host.show(&self.engine, bounds);
        #[cfg(target_vendor = "apple")]
        self.place(bounds)?;
        #[cfg(target_os = "windows")]
        if let Some(b) = bounds {
            b.place(&self.engine)?;
            if self.bounds.is_none() {
                self.engine.set_visible(true).map_err(|e| e.to_string())?
            }
        } else {
            self.engine.set_visible(false).map_err(|e| e.to_string())?;
            let _ = self.engine.focus_parent();
        }
        self.bounds = bounds;
        Ok(())
    }

    pub(super) fn navigate(&mut self, source: &Source) -> Result<(), String> {
        if self.source != *source {
            #[cfg(target_os = "linux")]
            self.host.navigate();
            self.ready.store(false, Ordering::Release);
            match source {
                Source::Url(url) => self.engine.load_url(url),
                Source::Html(html) => self.engine.load_html(html),
            }
            .map_err(|e| e.to_string())?;
            self.source = source.clone();
        }
        Ok(())
    }

    pub(super) fn command(&self, command: &Command, events: &Listeners) -> Result<(), String> {
        match command {
            Command::Back => self.engine.go_back(),
            Command::Forward => self.engine.go_forward(),
            Command::Reload => self.engine.reload(),
            Command::Stop => return super::snapshot::stop(&self.engine),
            Command::Focus(true) if self.bounds.is_some() => self.engine.focus(),
            Command::Focus(_) => self.engine.focus_parent(),
            Command::Zoom(v) if v.is_finite() && *v > 0. => self.engine.zoom(*v),
            Command::Zoom(_) => return Err("Invalid page zoom".into()),
            Command::Run(js) => self.engine.evaluate_script(js),
            Command::Evaluate(..) | Command::Capture(..) if !self.ready.load(Ordering::Acquire) => {
                return Err("The document is not ready".into());
            }
            &Command::Capture(request) => {
                return super::snapshot::capture(&self.engine, request, events.clone());
            }
            Command::Evaluate(request, js) => {
                let events = events.clone();
                let id = *request;
                self.engine
                    .evaluate_script_with_callback(&expression(js), move |s| {
                        evaluated(&events, id, &s);
                    })
            }
            Command::Message { target, text } => {
                let js = message(target, text);
                self.engine.evaluate_script(&js)
            }
        }
        .map_err(|e| e.to_string())
    }
}

#[cfg(all(test, target_os = "windows"))]
#[test]
fn a_moving_child_clips_in_local_pixels_then_releases_the_region() {
    use windows::{
        Win32::{
            Foundation::RECT,
            Graphics::Gdi::{GetWindowRgnBox, SIMPLEREGION},
            UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
        },
        core::w,
    };
    // A hidden window exercises the region used on the WebView2 child.
    unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            320,
            200,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut bounds = Bounds::new(Rect::new(-10., 20., 160., 100.), 2.);
        let mut region = RECT::default();
        bounds.viewport = [40, 54, 230, 132];
        bounds.clip_window(hwnd).unwrap();
        assert_eq!(GetWindowRgnBox(hwnd, &mut region), SIMPLEREGION);
        assert_eq!(
            (region.left, region.top, region.right, region.bottom),
            (60, 14, 250, 92)
        );
        Bounds::new(Rect::new(0., 0., 160., 100.), 2.)
            .clip_window(hwnd)
            .unwrap();
        let result = GetWindowRgnBox(hwnd, &mut region);
        DestroyWindow(hwnd).unwrap();
        assert_eq!(result.0, 0);
    }
}
