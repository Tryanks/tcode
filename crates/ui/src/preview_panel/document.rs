use super::page_agent;
use crate::ui_prelude::*;
use fuju::{Addr, Rect, Size, Ui, bind, webview::WebOptions};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use tcode_traverse::preview::ProxyEntry;

type Ready = Result<Rc<wry::WebView>, String>;

struct Pages {
    next: u64,
    notices: Addr<Rect>,
    slots: Rc<RefCell<Vec<Weak<Slot>>>>,
    changed: Addr<()>,
}

struct Slot {
    id: u64,
    frame: Cell<Rect>,
    shown: Cell<bool>,
    events: page_agent::Events,
    proxy: Option<ProxyEntry>,
    opened: async_channel::Sender<Ready>,
    changed: Addr<()>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self.changed.send(());
    }
}

pub(crate) fn notice_bounds(rect: Rect, cx: &ClientUi) {
    if let Some(pages) = cx.try_global::<Pages>() {
        let _ = pages.notices.send(rect);
    }
}

fn unobstructed(page: Rect, notices: Rect) -> Rect {
    let overlap = page.intersection(notices);
    if overlap.is_empty() {
        return page;
    }
    let above = overlap.y - page.y;
    let below = page.bottom() - overlap.bottom();
    if above > below {
        Rect {
            height: above,
            ..page
        }
    } else {
        Rect {
            y: overlap.bottom(),
            height: below,
            ..page
        }
    }
}

pub(crate) fn mount(ui: &mut Ui, cx: &mut ClientUi) {
    let notices = ui.state(Rect::default());
    let revision = ui.state(());
    let changed = ui.inbox(move |cx, ()| revision.update(cx, |_| {}));
    let slots = Rc::new(RefCell::new(Vec::<Weak<Slot>>::new()));
    cx.set_global(Pages {
        slots: slots.clone(),
        next: 0,
        notices: ui.inbox(move |cx, rect| {
            notices.set(cx, rect);
        }),
        changed,
    });
    ui.compose(
        move |rx| {
            revision.get(rx);
            let mut slots = slots.borrow_mut();
            slots.retain(|slot| slot.strong_count() != 0);
            (
                slots.iter().filter_map(Weak::upgrade).collect::<Vec<_>>(),
                notices.get(rx),
            )
        },
        |branch, (slots, notices)| {
            for slot in slots {
                let bounds = slot.frame.get();
                let viewport = unobstructed(bounds, notices);
                let shown = slot.shown.get() && !viewport.is_empty();
                branch.bind(slot.id, (bounds, viewport, shown), move |ui, position| {
                    let proxy = slot.proxy.clone();
                    let events = slot.events.clone();
                    let opened = slot.opened.clone();
                    ui.stack(|ui| {
                        ui.webview("about:blank")
                            .web_options(WebOptions {
                                hidden_size: Some(Size::new(1024., 768.)),
                                ..Default::default()
                            })
                            .try_configure_webview(move |builder| {
                                let builder =
                                    page_agent::observe(builder.with_devtools(true), &events);
                                super::proxy::builder(builder, proxy.as_ref())
                            })
                            .on_webview_opened(move |engine| {
                                let _ = opened.try_send(engine);
                            })
                            .position(bind(move |rx| {
                                let (page, viewport, _) = position.get(rx);
                                page.origin() - viewport.origin()
                            }))
                            .width(bind(move |rx| position.get(rx).0.width))
                            .height(bind(move |rx| position.get(rx).0.height));
                    })
                    .clip()
                    .position(bind(move |rx| position.get(rx).1.origin()))
                    .width(bind(move |rx| position.get(rx).1.width))
                    .height(bind(move |rx| position.get(rx).1.height))
                    .visible(bind(move |rx| position.get(rx).2));
                });
            }
        },
    );
}

pub(crate) struct WebView {
    engine: Rc<wry::WebView>,
    host: Host,
}

enum Host {
    Child(Rc<Slot>),
    #[cfg(target_os = "linux")]
    Wayland(Rc<super::wayland::View>),
}

impl WebView {
    pub(super) fn open(
        events: page_agent::Events,
        proxy: Option<ProxyEntry>,
        cx: &mut ClientUi,
    ) -> impl Future<Output = Result<Self, String>> + use<> {
        #[cfg(target_os = "linux")]
        let display = super::wayland::display(cx);
        let page = cx.page();
        async move {
            #[cfg(target_os = "linux")]
            if let Some(display) = display
                .recv()
                .await
                .map_err(|_| "The preview window closed")?
            {
                let builder =
                    page_agent::observe(wry::WebViewBuilder::new().with_devtools(true), &events);
                let builder = super::proxy::builder(builder, proxy.as_ref())?;
                let (engine, view) =
                    page.update(|cx| super::wayland::open(builder, display, cx))?;
                return Ok(Self {
                    engine: Rc::new(engine),
                    host: Host::Wayland(view),
                });
            }
            let (opened, receiver) = async_channel::bounded(1);
            let slot = page.update(|cx| {
                if cx.has_global::<Pages>() {
                    let pages = cx.global_mut::<Pages>();
                    pages.next += 1;
                    let slot = Rc::new(Slot {
                        id: pages.next,
                        frame: Cell::default(),
                        shown: Cell::new(false),
                        events,
                        proxy,
                        opened,
                        changed: pages.changed.clone(),
                    });
                    pages.slots.borrow_mut().push(Rc::downgrade(&slot));
                    let _ = pages.changed.send(());
                    Some(slot)
                } else {
                    None
                }
            });
            let slot = slot.ok_or("No native web view host")?;
            let engine = receiver
                .recv()
                .await
                .map_err(|_| "The web view host closed")??;
            Ok(Self {
                engine,
                host: Host::Child(slot),
            })
        }
    }

    pub(super) fn raw(&self) -> &wry::WebView {
        &self.engine
    }
    pub(super) fn bounds(&self) -> Rect {
        match &self.host {
            Host::Child(slot) => slot.frame.get(),
            #[cfg(target_os = "linux")]
            Host::Wayland(view) => view.bounds(),
        }
    }
    pub(super) fn visible(&self) -> bool {
        match &self.host {
            Host::Child(slot) => slot.shown.get(),
            #[cfg(target_os = "linux")]
            Host::Wayland(view) => view.visible(),
        }
    }
    pub(super) fn present(&self, alpha: f32, interactive: bool) {
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS as _;
            let _ = interactive;
            self.raw().webview().setAlphaValue(f64::from(alpha));
        }
        #[cfg(target_os = "ios")]
        {
            use wry::WebViewExtIOS as _;
            let view = self.raw().webview();
            view.setAlpha(f64::from(alpha));
            view.setUserInteractionEnabled(interactive);
        }
        #[cfg(target_os = "linux")]
        if let Some(view) = self.nested() {
            view.present(alpha, interactive);
        } else {
            use gtk::prelude::WidgetExt as _;
            use wry::WebViewExtUnix as _;
            let webview = self.raw().webview();
            webview.set_opacity(f64::from(alpha));
            webview.set_sensitive(interactive);
        }
    }

    pub(super) fn set_visible(&self, visible: bool) -> Result<(), String> {
        match &self.host {
            #[cfg(target_os = "linux")]
            Host::Wayland(view) => view.set_visible(visible),
            Host::Child(slot) => {
                if slot.shown.replace(visible) != visible {
                    if !visible {
                        let _ = self.engine.focus_parent();
                    }
                    slot.changed
                        .send(())
                        .map_err(|_| "The web view host closed".to_string())?;
                }
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn nested(&self) -> Option<&super::wayland::View> {
        match &self.host {
            Host::Child(_) => None,
            Host::Wayland(view) => Some(view),
        }
    }
    pub(super) fn back(&self) -> wry::Result<()> {
        self.engine.go_back()
    }
    pub(super) fn forward(&self) -> wry::Result<()> {
        self.engine.go_forward()
    }
}

impl Component for WebView {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        match &self.host {
            Host::Child(slot) => {
                let slot = slot.clone();
                block()
                    .fill()
                    .on_layout(move |frame, _, _| {
                        if slot.frame.replace(frame) != frame {
                            let _ = slot.changed.send(());
                        }
                    })
                    .widget()
            }
            #[cfg(target_os = "linux")]
            Host::Wayland(view) => view.widget(),
        }
    }
}

#[test]
fn native_preview_keeps_the_uncovered_edge_while_a_notice_is_visible() {
    let page = Rect::new(680., 48., 540., 760.);
    assert_eq!(unobstructed(page, Rect::default()), page);
    assert_eq!(unobstructed(page, Rect::new(8., 16., 356., 72.)), page);
    assert_eq!(
        unobstructed(page, Rect::new(862., 16., 356., 72.)),
        Rect::new(680., 88., 540., 720.),
    );
    assert_eq!(
        unobstructed(page, Rect::new(688., 746., 508., 72.)),
        Rect::new(680., 48., 540., 698.),
    );
}
