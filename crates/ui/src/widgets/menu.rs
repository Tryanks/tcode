use crate::ContextSpawnExt as _;
use crate::dsl::StyledUiExt as _;
use crate::motion::STEP;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use crate::motion::Instant;
use crate::scene::Action;

use crate::scene::{
    Build, Component, Container, Control, Decorate, Dismiss, Focusable, Interactive, IntoWidget,
    Pointer, PointerButton, Scroller, Shortcut, ViewKey, Widget, block,
};
use crate::session::{
    ClientUi, Emits, Focus, Model, ModelCx, Subscription, Surface, Task, WeakModel,
};
use crate::shortcut::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
use fuju::{Point, Rect, Role};
use smol_str::SmolStr;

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
const SUBMENU_GAP: f32 = 4.;
const SUBMENU_RISE: f32 = 5.;
const SUBMENU_LABEL_MAX: f32 = 220.;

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

#[derive(Clone, PartialEq)]
pub(crate) struct SaveImage {
    image: SavableImage,
    title: String,
}

#[derive(Clone, PartialEq)]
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

pub fn open_in_zed(path: &Path, window: &mut Surface, cx: &mut ClientUi) {
    let error = match crate::remote::open_in_editor(path, cx) {
        Some(Ok(())) => return,
        Some(Err(error)) => error,
        None => crate::tr_s!("errors.zed_cli_missing"),
    };
    window.notify_error(crate::tr!("editor.zed.open_failed", error = error), cx);
}

pub fn init(cx: &mut ClientUi) {
    cx.bind_keys([
        Shortcut::new("escape", Cancel, Some(CONTEXT)),
        Shortcut::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        Shortcut::new("up", SelectUp, Some(CONTEXT)),
        Shortcut::new("down", SelectDown, Some(CONTEXT)),
        Shortcut::new("right", SelectRight, Some(CONTEXT)),
        Shortcut::new("left", SelectLeft, Some(CONTEXT)),
    ]);
}

fn current_host(cx: &ClientUi) -> crate::store::ImageHost {
    crate::shell::current_store(cx).map_or(crate::store::ImageHost::NONE, |store| {
        store.read(cx).image_host()
    })
}

enum MenuItem {
    Separator,
    Label(SmolStr),
    Item {
        label: Option<SmolStr>,
        icon: Option<IconName>,
        render: Option<ItemRenderer>,
        action: Box<dyn Action>,
        disabled: bool,
        checked: bool,
        muted: bool,
    },
    Submenu {
        label: SmolStr,
        detail: Option<SmolStr>,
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
    pub label: SmolStr,
    pub detail: Option<SmolStr>,
    pub checked: bool,
    pub muted: bool,
}

#[derive(Default)]
struct Level {
    selected: Option<usize>,
    scroll: Scroller,
    reveal: Option<(Point, Point, Instant)>,
    bounds: Rc<Cell<Rect>>,
}

impl Level {
    fn row_bounds(&self, index: usize) -> Option<Rect> {
        self.scroll.bounds_for_item(index)
    }

    fn advance_reveal(&mut self, window: &mut Surface, cx: &ClientUi) {
        let Some((from, to, since)) = self.reveal else {
            return;
        };
        let elapsed = cx.clock().now().saturating_duration_since(since);
        let progress = crate::motion::Curve::new(STEP).progress(elapsed);
        self.scroll.set_offset(fuju::Point::new(
            from.x,
            from.y + (to.y - from.y) * progress,
        ));
        if progress < 1. {
            window.request_animation_frame();
        } else {
            self.reveal = None;
        }
    }
}

fn heads_into(from: Point, to: Point, submenu: Rect) -> bool {
    let near = if from.x <= submenu.x {
        submenu.x
    } else {
        submenu.right()
    };
    let run = near - from.x;
    if run == 0. {
        return false;
    }
    let along = (to.x - from.x) / run;
    let edge = |corner: f32| from.y + (corner - from.y) * along;
    along > 0. && along <= 1. && to.y >= edge(submenu.y) && to.y <= edge(submenu.bottom())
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

pub struct PopupMenu {
    touch: bool,
    listing: Option<f32>,
    focus: Focus,
    items: Vec<MenuItem>,
    levels: Vec<Level>,
    level: usize,
    pointer: Point,
    turning: Option<(usize, usize, Task<()>)>,
    dismissed: bool,
    after_choose: Option<AfterChoose>,
}

impl PopupMenu {
    fn new(cx: &mut ModelCx<Self>) -> Self {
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
        window: &mut Surface,
        cx: &mut ClientUi,
        builder: impl Fn(Self, &mut Surface, &mut ModelCx<Self>) -> Self,
    ) -> Model<Self> {
        cx.model(|cx| {
            let menu = Self::new(cx);
            let mut menu = builder(menu, window, cx);
            menu.place_path_items(cx);
            menu
        })
    }
    pub fn menu(self, label: impl Into<SmolStr>, action: impl Action) -> Self {
        self.menu_boxed(label, Box::new(action))
    }
    pub fn menu_boxed(self, label: impl Into<SmolStr>, action: Box<dyn Action>) -> Self {
        self.menu_with_enable_boxed(label, action, true)
    }
    pub fn menu_with_enable(
        self,
        label: impl Into<SmolStr>,
        action: impl Action,
        enable: bool,
    ) -> Self {
        self.menu_with_enable_boxed(label, Box::new(action), enable)
    }
    pub fn menu_with_enable_boxed(
        mut self,
        label: impl Into<SmolStr>,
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
        label: impl Into<SmolStr>,
        icon: IconName,
        action: impl Action,
    ) -> Self {
        self.menu_with_icon_and_enable(label, icon, action, true)
    }
    pub fn menu_with_icon_and_enable(
        self,
        label: impl Into<SmolStr>,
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
        label: impl Into<SmolStr>,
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
    pub fn listing(mut self, min_width: f32) -> Self {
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
                    block()
                        .fixed()
                        .margin_left(crate::scene::Length::Auto)
                        .pad_left(10.)
                        .text_secondary(false, cx)
                        .child(detail.clone())
                        .widget()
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
        F: Fn(&mut Surface, &mut ClientUi) -> E + 'static,
        E: IntoWidget,
    {
        self.items.push(MenuItem::Item {
            label: None,
            icon: None,
            render: Some(Rc::new(move |window, cx| builder(window, cx).widget())),
            action: Box::new(action),
            disabled: false,
            checked: false,
            muted: false,
        });
        self
    }
    pub fn submenu(self, label: impl Into<SmolStr>, build: impl FnOnce(Self) -> Self) -> Self {
        self.push_submenu(label.into(), None, None, build)
    }
    pub fn submenu_with_detail(
        self,
        label: impl Into<SmolStr>,
        detail: Option<SmolStr>,
        build: impl FnOnce(Self) -> Self,
    ) -> Self {
        self.push_submenu(label.into(), detail, None, build)
    }
    pub fn submenu_about(
        self,
        name: impl Into<SmolStr>,
        lead: impl Fn(&mut Surface, &mut ClientUi) -> Widget + 'static,
        build: impl FnOnce(Self) -> Self,
    ) -> Self {
        self.push_submenu(name.into(), None, Some(Rc::new(lead)), build)
    }
    fn push_submenu(
        mut self,
        label: SmolStr,
        detail: Option<SmolStr>,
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
    pub fn after_choose(mut self, then: impl Fn(&mut Surface, &mut ClientUi) + 'static) -> Self {
        self.after_choose = Some(Rc::new(then));
        self
    }
    pub fn label(mut self, text: impl Into<SmolStr>) -> Self {
        self.items.push(MenuItem::Label(text.into()));
        self
    }
    pub fn separator(mut self) -> Self {
        if !self.items.is_empty() && !matches!(self.items.last(), Some(MenuItem::Separator)) {
            self.items.push(MenuItem::Separator);
        }
        self
    }
    fn place_path_items(&mut self, cx: &ClientUi) {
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
        cx: &ClientUi,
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
        label: impl Into<SmolStr>,
        name: impl Into<String>,
        text: impl Into<String>,
        cx: &ClientUi,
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
        let fraction = base_dir
            .map(|base_dir| crate::workspace_walk::relativize_to_workspace(path, base_dir))
            .filter(|fraction| fraction != path);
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
        .when_some(fraction, |menu, fraction| {
            menu.menu(
                crate::tr_s!("markdown.path_copy_relative"),
                CopyText(fraction),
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
                crate::widgets::input::SelectAll,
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
    pub(crate) fn dismiss(&mut self, cx: &mut ModelCx<Self>) {
        if !std::mem::replace(&mut self.dismissed, true) {
            self.turning = None;
            cx.emit(Dismiss);
            cx.changed();
        }
    }
    fn choose(&mut self, level: usize, index: usize, window: &mut Surface, cx: &mut ModelCx<Self>) {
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
        let menu = cx.owner();
        let then = self.after_choose.clone();
        cx.after_requests(move |window, cx| {
            menu.update(cx, |menu, cx| menu.dismiss(cx));
            if let Some(then) = then {
                window.defer(cx, move |window, cx| then(window, cx));
            }
        });
    }
    fn open(&mut self, level: usize, index: usize, cx: &mut ModelCx<Self>) {
        self.turning = None;
        if self.is_open(level, index) {
            return;
        }
        self.levels.truncate(level + 1);
        self.levels[level].selected = Some(index);
        self.levels.push(Level::default());
        self.level = level;
        cx.changed();
    }
    fn close_below(&mut self, level: usize, cx: &mut ModelCx<Self>) {
        self.turning = None;
        self.level = level;
        if self.levels.len() > level + 1 {
            self.levels.truncate(level + 1);
            cx.changed();
        }
    }
    fn enter(&mut self, cx: &mut ModelCx<Self>) -> bool {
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
    fn leave(&mut self, cx: &mut ModelCx<Self>) -> bool {
        if self.levels.len() == 1 {
            return false;
        }
        self.close_below(self.levels.len() - 2, cx);
        true
    }
    fn point_at(
        &mut self,
        level: usize,
        position: Point,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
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
                .is_some_and(|row| row.contains(position))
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
    fn turn_to(&mut self, level: usize, row: usize, window: &mut Surface, cx: &mut ModelCx<Self>) {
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
    fn cancel(&mut self, _: &Cancel, _: &mut Surface, cx: &mut ModelCx<Self>) {
        if !self.leave(cx) {
            self.dismiss(cx);
        }
    }
    fn confirm(&mut self, _: &Confirm, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if !self.enter(cx)
            && let Some(index) = self.levels[self.level].selected
        {
            self.choose(self.level, index, window, cx);
        }
    }
    fn right(&mut self, _: &SelectRight, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.enter(cx);
    }
    fn left(&mut self, _: &SelectLeft, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.leave(cx);
    }
    fn up(&mut self, _: &SelectUp, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.step(cx, |at, count| at.unwrap_or(0) + count - 1);
    }
    fn down(&mut self, _: &SelectDown, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.step(cx, |at, _| at.map_or(0, |at| at + 1));
    }
    fn step(&mut self, cx: &mut ModelCx<Self>, to: impl Fn(Option<usize>, usize) -> usize) {
        let rows = self.chooseable();
        if !rows.is_empty() {
            let at = self.levels[self.level]
                .selected
                .and_then(|selected| rows.iter().position(|row| *row == selected));
            self.select(rows[to(at, rows.len()) % rows.len()], cx);
        }
    }
    fn select(&mut self, index: usize, cx: &mut ModelCx<Self>) {
        self.close_below(self.level, cx);
        let level = &mut self.levels[self.level];
        level.selected = Some(index);
        let viewport = level.scroll.bounds();
        match level.row_bounds(index) {
            Some(row) if !cx.reduce_motion() => {
                let from = level.scroll.offset();
                let shift = if row.y < viewport.y {
                    viewport.y - row.y
                } else if row.bottom() > viewport.bottom() {
                    viewport.bottom() - row.bottom()
                } else {
                    0.
                };
                if shift != 0. {
                    let to = fuju::Point::new(from.x, from.y - shift);
                    level.reveal = Some((from, to, cx.clock().now()));
                }
            }
            _ => level.scroll.scroll_to_item(index),
        }
        cx.changed();
    }
}

impl Emits<Dismiss> for PopupMenu {}
impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &ClientUi) -> Focus {
        self.focus.clone()
    }
}

impl Component for PopupMenu {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        for level in &mut self.levels {
            level.advance_reveal(window, cx);
        }
        if self.is_empty() {
            return block().id("tcode-popup-menu");
        }
        let root = crate::on_actions!(
            menu_surface(cx)
                .when_some(self.listing, |menu, width| {
                    menu.min_width(width)
                        .max_width((window.viewport_size().width - 16.).min(420.))
                })
                .id("tcode-popup-menu")
                .test_id(|| "tcode-popup-menu".into())
                .shortcuts(CONTEXT)
                .stop_press()
                .focus_target(&self.focus),
            cx => Self::cancel, Self::confirm, Self::up, Self::down, Self::left, Self::right
        )
        .on_back(true, |window, cx| {
            window.dispatch_action(Box::new(Cancel), cx)
        })
        .on_action(|action: &CopyText, _, cx| cx.copy_text(action.0.clone()))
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
        .on_action(|action: &RevealPath, _, cx| cx.reveal_path(Path::new(&action.0)));
        if self.touch {
            root.child(self.touch_rows(window, cx))
        } else {
            root.child(self.rows(0, &self.items, "menu-item", window, cx))
                .children(self.flyouts(0, &self.items, "menu-item", window, cx))
        }
    }
}

fn menu_surface(cx: &ClientUi) -> crate::scene::Block {
    crate::material::overlay_contour(block(), cx)
        .round(crate::material::radius_overlay(cx))
        .font_family(cx.theme().font_family.clone())
        .vertical()
        .min_width(160.)
        .max_width(420.)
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

    fn touch_rows(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let level = self.levels.len() - 1;
        let path = self.open_path();
        let entered = crate::motion::appear(("menu-page", path.clone()), true, window, cx);
        let heading = level.checked_sub(1).and_then(|parent| {
            match self.items_at(parent).get(self.levels[parent].selected?)? {
                MenuItem::Submenu { label, .. } => Some(label.clone()),
                _ => None,
            }
        });
        let page = block()
            .vertical()
            .when(level > 0, |page| page.opacity(entered.progress))
            .when_some(heading, |page, heading| {
                page.child(
                    block().pad(4.0).pad_bottom(0.0).child(
                        crate::material::menu_item_frame(
                            true,
                            crate::material::ItemFill::Hover,
                            cx,
                        )
                        .text_body(true, cx)
                        .id("menu-back")
                        .test_id(|| "menu-back".into())
                        .role(Role::MenuItem)
                        .aria_label(crate::tr_s!("menu.back_from", menu = heading.clone()))
                        .on_activate(cx.handler(|this, _, _, cx| {
                            this.leave(cx);
                            this.levels[this.level].selected = None;
                        }))
                        .child(lead_slot(Some(
                            Icon::new(IconName::ChevronLeft).muted_fg(cx).widget(),
                        )))
                        .child(submenu_name(heading)),
                    ),
                )
                .child(
                    block()
                        .height(1.)
                        .margin_x(8.0)
                        .margin_top(4.0)
                        .background(cx.theme().border),
                )
            })
            .child(self.rows(level, self.items_at(level), &path, window, cx));
        crate::motion::glide_keyed("menu-glide", crate::dsl::hash_key(&path), page, window, cx)
            .axes(crate::motion::GlideAxes::Both)
            .widget()
    }

    fn flyouts(
        &self,
        level: usize,
        items: &[MenuItem],
        path: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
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
                .test_id({
                    let path = path.clone();
                    move || format!("{path}-submenu")
                })
                .role(Role::Menu)
                .aria_label(label.clone())
                .child(self.rows(below, items, &path, window, cx));
            flyouts.push(
                block()
                    .id(ss(&path, "flyout"))
                    .popup(fuju::PopupOptions {
                        margin: 8.,
                        gap: SUBMENU_GAP,
                        ..crate::overlay::floating(
                            if open {
                                fuju::PopupMode::NonModal
                            } else {
                                fuju::PopupMode::Passive
                            },
                            fuju::Placement::Relative {
                                side: fuju::Side::Right,
                                bounds: Some(row.offset(Point::new(0., -SUBMENU_RISE))),
                            },
                        )
                    })
                    .on_layout(move |rect, _, _| {
                        if let Some(bounds) = &bounds {
                            bounds.set(rect)
                        }
                    })
                    .child(shown.fade(surface))
                    .widget(),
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
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let insets = crate::window_seam::content_insets(window);
        let max_height = (window.viewport_size().height - insets.top - insets.bottom - 18.).max(0.);
        let state = self.levels.get(level);
        let selected = state.and_then(|level| level.selected);
        let scroll = state.map(|level| level.scroll.clone()).unwrap_or_default();
        let mut rows = block()
            .id(ss(path, "items"))
            .vertical()
            .max_height(max_height)
            .pad(4.0);
        if !self.touch {
            rows = rows.on_move_pointer(cx.handler(move |this, event: &Pointer, window, cx| {
                this.point_at(level, event.position, window, cx)
            }));
        }
        for (index, item) in items.iter().enumerate() {
            rows = match item {
                MenuItem::Separator => rows.child(
                    block()
                        .height(1.)
                        .margin_x(4.0)
                        .margin_y(4.0)
                        .background(cx.theme().border),
                ),
                MenuItem::Label(label) if self.listing.is_some() => rows.child(
                    block()
                        .pad_x(cx.theme().tokens.spacing.sm)
                        .pad_top(6.)
                        .pad_bottom(2.)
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
        rows.overflow_y_scroll_area().track_scroll(&scroll).widget()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        level: usize,
        index: usize,
        item: &MenuItem,
        selected: bool,
        path: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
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
        .when(self.listing.is_some(), |row| row.gap(6.))
        .when(self.listing.is_some() && !self.touch, |row| {
            row.height(26.).pad_y(0.0)
        })
        .id(ss(&path, "row"))
        .test_id(move || path.clone())
        .role(Role::MenuItem)
        .when(selected && disabled, |el| el.background(cx.theme().muted))
        .when(disabled, |el| el.muted_fg(cx))
        .when(!disabled, |el| {
            el.on_activate(
                cx.handler(move |this, _, window, cx| this.choose(level, index, window, cx)),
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
                    .then(|| super::Kbd::binding_for_action(action.as_ref(), None, cx))
                    .flatten();
                let lead = match (*checked, *icon) {
                    (true, _) => Some(IconName::Check),
                    (false, icon) => icon,
                };
                let slot = if self.listing.is_some() {
                    self.listing_checks().then(|| {
                        lead_slot(lead.map(|icon| Icon::new(icon).size(12.).widget())).width(12.0)
                    })
                } else {
                    Some(lead_slot(lead.map(|icon| Icon::new(icon).widget())))
                };
                row.when_some(label.clone(), |el, label| el.aria_label(label))
                    .when(*muted, |el| el.muted_fg(cx))
                    .children(slot)
                    .when_some(label.clone(), |el, label| el.child(super::fade_text(label)))
                    .when_some(content, |el, content| el.child(content))
                    .when_some(key, |el, key| {
                        el.child(
                            block()
                                .fixed()
                                .margin_left(crate::scene::Length::Auto)
                                .pad_left(cx.theme().tokens.spacing.md)
                                .muted_fg(cx)
                                .child(key.appearance(false)),
                        )
                    })
                    .widget()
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
                    .when_some(detail.clone(), |el, detail| el.aria_tooltip(detail))
                    .child(submenu_name(label.clone()))
                    .child(
                        block()
                            .fixed()
                            .horizontal()
                            .items_center()
                            .gap(4.0)
                            .margin_left(crate::scene::Length::Auto)
                            .pad_left(cx.theme().tokens.spacing.md)
                            .muted_fg(cx)
                            .children(detail.clone())
                            .child(Icon::new(IconName::ChevronRight).muted_fg(cx)),
                    )
                    .widget()
            }
            MenuItem::Separator | MenuItem::Label(_) => row.widget(),
        }
    }
}

fn ss(path: &str, part: &str) -> SmolStr {
    format!("{path}-{part}").into()
}

fn submenu_name(name: SmolStr) -> crate::scene::Block {
    block()
        .min_width(0.0)
        .max_width(SUBMENU_LABEL_MAX)
        .child(super::fade_text(name))
}

fn lead_slot(lead: Option<Widget>) -> crate::scene::Block {
    block()
        .fixed()
        .width(16.0)
        .horizontal()
        .justify_center()
        .children(lead)
}

type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu>;
type ItemRenderer = Rc<dyn Fn(&mut Surface, &mut ClientUi) -> Widget>;
type TriggerMark<T> = Box<dyn FnOnce(T, bool) -> T>;
type AfterChoose = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

#[derive(Default)]
struct MenuState {
    menu: Option<WeakModel<PopupMenu>>,
}
impl MenuState {
    fn current(&self) -> Option<Model<PopupMenu>> {
        self.menu.as_ref()?.upgrade()
    }
}

fn menu_popover<T>(
    id: ViewKey,
    trigger: impl FnOnce(bool) -> T + 'static,
    button: PointerButton,
    builder: MenuBuilder,
    touch: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> impl IntoWidget
where
    T: Interactive + IntoWidget + 'static,
{
    let menu_state = window.local((id.clone(), "menu-state"), cx, |_, _| MenuState::default());
    super::Popover::new(id)
        .appearance(false)
        .mouse_button(button)
        .overlay_closable(true)
        .on_open_change({
            let menu_state = menu_state.clone();
            move |open, _, cx| {
                if *open {
                    menu_state.update(cx, |state, _| state.menu = None);
                } else if let Some(menu) = menu_state.read(cx).current() {
                    menu.update(cx, |menu, cx| menu.dismiss(cx));
                }
            }
        })
        .trigger_with(move |open, toggle, _, _| {
            trigger(open)
                .when_some(toggle, |trigger, toggle| {
                    trigger.on_activate(move |_, window, cx| {
                        toggle(window, cx);
                    })
                })
                .widget()
        })
        .content(move |popover, window, cx| {
            if let Some(menu) = menu_state.read(cx).current() {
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
            menu_state.update(cx, |state, _| state.menu = Some(menu.downgrade()));
            menu.focus_handle(cx).focus(window, cx);
            let popover = cx.owner().downgrade();
            window
                .subscribe(&menu, cx, move |_, _: &Dismiss, window, cx| {
                    let _ = popover.update(cx, |state, cx| state.dismiss(window, cx));
                })
                .detach();
            menu
        })
}

pub trait ContextMenuExt: Interactive + Container + Decorate + IntoWidget + 'static {
    #[track_caller]
    fn context_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu + 'static,
    ) -> ContextMenu<Self>
    where
        Self: Sized,
    {
        let id = self
            .input()
            .id
            .clone()
            .unwrap_or_else(|| ViewKey::from(std::panic::Location::caller().to_string()));
        ContextMenu {
            id,
            trigger: self,
            builder: Rc::new(builder),
            touch: false,
            reveal: None,
        }
    }
}
impl<T: Interactive + Container + Decorate + IntoWidget + 'static> ContextMenuExt for T {}

pub struct ContextMenu<T: Interactive + Container + Decorate + IntoWidget + 'static> {
    id: ViewKey,
    trigger: T,
    builder: MenuBuilder,
    touch: bool,
    reveal: Option<(crate::motion::ListHover, SmolStr)>,
}

impl<T: Interactive + Container + Decorate + IntoWidget + 'static> ContextMenu<T> {
    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }

    pub(crate) fn reveals(
        mut self,
        hover: &crate::motion::ListHover,
        item: impl Into<SmolStr>,
    ) -> Self {
        self.reveal = Some((hover.clone(), item.into()));
        self
    }
}

#[derive(Default)]
struct ContextMenuState {
    menu: Option<Model<PopupMenu>>,
    closing: bool,
    reveal: Option<crate::motion::HoverHold>,
    position: Point,
    _subscription: Option<Subscription>,
}

impl<T: Interactive + Container + Decorate + IntoWidget + 'static> Control for ContextMenu<T> {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let state = window.local((self.id.clone(), "context-menu"), cx, |_, _| {
            ContextMenuState::default()
        });
        let builder = self.builder;
        let touch = self.touch;
        let reveal = self.reveal;
        let build = Rc::new(move |window: &mut Surface, cx: &mut ClientUi| {
            let builder = builder.clone();
            PopupMenu::build(window, cx, |mut menu, window, cx| {
                menu.touch = touch;
                builder(menu, window, cx)
            })
        });
        let present = Rc::new(
            move |menu: Model<PopupMenu>,
                  position: Point,
                  state: Model<ContextMenuState>,
                  window: &mut Surface,
                  cx: &mut ClientUi| {
                let previous_focus = window.focused(cx);
                let menu_focus = menu.focus_handle(cx);

                let subscription = window.subscribe(&menu, cx, {
                    let state = state.downgrade();
                    move |_, _: &Dismiss, window, cx| {
                        let _ = state.update(cx, |state, cx| {
                            state.closing = true;
                            cx.changed();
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
                state.update(cx, |state, cx| {
                    state.menu = Some(menu);
                    cx.changed();
                    state.closing = false;
                    state.position = position;
                    state._subscription = Some(subscription);
                });
                window.refresh();
            },
        );
        let mut trigger = self.trigger.on_press(PointerButton::Secondary, {
            let state = state.clone();
            let (build, present) = (build.clone(), present.clone());
            move |event: &Pointer, window, cx| {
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
            trigger = trigger.on_input(false, move |event, info, window, cx| {
                if !matches!(event, fuju::Event::LongPress { .. }) {
                    return;
                }
                let menu = build(window, cx);
                if menu.read(cx).is_empty() {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.haptic(crate::session::Haptic::LongPress);
                present(menu, info.position, state.clone(), window, cx);
            });
        }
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
            let surface = block()
                .opacity(progress)
                .top(crate::motion::lift(progress))
                .child(menu.clone());
            let surface = if closing {
                surface.child(block().absolute().inset(0.0).intercept_pointer())
            } else {
                surface.on_press_outside(move |_, window, cx| {
                    crate::overlay::dismiss_outside(window, cx);
                    menu.update(cx, |menu, cx| menu.dismiss(cx));
                })
            };
            trigger = trigger.child(
                block()
                    .popup(fuju::PopupOptions {
                        margin: 8.,
                        ..crate::overlay::floating(
                            if closing {
                                fuju::PopupMode::Passive
                            } else {
                                fuju::PopupMode::NonModal
                            },
                            fuju::Placement::At(position),
                        )
                    })
                    .child(surface),
            );
        }
        trigger
    }
}

pub trait DropdownMenu: Interactive + IntoWidget + 'static {
    #[track_caller]
    fn dropdown_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu + 'static,
    ) -> DropdownMenuPopover<Self>
    where
        Self: Sized,
    {
        let id = self
            .input()
            .id
            .clone()
            .unwrap_or_else(|| ViewKey::from(std::panic::Location::caller().to_string()));
        DropdownMenuPopover {
            id,
            trigger: self,
            builder: Rc::new(builder),
            touch: false,
            mark: None,
        }
    }
}
impl<T: Interactive + IntoWidget + 'static> DropdownMenu for T {}

pub struct DropdownMenuPopover<T: Interactive + IntoWidget + 'static> {
    id: ViewKey,
    trigger: T,
    builder: MenuBuilder,
    touch: bool,
    mark: Option<TriggerMark<T>>,
}
impl<T: Interactive + IntoWidget + 'static> DropdownMenuPopover<T> {
    pub fn marks_open(mut self, mark: impl FnOnce(T, bool) -> T + 'static) -> Self {
        self.mark = Some(Box::new(mark));
        self
    }
    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }
}
impl<T: Interactive + IntoWidget + 'static> Control for DropdownMenuPopover<T> {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        menu_popover(
            self.id,
            move |open| match self.mark {
                Some(mark) => mark(self.trigger, open),
                None => self.trigger,
            },
            PointerButton::Primary,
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
    use crate::test_frames::Driver;
    use crate::test_frames::draw_settled;

    fn touch(cx: &mut Driver, phase: fuju::Touch, position: Point) {
        cx.contact(1, phase, position);
        crate::test_frames::draw(cx);
    }

    struct AccessibleDropdown;
    impl Component for AccessibleDropdown {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .id("actions")
                .width(160.)
                .height(36.)
                .role(fuju::Role::Button)
                .aria_label("Actions for #716")
                .child("Actions")
                .dropdown_menu(|menu, _, _| {
                    menu.submenu("Choose", |menu| {
                        menu.menu("Copy", CopyText("choice".into()))
                            .menu("Other", Cancel)
                    })
                })
        }
    }
    #[test]
    fn named_desktop_dropdown_press_opens_menu() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let (_view, cx) = cx.mount(|_, _| AccessibleDropdown);
        cx.resize(fuju::Size::new(1024., 768.));
        crate::test_frames::draw(cx);
        assert!(cx.bounds("tcode-popup-menu").is_none());
        assert!(cx.access("Actions for #716", fuju::AccessAction::Click));
        crate::test_frames::draw(cx);
        assert!(cx.bounds("tcode-popup-menu").is_some());
        draw_settled(cx);
        let parent = cx
            .visible_bounds("menu-item-0")
            .expect("menu row visible")
            .center();
        glide(cx, parent);
        rest(cx);
        let choice = cx.bounds("menu-item-0-0").unwrap().center();
        cx.click_at(choice, Default::default());
        draw_settled(cx);
        assert_eq!(copied(cx).as_deref(), Some("choice"));
        assert!(cx.bounds("tcode-popup-menu").is_none());
    }

    struct MoreMenu(Rc<Cell<bool>>);
    impl Component for MoreMenu {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let covered = self.0.clone();
            block().fill().pad_top(200.).child(
                crate::widgets::Button::new("more")
                    .label("More")
                    .test_id(|| "more-trigger".into())
                    .dropdown_menu(move |menu, _, cx| {
                        covered.set(true);
                        let covered = covered.clone();
                        cx.on_release(move |_, _| covered.set(false)).detach();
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

    #[test]
    fn a_touch_dropdown_delivers_its_action() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let covered = Rc::new(Cell::new(false));
        let flag = covered.clone();
        let (_, cx) = cx.mount(move |_, _| MoreMenu(flag));
        cx.resize(fuju::Size::new(393., 852.));
        crate::test_frames::draw(cx);
        let trigger = cx.bounds("more-trigger").unwrap().center();
        touch(cx, fuju::Touch::Start, trigger);
        touch(cx, fuju::Touch::End, trigger);
        crate::test_frames::draw(cx);
        crate::test_frames::draw(cx);
        let row = cx.bounds("menu-item-0").expect("menu opens");
        assert!(covered.get());
        touch(cx, fuju::Touch::Start, row.center());
        touch(cx, fuju::Touch::End, row.center());
        cx.flush();
        assert!(cx.bounds("tcode-popup-menu").is_none());
        draw_settled(cx);
        assert!(!covered.get());
        touch(cx, fuju::Touch::Start, trigger);
        touch(cx, fuju::Touch::End, trigger);
        crate::test_frames::draw(cx);
        let row = cx.bounds("menu-item-1").expect("menu reopens");
        touch(cx, fuju::Touch::Start, row.center());
        touch(cx, fuju::Touch::End, row.center());
        cx.flush();
        let copied = cx.clipboard_text();
        assert_eq!(
            (copied, cx.opened_url()),
            (
                Some("https://example.com/pr/716".into()),
                Some("https://example.com/pr/716".into())
            )
        );
    }

    struct TwoMenus;
    impl Component for TwoMenus {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let target = |name: &'static str| {
                block()
                    .id(name)
                    .test_id(move || name.into())
                    .size(60.)
                    .context_menu(|menu, _, _| menu.menu("Choose", Cancel))
                    .touch(true)
            };
            block()
                .fill()
                .vertical()
                .justify_between()
                .child(target("first"))
                .child(target("second"))
        }
    }

    #[test]
    fn a_long_press_outside_an_open_menu_only_closes_it() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let (_, cx) = cx.mount(|_, _| TwoMenus);
        crate::test_frames::resize_phone(cx);
        let mut opened = |target: &'static str| {
            crate::test_frames::long_press(cx, target);
            crate::test_frames::draw_settled(cx);
            cx.bounds("tcode-popup-menu").map(|menu| menu.origin())
        };
        let first = opened("first").expect("the first menu opens");
        assert_eq!(opened("second"), None);
        assert_ne!(opened("second").expect("the second menu opens"), first);
    }

    struct Folded {
        touch: bool,
    }
    impl Component for Folded {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block().fill().child(
                block()
                    .id("row")
                    .test_id(|| "row".into())
                    .size(40.)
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

    fn folded(cx: &mut Driver, touch: bool) -> &mut Driver {
        cx.with_client(crate::test_client::init);
        let (_, cx) = cx.mount(|_, _| Folded { touch });
        cx.resize(fuju::Size::new(800., 600.));
        draw_settled(cx);
        let row = cx.bounds("row").unwrap().center();
        cx.press(row, PointerButton::Secondary, Default::default());
        cx.release(row, PointerButton::Secondary, Default::default());
        draw_settled(cx);
        cx
    }

    fn glide(cx: &mut Driver, to: Point) {
        cx.move_to(to, Default::default());
        crate::test_frames::draw(cx);
    }

    fn rest(cx: &mut Driver) {
        cx.advance(SUBMENU_AIM_GRACE + SUBMENU_OPEN_DELAY);
        draw_settled(cx);
    }

    fn copied(cx: &mut Driver) -> Option<String> {
        cx.clipboard_text()
    }

    #[test]
    fn a_submenu_survives_the_diagonal_toward_it_and_yields_to_a_resting_pointer() {
        let cx = &mut crate::test_frames::Driver::new();
        let cx = folded(cx, false);
        let first = cx.bounds("menu-item-0").unwrap();
        let second = cx.bounds("menu-item-1").unwrap();
        glide(cx, first.center());
        rest(cx);
        let submenu = cx.bounds("menu-item-0-submenu").expect("hover opens");
        assert!(submenu.x >= first.right());

        glide(cx, fuju::Point::new(second.right() - 20., second.y + 4.));
        assert!(cx.bounds("menu-item-0-submenu").is_some());
        let last = cx.bounds("menu-item-0-3").unwrap().center();
        glide(cx, last);
        rest(cx);
        assert!(cx.bounds("menu-item-0-submenu").is_some());

        glide(cx, second.center());
        rest(cx);
        assert!(cx.bounds("menu-item-0-submenu").is_none());
        let choice = cx.bounds("menu-item-1-1").expect("the other opens");
        cx.click_at(choice.center(), Default::default());
        draw_settled(cx);
        assert_eq!(copied(cx).as_deref(), Some("second-b"));
        assert!(cx.bounds("tcode-popup-menu").is_none());
    }

    #[test]
    fn the_keyboard_walks_into_and_out_of_a_submenu() {
        let cx = &mut crate::test_frames::Driver::new();
        let cx = folded(cx, false);
        cx.keys("down down right");
        draw_settled(cx);
        assert!(cx.bounds("menu-item-1-submenu").is_some());
        cx.keys("escape");
        draw_settled(cx);
        assert!(cx.bounds("menu-item-1-submenu").is_none());
        assert!(cx.bounds("tcode-popup-menu").is_some());
        cx.keys("up enter down enter");
        draw_settled(cx);
        assert_eq!(copied(cx).as_deref(), Some("first-b"));
        assert!(cx.bounds("tcode-popup-menu").is_none());
    }

    #[test]
    fn a_touch_submenu_takes_the_menus_place_and_goes_back() {
        let cx = &mut crate::test_frames::Driver::new();
        let cx = folded(cx, true);
        let tap = |cx: &mut Driver, row: &'static str| {
            let at = cx.bounds(row).expect(row).center();
            touch(cx, fuju::Touch::Start, at);
            touch(cx, fuju::Touch::End, at);
            draw_settled(cx);
        };
        tap(cx, "menu-item-1");
        assert!(cx.bounds("menu-item-0").is_none());
        tap(cx, "menu-back");
        assert!(cx.bounds("menu-item-1-0").is_none());
        tap(cx, "menu-item-0");
        tap(cx, "menu-item-0-2");
        assert_eq!(copied(cx).as_deref(), Some("first-c"));
        assert!(cx.bounds("tcode-popup-menu").is_none());
    }

    #[test]
    fn a_group_of_one_stands_unfolded() {
        let cx = &mut crate::test_frames::Driver::new();
        let cx = folded(cx, false);
        let only = cx.bounds("menu-item-2").unwrap().center();
        cx.click_at(only, Default::default());
        assert_eq!(copied(cx).as_deref(), Some("only"));
    }
}
