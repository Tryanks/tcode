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
        Foundation::HWND,
        Graphics::Dwm::{DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute},
        System::Diagnostics::Debug::MessageBeep,
        UI::{Shell::SetCurrentProcessExplicitAppUserModelID, WindowsAndMessaging::MB_OK},
    },
    core::{HSTRING, IInspectable, Result},
};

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

pub(super) fn reveal(path: &Path) -> io::Result<()> {
    tcode_services::process::command("explorer.exe")
        .arg("/select,")
        .arg(path)
        .spawn()
        .map(drop)
}
