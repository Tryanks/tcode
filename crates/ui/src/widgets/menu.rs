use crate::dsl::StyledUiExt as _;
use crate::motion::STEP;
use std::path::Path;
use std::rc::Rc;

use crate::motion::Instant;
use gpui::{
    Action, Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, DismissEvent,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, RenderOnce,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Window, deferred, div, point, prelude::FluentBuilder, px,
};
use gpui_base::actions::{Cancel, Confirm, SelectDown, SelectUp};

use crate::image_save::SavableImage;
use crate::overlay::OverlayExt as _;
use crate::typography::TextRole as _;
use crate::{
    icon::{Icon, IconName},
    scroll::ScrollableElement as _,
    theme::ActiveTheme as _,
};

const CONTEXT: &str = "TcodePopupMenu";

crate::actions!(tcode_menu =>
    pub struct CopyText(pub String);
    pub struct OpenUrl(pub String);
    pub struct OpenPath(pub String);
    pub struct OpenPathInZed {
        pub path: String,
        pub host: Option<crate::store::HostKey>,
    }
    pub struct RevealPath(pub String);
    pub struct DownloadPath(pub String);
    pub struct SaveText { pub name: String, pub text: String }
);

#[derive(Action, Clone, PartialEq)]
#[action(namespace = tcode_menu, no_json)]
pub(crate) struct SaveImage {
    image: SavableImage,
    title: String,
}

macro_rules! menu_items {
    ($menu:expr $(,)?) => {
        $menu
    };
    ($menu:expr, sep $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.separator() $(, $($rest)*)?)
    };
    ($menu:expr, label($text:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.label($text) $(, $($rest)*)?)
    };
    ($menu:expr, item($label:expr, $act:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.menu($label, $act) $(, $($rest)*)?)
    };
    ($menu:expr, item_en($label:expr, $act:expr, $en:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.menu_with_enable($label, $act, $en) $(, $($rest)*)?)
    };
    ($menu:expr, icon($label:expr, $ic:expr, $act:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.menu_with_icon($label, $ic, $act) $(, $($rest)*)?)
    };
    ($menu:expr, icon_en($label:expr, $ic:expr, $act:expr, $en:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.menu_with_icon_and_enable($label, $ic, $act, $en) $(, $($rest)*)?)
    };
    ($menu:expr, check($label:expr, $on:expr, $act:expr $(,)?) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!($menu.menu_with_check($label, $on, $act) $(, $($rest)*)?)
    };
    ($menu:expr, if $cond:expr => $arm:ident($($args:tt)*) $(, $($rest:tt)*)?) => {
        $crate::widgets::menu::menu_items!(
            $menu.when($cond, |m| $crate::widgets::menu::menu_items!(m, $arm($($args)*)))
            $(, $($rest)*)?
        )
    };
}
pub(crate) use menu_items;

pub fn open_in_zed(path: &Path, window: &mut Window, cx: &mut App) {
    if !matches!(crate::remote::open_in_editor(path, cx), Some(Ok(()))) {
        window.notify_error(crate::tr!("errors.zed_cli_missing"), cx);
    }
}

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
    ]);
}

fn current_host(cx: &App) -> crate::store::ImageHost {
    crate::shell::current_store(cx).map_or(crate::store::ImageHost::NONE, |store| {
        store.read(cx).image_host()
    })
}

enum MenuItem {
    Separator,
    Label(SharedString),
    Item {
        label: Option<SharedString>,
        icon: Option<IconName>,
        render: Option<ItemRenderer>,
        action: Box<dyn Action>,
        disabled: bool,
        checked: bool,
    },
}

pub struct PopupMenu {
    touch: bool,
    focus: FocusHandle,
    items: Vec<MenuItem>,
    selected: Option<usize>,
    scroll: ScrollHandle,
    reveal: Option<(Point<Pixels>, Point<Pixels>, Instant)>,
    after_choose: Option<AfterChoose>,
}
impl FluentBuilder for PopupMenu {}

impl PopupMenu {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            touch: false,
            focus: cx.focus_handle(),
            items: Vec::new(),
            selected: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            after_choose: None,
        }
    }
    fn build(
        window: &mut Window,
        cx: &mut App,
        builder: impl Fn(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let menu = Self::new(cx);
            let mut menu = builder(menu, window, cx);
            menu.place_path_items(cx);
            menu
        })
    }
    pub fn menu(self, label: impl Into<SharedString>, action: impl Action) -> Self {
        self.menu_boxed(label, Box::new(action))
    }
    pub fn menu_boxed(self, label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        self.menu_with_enable_boxed(label, action, true)
    }
    pub fn menu_with_enable(
        self,
        label: impl Into<SharedString>,
        action: impl Action,
        enable: bool,
    ) -> Self {
        self.menu_with_enable_boxed(label, Box::new(action), enable)
    }
    pub fn menu_with_enable_boxed(
        mut self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        enable: bool,
    ) -> Self {
        self.items.push(MenuItem::Item {
            label: Some(label.into()),
            icon: None,
            render: None,
            action,
            disabled: !enable,
            checked: false,
        });
        self
    }
    pub fn menu_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: IconName,
        action: impl Action,
    ) -> Self {
        self.menu_with_icon_and_enable(label, icon, action, true)
    }
    pub fn menu_with_icon_and_enable(
        self,
        label: impl Into<SharedString>,
        icon: IconName,
        action: impl Action,
        enable: bool,
    ) -> Self {
        let mut menu = self.menu_with_enable(label, action, enable);
        if let Some(MenuItem::Item { icon: slot, .. }) = menu.items.last_mut() {
            *slot = Some(icon);
        }
        menu
    }
    pub fn menu_with_check(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        action: impl Action,
    ) -> Self {
        self.items.push(MenuItem::Item {
            label: Some(label.into()),
            icon: None,
            render: None,
            action: Box::new(action),
            disabled: false,
            checked,
        });
        self
    }
    pub fn menu_element<F, E>(mut self, action: impl Action, builder: F) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.items.push(MenuItem::Item {
            label: None,
            icon: None,
            render: Some(Rc::new(move |window, cx| {
                builder(window, cx).into_any_element()
            })),
            action: Box::new(action),
            disabled: false,
            checked: false,
        });
        self
    }
    pub fn disable_items_except(mut self, keep: impl Fn(&dyn Action) -> bool) -> Self {
        for item in &mut self.items {
            if let MenuItem::Item {
                action, disabled, ..
            } = item
                && !keep(action.as_ref())
            {
                *disabled = true;
            }
        }
        self
    }
    pub fn after_choose(mut self, then: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.after_choose = Some(Rc::new(then));
        self
    }
    pub fn label(mut self, text: impl Into<SharedString>) -> Self {
        self.items.push(MenuItem::Label(text.into()));
        self
    }
    pub fn separator(mut self) -> Self {
        if !self.items.is_empty() && !matches!(self.items.last(), Some(MenuItem::Separator)) {
            self.items.push(MenuItem::Separator);
        }
        self
    }
    fn place_path_items(&mut self, cx: &App) {
        let entry = crate::remote::ZedEntry::current(cx);
        let store = crate::shell::current_store(cx);
        let store = store.as_ref().map(|store| store.read(cx));
        let elsewhere = store.is_some_and(|store| store.is_remote());
        let saves_image = self.items.iter().any(|item| {
            matches!(item, MenuItem::Item { action, .. } if action.as_any().is::<SaveImage>())
        });
        let downloads = elsewhere && !saves_image && crate::save_file::supported(cx);
        self.items.retain_mut(|item| {
            let MenuItem::Item { label, action, .. } = item else {
                return true;
            };
            if elsewhere && (action.as_any().is::<RevealPath>() || action.as_any().is::<OpenPath>())
            {
                return false;
            }
            if action.as_any().is::<DownloadPath>() {
                return downloads;
            }
            let Some(open) = action.as_any().downcast_ref::<OpenPathInZed>() else {
                return true;
            };
            if open.host.is_some() {
                return true;
            }
            let Some(entry) = &entry else {
                return false;
            };
            *label = Some(crate::tr!(entry.label).into());
            *action = Box::new(OpenPathInZed {
                path: open.path.clone(),
                host: Some(entry.host.clone()),
            });
            true
        });
        self.items.dedup_by(|next, kept| {
            matches!((kept, next), (MenuItem::Separator, MenuItem::Separator))
        });
        if matches!(self.items.first(), Some(MenuItem::Separator)) {
            self.items.remove(0);
        }
        if matches!(self.items.last(), Some(MenuItem::Separator)) {
            self.items.pop();
        }
    }
    pub(crate) fn save_image(
        self,
        image: SavableImage,
        title: impl Into<String>,
        cx: &App,
    ) -> Self {
        let title = title.into();
        self.when(crate::image_save::supported(cx), |menu| {
            menu.menu(
                crate::tr_s!("image_viewer.save"),
                SaveImage { image, title },
            )
        })
    }
    pub(crate) fn save_text(
        self,
        label: impl Into<SharedString>,
        name: impl Into<String>,
        text: impl Into<String>,
        cx: &App,
    ) -> Self {
        self.when(crate::save_file::supported(cx), |menu| {
            menu.menu(
                label,
                SaveText {
                    name: name.into(),
                    text: text.into(),
                },
            )
        })
    }
    pub fn path_items(self, path: &str, base_dir: Option<&Path>) -> Self {
        self.menu(
            crate::tr_s!("chat.download_file"),
            DownloadPath(path.to_string()),
        )
        .folder_items(path, base_dir)
    }
    pub fn folder_items(self, path: &str, base_dir: Option<&Path>) -> Self {
        let relative = base_dir
            .map(|base_dir| crate::workspace_walk::relativize_to_workspace(path, base_dir))
            .filter(|relative| relative != path);
        menu_items!(
            self,
            item(crate::tr_s!("chat.open"), OpenPath(path.to_string())),
            item(
                crate::tr_s!("chat.open_zed"),
                OpenPathInZed {
                    path: path.to_string(),
                    host: None,
                },
            ),
            item(
                crate::tr_s!("chat.reveal_in_file_manager"),
                RevealPath(path.to_string()),
            ),
            sep,
            item(crate::tr_s!("chat.copy_path"), CopyText(path.to_string())),
        )
        .when_some(relative, |menu, relative| {
            menu.menu(
                crate::tr_s!("markdown.path_copy_relative"),
                CopyText(relative),
            )
        })
    }
    pub fn selection_items(self, selected: String, select_all: bool) -> Self {
        let has_selection = !selected.is_empty();
        menu_items!(
            self,
            item_en(crate::tr_s!("edit_menu.copy"), CopyText(selected), has_selection),
            if select_all => item(
                crate::tr_s!("edit_menu.select_all"),
                gpui_base::input::SelectAll,
            ),
        )
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    fn clickable(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                matches!(
                    item,
                    MenuItem::Item {
                        disabled: false,
                        ..
                    }
                )
                .then_some(i)
            })
            .collect()
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(MenuItem::Item {
            action,
            disabled: false,
            ..
        }) = self.items.get(index)
        else {
            return;
        };
        window.dispatch_action(action.boxed_clone(), cx);
        cx.emit(DismissEvent);
        if let Some(then) = self.after_choose.clone() {
            window.defer(cx, move |window, cx| then(window, cx));
        }
    }
    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected {
            self.choose(index, window, cx);
        }
    }
    fn up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let items = self.clickable();
        if !items.is_empty() {
            let position = self
                .selected
                .and_then(|selected| items.iter().position(|i| *i == selected))
                .unwrap_or(0);
            self.select(items[(position + items.len() - 1) % items.len()], cx);
        }
    }
    fn down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let items = self.clickable();
        if !items.is_empty() {
            let position = self
                .selected
                .and_then(|selected| items.iter().position(|i| *i == selected))
                .map(|i| i + 1)
                .unwrap_or(0);
            self.select(items[position % items.len()], cx);
        }
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        let viewport = self.scroll.bounds();
        match self.scroll.bounds_for_item(index) {
            Some(item) if !cx.reduce_motion() => {
                let from = self.scroll.offset();
                let shift = if item.top() < viewport.top() {
                    viewport.top() - item.top()
                } else if item.bottom() > viewport.bottom() {
                    viewport.bottom() - item.bottom()
                } else {
                    px(0.)
                };
                if shift != px(0.) {
                    let to = point(from.x, from.y + shift);
                    self.reveal = Some((from, to, cx.background_executor().now()));
                }
            }
            _ => self.scroll.scroll_to_item(index),
        }
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for PopupMenu {}
impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PopupMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((from, to, since)) = self.reveal {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(since);
            let progress = crate::motion::Curve::new(STEP).progress(elapsed);
            self.scroll
                .set_offset(point(from.x, from.y + (to.y - from.y) * progress));
            if progress < 1. {
                window.request_animation_frame();
            } else {
                self.reveal = None;
            }
        }
        if self.is_empty() {
            return crate::material::raised(div()).id("tcode-popup-menu");
        }
        let root = crate::on_actions!(
            crate::material::overlay_contour(div(), cx)
                .rounded(crate::material::radius_overlay(cx))
                .font_family(cx.theme().font_family.clone())
                .id("tcode-popup-menu")
                .debug_selector(|| "tcode-popup-menu".into())
                .key_context(CONTEXT)
                .track_focus(&self.focus),
            cx => Self::cancel, Self::confirm, Self::up, Self::down
        )
        .on_action(|action: &CopyText, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(action.0.clone()))
        })
        .on_action(|action: &SaveImage, window, cx| {
            crate::image_save::save(action.image.clone(), &action.title, window, cx)
        })
        .on_action(|action: &SaveText, window, cx| {
            crate::save_file::save_text(&action.name, &action.text, window, cx)
        })
        .on_action(|action: &OpenUrl, _, cx| cx.open_url(&action.0))
        .on_action(|action: &OpenPath, window, cx| {
            crate::host_file::open(current_host(cx), Path::new(&action.0), window, cx)
        })
        .on_action(|action: &DownloadPath, window, cx| {
            crate::host_file::download(current_host(cx), Path::new(&action.0), window, cx)
        })
        .on_action(|action: &OpenPathInZed, window, cx| {
            crate::remote::open_path_in_zed(
                action.host.as_ref(),
                Path::new(&action.path),
                window,
                cx,
            )
        })
        .on_action(|action: &RevealPath, _, cx| cx.reveal_path(Path::new(&action.0)))
        .flex()
        .flex_col()
        .min_w(px(160.))
        .max_w(px(420.))
        .occlude();
        let insets = crate::window_seam::content_insets(window);
        let max_height =
            (window.viewport_size().height - insets.top - insets.bottom - px(18.)).max(px(0.));
        let mut items = div()
            .id("tcode-popup-menu-items")
            .flex()
            .flex_col()
            .max_h(max_height)
            .p_1();
        for (index, item) in self.items.iter().enumerate() {
            match item {
                MenuItem::Separator => {
                    items = items.child(div().h(px(1.)).mx_1().my_1().bg(cx.theme().border))
                }
                MenuItem::Label(label) => {
                    items = items.child(crate::material::list_caption(label.clone(), false, cx));
                }
                MenuItem::Item {
                    label,
                    icon,
                    render,
                    action,
                    disabled,
                    checked,
                } => {
                    let selected = self.selected == Some(index);
                    let disabled = *disabled;
                    let content = render.as_ref().map(|render| render(window, cx));
                    let key = (!self.touch)
                        .then(|| super::Kbd::binding_for_action(action.as_ref(), None, window))
                        .flatten();
                    items = items.child(
                        crate::material::menu_item_frame(
                            self.touch,
                            if disabled {
                                crate::material::ItemFill::Inert
                            } else {
                                crate::material::ItemFill::highlight(selected, cx.theme().muted)
                            },
                            cx,
                        )
                        .text_body(self.touch, cx)
                        .id(("menu-item", index))
                        .debug_selector(move || format!("menu-item-{index}"))
                        .role(Role::MenuItem)
                        .when_some(label.clone(), |el, label| el.aria_label(label))
                        .when(selected && disabled, |el| el.bg(cx.theme().muted))
                        .when(disabled, |el| el.muted_fg(cx))
                        .when(!disabled, |el| {
                            el.on_click(cx.listener(move |this, _, window, cx| {
                                this.choose(index, window, cx)
                            }))
                        })
                        .child(div().flex_none().w_4().flex().justify_center().children(
                            match (*checked, icon.clone()) {
                                (true, _) => Some(Icon::new(IconName::Check)),
                                (false, Some(icon)) => Some(Icon::new(icon)),
                                (false, None) => None,
                            },
                        ))
                        .when_some(label.clone(), |el, label| el.child(super::fade_text(label)))
                        .when_some(content, |el, content| el.child(content))
                        .when_some(key, |el, key| {
                            el.child(
                                div()
                                    .flex_none()
                                    .ml_auto()
                                    .pl(cx.theme().tokens.spacing.md)
                                    .muted_fg(cx)
                                    .child(key.appearance(false)),
                            )
                        }),
                    );
                }
            }
        }
        root.child(items.overflow_y_scroll_area().track_scroll(&self.scroll))
    }
}

type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;
type ItemRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type AfterChoose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct MenuState {
    menu: Option<Entity<PopupMenu>>,
}

fn menu_popover<T>(
    id: ElementId,
    trigger: T,
    button: MouseButton,
    builder: MenuBuilder,
    touch: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement
where
    T: gpui::StatefulInteractiveElement + IntoElement + 'static,
{
    let menu_state =
        window.use_keyed_state((id.clone(), "menu-state"), cx, |_, _| MenuState::default());
    super::Popover::new(id)
        .appearance(false)
        .mouse_button(button)
        .overlay_closable(true)
        .on_open_change({
            let menu_state = menu_state.clone();
            move |open, _, cx| {
                if *open {
                    menu_state.update(cx, |state, _| state.menu = None);
                }
            }
        })
        .trigger_with(move |_, toggle, _, _| {
            trigger
                .when_some(toggle, |trigger, toggle| {
                    trigger.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                        toggle(window, cx);
                    })
                })
                .into_any_element()
        })
        .content(move |popover, window, cx| {
            if let Some(menu) = menu_state.read(cx).menu.clone() {
                return menu;
            }
            let menu = PopupMenu::build(window, cx, |mut menu, window, cx| {
                menu.touch = touch;
                builder(menu, window, cx)
            });
            if menu.read(cx).is_empty() {
                popover.dismiss(window, cx);
                return menu;
            }
            menu_state.update(cx, |state, _| state.menu = Some(menu.clone()));
            menu.focus_handle(cx).focus(window, cx);
            let popover = cx.entity().downgrade();
            window
                .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                    let _ = popover.update(cx, |state, cx| state.dismiss(window, cx));
                })
                .detach();
            menu
        })
}

pub trait ContextMenuExt:
    InteractiveElement + ParentElement + Styled + IntoElement + 'static
{
    #[track_caller]
    fn context_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> ContextMenu<Self>
    where
        Self: Sized,
    {
        let id = self
            .interactivity()
            .element_id
            .clone()
            .unwrap_or_else(|| ElementId::CodeLocation(*std::panic::Location::caller()));
        ContextMenu {
            id,
            trigger: self,
            builder: Rc::new(builder),
            touch: false,
            reveal: None,
        }
    }
}
impl<T: InteractiveElement + ParentElement + Styled + IntoElement + 'static> ContextMenuExt for T {}

#[derive(IntoElement)]
pub struct ContextMenu<T: InteractiveElement + ParentElement + Styled + IntoElement + 'static> {
    id: ElementId,
    trigger: T,
    builder: MenuBuilder,
    touch: bool,
    reveal: Option<(crate::motion::ListHover, SharedString)>,
}

impl<T: InteractiveElement + ParentElement + Styled + IntoElement + 'static> ContextMenu<T> {
    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }

    pub(crate) fn reveals(
        mut self,
        hover: &crate::motion::ListHover,
        item: impl Into<SharedString>,
    ) -> Self {
        self.reveal = Some((hover.clone(), item.into()));
        self
    }
}

#[derive(Default)]
struct ContextMenuState {
    menu: Option<Entity<PopupMenu>>,
    closing: bool,
    reveal: Option<crate::motion::HoverHold>,
    position: Point<Pixels>,
    _subscription: Option<Subscription>,
    _deferred: Option<gpui_base::DeferredPopover>,
}

impl<T: InteractiveElement + ParentElement + Styled + IntoElement + 'static> RenderOnce
    for ContextMenu<T>
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dismissal = crate::overlay::OutsideDismissal::new(self.id.clone(), window, cx);
        let state = window.use_keyed_state((self.id.clone(), "context-menu"), cx, |_, _| {
            ContextMenuState::default()
        });
        let builder = self.builder;
        let touch = self.touch;
        let reveal = self.reveal;
        let build = Rc::new(move |window: &mut Window, cx: &mut App| {
            let builder = builder.clone();
            PopupMenu::build(window, cx, |mut menu, window, cx| {
                menu.touch = touch;
                builder(menu, window, cx)
            })
        });
        let present = Rc::new(
            move |menu: Entity<PopupMenu>,
                  position: Point<Pixels>,
                  state: Entity<ContextMenuState>,
                  window: &mut Window,
                  cx: &mut App| {
                let previous_focus = window.focused(cx);
                let menu_focus = menu.focus_handle(cx);
                let deferred = gpui_base::GlobalState::register_deferred_popover(cx);
                let subscription = window.subscribe(&menu, cx, {
                    let state = state.downgrade();
                    move |_, _: &DismissEvent, window, cx| {
                        let _ = state.update(cx, |state, _| {
                            state.closing = true;
                            state._deferred = None;
                        });
                        if menu_focus.contains_focused(window, cx)
                            && let Some(previous) = &previous_focus
                        {
                            previous.focus(window, cx);
                        }
                        window.refresh();
                    }
                });
                menu.focus_handle(cx).focus(window, cx);
                state.update(cx, |state, _| {
                    state.menu = Some(menu);
                    state.closing = false;
                    state.position = position;
                    state._subscription = Some(subscription);
                    state._deferred = Some(deferred);
                });
                window.refresh();
            },
        );
        let mut trigger = self.trigger.on_mouse_down(MouseButton::Right, {
            let state = state.clone();
            let (build, present) = (build.clone(), present.clone());
            move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let (build, present) = (build.clone(), present.clone());
                let (position, state) = (event.position, state.clone());
                window.defer(cx, move |window, cx| {
                    let menu = build(window, cx);
                    if !menu.read(cx).is_empty() {
                        present(menu, position, state, window, cx);
                    }
                });
            }
        });
        if touch {
            let state = state.clone();
            trigger = trigger.child(
                gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |_, hitbox, window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::LongPressEvent, phase, window, cx| {
                                if phase != gpui::DispatchPhase::Bubble
                                    || event.phase != gpui::TouchPhase::Started
                                    || !hitbox.is_hovered(window)
                                {
                                    return;
                                }
                                let menu = build(window, cx);
                                if menu.read(cx).is_empty() {
                                    return;
                                }
                                window.capture_long_press(&state);
                                window.prevent_default();
                                cx.stop_propagation();
                                crate::haptics::long_press();
                                present(menu, event.position, state.clone(), window, cx);
                            },
                        );
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        trigger = trigger.child(dismissal.release_listener());
        let (menu, closing, position) = {
            let state = state.read(cx);
            (state.menu.clone(), state.closing, state.position)
        };
        let presence = menu.is_some().then(|| {
            let presence =
                crate::motion::appear((self.id.clone(), "context-menu"), !closing, window, cx);
            let held = !closing;
            crate::motion::hold_hover_layer(self.id, held, window, cx);
            if let Some((hover, item)) = reveal {
                state.update(cx, |state, cx| {
                    state.reveal =
                        held.then(|| state.reveal.take().unwrap_or_else(|| hover.hold(item, cx)));
                });
            }
            presence
        });
        if presence.is_some_and(|presence| !presence.should_render()) {
            state.update(cx, |state, _| {
                state.menu = None;
                state.closing = false;
                state._subscription = None;
            });
        }
        if let (Some(menu), Some(presence)) = (menu, presence)
            && presence.should_render()
        {
            let progress = presence.progress;
            let surface = div()
                .opacity(progress)
                .top(crate::motion::lift(progress))
                .child(crate::motion::faded::faded(progress, menu.clone()));
            let surface = if closing {
                surface.child(div().absolute().inset_0().occlude())
            } else {
                let pressed_menu = menu.clone();
                let pressed_out = gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |_, hitbox, window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::LongPressEvent, phase, window, cx| {
                                if phase.capture()
                                    && event.phase == gpui::TouchPhase::Started
                                    && !hitbox.is_hovered(window)
                                {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    pressed_menu.update(cx, |_, cx| cx.emit(DismissEvent));
                                }
                            },
                        );
                    },
                );
                surface
                    .child(pressed_out.absolute().inset_0())
                    .on_mouse_down_out(move |_, window, cx| {
                        dismissal.consume(window, cx);
                        menu.update(cx, |_, cx| cx.emit(DismissEvent));
                    })
            };
            trigger = trigger.child(
                deferred(
                    gpui_base::Positioner::corner(Anchor::TopLeft, position)
                        .margin(px(8.))
                        .occlude()
                        .child(surface),
                )
                .with_priority(gpui_base::POPUP_PRIORITY),
            );
        }
        trigger
    }
}

pub trait DropdownMenu: gpui::StatefulInteractiveElement + IntoElement + 'static {
    fn dropdown_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> DropdownMenuPopover<Self>
    where
        Self: Sized,
    {
        let id = self.interactivity().element_id.clone().unwrap_or(0.into());
        DropdownMenuPopover {
            id,
            trigger: self,
            builder: Rc::new(builder),
            touch: false,
        }
    }
}
impl<T: gpui::StatefulInteractiveElement + IntoElement + 'static> DropdownMenu for T {}

#[derive(IntoElement)]
pub struct DropdownMenuPopover<T: gpui::StatefulInteractiveElement + IntoElement + 'static> {
    id: ElementId,
    trigger: T,
    builder: MenuBuilder,
    touch: bool,
}
impl<T: gpui::StatefulInteractiveElement + IntoElement + 'static> DropdownMenuPopover<T> {
    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }
}
impl<T: gpui::StatefulInteractiveElement + IntoElement + 'static> RenderOnce
    for DropdownMenuPopover<T>
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        menu_popover(
            self.id,
            self.trigger,
            MouseButton::Left,
            self.builder,
            self.touch,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, size};

    fn touch(cx: &mut VisualTestContext, phase: gpui::TouchPhase, position: Point<Pixels>) {
        cx.simulate_event(gpui::TouchEvent {
            id: gpui::TouchId(1),
            phase,
            position,
            predicted_position: None,
            force: None,
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    type Press = Rc<std::cell::RefCell<Option<Box<dyn FnMut(&mut Window, &mut App)>>>>;

    #[derive(IntoElement)]
    struct AccessibleTrigger {
        button: gpui::Stateful<gpui::Div>,
        press: Press,
        node: Rc<std::cell::RefCell<Option<gpui::accesskit::Node>>>,
    }
    impl InteractiveElement for AccessibleTrigger {
        fn interactivity(&mut self) -> &mut gpui::Interactivity {
            self.button.interactivity()
        }
    }
    impl gpui::StatefulInteractiveElement for AccessibleTrigger {
        fn on_a11y_action(
            mut self,
            action: gpui::accesskit::Action,
            mut listener: impl FnMut(Option<&gpui::accesskit::ActionData>, &mut Window, &mut App)
            + 'static,
        ) -> Self {
            assert_eq!(action, gpui::accesskit::Action::Click);
            *self.press.borrow_mut() = Some(Box::new(move |window, cx| listener(None, window, cx)));
            let press = self.press.clone();
            self.button = self.button.on_a11y_action(action, move |_, window, cx| {
                press.borrow_mut().as_mut().unwrap()(window, cx);
            });
            self
        }
    }
    impl gpui_base::Selectable for AccessibleTrigger {
        fn selected(mut self, selected: bool) -> Self {
            self.button = self.button.aria_selected(selected);
            self
        }
        fn is_selected(&self) -> bool {
            false
        }
    }
    impl RenderOnce for AccessibleTrigger {
        fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
            use gpui::Element as _;
            let mut node = gpui::accesskit::Node::new(self.button.a11y_role().unwrap());
            self.button.write_a11y_info(&mut node);
            *self.node.borrow_mut() = Some(node);
            self.button
        }
    }
    struct AccessibleDropdown(Press, Rc<std::cell::RefCell<Option<gpui::accesskit::Node>>>);
    impl Render for AccessibleDropdown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            AccessibleTrigger {
                button: div()
                    .id("actions")
                    .role(gpui::Role::Button)
                    .aria_label("Actions for #716")
                    .child("Actions"),
                press: self.0.clone(),
                node: self.1.clone(),
            }
            .dropdown_menu(|menu, _, _| menu.menu("Choose", Cancel))
        }
    }

    #[gpui::test]
    fn named_desktop_dropdown_press_opens_menu(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let press = Press::default();
        let node = Rc::new(std::cell::RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let press = press.clone();
            let node = node.clone();
            move |_, _| AccessibleDropdown(press, node)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        {
            let node = node.borrow();
            let trigger = node.as_ref().expect("named dropdown trigger");
            assert_eq!(trigger.role(), gpui::accesskit::Role::Button);
            assert!(trigger.supports_action(gpui::accesskit::Action::Click));
        }
        assert!(cx.debug_bounds("tcode-popup-menu").is_none());
        cx.update(|window, cx| {
            press.borrow_mut().as_mut().expect("press action")(window, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("tcode-popup-menu").is_some());
    }

    struct MoreMenu;
    impl Render for MoreMenu {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().pt(px(200.)).child(
                crate::widgets::Button::new("more")
                    .label("More")
                    .debug_selector(|| "more-trigger".into())
                    .dropdown_menu(|menu, _, _| {
                        menu_items!(
                            menu,
                            icon(
                                "Copy link",
                                IconName::Copy,
                                CopyText("https://example.com/pr/716".into()),
                            ),
                            item(
                                "Open in browser",
                                OpenUrl("https://example.com/pr/716".into()),
                            ),
                        )
                    })
                    .touch(true),
            )
        }
    }

    #[gpui::test]
    fn a_touch_dropdown_delivers_its_action(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let (_, cx) = cx.add_window_view(|_, _| MoreMenu);
        cx.simulate_resize(size(px(393.), px(852.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = cx.debug_bounds("more-trigger").unwrap().center();
        touch(cx, gpui::TouchPhase::Started, trigger);
        touch(cx, gpui::TouchPhase::Ended, trigger);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let row = cx.debug_bounds("menu-item-0").expect("menu opens");
        touch(cx, gpui::TouchPhase::Started, row.center());
        touch(cx, gpui::TouchPhase::Ended, row.center());
        cx.run_until_parked();
        assert!(cx.debug_bounds("tcode-popup-menu").is_none());
        touch(cx, gpui::TouchPhase::Started, trigger);
        touch(cx, gpui::TouchPhase::Ended, trigger);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let row = cx.debug_bounds("menu-item-1").expect("menu reopens");
        touch(cx, gpui::TouchPhase::Started, row.center());
        touch(cx, gpui::TouchPhase::Ended, row.center());
        cx.run_until_parked();
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(
            (copied, cx.opened_url()),
            (
                Some("https://example.com/pr/716".into()),
                Some("https://example.com/pr/716".into())
            )
        );
    }

    struct TwoMenus;
    impl Render for TwoMenus {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let target = |name: &'static str| {
                div()
                    .id(name)
                    .debug_selector(move || name.into())
                    .size(px(60.))
                    .context_menu(|menu, _, _| menu.menu("Choose", Cancel))
                    .touch(true)
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_between()
                .child(target("first"))
                .child(target("second"))
        }
    }

    #[gpui::test]
    fn a_long_press_outside_an_open_menu_only_closes_it(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let (_, cx) = cx.add_window_view(|_, _| TwoMenus);
        crate::test_frames::resize_phone(cx);
        let mut opened = |target: &'static str| {
            crate::test_frames::long_press(cx, target);
            crate::test_frames::draw_settled(cx);
            cx.debug_bounds("tcode-popup-menu").map(|menu| menu.origin)
        };
        let first = opened("first").expect("the first menu opens");
        assert_eq!(opened("second"), None);
        assert_ne!(opened("second").expect("the second menu opens"), first);
    }
}
