#![cfg(feature = "effects")]

use any_spawner::{CustomExecutor, Executor, PinnedFuture, PinnedLocalFuture};
use futures::channel::oneshot;
use reactive_graph::{
    computed::Memo,
    effect::{Effect, RenderEffect},
    owner::Owner,
    signal::{ArcTrigger, RwSignal},
    traits::*,
};
use std::{
    cell::{Cell, RefCell},
    mem,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Wake, Waker},
};

#[derive(Clone, Copy)]
struct Page {
    rows: RwSignal<Vec<u32>>,
    count: Memo<usize>,
    other: RwSignal<u32>,
}

// As in <For>, the list cleans up the row owner when row 1 disappears.
// After that, the row's own effect should not run.
fn check(
    list_also_reads: impl Fn(Page) + 'static,
    row_reads: impl Fn(Page) + 'static,
    remove: impl FnOnce(Page),
) {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let page = owner.with(|| {
        let rows = RwSignal::new(vec![1, 2]);
        let count = Memo::new(move |_| rows.with(Vec::len));
        // the memo subscribes to `rows` before the list does
        count.get_untracked();
        let other = RwSignal::new(0);
        Page { rows, count, other }
    });
    let row = owner.child();

    owner.with(|| {
        let row = row.clone();
        Effect::new(move |_| {
            list_also_reads(page);
            if !page.rows.with(|rows| rows.contains(&1)) {
                row.cleanup();
            }
        });
    });

    let removed_row_ran = Rc::new(Cell::new(false));
    row.with(|| {
        let removed_row_ran = removed_row_ran.clone();
        Effect::new(move |_| {
            row_reads(page);
            if !page.rows.with_untracked(|rows| rows.contains(&1)) {
                removed_row_ran.set(true);
            }
        });
    });
    Executor::poll_local();

    remove(page);
    Executor::poll_local();
    assert!(!removed_row_ran.get());
}

fn remove_row(page: Page) {
    page.rows.write().retain(|row| *row != 1);
}

#[test]
fn list_resubscribes_behind_its_row() {
    check(
        |page| {
            page.other.get();
        },
        |page| {
            page.rows.track();
        },
        |page| {
            page.other.set(1);
            Executor::poll_local();
            remove_row(page);
        },
    );
}

// https://github.com/leptos-rs/leptos/discussions/4479
#[test]
fn row_reads_a_memo_older_than_the_list() {
    check(
        |_| {},
        |page| {
            page.count.get();
        },
        remove_row,
    );
}

// https://github.com/leptos-rs/leptos/issues/3035
#[test]
fn grouped_writes_remove_row_before_it_runs() {
    check(
        |_| {},
        |page| {
            page.other.get();
        },
        |page| {
            page.other.set(1);
            remove_row(page);
        },
    );
}

#[test]
fn lists_and_rows_read_opposite_memos() {
    check_opposite_memos(|present| present.set(false));
}

#[test]
fn direct_signal_notification_orders_effects_across_memos() {
    check_opposite_memos(|present| {
        *present.write_untracked() = false;
        present.notify();
    });
}

// Each memo feeds one list and the other list's row. Even with both
// lists subscribed first, finishing either branch wakes a row too soon.
fn check_opposite_memos(remove: impl Fn(RwSignal<bool>)) {
    _ = Executor::init_futures_executor();
    let root = Owner::new();
    root.set();
    for reverse in [false, true] {
        let present = RwSignal::new(true);
        let a = Memo::new(move |_| present.get());
        let b = Memo::new(move |_| present.get());
        if reverse {
            b.get_untracked();
        }
        a.get_untracked();
        b.get_untracked();

        let rows = [root.child(), root.child()];
        for (list, row) in [a, b].into_iter().zip(&rows) {
            let row = row.clone();
            Effect::new(move |_| {
                if !list.get() {
                    row.cleanup();
                }
            });
        }
        Executor::poll_local();
        for (other, row) in [b, a].into_iter().zip(&rows) {
            row.with(|| Effect::new(move |_| assert!(other.get())));
        }
        Executor::poll_local();
        remove(present);
        Executor::poll_local();
    }
}

#[test]
fn trigger_notifies_list_before_row() {
    let trigger = ArcTrigger::new();
    let list = trigger.clone();
    let row = trigger.clone();
    check(
        move |page| {
            list.track();
            page.other.track();
        },
        move |_| row.track(),
        |page| {
            // Resubscribe the list behind its row.
            page.other.set(1);
            Executor::poll_local();
            page.rows.write_untracked().retain(|row| *row != 1);
            trigger.notify();
        },
    );
}

#[test]
fn unwinding_writer_leaves_live_effects_and_notifications_working() {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let signal = RwSignal::new(0);
    let last = Rc::new(Cell::new(0));
    Effect::new({
        let last = last.clone();
        move |_| last.set(signal.get())
    });
    let row = owner.child();
    row.with(|| Effect::new(move |_| assert_eq!(signal.get(), 0)));
    Executor::poll_local();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        signal.set(1);
        row.cleanup();
        panic!("handler panicked");
    }));
    assert!(result.is_err());
    Executor::poll_local();
    assert_eq!(last.get(), 1);
    signal.set(2);
    Executor::poll_local();
    assert_eq!(last.get(), 2);
}

// An effect that panics mid-flush must not stop the effects queued after
// it, nor later flushes.
#[test]
fn interrupted_flush_does_not_suppress_later_notifications() {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let signal = RwSignal::new(0);
    let panicking_runs = Rc::new(Cell::new(0));
    Effect::new({
        let panicking_runs = panicking_runs.clone();
        move |_| {
            panicking_runs.set(panicking_runs.get() + 1);
            if signal.get() == 1 {
                panic!("effect panicked");
            }
        }
    });
    let last = Rc::new(Cell::new(0));
    let row = owner.child();
    row.with(|| {
        let last = last.clone();
        Effect::new(move |_| last.set(signal.get()))
    });
    Executor::poll_local();
    signal.set(1);
    let result = std::panic::catch_unwind(Executor::poll_local);
    assert!(result.is_err());
    assert_eq!(panicking_runs.get(), 2);
    Executor::poll_local();
    assert_eq!(last.get(), 1);
    signal.set(2);
    Executor::poll_local();
    assert_eq!(last.get(), 2);
    signal.set(1);
    Executor::poll_local();
    assert_eq!(last.get(), 1);
    assert_eq!(panicking_runs.get(), 2, "the panicked effect ran again");
}

#[test]
fn notifying_several_triggers_groups_their_effects() {
    let list = ArcTrigger::new();
    let row = ArcTrigger::new();
    let triggers = vec![row.clone(), list.clone()];
    check(
        move |_| list.track(),
        move |_| row.track(),
        |page| {
            page.rows.write_untracked().retain(|row| *row != 1);
            triggers.notify();
        },
    );
}

// Polls each task inside `spawn_local`, and again on `poll_local` once any
// task was woken.
#[derive(Clone, Default)]
struct Eager {
    tasks: Rc<RefCell<Vec<PinnedLocalFuture<()>>>>,
    woken: Arc<AtomicBool>,
}

struct Woken(Arc<AtomicBool>);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

impl Eager {
    fn poll(&self, mut task: PinnedLocalFuture<()>) {
        let waker = Waker::from(Arc::new(Woken(self.woken.clone())));
        if task
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
        {
            self.tasks.borrow_mut().push(task);
        }
    }
}

impl CustomExecutor for Eager {
    fn spawn(&self, fut: PinnedFuture<()>) {
        self.spawn_local(fut);
    }

    fn spawn_local(&self, fut: PinnedLocalFuture<()>) {
        self.poll(fut);
    }

    fn poll_local(&self) {
        while self.woken.swap(false, Ordering::AcqRel) {
            let tasks = mem::take(&mut *self.tasks.borrow_mut());
            for task in tasks {
                self.poll(task);
            }
        }
    }
}

fn on_new_thread(test: impl FnOnce() + Send + 'static) {
    if let Err(panic) = std::thread::spawn(test).join() {
        std::panic::resume_unwind(panic);
    }
}

fn on_eager_executor(test: impl FnOnce(Eager) + Send + 'static) {
    on_new_thread(|| {
        let executor = Eager::default();
        Executor::init_local_custom_executor(executor.clone()).unwrap();
        test(executor);
    });
}

#[test]
fn eager_executor_runs_local_effects_until_they_are_disposed() {
    on_eager_executor(|executor| {
        let owner = Owner::new();
        owner.set();
        let signal = RwSignal::new(0);
        let seen = Rc::new(Cell::new(None));
        Effect::new({
            let seen = seen.clone();
            move |_| seen.set(Some(signal.get()))
        });
        Executor::poll_local();
        assert_eq!(seen.get(), Some(0));
        signal.set(1);
        Executor::poll_local();
        assert_eq!(seen.get(), Some(1));
        owner.cleanup();
        Executor::poll_local();
        assert!(executor.tasks.borrow().is_empty());
    });
}

// The list still counts as pending while it runs, so a row it creates does
// not run in the middle of the list's run.
#[test]
fn row_created_during_list_run_waits_for_the_run_to_end() {
    on_eager_executor(|_| {
        let owner = Owner::new();
        owner.set();
        let log = Rc::new(RefCell::new(Vec::new()));
        let row = owner.child();
        Effect::new({
            let log = log.clone();
            move |_| {
                log.borrow_mut().push("list started");
                row.with(|| {
                    let log = log.clone();
                    Effect::new(move |_| log.borrow_mut().push("row"))
                });
                log.borrow_mut().push("list ended");
            }
        });
        Executor::poll_local();
        assert_eq!(*log.borrow(), ["list started", "list ended", "row"]);
    });
}

#[test]
fn first_run_of_list_comes_before_rows_created_earlier() {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let row = owner.child();
    let row_ran = Rc::new(Cell::new(false));
    row.with(|| {
        let row_ran = row_ran.clone();
        Effect::new(move |_| row_ran.set(true))
    });
    Effect::new(move |_| row.cleanup());
    Executor::poll_local();
    assert!(!row_ran.get());
}

// The list's effect has no parent owner, so nothing above it counts it as
// pending. With `sandboxed-arenas`, an effect can't be created without an
// owner.
#[cfg(not(feature = "sandboxed-arenas"))]
#[test]
fn rows_wait_for_a_list_without_a_parent_owner() {
    on_new_thread(|| {
        _ = Executor::init_futures_executor();
        let rows = RwSignal::new(0);
        let other = RwSignal::new(0);
        let seen = Rc::new(RefCell::new(Vec::new()));
        Effect::new({
            let seen = seen.clone();
            move |_| {
                let list = rows.get();
                let row = Owner::current().unwrap().child();
                let seen = seen.clone();
                row.with(|| {
                    Effect::new(move |_| {
                        seen.borrow_mut().push((list, other.get()))
                    })
                });
                row
            }
        });
        Executor::poll_local();
        // the row is notified before the list
        other.set(1);
        rows.set(1);
        Executor::poll_local();
        assert_eq!(*seen.borrow(), [(0, 0), (1, 1)]);
    });
}

// While an async render effect awaits its first value it holds back nothing;
// once the value arrives, the effects below it wait for its rerun.
#[test]
fn async_render_effect_holds_back_rows_only_after_its_value_arrives() {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let signal = RwSignal::new(0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (tx, rx) = oneshot::channel();
    let effect = Rc::new(RefCell::new(None));
    Executor::spawn_local({
        let seen = seen.clone();
        let effect = effect.clone();
        async move {
            *effect.borrow_mut() = Some(
                RenderEffect::new_with_async_value(
                    move |_| signal.track(),
                    async move {
                        signal.track();
                        Effect::new(move |_| {
                            seen.borrow_mut().push(signal.get())
                        });
                        rx.await.unwrap()
                    },
                )
                .await,
            );
        }
    });
    Executor::poll_local();
    signal.set(1);
    Executor::poll_local();
    assert_eq!(*seen.borrow(), [0, 1]);
    tx.send(()).unwrap();
    signal.set(2);
    Executor::poll_local();
    assert_eq!(*seen.borrow(), [0, 1]);
}

// An effect created directly inside another effect's owner keeps that owner's
// `pending_children` non-zero while waiting, so the parent must wake it once
// the parent itself is no longer pending or running.
#[test]
fn child_effect_created_directly_inside_parent_effect_wakes_when_parent_finishes(
) {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let outer = RwSignal::new(0);
    let inner = RwSignal::new(0);
    let gate = Memo::new(move |_| outer.get() > 5);
    let seen = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let seen = seen.clone();
        move |_| {
            let _ = gate.get();
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push(inner.get()));
        }
    });
    Executor::poll_local();
    assert_eq!(*seen.borrow(), [0]);

    // child is notified first; parent wakes but its memo hasn't changed,
    // so the child is not disposed and must be woken once the parent finishes
    inner.set(1);
    outer.set(1);
    Executor::poll_local();
    assert_eq!(*seen.borrow(), [0, 1]);
}
