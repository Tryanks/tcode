//! Every image Tcode draws: what it reads from the host (previews, icons, pull request media)
//! and by URL, decoded here, and the pictures it makes itself ([`Owned`]), held within a budget.
//!
//! gpui-base has no bounded image cache. GPUI's asset memo keeps every read until it is
//! removed and each window's atlas keeps every tile until it is dropped, and its `ImageCache`
//! reaches neither an `ImageSource::Custom` source nor, under its `image_cache` element,
//! gpui-fast's rebuild of a nested view on its own (`Window::rebuild_here`). So Tcode reads,
//! decodes and lets go of its images here, until gpui-base offers a cache.
//!
//! gpui-fast draws a frame again without the code that painted it: a view drawn from last frame
//! replays its sprites, a clean window presents its last frame again, a scroll layer composites
//! what it painted. A sprite carries its atlas tile, and one drawn after its tile left the atlas
//! shows nothing or another image's pixels. What gpui-fast keeps for exactly as long as such a
//! frame may still be shown is the element state of what it drew, so every element that asks for
//! an image keeps a `Claim` there and every element that draws one a `Lease`: a decode leaves
//! memory and every atlas only after the frame that let go of its last lease, and only what no
//! element claims is let go of to keep within the budget.
use gpui::{
    App, AsyncApp, BorrowAppContext as _, ElementId, EntityId, Global, ImageCacheError,
    ImageSource, RenderImage, SharedString, SharedUri, Task, Window, WindowId,
};
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    hash::{Hash as _, Hasher as _},
    path::PathBuf,
    pin::Pin,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};
use tcode_client::HostLink;
use tcode_protocol::{Query, QueryResponse};
#[cfg(target_family = "wasm")]
use web_time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageHost(u64);

impl ImageHost {
    pub(crate) const NONE: Self = Self(0);
}

#[derive(Default)]
pub(crate) struct HostImages {
    links: HashMap<ImageHost, HostLink>,
}
impl Global for HostImages {}

impl HostImages {
    pub(crate) fn open(link: HostLink, cx: &mut App) -> ImageHost {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let host = ImageHost(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.update_global::<Self, _>(|images, _| {
            images.links.insert(host, link);
        });
        host
    }

    pub(crate) fn close(host: ImageHost, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.update_global::<Self, _>(|images, _| {
                images.links.remove(&host);
            });
        }
    }

    pub(crate) fn link(host: ImageHost, cx: &App) -> Option<HostLink> {
        cx.try_global::<Self>()?.links.get(&host).cloned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ImageRequest {
    Preview {
        path: PathBuf,
        pixels: u32,
        cover: bool,
    },
    ItemPreview {
        session_id: String,
        item_id: String,
        image_index: usize,
        width: u32,
        height: u32,
    },
    Thumbnail(PathBuf),
    Project {
        id: String,
        override_path: Option<PathBuf>,
        pixels: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MediaRequest {
    session_id: String,
    key: tcode_core::pull_request::PullRequestKey,
    account: String,
    url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Source {
    Host(ImageHost, ImageRequest),
    Media(ImageHost, MediaRequest),
    Url(SharedUri),
}

impl Source {
    fn host(&self) -> Option<ImageHost> {
        match self {
            Self::Host(host, _) | Self::Media(host, _) => Some(*host),
            Self::Url(_) => None,
        }
    }
}

#[derive(Clone)]
enum Answer {
    Image(Rc<Decoded>),
    External(String),
    Elsewhere,
    TooLarge,
    Unavailable(SharedString),
    /// The read never reached the host's answer; it is asked again when next drawn.
    Unreached(Instant),
}

#[derive(Clone)]
struct Expiry {
    at: Instant,
    validator: Option<String>,
}

struct Entry {
    answer: Option<Answer>,
    read: Option<Task<()>>,
    hold: Rc<Hold>,
    waiting: HashSet<EntityId>,
    /// Read again when next drawn, and drawn as it is until that read lands.
    stale: bool,
    expiry: Option<Expiry>,
}

impl Entry {
    fn new(after_frame: Rc<AfterFrame>) -> Self {
        Self {
            answer: None,
            read: None,
            hold: Rc::new(Hold {
                released: Cell::new(after_frame.tick()),
                after_frame,
            }),
            waiting: HashSet::new(),
            stale: false,
            expiry: None,
        }
    }

    fn held(&self) -> bool {
        Rc::strong_count(&self.hold) > 1
            || matches!(&self.answer, Some(Answer::Image(decoded)) if Rc::strong_count(decoded) > 1)
    }
}

struct Hold {
    released: Cell<u64>,
    after_frame: Rc<AfterFrame>,
}

struct Claim(Rc<Hold>);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.released.set(self.0.after_frame.tick());
        self.0.after_frame.schedule();
    }
}

enum Read {
    Image {
        image: Arc<RenderImage>,
        expiry: Option<Expiry>,
    },
    /// The copy the read's validator names is current until then.
    NotModified(Instant),
    External(String),
    Elsewhere,
    TooLarge,
    Unavailable(SharedString),
    Unreached(Instant),
}

type Reading = Pin<Box<dyn Future<Output = Read> + Send>>;

fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(100 * 365 * 24 * 3600)
}

/// Query errors `HostLink` raises before the host answered.
const UNREACHED: [&str; 2] = ["transport_closed", "disconnected"];

/// A read that did not reach the host is asked again only when drawn this long after it failed,
/// so a link that fails at once cannot turn each redraw into another read.
const RETRY_UNREACHED: Duration = Duration::from_secs(5);

pub(crate) const MAX_PREVIEW_PIXELS: u32 = 1024;

#[cfg(not(any(target_os = "ios", target_os = "android", target_family = "wasm")))]
const BUDGET: usize = 256 << 20;
#[cfg(any(target_os = "ios", target_os = "android", target_family = "wasm"))]
const BUDGET: usize = 96 << 20;

struct Decoded {
    image: Arc<RenderImage>,
    bytes: usize,
    windows: RefCell<Vec<WindowId>>,
    after_frame: Rc<AfterFrame>,
}

impl Decoded {
    fn new(image: Arc<RenderImage>, after_frame: Rc<AfterFrame>) -> Self {
        let bytes = (0..image.frame_count())
            .filter_map(|frame| image.as_bytes(frame))
            .map(<[u8]>::len)
            .sum();
        Self {
            image,
            bytes,
            windows: RefCell::default(),
            after_frame,
        }
    }

    fn cost(&self) -> usize {
        self.bytes * (1 + self.windows.borrow().len())
    }
}

impl Drop for Decoded {
    fn drop(&mut self) {
        self.after_frame
            .retired
            .borrow_mut()
            .push(self.image.clone());
        self.after_frame.schedule();
    }
}

struct Lease(Rc<Decoded>);

/// Sweeps after the frame that let go of an image. Leases are let go while a window draws, when
/// that window is out of the app's list and so out of `App::drop_image`'s reach.
struct AfterFrame {
    app: AsyncApp,
    /// Gone with the app's globals, after which nothing is swept.
    alive: Weak<()>,
    scheduled: Cell<bool>,
    clock: Cell<u64>,
    retired: RefCell<Vec<Arc<RenderImage>>>,
}

impl AfterFrame {
    fn tick(&self) -> u64 {
        let tick = self.clock.get() + 1;
        self.clock.set(tick);
        tick
    }

    fn schedule(&self) {
        if self.alive.strong_count() == 0 || self.scheduled.replace(true) {
            return;
        }
        let (app, alive) = (self.app.clone(), self.alive.clone());
        // `AsyncApp::update` panics once the app is gone, which can happen before the task runs.
        self.app
            .foreground_executor()
            .spawn(async move {
                if alive.upgrade().is_some() {
                    app.update(sweep);
                }
            })
            .detach();
    }
}

struct Images {
    entries: HashMap<Source, Entry>,
    accounts: HashMap<(ImageHost, String), String>,
    after_frame: Rc<AfterFrame>,
    _alive: Rc<()>,
}
impl Global for Images {}

fn images(cx: &mut App) -> &mut Images {
    if !cx.has_global::<Images>() {
        let alive = Rc::new(());
        let after_frame = Rc::new(AfterFrame {
            app: cx.to_async(),
            alive: Rc::downgrade(&alive),
            scheduled: Cell::new(false),
            clock: Cell::new(0),
            retired: RefCell::default(),
        });
        cx.set_global(Images {
            entries: HashMap::new(),
            accounts: HashMap::new(),
            after_frame,
            _alive: alive,
        });
    }
    cx.global_mut::<Images>()
}

fn answer(source: &Source, window: &mut Window, cx: &mut App) -> Option<Answer> {
    let view = window.current_view();
    let now = cx.background_executor().now();
    let state = images(cx);
    let after_frame = state.after_frame.clone();
    let entry = state
        .entries
        .entry(source.clone())
        .or_insert_with(|| Entry::new(after_frame));
    let due = entry.stale
        || match &entry.answer {
            None => true,
            Some(Answer::Unreached(failed)) => {
                now.saturating_duration_since(*failed) >= RETRY_UNREACHED
            }
            Some(_) => entry.expiry.as_ref().is_some_and(|expiry| expiry.at <= now),
        };
    let read = due && entry.read.is_none();
    if entry.answer.is_none() || read {
        entry.waiting.insert(view);
    }
    let answer = entry.answer.clone();
    let hold = entry.hold.clone();
    let mut key = std::hash::DefaultHasher::new();
    source.hash(&mut key);
    let key = ElementId::NamedInteger("image-claim".into(), key.finish());
    window.with_global_id(key, |key, window| {
        window.with_element_state(key, |claim: Option<Claim>, _| {
            let claim = claim.filter(|claim| Rc::ptr_eq(&claim.0, &hold));
            ((), claim.unwrap_or_else(|| Claim(hold)))
        })
    });
    if read {
        start_read(source, cx);
    }
    answer
}

fn start_read(source: &Source, cx: &mut App) {
    let validator = images(cx)
        .entries
        .get(source)
        .and_then(|entry| entry.expiry.as_ref())
        .and_then(|expiry| expiry.validator.clone());
    let reading = reading(source, validator, cx);
    let landing = source.clone();
    let task = cx.spawn(async move |cx| {
        let read = cx.background_executor().spawn(reading).await;
        cx.update(|cx| landed(&landing, read, cx));
    });
    if let Some(entry) = images(cx).entries.get_mut(source) {
        entry.read = Some(task);
    }
}

fn reading(source: &Source, validator: Option<String>, cx: &mut App) -> Reading {
    let renderer = cx.svg_renderer();
    match source.clone() {
        Source::Host(host, request) => {
            let host = HostImages::link(host, cx);
            let executor = cx.background_executor().clone();
            Box::pin(async move {
                let query = match request {
                    ImageRequest::Preview {
                        path,
                        pixels,
                        cover,
                    } => Query::ReadImagePreview {
                        path,
                        pixels,
                        cover,
                    },
                    ImageRequest::ItemPreview {
                        session_id,
                        item_id,
                        image_index,
                        width,
                        height,
                    } => Query::ReadItemImagePreview {
                        session_id,
                        item_id,
                        image_index,
                        width,
                        height,
                    },
                    ImageRequest::Thumbnail(path) => Query::ReadIconImage { path },
                    ImageRequest::Project { id, pixels, .. } => Query::ReadProjectIcon {
                        project_id: id,
                        pixels,
                    },
                };
                let Some(host) = host else {
                    return Read::Unreached(executor.now());
                };
                match host.query(query).await {
                    Ok(QueryResponse::FileBytes(bytes)) => {
                        let format = image::guess_format(&bytes).ok().and_then(|format| {
                            gpui::ImageFormat::from_mime_type(format.to_mime_type())
                        });
                        match format {
                            Some(format) => decode(format, bytes, renderer, None),
                            None => Read::Unavailable("unsupported host image format".into()),
                        }
                    }
                    Err(error) if UNREACHED.contains(&error.code.as_str()) => {
                        Read::Unreached(executor.now())
                    }
                    Err(error) => Read::Unavailable(error.message.into()),
                    Ok(response) => Read::Unavailable(format!("unexpected {response:?}").into()),
                }
            })
        }
        Source::Media(host, request) => {
            let host = HostImages::link(host, cx);
            let executor = cx.background_executor().clone();
            Box::pin(async move {
                let Some(host) = host else {
                    return Read::Unreached(executor.now());
                };
                let query = Query::PullRequest {
                    session_id: request.session_id,
                    key: request.key,
                    read: tcode_protocol::PullRequestRead::Media {
                        url: request.url,
                        validator,
                    },
                };
                use tcode_protocol::{PullRequestMedia, PullRequestReadResponse};
                let (response, fresh_until) = match host.query(query).await {
                    Ok(QueryResponse::PullRequest {
                        response,
                        fresh_for,
                    }) => (
                        *response,
                        executor
                            .now()
                            .checked_add(Duration::from_secs(fresh_for))
                            .unwrap_or_else(far_future),
                    ),
                    Err(error) if error.code == "pull_request_too_large" => return Read::TooLarge,
                    Err(error) if UNREACHED.contains(&error.code.as_str()) => {
                        return Read::Unreached(executor.now());
                    }
                    Err(error) => return Read::Unavailable(error.message.into()),
                    Ok(response) => {
                        return Read::Unavailable(format!("unexpected {response:?}").into());
                    }
                };
                match response {
                    PullRequestReadResponse::Media(PullRequestMedia::Image {
                        bytes,
                        mime,
                        validator,
                        ..
                    }) => {
                        // The host decided the type; an SVG is drawn as an image only.
                        match gpui::ImageFormat::from_mime_type(&mime) {
                            Some(format) => decode(
                                format,
                                bytes,
                                renderer,
                                Some(Expiry {
                                    at: fresh_until,
                                    validator,
                                }),
                            ),
                            None => {
                                Read::Unavailable(format!("unsupported image type {mime}").into())
                            }
                        }
                    }
                    PullRequestReadResponse::Media(PullRequestMedia::NotModified { .. }) => {
                        Read::NotModified(fresh_until)
                    }
                    PullRequestReadResponse::Media(PullRequestMedia::External { mime }) => {
                        Read::External(mime)
                    }
                    PullRequestReadResponse::Media(PullRequestMedia::Unsupported) => {
                        Read::Elsewhere
                    }
                    response => Read::Unavailable(format!("unexpected {response:?}").into()),
                }
            })
        }
        Source::Url(uri) => {
            let load = <gpui::ImgResourceLoader as gpui::Asset>::load(gpui::Resource::Uri(uri), cx);
            Box::pin(async move {
                match load.await {
                    Ok(image) => Read::Image {
                        image,
                        expiry: None,
                    },
                    Err(error) => Read::Unavailable(error.to_string().into()),
                }
            })
        }
    }
}

fn decode(
    format: gpui::ImageFormat,
    bytes: Vec<u8>,
    renderer: gpui::SvgRenderer,
    expiry: Option<Expiry>,
) -> Read {
    #[cfg(target_os = "android")]
    if format == gpui::ImageFormat::Svg {
        return match crate::html::raster::android::rasterize_svg(
            &bytes,
            gpui::SMOOTH_SVG_SCALE_FACTOR,
        ) {
            Ok((image, _)) => Read::Image { image, expiry },
            Err(error) => Read::Unavailable(error.into()),
        };
    }
    match gpui::Image::from_bytes(format, bytes).to_image_data(renderer) {
        Ok(image) => Read::Image { image, expiry },
        Err(error) => Read::Unavailable(error.to_string().into()),
    }
}

fn landed(source: &Source, read: Read, cx: &mut App) {
    let images = images(cx);
    let after_frame = images.after_frame.clone();
    let Some(entry) = images.entries.get_mut(source) else {
        return;
    };
    if let Some(task) = entry.read.take() {
        task.detach();
    }
    entry.stale = false;
    let answer = match read {
        Read::Image { image, expiry } => {
            entry.expiry = expiry;
            Answer::Image(Rc::new(Decoded::new(image, after_frame.clone())))
        }
        Read::NotModified(at) => {
            if let (Some(Answer::Image(_)), Some(expiry)) = (&entry.answer, &mut entry.expiry) {
                expiry.at = at;
                entry.waiting.clear();
                return;
            }
            Answer::Unavailable("pull request media is unavailable".into())
        }
        Read::External(mime) => Answer::External(mime),
        Read::Elsewhere => Answer::Elsewhere,
        Read::TooLarge => Answer::TooLarge,
        Read::Unavailable(reason) => Answer::Unavailable(reason),
        Read::Unreached(failed) => Answer::Unreached(failed),
    };
    if !matches!(answer, Answer::Image(_)) {
        entry.expiry = None;
    }
    // A decode this replaces stays with the elements still drawing it, until they let go.
    entry.answer = Some(answer);
    let waiting = std::mem::take(&mut entry.waiting);
    for view in waiting {
        cx.notify(view);
    }
    after_frame.schedule();
}

/// `decoded`'s image, leased to the element drawing it for as long as gpui-fast keeps that
/// element's state.
///
/// A row a virtual list's scroll layer holds drops its states when it leaves the viewport while
/// the layer still holds what it painted; gpui-fast renders that row again before it shows
/// (`fast/layers/lists.rs`, `sort_rows`), so a tile the row no longer leases is never sampled on
/// screen.
fn lease(decoded: &Rc<Decoded>, window: &mut Window) -> Arc<RenderImage> {
    let id = window.window_handle().window_id();
    if !decoded.windows.borrow().contains(&id) {
        decoded.windows.borrow_mut().push(id);
    }
    // Keyed by the image, so the `img`s of one id namespace drawing it share one lease and those
    // drawing others never take its place.
    let key = ElementId::NamedInteger("image-lease".into(), decoded.image.id.0 as u64);
    window.with_global_id(key, |key, window| {
        window.with_element_state(key, |lease: Option<Lease>, _| {
            let lease = lease.filter(|lease| Rc::ptr_eq(&lease.0, decoded));
            ((), lease.unwrap_or_else(|| Lease(decoded.clone())))
        })
    });
    decoded.image.clone()
}

fn drawn(answer: Answer, window: &mut Window) -> Result<Arc<RenderImage>, ImageCacheError> {
    match answer {
        Answer::Image(decoded) => Ok(lease(&decoded, window)),
        Answer::Unavailable(reason) => Err(ImageCacheError::Asset(reason)),
        Answer::Unreached(_) => Err(ImageCacheError::Asset(
            "the host image read did not reach the host".into(),
        )),
        Answer::External(_) | Answer::Elsewhere | Answer::TooLarge => Err(ImageCacheError::Asset(
            "pull request media is not drawn as an image".into(),
        )),
    }
}

fn draw(
    source: Source,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    let answer = answer(&source, window, cx)?;
    Some(drawn(answer, window))
}

fn sweep(cx: &mut App) {
    let windows: Vec<WindowId> = cx
        .windows()
        .iter()
        .map(|window| window.window_id())
        .collect();
    let open: HashSet<ImageHost> = cx
        .try_global::<HostImages>()
        .map(|images| images.links.keys().copied().collect())
        .unwrap_or_default();
    let images = images(cx);
    let after_frame = images.after_frame.clone();
    let mut total = 0;
    let mut unheld = Vec::new();
    for (source, entry) in &images.entries {
        let cost = match &entry.answer {
            Some(Answer::Image(decoded)) => {
                decoded
                    .windows
                    .borrow_mut()
                    .retain(|window| windows.contains(window));
                decoded.cost()
            }
            _ => 0,
        };
        total += cost;
        // An answer without a picture is kept only while something asks for it, and so is a
        // first read still on its way: dropping it stops the read.
        let pictureless = entry.answer.is_some() && cost == 0;
        let unanswered = entry.answer.is_none();
        let gone = source.host().is_some_and(|held| !open.contains(&held));
        if !entry.held() && (cost > 0 || pictureless || unanswered || gone) {
            let keep = !(pictureless || unanswered || gone);
            unheld.push((keep, entry.hold.released.get(), cost, source.clone()));
        }
    }
    unheld.sort_by_key(|(keep, released, ..)| (*keep, *released));
    for (keep, _, cost, source) in unheld {
        if keep && total <= BUDGET {
            break;
        }
        images.entries.remove(&source);
        total -= cost;
    }
    let retired = std::mem::take(&mut *after_frame.retired.borrow_mut());
    for image in retired {
        cx.drop_image(image, None);
    }
    after_frame.scheduled.set(false);
}

#[derive(Clone)]
pub(crate) struct Owned(Rc<Decoded>);

impl Owned {
    pub(crate) fn new(image: Arc<RenderImage>, cx: &mut App) -> Self {
        let after_frame = images(cx).after_frame.clone();
        Self(Rc::new(Decoded::new(image, after_frame)))
    }

    pub(crate) fn image(&self) -> &Arc<RenderImage> {
        &self.0.image
    }

    pub(crate) fn source(&self) -> ImageSource {
        let decoded = self.0.clone();
        ImageSource::from(move |window: &mut Window, _: &mut App| Some(Ok(lease(&decoded, window))))
    }
}

fn source(host: ImageHost, request: impl Fn(&Window) -> ImageRequest + 'static) -> ImageSource {
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        draw(Source::Host(host, request(window)), window, cx)
    })
}

/// The host's preview of `path` for a `logical_pixels` square, covering it when `cover` is set.
/// It never falls back to the original: without a preview, the tile draws its fallback and
/// opening it reads the original.
pub(crate) fn image_preview(
    host: ImageHost,
    path: PathBuf,
    logical_pixels: f32,
    cover: bool,
) -> ImageSource {
    source(host, move |window| ImageRequest::Preview {
        path: path.clone(),
        pixels: preview_pixels(logical_pixels, window),
        cover,
    })
}

fn preview_pixels(logical: f32, window: &Window) -> u32 {
    (logical * window.scale_factor())
        .ceil()
        .clamp(1., MAX_PREVIEW_PIXELS as f32) as u32
}

pub(crate) fn item_image_preview(
    host: ImageHost,
    session_id: String,
    item_id: String,
    image_index: usize,
    width: f32,
    height: f32,
) -> ImageSource {
    source(host, move |window| ImageRequest::ItemPreview {
        session_id: session_id.clone(),
        item_id: item_id.clone(),
        image_index,
        width: preview_pixels(width, window),
        height: preview_pixels(height, window),
    })
}

pub(crate) fn remote_image(uri: SharedUri) -> ImageSource {
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        draw(Source::Url(uri.clone()), window, cx)
    })
}

pub(crate) enum MediaState {
    Loading,
    Ready,
    External(String),
    TooLarge,
    Unavailable(Option<SharedString>),
}

fn media_answer(
    host: ImageHost,
    session_id: &str,
    key: &tcode_core::pull_request::PullRequestKey,
    account: &str,
    url: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Answer> {
    let request = MediaRequest {
        session_id: session_id.to_owned(),
        key: key.clone(),
        account: account.to_owned(),
        url: url.to_owned(),
    };
    read_as(host, &request, cx);
    answer(&Source::Media(host, request), window, cx)
}

fn read_as(host: ImageHost, request: &MediaRequest, cx: &mut App) {
    let images = images(cx);
    let partition = (host, request.key.host.clone());
    if images.accounts.get(&partition) == Some(&request.account) {
        return;
    }
    images.accounts.insert(partition, request.account.clone());
    images.entries.retain(|source, _| {
        !matches!(source, Source::Media(held_host, held)
            if *held_host == host
                && held.key.host == request.key.host
                && held.account != request.account)
    });
}

pub(crate) fn pull_request_media_state(
    host: ImageHost,
    session_id: &str,
    key: &tcode_core::pull_request::PullRequestKey,
    account: &str,
    url: &str,
    window: &mut Window,
    cx: &mut App,
) -> MediaState {
    match media_answer(host, session_id, key, account, url, window, cx) {
        None => MediaState::Loading,
        Some(Answer::Image(_) | Answer::Elsewhere) => MediaState::Ready,
        Some(Answer::External(mime)) => MediaState::External(mime),
        Some(Answer::TooLarge) => MediaState::TooLarge,
        Some(Answer::Unavailable(reason)) => MediaState::Unavailable(Some(reason)),
        Some(Answer::Unreached(_)) => MediaState::Unavailable(None),
    }
}

pub(crate) fn pull_request_media(
    host: ImageHost,
    session_id: String,
    key: tcode_core::pull_request::PullRequestKey,
    account: String,
    url: String,
) -> ImageSource {
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        match media_answer(host, &session_id, &key, &account, &url, window, cx)? {
            Answer::Elsewhere => draw(Source::Url(url.clone().into()), window, cx),
            answer => Some(drawn(answer, window)),
        }
    })
}

pub(crate) fn retry_failed_pull_request_media(
    key: &tcode_core::pull_request::PullRequestKey,
    cx: &mut App,
) {
    if !cx.has_global::<Images>() {
        return;
    }
    images(cx).entries.retain(|source, entry| {
        !(matches!(source, Source::Media(_, request) if request.key == *key)
            && matches!(
                entry.answer,
                Some(Answer::TooLarge | Answer::Unavailable(_))
            ))
    });
}

pub(crate) fn icon_thumbnail(host: ImageHost, path: PathBuf) -> ImageSource {
    source(host, move |_| ImageRequest::Thumbnail(path.clone()))
}

pub(crate) fn project_icon(
    host: ImageHost,
    project: &tcode_core::project::Project,
    logical_size: f32,
) -> ImageSource {
    let id = project.id.clone();
    let override_path = project.icon_path.clone();
    source(host, move |window| ImageRequest::Project {
        id: id.clone(),
        override_path: override_path.clone(),
        pixels: (logical_size * window.scale_factor())
            .round()
            .clamp(1., 128.) as u32,
    })
}

/// Why a project's icons are read again.
pub(crate) enum IconReset {
    /// The host changed the project: a reset can return to a previously read default after its
    /// config changes, and a read in flight may have been answered before the change, so it is
    /// read again now, for the views waiting on it.
    Changed,
    Baseline,
}

pub(crate) fn invalidate_project_icon(
    host: ImageHost,
    project: &tcode_core::project::Project,
    reset: IconReset,
    cx: &mut App,
) {
    if !cx.has_global::<Images>() {
        return;
    }
    let mut in_flight = Vec::new();
    for (source, entry) in &mut images(cx).entries {
        if let Source::Host(
            held,
            ImageRequest::Project {
                id, override_path, ..
            },
        ) = source
            && *held == host
            && *id == project.id
            && *override_path == project.icon_path
        {
            entry.stale = true;
            if entry.read.is_some() && matches!(reset, IconReset::Changed) {
                in_flight.push(source.clone());
            }
        }
    }
    for source in in_flight {
        start_read(&source, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{MarkdownState, MarkdownView};
    use crate::overlay::OverlayExt as _;
    use crate::test_frames::draw;
    use gpui::{
        AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, KeyUpEvent,
        Keystroke, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
        Window, div, img, px,
    };
    use tcode_protocol::{
        ClientPayload, HostMessage, ProtocolError, PullRequestMedia, PullRequestReadResponse,
        decode_client_line, encode_line,
    };

    fn bmp(side: u32) -> Vec<u8> {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        bmp.into_inner()
    }

    struct Host {
        image: ImageHost,
        requests: async_channel::Receiver<String>,
        replies: async_channel::Sender<String>,
        _pump: gpui::Task<()>,
    }

    impl Host {
        fn attach(cx: &mut TestAppContext) -> Self {
            let (to_host, requests) = async_channel::unbounded();
            let (replies, from_host) = async_channel::unbounded();
            let link = HostLink::new(to_host, from_host);
            let image = cx.update(|cx| HostImages::open(link.clone(), cx));
            let pump = cx.background_executor.spawn(async move {
                link.pump().await;
            });
            Self {
                image,
                requests,
                replies,
                _pump: pump,
            }
        }

        fn answer(
            &self,
            answer: impl Fn(&Query) -> Result<QueryResponse, ProtocolError>,
        ) -> Vec<Query> {
            let mut asked = Vec::new();
            while let Ok(line) = self.requests.try_recv() {
                let request = decode_client_line(&line).unwrap();
                let ClientPayload::Query(query) = request.payload else {
                    continue;
                };
                let result = answer(&query);
                self.replies
                    .send_blocking(
                        encode_line(&HostMessage::QueryResult {
                            id: request.id,
                            result,
                        })
                        .unwrap(),
                    )
                    .unwrap();
                asked.push(query);
            }
            asked
        }
    }

    fn media_image(
        bytes: Vec<u8>,
        validator: Option<&str>,
        fresh_for: u64,
    ) -> Result<QueryResponse, ProtocolError> {
        media(
            PullRequestMedia::Image {
                bytes,
                mime: "image/bmp".into(),
                validator: validator.map(Into::into),
                expires_at: 0,
            },
            fresh_for,
        )
    }

    fn media(media: PullRequestMedia, fresh_for: u64) -> Result<QueryResponse, ProtocolError> {
        Ok(QueryResponse::PullRequest {
            response: Box::new(PullRequestReadResponse::Media(media)),
            fresh_for,
        })
    }

    fn pull_request() -> tcode_core::pull_request::PullRequestKey {
        tcode_core::pull_request::PullRequestKey {
            host: "github.com".into(),
            repository: "owner/repo".into(),
            number: 1,
        }
    }

    #[derive(Clone, Copy)]
    enum Kind {
        Preview,
        Media,
    }

    impl Kind {
        fn source(self, host: ImageHost, index: usize) -> ImageSource {
            match self {
                Kind::Preview => {
                    image_preview(host, format!("/host/{index}.bmp").into(), 64., false)
                }
                Kind::Media => pull_request_media(
                    host,
                    "session".into(),
                    pull_request(),
                    "reader".into(),
                    format!("https://github.com/owner/repo/assets/{index}.bmp"),
                ),
            }
        }
    }

    fn index(name: &str) -> usize {
        let name = name.rsplit('/').next().unwrap();
        name.strip_suffix(".bmp").unwrap().parse().unwrap()
    }

    struct Shelf {
        source: Option<ImageSource>,
        drawn: Rc<RefCell<Option<Arc<RenderImage>>>>,
    }

    impl Shelf {
        fn new(source: Option<ImageSource>) -> Self {
            Self {
                source,
                drawn: Rc::default(),
            }
        }
    }

    impl Render for Shelf {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let shelf = div().size(px(64.));
            let Some(source) = self.source.clone() else {
                *self.drawn.borrow_mut() = None;
                return shelf;
            };
            let ImageSource::Custom(load) = &source else {
                unreachable!("Tcode's pictures are read through `store::images`");
            };
            *self.drawn.borrow_mut() = match load(window, cx) {
                Some(Ok(image)) => Some(image),
                _ => None,
            };
            shelf.child(img(source).size_full())
        }
    }

    fn show(shelf: &Entity<Shelf>, source: ImageSource, cx: &mut VisualTestContext) {
        shelf.update(cx, |shelf, cx| {
            shelf.source = Some(source);
            cx.notify();
        });
    }

    #[gpui::test]
    fn expired_pull_request_media_is_read_again_with_its_validator(cx: &mut TestAppContext) {
        let host = Host::attach(cx);
        let shelf = Shelf::new(Some(Kind::Media.source(host.image, 0)));
        let drawn = shelf.drawn.clone();
        let (_, cx) = cx.add_window_view(|_, _| shelf);
        let validators = |asked: Vec<Query>| -> Vec<Option<String>> {
            asked
                .into_iter()
                .map(|query| match query {
                    Query::PullRequest {
                        read: tcode_protocol::PullRequestRead::Media { validator, .. },
                        ..
                    } => validator,
                    other => panic!("unexpected read {other:?}"),
                })
                .collect()
        };
        // Every assertion on what is drawn is made on a frame drawn while a read is in flight:
        // an answer that lands notifies the shelf, and a test window draws a notified view as
        // the update ends (`App::flush_effects` in test mode), so after one lands the picture
        // drawn is already its answer.
        let frame = |cx: &mut VisualTestContext| {
            draw(cx);
            cx.run_until_parked();
        };

        frame(cx);
        let asked = host.answer(|_| media_image(bmp(4), Some("first"), 0));
        assert_eq!(validators(asked), [None]);
        cx.run_until_parked();
        frame(cx);
        assert!(drawn.borrow().is_some(), "the picture is drawn");
        let asked = host.answer(|_| media(PullRequestMedia::NotModified { expires_at: 0 }, 0));
        assert_eq!(validators(asked), [Some("first".to_string())]);
        cx.run_until_parked();
        frame(cx);
        assert!(drawn.borrow().is_some(), "a current copy is drawn on");
        let asked = host.answer(|_| media_image(bmp(4), Some("second"), u64::MAX));
        assert_eq!(validators(asked), [Some("first".to_string())]);
        cx.run_until_parked();
        frame(cx);
        assert!(drawn.borrow().is_some(), "the new picture is drawn");
    }

    #[gpui::test]
    fn open_hosts_read_their_own_pictures_and_outlast_each_other(cx: &mut TestAppContext) {
        let first = Host::attach(cx);
        let second = Host::attach(cx);
        let picture = bmp(4);
        let reply = |query: &Query| match query {
            Query::ReadImagePreview { .. } => Ok(QueryResponse::FileBytes(picture.clone())),
            other => panic!("unexpected read {other:?}"),
        };
        let read = |asked: Vec<Query>| -> Vec<usize> {
            asked
                .iter()
                .map(|query| match query {
                    Query::ReadImagePreview { path, .. } => index(&path.to_string_lossy()),
                    other => panic!("unexpected read {other:?}"),
                })
                .collect()
        };
        let shelf = Shelf::new(Some(Kind::Preview.source(first.image, 0)));
        let drawn = shelf.drawn.clone();
        let (shelf, cx) = cx.add_window_view(|_, _| shelf);

        draw(cx);
        cx.run_until_parked();
        assert_eq!(read(first.answer(reply)), [0]);
        assert_eq!(read(second.answer(reply)), [] as [usize; 0]);
        cx.run_until_parked();
        draw(cx);
        assert!(drawn.borrow().is_some(), "the first host's picture draws");

        show(&shelf, Kind::Preview.source(second.image, 1), cx);
        draw(cx);
        cx.run_until_parked();
        assert_eq!(read(first.answer(reply)), [] as [usize; 0]);
        assert_eq!(read(second.answer(reply)), [1]);
        cx.run_until_parked();
        draw(cx);
        assert!(drawn.borrow().is_some(), "the second host's picture draws");

        cx.update(|_, cx| HostImages::close(first.image, cx));
        show(&shelf, Kind::Preview.source(second.image, 2), cx);
        draw(cx);
        cx.run_until_parked();
        assert_eq!(read(second.answer(reply)), [2], "the open host still reads");
        cx.run_until_parked();
        draw(cx);
        assert!(drawn.borrow().is_some(), "and its picture still draws");

        show(&shelf, Kind::Preview.source(first.image, 3), cx);
        draw(cx);
        cx.run_until_parked();
        assert_eq!(read(first.answer(reply)), [] as [usize; 0]);
        assert!(drawn.borrow().is_none(), "a closed host reads nothing");
    }

    type Drawn = Option<Result<Arc<RenderImage>, ImageCacheError>>;

    struct ProjectIcons {
        host: ImageHost,
        project: tcode_core::project::Project,
        drawn: Rc<RefCell<Vec<Drawn>>>,
    }

    impl Render for ProjectIcons {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut icons = div().flex();
            let mut drawn = Vec::new();
            for size in [16., 32.] {
                let source = project_icon(self.host, &self.project, size);
                let ImageSource::Custom(load) = &source else {
                    unreachable!("project icons are read through `store::images`");
                };
                drawn.push(load(window, cx));
                icons = icons.child(img(source).size(px(size)));
            }
            *self.drawn.borrow_mut() = drawn;
            icons
        }
    }

    #[gpui::test]
    async fn project_icons_are_read_again_after_a_project_event_or_reconnect(
        cx: &mut TestAppContext,
    ) {
        use crate::store::{WorkspaceAttachment, WorkspaceStore};
        use tcode_core::project::Project;
        use tcode_protocol::{EventEnvelope, IndexSnapshot, ServerEvent, Topic};

        cx.update(crate::test_client::init);
        let (to_host, requests) = async_channel::unbounded();
        let (replies, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let store = cx.new(|cx| {
            WorkspaceStore::new_attached(link.clone(), WorkspaceAttachment::Local, None, None, cx)
        });
        crate::store::tests::seed_full_scope(&store, &replies, Vec::new(), cx);
        store.update(cx, |store, cx| store.show_alone("selected".into(), cx));
        let _pump = cx.background_executor.spawn(async move {
            link.pump().await;
        });
        let project = Project::from_root(PathBuf::from("/host/project"));
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.add_window_view({
            let (project, drawn) = (project.clone(), drawn.clone());
            let host = store.read_with(cx, |store, _| store.image_host());
            move |_, _| ProjectIcons {
                host,
                project,
                drawn,
            }
        });
        let scale = cx.update(|window, _| window.scale_factor());
        let pixels = [16., 32.].map(|size: f32| (size * scale).round() as u32);
        // The host answers a color, or an error by its code: "not_found" is its answer,
        // "transport_closed" never reached it.
        for (reconnect, answer) in [
            (None, Err("not_found")),
            (Some(true), Err("transport_closed")),
            (Some(false), Ok([255, 0, 0, 255])),
            (Some(true), Ok([0, 0, 255, 255])),
        ] {
            store.update(cx, |store, cx| {
                let event = if reconnect == Some(false) {
                    ServerEvent::IndexUpsertProject(project.clone())
                } else {
                    if reconnect == Some(true) {
                        for state in [
                            tcode_client::ConnectionState::Reconnecting {
                                attempt: 1,
                                reason: None,
                            },
                            tcode_client::ConnectionState::Syncing { path: None },
                        ] {
                            store.host.set_connection_state(state.clone());
                            store.apply_connection_state(state);
                        }
                        store.receive(
                            EventEnvelope {
                                request_id: store.host.subscription_request_id(&Topic::Scope),
                                topic: Topic::Scope,
                                event: ServerEvent::ScopeSnapshot {
                                    scope: tcode_protocol::Scope::Full,
                                    host_unix_ms: crate::time::now_millis(cx),
                                    view_only: false,
                                },
                            },
                            cx,
                        );
                    }
                    // Seed a baseline before reading the error, then replace it on reconnect.
                    ServerEvent::IndexSnapshot(IndexSnapshot {
                        summary: Default::default(),
                        sessions: vec![],
                        projects: vec![project.clone()],
                    })
                };
                store.receive(
                    EventEnvelope {
                        request_id: None,
                        topic: Topic::Index,
                        event,
                    },
                    cx,
                );
            });
            draw(cx);
            cx.run_until_parked();
            let mut asked: Vec<_> = std::iter::from_fn(|| requests.try_recv().ok())
                .map(|line| decode_client_line(&line).unwrap())
                .filter_map(|request| match request.payload {
                    ClientPayload::Query(Query::ReadProjectIcon { project_id, pixels }) => {
                        Some((request.id, project_id, pixels))
                    }
                    _ => None,
                })
                .collect();
            asked.sort_by_key(|(_, _, pixels)| *pixels);
            assert_eq!(
                asked
                    .iter()
                    .map(|(_, id, pixels)| (id.clone(), *pixels))
                    .collect::<Vec<_>>(),
                pixels.map(|pixels| (project.id.clone(), pixels)),
                "a project event has every drawn icon read again, whatever it last answered"
            );
            for (id, _, pixels) in asked {
                let result = match answer {
                    Ok(color) => {
                        let mut png = std::io::Cursor::new(Vec::new());
                        image::RgbaImage::from_pixel(pixels, pixels, image::Rgba(color))
                            .write_to(&mut png, image::ImageFormat::Png)
                            .unwrap();
                        Ok(QueryResponse::FileBytes(png.into_inner()))
                    }
                    Err(code) => Err(ProtocolError {
                        code: code.into(),
                        message: "no icon".into(),
                    }),
                };
                replies
                    .send_blocking(encode_line(&HostMessage::QueryResult { id, result }).unwrap())
                    .unwrap();
            }
            cx.run_until_parked();
            draw(cx);
            for shown in drawn.borrow().iter() {
                match (answer, shown) {
                    (Ok(_), Some(Ok(_))) | (Err(_), Some(Err(_))) => {}
                    _ => panic!("the icon draws the host's answer"),
                }
            }
        }
    }

    struct ImageMessage {
        host: ImageHost,
        markdown: Entity<MarkdownState>,
        cwd: PathBuf,
    }

    impl Render for ImageMessage {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().id("image-message").tab_index(0).w(px(320.)).child(
                MarkdownView::new(&self.markdown)
                    .image_host(self.host)
                    .base_dir(self.cwd.clone()),
            )
        }
    }

    #[gpui::test]
    fn markdown_images_draw_host_previews_and_open_host_originals(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let (to_host, requests) = async_channel::unbounded();
        let (replies, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let host = cx.update(|cx| HostImages::open(link.clone(), cx));
        let _pump = cx.background_executor.spawn(async move {
            link.pump().await;
        });
        // These paths exist only on the scripted host, never on the viewing client.
        let cwd = std::env::current_dir().unwrap().join("host-only-images");
        let mut message = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| ImageMessage {
                host,
                markdown: cx.new(|cx| MarkdownState::new("", cx)),
                cwd: cwd.clone(),
            });
            message = Some(view.clone());
            gpui_base::Root::new(view, window, cx)
        });
        let view = message.unwrap();
        for inline in [false, true] {
            let suffix = if inline { "inline" } else { "block" };
            let absolute = cwd.join(format!("absolute-{suffix}.png"));
            let relative = format!("relative-{suffix}.png");
            let file_url_path = cwd.join(format!("file image-{suffix}.png"));
            let cases = [
                (absolute.display().to_string(), absolute),
                (relative.clone(), cwd.join(relative)),
                (
                    url::Url::from_file_path(&file_url_path).unwrap().into(),
                    file_url_path.clone(),
                ),
            ];
            for (case, (uri, expected_path)) in cases.into_iter().enumerate() {
                let has_preview = case != 1;
                let mut markdown = format!("![sample](<{uri}>)");
                if inline {
                    markdown = format!("Before {markdown} after");
                }
                view.update(cx, |view, cx| {
                    view.markdown
                        .update(cx, |state, cx| state.set_text(&markdown, cx));
                });
                cx.update(|window, cx| {
                    let _ = window.draw(cx);
                });
                cx.run_until_parked();
                let request = decode_client_line(
                    &requests
                        .try_recv()
                        .expect("Markdown image must query its host"),
                )
                .unwrap();
                assert_eq!(
                    request.payload,
                    ClientPayload::Query(Query::ReadImagePreview {
                        path: expected_path,
                        pixels: MAX_PREVIEW_PIXELS,
                        cover: false,
                    }),
                    "{markdown}",
                );
                let result = if has_preview {
                    Ok(QueryResponse::FileBytes(bmp(4)))
                } else {
                    Err(tcode_protocol::ProtocolError {
                        code: "preview_unavailable".into(),
                        message: "no preview".into(),
                    })
                };
                replies
                    .send_blocking(
                        encode_line(&HostMessage::QueryResult {
                            id: request.id,
                            result,
                        })
                        .unwrap(),
                    )
                    .unwrap();
                cx.run_until_parked();
                cx.update(|window, cx| {
                    let _ = window.draw(cx);
                });
                cx.run_until_parked();
                assert!(
                    requests.is_empty(),
                    "drawing an image without a preview must not read its original"
                );
            }

            cx.update(|window, cx| {
                window.blur(cx);
                window.focus_next(cx);
            });
            cx.simulate_keystrokes("tab");
            let image_focus = cx.update(|window, cx| {
                _ = window.draw(cx);
                window
                    .focused(cx)
                    .expect("the displayed image is a tab stop")
            });
            cx.simulate_keystrokes("shift-tab");
            cx.update(|window, _| assert!(!image_focus.is_focused(window)));
            cx.simulate_keystrokes("tab");
            cx.update(|window, _| assert!(image_focus.is_focused(window)));
            for key in ["enter", "space"] {
                cx.simulate_keystrokes(key);
                cx.simulate_event(KeyUpEvent {
                    keystroke: Keystroke::parse(key).unwrap(),
                });
                cx.run_until_parked();
                cx.update(|window, _| {
                    assert!(
                        !image_focus.is_focused(window),
                        "{key} must move focus into the image lightbox"
                    );
                });
                {
                    let request = decode_client_line(
                        &requests
                            .try_recv()
                            .expect("the lightbox must read the original"),
                    )
                    .unwrap();
                    assert_eq!(
                        request.payload,
                        ClientPayload::Query(Query::ReadFileBytes {
                            path: file_url_path.clone(),
                            max_bytes: None
                        })
                    );
                    replies
                        .send_blocking(
                            encode_line(&HostMessage::QueryResult {
                                id: request.id,
                                result: Ok(QueryResponse::FileBytes(bmp(4))),
                            })
                            .unwrap(),
                        )
                        .unwrap();
                    cx.run_until_parked();
                }
                cx.update(|window, cx| {
                    window.close_dialog(cx);
                    _ = window.draw(cx);
                });
            }
        }

        view.update(cx, |view, cx| {
            view.markdown.update(cx, |state, cx| {
                state.set_text("[Screenshot](preview.png)", cx);
            });
        });
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx.run_until_parked();
        assert!(
            requests.is_empty(),
            "a badge loads its image only when opened"
        );
        cx.simulate_click(gpui::point(px(40.), px(14.)), gpui::Modifiers::default());
        cx.run_until_parked();
        let mut preview_requested = false;
        loop {
            let request = decode_client_line(
                &requests
                    .try_recv()
                    .expect("opening the badge reads the original"),
            )
            .unwrap();
            if let ClientPayload::Query(Query::ReadImagePreview {
                path,
                pixels,
                cover,
            }) = request.payload
            {
                assert!(
                    !preview_requested,
                    "the lightbox requests its fallback preview once"
                );
                preview_requested = true;
                assert_eq!(path, cwd.join("preview.png"));
                assert_eq!(pixels, MAX_PREVIEW_PIXELS);
                assert!(!cover);
                replies
                    .send_blocking(
                        encode_line(&HostMessage::QueryResult {
                            id: request.id,
                            result: Ok(QueryResponse::FileBytes(bmp(4))),
                        })
                        .unwrap(),
                    )
                    .unwrap();
                cx.run_until_parked();
                continue;
            }
            assert_eq!(
                request.payload,
                ClientPayload::Query(Query::ReadFileBytes {
                    path: cwd.join("preview.png"),
                    max_bytes: None
                })
            );
            break;
        }
        assert!(
            cx.opened_url().is_none(),
            "host image badges must open in the app"
        );
    }
}
