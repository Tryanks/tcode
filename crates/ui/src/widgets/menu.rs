use crate::ContextSpawnExt as _;
use crate::dsl::StyledUiExt as _;
use crate::motion::STEP;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use crate::motion::Instant;
use gpui::{
    Action, Anchor, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, DismissEvent,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render,
    RenderOnce, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, deferred, div, point, prelude::FluentBuilder, px,
};
use gpui_base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};

use crate::image_save::SavableImage;
use crate::overlay::OverlayExt as _;
use crate::typography::TextRole as _;
use crate::{
    icon::{Icon, IconName},
    scroll::ScrollableElement as _,
    theme::ActiveTheme as _,
};

const CONTEXT: &str = "TcodePopupMenu";
const SUBMENU_OPEN_DELAY: Duration = Duration::from_millis(150);
const SUBMENU_AIM_GRACE: Duration = Duration::from_millis(300);
const SUBMENU_GAP: Pixels = px(4.);
const SUBMENU_RISE: Pixels = px(5.);
const SUBMENU_LABEL_MAX: Pixels = px(220.);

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

#[derive(Action, Clone, PartialEq)]
#[action(namespace = tcode_menu, no_json)]
pub(crate) struct CopyImage(SavableImage);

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
    let error = match crate::remote::open_in_editor(path, cx) {
        Some(Ok(())) => return,
        Some(Err(error)) => error,
        None => crate::tr_s!("errors.zed_cli_missing"),
    };
    window.notify_error(crate::tr!("editor.zed.open_failed", error = error), cx);
}

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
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
        muted: bool,
    },
    Submenu {
        label: SharedString,
        detail: Option<SharedString>,
        lead: Option<ItemRenderer>,
        items: Vec<MenuItem>,
    },
}

impl MenuItem {
    fn chooseable(&self) -> bool {
        match self {
            Self::Item { disabled, .. } => !disabled,
            Self::Submenu { .. } => true,
            Self::Separator | Self::Label(_) => false,
        }
    }
}

pub struct ListingItem {
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub checked: bool,
    pub muted: bool,
}

#[derive(Default)]
struct Level {
    selected: Option<usize>,
    scroll: ScrollHandle,
    reveal: Option<(Point<Pixels>, Point<Pixels>, Instant)>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Level {
    fn row_bounds(&self, index: usize) -> Option<Bounds<Pixels>> {
        let row = self.scroll.bounds_for_item(index)?;
        Some(Bounds::new(row.origin + self.scroll.offset(), row.size))
    }

    fn advance_reveal(&mut self, window: &mut Window, cx: &App) {
        let Some((from, to, since)) = self.reveal else {
            return;
        };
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
}

fn heads_into(from: Point<Pixels>, to: Point<Pixels>, submenu: Bounds<Pixels>) -> bool {
    let near = if from.x <= submenu.left() {
        submenu.left()
    } else {
        submenu.right()
    };
    let run = near - from.x;
    if run == px(0.) {
        return false;
    }
    let along = (to.x - from.x) / run;
    let edge = |corner: Pixels| from.y + (corner - from.y) * along;
    along > 0. && along <= 1. && to.y >= edge(submenu.top()) && to.y <= edge(submenu.bottom())
}

fn settle_items(items: &mut Vec<MenuItem>, place: &impl Fn(&mut MenuItem) -> bool) {
    items.retain_mut(|item| {
        if let MenuItem::Submenu { items, lead, .. } = item {
            settle_items(items, place);
            if items.len() == 1
                && lead.is_none()
                && let Some(only) = items.pop()
            {
                *item = only;
                return true;
            }
            return !items.is_empty();
        }
        place(item)
    });
    items.dedup_by(|next, kept| matches!((kept, next), (MenuItem::Separator, MenuItem::Separator)));
    if matches!(items.first(), Some(MenuItem::Separator)) {
        items.remove(0);
    }
    if matches!(items.last(), Some(MenuItem::Separator)) {
        items.pop();
    }
}

// upstream: #1340
pub struct PopupMenu {
    touch: bool,
    listing: Option<Pixels>,
    focus: FocusHandle,
    items: Vec<MenuItem>,
    levels: Vec<Level>,
    level: usize,
    pointer: Point<Pixels>,
    turning: Option<(usize, usize, Task<()>)>,
    dismissed: bool,
    after_choose: Option<AfterChoose>,
}
impl FluentBuilder for PopupMenu {}

impl PopupMenu {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            touch: false,
            listing: None,
            focus: cx.focus_handle(),
            items: Vec::new(),
            levels: vec![Level::default()],
            level: 0,
            pointer: Point::default(),
            turning: None,
            dismissed: false,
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
            muted: false,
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
            muted: false,
        });
        self
    }
    pub fn listing(mut self, min_width: Pixels) -> Self {
        self.listing = Some(min_width);
        self
    }
    pub fn listing_item(mut self, item: ListingItem, action: impl Action) -> Self {
        let detail = item.detail;
        self.items.push(MenuItem::Item {
            label: Some(item.label),
            icon: None,
            render: detail.map(|detail| -> ItemRenderer {
                Rc::new(move |_, cx| {
                    div()
                        .flex_none()
                        .ml_auto()
                        .pl(px(10.))
                        .text_secondary(false, cx)
                        .child(detail.clone())
                        .into_any_element()
                })
            }),
            action: Box::new(action),
            disabled: false,
            checked: item.checked,
            muted: item.muted,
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
            muted: false,
        });
        self
    }
    pub fn submenu(self, label: impl Into<SharedString>, build: impl FnOnce(Self) -> Self) -> Self {
        self.push_submenu(label.into(), None, None, build)
    }
    pub fn submenu_with_detail(
        self,
        label: impl Into<SharedString>,
        detail: Option<SharedString>,
        build: impl FnOnce(Self) -> Self,
    ) -> Self {
        self.push_submenu(label.into(), detail, None, build)
    }
    pub fn submenu_about(
        self,
        name: impl Into<SharedString>,
        lead: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
        build: impl FnOnce(Self) -> Self,
    ) -> Self {
        self.push_submenu(name.into(), None, Some(Rc::new(lead)), build)
    }
    fn push_submenu(
        mut self,
        label: SharedString,
        detail: Option<SharedString>,
        lead: Option<ItemRenderer>,
        build: impl FnOnce(Self) -> Self,
    ) -> Self {
        let outer = std::mem::take(&mut self.items);
        let mut menu = build(self);
        let items = std::mem::replace(&mut menu.items, outer);
        menu.items.push(MenuItem::Submenu {
            label,
            detail,
            lead,
            items,
        });
        menu
    }
    pub fn disable_items_except(mut self, keep: impl Fn(&dyn Action) -> bool) -> Self {
        fn disable(items: &mut [MenuItem], keep: &impl Fn(&dyn Action) -> bool) {
            for item in items {
                match item {
                    MenuItem::Item {
                        action, disabled, ..
                    } if !keep(action.as_ref()) => *disabled = true,
                    MenuItem::Submenu { items, .. } => disable(items, keep),
                    _ => {}
                }
            }
        }
        disable(&mut self.items, &keep);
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
        let place = |item: &mut MenuItem| {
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
        };
        settle_items(&mut self.items, &place);
    }
    pub(crate) fn image_items(
        self,
        image: SavableImage,
        title: impl Into<String>,
        cx: &App,
    ) -> Self {
        let title = title.into();
        self.when(crate::image_save::copies(cx), |menu| {
            menu.menu(crate::tr_s!("image_viewer.copy"), CopyImage(image.clone()))
        })
        .when(crate::image_save::supported(cx), |menu| {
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
    fn items_at(&self, level: usize) -> &[MenuItem] {
        self.levels[..level]
            .iter()
            .fold(self.items.as_slice(), |items, open| {
                match open.selected.and_then(|index| items.get(index)) {
                    Some(MenuItem::Submenu { items, .. }) => items,
                    _ => &[],
                }
            })
    }
    fn is_submenu(&self, level: usize, index: usize) -> bool {
        matches!(
            self.items_at(level).get(index),
            Some(MenuItem::Submenu { .. })
        )
    }
    fn is_open(&self, level: usize, index: usize) -> bool {
        !self.dismissed
            && self.levels.len() > level + 1
            && self.levels[level].selected == Some(index)
    }
    fn chooseable(&self) -> Vec<usize> {
        self.items_at(self.level)
            .iter()
            .enumerate()
            .filter_map(|(index, item)| item.chooseable().then_some(index))
            .collect()
    }
    pub(crate) fn covers(&self, position: Point<Pixels>) -> bool {
        self.levels[1..]
            .iter()
            .any(|level| level.bounds.get().contains(&position))
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.dismissed, true) {
            self.turning = None;
            cx.emit(DismissEvent);
            cx.notify();
        }
    }
    fn choose(&mut self, level: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismissed || level >= self.levels.len() {
            return;
        }
        let action = match self.items_at(level).get(index) {
            Some(MenuItem::Submenu { .. }) => {
                self.open(level, index, cx);
                if self.touch {
                    self.level = level + 1;
                }
                return;
            }
            Some(MenuItem::Item {
                action,
                disabled: false,
                ..
            }) => action.boxed_clone(),
            _ => return,
        };
        window.dispatch_action(action, cx);
        self.dismiss(cx);
        if let Some(then) = self.after_choose.clone() {
            window.defer(cx, move |window, cx| then(window, cx));
        }
    }
    fn open(&mut self, level: usize, index: usize, cx: &mut Context<Self>) {
        self.turning = None;
        if self.is_open(level, index) {
            return;
        }
        self.levels.truncate(level + 1);
        self.levels[level].selected = Some(index);
        self.levels.push(Level::default());
        self.level = level;
        cx.notify();
    }
    fn close_below(&mut self, level: usize, cx: &mut Context<Self>) {
        self.turning = None;
        self.level = level;
        if self.levels.len() > level + 1 {
            self.levels.truncate(level + 1);
            cx.notify();
        }
    }
    fn enter(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.levels[self.level]
            .selected
            .filter(|index| self.is_submenu(self.level, *index))
        else {
            return false;
        };
        self.open(self.level, index, cx);
        self.level += 1;
        if let Some(first) = self.chooseable().first() {
            self.select(*first, cx);
        }
        true
    }
    fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.levels.len() == 1 {
            return false;
        }
        self.close_below(self.levels.len() - 2, cx);
        true
    }
    fn point_at(
        &mut self,
        level: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = std::mem::replace(&mut self.pointer, position);
        if self.dismissed || from == position || level >= self.levels.len() {
            return;
        }
        self.level = level;
        if matches!(self.turning, Some((parent, ..)) if parent < level) {
            self.turning = None;
        }
        let row = (0..self.items_at(level).len()).find(|index| {
            self.levels[level]
                .row_bounds(*index)
                .is_some_and(|row| row.contains(&position))
        });
        let Some(row) = row.filter(|row| {
            !matches!(
                self.items_at(level)[*row],
                MenuItem::Separator | MenuItem::Label(_)
            )
        }) else {
            return;
        };
        if self.is_open(level, row) {
            self.turning = None;
            return;
        }
        let aiming = self
            .levels
            .get(level + 1)
            .is_some_and(|submenu| heads_into(from, position, submenu.bounds.get()));
        if aiming {
            let task = cx.spawn_in_after(window, SUBMENU_AIM_GRACE, move |this, window, cx| {
                this.turning = None;
                this.turn_to(level, row, window, cx);
            });
            self.turning = Some((level, row, task));
        } else {
            self.turn_to(level, row, window, cx);
        }
    }
    fn turn_to(&mut self, level: usize, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.levels.len() > level + 1 {
            self.close_below(level, cx);
            self.levels[level].selected = None;
        }
        if !self.is_submenu(level, row) {
            self.turning = None;
        } else if !matches!(self.turning, Some((at, to, _)) if (at, to) == (level, row)) {
            let task = cx.spawn_in_after(window, SUBMENU_OPEN_DELAY, move |this, _, cx| {
                this.open(level, row, cx)
            });
            self.turning = Some((level, row, task));
        }
    }
    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave(cx) {
            self.dismiss(cx);
        }
    }
    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enter(cx)
            && let Some(index) = self.levels[self.level].selected
        {
            self.choose(self.level, index, window, cx);
        }
    }
    fn right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.enter(cx);
    }
    fn left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
    }
    fn up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step(cx, |at, count| at.unwrap_or(0) + count - 1);
    }
    fn down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step(cx, |at, _| at.map_or(0, |at| at + 1));
    }
    fn step(&mut self, cx: &mut Context<Self>, to: impl Fn(Option<usize>, usize) -> usize) {
        let rows = self.chooseable();
        if !rows.is_empty() {
            let at = self.levels[self.level]
                .selected
                .and_then(|selected| rows.iter().position(|row| *row == selected));
            self.select(rows[to(at, rows.len()) % rows.len()], cx);
        }
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.close_below(self.level, cx);
        let level = &mut self.levels[self.level];
        level.selected = Some(index);
        let viewport = level.scroll.bounds();
        match level.row_bounds(index) {
            Some(row) if !cx.reduce_motion() => {
                let from = level.scroll.offset();
                let shift = if row.top() < viewport.top() {
                    viewport.top() - row.top()
                } else if row.bottom() > viewport.bottom() {
                    viewport.bottom() - row.bottom()
                } else {
                    px(0.)
                };
                if shift != px(0.) {
                    let to = point(from.x, from.y + shift);
                    level.reveal = Some((from, to, cx.background_executor().now()));
                }
            }
            _ => level.scroll.scroll_to_item(index),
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
        for level in &mut self.levels {
            level.advance_reveal(window, cx);
        }
        if self.is_empty() {
            return crate::material::raised(div()).id("tcode-popup-menu");
        }
        let root = crate::on_actions!(
            menu_surface(cx)
                .when_some(self.listing, |menu, width| {
                    menu.min_w(width)
                        .max_w((window.viewport_size().width - px(16.)).min(px(420.)))
                })
                .id("tcode-popup-menu")
                .debug_selector(|| "tcode-popup-menu".into())
                .key_context(CONTEXT)
                .track_focus(&self.focus),
            cx => Self::cancel, Self::confirm, Self::up, Self::down, Self::left, Self::right
        )
        .on_action(|action: &CopyText, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(action.0.clone()))
        })
        .on_action(|action: &CopyImage, window, cx| {
            crate::image_save::copy(action.0.clone(), window, cx)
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
        .on_action(|action: &RevealPath, _, cx| crate::host_file::reveal(Path::new(&action.0), cx))
        .occlude();
        if self.touch {
            root.child(self.touch_rows(window, cx))
        } else {
            root.child(self.rows(0, &self.items, "menu-item", window, cx))
                .children(self.flyouts(0, &self.items, "menu-item", window, cx))
        }
    }
}

fn menu_surface(cx: &App) -> crate::material::Raised<gpui::Div> {
    crate::material::overlay_contour(div(), cx)
        .rounded(crate::material::radius_overlay(cx))
        .font_family(cx.theme().font_family.clone())
        .flex()
        .flex_col()
        .min_w(px(160.))
        .max_w(px(420.))
}

impl PopupMenu {
    fn listing_checks(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, MenuItem::Item { checked: true, .. }))
    }

    fn open_path(&self) -> String {
        self.levels[..self.levels.len() - 1]
            .iter()
            .filter_map(|level| level.selected)
            .fold("menu-item".to_owned(), |path, index| {
                format!("{path}-{index}")
            })
    }

    fn touch_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let level = self.levels.len() - 1;
        let path = self.open_path();
        let entered = crate::motion::appear(("menu-page", path.clone()), true, window, cx);
        let heading = level.checked_sub(1).and_then(|parent| {
            match self.items_at(parent).get(self.levels[parent].selected?)? {
                MenuItem::Submenu { label, .. } => Some(label.clone()),
                _ => None,
            }
        });
        let page = div()
            .flex()
            .flex_col()
            .when(level > 0, |page| page.opacity(entered.progress))
            .when_some(heading, |page, heading| {
                page.child(
                    div().p_1().pb_0().child(
                        crate::material::menu_item_frame(
                            true,
                            crate::material::ItemFill::Hover,
                            cx,
                        )
                        .text_body(true, cx)
                        .id("menu-back")
                        .debug_selector(|| "menu-back".into())
                        .role(Role::MenuItem)
                        .aria_label(crate::tr_s!("menu.back_from", menu = heading.clone()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.leave(cx);
                            this.levels[this.level].selected = None;
                        }))
                        .child(lead_slot(Some(
                            Icon::new(IconName::ChevronLeft)
                                .muted_fg(cx)
                                .into_any_element(),
                        )))
                        .child(submenu_name(heading)),
                    ),
                )
                .child(div().h(px(1.)).mx_2().mt_1().bg(cx.theme().border))
            })
            .child(self.rows(level, self.items_at(level), &path, window, cx));
        crate::motion::glide_keyed("menu-glide", crate::dsl::hash_key(&path), page, window, cx)
            .axes(crate::motion::GlideAxes::Both)
            .into_any_element()
    }

    fn flyouts(
        &self,
        level: usize,
        items: &[MenuItem],
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut flyouts = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let MenuItem::Submenu { label, items, .. } = item else {
                continue;
            };
            let path = format!("{path}-{index}");
            let open = self.is_open(level, index);
            let Some(shown) = crate::motion::shown_if(ss(&path, "flyout"), open, window, cx) else {
                continue;
            };
            let Some(row) = self
                .levels
                .get(level)
                .and_then(|level| level.row_bounds(index))
            else {
                continue;
            };
            let below = level + 1;
            let bounds = open.then(|| self.levels[below].bounds.clone());
            let surface = menu_surface(cx)
                .id(ss(&path, "surface"))
                .debug_selector({
                    let path = path.clone();
                    move || format!("{path}-submenu")
                })
                .role(Role::Menu)
                .aria_label(label.clone())
                .child(self.rows(below, items, &path, window, cx));
            flyouts.push(
                deferred(
                    gpui_base::Positioner::side(Bounds::new(
                        row.origin - point(px(0.), SUBMENU_RISE),
                        row.size,
                    ))
                    .placement(gpui_base::Placement::Right)
                    .align(gpui_base::Align::Start)
                    .offset(SUBMENU_GAP)
                    .margin(px(8.))
                    .occlude()
                    .on_position(move |resolved| {
                        if let Some(bounds) = &bounds {
                            bounds.set(resolved.bounds);
                        }
                    })
                    .child(shown.fade(surface)),
                )
                .with_priority(gpui_base::POPUP_PRIORITY + below)
                .into_any_element(),
            );
            if open {
                flyouts.extend(self.flyouts(below, items, &path, window, cx));
            }
        }
        flyouts
    }

    fn rows(
        &self,
        level: usize,
        items: &[MenuItem],
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let insets = crate::window_seam::content_insets(window);
        let max_height =
            (window.viewport_size().height - insets.top - insets.bottom - px(18.)).max(px(0.));
        let state = self.levels.get(level);
        let selected = state.and_then(|level| level.selected);
        let scroll = state.map(|level| level.scroll.clone()).unwrap_or_default();
        let mut rows = div()
            .id(ss(path, "items"))
            .flex()
            .flex_col()
            .max_h(max_height)
            .p_1();
        if !self.touch {
            rows = rows.on_mouse_move(cx.listener(
                move |this, event: &MouseMoveEvent, window, cx| {
                    this.point_at(level, event.position, window, cx)
                },
            ));
        }
        for (index, item) in items.iter().enumerate() {
            rows = match item {
                MenuItem::Separator => {
                    rows.child(div().h(px(1.)).mx_1().my_1().bg(cx.theme().border))
                }
                MenuItem::Label(label) if self.listing.is_some() => rows.child(
                    div()
                        .px(cx.theme().tokens.spacing.sm)
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_secondary(false, cx)
                        .child(super::fade_text(label.clone())),
                ),
                MenuItem::Label(label) => {
                    rows.child(crate::material::list_caption(label.clone(), false, cx))
                }
                item => {
                    let selected = !self.touch && selected == Some(index);
                    rows.child(self.row(level, index, item, selected, path, window, cx))
                }
            };
        }
        rows.overflow_y_scroll_area()
            .track_scroll(&scroll)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        level: usize,
        index: usize,
        item: &MenuItem,
        selected: bool,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let disabled = !item.chooseable();
        let path = format!("{path}-{index}");
        let row = crate::material::menu_item_frame(
            self.touch,
            if disabled {
                crate::material::ItemFill::Inert
            } else {
                crate::material::ItemFill::highlight(selected, cx.theme().muted)
            },
            cx,
        )
        .text_body(self.touch, cx)
        .when(self.listing.is_some(), |row| row.gap(px(6.)))
        .when(self.listing.is_some() && !self.touch, |row| {
            row.h(px(26.)).py_0()
        })
        .id(ss(&path, "row"))
        .debug_selector(move || path.clone())
        .role(Role::MenuItem)
        .when(selected && disabled, |el| el.bg(cx.theme().muted))
        .when(disabled, |el| el.muted_fg(cx))
        .when(!disabled, |el| {
            el.on_click(
                cx.listener(move |this, _, window, cx| this.choose(level, index, window, cx)),
            )
        });
        match item {
            MenuItem::Item {
                label,
                icon,
                render,
                action,
                checked,
                muted,
                ..
            } => {
                let content = render.as_ref().map(|render| render(window, cx));
                let key = (!self.touch)
                    .then(|| super::Kbd::binding_for_action(action.as_ref(), None, window))
                    .flatten();
                let lead = match (*checked, icon.clone()) {
                    (true, _) => Some(IconName::Check),
                    (false, icon) => icon,
                };
                let slot = if self.listing.is_some() {
                    self.listing_checks().then(|| {
                        lead_slot(lead.map(|icon| Icon::new(icon).size(px(12.)).into_any_element()))
                            .w_3()
                    })
                } else {
                    Some(lead_slot(
                        lead.map(|icon| Icon::new(icon).into_any_element()),
                    ))
                };
                row.when_some(label.clone(), |el, label| el.aria_label(label))
                    .when(*muted, |el| el.muted_fg(cx))
                    .children(slot)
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
                    })
                    .into_any_element()
            }
            MenuItem::Submenu {
                label,
                detail,
                lead,
                ..
            } => {
                let lead = lead.as_ref().map(|lead| lead(window, cx));
                row.aria_label(label.clone())
                    .aria_expanded(self.is_open(level, index))
                    .child(lead_slot(lead))
                    .when_some(detail.clone(), |el, detail| el.aria_description(detail))
                    .child(submenu_name(label.clone()))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .ml_auto()
                            .pl(cx.theme().tokens.spacing.md)
                            .muted_fg(cx)
                            .children(detail.clone())
                            .child(Icon::new(IconName::ChevronRight).muted_fg(cx)),
                    )
                    .into_any_element()
            }
            MenuItem::Separator | MenuItem::Label(_) => row.into_any_element(),
        }
    }
}

fn ss(path: &str, part: &str) -> SharedString {
    format!("{path}-{part}").into()
}

fn submenu_name(name: SharedString) -> gpui::Div {
    div()
        .min_w_0()
        .max_w(SUBMENU_LABEL_MAX)
        .child(super::fade_text(name))
}

fn lead_slot(lead: Option<AnyElement>) -> gpui::Div {
    div()
        .flex_none()
        .w_4()
        .flex()
        .justify_center()
        .children(lead)
}

type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;
type ItemRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type TriggerMark<T> = Box<dyn FnOnce(T, bool) -> T>;
type AfterChoose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct MenuState {
    menu: Option<Entity<PopupMenu>>,
}

fn menu_popover<T>(
    id: ElementId,
    trigger: impl FnOnce(bool) -> T + 'static,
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
                } else if let Some(menu) = menu_state.read(cx).menu.clone() {
                    menu.update(cx, |menu, cx| menu.dismiss(cx));
                }
            }
        })
        .spares({
            let menu_state = menu_state.clone();
            move |position, cx| {
                menu_state
                    .read(cx)
                    .menu
                    .as_ref()
                    .is_some_and(|menu| menu.read(cx).covers(position))
            }
        })
        .trigger_with(move |open, toggle, _, _| {
            trigger(open)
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
                                    && !pressed_menu.read(cx).covers(event.position)
                                {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    pressed_menu.update(cx, |menu, cx| menu.dismiss(cx));
                                }
                            },
                        );
                    },
                );
                surface
                    .child(pressed_out.absolute().inset_0())
                    .on_mouse_down_out(move |event, window, cx| {
                        if menu.read(cx).covers(event.position) {
                            return;
                        }
                        dismissal.consume(window, cx);
                        menu.update(cx, |menu, cx| menu.dismiss(cx));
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
            mark: None,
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
    mark: Option<TriggerMark<T>>,
}
impl<T: gpui::StatefulInteractiveElement + IntoElement + 'static> DropdownMenuPopover<T> {
    pub fn marks_open(mut self, mark: impl FnOnce(T, bool) -> T + 'static) -> Self {
        self.mark = Some(Box::new(mark));
        self
    }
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
            move |open| match self.mark {
                Some(mark) => mark(self.trigger, open),
                None => self.trigger,
            },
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
    use crate::test_frames::draw_settled;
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
    }
    impl InteractiveElement for AccessibleTrigger {
        fn interactivity(&mut self) -> &mut gpui::Interactivity {
            self.button.interactivity()
        }
    }
    impl gpui::StatefulInteractiveElement for AccessibleTrigger {
        fn on_a11y_action(
            self,
            action: gpui::accesskit::Action,
            mut listener: impl FnMut(Option<&gpui::accesskit::ActionData>, &mut Window, &mut App)
            + 'static,
        ) -> Self {
            assert_eq!(action, gpui::accesskit::Action::Click);
            *self.press.borrow_mut() = Some(Box::new(move |window, cx| listener(None, window, cx)));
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
            self.button
        }
    }
    struct AccessibleDropdown(Press);
    impl Render for AccessibleDropdown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            AccessibleTrigger {
                button: div()
                    .id("actions")
                    .role(gpui::Role::Button)
                    .aria_label("Actions for #716")
                    .child("Actions"),
                press: self.0.clone(),
            }
            .dropdown_menu(|menu, _, _| menu.menu("Choose", Cancel))
        }
    }

    #[gpui::test]
    fn named_desktop_dropdown_press_opens_menu(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let press = Press::default();
        let (_, cx) = cx.add_window_view({
            let press = press.clone();
            move |_, _| AccessibleDropdown(press)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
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

    struct Folded {
        touch: bool,
    }
    impl Render for Folded {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("row")
                    .debug_selector(|| "row".into())
                    .size(px(40.))
                    .context_menu(|menu, _, _| {
                        menu.submenu("First", |menu| {
                            menu.menu("First A", CopyText("first-a".into()))
                                .menu("First B", CopyText("first-b".into()))
                                .menu("First C", CopyText("first-c".into()))
                                .menu("First D", CopyText("first-d".into()))
                        })
                        .submenu("Second", |menu| {
                            menu.menu("Second A", CopyText("second-a".into()))
                                .menu("Second B", CopyText("second-b".into()))
                        })
                        .submenu("Lone", |menu| menu.menu("Only", CopyText("only".into())))
                    })
                    .touch(self.touch),
            )
        }
    }

    fn folded(cx: &mut TestAppContext, touch: bool) -> &mut VisualTestContext {
        cx.update(crate::test_client::init);
        let (_, cx) = cx.add_window_view(|_, _| Folded { touch });
        cx.simulate_resize(size(px(800.), px(600.)));
        draw_settled(cx);
        let row = cx.debug_bounds("row").unwrap().center();
        cx.simulate_mouse_down(row, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(row, MouseButton::Right, Default::default());
        draw_settled(cx);
        cx
    }

    fn glide(cx: &mut VisualTestContext, to: Point<Pixels>) {
        cx.simulate_mouse_move(to, None, Default::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn rest(cx: &mut VisualTestContext) {
        cx.executor()
            .advance_clock(SUBMENU_AIM_GRACE + SUBMENU_OPEN_DELAY);
        draw_settled(cx);
    }

    fn copied(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    }

    #[gpui::test]
    fn a_submenu_survives_the_diagonal_toward_it_and_yields_to_a_resting_pointer(
        cx: &mut TestAppContext,
    ) {
        let cx = folded(cx, false);
        let first = cx.debug_bounds("menu-item-0").unwrap();
        let second = cx.debug_bounds("menu-item-1").unwrap();
        glide(cx, first.center());
        rest(cx);
        let submenu = cx.debug_bounds("menu-item-0-submenu").expect("hover opens");
        assert!(submenu.left() >= first.right());

        glide(cx, point(second.right() - px(20.), second.top() + px(4.)));
        assert!(cx.debug_bounds("menu-item-0-submenu").is_some());
        let last = cx.debug_bounds("menu-item-0-3").unwrap().center();
        glide(cx, last);
        rest(cx);
        assert!(cx.debug_bounds("menu-item-0-submenu").is_some());

        glide(cx, second.center());
        rest(cx);
        assert!(cx.debug_bounds("menu-item-0-submenu").is_none());
        let choice = cx.debug_bounds("menu-item-1-1").expect("the other opens");
        cx.simulate_click(choice.center(), Default::default());
        draw_settled(cx);
        assert_eq!(copied(cx).as_deref(), Some("second-b"));
        assert!(cx.debug_bounds("tcode-popup-menu").is_none());
    }

    #[gpui::test]
    fn the_keyboard_walks_into_and_out_of_a_submenu(cx: &mut TestAppContext) {
        let cx = folded(cx, false);
        cx.simulate_keystrokes("down down right");
        draw_settled(cx);
        assert!(cx.debug_bounds("menu-item-1-submenu").is_some());
        cx.simulate_keystrokes("escape");
        draw_settled(cx);
        assert!(cx.debug_bounds("menu-item-1-submenu").is_none());
        assert!(cx.debug_bounds("tcode-popup-menu").is_some());
        cx.simulate_keystrokes("up enter down enter");
        draw_settled(cx);
        assert_eq!(copied(cx).as_deref(), Some("first-b"));
        assert!(cx.debug_bounds("tcode-popup-menu").is_none());
    }

    #[gpui::test]
    fn a_touch_submenu_takes_the_menus_place_and_goes_back(cx: &mut TestAppContext) {
        let cx = folded(cx, true);
        let tap = |cx: &mut VisualTestContext, row: &'static str| {
            let at = cx.debug_bounds(row).expect(row).center();
            touch(cx, gpui::TouchPhase::Started, at);
            touch(cx, gpui::TouchPhase::Ended, at);
            draw_settled(cx);
        };
        tap(cx, "menu-item-1");
        assert!(cx.debug_bounds("menu-item-0").is_none());
        tap(cx, "menu-back");
        assert!(cx.debug_bounds("menu-item-1-0").is_none());
        tap(cx, "menu-item-0");
        tap(cx, "menu-item-0-2");
        assert_eq!(copied(cx).as_deref(), Some("first-c"));
        assert!(cx.debug_bounds("tcode-popup-menu").is_none());
    }

    #[gpui::test]
    fn a_group_of_one_stands_unfolded(cx: &mut TestAppContext) {
        let cx = folded(cx, false);
        let only = cx.debug_bounds("menu-item-2").unwrap().center();
        cx.simulate_click(only, Default::default());
        assert_eq!(copied(cx).as_deref(), Some("only"));
    }
}
