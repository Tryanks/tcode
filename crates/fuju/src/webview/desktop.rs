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

    #[cfg(target_vendor = "apple")]
    fn place(self, page: &WebView) -> Result<(), String> {
        // Wry rounds macOS sizes to whole points and its iOS set_bounds
        // is a no-op. Position WKWebView directly in parent coordinates.
        #[cfg(target_os = "ios")]
        use wry::WebViewExtIOS;
        #[cfg(target_os = "macos")]
        use wry::WebViewExtMacOS;
        let view = page.webview();
        let scale = f64::from(self.scale);
        let mut frame = view.frame();
        frame.origin.x = f64::from(self.left) / scale;
        frame.origin.y = f64::from(self.top) / scale;
        frame.size.width = f64::from(self.right - self.left) / scale;
        frame.size.height = f64::from(self.bottom - self.top) / scale;
        #[cfg(target_os = "macos")]
        // SAFETY: sync runs on the AppKit thread with the parent window
        // borrowed and its content view alive until after the child is dropped.
        if let Some(parent) = unsafe { view.superview() }
            && !parent.isFlipped()
        {
            frame.origin.y = parent.bounds().size.height - f64::from(self.bottom) / scale;
        }
        #[cfg(target_os = "ios")]
        {
            let mut mask = view.autoresizingMask();
            mask.0 = 0;
            view.setAutoresizingMask(mask);
        }
        view.setFrame(frame);
        Ok(())
    }

    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    fn place(self, page: &WebView) -> Result<(), String> {
        page.set_bounds(self.native()).map_err(|e| e.to_string())
    }
}

pub(super) struct Page {
    pub(super) engine: WebView,
    #[cfg(target_os = "linux")]
    pub(super) host: super::linux::Host,
    ready: Arc<AtomicBool>,
    source: Source,
    bounds: Option<Bounds>,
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
            builder = configure(builder);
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
            engine,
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
        #[cfg(not(target_os = "linux"))]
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
