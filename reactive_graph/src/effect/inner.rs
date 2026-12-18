use crate::{
    channel::Sender,
    graph::{
        AnySource, AnySubscriber, ReactiveNode, SourceSet, Subscriber,
        ToAnySubscriber,
    },
};
use any_spawner::Executor;
use futures::task::AtomicWaker;
use or_poisoned::OrPoisoned;
use send_wrapper::SendWrapper;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt::Debug,
    future::poll_fn,
    mem,
    sync::{
        Arc, Mutex, RwLock, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    task::Poll,
    thread::{self, ThreadId},
};

/// Handles internal subscription logic for effects.
#[derive(Debug)]
pub struct EffectInner {
    pub(crate) dirty: bool,
    notifier: Notifier,
    pub(crate) sources: SourceSet,
}

#[derive(Debug)]
enum Notifier {
    Channel(Sender),
    Local(LocalEffect),
}

impl ToAnySubscriber for Arc<RwLock<EffectInner>> {
    fn to_any_subscriber(&self) -> AnySubscriber {
        AnySubscriber(
            Arc::as_ptr(self) as usize,
            Arc::downgrade(self) as Weak<dyn Subscriber + Send + Sync>,
        )
    }
}

impl ReactiveNode for RwLock<EffectInner> {
    fn mark_subscribers_check(&self) {}

    fn update_if_necessary(&self) -> bool {
        let mut guard = self.write().or_poisoned();

        if guard.dirty {
            guard.dirty = false;
            return true;
        }

        let sources = guard.sources.clone();

        drop(guard);

        sources
            .into_iter()
            .any(|source| source.update_if_necessary())
    }

    fn mark_check(&self) {
        self.write().or_poisoned().notify()
    }

    fn mark_dirty(&self) {
        let mut lock = self.write().or_poisoned();
        lock.dirty = true;
        lock.notify()
    }
}

impl Subscriber for RwLock<EffectInner> {
    fn add_source(&self, source: AnySource) {
        self.write().or_poisoned().sources.insert(source);
    }

    fn clear_sources(&self, subscriber: &AnySubscriber) {
        self.write().or_poisoned().sources.clear_sources(subscriber);
    }
}

impl EffectInner {
    pub(super) fn new(observer: Sender, dirty: bool) -> Arc<RwLock<Self>> {
        Arc::new(RwLock::new(Self {
            dirty,
            notifier: Notifier::Channel(observer),
            sources: SourceSet::new(),
        }))
    }

    pub(super) fn new_local(depth: usize, dirty: bool) -> Arc<RwLock<Self>> {
        let remote = Remote::current();
        remote.live.fetch_add(1, Ordering::AcqRel);
        let id = NEXT_ID.with(|id| id.replace(id.get() + 1));
        Arc::new_cyclic(|effect| {
            RwLock::new(Self {
                dirty,
                notifier: Notifier::Local(LocalEffect {
                    key: (depth, id),
                    effect: effect.clone(),
                    remote,
                    run: None,
                }),
                sources: SourceSet::new(),
            })
        })
    }

    pub(super) fn set_local_run(&mut self, run: impl FnMut() + 'static) {
        if let Notifier::Local(local) = &mut self.notifier {
            local.run = Some(SendWrapper::new(Box::new(run)));
        }
    }

    fn notify(&mut self) {
        match &mut self.notifier {
            Notifier::Channel(observer) => observer.notify(),
            Notifier::Local(local) => local.notify(),
        }
    }
}

type Key = (usize, u64);
type Run = Box<dyn FnMut()>;

struct LocalEffect {
    key: Key,
    effect: Weak<RwLock<EffectInner>>,
    remote: Arc<Remote>,
    run: Option<SendWrapper<Run>>,
}

impl Debug for LocalEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalEffect")
            .field("key", &self.key)
            .finish()
    }
}

impl LocalEffect {
    fn notify(&self) {
        if self.remote.thread == thread::current().id() {
            let request = QUEUE.try_with(|queue| {
                queue
                    .effects
                    .borrow_mut()
                    .insert(self.key, self.effect.clone());
                !queue.scheduled.get() && !queue.requested.replace(true)
            });
            if request == Ok(true) {
                self.remote.waker.wake();
            }
        } else {
            self.remote
                .notified
                .lock()
                .or_poisoned()
                .push((self.key, self.effect.clone()));
            self.remote.waker.wake();
        }
    }
}

impl Drop for LocalEffect {
    fn drop(&mut self) {
        let off_thread = self.remote.thread != thread::current().id();
        if let Some(run) = self.run.take()
            && off_thread
        {
            self.remote.dropped.lock().or_poisoned().push(run);
        }
        if self.remote.live.fetch_sub(1, Ordering::AcqRel) == 1 || off_thread {
            self.remote.waker.wake();
        }
    }
}

// Spawns the flush task, which a notification cannot always do itself: on
// the owner's thread, it may come from outside the local executor (as from
// a `tokio::spawn` task beside a `LocalSet`). Also receives notifications
// and runner drops from other threads. Lives as long as any local effect on
// its thread.
struct Remote {
    thread: ThreadId,
    waker: AtomicWaker,
    live: AtomicUsize,
    notified: Mutex<Vec<(Key, Weak<RwLock<EffectInner>>)>>,
    dropped: Mutex<Vec<SendWrapper<Run>>>,
}

impl Remote {
    fn current() -> Arc<Self> {
        REMOTE.with_borrow_mut(|current| {
            if let Some(remote) = current.upgrade() {
                return remote;
            }
            let remote = Arc::new(Remote {
                thread: thread::current().id(),
                waker: AtomicWaker::new(),
                live: AtomicUsize::new(0),
                notified: Default::default(),
                dropped: Default::default(),
            });
            *current = Arc::downgrade(&remote);
            struct RelayGuard(Arc<Remote>);
            impl Drop for RelayGuard {
                fn drop(&mut self) {
                    _ = REMOTE.try_with(|current| {
                        let mut current = current.borrow_mut();
                        if current.as_ptr() == Arc::as_ptr(&self.0) {
                            *current = Weak::new();
                        }
                    });
                    _ = QUEUE.try_with(|queue| queue.requested.set(false));
                }
            }
            let guard = RelayGuard(remote.clone());
            let relay_remote = remote.clone();
            Executor::spawn_local(async move {
                let _guard = guard;
                relay_remote.relay().await;
            });
            remote
        })
    }

    async fn relay(self: Arc<Self>) {
        poll_fn(|cx| {
            self.waker.register(cx.waker());
            loop {
                if self.live.load(Ordering::Acquire) == 0 {
                    self.drop_runners();
                    if self.live.load(Ordering::Acquire) == 0 {
                        return Poll::Ready(());
                    }
                    continue;
                }
                let notified =
                    mem::take(&mut *self.notified.lock().or_poisoned());
                let dropped = !self.dropped.lock().or_poisoned().is_empty();
                QUEUE.with(|queue| {
                    let forwarded = !notified.is_empty();
                    queue.effects.borrow_mut().extend(notified);
                    if (queue.requested.take() || forwarded || dropped)
                        && !queue.scheduled.replace(true)
                    {
                        spawn_flush();
                    }
                });
                return Poll::Pending;
            }
        })
        .await
    }

    fn drop_runners(&self) {
        let dropped = mem::take(&mut *self.dropped.lock().or_poisoned());
        drop(dropped);
    }
}

#[derive(Default)]
struct Queue {
    effects: RefCell<BTreeMap<Key, Weak<RwLock<EffectInner>>>>,
    requested: Cell<bool>,
    scheduled: Cell<bool>,
}

thread_local! {
    static QUEUE: Queue = Default::default();
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    static REMOTE: RefCell<Weak<Remote>> = const { RefCell::new(Weak::new()) };
}

// Expects `scheduled` to be set. An executor that drops the task before
// running it, as a dropped LocalSet does, clears it again, or no later
// notification would schedule a flush.
fn spawn_flush() {
    struct Scheduled;
    impl Drop for Scheduled {
        fn drop(&mut self) {
            _ = QUEUE.try_with(|queue| queue.scheduled.set(false));
        }
    }

    let scheduled = Scheduled;
    Executor::spawn_local(async move {
        mem::forget(scheduled);
        flush()
    });
}

// Outer effects run before the inner ones they can dispose, including
// effects notified while the queue drains.
fn flush() {
    struct Unschedule;
    impl Drop for Unschedule {
        fn drop(&mut self) {
            _ = QUEUE.try_with(|queue| {
                queue.scheduled.set(false);
                if !queue.effects.borrow().is_empty() {
                    queue.scheduled.set(true);
                    spawn_flush();
                }
            });
        }
    }

    let _unschedule = Unschedule;
    if let Some(remote) = REMOTE.with_borrow(Weak::upgrade) {
        remote.drop_runners();
        // A remote notification may have arrived after the relay scheduled
        // this flush, but before the executor polls it again.
        let notified = mem::take(&mut *remote.notified.lock().or_poisoned());
        QUEUE.with(|queue| queue.effects.borrow_mut().extend(notified));
    }
    while let Some((_, effect)) =
        QUEUE.with(|queue| queue.effects.borrow_mut().pop_first())
    {
        let Some(effect) = effect.upgrade() else {
            continue;
        };
        let run = match &mut effect.write().or_poisoned().notifier {
            Notifier::Local(local) => local.run.take(),
            _ => None,
        };
        let Some(mut run) = run else {
            continue;
        };
        // An effect that panics is not run again, and stops listening.
        struct Unsubscribe<'a>(&'a Arc<RwLock<EffectInner>>);
        impl Drop for Unsubscribe<'_> {
            fn drop(&mut self) {
                self.0.clear_sources(&self.0.to_any_subscriber());
            }
        }
        let unsubscribe = Unsubscribe(&effect);
        (*run)();
        mem::forget(unsubscribe);
        if let Notifier::Local(local) =
            &mut effect.write().or_poisoned().notifier
        {
            local.run = Some(run);
        }
    }
}
