use super::{IosDisplay, Slot, fire};
use gpui::{
    Bounds, Capslock, DevicePixels, DispatchEventResult, FrameRequestSource, GpuSpecs, Modifiers,
    Pixels, PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformWindow,
    Point, PromptButton, PromptLevel, RequestFrameOptions, Scene, Size, TextInputConfiguration,
    TextInputStateChange, TouchEvent, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowInsets, WindowParams, WindowVisibility, px, size,
};
use gpui_apple::metal_renderer::{InstanceBufferPool, MetalRenderer};
use gpui_mobile_pacing::FramePacer;
use gpui_mobile_touch::TwoFingerGestures;
use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CATransaction};
use parking_lot::Mutex;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, UiKitDisplayHandle, UiKitWindowHandle, WindowHandle,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

#[derive(Default)]
struct Callbacks {
    request_frame: Slot<dyn FnMut(RequestFrameOptions)>,
    input: Slot<dyn FnMut(PlatformInput) -> DispatchEventResult>,
    active: Slot<dyn FnMut(bool)>,
    resize: Slot<dyn FnMut(Size<Pixels>, f32)>,
    close: Slot<dyn FnOnce()>,
    appearance: Slot<dyn FnMut()>,
    insets: Slot<dyn FnMut(WindowInsets)>,
    visual_viewport: Slot<dyn FnMut()>,
    visibility: Slot<dyn FnMut(WindowVisibility)>,
    display: Slot<dyn FnMut()>,
}

pub(crate) struct IosWindow {
    view: Cell<NonNull<c_void>>,
    surface_attached: Cell<bool>,
    in_background: Cell<bool>,
    reported_visibility: Cell<Option<WindowVisibility>>,
    bounds: Cell<Bounds<Pixels>>,
    scale_factor: Cell<f32>,
    appearance: Cell<WindowAppearance>,
    active: Cell<bool>,
    mouse_position: Cell<Point<Pixels>>,
    keyboard: crate::key_input::Keyboard,
    background: Cell<WindowBackgroundAppearance>,
    first_frame_rendered: Cell<bool>,
    insets: RefCell<WindowInsets>,
    input_handler: RefCell<Option<PlatformInputHandler>>,
    renderer: RefCell<MetalRenderer>,
    callbacks: Callbacks,
    dispatching_input: Cell<bool>,
    pending_input: RefCell<VecDeque<PlatformInput>>,
    requesting_frame: Cell<bool>,
    pacing: Rc<RefCell<FramePacer>>,
    forced_frame: Cell<bool>,
    active_touches: Cell<usize>,
    touch_gestures: RefCell<TwoFingerGestures>,
    using_input_handler: Cell<bool>,
    text_input_active: Cell<bool>,
}

impl std::fmt::Debug for IosWindow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IosWindow")
            .field("view", &self.view.get())
            .field("bounds", &self.bounds.get())
            .field("scale_factor", &self.scale_factor.get())
            .finish_non_exhaustive()
    }
}

impl IosWindow {
    pub(crate) fn new(
        _handle: gpui::AnyWindowHandle,
        params: WindowParams,
    ) -> anyhow::Result<Self> {
        super::assert_main_thread();
        let metrics = super::ffi::host_metrics();
        let view = super::ffi::host_view()?;
        let logical_size = if metrics.width > 0.0 && metrics.height > 0.0 {
            size(px(metrics.width), px(metrics.height))
        } else {
            params.bounds.size
        };
        let scale_factor = metrics.scale;
        let renderer = MetalRenderer::new(
            Arc::new(Mutex::new(InstanceBufferPool::default())),
            false,
            false,
        )?;
        log::info!("GPUI iOS Metal renderer created at scale factor {scale_factor:.2}");

        let window = Self {
            view: Cell::new(view),
            surface_attached: Cell::new(true),
            in_background: Cell::new(false),
            reported_visibility: Cell::new(None),
            bounds: Cell::new(Bounds::new(Default::default(), logical_size)),
            scale_factor: Cell::new(scale_factor),
            appearance: Cell::new(metrics.appearance),
            active: Cell::new(metrics.active),
            mouse_position: Cell::default(),
            keyboard: Default::default(),
            background: Cell::new(WindowBackgroundAppearance::Opaque),
            first_frame_rendered: Cell::new(false),
            insets: RefCell::new(metrics.insets()),
            input_handler: RefCell::new(None),
            renderer: RefCell::new(renderer),
            callbacks: Callbacks::default(),
            dispatching_input: Cell::new(false),
            pending_input: RefCell::default(),
            requesting_frame: Cell::new(false),
            pacing: Rc::default(),
            forced_frame: Cell::new(true),
            active_touches: Cell::new(0),
            touch_gestures: RefCell::default(),
            using_input_handler: Cell::new(false),
            text_input_active: Cell::new(false),
        };
        window.host_layer(view);
        window.layout_layer();
        Ok(window)
    }

    fn host_layer(&self, view: NonNull<c_void>) {
        let renderer = self.renderer.borrow();
        let Some(layer) = renderer.layer() else {
            return;
        };
        // SAFETY: the host passes a live `UIView` on the main thread.
        let view_layer: Retained<CALayer> =
            unsafe { msg_send![view.as_ptr().cast::<AnyObject>(), layer] };
        view_layer.insertSublayer_atIndex(layer, 0);
    }

    fn layout_layer(&self) {
        let size = self.bounds.get().size;
        let scale_factor = self.scale_factor.get();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let mut renderer = self.renderer.borrow_mut();
        if let Some(layer) = renderer.layer() {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            layer.setContentsScale(scale_factor.into());
            layer.setFrame(CGRect::new(
                CGPoint::ZERO,
                CGSize::new(width.into(), height.into()),
            ));
            CATransaction::commit();
        }
        let device = |length: f32| DevicePixels((length * scale_factor).round().max(1.0) as i32);
        renderer.update_drawable_size(gpui::size(device(width), device(height)));
    }

    pub(crate) fn needs_surface_replacement(&self, view: NonNull<c_void>) -> bool {
        !self.surface_attached.get() || self.view.get() != view
    }

    pub(crate) fn replace_surface_from_host(
        &self,
        view: NonNull<c_void>,
        width: f32,
        height: f32,
        scale_factor: f32,
    ) {
        self.host_layer(view);
        self.view.set(view);
        self.surface_attached.set(true);
        self.layout_layer();
        self.resize_from_host(width, height, scale_factor);
        self.forced_frame.set(true);
        self.schedule_frame();
        self.report_visibility();
        log::info!("GPUI iOS Metal layer moved to a new host view");
    }

    fn suspend(&self) {
        self.active_touches.set(0);
        self.touch_gestures.take();
        self.pacing.borrow_mut().suspend();
    }

    pub(crate) fn detach_surface_from_host(&self, view: NonNull<c_void>) {
        if self.view.get() != view || !self.surface_attached.replace(false) {
            return;
        }
        self.suspend();
        if let Some(layer) = self.renderer.borrow().layer() {
            layer.removeFromSuperlayer();
        }
        self.report_visibility();
    }

    pub(crate) fn update_background(&self, in_background: bool) {
        if self.in_background.replace(in_background) == in_background {
            return;
        }
        if in_background {
            self.suspend();
        } else {
            self.schedule_frame();
        }
        self.report_visibility();
    }

    fn current_visibility(&self) -> WindowVisibility {
        if self.surface_attached.get() && !self.in_background.get() {
            WindowVisibility::Visible
        } else {
            WindowVisibility::Hidden
        }
    }

    fn report_visibility(&self) {
        let visibility = self.current_visibility();
        if self
            .reported_visibility
            .get()
            .is_none_or(|reported| reported == visibility)
        {
            return;
        }
        self.reported_visibility.set(Some(visibility));
        fire(&self.callbacks.visibility, |callback| callback(visibility));
    }

    pub(crate) fn display_link_tick(&self) -> bool {
        if self.current_visibility() != WindowVisibility::Visible {
            return false;
        }
        let now = Instant::now();
        if self.requesting_frame.replace(true) {
            return true;
        }
        if self.pacing.borrow_mut().begin_frame(now) {
            let force_render = self.forced_frame.replace(false);
            fire(&self.callbacks.request_frame, |callback| {
                callback(RequestFrameOptions {
                    force_render,
                    signal_source: FrameRequestSource::NativeCallback,
                    ..Default::default()
                })
            });
        }
        self.requesting_frame.set(false);
        self.pacing.borrow_mut().end_frame(Instant::now())
    }

    pub(crate) fn display_changed(&self) {
        let mut callback = self.callbacks.display.borrow_mut().take();
        if let Some(callback) = callback.as_mut() {
            callback();
        }
        *self.callbacks.display.borrow_mut() = callback;
        self.schedule_frame();
    }

    pub(crate) fn touch_activity(&self, count: usize, phase: gpui::TouchPhase) {
        let active = match phase {
            gpui::TouchPhase::Started => self.active_touches.get() + count,
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => {
                self.active_touches.get().saturating_sub(count)
            }
            gpui::TouchPhase::Moved => self.active_touches.get(),
        };
        self.active_touches.set(active);
        self.pacing
            .borrow_mut()
            .set_touching(active > 0, Instant::now());
        super::ffi::host_schedule_frame();
    }

    pub(crate) fn dispatch_touches(&self, touches: impl IntoIterator<Item = TouchEvent>) {
        let inputs = self.touch_gestures.borrow_mut().handle(touches);
        for input in inputs {
            self.dispatch_input(input);
        }
    }

    pub(crate) fn input_activity(&self) {
        self.pacing.borrow_mut().input(Instant::now());
        super::ffi::host_schedule_frame();
    }

    pub(crate) fn dispatch_input(&self, input: PlatformInput) -> DispatchEventResult {
        self.input_activity();
        if self.dispatching_input.replace(true) {
            self.pending_input.borrow_mut().push_back(input);
            return DispatchEventResult::default();
        }
        let mut first_result = None;
        let mut next = Some(input);
        while let Some(input) = next {
            let result = fire(&self.callbacks.input, |callback| callback(input));
            first_result.get_or_insert(result.unwrap_or_default());
            next = self.pending_input.borrow_mut().pop_front();
        }
        self.dispatching_input.set(false);
        first_result.unwrap_or_default()
    }

    pub(crate) fn set_mouse_position(&self, position: Point<Pixels>) {
        self.mouse_position.set(position);
    }

    pub(crate) fn resize_from_host(&self, width: f32, height: f32, scale_factor: f32) {
        let size = size(px(width.max(1.0)), px(height.max(1.0)));
        if self.bounds.get().size == size
            && (self.scale_factor.get() - scale_factor).abs() < f32::EPSILON
        {
            return;
        }
        self.bounds.set(Bounds::new(Default::default(), size));
        self.scale_factor.set(scale_factor);
        self.layout_layer();
        fire(&self.callbacks.resize, |callback| {
            callback(size, scale_factor)
        });
        self.schedule_frame();
    }

    pub(crate) fn update_insets(&self, insets: WindowInsets) {
        let previous = self.insets.replace(insets.clone());
        if previous == insets {
            return;
        }
        let keyboard_moved = previous.ime != insets.ime;
        fire(&self.callbacks.insets, |callback| callback(insets));
        if keyboard_moved {
            fire(&self.callbacks.visual_viewport, |callback| callback());
        }
    }

    pub(crate) fn update_active(&self, active: bool) {
        if self.active.replace(active) != active {
            fire(&self.callbacks.active, |callback| callback(active));
        }
    }

    pub(crate) fn update_appearance(&self, appearance: WindowAppearance) {
        if self.appearance.replace(appearance) == appearance {
            return;
        }
        fire(&self.callbacks.appearance, |callback| callback());
        self.schedule_frame();
    }

    pub(crate) fn with_input_handler<R>(
        &self,
        f: impl FnOnce(&mut PlatformInputHandler) -> R,
    ) -> Option<R> {
        if !self.text_input_active.get() {
            return None;
        }
        self.with_stored_input_handler(f)
    }

    pub(crate) fn with_stored_input_handler<R>(
        &self,
        f: impl FnOnce(&mut PlatformInputHandler) -> R,
    ) -> Option<R> {
        if self.using_input_handler.replace(true) {
            return None;
        }
        let result = fire(&self.input_handler, f);
        self.using_input_handler.set(false);
        result
    }

    pub(crate) fn delete_backward(&self) {
        for input in self.keyboard.delete_backward() {
            self.dispatch_input(input);
        }
    }

    pub(crate) fn key_event(
        &self,
        key: String,
        key_char: Option<String>,
        modifiers: Modifiers,
        down: bool,
        repeat: bool,
    ) -> bool {
        let input = self
            .keyboard
            .key_event(key, key_char, modifiers, down, repeat);
        let result = self.dispatch_input(input);
        !result.propagate || result.default_prevented
    }
}

impl Drop for IosWindow {
    fn drop(&mut self) {
        super::ffi::unregister_window(self);
        if let Some(callback) = self.callbacks.close.get_mut().take() {
            callback();
        }
    }
}

impl HasWindowHandle for IosWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let window = RawWindowHandle::UiKit(UiKitWindowHandle::new(self.view.get()));
        Ok(unsafe { WindowHandle::borrow_raw(window) })
    }
}

impl HasDisplayHandle for IosWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display = RawDisplayHandle::UiKit(UiKitDisplayHandle::new());
        Ok(unsafe { DisplayHandle::borrow_raw(display) })
    }
}

impl PlatformWindow for IosWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    fn is_maximized(&self) -> bool {
        true
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Fullscreen(self.bounds.get())
    }

    fn content_size(&self) -> Size<Pixels> {
        self.bounds.get().size
    }

    fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        let mut bounds = Bounds::new(Point::default(), self.content_size());
        bounds.size.height = (bounds.size.height - self.insets.borrow().ime.bottom).max(px(0.));
        bounds
    }

    fn on_visual_viewport_changed(&self, callback: Box<dyn FnMut()>) {
        *self.callbacks.visual_viewport.borrow_mut() = Some(callback);
    }

    fn resize(&mut self, _size: Size<Pixels>) {}

    fn scale_factor(&self) -> f32 {
        self.scale_factor.get()
    }

    fn appearance(&self) -> WindowAppearance {
        self.appearance.get()
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(IosDisplay))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.mouse_position.get()
    }

    fn modifiers(&self) -> Modifiers {
        self.keyboard.modifiers()
    }

    fn capslock(&self) -> Capslock {
        Capslock::default()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        *self.input_handler.borrow_mut() = Some(input_handler);
        if self.text_input_active.get() {
            super::ffi::host_text_input_changed();
        }
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.input_handler.borrow_mut().take()
    }

    fn set_text_input_configuration(&mut self, configuration: TextInputConfiguration) {
        super::ffi::host_configure_text_input(&configuration);
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {}

    fn is_active(&self) -> bool {
        self.active.get()
    }

    fn visibility(&self) -> WindowVisibility {
        self.current_visibility()
    }

    fn is_hovered(&self) -> bool {
        false
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.background.get()
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_background_appearance(&self, appearance: WindowBackgroundAppearance) {
        self.background.set(appearance);
        self.renderer
            .borrow_mut()
            .update_transparency(appearance != WindowBackgroundAppearance::Opaque);
    }

    fn minimize(&self) {}

    fn zoom(&self) {}

    fn toggle_fullscreen(&self) {}

    fn is_fullscreen(&self) -> bool {
        true
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let pacing = self.pacing.clone();
        Some(Rc::new(move || {
            pacing.borrow_mut().request();
            super::ffi::host_schedule_frame();
        }))
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        *self.callbacks.request_frame.borrow_mut() = Some(callback);
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        *self.callbacks.input.borrow_mut() = Some(callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        *self.callbacks.active.borrow_mut() = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.reported_visibility
            .set(Some(self.current_visibility()));
        *self.callbacks.visibility.borrow_mut() = Some(callback);
    }

    fn on_hover_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        *self.callbacks.resize.borrow_mut() = Some(callback);
    }

    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        *self.callbacks.display.borrow_mut() = Some(callback);
    }

    fn on_moved(&self, _callback: Box<dyn FnMut()>) {}

    fn on_should_close(&self, _callback: Box<dyn FnMut() -> bool>) {}

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        *self.callbacks.close.borrow_mut() = Some(callback);
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        *self.callbacks.appearance.borrow_mut() = Some(callback);
    }

    fn draw(&self, scene: &Scene) {
        if !self.surface_attached.get() {
            return;
        }
        self.renderer.borrow_mut().draw(scene);
        if !self.first_frame_rendered.replace(true) {
            super::ffi::host_first_frame_rendered();
        }
    }

    fn schedule_frame(&self) {
        self.pacing.borrow_mut().request();
        super::ffi::host_schedule_frame();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.renderer.borrow().sprite_atlas().clone()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}

    fn insets(&self) -> WindowInsets {
        self.insets.borrow().clone()
    }

    fn on_insets_changed(&self, callback: Box<dyn FnMut(WindowInsets)>) {
        *self.callbacks.insets.borrow_mut() = Some(callback);
    }

    fn show_soft_keyboard(&self) {
        super::ffi::host_show_keyboard();
    }

    fn hide_soft_keyboard(&self) {
        super::ffi::host_hide_keyboard();
    }

    fn text_input_state_changed(&self, change: TextInputStateChange) {
        match change {
            TextInputStateChange::FocusGained => {
                self.text_input_active.set(true);
                super::ffi::host_show_keyboard();
            }
            TextInputStateChange::FocusLost => {
                self.text_input_active.set(false);
                super::ffi::host_hide_keyboard();
            }
            TextInputStateChange::SelectionChanged | TextInputStateChange::ContentChanged => {}
        }
        super::ffi::host_text_input_changed();
    }
}
