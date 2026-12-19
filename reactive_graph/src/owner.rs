//! The reactive ownership model, which manages effect cancellation, cleanups, and arena allocation.

use crate::graph::{AnySubscriber, ReactiveNode};
#[cfg(feature = "hydration")]
use hydration_context::{
    SerializedDataId, SerializedDataIdScope, SharedContext,
};
use or_poisoned::OrPoisoned;
use rustc_hash::FxHashMap;
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    fmt::Debug,
    mem,
    sync::{Arc, RwLock, Weak},
};

mod arc_stored_value;
mod arena;
mod arena_item;
mod context;
mod storage;
mod stored_value;
use self::arena::Arena;
pub use arc_stored_value::ArcStoredValue;
#[cfg(feature = "sandboxed-arenas")]
use arena::ArenaMap;
use arena::NodeId;
#[cfg(feature = "sandboxed-arenas")]
use arena::sandboxed::RestoreArena;
#[cfg(feature = "sandboxed-arenas")]
pub use arena::sandboxed::Sandboxed;
pub use arena_item::*;
pub use context::*;
pub use storage::*;
pub use stored_value::{FromLocal, StoredValue};

/// A reactive owner, which manages
/// 1) the cancellation of [`Effect`](crate::effect::Effect)s,
/// 2) providing and accessing environment data via [`provide_context`] and [`use_context`],
/// 3) running cleanup functions defined via [`Owner::on_cleanup`], and
/// 4) an arena storage system to provide `Copy` handles via [`ArenaItem`], which is what allows
///    types like [`RwSignal`](crate::signal::RwSignal), [`Memo`](crate::computed::Memo), and so on to be `Copy`.
///
/// Every effect and computed reactive value has an associated `Owner`. While it is running, this
/// is marked as the current `Owner`. Whenever it re-runs, this `Owner` is cleared by calling
/// [`Owner::with_cleanup`]. This runs cleanup functions, cancels any [`Effect`](crate::effect::Effect)s created during the
/// last run, drops signals stored in the arena, and so on, because those effects and signals will
/// be re-created as needed during the next run.
///
/// When the owner is ultimately dropped, it will clean up its owned resources in the same way.
///
/// The "current owner" is set on the thread-local basis: whenever one of these reactive nodes is
/// running, it will set the current owner on its thread with [`Owner::with`] or [`Owner::set`],
/// allowing other reactive nodes implicitly to access the fact that it is currently the owner.
///
/// For a longer discussion of the ownership model, [see
/// here](https://book.leptos.dev/appendix_life_cycle.html).
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Owner {
    pub(crate) inner: Arc<RwLock<OwnerInner>>,
    #[cfg(feature = "hydration")]
    pub(crate) shared_context: Option<Arc<dyn SharedContext + Send + Sync>>,
}

impl Owner {
    /// Creates a [`WeakOwner`] reference to this owner that does not prevent cleanup.
    pub fn downgrade(&self) -> WeakOwner {
        WeakOwner {
            inner: Arc::downgrade(&self.inner),
            #[cfg(feature = "hydration")]
            shared_context: self.shared_context.as_ref().map(Arc::downgrade),
        }
    }
}

/// A weak reference to an [`Owner`] that does not prevent cleanup.
///
/// This is useful for capturing an owner reference without creating reference
/// cycles that would prevent the owner from being dropped and cleaned up.
#[derive(Clone, Debug)]
pub struct WeakOwner {
    inner: Weak<RwLock<OwnerInner>>,
    #[cfg(feature = "hydration")]
    shared_context: Option<Weak<dyn SharedContext + Send + Sync>>,
}

impl WeakOwner {
    /// Attempts to upgrade this weak reference to a strong [`Owner`].
    ///
    /// Returns `None` if the owner has already been dropped.
    pub fn upgrade(&self) -> Option<Owner> {
        self.inner.upgrade().map(|inner| {
            #[cfg(feature = "hydration")]
            let shared_context =
                self.shared_context.as_ref().and_then(|sc| sc.upgrade());
            Owner {
                inner,
                #[cfg(feature = "hydration")]
                shared_context,
            }
        })
    }
}

impl PartialEq for Owner {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

thread_local! {
    static OWNER: RefCell<Option<WeakOwner>> = Default::default();
    static PREVIOUS_RUN: RefCell<Option<Owner>> = const { RefCell::new(None) };
}

impl Owner {
    /// Returns a unique identifier for this owner, which can be used to identify it for debugging
    /// purposes.
    ///
    /// Intended for debugging only; this is not guaranteed to be stable between runs.
    pub fn debug_id(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Returns the list of parents, grandparents, and ancestors, with values corresponding to
    /// [`Owner::debug_id`] for each.
    ///
    /// Intended for debugging only; this is not guaranteed to be stable between runs.
    pub fn ancestry(&self) -> Vec<usize> {
        let mut ancestors = Vec::new();
        let mut curr_parent = self
            .inner
            .read()
            .or_poisoned()
            .parent
            .as_ref()
            .and_then(|n| n.upgrade());
        while let Some(parent) = curr_parent {
            ancestors.push(Arc::as_ptr(&parent) as usize);
            curr_parent = parent
                .read()
                .or_poisoned()
                .parent
                .as_ref()
                .and_then(|n| n.upgrade());
        }
        ancestors
    }

    /// Creates a new `Owner` and registers it as a child of the current `Owner`, if there is one.
    pub fn new() -> Self {
        #[cfg(not(feature = "hydration"))]
        let parent = OWNER.with(|o| {
            o.borrow()
                .as_ref()
                .and_then(|o| o.upgrade())
                .map(|o| Arc::downgrade(&o.inner))
        });
        #[cfg(feature = "hydration")]
        let (parent, shared_context) = OWNER
            .with(|o| {
                o.borrow().as_ref().and_then(|o| o.upgrade()).map(|o| {
                    (Some(Arc::downgrade(&o.inner)), o.shared_context.clone())
                })
            })
            .unwrap_or((None, None));
        let this = Self {
            inner: Arc::new(RwLock::new(OwnerInner {
                parent: parent.clone(),
                nodes: Default::default(),
                contexts: Default::default(),
                cleanups: Default::default(),
                children: Default::default(),
                #[cfg(feature = "sandboxed-arenas")]
                arena: parent
                    .as_ref()
                    .and_then(|parent| parent.upgrade())
                    .map(|parent| parent.read().or_poisoned().arena.clone())
                    .unwrap_or_default(),
                paused: false,
                effects: Default::default(),
            })),
            #[cfg(feature = "hydration")]
            shared_context,
        };
        if let Some(parent) = parent.and_then(|n| n.upgrade()) {
            parent.write().or_poisoned().push_child(&this.inner);
        }
        this
    }

    /// Creates a new "root" context with the given [`SharedContext`], which allows sharing data
    /// between the server and client.
    ///
    /// Only one `SharedContext` needs to be created per request, and will be automatically shared
    /// by any other `Owner`s created under this one.
    #[cfg(feature = "hydration")]
    #[track_caller]
    pub fn new_root(
        shared_context: Option<Arc<dyn SharedContext + Send + Sync>>,
    ) -> Self {
        let this = Self {
            inner: Arc::new(RwLock::new(OwnerInner {
                parent: None,
                nodes: Default::default(),
                contexts: Default::default(),
                cleanups: Default::default(),
                children: Default::default(),
                #[cfg(feature = "sandboxed-arenas")]
                arena: Default::default(),
                paused: false,
                effects: Default::default(),
            })),
            #[cfg(feature = "hydration")]
            shared_context,
        };
        this.set();
        this
    }

    /// Returns the parent of this `Owner`, if any.
    ///
    /// None when:
    /// - This is a root owner
    /// - The parent has been dropped
    pub fn parent(&self) -> Option<Owner> {
        self.inner
            .read()
            .or_poisoned()
            .parent
            .as_ref()
            .and_then(|p| p.upgrade())
            .map(|inner| Owner {
                inner,
                #[cfg(feature = "hydration")]
                shared_context: self.shared_context.clone(),
            })
    }

    /// Creates a new `Owner` that is the child of the current `Owner`, if any.
    pub fn child(&self) -> Self {
        let parent = Some(Arc::downgrade(&self.inner));
        let mut inner = self.inner.write().or_poisoned();
        #[cfg(feature = "sandboxed-arenas")]
        let arena = inner.arena.clone();
        let paused = inner.paused;
        let child = Self {
            inner: Arc::new(RwLock::new(OwnerInner {
                parent,
                nodes: Default::default(),
                contexts: Default::default(),
                cleanups: Default::default(),
                children: Default::default(),
                #[cfg(feature = "sandboxed-arenas")]
                arena,
                paused,
                effects: Default::default(),
            })),
            #[cfg(feature = "hydration")]
            shared_context: self.shared_context.clone(),
        };
        inner.push_child(&child.inner);
        child
    }

    /// Sets this as the current `Owner`.
    pub fn set(&self) {
        OWNER.with_borrow_mut(|owner| *owner = Some(self.downgrade()));
        #[cfg(feature = "sandboxed-arenas")]
        Arena::set(&self.inner.read().or_poisoned().arena);
    }

    /// Runs the given function with this as the current `Owner`.
    pub fn with<T>(&self, fun: impl FnOnce() -> T) -> T {
        let _restore = RestoreOwner::install(self);
        fun()
    }

    /// Cleans up this owner, the given function with this as the current `Owner`.
    pub fn with_cleanup<T>(&self, fun: impl FnOnce() -> T) -> T {
        self.cleanup();
        self.with(fun)
    }

    /// Runs the given function with this `Owner`, then replaces all values currently owned
    /// by it.
    ///
    /// Like [`Owner::with_cleanup`], this first runs the cleanup functions registered with
    /// [`Owner::on_cleanup`]. Unlike it, the arena-allocated values and children created by the
    /// earlier run are only cleaned up after `fun` returns.
    pub(crate) fn with_deferred_cleanup<T>(
        &self,
        fun: impl FnOnce() -> T,
    ) -> T {
        let previous = self.take_previous_run();
        PreviousRun::install(previous, || self.with(fun))
    }

    fn take_previous_run(&self) -> Option<Owner> {
        let (cleanups, nodes, children) = {
            let mut lock = self.inner.write().or_poisoned();
            (
                mem::take(&mut lock.cleanups),
                mem::take(&mut lock.nodes),
                mem::take(&mut lock.children),
            )
        };
        if !cleanups.is_empty() {
            #[cfg(feature = "sandboxed-arenas")]
            let arena = self.inner.read().or_poisoned().arena.clone();
            #[cfg(feature = "sandboxed-arenas")]
            let _restore = RestoreArena::try_install(&arena);
            for cleanup in cleanups {
                cleanup();
            }
        }
        if nodes.is_empty() && children.is_empty() {
            return None;
        }

        let inner = self.inner.read().or_poisoned();
        Some(Owner {
            inner: Arc::new(RwLock::new(OwnerInner {
                parent: Some(Arc::downgrade(&self.inner)),
                nodes,
                contexts: Default::default(),
                cleanups: Default::default(),
                children,
                #[cfg(feature = "sandboxed-arenas")]
                arena: inner.arena.clone(),
                paused: inner.paused,
                effects: Default::default(),
            })),
            #[cfg(feature = "hydration")]
            shared_context: self.shared_context.clone(),
        })
    }

    /// Cleans up this owner in the following order:
    /// 1) Runs `cleanup` on all children,
    /// 2) Runs all cleanup functions registered with [`Owner::on_cleanup`],
    /// 3) Drops the values of any arena-allocated [`ArenaItem`]s.
    pub fn cleanup(&self) {
        self.inner.cleanup();
    }

    /// Registers a function to be run the next time the current owner is cleaned up.
    ///
    /// Because the ownership model is associated with reactive nodes, each "decision point" in an
    /// application tends to have a separate `Owner`: as a result, these cleanup functions often
    /// fill the same need as an "on unmount" function in other UI approaches, etc.
    pub fn on_cleanup(fun: impl FnOnce() + Send + Sync + 'static) {
        if let Some(owner) = Owner::current() {
            let mut inner = owner.inner.write().or_poisoned();
            inner.cleanups.push(Box::new(fun));
        }
    }

    fn register(&self, node: NodeId) {
        let mut inner = self.inner.write().or_poisoned();
        // When the node list is about to grow its allocation, drop the ids
        // whose arena entries have already been disposed. `ArenaItem::dispose`
        // removes the arena entry but cannot reach back into the owner, so
        // without this a long-lived owner that allocates and disposes many
        // values would accumulate dead ids unboundedly. Pruning only at a
        // reallocation boundary keeps this amortized O(1) and bounds `nodes` to
        // roughly the live set.
        if !inner.nodes.is_empty()
            && inner.nodes.len() == inner.nodes.capacity()
        {
            #[cfg(not(feature = "sandboxed-arenas"))]
            Arena::with(|arena| {
                inner.nodes.retain(|n| arena.contains_key(*n));
            });
            #[cfg(feature = "sandboxed-arenas")]
            {
                let arena = Arc::clone(&inner.arena);
                let arena = arena.read().or_poisoned();
                inner.nodes.retain(|n| arena.contains_key(*n));
            }
        }
        inner.nodes.push(node);
    }

    /// Returns the current `Owner`, if any.
    pub fn current() -> Option<Owner> {
        OWNER.with(|o| o.borrow().as_ref().and_then(|n| n.upgrade()))
    }

    /// Returns the [`SharedContext`] associated with this owner, if any.
    #[cfg(feature = "hydration")]
    pub fn shared_context(
        &self,
    ) -> Option<Arc<dyn SharedContext + Send + Sync>> {
        self.shared_context.clone()
    }

    /// Removes this from its state as the thread-local owner and drops it.
    /// If there are other holders of this owner, it may not cleanup, if always cleaning up is required,
    /// see [`Owner::unset_with_forced_cleanup`].
    pub fn unset(self) {
        OWNER.with_borrow_mut(|owner| {
            if owner.as_ref().and_then(|n| n.upgrade()) == Some(self) {
                mem::take(owner);
            }
        })
    }

    /// Removes this from its state as the thread-local owner and drops it.
    /// Unlike [`Owner::unset`], this will always run cleanup on this owner,
    /// even if there are other holders of this owner.
    pub fn unset_with_forced_cleanup(self) {
        OWNER.with_borrow_mut(|owner| {
            if owner
                .as_ref()
                .and_then(|n| n.upgrade())
                .map(|o| o == self)
                .unwrap_or(false)
            {
                mem::take(owner);
            }
        });
        self.cleanup();
    }

    /// Returns the current [`SharedContext`], if any.
    #[cfg(feature = "hydration")]
    pub fn current_shared_context()
    -> Option<Arc<dyn SharedContext + Send + Sync>> {
        OWNER.with(|o| {
            o.borrow()
                .as_ref()
                .and_then(|o| o.upgrade())
                .and_then(|current| current.shared_context.clone())
        })
    }

    /// Returns the next [`SerializedDataId`] from the given [`SharedContext`].
    ///
    /// If a [`SerializedDataIdScope`] has been provided via context (for example, by a
    /// `<Suspense/>` boundary), the ID will be allocated from that scope.
    #[cfg(feature = "hydration")]
    pub fn next_serialized_data_id(
        shared_context: &(dyn SharedContext + Send + Sync),
    ) -> SerializedDataId {
        if shared_context.get_is_hydrating()
            && let Some(scope) = use_context::<SerializedDataIdScope>()
        {
            scope.next_id()
        } else {
            shared_context.next_id()
        }
    }

    /// Runs the given function, after indicating that the current [`SharedContext`] should be
    /// prepared to handle any data created in the function.
    #[cfg(feature = "hydration")]
    pub fn with_hydration<T>(fun: impl FnOnce() -> T + 'static) -> T {
        fn inner<T>(fun: Box<dyn FnOnce() -> T>) -> T {
            provide_context(IsHydrating(true));

            let sc = OWNER.with_borrow(|o| {
                o.as_ref()
                    .and_then(|o| o.upgrade())
                    .and_then(|current| current.shared_context.clone())
            });
            match sc {
                None => fun(),
                Some(sc) => {
                    let prev = sc.get_is_hydrating();
                    sc.set_is_hydrating(true);
                    let value = fun();
                    sc.set_is_hydrating(prev);
                    value
                }
            }
        }

        inner(Box::new(fun))
    }

    /// Runs the given function, after indicating that the current [`SharedContext`] should /// not handle data created in this function.
    #[cfg(feature = "hydration")]
    pub fn with_no_hydration<T>(fun: impl FnOnce() -> T + 'static) -> T {
        fn inner<T>(fun: Box<dyn FnOnce() -> T>) -> T {
            provide_context(IsHydrating(false));

            let sc = OWNER.with_borrow(|o| {
                o.as_ref()
                    .and_then(|o| o.upgrade())
                    .and_then(|current| current.shared_context.clone())
            });
            match sc {
                None => fun(),
                Some(sc) => {
                    let prev = sc.get_is_hydrating();
                    sc.set_is_hydrating(false);
                    let value = fun();
                    sc.set_is_hydrating(prev);
                    value
                }
            }
        }

        inner(Box::new(fun))
    }

    /// Pauses the execution of side effects for this owner, and any of its descendants.
    ///
    /// If this owner is the owner for an [`Effect`](crate::effect::Effect) or [`RenderEffect`](crate::effect::RenderEffect), this effect will not run until [`Owner::resume`] is called. All children of this effects are also paused.
    ///
    /// Any notifications will be ignored; effects that are notified will paused will not run when
    /// resumed, until they are notified again by a source after being resumed.
    pub fn pause(&self) {
        let mut stack = Vec::with_capacity(16);
        stack.push(Arc::downgrade(&self.inner));
        while let Some(curr) = stack.pop() {
            if let Some(curr) = curr.upgrade() {
                let mut curr = curr.write().or_poisoned();
                curr.paused = true;
                stack.extend(curr.children.iter().map(Weak::clone));
            }
        }
    }

    /// Whether this owner has been paused by [`Owner::pause`].
    pub fn paused(&self) -> bool {
        self.inner.read().or_poisoned().paused
    }

    /// Resumes side effects that have been paused by [`Owner::pause`].
    ///
    /// All children will also be resumed.
    ///
    /// This will *not* cause side effects that were notified while paused to run, until they are
    /// notified again by a source after being resumed.
    pub fn resume(&self) {
        let mut stack = Vec::with_capacity(16);
        stack.push(Arc::downgrade(&self.inner));
        while let Some(curr) = stack.pop() {
            if let Some(curr) = curr.upgrade() {
                let mut curr = curr.write().or_poisoned();
                curr.paused = false;
                stack.extend(curr.children.iter().map(Weak::clone));
            }
        }
    }
}

/// RAII guard for [`Owner::with`]: installs an owner (and, with
/// `sandboxed-arenas`, its arena) and restores the previous ones on drop, also
/// when the callback panics. It is not generic, so this code is compiled once
/// rather than for every `T` of `Owner::with`.
struct RestoreOwner {
    prev: Option<WeakOwner>,
    #[cfg(feature = "sandboxed-arenas")]
    _arena: RestoreArena,
}

impl RestoreOwner {
    fn install(owner: &Owner) -> Self {
        // The arena guard comes first: if a later step panics, it still
        // restores the arena.
        #[cfg(feature = "sandboxed-arenas")]
        let arena = RestoreArena::install(Some(
            &owner.inner.read().or_poisoned().arena,
        ));
        let prev = OWNER.with_borrow_mut(|o| o.replace(owner.downgrade()));
        Self {
            prev,
            #[cfg(feature = "sandboxed-arenas")]
            _arena: arena,
        }
    }
}

impl Drop for RestoreOwner {
    fn drop(&mut self) {
        OWNER.with_borrow_mut(|o| *o = self.prev.take());
    }
}

#[doc(hidden)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct IsHydrating(pub bool);

/// The reactive values previously owned by an [`Owner`].
#[must_use]
#[derive(Debug, Clone)]
pub struct PreviousRun(Owner);

impl PreviousRun {
    /// Keeps alive values from the owner in the last [`PreviousRun::install`] call.
    pub fn keep() -> Option<Self> {
        PREVIOUS_RUN.with_borrow(|previous| previous.clone().map(PreviousRun))
    }

    /// Runs `fun`, which replaces the view built from these values, and then releases them.
    pub fn replace_with<T>(self, fun: impl FnOnce() -> T) -> T {
        Self::install(Some(self.0), fun)
    }

    fn install<T>(previous: Option<Owner>, fun: impl FnOnce() -> T) -> T {
        struct Restore(Option<Owner>);

        impl Drop for Restore {
            fn drop(&mut self) {
                let outer = self.0.take();
                // drop the released values after the borrow ends, as cleaning them up can run
                // arbitrary code
                let _released = PREVIOUS_RUN.replace(outer);
            }
        }

        let _restore = Restore(PREVIOUS_RUN.replace(previous));
        fun()
    }
}

/// Registers a function to be run the next time the current owner is cleaned up.
///
/// Because the ownership model is associated with reactive nodes, each "decision point" in an
/// application tends to have a separate `Owner`: as a result, these cleanup functions often
/// fill the same need as an "on unmount" function in other UI approaches, etc.
///
/// This is an alias for [`Owner::on_cleanup`].
pub fn on_cleanup(fun: impl FnOnce() + Send + Sync + 'static) {
    Owner::on_cleanup(fun)
}

#[derive(Default)]
pub(crate) struct OwnerInner {
    pub parent: Option<Weak<RwLock<OwnerInner>>>,
    nodes: Vec<NodeId>,
    pub contexts: FxHashMap<TypeId, Box<dyn Any + Send + Sync>>,
    pub cleanups: Vec<Box<dyn FnOnce() + Send + Sync>>,
    pub children: Vec<Weak<RwLock<OwnerInner>>>,
    #[cfg(feature = "sandboxed-arenas")]
    arena: Arc<RwLock<ArenaMap>>,
    paused: bool,
    effects: PendingEffects,
}

#[derive(Default)]
struct PendingEffects {
    // whether this owner's effect is pending
    pending: bool,
    // whether this owner's effect is running
    running: bool,
    // how many pending and running effects this owner's children have
    pending_children: usize,
    // effects below this owner waiting until it and its children are done
    waiting: Vec<AnySubscriber>,
}

impl PendingEffects {
    fn blocks(&self, check_children: bool) -> bool {
        self.pending
            || self.running
            || (check_children && self.pending_children > 0)
    }
}

/// Held while an effect runs, and then notifies the effects that are
/// waiting for it.
pub(crate) struct EffectRun(Arc<RwLock<OwnerInner>>);

impl Drop for EffectRun {
    fn drop(&mut self) {
        clear_effect(&self.0, |effects| &mut effects.running);
    }
}

impl Owner {
    /// Marks this owner's effect pending.
    pub(crate) fn set_effect_pending(&self) {
        let parent = {
            let mut lock = self.inner.write().or_poisoned();
            if mem::replace(&mut lock.effects.pending, true) {
                return;
            }
            lock.parent.as_ref().and_then(Weak::upgrade)
        };
        if let Some(parent) = parent {
            parent.write().or_poisoned().effects.pending_children += 1;
        }
    }

    /// Returns `None` if there is a pending effect that might dispose this owner's effect.
    /// If that's the case, `subscriber` will be notified again once that effect has run.
    ///
    /// Effect A can dispose Effect B if A's owner is an ancestor of B's owner.
    pub(crate) fn effect_ready(
        &self,
        subscriber: &AnySubscriber,
    ) -> Option<EffectRun> {
        let mut next = self.inner.read().or_poisoned().parent.clone();
        // the parent's pending children include this effect
        let mut check_children = false;
        while let Some(owner) = next.as_ref().and_then(Weak::upgrade) {
            let lock = owner.read().or_poisoned();
            if !lock.effects.blocks(check_children) {
                next = lock.parent.clone();
                check_children = true;
                continue;
            }
            drop(lock);
            let mut lock = owner.write().or_poisoned();
            if lock.effects.blocks(check_children) {
                if !lock.effects.waiting.contains(subscriber) {
                    lock.effects.waiting.push(subscriber.clone());
                }
                return None;
            }
            next = lock.parent.clone();
            check_children = true;
        }
        let parent = {
            let mut lock = self.inner.write().or_poisoned();
            lock.effects.running = true;
            if mem::take(&mut lock.effects.pending) {
                None
            } else {
                lock.parent.as_ref().and_then(Weak::upgrade)
            }
        };
        if let Some(parent) = parent {
            parent.write().or_poisoned().effects.pending_children += 1;
        }
        Some(EffectRun(Arc::clone(&self.inner)))
    }

    /// Called when the effect this owner belongs to is disposed.
    pub(crate) fn effect_disposed(&self) {
        clear_effect(&self.inner, |effects| &mut effects.pending);
    }
}

fn clear_effect(
    owner: &RwLock<OwnerInner>,
    flag: impl FnOnce(&mut PendingEffects) -> &mut bool,
) {
    let parent = {
        let mut lock = owner.write().or_poisoned();
        if !mem::take(flag(&mut lock.effects)) {
            return;
        }
        lock.parent.as_ref().and_then(Weak::upgrade)
    };
    if let Some(parent) = parent {
        let mut lock = parent.write().or_poisoned();
        lock.effects.pending_children =
            lock.effects.pending_children.saturating_sub(1);
        drop(lock);
        wake_waiting(&parent, true);
    }
    wake_waiting(owner, false);
}

fn wake_waiting(owner: &RwLock<OwnerInner>, check_children: bool) {
    let waiting = {
        let mut lock = owner.write().or_poisoned();
        if lock.effects.blocks(check_children) {
            return;
        }
        mem::take(&mut lock.effects.waiting)
    };
    for subscriber in waiting {
        subscriber.mark_check();
    }
}

impl OwnerInner {
    fn push_child(&mut self, child: &Arc<RwLock<OwnerInner>>) {
        // Prune dead `Weak`s when `children` would reallocate: a long-lived
        // parent, such as a `<For>` whose rows come from `Owner::new`, would
        // otherwise accumulate them and walk them on cleanup. Reserving room
        // for the live children makes the next scan wait at least that many
        // pushes, so this stays amortized O(1) even when few die in between.
        if !self.children.is_empty()
            && self.children.len() == self.children.capacity()
        {
            self.children.retain(|child| child.strong_count() > 0);
            self.children.reserve(self.children.len());
        }
        self.children.push(Arc::downgrade(child));
    }
}

impl Debug for OwnerInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnerInner")
            .field("parent", &self.parent)
            .field("nodes", &self.nodes)
            .field("contexts", &self.contexts)
            .field("cleanups", &self.cleanups.len())
            .finish()
    }
}

impl Drop for OwnerInner {
    fn drop(&mut self) {
        #[cfg(feature = "sandboxed-arenas")]
        let _restore = RestoreArena::try_install(&self.arena);
        // Fields otherwise drop after the arena guard restores the caller.
        #[cfg(feature = "sandboxed-arenas")]
        let _contexts = mem::take(&mut self.contexts);

        if mem::take(&mut self.effects.pending)
            && let Some(parent) = self.parent.as_ref().and_then(Weak::upgrade)
        {
            {
                let mut lock = parent.write().or_poisoned();
                lock.effects.pending_children =
                    lock.effects.pending_children.saturating_sub(1);
            }
            wake_waiting(&parent, true);
        }
        for subscriber in mem::take(&mut self.effects.waiting) {
            subscriber.mark_check();
        }

        for child in std::mem::take(&mut self.children) {
            if let Some(child) = child.upgrade() {
                child.cleanup();
            }
        }

        for cleanup in mem::take(&mut self.cleanups) {
            cleanup();
        }

        let nodes = mem::take(&mut self.nodes);
        if !nodes.is_empty() {
            let mut nodes_to_drop = Vec::with_capacity(nodes.len());
            #[cfg(not(feature = "sandboxed-arenas"))]
            Arena::with_mut(|arena| {
                for node in nodes {
                    nodes_to_drop.extend(arena.remove(node));
                }
            });
            #[cfg(feature = "sandboxed-arenas")]
            {
                let mut arena = self.arena.write().or_poisoned();
                for node in nodes {
                    nodes_to_drop.extend(arena.remove(node));
                }
            }
        }
    }
}

trait Cleanup {
    fn cleanup(&self);
}

impl Cleanup for RwLock<OwnerInner> {
    fn cleanup(&self) {
        #[cfg(feature = "sandboxed-arenas")]
        let arena = self.read().or_poisoned().arena.clone();
        #[cfg(feature = "sandboxed-arenas")]
        let _restore = RestoreArena::try_install(&arena);

        let (cleanups, nodes, children) = {
            let mut lock = self.write().or_poisoned();
            (
                mem::take(&mut lock.cleanups),
                mem::take(&mut lock.nodes),
                mem::take(&mut lock.children),
            )
        };
        for child in children {
            if let Some(child) = child.upgrade() {
                child.cleanup();
            }
        }
        for cleanup in cleanups {
            cleanup();
        }

        if !nodes.is_empty() {
            let mut nodes_to_drop = Vec::with_capacity(nodes.len());
            #[cfg(not(feature = "sandboxed-arenas"))]
            Arena::with_mut(|arena| {
                for node in nodes {
                    nodes_to_drop.extend(arena.remove(node));
                }
            });
            #[cfg(feature = "sandboxed-arenas")]
            {
                let mut arena = arena.write().or_poisoned();
                for node in nodes {
                    nodes_to_drop.extend(arena.remove(node));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        owner::{Owner, StoredValue, on_cleanup},
        signal::signal,
        traits::{Dispose, GetValue, Set},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::mpsc,
        thread,
        time::Duration,
    };

    // A long-lived owner under which many values are allocated and immediately
    // disposed must not accumulate dead `NodeId`s: `register` prunes disposed
    // ids when the `nodes` Vec would otherwise grow.
    #[test]
    fn dispose_does_not_leak_node_ids_into_owner() {
        let owner = Owner::new();
        owner.set();

        for _ in 0..10_000 {
            let value = StoredValue::new(0u32);
            value.dispose();
        }

        let len = owner.inner.read().or_poisoned().nodes.len();
        assert!(
            len <= 64,
            "owner accumulated {len} dead NodeIds after dispose-heavy loop"
        );
    }

    // A long-lived parent under which many short-lived children are created and
    // dropped must not accumulate dead `Weak` refs: `child` prunes them when
    // the `children` Vec would otherwise grow.
    #[test]
    fn dropped_children_do_not_leak_weak_refs() {
        let parent = Owner::new();

        for _ in 0..10_000 {
            let child = parent.child();
            drop(child);
        }

        let len = parent.inner.read().or_poisoned().children.len();
        assert!(len <= 64, "parent accumulated {len} dead child Weak refs");
    }

    // The same holds for owners created with `Owner::new` under a current
    // owner, as `<For>` creates the owner of each row.
    #[test]
    fn dropped_owners_created_under_a_parent_do_not_leak_weak_refs() {
        let parent = Owner::new();

        parent.with(|| {
            for _ in 0..10_000 {
                drop(Owner::new());
            }
        });

        let len = parent.inner.read().or_poisoned().children.len();
        assert!(len <= 64, "parent accumulated {len} dead child Weak refs");
    }

    #[test]
    fn with_restores_previous_owner_after_panic() {
        let owner_a = Owner::new();
        let owner_b = Owner::new();
        owner_a.set();

        let result = catch_unwind(AssertUnwindSafe(|| {
            owner_b.with(|| panic!("user callback"))
        }));

        assert!(result.is_err());
        assert_eq!(
            Owner::current(),
            Some(owner_a),
            "a panic in Owner::with left its owner as the current owner"
        );
    }

    #[test]
    fn with_restores_absent_owner() {
        let owner = Owner::new();

        owner.with(|| {});
        assert_eq!(Owner::current(), None);

        let result = catch_unwind(AssertUnwindSafe(|| {
            owner.with(|| panic!("user callback"))
        }));
        assert!(result.is_err());
        assert_eq!(Owner::current(), None);
    }

    fn does_not_deadlock(f: impl FnOnce() + Send + 'static) -> bool {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            f();
            _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(5)).is_ok()
    }

    fn dispose_through_arena(
        root: &Owner,
        setup: impl FnOnce(),
        dispose: impl FnOnce(Owner),
    ) {
        let (inner, outer) = root.with(|| (Owner::new(), Owner::new()));

        inner.with(setup);
        outer.with(|| {
            _ = StoredValue::new(inner);
        });

        dispose(outer);
    }

    #[test]
    fn dropping_owner_held_in_arena_removes_its_nodes() {
        assert!(does_not_deadlock(|| {
            let root = Owner::new();
            dispose_through_arena(
                &root,
                || {
                    _ = signal(0);
                },
                drop,
            );
        }));
    }

    #[test]
    fn dropping_owner_held_in_arena_runs_cleanups_accessing_arena() {
        assert!(does_not_deadlock(|| {
            let root = Owner::new();
            let value = root.with(|| StoredValue::new(0));

            dispose_through_arena(
                &root,
                move || {
                    let (_, set_count) = signal(0);
                    on_cleanup(move || {
                        _ = value.get_value();
                        set_count.set(1);
                    });
                },
                drop,
            );
        }));
    }

    #[test]
    fn cleaning_up_owner_holding_owner_in_arena() {
        assert!(does_not_deadlock(|| {
            let root = Owner::new();
            dispose_through_arena(
                &root,
                || {
                    _ = signal(0);
                },
                |outer| outer.cleanup(),
            );
        }));
    }

    /// `with_deferred_cleanup` runs the earlier run's cleanup functions before `fun`, and
    /// disposes of its values and children after `fun` returns, unless a `PreviousRun` was kept.
    #[test]
    fn with_deferred_cleanup_disposes_after_run() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let root = Owner::new();
        root.with(|| provide_context(42usize));
        let owner = root.child();
        let cleanups = Arc::new(AtomicUsize::new(0));
        let get =
            |value: StoredValue<usize>| root.with(|| value.try_get_value());

        let (first, child) = owner.with(|| {
            let cleanups = Arc::clone(&cleanups);
            on_cleanup(move || {
                cleanups.fetch_add(1, Ordering::SeqCst);
            });
            (StoredValue::new(1), Owner::new())
        });
        let child_value = child.with(|| StoredValue::new(10));

        let second = owner.with_deferred_cleanup(|| {
            // cleanup functions run first, but the earlier values are still alive
            assert_eq!(cleanups.load(Ordering::SeqCst), 1);
            assert_eq!(get(first), Some(1));
            assert_eq!(get(child_value), Some(10));
            StoredValue::new(2)
        });
        assert_eq!(get(first), None);
        assert_eq!(get(child_value), None);
        assert_eq!(get(second), Some(2));
        // the child still reaches contexts through the owner, which was never replaced
        assert_eq!(child.with(use_context::<usize>), Some(42));

        // keeping the previous run keeps its values alive
        let kept = owner.with_deferred_cleanup(PreviousRun::keep);
        assert!(kept.is_some());
        assert_eq!(get(second), Some(2));
        drop(kept);
        assert_eq!(get(second), None);
        assert!(PreviousRun::keep().is_none());

        // `replace_with` makes the values available to `keep` while it runs, then releases them
        let third = owner.with(|| StoredValue::new(3));
        let kept = owner.with_deferred_cleanup(PreviousRun::keep).unwrap();
        let rekept = kept.replace_with(|| {
            assert_eq!(get(third), Some(3));
            PreviousRun::keep()
        });
        assert_eq!(get(third), Some(3));
        drop(rekept);
        assert_eq!(get(third), None);

        // a run that created nothing has nothing to keep
        owner.with_deferred_cleanup(|| assert!(PreviousRun::keep().is_none()));
    }

    #[test]
    fn effect_waits_once_however_often_it_is_woken() {
        let parent = Owner::new();
        let owner = parent.child();
        parent.set_effect_pending();
        let subscriber = crate::graph::ToAnySubscriber::to_any_subscriber(
            &crate::computed::ArcMemo::new(|_| 0),
        );
        assert!(owner.effect_ready(&subscriber).is_none());
        assert!(owner.effect_ready(&subscriber).is_none());
        assert_eq!(parent.inner.read().or_poisoned().effects.waiting.len(), 1);
    }
}
