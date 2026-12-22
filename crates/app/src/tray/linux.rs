use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_lite::{StreamExt as _, future};
use gpui::{Image, ImageFormat, SvgRenderer, Window};
use smol::lock::Mutex as AsyncMutex;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, Structure, Variant};

use super::Event;
use super::menu::{Action, Entry, Menu};

mod activation;
pub(crate) use activation::activate;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/StatusNotifierItem/Menu";
const FIRST_SUBMENU_ID: i32 = 500;
const FIRST_ACTION_ID: i32 = 1_000;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const IMAGES: [&[u8]; 2] = [
    include_bytes!("../../../../assets/icons/app/tray-24.png"),
    include_bytes!("../../../../assets/icons/app/tray-48.png"),
];

static SERVING: AsyncMutex<()> = AsyncMutex::new(());

type Pixmap = (i32, i32, Vec<u8>);
type Properties = HashMap<String, Variant<'static>>;
type Layout = (i32, Properties, Vec<Variant<'static>>);

#[derive(Default)]
struct Shown {
    tooltip: String,
    root: Node,
    revision: u32,
    actions: Vec<Action>,
}

#[derive(Default)]
struct Node {
    id: i32,
    properties: Properties,
    children: Vec<Node>,
}

#[derive(Default)]
struct Used {
    plain: i32,
    submenus: i32,
    actions: Vec<usize>,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Shown>>);

pub(super) struct Icon {
    shared: Shared,
    changed: async_channel::Sender<()>,
}

fn bus_name(data_dir: &Path) -> String {
    let path = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    format!("com.tryanks.tcode.Tray.d{:016x}", hasher.finish())
}

pub(crate) fn raise_running(data_dir: &Path) -> bool {
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let raised = zbus::block_on(async {
        zbus::Connection::session()
            .await?
            .call_method(
                Some(bus_name(data_dir).as_str()),
                ITEM_PATH,
                Some("com.tryanks.tcode.Tray"),
                "Raise",
                &(token,),
            )
            .await
    });
    raised.is_ok()
}

pub(crate) fn in_front(window: &Window) -> bool {
    window.is_visible() && window.is_window_active()
}

impl Icon {
    pub(super) fn new(events: async_channel::Sender<Event>) -> Result<Self, String> {
        let data_dir = tcode_services::store::data_dir().map_err(|error| error.to_string())?;
        let pixmaps = IMAGES
            .into_iter()
            .map(pixmap)
            .collect::<Result<Vec<_>, _>>()?;
        let shared = Shared::default();
        let (changed, changes) = async_channel::bounded(1);
        smol::spawn({
            let shared = shared.clone();
            async move {
                let _serving = SERVING.lock().await;
                let name = bus_name(&data_dir);
                if let Err(error) = serve(name, pixmaps, shared, changes, events.clone()).await {
                    log::error!("the tray icon is not on the session bus: {error}");
                    let _ = events.try_send(Event::Lost);
                }
            }
        })
        .detach();
        Ok(Self { shared, changed })
    }

    pub(super) fn show(&mut self, menu: &Menu) {
        self.shared.lock().show(menu);
        let _ = self.changed.try_send(());
    }
}

fn pixmap(png: &[u8]) -> Result<Pixmap, String> {
    let image = Image::from_bytes(ImageFormat::Png, png.to_vec())
        .to_image_data(SvgRenderer::new(Arc::new(())))
        .map_err(|error| error.to_string())?;
    let size = image.size(0);
    let bgra = image.as_bytes(0).ok_or("the tray image has no frame")?;
    let argb = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[blue, green, red, alpha]| [alpha, red, green, blue])
        .collect();
    Ok((size.width.0, size.height.0, argb))
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Shown> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Shown {
    fn show(&mut self, menu: &Menu) {
        self.tooltip.clone_from(&menu.tooltip);
        self.root = Node {
            id: 0,
            properties: Properties::from([("children-display".into(), "submenu".into())]),
            children: self.nodes(&menu.entries, &mut Used::default()),
        };
        self.revision = self.revision.wrapping_add(1);
    }

    fn nodes(&mut self, entries: &[Entry], used: &mut Used) -> Vec<Node> {
        let text = |label: &str| Variant::from(label.replace('_', "__"));
        entries
            .iter()
            .map(|entry| {
                let (kind, label, action) = match entry {
                    Entry::Separator => ("separator", String::new(), None),
                    Entry::Heading(label) | Entry::Submenu { label, .. } => {
                        ("standard", label.clone(), None)
                    }
                    Entry::Item { label, action } => {
                        ("standard", label.clone(), Some(action.clone()))
                    }
                    Entry::Thread(thread) => {
                        let mut label = thread.short_title();
                        let detail = thread.detail();
                        if !detail.is_empty() {
                            label.push_str(" · ");
                            label.push_str(&detail);
                        }
                        ("standard", label, Some(Action::Thread(thread.id.clone())))
                    }
                };
                let mut properties = Properties::from([
                    ("type".into(), kind.into()),
                    ("label".into(), text(&label)),
                    (
                        "enabled".into(),
                        (!matches!(entry, Entry::Separator | Entry::Heading(_))).into(),
                    ),
                    ("visible".into(), true.into()),
                ]);
                let mut children = Vec::new();
                let id = if let Some(action) = action {
                    FIRST_ACTION_ID + self.slot(action, used) as i32
                } else if let Entry::Submenu { entries, .. } = entry {
                    properties.insert("children-display".into(), "submenu".into());
                    children = self.nodes(entries, used);
                    used.submenus += 1;
                    FIRST_SUBMENU_ID + used.submenus
                } else {
                    used.plain += 1;
                    used.plain
                };
                Node {
                    id,
                    properties,
                    children,
                }
            })
            .collect()
    }

    fn slot(&mut self, action: Action, used: &mut Used) -> usize {
        let known = self.actions.iter().enumerate().find_map(|(slot, known)| {
            (*known == action && !used.actions.contains(&slot)).then_some(slot)
        });
        let slot = known.unwrap_or_else(|| {
            self.actions.push(action);
            self.actions.len() - 1
        });
        used.actions.push(slot);
        slot
    }

    fn action(&self, id: i32) -> Option<Action> {
        let index = usize::try_from(id.checked_sub(FIRST_ACTION_ID)?).ok()?;
        self.actions.get(index).cloned()
    }
}

impl Node {
    fn find(&self, id: i32) -> Option<&Node> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    fn properties_of_all(&self, into: &mut Vec<(i32, Properties)>) {
        into.push((self.id, self.properties.clone()));
        for child in &self.children {
            child.properties_of_all(into);
        }
    }

    fn layout(&self, depth: i32) -> Layout {
        let children = if depth == 0 {
            Vec::new()
        } else {
            self.children
                .iter()
                .map(|child| Variant::from(Structure::from(child.layout(depth - 1))))
                .collect()
        };
        (self.id, self.properties.clone(), children)
    }
}

struct Item {
    pixmaps: Vec<Pixmap>,
    shared: Shared,
    events: async_channel::Sender<Event>,
    clicked: Option<Instant>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        "com.tryanks.tcode"
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        "Tcode"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }

    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        self.pixmaps.clone()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<Pixmap>, String, String) {
        let title = self.shared.lock().tooltip.clone();
        (String::new(), Vec::new(), title, String::new())
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let doubled = self
            .clicked
            .take()
            .is_some_and(|clicked| clicked.elapsed() < DOUBLE_CLICK);
        if !doubled {
            self.clicked = Some(Instant::now());
            let _ = self.events.try_send(Event::Clicked);
        }
    }

    fn provide_xdg_activation_token(&self, token: String) {
        activation::provide(token);
    }

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Raise(async_channel::Sender<Event>);

#[zbus::interface(name = "com.tryanks.tcode.Tray")]
impl Raise {
    fn raise(&self, token: String) {
        activation::provide(token);
        let _ = self.0.try_send(Event::Chosen(Action::Open));
    }
}

struct DbusMenu {
    shared: Shared,
    events: async_channel::Sender<Event>,
}

impl DbusMenu {
    fn chosen(&self, id: i32, event: &str) {
        if event == "clicked"
            && let Some(action) = self.shared.lock().action(id)
        {
            let _ = self.events.try_send(Event::Chosen(action));
        }
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl DbusMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(
        &self,
        parent: i32,
        depth: i32,
        _properties: Vec<String>,
    ) -> zbus::fdo::Result<(u32, Layout)> {
        let shown = self.shared.lock();
        let node = shown
            .root
            .find(parent)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no item {parent}")))?;
        Ok((shown.revision, node.layout(depth)))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _properties: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        let shown = self.shared.lock();
        if ids.is_empty() {
            let mut all = Vec::new();
            shown.root.properties_of_all(&mut all);
            return all;
        }
        ids.into_iter()
            .filter_map(|id| Some((id, shown.root.find(id)?.properties.clone())))
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<Variant<'static>> {
        self.shared
            .lock()
            .root
            .find(id)
            .and_then(|node| node.properties.get(&name).cloned())
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no {name} on item {id}")))
    }

    fn event(&self, id: i32, event: String, _data: Variant<'_>, _time: u32) {
        self.chosen(id, &event);
    }

    fn event_group(&self, events: Vec<(i32, String, Variant<'_>, u32)>) -> Vec<i32> {
        for (id, event, _, _) in events {
            self.chosen(id, &event);
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.kde.StatusNotifierWatcher",
    default_service = "org.kde.StatusNotifierWatcher",
    default_path = "/StatusNotifierWatcher"
)]
trait Watcher {
    fn register_status_notifier_item(&self, service: &str) -> zbus::Result<()>;

    #[zbus(property(emits_changed_signal = "false"))]
    fn is_status_notifier_host_registered(&self) -> zbus::Result<bool>;

    #[zbus(signal)]
    fn status_notifier_host_registered(&self) -> zbus::Result<()>;

    #[zbus(signal)]
    fn status_notifier_host_unregistered(&self) -> zbus::Result<()>;
}

async fn serve(
    name: String,
    pixmaps: Vec<Pixmap>,
    shared: Shared,
    changes: async_channel::Receiver<()>,
    events: async_channel::Sender<Event>,
) -> zbus::Result<()> {
    enum Step {
        Changed,
        Watcher,
        Removed,
        Disconnected,
    }

    let item = Item {
        pixmaps,
        shared: shared.clone(),
        events: events.clone(),
        clicked: None,
    };
    let menu = DbusMenu {
        shared: shared.clone(),
        events: events.clone(),
    };
    let connection = zbus::connection::Builder::session()
        .serve_at(ITEM_PATH, item)
        .serve_at(ITEM_PATH, Raise(events.clone()))
        .serve_at(MENU_PATH, menu)
        .name(name.as_str())
        .build()
        .await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    let owners = bus
        .receive_name_owner_changed_with_args(&[(0, WATCHER)])
        .await?;
    let watcher = WatcherProxy::new(&connection).await?;
    let arrivals = watcher.receive_status_notifier_host_registered().await?;
    let departures = watcher.receive_status_notifier_host_unregistered().await?;
    let mut hosts = owners
        .map(drop)
        .or(arrivals.map(drop))
        .or(departures.map(drop));
    let item = SignalEmitter::new(&connection, ITEM_PATH)?;
    let menu = SignalEmitter::new(&connection, MENU_PATH)?;

    let mut step = Step::Watcher;
    loop {
        match step {
            Step::Changed => {
                let revision = shared.lock().revision;
                Item::new_tool_tip(&item).await?;
                DbusMenu::layout_updated(&menu, revision, 0).await?;
            }
            Step::Watcher => {
                let shown = watcher.register_status_notifier_item(&name).await.is_ok()
                    && watcher
                        .is_status_notifier_host_registered()
                        .await
                        .unwrap_or(false);
                let _ = events.try_send(Event::Available(shown));
            }
            Step::Removed => break,
            Step::Disconnected => {
                return Err(zbus::Error::Failure("the session bus closed".into()));
            }
        }
        step = future::or(
            async {
                match changes.recv().await {
                    Ok(()) => Step::Changed,
                    Err(_) => Step::Removed,
                }
            },
            async {
                match hosts.next().await {
                    Some(()) => Step::Watcher,
                    None => Step::Disconnected,
                }
            },
        )
        .await;
    }
    drop(hosts);
    connection.close().await
}
