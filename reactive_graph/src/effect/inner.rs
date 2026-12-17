use crate::{
    channel::Sender,
    graph::{
        AnySource, AnySubscriber, ReactiveNode, SourceSet, Subscriber,
        ToAnySubscriber,
    },
};
use or_poisoned::OrPoisoned;
use std::{
    cell::RefCell,
    sync::{Arc, RwLock, Weak},
    thread::{self, ThreadId},
};

/// Handles internal subscription logic for effects.
#[derive(Debug)]
pub struct EffectInner {
    pub(crate) dirty: bool,
    local: Option<LocalEffect>,
    pub(crate) observer: Sender,
    pub(crate) sources: SourceSet,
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

#[derive(Debug)]
struct LocalEffect {
    thread: ThreadId,
    depth: usize,
    effect: Weak<RwLock<EffectInner>>,
    pending: bool,
}

type Pending = Vec<(usize, Weak<RwLock<EffectInner>>)>;

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

impl EffectInner {
    pub(super) fn new(
        observer: Sender,
        dirty: bool,
        depth: Option<usize>,
    ) -> Arc<RwLock<Self>> {
        Arc::new_cyclic(|weak| {
            RwLock::new(Self {
                observer,
                dirty,
                sources: SourceSet::new(),
                local: depth.map(|depth| LocalEffect {
                    thread: thread::current().id(),
                    depth,
                    effect: weak.clone(),
                    pending: false,
                }),
            })
        })
    }

    fn notify(&mut self) {
        if let Some(local) = &mut self.local
            && local.thread == thread::current().id()
        {
            if local.pending {
                return;
            }
            let _ = PENDING.try_with(|slot| {
                if let Some(effects) = slot.borrow_mut().as_mut() {
                    effects.push((local.depth, local.effect.clone()));
                    local.pending = true;
                }
            });
            if local.pending {
                return;
            }
        }
        self.observer.notify();
    }
}

// A write may reach the same effect through several triggers and memos.
// Finish propagating before waking local effects. Nested writes share the
// outer collection, which is taken out of TLS before calling any wakers.
#[doc(hidden)]
pub fn batch_local_effects<T>(f: impl FnOnce() -> T) -> T {
    struct Flush;
    impl Drop for Flush {
        fn drop(&mut self) {
            let mut effects = PENDING.with(RefCell::take).unwrap();
            effects.sort_by_key(|(depth, _)| *depth);
            for (_, weak) in effects {
                if let Some(effect) = weak.upgrade() {
                    let mut effect = effect.write().or_poisoned();
                    if let Some(local) = &mut effect.local {
                        local.pending = false;
                    }
                    effect.observer.notify();
                }
            }
        }
    }

    let _flush = PENDING.try_with(|slot| {
        let mut pending = slot.borrow_mut();
        if pending.is_none() {
            *pending = Some(Vec::new());
            Some(Flush)
        } else {
            None
        }
    });
    f()
}
