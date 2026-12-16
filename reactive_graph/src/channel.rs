use core::sync::atomic::Ordering::Relaxed;
use futures::{Stream, task::AtomicWaker};
use std::{
    cell::RefCell,
    fmt::Debug,
    hash::Hash,
    pin::Pin,
    sync::{Arc, Weak, atomic::AtomicBool},
    task::{Context, Poll},
    thread::{self, ThreadId},
};

thread_local! {
    /// Effects notified on this thread since an effect last ran on it.
    ///
    /// Only the first one is woken. When it is polled it wakes them all,
    /// outermost owner first, because an outer effect may dispose an inner one.
    static NOTIFIED: RefCell<Vec<(usize, Weak<Inner>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Wakes the notified effects in order. Returns whether `this` was one of them.
fn wake_notified(this: &Weak<Inner>) -> bool {
    // unavailable while the thread exits, when there is nothing left to wake
    let mut notified = NOTIFIED.try_with(RefCell::take).unwrap_or_default();
    // stable, so effects at the same depth keep their order
    notified.sort_by_key(|(depth, _)| *depth);
    let mut found = false;
    for (_, inner) in notified {
        found |= Weak::ptr_eq(&inner, this);
        if let Some(inner) = inner.upgrade() {
            inner.waker.wake();
        }
    }
    found
}

#[derive(Debug)]
pub(crate) struct Sender(Arc<Inner>);

#[derive(Debug)]
pub(crate) struct Receiver(Weak<Inner>);

#[derive(Debug, Default)]
struct Inner {
    waker: AtomicWaker,
    set: AtomicBool,
    /// The thread a local effect runs on, and how many owners it is nested in.
    local: Option<(ThreadId, usize)>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Sender holds a strong reference to Inner, and Receiver holds a weak reference to Inner,
        // so this will run when the Sender is dropped.
        //
        // The Receiver is usually owned by a spawned async task that is always waiting on the next
        // value from its Stream. While it's waiting, it continues owning all the data it has
        // captured. That data will not be dropped until the the stream ends.
        //
        // If we don't wake the waker a final time here, the spawned task will continue waiting for
        // a final message from the Receiver that never arrives, because the waker never wakes it
        // up again. So we wake the waker a final time, which tries to upgrade the Receiver, which
        // fails, which causes the stream to yield Poll::Ready(None), ending the stream, and
        // therefore ending the task, and therefore dropping all data that the stream has
        // captured, avoiding a memory leak.
        self.waker.wake();
    }
}

pub fn channel() -> (Sender, Receiver) {
    new_channel(None)
}

/// A channel for an effect that stays on this thread, nested in `depth` owners.
pub fn local_channel(depth: usize) -> (Sender, Receiver) {
    new_channel(Some((thread::current().id(), depth)))
}

fn new_channel(local: Option<(ThreadId, usize)>) -> (Sender, Receiver) {
    let inner = Arc::new(Inner {
        waker: AtomicWaker::new(),
        set: AtomicBool::new(false),
        local,
    });
    let rx = Arc::downgrade(&inner);
    (Sender(inner), Receiver(rx))
}

impl Sender {
    /// Marks the receiver as ready, without waking it.
    pub fn set_ready(&self) {
        self.0.set.store(true, Relaxed);
    }

    pub fn notify(&mut self) {
        self.set_ready();
        if let Some((thread, depth)) = self.0.local
            && thread == thread::current().id()
        {
            let first = NOTIFIED.with_borrow_mut(|notified| {
                notified.push((depth, Arc::downgrade(&self.0)));
                notified.len() == 1
            });
            if !first {
                return;
            }
        }
        self.0.waker.wake();
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        // this may have been the effect that was going to wake the others
        wake_notified(&self.0);
    }
}

impl Stream for Receiver {
    type Item = ();

    fn poll_next(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Self::Item>> {
        if let Some(inner) = self.0.upgrade() {
            inner.waker.register(cx.waker());

            if wake_notified(&self.0) {
                return Poll::Pending;
            }

            if inner.set.swap(false, Relaxed) {
                Poll::Ready(Some(()))
            } else {
                Poll::Pending
            }
        } else {
            wake_notified(&self.0);
            Poll::Ready(None)
        }
    }
}

impl Hash for Sender {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state)
    }
}

impl PartialEq for Sender {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Sender {}

impl Hash for Receiver {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Weak::as_ptr(&self.0).hash(state)
    }
}

impl PartialEq for Receiver {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Receiver {}
