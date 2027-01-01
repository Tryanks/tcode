use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use fuju::native::winit::window::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::IntersectRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, FindWindowW,
    GW_HWNDPREV, GWL_EXSTYLE, GWLP_USERDATA, GetSystemMetrics, GetWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, HICON, HMENU, IMAGE_ICON, IsIconic, IsWindowVisible, LR_DEFAULTCOLOR,
    LoadImageW, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSGFLT_ALLOW, PostMessageW,
    RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow,
    SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_NULL,
    WM_USER, WNDCLASSW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use super::Event;
use super::menu::{Action, Entry, Menu};

const CLASS: PCWSTR = w!("TcodeTray");
const APP_ICON: u16 = 1;
const ICON_ID: u32 = 1;
const FROM_ICON: u32 = WM_APP + 1;
const RAISE: u32 = WM_APP + 2;
const OPEN_MENU: u32 = WM_APP + 3;
const NIN_KEYSELECT: u32 = WM_USER + 1;

struct State {
    events: async_channel::Sender<Event>,
    double_click: Cell<bool>,
    menu: RefCell<Menu>,
    icon: HICON,
    taskbar_created: u32,
}

pub(super) struct Icon {
    window: HWND,
    state: Rc<State>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn window_title(data_dir: &Path) -> Vec<u16> {
    let path = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    wide(&path.to_string_lossy())
}

pub(crate) fn raise_running(data_dir: &Path) -> bool {
    let title = window_title(data_dir);
    // SAFETY: both names are NUL-terminated and outlive the calls; the window
    // belongs to another process and is only posted a message.
    unsafe {
        let Ok(window) = FindWindowW(CLASS, PCWSTR(title.as_ptr())) else {
            return false;
        };
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        PostMessageW(Some(window), RAISE, WPARAM(0), LPARAM(0)).is_ok()
    }
}

pub(crate) fn in_front(window: &Window) -> bool {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
    else {
        return false;
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let Some(shown) = shown_at(window) else {
        return false;
    };
    let mut above = window;
    // SAFETY: each call takes a window handle by value and reports one that is
    // gone as an error.
    while let Ok(next) = unsafe { GetWindow(above, GW_HWNDPREV) } {
        above = next;
        // SAFETY: as above.
        let style = unsafe { GetWindowLongPtrW(above, GWL_EXSTYLE) } as u32;
        if style & (WS_EX_TOPMOST.0 | WS_EX_TRANSPARENT.0) != 0 {
            continue;
        }
        let mut process = 0;
        // SAFETY: as above; `process` outlives the call.
        unsafe { GetWindowThreadProcessId(above, Some(&mut process)) };
        if process == std::process::id() {
            continue;
        }
        if let Some(covers) = shown_at(above) {
            let mut overlap = RECT::default();
            // SAFETY: the three rectangles outlive the call.
            if unsafe { IntersectRect(&mut overlap, &shown, &covers) }.as_bool() {
                return false;
            }
        }
    }
    true
}

fn shown_at(window: HWND) -> Option<RECT> {
    let mut cloaked = 0_u32;
    let mut bounds = RECT::default();
    // SAFETY: the handle is passed by value, and each attribute is written to a
    // local of the size given with it.
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of_val(&cloaked) as u32,
        );
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut bounds).cast(),
            size_of_val(&bounds) as u32,
        )
        .ok()?;
    }
    (cloaked == 0).then_some(bounds)
}

impl Icon {
    pub(super) fn new(events: async_channel::Sender<Event>) -> Result<Self, String> {
        let data_dir = tcode_services::store::data_dir().map_err(|error| error.to_string())?;
        let title = window_title(&data_dir);
        // SAFETY: the class name, procedure and module live as long as the
        // process; `title` outlives the call it is passed to.
        let (window, icon, taskbar_created) = unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)
                .map_err(|error| error.to_string())?
                .into();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(receive),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            });
            let icon = LoadImageW(
                Some(instance),
                PCWSTR(APP_ICON as usize as *const u16),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .map_err(|error| error.to_string())?;
            let icon = HICON(icon.0);
            let window = CreateWindowExW(
                Default::default(),
                CLASS,
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(|error| {
                let _ = DestroyIcon(icon);
                error.to_string()
            })?;
            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = ChangeWindowMessageFilterEx(window, taskbar_created, MSGFLT_ALLOW, None);
            (window, icon, taskbar_created)
        };
        let state = Rc::new(State {
            events,
            double_click: Cell::default(),
            menu: RefCell::default(),
            icon,
            taskbar_created,
        });
        // SAFETY: `window` is this thread's own. The pointer stays valid until
        // `Icon::drop` clears it, because `Icon` holds the `Rc`.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(&state) as isize) };
        state.add(window);
        Ok(Self { window, state })
    }

    pub(super) fn show(&mut self, menu: &Menu) {
        *self.state.menu.borrow_mut() = menu.clone();
        let data = self.state.describe(self.window);
        // SAFETY: `data` is a complete description of this window's own icon.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: the window and icon are this `Icon`'s own and are not used
        // again; the state pointer is cleared before the window goes.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.state.describe(self.window));
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.window);
            let _ = DestroyIcon(self.state.icon);
        }
    }
}

impl State {
    fn describe(&self, window: HWND) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: FROM_ICON,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip: Vec<u16> = self.menu.borrow().tooltip.encode_utf16().collect();
        let kept = tip.len().min(data.szTip.len() - 1);
        data.szTip[..kept].copy_from_slice(&tip[..kept]);
        data
    }

    fn add(&self, window: HWND) {
        let mut data = self.describe(window);
        // SAFETY: `data` is a complete description of this window's own icon.
        let added = unsafe {
            Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
        };
        if added {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // SAFETY: as above.
            let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
        }
        let _ = self.events.try_send(Event::Available(added));
    }

    fn choose(&self, window: HWND, x: i32, y: i32) {
        let mut actions = Vec::new();
        // SAFETY: the menu is created, filled, tracked and destroyed here, and
        // each label outlives the call that copies it.
        let chosen = unsafe {
            let Ok(popup) = CreatePopupMenu() else {
                return;
            };
            fill(popup, &self.menu.borrow().entries, &mut actions);
            let _ = SetForegroundWindow(window);
            let chosen = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                x,
                y,
                None,
                window,
                None,
            );
            let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(popup);
            chosen.0
        };
        let chosen = usize::try_from(chosen)
            .ok()
            .and_then(|id| actions.into_iter().nth(id.checked_sub(1)?));
        if let Some(action) = chosen {
            let _ = self.events.try_send(Event::Chosen(action));
        }
    }
}

/// # Safety
///
/// `popup` must be a live menu of this thread.
unsafe fn fill(popup: HMENU, entries: &[Entry], actions: &mut Vec<Action>) {
    fn choice(actions: &mut Vec<Action>, action: Action) -> usize {
        actions.push(action);
        actions.len()
    }
    for entry in entries {
        let (flags, id, label) = match entry {
            Entry::Separator => (MF_SEPARATOR, 0, String::new()),
            Entry::Heading(label) => (MF_STRING | MF_GRAYED, 0, label.clone()),
            Entry::Item { label, action } => {
                (MF_STRING, choice(actions, action.clone()), label.clone())
            }
            Entry::Thread(thread) => {
                let mut label = thread.short_title();
                let detail = thread.detail();
                if !detail.is_empty() {
                    label.push('\t');
                    label.push_str(&detail);
                }
                let action = Action::Thread(thread.id.clone());
                (MF_STRING, choice(actions, action), label)
            }
            Entry::Submenu { label, entries } => {
                // SAFETY: the submenu is filled here, then owned by the menu it
                // is added to, which destroys it.
                let submenu = unsafe {
                    let Ok(submenu) = CreatePopupMenu() else {
                        continue;
                    };
                    fill(submenu, entries, actions);
                    submenu
                };
                (MF_STRING | MF_POPUP, submenu.0 as usize, label.clone())
            }
        };
        let label = wide(&label.replace('&', "&&"));
        // SAFETY: the caller's menu is live, and `label` outlives the call.
        let _ = unsafe { AppendMenuW(popup, flags, id, PCWSTR(label.as_ptr())) };
    }
}

extern "system" fn receive(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the slot holds null or the pointer `Icon::new` took from a live
    // `Rc`, cleared before that `Rc` goes. Taking a count keeps the state alive
    // through the menu's own message loop, in which the `Icon` may be dropped.
    let state = unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
        (!state.is_null()).then(|| {
            Rc::increment_strong_count(state);
            Rc::from_raw(state)
        })
    };
    let Some(state) = state else {
        // SAFETY: the arguments are the ones this procedure was called with.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        FROM_ICON => match lparam.0 as u32 & 0xffff {
            WM_LBUTTONDOWN => state.double_click.set(false),
            WM_LBUTTONDBLCLK => state.double_click.set(true),
            NIN_SELECT if !state.double_click.get() => {
                let _ = state.events.try_send(Event::Clicked);
            }
            NIN_KEYSELECT => {
                let _ = state.events.try_send(Event::Chosen(Action::Open));
            }
            WM_CONTEXTMENU => {
                // SAFETY: the message goes to this thread's own window.
                let _ = unsafe { PostMessageW(Some(window), OPEN_MENU, wparam, LPARAM(0)) };
            }
            _ => {}
        },
        OPEN_MENU => {
            let x = (wparam.0 & 0xffff) as i16;
            let y = (wparam.0 >> 16 & 0xffff) as i16;
            state.choose(window, x.into(), y.into());
        }
        RAISE => {
            let _ = state.events.try_send(Event::Chosen(Action::Open));
        }
        WM_CLOSE => {
            let _ = state.events.try_send(Event::Chosen(Action::Quit));
        }
        _ if message == state.taskbar_created => state.add(window),
        // SAFETY: the arguments are the ones this procedure was called with.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
