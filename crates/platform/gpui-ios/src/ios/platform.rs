use super::{IosDispatcher, IosDisplay, IosTextSystem, IosWindow, Slot, fire};
use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, AppLifecyclePhase, BackgroundExecutor, ClipboardItem,
    CursorStyle, DummyKeyboardMapper, ForegroundExecutor, Keymap, Menu, MenuItem, OperatingSystem,
    PathPromptOptions, Platform, PlatformDisplay, PlatformInfo, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, PowerMode, Task,
    ThermalState, WindowAppearance, WindowParams,
};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

pub(crate) struct IosPlatform {
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    thermal_state: Cell<ThermalState>,
    power_mode: Cell<PowerMode>,
    state: IosPlatformState,
}

#[derive(Default)]
struct IosPlatformState {
    active_window: Cell<Option<AnyWindowHandle>>,
    native_paste: RefCell<Option<ClipboardItem>>,
    open_urls: Slot<dyn FnMut(Vec<String>)>,
    on_quit: Slot<dyn FnMut() -> bool>,
    on_displays_changed: Slot<dyn FnMut()>,
    on_lifecycle: Slot<dyn FnMut(AppLifecyclePhase)>,
    on_memory_warning: Slot<dyn FnMut()>,
    on_thermal_state_change: Slot<dyn FnMut()>,
    on_power_mode_change: Slot<dyn FnMut()>,
}

fn none_picked<T>() -> oneshot::Receiver<Result<Option<T>>> {
    let (sender, receiver) = oneshot::channel();
    let _ = sender.send(Ok(None));
    receiver
}

fn no_credentials<T>() -> Task<Result<T>> {
    Task::ready(Err(anyhow!(
        "credential storage is not implemented by the GPUI iOS shell"
    )))
}

impl IosPlatform {
    pub(crate) fn new() -> Self {
        let dispatcher = Arc::new(IosDispatcher);
        Self {
            background_executor: BackgroundExecutor::new(dispatcher.clone()),
            foreground_executor: ForegroundExecutor::new(dispatcher),
            text_system: Arc::new(IosTextSystem::new()),
            thermal_state: Cell::new(ThermalState::Nominal),
            power_mode: Cell::new(PowerMode::Unknown),
            state: IosPlatformState::default(),
        }
    }

    pub(crate) fn with_native_paste(&self, item: ClipboardItem, paste: impl FnOnce()) {
        let previous = self.state.native_paste.replace(Some(item));
        paste();
        *self.state.native_paste.borrow_mut() = previous;
    }

    pub(crate) fn notify_lifecycle(&self, phase: AppLifecyclePhase) {
        fire(&self.state.on_lifecycle, |callback| callback(phase));
    }

    pub(crate) fn notify_displays_changed(&self) {
        fire(&self.state.on_displays_changed, |callback| callback());
    }

    pub(crate) fn notify_memory_warning(&self) {
        fire(&self.state.on_memory_warning, |callback| callback());
    }

    pub(crate) fn update_thermal_state(&self, thermal_state: ThermalState) {
        if self.thermal_state.replace(thermal_state) != thermal_state {
            fire(&self.state.on_thermal_state_change, |callback| callback());
        }
    }

    pub(crate) fn update_power_mode(&self, power_mode: PowerMode) {
        if self.power_mode.replace(power_mode) != power_mode {
            fire(&self.state.on_power_mode_change, |callback| callback());
        }
    }

    pub(crate) fn notify_open_urls(&self, urls: Vec<String>) {
        fire(&self.state.open_urls, |callback| callback(urls));
    }
}

struct IosKeyboardLayout;

impl PlatformKeyboardLayout for IosKeyboardLayout {
    fn id(&self) -> &str {
        "ios"
    }

    fn name(&self) -> &str {
        "iOS"
    }
}

impl Platform for IosPlatform {
    fn platform_info(&self) -> PlatformInfo {
        PlatformInfo {
            os: OperatingSystem::Ios,
            target: PlatformTarget::Native,
        }
    }

    fn background_executor(&self) -> BackgroundExecutor {
        self.background_executor.clone()
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        Arc::clone(&self.text_system)
    }

    fn run(&self, on_finish_launching: Box<dyn FnOnce()>) {
        super::assert_main_thread();
        on_finish_launching();
    }

    fn quit(&self) {
        fire(&self.state.on_quit, |callback| callback());
    }

    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {
        log::warn!("iOS does not permit applications to restart themselves");
    }

    fn activate(&self, _ignoring_other_apps: bool) {}

    fn hide(&self) {}

    fn hide_other_apps(&self) {}

    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![Rc::new(IosDisplay)]
    }

    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        *self.state.on_displays_changed.borrow_mut() = Some(callback);
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(IosDisplay))
    }

    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.state.active_window.get()
    }

    fn window_stack(&self) -> Option<Vec<AnyWindowHandle>> {
        Some(self.active_window().into_iter().collect())
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        params: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        super::assert_main_thread();
        let window = Box::new(IosWindow::new(handle, params)?);
        super::ffi::register_window(&window);
        self.state.active_window.set(Some(handle));
        Ok(window)
    }

    fn window_appearance(&self) -> WindowAppearance {
        super::ffi::host_metrics().appearance
    }

    fn open_url(&self, url: &str) {
        super::ffi::host_open_url(url);
    }

    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        *self.state.open_urls.borrow_mut() = Some(callback);
    }

    fn register_url_scheme(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        none_picked()
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        none_picked()
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }

    fn reveal_path(&self, _path: &Path) {}

    fn open_with_system(&self, _path: &Path) {}

    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        *self.state.on_quit.borrow_mut() = Some(callback);
    }

    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}

    fn on_app_lifecycle(&self, callback: Box<dyn FnMut(AppLifecyclePhase)>) {
        *self.state.on_lifecycle.borrow_mut() = Some(callback);
    }

    fn on_memory_warning(&self, callback: Box<dyn FnMut()>) {
        *self.state.on_memory_warning.borrow_mut() = Some(callback);
    }

    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}

    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}

    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}

    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}

    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}

    fn thermal_state(&self) -> ThermalState {
        self.thermal_state.get()
    }

    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        *self.state.on_thermal_state_change.borrow_mut() = Some(callback);
    }

    fn power_mode(&self) -> PowerMode {
        self.power_mode.get()
    }

    fn on_power_mode_change(&self, callback: Box<dyn FnMut()>) {
        *self.state.on_power_mode_change.borrow_mut() = Some(callback);
    }

    fn prevent_idle_sleep(&self, _reason: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }

    fn app_path(&self) -> Result<PathBuf> {
        std::env::current_exe()?
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("application executable has no bundle directory"))
    }

    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        Ok(self.app_path()?.join(name))
    }

    fn set_cursor_style(&self, _style: CursorStyle) {}

    fn hide_cursor_until_mouse_moves(&self) {}

    fn is_cursor_visible(&self) -> bool {
        false
    }

    fn should_auto_hide_scrollbars(&self) -> bool {
        true
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.state
            .native_paste
            .borrow()
            .clone()
            .or_else(|| super::ffi::host_read_clipboard().map(ClipboardItem::new_string))
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(text) = item.text() {
            super::ffi::host_write_clipboard(&text);
        }
    }

    fn write_credentials(&self, _url: &str, _username: &str, _password: &[u8]) -> Task<Result<()>> {
        no_credentials()
    }

    fn read_credentials(&self, _url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        no_credentials()
    }

    fn delete_credentials(&self, _url: &str) -> Task<Result<()>> {
        no_credentials()
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(IosKeyboardLayout)
    }

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}
