use crate::{
    graph::{
        AnySource, AnySubscriber, Observer, ReactiveNode, Source, SourceSet,
        Subscriber, SubscriberSet, WithObserver,
    },
    owner::{Owner, Storage, StorageAccess},
};
use or_poisoned::OrPoisoned;
use std::{
    fmt::Debug,
    sync::{Arc, RwLock, RwLockWriteGuard, Weak},
};

/// codegen optimisation: this is not generic over the type of the value
pub struct MemoInner {
    /// Recomputes the value, and returns whether it has changed.
    run: Box<dyn Fn(&MemoInner) -> bool + Send + Sync>,
    pub(crate) owner: Owner,
    pub(crate) reactivity: RwLock<MemoInnerReactivity>,
}

/// The current state of a memo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemoState {
    /// The value is up to date.
    Clean,
    /// A source may have changed; check sources before using the value.
    Check,
    /// A source has definitely changed; recompute before using the value.
    Dirty,
    /// Checking whether any source has changed. The value is present.
    Checking,
    /// Recomputing the value. The value has been taken to pass to the memo function.
    Running,
    /// Recomputing the value, and has been marked "check" since it began recomputing.
    /// After running, the memo will be marked `Check`.
    RunningCheck,
    /// Recomputing the value, and has been marked "dirty" since it began recomputing.
    /// After running, the memo will be marked `Dirty`.
    RunningDirty,
}

impl MemoState {
    fn is_running(self) -> bool {
        matches!(
            self,
            MemoState::Running
                | MemoState::RunningCheck
                | MemoState::RunningDirty
        )
    }
}

pub(crate) struct MemoInnerReactivity {
    pub(crate) state: MemoState,
    pub(crate) sources: SourceSet,
    pub(crate) subscribers: SubscriberSet,
    pub(crate) any_subscriber: AnySubscriber,
}

impl Debug for MemoInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoInner").finish_non_exhaustive()
    }
}

impl MemoInner {
    #[allow(clippy::type_complexity)]
    pub fn new<T: 'static, S: Storage<T>>(
        value: Arc<RwLock<Option<S::Wrapped>>>,
        fun: Arc<dyn Fn(Option<T>) -> (T, bool) + Send + Sync>,
    ) -> Arc<Self> {
        /// codegen optimisation:
        fn inner(
            run: Box<dyn Fn(&MemoInner) -> bool + Send + Sync>,
        ) -> Arc<MemoInner> {
            Arc::new_cyclic(|weak| MemoInner {
                run,
                owner: Owner::new(),
                reactivity: RwLock::new(MemoInnerReactivity {
                    state: MemoState::Dirty,
                    sources: Default::default(),
                    subscribers: SubscriberSet::new(),
                    any_subscriber: AnySubscriber(
                        weak.as_ptr() as usize,
                        Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
                    ),
                }),
            })
        }

        inner(Box::new(move |this| {
            // No deadlock risk, because we only hold the value lock.
            let old_value = value.write().or_poisoned().take();

            let any_subscriber = this.start_run();
            let (new_value, changed) = this.owner.with_cleanup(|| {
                any_subscriber.with_observer(|| {
                    fun(old_value.map(StorageAccess::into_taken))
                })
            });

            // Two locks are acquired, so order matters.
            let reactivity_lock = this.reactivity.write().or_poisoned();
            {
                // Safety: Can block endlessly if the user is has a ReadGuard on the value
                let mut value_lock = value.write().or_poisoned();
                *value_lock = Some(S::wrap(new_value));
            }
            Self::finish_run(changed, reactivity_lock);

            changed
        }))
    }

    fn start_run(&self) -> AnySubscriber {
        let any_subscriber = {
            let mut lock = self.reactivity.write().or_poisoned();

            if !lock.state.is_running() {
                lock.state = MemoState::Running;
            }
            lock.any_subscriber.clone()
        };
        any_subscriber.clear_sources(&any_subscriber);
        any_subscriber
    }

    fn finish_run(
        changed: bool,
        mut reactivity_lock: RwLockWriteGuard<'_, MemoInnerReactivity>,
    ) {
        reactivity_lock.state = match reactivity_lock.state {
            MemoState::Running => MemoState::Clean,
            MemoState::RunningCheck => MemoState::Check,
            MemoState::RunningDirty => MemoState::Dirty,
            other => other,
        };

        if changed {
            let subs = reactivity_lock.subscribers.clone();
            drop(reactivity_lock);
            for sub in subs {
                // don't trigger reruns of effects/memos
                // basically: if one of the observers has triggered this memo to
                // run, it doesn't need to be re-triggered because of this change
                if !Observer::is(&sub) {
                    sub.mark_dirty();
                }
            }
        }
    }
}

impl ReactiveNode for MemoInner {
    fn mark_dirty(&self) {
        let subs = {
            let mut lock = self.reactivity.write().or_poisoned();
            lock.state = if lock.state.is_running() {
                MemoState::RunningDirty
            } else {
                MemoState::Dirty
            };
            lock.subscribers.clone()
        };

        for sub in subs {
            sub.mark_check();
        }
    }

    fn mark_check(&self) {
        /// codegen optimisation:
        fn inner(reactivity: &RwLock<MemoInnerReactivity>) {
            let subs = {
                let mut lock = reactivity.write().or_poisoned();
                lock.state = match lock.state {
                    MemoState::Running | MemoState::RunningCheck => {
                        MemoState::RunningCheck
                    }
                    MemoState::RunningDirty => MemoState::RunningDirty,
                    MemoState::Dirty => MemoState::Dirty,
                    MemoState::Clean
                    | MemoState::Check
                    | MemoState::Checking => MemoState::Check,
                };
                lock.subscribers.clone()
            };

            for sub in subs {
                sub.mark_check();
            }
        }
        inner(&self.reactivity);
    }

    fn mark_subscribers_check(&self) {
        let subs = self.reactivity.read().or_poisoned().subscribers.clone();
        for sub in subs {
            sub.mark_check();
        }
    }

    fn update_if_necessary(&self) -> bool {
        /// codegen optimisation:
        fn needs_update(reactivity: &RwLock<MemoInnerReactivity>) -> bool {
            let (sources, subscriber) = {
                let mut inner = reactivity.write().or_poisoned();
                match inner.state {
                    MemoState::Clean => return false,
                    // While another thread is running, the value is absent,
                    // so this thread has to run too.
                    MemoState::Dirty
                    | MemoState::Running
                    | MemoState::RunningCheck
                    | MemoState::RunningDirty => return true,
                    MemoState::Check | MemoState::Checking => {
                        inner.state = MemoState::Checking;
                        (inner.sources.clone(), inner.any_subscriber.clone())
                    }
                }
            };
            let changed = subscriber.with_observer(|| {
                (&sources).into_iter().any(|source| {
                    source.update_if_necessary()
                        || reactivity.read().or_poisoned().state
                            == MemoState::Dirty
                })
            });
            if !changed {
                // No source changed. Only mark clean if no mark arrived
                // during the check; otherwise leave it for the next read.
                let mut inner = reactivity.write().or_poisoned();
                if inner.state == MemoState::Checking {
                    inner.state = MemoState::Clean;
                }
            }
            changed
        }

        if needs_update(&self.reactivity) {
            (self.run)(self)
        } else {
            false
        }
    }
}

impl Source for MemoInner {
    fn add_subscriber(&self, subscriber: AnySubscriber) {
        let mut lock = self.reactivity.write().or_poisoned();
        lock.subscribers.subscribe(subscriber);
    }

    fn remove_subscriber(&self, subscriber: &AnySubscriber) {
        self.reactivity
            .write()
            .or_poisoned()
            .subscribers
            .unsubscribe(subscriber);
    }

    fn clear_subscribers(&self) {
        self.reactivity.write().or_poisoned().subscribers.take();
    }
}

impl Subscriber for MemoInner {
    fn add_source(&self, source: AnySource) {
        self.reactivity.write().or_poisoned().sources.insert(source);
    }

    fn clear_sources(&self, subscriber: &AnySubscriber) {
        self.reactivity
            .write()
            .or_poisoned()
            .sources
            .clear_sources(subscriber);
    }
}
