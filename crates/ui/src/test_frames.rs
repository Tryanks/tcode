use crate::{
    scene::{Component, Decorate, IntoWidget, block, stroke},
    session::{Access, ClientUi, Model, ModelCx, Page, Surface, SurfaceAccess},
};
use fuju::{
    App, Button, Edges, Event, KeyInput, KeyMatch, Modifiers, Point, PointerKind, Rect, Size,
    Touch, WindowRequest,
};
use std::{
    ops::{Deref, DerefMut},
    time::Duration,
};

const FRAME: Duration = Duration::from_millis(16);

pub(crate) struct TestPage(Driver);

pub(crate) struct Driver {
    app: App,
    page: Page,
    clipboard: Option<String>,
    clipboard_image: Option<Vec<u8>>,
    title: Option<String>,
}

impl TestPage {
    pub(crate) fn new() -> Self {
        let mut page = None;
        let mut app = App::new(|ui| page = Some(Page::attach(ui)));
        app.advance(Duration::ZERO);
        Self(Driver {
            app,
            page: page.unwrap(),
            clipboard: None,
            clipboard_image: None,
            title: None,
        })
    }

    pub(crate) fn update<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.0.update(|_, cx| f(cx))
    }
    pub(crate) fn model<T>(&mut self, build: impl FnOnce(&mut ModelCx<T>) -> T) -> Model<T> {
        self.update(|cx| cx.model(build))
    }

    pub(crate) fn mount<T: Component>(
        &mut self,
        build: impl FnOnce(&mut Surface, &mut ModelCx<T>) -> T,
    ) -> (Model<T>, &mut Driver) {
        let owner = self
            .0
            .update(|surface, cx| cx.model(|cx| build(surface, cx)));
        let driver = &mut self.0;
        driver.app.mount(|ui| owner.mount(ui, &driver.page));
        (owner, driver)
    }

    pub(crate) fn empty_window(&mut self) -> &mut Driver {
        self.mount(|_, _| EmptyRoot).1
    }
}

impl Deref for TestPage {
    type Target = Driver;
    fn deref(&self) -> &Driver {
        &self.0
    }
}
impl DerefMut for TestPage {
    fn deref_mut(&mut self) -> &mut Driver {
        &mut self.0
    }
}

impl Access for TestPage {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        self.0.inspect(f)
    }
    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.update(f)
    }
}

impl Access for Driver {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        self.page.inspect(|_, cx| f(cx))
    }
    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.update(|_, cx| f(cx))
    }
}

impl SurfaceAccess for Driver {
    fn on_surface<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        self.update(f)
    }
}

impl Driver {
    pub(crate) fn update<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        self.app.update(|cx| self.page.event(cx, f))
    }

    pub(crate) fn advance(&mut self, dt: Duration) {
        self.app.advance(dt);
        self.flush();
    }

    pub(crate) fn flush(&mut self) {
        loop {
            self.app.flush();
            let requests = self.app.take_window_requests();
            if requests.is_empty() {
                break;
            }
            for request in requests {
                match request {
                    WindowRequest::WriteClipboard { text, reply, .. } => {
                        self.clipboard = Some(text);
                        self.clipboard_image = None;
                        if let Some(reply) = reply {
                            reply.resolve(&mut self.app, true);
                        }
                    }
                    WindowRequest::ReadClipboard { reply, .. } => {
                        reply.resolve(&mut self.app, self.clipboard.clone());
                    }
                    WindowRequest::Title(title) => self.title = Some(title),
                    WindowRequest::WriteClipboardPng { png, reply } => {
                        self.clipboard = None;
                        self.clipboard_image = Some(png);
                        reply.resolve(&mut self.app, true);
                    }
                    WindowRequest::Fullscreen(value) => {
                        self.app.update_window(|info| info.fullscreen = value)
                    }
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn access(&mut self, name: &str, action: fuju::AccessAction) -> bool {
        self.flush();
        let node = self
            .app
            .semantics()
            .into_iter()
            .find(|n| n.name == name)
            .expect("named accessible control");
        let result = self.app.access(node.id, action);
        self.flush();
        result
    }
    pub(crate) fn text_input(&self) -> Option<fuju::TextInputState> {
        self.app.text_input(self.app.focused()?)
    }
    pub(crate) fn scene(&mut self) -> fuju::Scene {
        self.app.scene()
    }
    pub(crate) fn clipboard_text(&self) -> Option<String> {
        self.clipboard.clone()
    }
    pub(crate) fn clipboard_png(&self) -> Option<&[u8]> {
        self.clipboard_image.as_deref()
    }

    pub(crate) fn bounds(&self, selector: &str) -> Option<Rect> {
        self.app.bounds(self.app.find(selector)?)
    }

    pub(crate) fn resize(&mut self, size: Size) {
        self.app.resize(size, self.app.scale());
        self.flush();
    }

    pub(crate) fn event(&mut self, event: Event) -> bool {
        let handled = self.app.event(event);
        if let Some(value) = self.app.take_clipboard() {
            self.clipboard = Some(value);
        }
        self.flush();
        handled
    }

    pub(crate) fn press(&mut self, position: Point, button: Button, modifiers: Modifiers) {
        self.app.pointer_event(
            PointerKind::Mouse,
            1,
            Event::PointerDown {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
    }

    pub(crate) fn release(&mut self, position: Point, button: Button, modifiers: Modifiers) {
        self.app.pointer_event(
            PointerKind::Mouse,
            1,
            Event::PointerUp {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
    }

    pub(crate) fn click_at(&mut self, position: Point, modifiers: Modifiers) {
        self.press(position, Button::Primary, modifiers);
        self.release(position, Button::Primary, modifiers);
    }

    pub(crate) fn move_to(&mut self, position: Point, modifiers: Modifiers) {
        if self.app.modifiers() != modifiers {
            self.event(Event::ModifiersChanged(modifiers));
        }
        self.event(Event::PointerMove(position));
    }

    pub(crate) fn keys(&mut self, description: &str) {
        for name in description.split_ascii_whitespace() {
            let spec = stroke(name);
            let modifiers = spec.resolved_modifiers(self.app.editing_convention());
            let key = match spec.key {
                KeyMatch::Logical(s) | KeyMatch::Unmodified(s) | KeyMatch::Physical(s) => s,
            };
            let mut input = KeyInput::press(&key, modifiers);
            input.unmodified = Some(key.clone());
            if key.chars().count() == 1 && !modifiers.ctrl && !modifiers.meta {
                input.text = Some(key.clone());
            }
            let handled = self.app.key_input(input.clone());
            if !handled && let Some(text) = input.text.clone() {
                self.event(Event::Text(text));
            }
            input.down = false;
            self.app.key_input(input);
            if let Some(value) = self.app.take_clipboard() {
                self.clipboard = Some(value);
            }
            self.flush();
        }
    }

    pub(crate) fn type_text(&mut self, text: &str) {
        self.event(Event::Text(text.to_owned()));
    }

    pub(crate) fn dispatch_action<A: 'static>(&mut self, action: A) {
        self.app.action(action);
        self.flush();
    }

    pub(crate) fn contact(&mut self, id: u64, phase: Touch, position: Point) {
        self.app.touch(id, phase, position);
        self.flush();
    }
}

pub(crate) fn draw(cx: &mut Driver) {
    cx.advance(Duration::ZERO);
    cx.app.scene();
    cx.flush();
}

pub(crate) fn draw_settled(cx: &mut Driver) {
    draw(cx);
    while cx.page.inspect(|window, _| window.animating()) {
        cx.advance(FRAME);
        cx.app.scene();
        cx.flush();
    }
}

pub(crate) fn click_draw(cx: &mut Driver, selector: &str) {
    let center = cx.bounds(selector).expect(selector).center();
    cx.click_at(center, Modifiers::default());
    draw(cx);
}

pub(crate) fn click(cx: &mut Driver, selector: &str) {
    click_draw(cx, selector);
    draw_settled(cx);
}

pub(crate) fn touch(cx: &mut Driver, id: u64, phase: Touch, position: Point) {
    cx.contact(id, phase, position);
    draw(cx);
}

pub(crate) fn tap(cx: &mut Driver, id: u64, position: Point) {
    touch(cx, id, Touch::Start, position);
    touch(cx, id, Touch::End, position);
}

pub(crate) fn long_press(cx: &mut Driver, selector: &str) {
    let center = cx.bounds(selector).expect(selector).center();
    long_press_at(cx, center)
}

pub(crate) fn long_press_at(cx: &mut Driver, position: Point) {
    touch(cx, 1, Touch::Start, position);
    let duration = cx.app.gesture_settings().long_press;
    cx.advance(duration + Duration::from_millis(1));
    draw(cx);
    touch(cx, 1, Touch::End, position);
}

pub(crate) fn assert_shown(cx: &mut Driver, selectors: &[&str]) {
    for selector in selectors {
        assert!(cx.bounds(selector).is_some(), "expected {selector}");
    }
}

pub(crate) fn resize(cx: &mut Driver, width: f32, height: f32) {
    cx.resize(Size::new(width, height));
    draw(cx);
}

pub(crate) fn resize_phone(cx: &mut Driver) {
    resize(cx, 393., 852.);
}
pub(crate) fn resize_desktop(cx: &mut Driver) {
    resize(cx, 1200., 800.);
}
pub(crate) fn occlude(cx: &mut Driver, insets: Edges) {
    cx.app.update_window(|info| info.keyboard = insets);
    cx.flush();
}

pub(crate) const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};
pub(crate) struct EmptyRoot;
impl Component for EmptyRoot {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        block().fill()
    }
}
pub(crate) fn draw_ticks(cx: &mut Driver, ticks: usize) {
    for _ in 0..ticks {
        cx.advance(FRAME);
        draw(cx);
    }
}
