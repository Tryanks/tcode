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

pub(crate) fn mount(ui: &mut Ui, cx: &mut ClientUi) {
    let revision = ui.state(());
    let changed = ui.inbox(move |cx, ()| revision.update(cx, |_| {}));
    let slots = Rc::new(RefCell::new(Vec::<Weak<Slot>>::new()));
    cx.set_global(Pages {
        slots: slots.clone(),
        next: 0,
        changed,
    });
    ui.compose(
        move |rx| {
            revision.get(rx);
            let mut slots = slots.borrow_mut();
            slots.retain(|slot| slot.strong_count() != 0);
            slots.iter().filter_map(Weak::upgrade).collect::<Vec<_>>()
        },
        |branch, slots| {
            for slot in slots {
                let bounds = slot.frame.get();
                let shown = slot.shown.get() && !bounds.is_empty();
                branch.bind(slot.id, (bounds, shown), move |ui, position| {
                    let proxy = slot.proxy.clone();
                    let events = slot.events.clone();
                    let opened = slot.opened.clone();
                    ui.webview("about:blank")
                        .web_options(WebOptions {
                            hidden_size: Some(Size::new(1024., 768.)),
                            ..Default::default()
                        })
                        .try_configure_webview(move |builder| {
                            let builder = page_agent::observe(builder.with_devtools(true), &events);
                            super::proxy::builder(builder, proxy.as_ref())
                        })
                        .on_webview_opened(move |engine| {
                            let _ = opened.try_send(engine);
                        })
                        .position(bind(move |rx| position.get(rx).0.origin()))
                        .width(bind(move |rx| position.get(rx).0.width))
                        .height(bind(move |rx| position.get(rx).0.height))
                        .visible(bind(move |rx| position.get(rx).1));
                });
            }
        },
    );
}

pub(crate) struct WebView {
    engine: Rc<wry::WebView>,
    slot: Rc<Slot>,
}

impl WebView {
    pub(super) fn open(
        events: page_agent::Events,
        proxy: Option<ProxyEntry>,
        cx: &mut ClientUi,
    ) -> impl Future<Output = Result<Self, String>> + use<> {
        let (opened, receiver) = async_channel::bounded(1);
        let slot = if cx.has_global::<Pages>() {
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
        };
        async move {
            let slot = slot.ok_or("No native web view host")?;
            let engine = receiver
                .recv()
                .await
                .map_err(|_| "The web view host closed")??;
            Ok(Self { engine, slot })
        }
    }

    pub(super) fn raw(&self) -> &wry::WebView {
        &self.engine
    }
    pub(super) fn bounds(&self) -> Rect {
        self.slot.frame.get()
    }
    pub(super) fn visible(&self) -> bool {
        self.slot.shown.get()
    }
    pub(super) fn set_visible(&self, visible: bool) -> Result<(), String> {
        if self.slot.shown.replace(visible) != visible {
            if !visible {
                let _ = self.engine.focus_parent();
            }
            self.slot
                .changed
                .send(())
                .map_err(|_| "The web view host closed".to_string())?;
        }
        Ok(())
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
        let slot = self.slot.clone();
        block().fill().on_layout(move |frame, _, _| {
            if slot.frame.replace(frame) != frame {
                let _ = slot.changed.send(());
            }
        })
    }
}
