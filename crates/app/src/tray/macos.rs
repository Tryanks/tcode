use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_app_kit::{
    NSCellImagePosition, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSData, NSObject, NSSize, NSString};

use super::Event;
use super::menu::{Action, Entry, Menu};

const TEMPLATE: &[u8] = include_bytes!("../../../../assets/icons/app/tray-template.png");

struct Choices {
    events: async_channel::Sender<Event>,
    entries: RefCell<Vec<Entry>>,
    actions: RefCell<Vec<Action>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Target` does not
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TcodeTrayTarget"]
    #[ivars = Choices]
    struct Target;

    impl Target {
        // SAFETY: the signature is the one AppKit calls a menu item's action with.
        #[unsafe(method(choose:))]
        fn choose(&self, sender: &NSMenuItem) {
            let choices = self.ivars();
            let chosen = usize::try_from(sender.tag())
                .ok()
                .and_then(|index| choices.actions.borrow().get(index).cloned());
            if let Some(action) = chosen {
                let _ = choices.events.try_send(Event::Chosen(action));
            }
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &NSMenu) {
            menu.removeAllItems();
            self.ivars().actions.borrow_mut().clear();
            self.fill(menu, &self.ivars().entries.borrow());
        }
    }
);

impl Target {
    fn fill(&self, menu: &NSMenu, entries: &[Entry]) {
        let main = self.mtm();
        for entry in entries {
            let item = match entry {
                Entry::Separator => NSMenuItem::separatorItem(main),
                Entry::Heading(label) => {
                    NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(label), main)
                }
                Entry::Item { label, action } => self.item(label, action.clone()),
                Entry::Thread(thread) => {
                    let title = thread.short_title();
                    let item = self.item(&title, Action::Thread(thread.id.clone()));
                    let detail = thread.detail();
                    if !detail.is_empty() {
                        item.setSubtitle(Some(&NSString::from_str(&detail)));
                    }
                    if title != thread.title {
                        item.setToolTip(Some(&NSString::from_str(&thread.title)));
                    }
                    item
                }
                Entry::Submenu { label, entries } => {
                    let submenu = NSMenu::new(main);
                    self.fill(&submenu, entries);
                    let item = NSMenuItem::new(main);
                    item.setTitle(&NSString::from_str(label));
                    item.setSubmenu(Some(&submenu));
                    item
                }
            };
            menu.addItem(&item);
        }
    }

    fn item(&self, label: &str, action: Action) -> Retained<NSMenuItem> {
        let mut actions = self.ivars().actions.borrow_mut();
        let index = actions.len();
        actions.push(action);
        // SAFETY: `choose:` is the action `Target` declares, and takes the sending item.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(label),
                Some(sel!(choose:)),
                &NSString::new(),
            )
        };
        let target: &AnyObject = self;
        // SAFETY: the item holds its target weakly, and `Icon` keeps the
        // target alive as long as the menu that holds the item.
        unsafe { item.setTarget(Some(target)) };
        item.setTag(index as isize);
        item
    }
}

pub(super) struct Icon {
    item: Retained<NSStatusItem>,
    target: Retained<Target>,
    main: MainThreadMarker,
}

impl Icon {
    pub(super) fn new(events: async_channel::Sender<Event>) -> Result<Self, String> {
        let main = MainThreadMarker::new().ok_or("not on the main thread")?;
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(TEMPLATE))
            .ok_or("the menu bar image could not be read")?;
        image.setSize(NSSize::new(18., 18.));
        image.setTemplate(true);
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(main);
        item.setMenu(Some(&menu));
        let button = item.button(main).ok_or("the menu bar item has no button")?;
        button.setImage(Some(&image));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
        let target = Target::alloc(main).set_ivars(Choices {
            events: events.clone(),
            entries: RefCell::default(),
            actions: RefCell::default(),
        });
        // SAFETY: `init` is NSObject's initializer, called once on a fresh allocation.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        let _ = events.try_send(Event::Available(true));
        Ok(Self { item, target, main })
    }

    pub(super) fn show(&mut self, menu: &Menu) {
        if let Some(button) = self.item.button(self.main) {
            let count = match menu.waiting {
                0 => String::new(),
                count => count.to_string(),
            };
            button.setTitle(&NSString::from_str(&count));
            button.setToolTip(Some(&NSString::from_str(&menu.tooltip)));
        }
        self.target
            .ivars()
            .entries
            .borrow_mut()
            .clone_from(&menu.entries);
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
