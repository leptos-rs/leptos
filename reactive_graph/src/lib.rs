//! An implementation of a fine-grained reactive system.
//!
//! Fine-grained reactivity is an approach to modeling the flow of data through an interactive
//! application by composing together three categories of reactive primitives:
//! 1. **Signals**: atomic units of state, which can be directly mutated.
//! 2. **Computations**: derived values, which cannot be mutated directly but update whenever the signals
//!    they depend on change. These include both synchronous and asynchronous derived values.
//! 3. **Effects**: side effects that synchronize the reactive system with the non-reactive world
//!    outside it.
//!
//! Signals and computations are "source" nodes in the reactive graph, because an observer can
//! subscribe to them to respond to changes in their values. Effects and computations are "subscriber"
//! nodes, because they can listen to changes in other values.
//!
//! ```rust
//! # any_spawner::Executor::init_futures_executor();
//! # let owner = reactive_graph::owner::Owner::new(); owner.set();
//! use reactive_graph::{
//!     computed::ArcMemo,
//!     effect::Effect,
//!     prelude::{Read, Set},
//!     signal::ArcRwSignal,
//! };
//!
//! let count = ArcRwSignal::new(1);
//! let double_count = ArcMemo::new({
//!     let count = count.clone();
//!     move |_| *count.read() * 2
//! });
//!
//! // the effect will run once initially
//! Effect::new(move |_| {
//!     println!("double_count = {}", *double_count.read());
//! });
//!
//! // updating `count` will propagate changes to the dependencies,
//! // causing the effect to run again
//! count.set(2);
//! ```
//!
//! This reactivity is called "fine grained" because updating the value of a signal only affects
//! the effects and computations that depend on its value, without requiring any diffing or update
//! calculations for other values.
//!
//! This model is especially suitable for building user interfaces, i.e., long-lived systems in
//! which changes can begin from many different entry points. It is not particularly useful in
//! "run-once" programs like a CLI.
//!
//! ## Design Principles and Assumptions
//! - **Effects are expensive.** The library is built on the assumption that the side effects
//!   (making a network request, rendering something to the DOM, writing to disk) are orders of
//!   magnitude more expensive than propagating signal updates. As a result, the algorithm is
//!   designed to avoid re-running side effects unnecessarily, and is willing to sacrifice a small
//!   amount of raw update speed to that goal.
//! - **Automatic dependency tracking.** Dependencies are not specified as a compile-time list, but
//!   tracked at runtime. This in turn enables **dynamic dependency tracking**: subscribers
//!   unsubscribe from their sources between runs, which means that a subscriber that contains a
//!   condition branch will not re-run when dependencies update that are only used in the inactive
//!   branch.
//! - **Asynchronous effect scheduling.** Effects are spawned as asynchronous tasks. This means
//!   that while updating a signal will immediately update its value, effects that depend on it
//!   will not run until the next "tick" of the async runtime. (This in turn means that the
//!   reactive system is *async runtime agnostic*: it can be used in the browser with
//!   `wasm-bindgen-futures`, in a native binary with `tokio`, in a GTK application with `glib`,
//!   etc.)
//!
//! The reactive-graph algorithm used in this crate is based on that of
//! [Reactively](https://github.com/modderme123/reactively), as described
//! [in this article](https://dev.to/modderme123/super-charging-fine-grained-reactive-performance-47ph).

#![deny(missing_docs)]

use std::{fmt::Arguments, future::Future};

pub mod actions;
pub(crate) mod channel;
pub mod computed;
pub mod diagnostics;
pub mod effect;
pub mod graph;
pub mod owner;
pub mod send_wrapper_ext;
#[cfg(feature = "serde")]
mod serde;
pub mod signal;
mod trait_options;
pub mod traits;
pub mod transition;
pub mod wrappers;

mod into_reactive_value;
pub use into_reactive_value::*;

/// A standard way to wrap functions and closures to pass them to components.
pub mod callback;

use computed::ScopedFuture;

mod signal_fn;
mod signal_or_fn;

/// Reexports frequently-used traits.
pub mod prelude {
    pub use crate::{
        into_reactive_value::IntoReactiveValue, owner::FromLocal, traits::*,
    };
}

// TODO remove this, it's just useful while developing
#[allow(unused)]
#[doc(hidden)]
pub fn log_warning(text: Arguments) {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        web_sys::console::warn_1(&text.to_string().into());
    }
    #[cfg(all(
        not(feature = "tracing"),
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    {
        eprintln!("{text}");
    }
    #[cfg(all(
        feature = "tracing",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    {
        tracing::warn!("{text}");
    }
}

/// Calls [`Executor::spawn`](any_spawner::Executor::spawn) on non-wasm targets and [`Executor::spawn_local`](any_spawner::Executor::spawn_local) on wasm targets, but ensures that the task also runs in the current arena, if
/// multithreaded arena sandboxing is enabled.
pub fn spawn(task: impl Future<Output = ()> + Send + 'static) {
    #[cfg(feature = "sandboxed-arenas")]
    let task = owner::Sandboxed::new(task);

    #[cfg(not(target_family = "wasm"))]
    any_spawner::Executor::spawn(task);

    #[cfg(target_family = "wasm")]
    any_spawner::Executor::spawn_local(task);
}

/// Calls [`Executor::spawn_local`](any_spawner::Executor::spawn_local), but ensures that the task also runs in the current arena, if
/// multithreaded arena sandboxing is enabled.
pub fn spawn_local(task: impl Future<Output = ()> + 'static) {
    #[cfg(feature = "sandboxed-arenas")]
    let task = owner::Sandboxed::new(task);

    any_spawner::Executor::spawn_local(task);
}

/// Calls [`Executor::spawn_local`](any_spawner::Executor), but ensures that the task runs under the current reactive [`Owner`](crate::owner::Owner) and observer.
///
/// Does not cancel the task if the owner is cleaned up.
pub fn spawn_local_scoped(task: impl Future<Output = ()> + 'static) {
    let task = ScopedFuture::new(task);

    #[cfg(feature = "sandboxed-arenas")]
    let task = owner::Sandboxed::new(task);

    any_spawner::Executor::spawn_local(task);
}

pin_project_lite::pin_project! {
    /// Like `ScopedFuture`, but holds the owner weakly, so that a pending
    /// task does not keep its owner alive.
    struct WeakScopedFuture<Fut> {
        owner: WeakOrOwnedOwner,
        observer: Option<graph::AnySubscriber>,
        #[pin]
        fut: Fut,
    }
}

enum WeakOrOwnedOwner {
    Weak(owner::WeakOwner),
    /// A new root owner, used when the task is spawned outside any owner.
    Owned(owner::Owner),
}

impl<Fut> WeakScopedFuture<Fut> {
    fn new(fut: Fut) -> Self {
        let owner = match owner::Owner::current() {
            Some(current) => WeakOrOwnedOwner::Weak(current.downgrade()),
            None => WeakOrOwnedOwner::Owned(owner::Owner::default()),
        };
        let observer = graph::Observer::get();
        Self {
            owner,
            observer,
            fut,
        }
    }
}

impl<Fut: Future> Future for WeakScopedFuture<Fut> {
    type Output = Option<Fut::Output>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use crate::graph::WithObserver;

        let this = self.project();
        match this.owner {
            WeakOrOwnedOwner::Weak(weak) => match weak.upgrade() {
                Some(owner) => owner.with(|| {
                    this.observer.with_observer(|| this.fut.poll(cx).map(Some))
                }),
                None => std::task::Poll::Ready(None),
            },
            WeakOrOwnedOwner::Owned(owner) => owner.with(|| {
                this.observer.with_observer(|| this.fut.poll(cx).map(Some))
            }),
        }
    }
}

/// Calls [`Executor::spawn_local`](any_spawner::Executor), but ensures that the task runs under the current reactive [`Owner`](crate::owner::Owner) and observer.
///
/// Cancels the task if the owner is cleaned up or dropped.
pub fn spawn_local_scoped_with_cancellation(
    task: impl Future<Output = ()> + 'static,
) {
    use crate::owner::on_cleanup;
    use futures::future::{AbortHandle, Abortable};

    let (abort_handle, abort_registration) = AbortHandle::new_pair();
    on_cleanup(move || abort_handle.abort());

    let task = Abortable::new(task, abort_registration);
    let task = WeakScopedFuture::new(task);

    #[cfg(feature = "sandboxed-arenas")]
    let task = owner::Sandboxed::new(task);

    any_spawner::Executor::spawn_local(async move {
        _ = task.await;
    });
}

#[cfg(test)]
mod spawn_cancellation_tests {
    use super::spawn_local_scoped_with_cancellation;
    use crate::owner::{Owner, on_cleanup, provide_context, use_context};
    use futures::{StreamExt, channel::mpsc};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn dropping_the_owner_of_a_pending_task_runs_its_cleanups() {
        _ = any_spawner::Executor::init_futures_executor();

        // The sender is kept, so the task stays pending.
        let (_tx, mut rx) = mpsc::unbounded::<()>();
        let cleaned_up = Arc::new(AtomicBool::new(false));
        let owner = Owner::new();
        owner.with(|| {
            let cleaned_up = Arc::clone(&cleaned_up);
            on_cleanup(move || cleaned_up.store(true, Ordering::SeqCst));
            spawn_local_scoped_with_cancellation(async move {
                rx.next().await;
            });
        });

        any_spawner::Executor::poll_local();
        assert!(!cleaned_up.load(Ordering::SeqCst));
        drop(owner);
        assert!(cleaned_up.load(Ordering::SeqCst));
    }

    #[test]
    fn task_sees_owner_context_after_an_await() {
        _ = any_spawner::Executor::init_futures_executor();

        let (tx, mut rx) = mpsc::unbounded::<()>();
        let seen = Arc::new(AtomicBool::new(false));
        let owner = Owner::new();
        owner.with(|| {
            provide_context(42u32);
            let seen = Arc::clone(&seen);
            spawn_local_scoped_with_cancellation(async move {
                rx.next().await;
                seen.store(use_context::<u32>() == Some(42), Ordering::SeqCst);
            });
        });

        any_spawner::Executor::poll_local();
        tx.unbounded_send(()).unwrap();
        any_spawner::Executor::poll_local();
        assert!(seen.load(Ordering::SeqCst));
    }
}
