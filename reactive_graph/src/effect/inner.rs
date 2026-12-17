use crate::{
    channel::Sender,
    graph::{
        AnySource, AnySubscriber, ReactiveNode, SourceSet, Subscriber,
        ToAnySubscriber,
    },
};
use indexmap::IndexMap;
use or_poisoned::OrPoisoned;
use rustc_hash::FxHasher;
use std::{
    cell::RefCell,
    hash::BuildHasherDefault,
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
}

// The weak reference keeps the allocation address unique until the batch
// is dropped. Deduplication ends with the batch, even if a waker panics.
type Pending = IndexMap<
    usize,
    (usize, Weak<RwLock<EffectInner>>),
    BuildHasherDefault<FxHasher>,
>;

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
                }),
            })
        })
    }

    fn notify(&mut self) {
        if let Some(local) = &self.local
            && local.thread == thread::current().id()
            && PENDING
                .try_with(|slot| {
                    let mut slot = slot.borrow_mut();
                    let Some(effects) = slot.as_mut() else {
                        return false;
                    };
                    effects
                        .entry(local.effect.as_ptr() as usize)
                        .or_insert_with(|| (local.depth, local.effect.clone()));
                    true
                })
                .unwrap_or(false)
        {
            return;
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
            effects.sort_by(|_, a, _, b| a.0.cmp(&b.0));
            for (_, weak) in effects.into_values() {
                if let Some(effect) = weak.upgrade() {
                    effect.write().or_poisoned().observer.notify();
                }
            }
        }
    }

    let _flush = PENDING.try_with(|slot| {
        let mut pending = slot.borrow_mut();
        if pending.is_none() {
            *pending = Some(Pending::default());
            Some(Flush)
        } else {
            None
        }
    });
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::channel;
    use futures::{FutureExt, Stream, StreamExt};
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        pin::Pin,
        task::{Context, Wake, Waker},
    };

    #[test]
    fn interrupted_flush_does_not_suppress_later_notifications() {
        struct PanicOnWake;
        impl Wake for PanicOnWake {
            fn wake(self: Arc<Self>) {
                panic!("interrupted flush");
            }
        }
        let (sender, mut first_rx) = channel();
        let first = EffectInner::new(sender, false, Some(0));
        let (sender, mut second_rx) = channel();
        let second = EffectInner::new(sender, false, Some(1));
        let waker = Waker::from(Arc::new(PanicOnWake));
        let mut cx = Context::from_waker(&waker);
        assert!(Pin::new(&mut first_rx).poll_next(&mut cx).is_pending());
        let result = catch_unwind(AssertUnwindSafe(|| {
            batch_local_effects(|| {
                first.mark_dirty();
                second.mark_dirty();
            });
        }));
        assert!(result.is_err());
        batch_local_effects(|| second.mark_dirty());
        assert_eq!(second_rx.next().now_or_never(), Some(Some(())));
    }
}
