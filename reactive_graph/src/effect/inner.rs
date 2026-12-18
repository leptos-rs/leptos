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
        atomic::{AtomicBool, AtomicUsize, Ordering},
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
        let remote = Remote::acquire();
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
                .insert(self.key, self.effect.clone());
            self.remote.has_notified.store(true, Ordering::Release);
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
// and runner drops from other threads. One per thread; its relay task runs
// while any local effect on the thread lives, and is spawned again on the
// current executor when one is created after the last relay ended.
struct Remote {
    thread: ThreadId,
    waker: AtomicWaker,
    live: AtomicUsize,
    has_notified: AtomicBool,
    notified: Mutex<BTreeMap<Key, Weak<RwLock<EffectInner>>>>,
    dropped: Mutex<Vec<SendWrapper<Run>>>,
}

impl Remote {
    fn new() -> Self {
        Remote {
            thread: thread::current().id(),
            waker: AtomicWaker::new(),
            live: AtomicUsize::new(0),
            has_notified: AtomicBool::new(false),
            notified: Default::default(),
            dropped: Default::default(),
        }
    }

    // Counts a new local effect before spawning the relay, which an eager
    // executor may poll inside `spawn_local`.
    fn acquire() -> Arc<Self> {
        struct Release<'a>(&'a Remote);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.live.fetch_sub(1, Ordering::AcqRel);
            }
        }
        struct RelayGuard;
        impl Drop for RelayGuard {
            fn drop(&mut self) {
                _ = QUEUE.try_with(|queue| {
                    queue.relay_running.set(false);
                    queue.requested.set(false);
                });
            }
        }

        let remote = REMOTE.with(Arc::clone);
        remote.live.fetch_add(1, Ordering::AcqRel);
        if !QUEUE.with(|queue| queue.relay_running.replace(true)) {
            let release = Release(&remote);
            let guard = RelayGuard;
            let relay = remote.clone();
            Executor::spawn_local(async move {
                let _guard = guard;
                relay.relay().await;
            });
            mem::forget(release);
        }
        remote
    }

    // Effects queued or notified while no relay ran, as after a dropped
    // LocalSet, are flushed on its first poll.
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
                let notified = self.take_notified();
                let dropped = !self.dropped.lock().or_poisoned().is_empty();
                QUEUE.with(|queue| {
                    queue.effects.borrow_mut().extend(notified);
                    let requested = queue.requested.take();
                    if (requested
                        || dropped
                        || !queue.effects.borrow().is_empty())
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

    fn take_notified(&self) -> BTreeMap<Key, Weak<RwLock<EffectInner>>> {
        if self.has_notified.load(Ordering::Acquire)
            && self.has_notified.swap(false, Ordering::Acquire)
        {
            mem::take(&mut *self.notified.lock().or_poisoned())
        } else {
            BTreeMap::new()
        }
    }

    fn drop_runners(&self) {
        let dropped = mem::take(&mut *self.dropped.lock().or_poisoned());
        drop(dropped);
    }
}

// The last handle can go on another thread after the owner's has exited;
// the runners left behind cannot be dropped there.
impl Drop for Remote {
    fn drop(&mut self) {
        if self.thread != thread::current().id() {
            mem::forget(mem::take(&mut *self.dropped.lock().or_poisoned()));
        }
    }
}

#[derive(Default)]
struct Queue {
    effects: RefCell<BTreeMap<Key, Weak<RwLock<EffectInner>>>>,
    requested: Cell<bool>,
    scheduled: Cell<bool>,
    relay_running: Cell<bool>,
}

thread_local! {
    static QUEUE: Queue = Default::default();
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    static REMOTE: Arc<Remote> = Arc::new(Remote::new());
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

const MAX_EFFECTS_PER_FLUSH: usize = 1024;

// Outer effects run before the inner ones they can dispose, including
// effects notified while the queue drains, from any thread. After
// `MAX_EFFECTS_PER_FLUSH` runs, the rest wait for a new flush task, so
// effects that keep notifying each other do not starve other tasks.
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
    let remote = REMOTE.with(Arc::clone);
    remote.drop_runners();
    let mut runs = 0;
    while runs < MAX_EFFECTS_PER_FLUSH
        && let Some((_, effect)) = QUEUE.with(|queue| {
            let mut effects = queue.effects.borrow_mut();
            effects.extend(remote.take_notified());
            effects.pop_first()
        })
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
        runs += 1;
        (*run)();
        mem::forget(unsubscribe);
        if let Notifier::Local(local) =
            &mut effect.write().or_poisoned().notifier
        {
            local.run = Some(run);
        }
    }
}
