//! Native child web views. The `webview` feature adds these methods to
//! [Ui] and [View]. A host owns one [WebViews] for the lifetime of its window.
//! Native overlays need an axis-aligned rectangular viewport. On Wayland,
//! WebKit frames go through the ordinary clip, transform and opacity stack.
#[cfg(target_os = "android")]
use crate::native::Window;
use crate::{Addr, App, Cx, Gone, NodeId, Rect, Role, TextInput, Ui, View};
use std::{collections::HashMap, rc::Rc, sync::Arc};
#[cfg(not(target_os = "android"))]
use winit::window::Window;
#[cfg(not(target_os = "android"))]
pub use wry;
#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(target_os = "android")]
use android::Page;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "android"))]
mod snapshot;
#[cfg(not(target_os = "android"))]
use desktop::Page;

#[cfg(not(target_os = "android"))]
type Configure =
    Rc<dyn for<'a> Fn(wry::WebViewBuilder<'a>) -> Result<wry::WebViewBuilder<'a>, String>>;
#[cfg(not(target_os = "android"))]
type Opened = Rc<dyn Fn(Result<Rc<wry::WebView>, String>)>;

/// Options applied before the first navigation. A hidden size permits
/// loading a background page before it has a visible layout rectangle.
#[derive(Default, Clone)]
pub struct WebOptions {
    pub initialization_script: String,
    pub user_agent: Option<String>,
    /// On Linux, draw WebKit into this node. Always enabled on Wayland.
    pub composited: bool,
    pub hidden_size: Option<crate::Size>,
}

/// Native callbacks enter the UI event queue. Treat page messages and
/// reported URLs as untrusted input, including messages from subframes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WebEvent {
    Started(String),
    Finished(String),
    Title(String),
    /// A synchronous JavaScript expression returned a JSON value or threw.
    Evaluated {
        request: u64,
        result: Result<serde_json::Value, String>,
    },
    /// A PNG of the visible viewport in the browser engine.
    Captured {
        request: u64,
        result: Result<Arc<[u8]>, String>,
    },
    Message {
        url: String,
        text: String,
    },
    /// An attempted popup, download or unsupported navigation.
    Blocked(String),
    /// Failure to create, position, or send a command to the engine.
    Error(String),
}

enum Command {
    Back,
    Forward,
    Reload,
    Stop,
    Focus(bool),
    Zoom(f64),
    Run(String),
    Evaluate(u64, String),
    Capture(u64),
    Message { target: String, text: String },
}

/// A weak, thread-safe command address. Commands run after the next UI flush.
/// [Gone] means the original node's scope has closed.
#[derive(Clone)]
pub struct WebViewHandle(Addr<Command>);

fn message(target: &str, text: &str) -> String {
    format!(
        "window.postMessage({}, {})",
        serde_json::Value::String(text.to_owned()),
        serde_json::Value::String(target.to_owned())
    )
}

impl Command {
    fn failed(self, events: &Listeners, error: String) {
        events.emit(match self {
            Self::Capture(request) => WebEvent::Captured {
                request,
                result: Err(error),
            },
            Self::Evaluate(request, _) => WebEvent::Evaluated {
                request,
                result: Err(error),
            },
            _ => WebEvent::Error(error),
        });
    }
}

fn expression(js: &str) -> String {
    format!(
        r#"(() => {{ try {{
        const v = ({js}
        );
        if (v && typeof v.then === "function") throw new Error("Expected a synchronous expression");
        return JSON.stringify({{ok:true,value:v ?? null}});
    }} catch (e) {{return JSON.stringify({{ok:false,error:String(e)}});}} }})()"#
    )
}

fn evaluated(events: &Listeners, request: u64, response: &str) {
    let result = (|| {
        // All engines serialize a JavaScript string once. Its contents
        // distinguish null from a script failure and retain error text.
        let json: String =
            serde_json::from_str(response).map_err(|_| "No script result".to_owned())?;
        let mut object: serde_json::Value =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;
        match object["ok"].as_bool() {
            Some(true) if object.get("value").is_some() => Ok(object["value"].take()),
            Some(false) => Err(object["error"]
                .as_str()
                .unwrap_or("Script error")
                .to_owned()),
            _ => Err("Expression did not produce a JSON value".to_owned()),
        }
    })();
    events.emit(WebEvent::Evaluated { request, result });
}

impl WebViewHandle {
    fn send(&self, command: Command) -> Result<(), Gone> {
        self.0.send(command).map_err(|_| Gone)
    }
    pub fn back(&self) -> Result<(), Gone> {
        self.send(Command::Back)
    }
    pub fn forward(&self) -> Result<(), Gone> {
        self.send(Command::Forward)
    }
    pub fn reload(&self) -> Result<(), Gone> {
        self.send(Command::Reload)
    }
    pub fn stop(&self) -> Result<(), Gone> {
        self.send(Command::Stop)
    }
    /// Give keyboard input to the page or return it to the parent.
    pub fn focus(&self, page: bool) -> Result<(), Gone> {
        self.send(Command::Focus(page))
    }
    pub fn zoom(&self, factor: f64) -> Result<(), Gone> {
        self.send(Command::Zoom(factor))
    }
    /// Run trusted application code in the current document.
    pub fn run(&self, script: impl Into<String>) -> Result<(), Gone> {
        self.send(Command::Run(script.into()))
    }
    /// Evaluate a synchronous expression after Finished. The event carries
    /// this request number. Use post_message for asynchronous page code.
    pub fn evaluate(&self, request: u64, expression: impl Into<String>) -> Result<(), Gone> {
        self.send(Command::Evaluate(request, expression.into()))
    }
    pub fn capture(&self, request: u64) -> Result<(), Gone> {
        self.send(Command::Capture(request))
    }
    /// Sends a string using `window.postMessage`. Supply the destination
    /// origin explicitly. The page receives a standard `message` event.
    pub fn post_message(
        &self,
        target_origin: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<(), Gone> {
        self.send(Command::Message {
            target: target_origin.into(),
            text: text.into(),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Url(Rc<str>),
    Html(Rc<str>),
}

#[derive(Clone, Default)]
struct Listeners(Arc<Vec<Addr<WebEvent>>>);
impl Listeners {
    fn emit(&self, event: WebEvent) {
        for listener in &*self.0 {
            let _ = listener.send(event.clone());
        }
    }
}

pub(crate) struct Mount {
    source: Source,
    options: Rc<WebOptions>,
    #[cfg(not(target_os = "android"))]
    configure: Option<Configure>,
    #[cfg(not(target_os = "android"))]
    opened: Option<Opened>,
    #[cfg(target_os = "linux")]
    link: linux::Link,
    listeners: Listeners,
    handle: WebViewHandle,
    commands: Vec<Command>,
}

impl Ui<'_> {
    /// Navigates when the bound HTTP(S) URL changes. Use a size modifier
    /// or [View::grow] to give the page space.
    pub fn webview(&mut self, url: impl TextInput) -> View<'_> {
        self.webview_source(url, Source::Url)
    }

    /// Displays an HTML document. Updating the input replaces the document.
    pub fn webview_html(&mut self, html: impl TextInput) -> View<'_> {
        self.webview_source(html, Source::Html)
    }

    fn webview_source(&mut self, source: impl TextInput, make: fn(Rc<str>) -> Source) -> View<'_> {
        #[cfg(target_os = "linux")]
        let (view, link) = linux::Link::mount(self);
        #[cfg(not(target_os = "linux"))]
        let view = self.add().role(Role::Document);
        let id = view.id;
        let weak = Rc::downgrade(&view.tree);
        #[cfg(target_os = "linux")]
        let target = view.target();
        let tx = view.rt.inbox(view.scope, move |_cx, command| {
            let Some(tree) = weak.upgrade() else { return };
            let mut tree = tree.borrow_mut();
            if let Some(mount) = tree.nodes.get_mut(id).and_then(|n| n.webview.as_mut()) {
                #[cfg(target_os = "linux")]
                if let Command::Focus(focus) = command {
                    if focus {
                        target.focus(_cx)
                    } else {
                        target.blur(_cx)
                    }
                }
                mount.commands.push(command);
                tree.change(id, false);
            }
        });
        view.tree.borrow_mut().nodes[id].webview = Some(Mount {
            source: Source::Url("about:blank".into()),
            options: Default::default(),
            #[cfg(not(target_os = "android"))]
            configure: None,
            #[cfg(not(target_os = "android"))]
            opened: None,
            #[cfg(target_os = "linux")]
            link,
            listeners: Listeners::default(),
            handle: WebViewHandle(tx),
            commands: Vec::new(),
        });
        let tree = view.tree.clone();
        view.rt.bind_text(view.scope, source, move |value| {
            let mut tree = tree.borrow_mut();
            if let Some(mount) = tree.nodes.get_mut(id).and_then(|n| n.webview.as_mut()) {
                let next = make(value.into());
                if next != mount.source {
                    mount.source = next;
                    tree.change(id, false);
                }
            }
        });
        view
    }
}

impl View<'_> {
    /// Set the initial browser options on a view created by [Ui::webview]. Panics on other
    /// views.
    pub fn web_options(self, options: WebOptions) -> Self {
        self.tree.borrow_mut().nodes[self.id]
            .webview
            .as_mut()
            .expect("expected a web view")
            .options = Rc::new(options);
        self
    }
    /// Customize the system browser builder before loading the first document.
    /// A replacement handler assumes responsibility for that event.
    #[cfg(not(target_os = "android"))]
    pub fn configure_webview(
        self,
        f: impl for<'a> Fn(wry::WebViewBuilder<'a>) -> wry::WebViewBuilder<'a> + 'static,
    ) -> Self {
        self.try_configure_webview(move |builder| Ok(f(builder)))
    }

    /// Configure the engine before the initial navigation. Returning an
    /// error prevents creation. The same source is not retried every frame.
    #[cfg(not(target_os = "android"))]
    pub fn try_configure_webview(
        self,
        f: impl for<'a> Fn(wry::WebViewBuilder<'a>) -> Result<wry::WebViewBuilder<'a>, String> + 'static,
    ) -> Self {
        self.tree.borrow_mut().nodes[self.id]
            .webview
            .as_mut()
            .expect("expected a web view")
            .configure = Some(Rc::new(f));
        self
    }

    /// Receive the result of each engine creation attempt on the window
    /// thread. An engine can exist before navigation finishes. Drop shared
    /// references when the view leaves the window.
    #[cfg(not(target_os = "android"))]
    pub fn on_webview_opened(
        self,
        receive: impl Fn(Result<Rc<wry::WebView>, String>) + 'static,
    ) -> Self {
        self.tree.borrow_mut().nodes[self.id]
            .webview
            .as_mut()
            .expect("expected a web view")
            .opened = Some(Rc::new(receive));
        self
    }

    /// Subscribes to page events. Registering the first listener also enables
    /// the page's `window.ipc.postMessage(string)` bridge.
    pub fn on_web_event(self, receive: impl FnMut(&mut Cx, WebEvent) + 'static) -> Self {
        let tx = self.rt.inbox(self.scope, receive);
        let mut tree = self.tree.borrow_mut();
        let mount = tree.nodes[self.id]
            .webview
            .as_mut()
            .expect("expected a web view");
        Arc::make_mut(&mut mount.listeners.0).push(tx);
        drop(tree);
        self
    }

    /// Get a handle for controlling the embedded browser. Panics if this view has no WebView.
    pub fn webview_handle(&self) -> WebViewHandle {
        self.tree.borrow().nodes[self.id]
            .webview
            .as_ref()
            .expect("expected a web view")
            .handle
            .clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    scale: f32,
    /// Visible device-pixel edges, relative to the window, before converting
    /// to the browser child's coordinates.
    viewport: [i32; 4],
}

impl Bounds {
    fn new(bounds: Rect, scale: f32) -> Self {
        // Child surfaces are rasterized by the OS. Snap the edges separately
        // so two adjacent rectangles have exactly one common boundary.
        let left = (bounds.x * scale).round() as i32;
        let top = (bounds.y * scale).round() as i32;
        let right = (bounds.right() * scale).round() as i32;
        let bottom = (bounds.bottom() * scale).round() as i32;
        Self {
            left,
            top,
            right,
            bottom,
            scale,
            viewport: [left, top, right, bottom],
        }
    }
}

struct Request {
    id: NodeId,
    source: Source,
    options: Rc<WebOptions>,
    #[cfg(not(target_os = "android"))]
    configure: Option<Configure>,
    #[cfg(not(target_os = "android"))]
    opened: Option<Opened>,
    #[cfg(target_os = "linux")]
    link: linux::Link,
    listeners: Listeners,
    scale: f32,
    bounds: Option<Bounds>,
    #[cfg(target_os = "linux")]
    frame_bounds: Option<Bounds>,
    commands: Vec<Command>,
}

impl Request {
    fn fail_commands(&mut self, error: &str) {
        for command in self.commands.drain(..) {
            command.failed(&self.listeners, error.to_string())
        }
    }
}

/// Snapshot everything before calling a browser. Native dispatch may pump a
/// platform message loop and must never share a borrow of the mounted tree.
fn requests(app: &App) -> Vec<Request> {
    let mut tree = app.tree.borrow_mut();
    let tree = &mut *tree;
    let mut result = Vec::new();
    // Popups are placed last. The native child sits above everything drawn
    // by the renderer, so restrict it to the topmost popup's subtree.
    let first = tree
        .order
        .iter()
        .rposition(|id| tree.nodes[*id].overlay.is_some())
        .unwrap_or(0);
    for (id, n) in tree.nodes.iter_mut() {
        let Some(mount) = n.webview.as_mut() else {
            continue;
        };
        let mut b = Bounds::new(n.bounds, app.scale());
        let viewport = Bounds::new(n.viewport, app.scale());
        b.viewport = viewport.viewport;
        let visible = n.effective_enabled
            && n.effective_opacity == 1.
            && !n.viewport.is_empty()
            && b.right > b.left
            && b.bottom > b.top
            && n.world.b == 0.
            && n.world.c == 0.
            && n.world.a > 0.
            && n.world.d > 0.
            && n.clips.iter().all(|shape| {
                let r = n.viewport;
                let right = r.right().next_down();
                let bottom = r.bottom().next_down();
                [
                    r.origin(),
                    crate::Point::new(right, r.y),
                    crate::Point::new(r.x, bottom),
                    crate::Point::new(right, bottom),
                ]
                .into_iter()
                .all(|p| shape.contains(p))
            })
            && viewport.right > viewport.left
            && viewport.bottom > viewport.top
            && tree.order[first..].contains(&id);
        result.push(Request {
            id,
            source: mount.source.clone(),
            options: mount.options.clone(),
            #[cfg(not(target_os = "android"))]
            configure: mount.configure.clone(),
            #[cfg(not(target_os = "android"))]
            opened: mount.opened.clone(),
            scale: app.scale(),
            listeners: mount.listeners.clone(),
            bounds: visible.then_some(b),
            #[cfg(target_os = "linux")]
            link: mount.link.clone(),
            #[cfg(target_os = "linux")]
            frame_bounds: {
                let size = mount.link.size.get();
                let b = Bounds::new(size.into(), app.scale());
                (!n.viewport.is_empty()
                    && n.effective_opacity > 0.
                    && b.right > b.left
                    && b.bottom > b.top
                    && tree.order.contains(&id))
                .then_some(b)
            },
            commands: std::mem::take(&mut mount.commands),
        });
    }
    result
}

fn navigable(url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    url.parse::<http::Uri>().is_ok_and(|uri| {
        matches!(uri.scheme_str(), Some("https" | "http"))
            && uri.host().is_some_and(|host| !host.is_empty())
    })
}

/// Per-window native page owner. Drop this before destroying its window.
/// The built-in host manages these calls automatically.
#[derive(Default)]
pub struct WebViews {
    pages: HashMap<NodeId, Page>,
    #[cfg(target_os = "android")]
    activity: Option<android_activity::AndroidApp>,
    failed: HashMap<NodeId, Source>,
}

impl WebViews {
    /// Bind the live NativeActivity before syncing. The built-in host does this
    /// at surface creation. Pages close before the activity is replaced.
    #[cfg(target_os = "android")]
    pub fn set_activity(&mut self, activity: &android_activity::AndroidApp) {
        if self.activity.as_ref() != Some(activity) {
            self.clear();
            self.activity = Some(activity.clone());
        }
    }
    /// Pause the pages when releasing the Android surface. Resume them
    /// when the same Activity has a new drawing surface.
    #[cfg(target_os = "android")]
    pub fn pause(&mut self, paused: bool) -> Result<(), String> {
        for page in self.pages.values_mut() {
            page.pause(paused)?;
        }
        Ok(())
    }
    /// A JNI global reference to the Android peer for a mounted page.
    /// Its Java methods enqueue work on the Activity's main thread.
    #[cfg(target_os = "android")]
    pub fn android_peer(&self, id: NodeId) -> Option<&jni::objects::GlobalRef> {
        self.pages.get(&id).map(|p| &p.peer)
    }

    /// A mounted browser borrowed on its owning UI thread. The reference
    /// expires at the next synchronization or when the window closes.
    #[cfg(not(target_os = "android"))]
    pub fn engine(&self, id: NodeId) -> Option<&wry::WebView> {
        self.pages.get(&id).map(|p| p.engine.as_ref())
    }

    /// Synchronizes the engines to the last layout, after painting.
    pub fn sync(&mut self, window: &Window, app: &App) -> Result<(), String> {
        let mounts = requests(app);
        self.pages
            .retain(|id, _| mounts.iter().any(|r| r.id == *id));
        self.failed
            .retain(|id, old| mounts.iter().any(|r| r.id == *id && r.source == *old));
        for mut req in mounts {
            if self.failed.contains_key(&req.id) {
                req.fail_commands("The web view is unavailable");
                continue;
            }
            #[cfg(not(target_os = "android"))]
            let opening = req
                .opened
                .as_ref()
                .filter(|_| !self.pages.contains_key(&req.id))
                .cloned();
            if let Err(error) = self.apply(window, &mut req) {
                req.fail_commands(&error);
                self.pages.remove(&req.id);
                self.failed.insert(req.id, req.source);
                let handled = !req.listeners.0.is_empty();
                #[cfg(not(target_os = "android"))]
                let handled = if let Some(receive) = opening {
                    receive(Err(error.clone()));
                    true
                } else {
                    handled
                };
                if !handled {
                    return Err(error);
                }
                req.listeners.emit(WebEvent::Error(error));
            } else {
                #[cfg(not(target_os = "android"))]
                if let Some(receive) = opening {
                    if let Some(page) = self.pages.get(&req.id) {
                        receive(Ok(page.engine.clone()));
                    } else if self.failed.contains_key(&req.id) {
                        receive(Err("Navigation was blocked".into()));
                    }
                    // An unplaced view without a hidden size is still pending.
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, window: &Window, req: &mut Request) -> Result<(), String> {
        if let Source::Url(url) = &req.source
            && !navigable(url)
        {
            self.pages.remove(&req.id);
            self.failed.insert(req.id, req.source.clone());
            req.listeners.emit(WebEvent::Blocked(url.to_string()));
            req.fail_commands("Navigation was blocked");
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if linux::composited(window, req) {
            req.bounds = req.frame_bounds;
        }
        let page = match self.pages.entry(req.id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let pending = req
                    .options
                    .hidden_size
                    .filter(|s| {
                        s.width.is_finite() && s.height.is_finite() && s.width > 0. && s.height > 0.
                    })
                    .map(|size| Bounds::new(size.into(), req.scale));
                let Some(bounds) = req.bounds.or(pending) else {
                    req.fail_commands("The web view has not opened");
                    return Ok(());
                };
                #[cfg(target_os = "android")]
                let page = {
                    let _ = window;
                    Page::open(
                        self.activity
                            .as_ref()
                            .ok_or("An Android activity is required")?,
                        bounds,
                        req,
                    )?
                };
                #[cfg(not(target_os = "android"))]
                let page = Page::open(window, bounds, req)?;
                entry.insert(page)
            }
        };
        if req.bounds.is_none() {
            page.show(None)?
        }
        page.navigate(&req.source)?;
        page.show(req.bounds)?;
        for command in req.commands.drain(..) {
            if let Err(error) = page.command(&command, &req.listeners) {
                command.failed(&req.listeners, error)
            }
        }
        Ok(())
    }

    /// Closes all pages, e.g. on window teardown.
    pub fn clear(&mut self) {
        self.pages.clear();
        self.failed.clear();
    }

    /// Drives the GTK loop on Linux. When true, arrange another wakeup.
    #[cfg(target_os = "linux")]
    pub fn pump(&mut self) -> bool {
        if self.pages.is_empty() {
            return false;
        }
        for _ in 0..64 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
        for p in self.pages.values() {
            p.host.pump(&p.engine);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Point, Size};
    use std::cell::RefCell;

    #[test]
    fn rejected_commands_keep_their_request_identity() {
        let mut address = None;
        let results = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(|ui| {
            let results = results.clone();
            let page = ui.webview_html("document").on_web_event(move |_, event| {
                results.borrow_mut().push(event);
            });
            address = Some(page.webview_handle());
        });
        let page = address.unwrap();
        page.capture(8).unwrap();
        page.evaluate(5, "document.title").unwrap();
        app.flush();
        let mut request = requests(&app).remove(0);
        request.fail_commands("unavailable");
        app.flush();
        assert_eq!(
            *results.borrow(),
            [
                WebEvent::Captured {
                    request: 8,
                    result: Err("unavailable".into())
                },
                WebEvent::Evaluated {
                    request: 5,
                    result: Err("unavailable".into())
                },
            ]
        );
    }

    #[test]
    fn native_children_follow_rendered_edges_and_ancestor_visibility() {
        let mut visible = None;
        let mut app = App::new(|ui| {
            let shown = ui.state(true);
            visible = Some(shown);
            ui.column(|ui| {
                ui.webview_html("<p>Page</p>").size(99.7, 58.5);
            })
            .position(Point::new(20.31, 6.7))
            .visible(shown);
        });
        app.resize(Size::new(150., 80.), 2.);
        app.flush();
        let b = requests(&app)[0].bounds.unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (41, 13, 240, 130));
        app.update(|cx| {
            visible.unwrap().set(cx, false);
        });
        assert!(requests(&app)[0].bounds.is_none());
        app.update(|cx| {
            visible.unwrap().set(cx, true);
        });
        app.resize(Size::new(100., 80.), 2.);
        app.flush();
        let cropped = requests(&app)[0].bounds.unwrap();
        assert_eq!(cropped.viewport, [41, 13, 200, 130]);
        assert_eq!(
            (cropped.left, cropped.top, cropped.right, cropped.bottom),
            (41, 13, 240, 130)
        );
        app.resize(Size::new(16., 80.), 2.);
        app.flush();
        assert!(requests(&app)[0].bounds.is_none());
        app.resize(Size::new(150., 80.), 2.);
        app.flush();
        assert_eq!(requests(&app)[0].bounds.unwrap(), b);
    }

    #[test]
    fn a_modal_popup_hides_the_page_behind_it_without_hiding_its_own() {
        let mut modal = None;
        let mut app = App::new(|ui| {
            let open = ui.state(false);
            modal = Some(open);
            ui.webview_html("base").grow().test_id("base");
            ui.popup(open, None, |ui| {
                ui.webview_html("popup").size(80., 60.).test_id("popup");
            });
        });
        app.flush();
        let base = app.find("base").unwrap();
        assert!(requests(&app)[0].bounds.is_some());
        app.update(|cx| {
            modal.unwrap().set(cx, true);
        });
        let popup = app.find("popup").unwrap();
        let mounts = requests(&app);
        assert!(mounts.iter().any(|p| p.id == base && p.bounds.is_none()));
        assert!(mounts.iter().any(|p| p.id == popup && p.bounds.is_some()));
        app.update(|cx| {
            modal.unwrap().set(cx, false);
        });
        assert!(requests(&app)[0].bounds.is_some());
    }

    #[test]
    fn late_commands_and_page_callbacks_do_not_reach_a_replacement() {
        let mut shown = None;
        let handle = Rc::new(RefCell::new(None));
        let received = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(|ui| {
            let visible = ui.state(true);
            shown = Some(visible);
            let handle = handle.clone();
            let received = received.clone();
            ui.show(visible, move |ui| {
                let received = received.clone();
                let page = ui
                    .webview("https://example.org")
                    .grow()
                    .on_web_event(move |_, event| received.borrow_mut().push(event));
                *handle.borrow_mut() = Some(page.webview_handle());
            });
        });
        app.flush();
        let old = handle.borrow().clone().unwrap();
        let events = requests(&app).remove(0).listeners;
        events.emit(WebEvent::Title("original".into()));
        old.reload().unwrap();
        app.flush();
        assert_eq!(requests(&app)[0].commands.len(), 1);
        app.update(|cx| {
            shown.unwrap().set(cx, false);
        });
        app.update(|cx| {
            shown.unwrap().set(cx, true);
        });
        events.emit(WebEvent::Title("stale".into()));
        assert_eq!(old.reload(), Err(Gone));
        app.flush();
        assert!(requests(&app)[0].commands.is_empty());
        assert_eq!(*received.borrow(), [WebEvent::Title("original".into())]);
    }
}
