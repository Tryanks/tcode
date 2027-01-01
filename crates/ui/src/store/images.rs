use crate::motion::Instant;
use crate::session::{AsyncUi, ModelId, Task};
use crate::ui_prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    path::PathBuf,
    pin::Pin,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};
use tcode_client::HostLink;
use tcode_protocol::{Query, QueryResponse};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageHost(u64);

impl ImageHost {
    pub(crate) const NONE: Self = Self(0);
}

#[derive(Default)]
pub(crate) struct HostImages {
    links: HashMap<ImageHost, HostLink>,
}

impl HostImages {
    pub(crate) fn open(link: HostLink, cx: &mut ClientUi) -> ImageHost {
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

    pub(crate) fn close(host: ImageHost, cx: &mut ClientUi) {
        if cx.has_global::<Self>() {
            cx.update_global::<Self, _>(|images, _| {
                images.links.remove(&host);
            });
        }
    }

    pub(crate) fn link(host: ImageHost, cx: &ClientUi) -> Option<HostLink> {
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
    Url(std::sync::Arc<str>),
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
    Image(Arc<crate::scene::Frames>),
    External(String),
    Elsewhere,
    TooLarge,
    Unavailable(SmolStr),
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
    waiting: HashSet<ModelId>,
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
            || matches!(&self.answer, Some(Answer::Image(decoded)) if Arc::strong_count(decoded) > 1)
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
        image: Arc<crate::scene::Frames>,
        expiry: Option<Expiry>,
    },
    NotModified(Instant),
    External(String),
    Elsewhere,
    TooLarge,
    Unavailable(SmolStr),
    Unreached(Instant),
}

type Reading = Pin<Box<dyn Future<Output = Read>>>;

fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(100 * 365 * 24 * 3600)
}

const UNREACHED: [&str; 2] = ["transport_closed", "disconnected"];

const RETRY_UNREACHED: Duration = Duration::from_secs(5);

pub(crate) const MAX_PREVIEW_PIXELS: u32 = 1024;

#[cfg(not(any(target_os = "ios", target_os = "android", target_family = "wasm")))]
pub(crate) const BUDGET: usize = 256 << 20;
#[cfg(any(target_os = "ios", target_os = "android", target_family = "wasm"))]
pub(crate) const BUDGET: usize = 96 << 20;

struct AfterFrame {
    app: AsyncUi,
    alive: Weak<()>,
    scheduled: Cell<bool>,
    clock: Cell<u64>,
    queue: Weak<smol::LocalExecutor<'static>>,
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
        let Some(queue) = self.queue.upgrade() else {
            return;
        };
        queue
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

fn images(cx: &mut ClientUi) -> &mut Images {
    if !cx.has_global::<Images>() {
        let alive = Rc::new(());
        let after_frame = Rc::new(AfterFrame {
            app: cx.page(),
            alive: Rc::downgrade(&alive),
            scheduled: Cell::new(false),
            clock: Cell::new(0),
            queue: Rc::downgrade(&cx.local),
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

fn answer(source: &Source, window: &mut Surface, cx: &mut ClientUi) -> Option<Answer> {
    let view = window.current_view();
    let now = cx.clock().now();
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
    let key = ViewKey::Indexed("image-claim".into(), crate::hash_key(source));
    let slot = window.remember::<Rc<RefCell<Option<Claim>>>>(key);
    if slot
        .borrow()
        .as_ref()
        .is_none_or(|claim| !Rc::ptr_eq(&claim.0, &hold))
    {
        slot.replace(Some(Claim(hold)));
    }
    if read {
        start_read(source, cx);
    }
    answer
}

fn start_read(source: &Source, cx: &mut ClientUi) {
    let validator = images(cx)
        .entries
        .get(source)
        .and_then(|entry| entry.expiry.as_ref())
        .and_then(|expiry| expiry.validator.clone());
    let reading = reading(source, validator, cx);
    let landing = source.clone();
    let task = cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| landed(&landing, read, cx));
    });
    if let Some(entry) = images(cx).entries.get_mut(source) {
        entry.read = Some(task);
    }
}

fn reading(source: &Source, validator: Option<String>, cx: &mut ClientUi) -> Reading {
    match source.clone() {
        Source::Host(host, request) => {
            let host = HostImages::link(host, cx);
            let executor = cx.clock().clone();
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
                    Ok(QueryResponse::FileBytes(bytes)) => decode(bytes, None).await,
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
            let executor = cx.clock().clone();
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
                        if !mime.starts_with("image/") {
                            return Read::Unavailable(
                                format!("unsupported image type {mime}").into(),
                            );
                        }
                        decode(
                            bytes,
                            Some(Expiry {
                                at: fresh_until,
                                validator,
                            }),
                        )
                        .await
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
            let load = fetch(cx, &uri);
            Box::pin(async move {
                match load.await {
                    Ok(bytes) => decode(bytes, None).await,
                    Err(error) => Read::Unavailable(error.into()),
                }
            })
        }
    }
}

async fn decode(bytes: Vec<u8>, expiry: Option<Expiry>) -> Read {
    match smol::unblock(move || crate::scene::Frames::decode(&bytes)).await {
        Ok(image) => Read::Image {
            image: Arc::new(image),
            expiry,
        },
        Err(error) => Read::Unavailable(error.into()),
    }
}

fn landed(source: &Source, read: Read, cx: &mut ClientUi) {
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
            Answer::Image(image)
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
    entry.answer = Some(answer);
    let waiting = std::mem::take(&mut entry.waiting);
    for view in waiting {
        cx.invalidate(view);
    }
    after_frame.schedule();
}

fn drawn(answer: Answer) -> Result<Arc<crate::scene::Frames>, SmolStr> {
    match answer {
        Answer::Image(image) => Ok(image),
        Answer::Unavailable(reason) => Err(reason),
        Answer::Unreached(_) => Err("the host image read did not reach the host".into()),
        Answer::External(_) | Answer::Elsewhere | Answer::TooLarge => {
            Err("pull request media is not drawn as an image".into())
        }
    }
}

fn draw(
    source: Source,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Result<Arc<crate::scene::Frames>, SmolStr>> {
    let answer = answer(&source, window, cx)?;
    Some(drawn(answer))
}

fn sweep(cx: &mut ClientUi) {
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
            Some(Answer::Image(image)) => image.bytes(),
            _ => 0,
        };
        total += cost;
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
    after_frame.scheduled.set(false);
}

fn source(
    host: ImageHost,
    request: impl Fn(&Surface) -> ImageRequest + 'static,
) -> crate::scene::PictureSource {
    crate::scene::PictureSource::new(move |window: &mut Surface, cx: &mut ClientUi| {
        draw(Source::Host(host, request(window)), window, cx)
    })
}

pub(crate) fn image_preview(
    host: ImageHost,
    path: PathBuf,
    logical_pixels: f32,
    cover: bool,
) -> crate::scene::PictureSource {
    source(host, move |window| ImageRequest::Preview {
        path: path.clone(),
        pixels: preview_pixels(logical_pixels, window),
        cover,
    })
}

fn preview_pixels(logical: f32, window: &Surface) -> u32 {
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
) -> crate::scene::PictureSource {
    source(host, move |window| ImageRequest::ItemPreview {
        session_id: session_id.clone(),
        item_id: item_id.clone(),
        image_index,
        width: preview_pixels(width, window),
        height: preview_pixels(height, window),
    })
}

pub(crate) type Encoded = Pin<Box<dyn Future<Output = Result<Vec<u8>, String>>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteImage(Remote);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Remote {
    Url(std::sync::Arc<str>),
    Media(ImageHost, MediaRequest),
}

impl From<RemoteImage> for crate::scene::PictureSource {
    fn from(image: RemoteImage) -> Self {
        crate::scene::PictureSource::new(
            move |window: &mut Surface, cx: &mut ClientUi| match &image.0 {
                Remote::Url(uri) => draw(Source::Url(uri.clone()), window, cx),
                Remote::Media(host, request) => {
                    match media_answer(*host, request.clone(), window, cx)? {
                        Answer::Elsewhere => {
                            draw(Source::Url(request.url.clone().into()), window, cx)
                        }
                        answer => Some(drawn(answer)),
                    }
                }
            },
        )
    }
}

impl RemoteImage {
    pub(crate) fn encoded(self, cx: &ClientUi) -> Encoded {
        let download = cx.try_global::<Download>().cloned().unwrap_or_default();
        match self.0 {
            Remote::Url(uri) => download.read(&uri),
            Remote::Media(host, request) => {
                let host = HostImages::link(host, cx);
                Box::pin(async move {
                    let host = host.ok_or("the machine is no longer connected")?;
                    let query = Query::PullRequest {
                        session_id: request.session_id,
                        key: request.key,
                        read: tcode_protocol::PullRequestRead::Media {
                            url: request.url.clone(),
                            validator: None,
                        },
                    };
                    use tcode_protocol::{PullRequestMedia, PullRequestReadResponse};
                    match host.query(query).await.map_err(|error| error.message)? {
                        QueryResponse::PullRequest { response, .. } => match *response {
                            PullRequestReadResponse::Media(PullRequestMedia::Image {
                                bytes,
                                ..
                            }) => Ok(bytes),
                            PullRequestReadResponse::Media(PullRequestMedia::Unsupported) => {
                                download.read(&request.url).await
                            }
                            response => Err(format!("unexpected {response:?}")),
                        },
                        response => Err(format!("unexpected {response:?}")),
                    }
                })
            }
        }
    }
}

pub(crate) fn remote_image(uri: std::sync::Arc<str>) -> RemoteImage {
    RemoteImage(Remote::Url(uri))
}

#[derive(Clone)]
pub(crate) struct Download(pub Rc<dyn Fn(String) -> Encoded>);

impl Download {
    fn read(&self, url: &str) -> Encoded {
        (self.0)(url.to_owned())
    }
}

impl Default for Download {
    fn default() -> Self {
        Self(Rc::new(|url| {
            Box::pin(smol::unblock(move || {
                let parsed = url::Url::parse(&url).map_err(|error| error.to_string())?;
                if !matches!(parsed.scheme(), "http" | "https") {
                    return Err("unsupported asset URL".into());
                }
                let mut response = ureq::get(parsed.as_str())
                    .config()
                    .timeout_global(Some(Duration::from_secs(60)))
                    .build()
                    .call()
                    .map_err(|error| error.to_string())?;
                response
                    .body_mut()
                    .with_config()
                    .limit(128 << 20)
                    .read_to_vec()
                    .map_err(|error| error.to_string())
            }))
        }))
    }
}

pub(crate) fn fetch(cx: &ClientUi, url: &str) -> Encoded {
    cx.try_global::<Download>()
        .cloned()
        .unwrap_or_default()
        .read(url)
}

pub(crate) enum MediaState {
    Loading,
    Ready,
    External(String),
    TooLarge,
    Unavailable(Option<SmolStr>),
}

fn media_answer(
    host: ImageHost,
    request: MediaRequest,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Answer> {
    read_as(host, &request, cx);
    answer(&Source::Media(host, request), window, cx)
}

fn read_as(host: ImageHost, request: &MediaRequest, cx: &mut ClientUi) {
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
    window: &mut Surface,
    cx: &mut ClientUi,
) -> MediaState {
    let request = MediaRequest {
        session_id: session_id.to_owned(),
        key: key.clone(),
        account: account.to_owned(),
        url: url.to_owned(),
    };
    match media_answer(host, request, window, cx) {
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
) -> RemoteImage {
    RemoteImage(Remote::Media(
        host,
        MediaRequest {
            session_id,
            key,
            account,
            url,
        },
    ))
}

pub(crate) fn retry_failed_pull_request_media(
    key: &tcode_core::pull_request::PullRequestKey,
    cx: &mut ClientUi,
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

pub(crate) fn icon_thumbnail(host: ImageHost, path: PathBuf) -> crate::scene::PictureSource {
    source(host, move |_| ImageRequest::Thumbnail(path.clone()))
}

pub(crate) fn project_icon(
    host: ImageHost,
    project: &tcode_core::project::Project,
    logical_size: f32,
) -> crate::scene::PictureSource {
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

pub(crate) enum IconReset {
    Changed,
    Baseline,
}

pub(crate) fn invalidate_project_icon(
    host: ImageHost,
    project: &tcode_core::project::Project,
    reset: IconReset,
    cx: &mut ClientUi,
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
    use crate::overlay::OverlayExt;
    use crate::scene::{
        Component, Container as _, Decorate as _, Interactive as _, IntoWidget, block,
    };
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_client::ScriptedHost;
    use crate::test_frames::draw;
    use crate::test_frames::{Driver, TestPage};

    use tcode_protocol::{ProtocolError, PullRequestMedia, PullRequestReadResponse};

    fn bmp(side: u32) -> Vec<u8> {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        bmp.into_inner()
    }

    fn open_image_host(cx: &mut TestPage) -> (ScriptedHost, ImageHost) {
        let host = ScriptedHost::manual_unseeded(crate::store::WorkspaceAttachment::Local, cx);
        let image = cx.update(|cx| HostImages::open(host.link.clone(), cx));
        (host, image)
    }

    fn answer_queries(
        host: &ScriptedHost,
        answer: impl Fn(&Query) -> Result<QueryResponse, ProtocolError>,
    ) -> Vec<Query> {
        host.queries()
            .into_iter()
            .map(|(id, query)| {
                host.reply_query(id, answer(&query));
                query
            })
            .collect()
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
        fn source(self, host: ImageHost, index: usize) -> crate::scene::PictureSource {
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
                )
                .into(),
            }
        }
    }

    fn index(name: &str) -> usize {
        let name = name.rsplit('/').next().unwrap();
        name.strip_suffix(".bmp").unwrap().parse().unwrap()
    }

    struct Shelf {
        source: Option<crate::scene::PictureSource>,
        drawn: Rc<RefCell<Option<Arc<crate::scene::Frames>>>>,
    }

    impl Shelf {
        fn new(source: Option<crate::scene::PictureSource>) -> Self {
            Self {
                source,
                drawn: Rc::default(),
            }
        }
    }

    impl Component for Shelf {
        fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let shelf = block().size(64.);
            let Some(source) = self.source.clone() else {
                *self.drawn.borrow_mut() = None;
                return shelf;
            };
            *self.drawn.borrow_mut() = match source.resolve(window, cx) {
                Some(Ok(image)) => Some(image),
                _ => None,
            };
            shelf.child(crate::scene::picture(source).fill())
        }
    }

    fn show(shelf: &Model<Shelf>, source: crate::scene::PictureSource, cx: &mut Driver) {
        shelf.update(cx, |shelf, cx| {
            shelf.source = Some(source);
            cx.changed();
        });
    }

    #[test]
    fn expired_pull_request_media_is_read_again_with_its_validator() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (host, image) = open_image_host(cx);
        let shelf = Shelf::new(Some(Kind::Media.source(image, 0)));
        let drawn = shelf.drawn.clone();
        let (_, cx) = cx.mount(|_, _| shelf);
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
        let frame = |cx: &mut Driver| {
            draw(cx);
            cx.flush();
        };

        frame(cx);
        let asked = answer_queries(&host, |_| media_image(bmp(4), Some("first"), 0));
        host.poll();
        assert_eq!(validators(asked), [None]);
        cx.flush();
        frame(cx);
        assert!(drawn.borrow().is_some(), "the picture is drawn");
        let asked = answer_queries(&host, |_| {
            media(PullRequestMedia::NotModified { expires_at: 0 }, 0)
        });
        host.poll();
        assert_eq!(validators(asked), [Some("first".to_string())]);
        cx.flush();
        frame(cx);
        assert!(drawn.borrow().is_some(), "a current copy is drawn on");
        let asked = answer_queries(&host, |_| media_image(bmp(4), Some("second"), u64::MAX));
        host.poll();
        assert_eq!(validators(asked), [Some("first".to_string())]);
        cx.flush();
        frame(cx);
        assert!(drawn.borrow().is_some(), "the new picture is drawn");
    }

    #[test]
    fn open_hosts_read_their_own_pictures_and_outlast_each_other() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (first, first_img) = open_image_host(cx);
        let (second, second_img) = open_image_host(cx);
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
        let shelf = Shelf::new(Some(Kind::Preview.source(first_img, 0)));
        let drawn = shelf.drawn.clone();
        let (shelf, cx) = cx.mount(|_, _| shelf);

        draw(cx);
        cx.flush();
        assert_eq!(read(answer_queries(&first, reply)), [0]);
        first.poll();
        assert_eq!(read(answer_queries(&second, reply)), [] as [usize; 0]);
        cx.flush();
        draw(cx);
        assert!(drawn.borrow().is_some(), "the first host's picture draws");

        show(&shelf, Kind::Preview.source(second_img, 1), cx);
        draw(cx);
        cx.flush();
        assert_eq!(read(answer_queries(&first, reply)), [] as [usize; 0]);
        assert_eq!(read(answer_queries(&second, reply)), [1]);
        second.poll();
        cx.flush();
        draw(cx);
        assert!(drawn.borrow().is_some(), "the second host's picture draws");

        cx.update(|_, cx| HostImages::close(first_img, cx));
        show(&shelf, Kind::Preview.source(second_img, 2), cx);
        draw(cx);
        cx.flush();
        assert_eq!(
            read(answer_queries(&second, reply)),
            [2],
            "the open host still reads"
        );
        second.poll();
        cx.flush();
        draw(cx);
        assert!(drawn.borrow().is_some(), "and its picture still draws");

        show(&shelf, Kind::Preview.source(first_img, 3), cx);
        draw(cx);
        cx.flush();
        assert_eq!(read(answer_queries(&first, reply)), [] as [usize; 0]);
        assert!(drawn.borrow().is_none(), "a closed host reads nothing");
    }

    type Drawn = Option<Result<Arc<crate::scene::Frames>, SmolStr>>;

    struct ProjectIcons {
        host: ImageHost,
        project: tcode_core::project::Project,
        drawn: Rc<RefCell<Vec<Drawn>>>,
    }

    impl Component for ProjectIcons {
        fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let mut icons = block().horizontal();
            let mut drawn = Vec::new();
            for size in [16., 32.] {
                let source = project_icon(self.host, &self.project, size);
                drawn.push(source.resolve(window, cx));
                icons = icons.child(crate::scene::picture(source).size(size));
            }
            *self.drawn.borrow_mut() = drawn;
            icons
        }
    }

    #[gpui::test]
    async fn project_icons_are_read_again_after_a_project_event_or_reconnect(cx: &mut TestPage) {
        use tcode_core::project::Project;
        use tcode_protocol::{EventEnvelope, ServerEvent, Topic};

        let host = ScriptedHost::local(cx);
        host.store
            .update(cx, |store, cx| store.show_alone("selected".into(), cx));
        let project = Project::from_root(PathBuf::from("/host/project"));
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.mount({
            let (project, drawn) = (project.clone(), drawn.clone());
            let image_host = host.store.read_with(cx, |store, _| store.image_host());
            move |_, _| ProjectIcons {
                host: image_host,
                project,
                drawn,
            }
        });
        let scale = cx.update(|window, _| window.scale_factor());
        let pixels = [16., 32.].map(|size: f32| (size * scale).round() as u32);
        for (reconnect, answer) in [
            (None, Err("not_found")),
            (Some(true), Err("transport_closed")),
            (Some(false), Ok([255, 0, 0, 255])),
            (Some(true), Ok([0, 0, 255, 255])),
        ] {
            host.store.update(cx, |store, cx| {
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
                                    home: None,
                                },
                            },
                            cx,
                        );
                    }
                    tcode_protocol::test_support::index_snapshot(vec![project.clone()], vec![])
                };
                store.receive(
                    tcode_protocol::test_support::envelope(Topic::Index, event),
                    cx,
                );
            });
            draw(cx);
            cx.flush();
            let mut asked: Vec<_> = host
                .queries()
                .into_iter()
                .filter_map(|(id, q)| match q {
                    Query::ReadProjectIcon { project_id, pixels } => Some((id, project_id, pixels)),
                    _ => None,
                })
                .collect();
            asked.sort_by_key(|(_, _, pixels)| *pixels);
            assert_eq!(
                asked
                    .iter()
                    .map(|(_, id, p)| (id.clone(), *p))
                    .collect::<Vec<_>>(),
                pixels.map(|pixels| (project.id.clone(), pixels)),
                "a project event has every drawn icon read again, whatever it last answered"
            );
            for (id, _, pixels) in asked {
                host.reply_query(
                    id,
                    match answer {
                        Ok(color) => {
                            let mut png = std::io::Cursor::new(Vec::new());
                            image::RgbaImage::from_pixel(pixels, pixels, image::Rgba(color))
                                .write_to(&mut png, image::ImageFormat::Png)
                                .unwrap();
                            Ok(QueryResponse::FileBytes(png.into_inner()))
                        }
                        Err(code) => Err(ProtocolError::new(code, "no icon")),
                    },
                );
            }
            cx.flush();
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
        markdown: Model<MarkdownState>,
        cwd: PathBuf,
    }

    impl Component for ImageMessage {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block().id("image-message").tab_index(0).width(320.).child(
                MarkdownView::new(&self.markdown)
                    .image_host(self.host)
                    .base_dir(self.cwd.clone()),
            )
        }
    }

    #[test]
    fn markdown_images_draw_host_previews_and_open_host_originals() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::markdown::init);
        let (host, image_host) = open_image_host(cx);
        let cwd = std::env::current_dir().unwrap().join("host-only-images");
        let mut message = None;
        let (_, cx) = cx.mount(|window, cx| {
            let view = cx.model(|cx| ImageMessage {
                host: image_host,
                markdown: cx.model(|cx| MarkdownState::new("", cx)),
                cwd: cwd.clone(),
            });
            message = Some(view.clone());
            crate::overlay::Root::new(view, window, cx)
        });
        let view = message.unwrap();
        for inline in [false, true] {
            let suffix = if inline { "inline" } else { "block" };
            let absolute = cwd.join(format!("absolute-{suffix}.png"));
            let fraction = format!("relative-{suffix}.png");
            let file_url_path = cwd.join(format!("file image-{suffix}.png"));
            let cases = [
                (absolute.display().to_string(), absolute),
                (fraction.clone(), cwd.join(fraction)),
                (
                    url::Url::from_file_path(&file_url_path).unwrap().into(),
                    file_url_path.clone(),
                ),
            ];
            for (case, (uri, expected_path)) in cases.into_iter().enumerate() {
                let markdown = if inline {
                    format!("Before ![sample](<{uri}>) after")
                } else {
                    format!("![sample](<{uri}>)")
                };
                view.update(cx, |v, cx| {
                    v.markdown.update(cx, |s, cx| s.set_text(&markdown, cx))
                });
                draw(cx);
                let asked = host.queries();
                assert_eq!(asked.len(), 1, "Markdown image must query its host");
                assert_eq!(
                    asked[0].1,
                    Query::ReadImagePreview {
                        path: expected_path,
                        pixels: MAX_PREVIEW_PIXELS,
                        cover: false
                    },
                    "{markdown}",
                );
                host.reply_query(
                    asked[0].0,
                    if case != 1 {
                        Ok(QueryResponse::FileBytes(bmp(4)))
                    } else {
                        Err(ProtocolError::new("preview_unavailable", "no preview"))
                    },
                );
                host.poll();
                draw(cx);
                assert!(
                    host.queries().is_empty(),
                    "drawing an image without a preview must not read its original"
                );
            }

            cx.update(|window, cx| {
                window.blur(cx);
                window.focus_next(cx);
            });
            cx.keys("tab");
            let image_focus = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.focused(cx).expect("tab stop")
            });
            let key = "enter";
            cx.keys(key);
            cx.event(fuju::KeyInput {
                keystroke: fuju::KeyInput::parse(key).unwrap(),
            });
            cx.flush();
            cx.update(|window, _| assert!(!image_focus.is_focused(window), "{key} opens lightbox"));
            let asked = answer_queries(&host, |q| {
                assert_eq!(
                    *q,
                    Query::ReadFileBytes {
                        path: file_url_path.clone(),
                        max_bytes: None
                    }
                );
                Ok(QueryResponse::FileBytes(bmp(4)))
            });
            assert_eq!(asked.len(), 1);
            host.poll();
            cx.flush();
            cx.update(|window, cx| {
                window.close_dialog(cx);
                window.draw(cx).clear(cx);
            });
        }

        view.update(cx, |v, cx| {
            v.markdown
                .update(cx, |s, cx| s.set_text("[Screenshot](preview.png)", cx))
        });
        draw(cx);
        assert!(
            host.queries().is_empty(),
            "a badge loads its image only when opened"
        );
        cx.click_at(fuju::Point::new(40., 14.), fuju::Modifiers::default());
        cx.flush();
        let asked = answer_queries(&host, |q| match q {
            Query::ReadImagePreview {
                path,
                pixels,
                cover,
            } => {
                assert_eq!(
                    (path, *pixels, *cover),
                    (&cwd.join("preview.png"), MAX_PREVIEW_PIXELS, false)
                );
                Ok(QueryResponse::FileBytes(bmp(4)))
            }
            other => {
                assert_eq!(
                    *other,
                    Query::ReadFileBytes {
                        path: cwd.join("preview.png"),
                        max_bytes: None
                    }
                );
                Err(ProtocolError::new("eof", "done"))
            }
        });
        assert!(!asked.is_empty());
        assert!(
            cx.opened_url().is_none(),
            "host image badges must open in the app"
        );
    }
}
