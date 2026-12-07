use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use tokio::task::AbortHandle;

#[derive(Clone)]
pub(super) struct Tasks(Arc<Inner>);

struct Inner {
    running: Mutex<Option<HashMap<u64, AbortHandle>>>,
    next: AtomicU64,
    alive: Mutex<Option<async_channel::Sender<()>>>,
    gone: async_channel::Receiver<()>,
}

impl Tasks {
    pub(super) fn new() -> Self {
        let (alive, gone) = async_channel::bounded(1);
        Self(Arc::new(Inner {
            running: Mutex::new(Some(HashMap::new())),
            next: AtomicU64::new(0),
            alive: Mutex::new(Some(alive)),
            gone,
        }))
    }

    pub(super) fn spawn(
        &self,
        task: impl Future<Output = ()> + Send + 'static,
    ) -> Option<AbortHandle> {
        let alive = self.0.alive.lock().unwrap().clone()?;
        let key = self.0.next.fetch_add(1, Ordering::Relaxed);
        let handle = crate::runtime::runtime()
            .spawn(Tracked {
                task: Box::pin(task),
                _ended: Ended {
                    key,
                    tasks: Arc::downgrade(&self.0),
                    _alive: alive,
                },
            })
            .abort_handle();
        match self.0.running.lock().unwrap().as_mut() {
            Some(running) if !handle.is_finished() => {
                running.insert(key, handle.clone());
            }
            Some(_) => {}
            None => handle.abort(),
        }
        Some(handle)
    }

    pub(super) async fn end(&self) {
        let running = self.0.running.lock().unwrap().take();
        self.0.alive.lock().unwrap().take();
        for task in running.into_iter().flat_map(HashMap::into_values) {
            task.abort();
        }
        let _ = self.0.gone.recv().await;
    }
}

struct Tracked {
    task: Pin<Box<dyn Future<Output = ()> + Send>>,
    _ended: Ended,
}

impl Future for Tracked {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.task.as_mut().poll(cx)
    }
}

struct Ended {
    key: u64,
    tasks: Weak<Inner>,
    _alive: async_channel::Sender<()>,
}

impl Drop for Ended {
    fn drop(&mut self) {
        if let Some(tasks) = self.tasks.upgrade()
            && let Some(running) = tasks.running.lock().unwrap().as_mut()
        {
            running.remove(&self.key);
        }
    }
}
