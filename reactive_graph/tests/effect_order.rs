#![cfg(feature = "effects")]

use any_spawner::{CustomExecutor, Executor, PinnedFuture, PinnedLocalFuture};
use reactive_graph::{
    computed::Memo,
    effect::Effect,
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
fn writes_in_one_tick_run_each_effect_once_in_creation_order() {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let a = RwSignal::new(0);
    let b = RwSignal::new(0);
    let runs = Rc::new(std::cell::RefCell::new(Vec::new()));
    for signal in [a, b] {
        let runs = runs.clone();
        Effect::new(move |_| runs.borrow_mut().push(signal.get()));
    }
    Executor::poll_local();
    runs.borrow_mut().clear();
    b.set(1);
    a.set(2);
    b.set(3);
    assert!(runs.borrow().is_empty());
    Executor::poll_local();
    assert_eq!(*runs.borrow(), [2, 3]);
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

#[test]
fn eager_executor_runs_local_effects_until_they_are_disposed() {
    let result = std::thread::spawn(|| {
        let executor = Eager::default();
        Executor::init_local_custom_executor(executor.clone()).unwrap();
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
    })
    .join();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}
