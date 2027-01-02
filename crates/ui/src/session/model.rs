use super::{AsyncUi, ClientUi, Surface, Task};
use fuju::{Dependency, Gone, Rx};
use std::{
    any::{Any, TypeId, type_name},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::{Deref, DerefMut},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelId(u64);

impl ModelId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

struct Lease {
    id: ModelId,
    dropped: Weak<RefCell<Vec<ModelId>>>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(dropped) = self.dropped.upgrade() {
            dropped.borrow_mut().push(self.id);
        }
    }
}

pub struct Model<T: 'static>(Rc<Lease>, PhantomData<fn() -> T>);
pub struct WeakModel<T: 'static>(Weak<Lease>, PhantomData<fn() -> T>);

impl<T> Clone for Model<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}

impl<T> Default for WeakModel<T> {
    fn default() -> Self {
        Self(Weak::new(), PhantomData)
    }
}
impl<T> PartialEq for WeakModel<T> {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}
impl<T> Eq for WeakModel<T> {}

impl<T> Clone for WeakModel<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}

impl<T> fmt::Debug for Model<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple(type_name::<T>()).field(&self.id()).finish()
    }
}

impl<T> fmt::Debug for WeakModel<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.upgrade().fmt(f)
    }
}

impl<T> Eq for Model<T> {}
impl<T> PartialEq for Model<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<T> Hash for Model<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state)
    }
}

impl<T> Model<T> {
    pub fn id(&self) -> ModelId {
        self.0.id
    }

    pub fn downgrade(&self) -> WeakModel<T> {
        WeakModel(Rc::downgrade(&self.0), PhantomData)
    }

    #[track_caller]
    pub fn read<'a>(&self, cx: &'a ClientUi) -> &'a T {
        let id = self.id();
        let record = &cx.models.records[&id];
        cx.track_model(id);
        record
            .value
            .as_deref()
            .and_then(<dyn Any>::downcast_ref)
            .unwrap_or_else(|| panic!("reading {} during mutation", type_name::<T>()))
    }

    #[track_caller]
    pub fn read_with<C: Access, R>(&self, cx: &C, f: impl FnOnce(&T, &ClientUi) -> R) -> R {
        cx.inspect(|cx| f(self.read(cx), cx))
    }

    #[track_caller]
    pub fn update<C: Access, R>(
        &self,
        cx: &mut C,
        f: impl FnOnce(&mut T, &mut ModelCx<T>) -> R,
    ) -> R {
        cx.change(|cx| self.apply(cx, f))
    }

    #[track_caller]
    fn apply<R>(&self, cx: &mut ClientUi, f: impl FnOnce(&mut T, &mut ModelCx<T>) -> R) -> R {
        let id = self.id();
        cx.track_model(id);
        let mut value = cx
            .models
            .records
            .get_mut(&id)
            .unwrap()
            .value
            .take()
            .unwrap_or_else(|| panic!("nested mutation of {}", type_name::<T>()));
        let result = f(
            value.downcast_mut().unwrap(),
            &mut ModelCx {
                client: cx,
                owner: self.clone(),
            },
        );
        cx.models.records.get_mut(&id).unwrap().value = Some(value);
        result
    }

    pub fn update_in<C: SurfaceAccess, R>(
        &self,
        cx: &mut C,
        f: impl FnOnce(&mut T, &mut Surface, &mut ModelCx<T>) -> R,
    ) -> R {
        cx.on_surface(|surface, cx| self.apply(cx, |v, scope| f(v, surface, scope)))
    }
}

impl<T> WeakModel<T> {
    pub fn upgrade(&self) -> Option<Model<T>> {
        self.0.upgrade().map(|lease| Model(lease, PhantomData))
    }

    pub fn update<C: Access, R>(
        &self,
        cx: &mut C,
        f: impl FnOnce(&mut T, &mut ModelCx<T>) -> R,
    ) -> Result<R, Gone> {
        let model = self.upgrade().ok_or(Gone)?;
        Ok(model.update(cx, f))
    }

    pub fn read_with<C: Access, R>(
        &self,
        cx: &C,
        f: impl FnOnce(&T, &ClientUi) -> R,
    ) -> Result<R, Gone> {
        let model = self.upgrade().ok_or(Gone)?;
        Ok(model.read_with(cx, f))
    }

    pub fn update_in<C: SurfaceAccess, R>(
        &self,
        cx: &mut C,
        f: impl FnOnce(&mut T, &mut Surface, &mut ModelCx<T>) -> R,
    ) -> Result<R, Gone> {
        let model = self.upgrade().ok_or(Gone)?;
        Ok(model.update_in(cx, f))
    }
}

#[must_use]
pub struct Subscription(Option<Rc<Cell<bool>>>);

impl Subscription {
    pub(super) fn live(flag: Rc<Cell<bool>>) -> Self {
        Self(Some(flag))
    }
    pub fn detach(mut self) {
        self.0.take();
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(flag) = self.0.take() {
            flag.set(false);
        }
    }
}

pub trait Emits<E: 'static>: 'static {}

type Callback = Box<dyn FnMut(&dyn Any, &mut Surface, &mut ClientUi)>;
type Release = Box<dyn FnOnce(&mut dyn Any, &mut ClientUi)>;

struct Listener {
    live: Rc<Cell<bool>>,
    receive: Callback,
}

#[derive(Default)]
struct Record {
    value: Option<Box<dyn Any>>,
    change: Dependency,
    events: HashMap<TypeId, Vec<Listener>>,
    release: Vec<(Rc<Cell<bool>>, Release)>,
}

#[derive(Default)]
pub(super) struct Models {
    records: HashMap<ModelId, Record>,
    dropped: Rc<RefCell<Vec<ModelId>>>,
    reading: RefCell<Option<HashSet<ModelId>>>,
    dirty: HashSet<ModelId>,
    changes: HashSet<ModelId>,
    pending: VecDeque<(ModelId, Box<dyn Any>)>,
}

struct Changed;

impl Models {
    fn allocate<T>(&mut self) -> Model<T> {
        let id = ModelId::next();
        self.records.insert(id, Record::default());
        Model(
            Rc::new(Lease {
                id,
                dropped: Rc::downgrade(&self.dropped),
            }),
            PhantomData,
        )
    }

    fn listen(&mut self, id: ModelId, event: TypeId, receive: Callback) -> Subscription {
        let live = Rc::new(Cell::new(true));
        let listeners = self
            .records
            .get_mut(&id)
            .unwrap()
            .events
            .entry(event)
            .or_default();
        listeners.retain(|entry| entry.live.get());
        listeners.push(Listener {
            live: live.clone(),
            receive,
        });
        Subscription(Some(live))
    }

    fn release(&mut self, id: ModelId, callback: Release) -> Subscription {
        let live = Rc::new(Cell::new(true));
        self.records
            .get_mut(&id)
            .unwrap()
            .release
            .push((live.clone(), callback));
        Subscription(Some(live))
    }

    pub(super) fn publish(&mut self, tx: &mut fuju::Tx) {
        for id in self.dirty.drain() {
            if let Some(record) = self.records.get(&id) {
                record.change.invalidate(tx);
            }
        }
    }
}

pub struct ModelCx<'a, T: 'static> {
    client: &'a mut ClientUi,
    owner: Model<T>,
}

impl<T> std::borrow::Borrow<ClientUi> for ModelCx<'_, T> {
    fn borrow(&self) -> &ClientUi {
        self.client
    }
}

impl<T> std::borrow::BorrowMut<ClientUi> for ModelCx<'_, T> {
    fn borrow_mut(&mut self) -> &mut ClientUi {
        self.client
    }
}

impl<T> Deref for ModelCx<'_, T> {
    type Target = ClientUi;
    fn deref(&self) -> &ClientUi {
        self.client
    }
}

impl<T> DerefMut for ModelCx<'_, T> {
    fn deref_mut(&mut self) -> &mut ClientUi {
        self.client
    }
}

impl ClientUi {
    pub fn model<T>(&mut self, build: impl FnOnce(&mut ModelCx<T>) -> T) -> Model<T> {
        let owner = self.models.allocate();
        let value = build(&mut ModelCx {
            client: self,
            owner: owner.clone(),
        });
        self.models.records.get_mut(&owner.id()).unwrap().value = Some(Box::new(value));
        owner
    }

    pub(super) fn track<R>(
        &mut self,
        rx: &Rx,
        owner: ModelId,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let saved = self.models.reading.replace(Some(HashSet::from([owner])));
        let output = f(self);
        for id in self.models.reading.replace(saved).unwrap() {
            if let Some(record) = self.models.records.get(&id) {
                record.change.track(rx);
            }
        }
        output
    }

    pub(super) fn track_model(&self, id: ModelId) {
        if let Some(reads) = self.models.reading.borrow_mut().as_mut() {
            reads.insert(id);
        }
    }

    pub(crate) fn redraw(&mut self, id: ModelId) {
        self.models.dirty.insert(id);
    }

    pub fn invalidate(&mut self, id: ModelId) {
        self.models.dirty.insert(id);
        if self.models.changes.insert(id) {
            self.models.pending.push_back((id, Box::new(Changed)));
        }
    }

    pub(super) fn deliver(&mut self, surface: &mut Surface) {
        while let Some((id, payload)) = self.models.pending.pop_front() {
            let kind = (*payload).type_id();
            if kind == TypeId::of::<Changed>() {
                self.models.changes.remove(&id);
            }
            let Some(mut listeners) = self
                .models
                .records
                .get_mut(&id)
                .and_then(|r| r.events.remove(&kind))
            else {
                continue;
            };
            listeners.retain_mut(|listener| {
                if listener.live.get() {
                    (listener.receive)(&*payload, surface, self);
                }
                listener.live.get()
            });
            if let Some(record) = self.models.records.get_mut(&id) {
                if let Some(mut added) = record.events.remove(&kind) {
                    listeners.append(&mut added);
                }
                if !listeners.is_empty() {
                    record.events.insert(kind, listeners);
                }
            }
        }
    }

    pub(super) fn collect(&mut self) {
        loop {
            let dropped = self.models.dropped.take();
            if dropped.is_empty() {
                break;
            }
            for id in dropped {
                if let Some(mut record) = self.models.records.remove(&id)
                    && let Some(value) = record.value.as_deref_mut()
                {
                    for (live, release) in record.release {
                        if live.get() {
                            release(value, self)
                        }
                    }
                }
            }
        }
    }

    pub fn observe<T>(
        &mut self,
        source: &Model<T>,
        mut f: impl FnMut(Model<T>, &mut ClientUi) + 'static,
    ) -> Subscription {
        let weak = source.downgrade();
        self.models.listen(
            source.id(),
            TypeId::of::<Changed>(),
            Box::new(move |_, _, cx| {
                if let Some(source) = weak.upgrade() {
                    f(source, cx)
                }
            }),
        )
    }

    pub fn subscribe<T: Emits<E>, E: 'static>(
        &mut self,
        source: &Model<T>,
        mut f: impl FnMut(Model<T>, &E, &mut ClientUi) + 'static,
    ) -> Subscription {
        let weak = source.downgrade();
        self.models.listen(
            source.id(),
            TypeId::of::<E>(),
            Box::new(move |e, _, cx| {
                if let Some(source) = weak.upgrade() {
                    f(source, e.downcast_ref().unwrap(), cx);
                }
            }),
        )
    }

    pub fn observe_release<T>(
        &mut self,
        source: &Model<T>,
        f: impl FnOnce(&mut T, &mut ClientUi) + 'static,
    ) -> Subscription {
        self.models.release(
            source.id(),
            Box::new(|value, cx| f(value.downcast_mut().unwrap(), cx)),
        )
    }
}

impl<T> ModelCx<'_, T> {
    pub fn owner(&self) -> Model<T> {
        self.owner.clone()
    }

    pub fn owner_id(&self) -> ModelId {
        self.owner.id()
    }

    pub fn weak(&self) -> WeakModel<T> {
        self.owner.downgrade()
    }

    pub fn changed(&mut self) {
        self.client.invalidate(self.owner_id());
    }

    pub fn emit<E: 'static>(&mut self, event: E)
    where
        T: Emits<E>,
    {
        self.client
            .models
            .pending
            .push_back((self.owner_id(), Box::new(event)));
    }

    pub fn observe<S>(
        &mut self,
        source: &Model<S>,
        mut f: impl FnMut(&mut T, Model<S>, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        self.client.observe(source, move |m, cx| {
            let _ = weak.update(cx, |v, cx| f(v, m, cx));
        })
    }

    pub fn subscribe<S: Emits<E>, E: 'static>(
        &mut self,
        source: &Model<S>,
        mut f: impl FnMut(&mut T, Model<S>, &E, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        self.client.subscribe(source, move |m, ev, cx| {
            let _ = weak.update(cx, |v, cx| f(v, m, ev, cx));
        })
    }

    pub fn observe_window_bounds(
        &mut self,
        window: &Surface,
        mut f: impl FnMut(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let environment = self.global::<Model<fuju::WindowInfo>>().clone();
        let mut old = window.info;
        self.observe_in(&environment, window, move |owner, _, window, cx| {
            let new = window.info;
            if old.size != new.size
                || old.scale != new.scale
                || old.fullscreen != new.fullscreen
                || old.maximized != new.maximized
                || old.keyboard != new.keyboard
                || old.safe_area != new.safe_area
            {
                old = new;
                f(owner, window, cx);
            }
        })
    }

    pub fn observe_window_activation(
        &mut self,
        window: &Surface,
        mut f: impl FnMut(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let environment = self.global::<Model<fuju::WindowInfo>>().clone();
        let mut old = window.is_active();
        self.observe_in(&environment, window, move |owner, _, window, cx| {
            let new = window.is_active();
            if old != new {
                old = new;
                f(owner, window, cx);
            }
        })
    }

    pub fn observe_in<S>(
        &mut self,
        source: &Model<S>,
        _: &Surface,
        mut f: impl FnMut(&mut T, Model<S>, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        let sender = source.downgrade();
        self.models.listen(
            source.id(),
            TypeId::of::<Changed>(),
            Box::new(move |_, surface, cx| {
                if let Some(source) = sender.upgrade() {
                    let _ = weak.update(cx, |v, cx| f(v, source, surface, cx));
                }
            }),
        )
    }

    pub fn subscribe_in<S: Emits<E>, E: 'static>(
        &mut self,
        source: &Model<S>,
        _: &Surface,
        mut f: impl FnMut(&mut T, &Model<S>, &E, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        let sender = source.downgrade();
        self.models.listen(
            source.id(),
            TypeId::of::<E>(),
            Box::new(move |ev, surface, cx| {
                if let Some(source) = sender.upgrade() {
                    let _ = weak.update(cx, |v, cx| {
                        f(v, &source, ev.downcast_ref().unwrap(), surface, cx)
                    });
                }
            }),
        )
    }

    pub fn on_release(&mut self, f: impl FnOnce(&mut T, &mut ClientUi) + 'static) -> Subscription {
        self.client.observe_release(&self.owner, f)
    }

    pub fn observe_release<S>(
        &mut self,
        source: &Model<S>,
        f: impl FnOnce(&mut T, &mut S, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        self.client.observe_release(source, move |source, cx| {
            let _ = weak.update(cx, |v, cx| f(v, source, cx));
        })
    }

    pub fn processor<E, R, F: Fn(&mut T, E, &mut Surface, &mut ModelCx<T>) -> R + 'static>(
        &self,
        f: F,
    ) -> impl Fn(E, &mut Surface, &mut ClientUi) -> R + use<T, E, R, F> {
        let owner = self.owner();
        move |event, surface, cx| owner.update(cx, |v, cx| f(v, event, surface, cx))
    }

    pub fn handler<E: ?Sized, F: Fn(&mut T, &E, &mut Surface, &mut ModelCx<T>) + 'static>(
        &self,
        f: F,
    ) -> impl Fn(&E, &mut Surface, &mut ClientUi) + use<T, E, F> {
        let weak = self.weak();
        move |e, surface, cx| {
            let _ = weak.update(cx, |v, cx| f(v, e, surface, cx));
        }
    }

    pub fn defer(&mut self, f: impl FnOnce(&mut T, &mut ModelCx<T>) + 'static) {
        let weak = self.weak();
        self.client.defer(move |cx| {
            let _ = weak.update(cx, f);
        })
    }

    pub fn defer_in(
        &mut self,
        _: &Surface,
        f: impl FnOnce(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) {
        let weak = self.weak();
        self.client.queue(move |surface, cx| {
            let _ = weak.update(cx, |v, cx| f(v, surface, cx));
        })
    }

    pub fn spawn<R: 'static>(
        &self,
        f: impl AsyncFnOnce(WeakModel<T>, &mut AsyncUi) -> R + 'static,
    ) -> Task<R> {
        let weak = self.weak();
        self.client.spawn(async move |cx| f(weak, cx).await)
    }

    pub fn spawn_in<R: 'static>(
        &self,
        _: &Surface,
        f: impl AsyncFnOnce(WeakModel<T>, &mut AsyncUi) -> R + 'static,
    ) -> Task<R> {
        self.spawn(f)
    }
}

pub trait Access {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R;
    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R;
}

pub trait SurfaceAccess: Access {
    fn on_surface<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R;
}

impl Access for ClientUi {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        f(self)
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        f(self)
    }
}

impl<T> Access for ModelCx<'_, T> {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        f(self)
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        f(self)
    }
}

#[derive(Default)]
pub(super) struct Services(HashMap<TypeId, Box<dyn Any>>);

impl Surface {
    pub fn subscribe<T: Emits<E>, E: 'static>(
        &self,
        source: &Model<T>,
        cx: &mut ClientUi,
        mut f: impl FnMut(Model<T>, &E, &mut Surface, &mut ClientUi) + 'static,
    ) -> Subscription {
        let sender = source.downgrade();
        cx.models.listen(
            source.id(),
            TypeId::of::<E>(),
            Box::new(move |event, surface, cx| {
                if let Some(source) = sender.upgrade() {
                    f(source, event.downcast_ref().unwrap(), surface, cx);
                }
            }),
        )
    }
}

impl ClientUi {
    fn service<T: 'static>(&self) -> Option<&Model<T>> {
        self.services.0.get(&TypeId::of::<T>())?.downcast_ref()
    }

    fn service_id<T: 'static>(&mut self) -> Model<T> {
        if let Some(existing) = self.service::<T>() {
            return existing.clone();
        }
        let model = self.models.allocate::<T>();
        self.services
            .0
            .insert(TypeId::of::<T>(), Box::new(model.clone()));
        model
    }

    pub fn has_global<T: 'static>(&self) -> bool {
        self.try_global::<T>().is_some()
    }

    pub fn try_global<T: 'static>(&self) -> Option<&T> {
        let owner = self.service::<T>()?;
        self.models.records[&owner.id()].value.as_ref()?;
        Some(owner.read(self))
    }

    #[track_caller]
    pub fn global<T: 'static>(&self) -> &T {
        self.try_global()
            .unwrap_or_else(|| panic!("{} is unavailable", type_name::<T>()))
    }

    pub fn remove_global<T: 'static>(&mut self) -> Option<T> {
        let id = self.service::<T>()?.id();
        let value = self.models.records.get_mut(&id)?.value.take()?;
        self.invalidate(id);
        Some(*value.downcast().unwrap())
    }

    pub fn set_global<T: 'static>(&mut self, value: T) {
        let owner = self.service_id::<T>();
        self.models.records.get_mut(&owner.id()).unwrap().value = Some(Box::new(value));
        self.invalidate(owner.id());
    }

    #[track_caller]
    pub fn global_mut<T: 'static>(&mut self) -> &mut T {
        let id = self.service::<T>().unwrap().id();
        self.models
            .records
            .get_mut(&id)
            .unwrap()
            .value
            .as_deref_mut()
            .unwrap()
            .downcast_mut()
            .unwrap()
    }

    pub fn default_global<T: Default + 'static>(&mut self) -> &mut T {
        if !self.has_global::<T>() {
            self.set_global(T::default());
        }
        self.global_mut()
    }

    pub fn update_global<T: 'static, R>(
        &mut self,
        f: impl FnOnce(&mut T, &mut ClientUi) -> R,
    ) -> R {
        let owner = self.service::<T>().unwrap().clone();
        let result = owner.apply(self, |v, cx| f(v, cx));
        self.invalidate(owner.id());
        result
    }
}

impl<T> ModelCx<'_, T> {
    pub fn observe_global<S: 'static>(
        &mut self,
        mut f: impl FnMut(&mut T, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let model = self.service_id::<S>();
        self.observe(&model, move |v, _, cx| f(v, cx))
    }

    pub fn observe_global_in<S: 'static>(
        &mut self,
        surface: &Surface,
        mut f: impl FnMut(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let model = self.service_id::<S>();
        self.observe_in(&model, surface, move |v, _, surface, cx| f(v, surface, cx))
    }
}

impl Models {
    pub(super) fn active(&self) -> bool {
        !self.dirty.is_empty() || self.has_events()
    }

    pub(super) fn has_events(&self) -> bool {
        !self.pending.is_empty() || !self.dropped.borrow().is_empty()
    }
}
