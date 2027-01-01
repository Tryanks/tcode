use std::{cell::RefCell, collections::HashMap, io, path::Path};

use super::{Action, Window};
use async_channel::Sender;
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use tcode_ui::session::Notification;
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Dwm::{DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute},
        System::Diagnostics::Debug::MessageBeep,
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Shell::{
                DefSubclassProc, RemoveWindowSubclass, SetCurrentProcessExplicitAppUserModelID,
                SetWindowSubclass,
            },
            WindowsAndMessaging::{
                GWL_STYLE, GetWindowLongW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
                HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed, MB_OK,
                SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME, WM_NCDESTROY, WM_NCHITTEST,
                WS_THICKFRAME,
            },
        },
    },
    core::{HSTRING, IInspectable, Result},
};

unsafe extern "system" fn resize_frame(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: Windows invokes the subclass for this live window and owns the message parameters.
    unsafe {
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(resize_frame), id);
        }
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if message != WM_NCHITTEST
            || result.0 != HTCLIENT as isize
            || IsZoomed(hwnd).as_bool()
            || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0
        {
            return result;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return result;
        }
        let dpi = GetDpiForWindow(hwnd);
        let padding = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let width = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + padding;
        let height = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + padding;
        let x = i32::from(lparam.0 as i16);
        let y = i32::from((lparam.0 >> 16) as i16);
        let horizontal = if x < rect.left + width {
            0
        } else if x >= rect.right - width {
            2
        } else {
            1
        };
        let vertical = if y < rect.top + height {
            0
        } else if y >= rect.bottom - height {
            2
        } else {
            1
        };
        let hits = [
            [HTTOPLEFT, HTTOP, HTTOPRIGHT],
            [HTLEFT, HTCLIENT, HTRIGHT],
            [HTBOTTOMLEFT, HTBOTTOM, HTBOTTOMRIGHT],
        ];
        LRESULT(hits[vertical][horizontal] as isize)
    }
}

pub(super) struct Integration {
    actions: Sender<Action>,
    notifier: Option<ToastNotifier>,
    active: RefCell<HashMap<String, ToastNotification>>,
}

impl Integration {
    pub(super) fn install(window: &Window, actions: Sender<Action>) -> Self {
        let id = HSTRING::from(crate::APP_ID);
        // SAFETY: The application ID is valid for the call and identifies this process.
        if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(&id) } {
            log::warn!("cannot assign application ID: {error}");
        }
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: The callback is static, uses no context and detaches at WM_NCDESTROY on the window thread.
            if !unsafe { SetWindowSubclass(hwnd, Some(resize_frame), 0, 0) }.as_bool() {
                log::warn!("the window resize frame is unavailable");
            }
            let backdrop = DWMSBT_MAINWINDOW;
            // SAFETY: This is the window's live handle and the attribute is a DWM_SYSTEMBACKDROP_TYPE.
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    std::ptr::from_ref(&backdrop).cast(),
                    std::mem::size_of_val(&backdrop) as u32,
                );
            }
        }
        if let Err(error) = windows_registry::CURRENT_USER
            .create(format!(
                r"Software\Classes\AppUserModelId\{}",
                crate::APP_ID
            ))
            .and_then(|key| key.set_string("DisplayName", "Tcode"))
        {
            log::warn!("could not register desktop notifications: {error}");
        }
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&id)
            .map_err(|error| {
                log::warn!("desktop notifications unavailable: {error}");
            })
            .ok();
        Self {
            actions,
            notifier,
            active: RefCell::default(),
        }
    }

    pub(super) fn notify(&self, notification: Notification) {
        if let Some(notifier) = &self.notifier
            && let Err(error) = self.show(notifier, notification)
        {
            log::warn!("could not show notification: {error}");
        }
    }

    fn show(&self, notifier: &ToastNotifier, notification: Notification) -> Result<()> {
        let document = XmlDocument::new()?;
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let xml = format!(
            r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
            escape(&notification.title),
            escape(&notification.body)
        );
        document.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        let tag = notification.tag.to_string();
        let actions = self.actions.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, _| {
                let _ = actions.try_send(Action::Open(tag.clone()));
                Ok(())
            },
        ))?;
        self.withdraw(&notification.tag);
        notifier.Show(&toast)?;
        self.active
            .borrow_mut()
            .insert(notification.tag.to_string(), toast);
        Ok(())
    }

    pub(super) fn withdraw(&self, tag: &str) {
        if let Some(toast) = self.active.borrow_mut().remove(tag)
            && let Some(notifier) = &self.notifier
        {
            let _ = notifier.Hide(&toast);
        }
    }
}

pub(super) fn bell() {
    // SAFETY: MB_OK requests the default system sound.
    let _ = unsafe { MessageBeep(MB_OK) };
}

fn shell_path(path: &Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf, Prefix};

    let mut components = path.components();
    let plain_prefix = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(disk) => Some(format!("{}:", char::from(disk)).into()),
            Prefix::VerbatimUNC(server, share) => {
                let mut prefix = std::ffi::OsString::from(r"\\");
                prefix.push(server);
                prefix.push(r"\");
                prefix.push(share);
                Some(prefix)
            }
            _ => None,
        },
        _ => None,
    };
    let path = match plain_prefix {
        Some(mut plain) => {
            plain.push(components.as_path());
            PathBuf::from(plain)
        }
        None => path.to_path_buf(),
    };
    std::path::absolute(&path)
        .unwrap_or(path)
        .components()
        .collect()
}

pub(super) fn reveal(path: &Path) -> io::Result<()> {
    let path = shell_path(path);
    if path.parent().is_none() {
        return open::that_detached(path);
    }
    tcode_services::process::command("explorer.exe")
        .arg("/select,")
        .arg(path)
        .spawn()
        .map(drop)
}

#[test]
fn explorer_receives_a_shell_path_for_a_worktree_or_a_tool_link() {
    for (path, shell) in [
        ("C:/work/src/../a file.rs", r"C:\work\a file.rs"),
        (r"\\?\C:\work\.\file.rs", r"C:\work\file.rs"),
        (
            r"\\?\UNC\server\share\folder\..\b.rs",
            r"\\server\share\b.rs",
        ),
    ] {
        assert_eq!(
            shell_path(Path::new(path)).as_os_str(),
            std::ffi::OsStr::new(shell)
        );
    }
}
