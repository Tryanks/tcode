use crate::session::ClientUi;
use futures::channel::{mpsc, oneshot};
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
};
use std::{rc::Rc, sync::Mutex};

static NEXT: AtomicU64 = AtomicU64::new(1);
static VIEWS: LazyLock<Mutex<HashMap<u64, mpsc::UnboundedSender<Event>>>> =
    LazyLock::new(Default::default);
static REQUESTS: LazyLock<Mutex<HashMap<u64, Pending>>> = LazyLock::new(Default::default);
struct Pending {
    view: u64,
    sender: oneshot::Sender<Result<Reply, String>>,
}

#[derive(Debug)]
pub struct Event {
    pub kind: i32,
    pub url: String,
    pub title: String,
    pub code: i32,
    pub message: String,
}

pub enum Reply {
    Json(String),
    Png(Vec<u8>),
}

pub struct Command {
    pub id: u64,
    pub request: u64,
    pub operation: String,
    pub value: String,
    pub bounds: [i32; 4],
}

#[derive(Clone)]
struct Dispatch(Rc<dyn Fn(Command)>);

pub fn install(cx: &mut ClientUi, send: impl Fn(Command) + 'static) {
    cx.set_global(Dispatch(Rc::new(send)));
}

pub(crate) struct Browser {
    dispatch: Dispatch,
    id: u64,
}
impl Browser {
    pub(crate) fn new(
        initial_url: &str,
        cx: &ClientUi,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Event>), String> {
        let Some(dispatch) = cx.try_global::<Dispatch>().cloned() else {
            return Err("Android activity is unavailable".into());
        };
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded();
        VIEWS.lock().unwrap().insert(id, sender);
        let browser = Self { id, dispatch };
        browser.command("create", initial_url, [0; 4]);
        Ok((browser, receiver))
    }
    fn send(&self, request: u64, operation: &str, value: &str, bounds: [i32; 4]) {
        (self.dispatch.0)(Command {
            id: self.id,
            request,
            operation: operation.into(),
            value: value.into(),
            bounds,
        });
    }
    pub(crate) fn command(&self, operation: &str, value: &str, bounds: [i32; 4]) {
        self.send(0, operation, value, bounds);
    }
    pub(crate) fn request(
        &self,
        operation: &str,
        value: &str,
    ) -> impl Future<Output = Result<Reply, String>> + use<> {
        let request = NEXT.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        REQUESTS.lock().unwrap().insert(
            request,
            Pending {
                view: self.id,
                sender,
            },
        );
        self.send(request, operation, value, [0; 4]);
        let guard = RequestGuard(request);
        async move {
            let _guard = guard;
            receiver
                .await
                .map_err(|_| "preview request cancelled".to_string())?
        }
    }
}
struct RequestGuard(u64);
impl Drop for RequestGuard {
    fn drop(&mut self) {
        REQUESTS.lock().unwrap().remove(&self.0);
    }
}
impl Drop for Browser {
    fn drop(&mut self) {
        VIEWS.lock().unwrap().remove(&self.id);
        REQUESTS
            .lock()
            .unwrap()
            .retain(|_, request| request.view != self.id);
        self.command("destroy", "", [0; 4]);
    }
}

pub fn failed(view: u64, request: u64, message: String) {
    if request != 0 {
        complete(request, Err(message));
    } else {
        deliver(
            view,
            Event {
                kind: 6,
                url: String::new(),
                title: String::new(),
                code: 0,
                message,
            },
        );
    }
}
pub fn complete(request: u64, result: Result<Reply, String>) {
    if let Some(pending) = REQUESTS.lock().unwrap().remove(&request) {
        let _ = pending.sender.send(result);
    }
}
pub fn deliver(id: u64, event: Event) {
    if let Some(sender) = VIEWS.lock().unwrap().get(&id) {
        let _ = sender.unbounded_send(event);
    }
}
