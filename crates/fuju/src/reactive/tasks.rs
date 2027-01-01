use super::{Cx, InboxId, Runtime, ScopeId, TaskId};
use slotmap::SlotMap;
use std::{
    any::Any,
    collections::{BTreeSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Wake, Waker},
};

type Message = Box<dyn Any + Send>;
type Callback = Box<dyn FnMut(&mut Cx<'_>, Message)>;
type Notify = Arc<dyn Fn() + Send + Sync>;

enum Work {
    Delivery(InboxId, Message),
    Release(InboxId),
    Poll(TaskId),
    Painted(u64),
}

#[derive(Default)]
struct Queue {
    ready: VecDeque<Work>,
    notify: Option<Notify>,
    requested: bool,
}

impl Queue {
    fn request(&mut self) -> Option<Notify> {
        if self.requested {
            return None;
        }
        self.requested = true;
        self.notify.clone()
    }
}

#[derive(Default)]
struct Dispatch {
    queue: Mutex<Queue>,
    closed: AtomicBool,
}

impl Dispatch {
    fn push(&self, work: Work) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let wake = {
            let mut queue = self.queue.lock().unwrap();
            queue.ready.push_back(work);
            queue.request()
        };
        if let Some(wake) = wake {
            wake()
        }
    }
}

// Only addresses hold a strong reference. A worker can release the last
// one, but the callback and its captures must be dropped on the UI thread.
struct Sender {
    queue: Weak<Dispatch>,
    id: InboxId,
    closed: AtomicBool,
}

impl Sender {
    fn dispatch(&self) -> Option<Arc<Dispatch>> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        self.queue
            .upgrade()
            .filter(|d| !d.closed.load(Ordering::Acquire))
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // All sends borrow an address, so this follows every delivery.
        if let Some(dispatch) = self.dispatch() {
            dispatch.push(Work::Release(self.id));
        }
    }
}

/// A thread-safe, weak address of a UI callback. No widget, value or runtime
/// is retained. Delivery is FIFO across addresses in the same runtime.
/// Dropping the last address schedules the callback for release after its
/// queued messages. Disposing the scope closes the receiver immediately.
pub struct Addr<M> {
    sender: Arc<Sender>,
    marker: std::marker::PhantomData<fn(M)>,
}

impl<M> Clone for Addr<M> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            marker: self.marker,
        }
    }
}

impl<M: Send + 'static> Addr<M> {
    /// Enqueues a message, or returns it if the receiver has already closed.
    /// Disposing the receiver before delivery discards already queued messages.
    pub fn send(&self, message: M) -> Result<(), M> {
        let Some(dispatch) = self.sender.dispatch() else {
            return Err(message);
        };
        dispatch.push(Work::Delivery(self.sender.id, Box::new(message)));
        Ok(())
    }

    pub fn is_closed(&self) -> bool {
        self.sender.dispatch().is_none()
    }
}

struct Inbox {
    scope: ScopeId,
    callback: Callback,
    sender: Weak<Sender>,
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.upgrade() {
            sender.closed.store(true, Ordering::Release);
        }
    }
}

struct TaskWake {
    dispatch: Weak<Dispatch>,
    id: TaskId,
    queued: AtomicBool,
}

impl Wake for TaskWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref()
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.queued.swap(true, Ordering::AcqRel)
            && let Some(dispatch) = self.dispatch.upgrade()
        {
            dispatch.push(Work::Poll(self.id));
        }
    }
}

struct Task {
    scope: ScopeId,
    ready: Arc<TaskWake>,
    future: Pin<Box<dyn Future<Output = ()>>>,
}

impl Drop for Task {
    fn drop(&mut self) {
        // A retained Waker must not wake the host after completion.
        self.ready.queued.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Mailbox {
    dispatch: Arc<Dispatch>,
    tasks: SlotMap<TaskId, Task>,
    inboxes: SlotMap<InboxId, Inbox>,
    draining: VecDeque<Work>,
}

/// Lets a locally polled future change the host deadline without keeping the
/// runtime alive. Scheduling a deadline does not put a message in the queue.
#[derive(Clone)]
pub(super) struct Scheduler(Weak<Dispatch>);
impl Scheduler {
    pub(super) fn changed(&self) {
        if let Some(d) = self.0.upgrade() {
            let wake = d.queue.lock().unwrap().notify.clone();
            if let Some(wake) = wake {
                wake()
            }
        }
    }
}
impl Mailbox {
    pub(super) fn scheduler(&self) -> Scheduler {
        Scheduler(Arc::downgrade(&self.dispatch))
    }
    pub(super) fn painted(&self, id: u64) {
        self.dispatch.push(Work::Painted(id))
    }
    pub(super) fn close(&self) {
        self.dispatch.closed.store(true, Ordering::Release);
    }

    pub(super) fn has_messages(&self) -> bool {
        !self.dispatch.queue.lock().unwrap().ready.is_empty()
    }

    /// A layout pass may settle local subscriptions without consuming the
    /// next input batch. Keep its wakeup if and only if work remains queued.
    pub(super) fn begin_turn(&mut self, receive: bool) -> bool {
        let mut queue = self.dispatch.queue.lock().unwrap();
        if receive && !queue.ready.is_empty() {
            debug_assert!(self.draining.is_empty());
            std::mem::swap(&mut queue.ready, &mut self.draining);
        }
        queue.requested = !queue.ready.is_empty();
        !self.draining.is_empty()
    }

    pub(super) fn request(&self) {
        if self.dispatch.closed.load(Ordering::Acquire) {
            return;
        }
        let notify = self.dispatch.queue.lock().unwrap().request();
        if let Some(wake) = notify {
            wake()
        }
    }

    pub(super) fn cancel(&mut self, tasks: BTreeSet<TaskId>, inboxes: BTreeSet<InboxId>) {
        for id in tasks {
            self.tasks.remove(id);
        }
        for id in inboxes {
            self.inboxes.remove(id);
        }
    }
}

impl Runtime {
    /// Installs the host's thread-safe event-loop wakeup. It must only ask
    /// for a later flush and must not synchronously reenter this runtime.
    pub fn set_waker(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        if !self.is_alive(self.root) {
            return;
        }
        let notify: Notify = Arc::new(notify);
        let (old, requested) = {
            let mut queue = self.mailbox.dispatch.queue.lock().unwrap();
            (queue.notify.replace(notify.clone()), queue.requested)
        };
        drop(old);
        if requested {
            notify()
        }
    }

    /// Binds message delivery to a scope. All callbacks run on this UI thread.
    pub fn inbox<M: Send + 'static>(
        &mut self,
        scope: ScopeId,
        mut receive: impl FnMut(&mut Cx<'_>, M) + 'static,
    ) -> Addr<M> {
        self.check_scope(scope);
        let id = self.mailbox.inboxes.insert(Inbox {
            scope,
            sender: Weak::new(),
            callback: Box::new(move |cx, value| receive(cx, *value.downcast::<M>().unwrap())),
        });
        let sender = Arc::new(Sender {
            queue: Arc::downgrade(&self.mailbox.dispatch),
            id,
            closed: AtomicBool::new(false),
        });
        self.mailbox.inboxes[id].sender = Arc::downgrade(&sender);
        self.scopes[scope.key].inboxes.insert(id);
        Addr {
            sender,
            marker: std::marker::PhantomData,
        }
    }

    /// Runs a local future on a later flush. Drop of this scope cancels the
    /// future. A task that must outlive a view belongs to a longer-lived owner.
    pub fn task(&mut self, scope: ScopeId, future: impl Future<Output = ()> + 'static) {
        self.check_scope(scope);
        let dispatch = Arc::downgrade(&self.mailbox.dispatch);
        let key = self.mailbox.tasks.insert_with_key(|id| Task {
            scope,
            ready: Arc::new(TaskWake {
                dispatch,
                id,
                queued: AtomicBool::new(true),
            }),
            future: Box::pin(future),
        });
        self.scopes[scope.key].tasks.insert(key);
        self.mailbox.dispatch.push(Work::Poll(key));
    }

    pub(super) fn drain_mailbox(&mut self) {
        while let Some(work) = self.mailbox.draining.pop_front() {
            match work {
                Work::Delivery(key, value) => {
                    // A detached entry keeps its slot reserved during the call.
                    let Some(mut inbox) = self.mailbox.inboxes.detach(key) else {
                        continue;
                    };
                    self.run(inbox.scope, |cx| (inbox.callback)(cx, value));
                    self.mailbox.inboxes.reattach(key, inbox);
                    if !self.is_alive(self.mailbox.inboxes[key].scope) {
                        self.mailbox.inboxes.remove(key);
                    }
                }
                Work::Release(key) => {
                    if let Some(inbox) = self.mailbox.inboxes.remove(key) {
                        self.scopes[inbox.scope.key].inboxes.remove(&key);
                    }
                }
                Work::Painted(id) => self.run_timer(id, std::time::Duration::ZERO),
                Work::Poll(key) => {
                    let Some(task) = self.mailbox.tasks.get_mut(key) else {
                        continue;
                    };
                    task.ready.queued.store(false, Ordering::Release);
                    let waker = Waker::from(task.ready.clone());
                    if task
                        .future
                        .as_mut()
                        .poll(&mut Context::from_waker(&waker))
                        .is_ready()
                    {
                        self.scopes[task.scope.key].tasks.remove(&key);
                        self.mailbox.tasks.remove(key);
                    }
                }
            }
        }
    }
}

impl Cx<'_> {
    /// Start a local future owned by this callback's scope. It is dropped when the scope ends.
    pub fn task(&mut self, future: impl Future<Output = ()> + 'static) {
        self.tx.runtime.task(self.scope, future);
    }

    /// Receive ordered messages on the UI thread while the current scope lives. The returned
    /// address can travel to a worker thread.
    pub fn inbox<M: Send + 'static>(
        &mut self,
        receive: impl FnMut(&mut Cx<'_>, M) + 'static,
    ) -> Addr<M> {
        self.tx.runtime.inbox(self.scope, receive)
    }
}
