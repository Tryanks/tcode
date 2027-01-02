use std::{io, path::Path};

use async_channel::Sender;
use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly as _, define_class,
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem};
use objc2_core_services::{kAEReopenApplication, kCoreEventClass};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSBundle, NSError, NSObject, NSString,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use tcode_ui::{session::Notification, tr};

use super::{Action, Window};

define_class!(
    // SAFETY: All callbacks only enqueue owned actions. UserNotifications may call from any thread.
    #[unsafe(super(NSObject))]
    #[name = "TcodeApplicationActions"]
    #[ivars = Sender<Action>]
    struct Target;

    impl Target {
        #[unsafe(method(quit:))]
        fn quit(&self, _: &AnyObject) {
            let _ = self.ivars().try_send(Action::Quit);
        }

        #[unsafe(method(show:))]
        fn show(&self, _: &AnyObject) {
            let _ = self.ivars().try_send(Action::Show);
        }

        #[unsafe(method(reopen:reply:))]
        fn reopen(&self, _: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            let _ = self.ivars().try_send(Action::Show);
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl UNUserNotificationCenterDelegate for Target {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn response(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, finish: &DynBlock<dyn Fn()>) {
            let tag = response.notification().request().identifier();
            let _ = self.ivars().try_send(Action::Open(tag.to_string()));
            finish.call(());
        }

        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(&self, _: &UNUserNotificationCenter, _: &UNNotification, finish: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            let style = UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List;
            finish.call((style,));
        }
    }
);

pub(super) struct Integration {
    center: Option<Retained<UNUserNotificationCenter>>,
    _target: Retained<Target>,
}

impl Integration {
    pub(super) fn install(_: &Window, events: Sender<Action>) -> Self {
        let main = MainThreadMarker::new().expect("native window on main thread");
        let target = Target::alloc().set_ivars(events);
        // SAFETY: NSObject initialization preserves our ivars.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        let menu = NSMenu::new(main);
        for (name, label, selector, key) in [
            (tr!("app.name"), tr!("quit.menu_item"), sel!(quit:), "q"),
            (tr!("app.window_menu"), tr!("app.name"), sel!(show:), "0"),
        ] {
            let item = NSMenuItem::new(main);
            let submenu = NSMenu::initWithTitle(NSMenu::alloc(main), &NSString::from_str(&name));
            // SAFETY: Both selectors take the sending menu item. Integration owns the target.
            unsafe {
                let action = submenu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(&label),
                    Some(selector),
                    &NSString::from_str(key),
                );
                action.setTarget(Some(&target));
            }
            item.setSubmenu(Some(&submenu));
            menu.addItem(&item);
        }
        NSApplication::sharedApplication(main).setMainMenu(Some(&menu));
        // SAFETY: The handler accepts the event and reply descriptors and lives until removal.
        unsafe {
            NSAppleEventManager::sharedAppleEventManager()
                .setEventHandler_andSelector_forEventClass_andEventID(
                    &target,
                    sel!(reopen:reply:),
                    kCoreEventClass,
                    kAEReopenApplication,
                );
        }
        let center = NSBundle::mainBundle().bundleIdentifier().map(|_| {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            center.setDelegate(Some(ProtocolObject::from_ref(&*target)));
            center
        });
        Self {
            center,
            _target: target,
        }
    }

    pub(super) fn notify(&self, notification: Notification) {
        let Some(center) = &self.center else { return };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notification.title));
        content.setBody(&NSString::from_str(&notification.body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notification.tag),
            &content,
            None,
        );
        let submit = RcBlock::new(move |granted: Bool, _: *mut NSError| {
            if granted.as_bool() {
                UNUserNotificationCenter::currentNotificationCenter()
                    .addNotificationRequest_withCompletionHandler(&request, None);
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &submit,
        );
    }

    pub(super) fn withdraw(&self, tag: &str) {
        if let Some(center) = &self.center {
            let identifiers = NSArray::from_retained_slice(&[NSString::from_str(tag)]);
            center.removePendingNotificationRequestsWithIdentifiers(&identifiers);
            center.removeDeliveredNotificationsWithIdentifiers(&identifiers);
        }
    }
}

impl Drop for Integration {
    fn drop(&mut self) {
        if let Some(center) = &self.center {
            center.setDelegate(None);
        }
        NSAppleEventManager::sharedAppleEventManager()
            .removeEventHandlerForEventClass_andEventID(kCoreEventClass, kAEReopenApplication);
    }
}

pub(super) fn accessory(enabled: bool) {
    let main = MainThreadMarker::new().expect("native window on main thread");
    let app = NSApplication::sharedApplication(main);
    let policy = if enabled {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    };
    if app.activationPolicy() != policy {
        app.setActivationPolicy(policy);
    }
}

pub(super) fn bell() {
    objc2_app_kit::NSBeep();
}

pub(super) fn reveal(path: &Path) -> io::Result<()> {
    tcode_services::process::command("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(drop)
}
