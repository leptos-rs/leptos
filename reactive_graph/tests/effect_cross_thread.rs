#![cfg(feature = "effects")]

use any_spawner::Executor;
use proptest::{
    prelude::*,
    test_runner::{Config, TestRunner},
};
use reactive_graph::{
    effect::{Effect, RenderEffect},
    owner::{Owner, on_cleanup},
    signal::ArcRwSignal,
    traits::*,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread::{self, ThreadId},
    time::Duration,
};
use tokio::task::LocalSet;

fn within_two_seconds(test: impl FnOnce() + Send + 'static) {
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        test();
        _ = done.send(());
    });
    if finished.recv_timeout(Duration::from_secs(2)).is_err() {
        if worker.is_finished()
            && let Err(panic) = worker.join()
        {
            std::panic::resume_unwind(panic);
        }
        panic!("a local task outlived the effects");
    }
}

// Runs `test` on a LocalSet and then awaits the LocalSet itself, which only
// finishes once every local task has.
fn on_local_set(test: impl AsyncFnOnce() + Send + 'static) {
    within_two_seconds(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        _ = Executor::init_tokio();
        let local = LocalSet::new();
        runtime.block_on(local.run_until(test()));
        runtime.block_on(local);
    });
}

async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

#[test]
fn failed_spawn_does_not_panic_again_during_unwind() {
    within_two_seconds(|| {
        _ = Executor::init_tokio();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let result = runtime.block_on(async {
            // Tokio rejects spawn_local outside a LocalSet.
            std::panic::catch_unwind(|| Effect::new(|| {}))
        });
        assert!(result.is_err());

        let local = LocalSet::new();
        runtime.block_on(local.run_until(async {
            let owner = Owner::new();
            owner.set();
            let ran = Rc::new(Cell::new(false));
            Effect::new({
                let ran = ran.clone();
                move || ran.set(true)
            });
            settle().await;
            assert!(ran.get());
            owner.cleanup();
        }));
        runtime.block_on(local);
    });
}

#[test]
fn write_on_another_thread_runs_local_effect_on_its_own_thread() {
    on_local_set(async || {
        let owner = Owner::new();
        owner.set();
        let signal = ArcRwSignal::new(0);
        let seen = Rc::new(Cell::new((0, None)));
        Effect::new({
            let signal = signal.clone();
            let seen = seen.clone();
            move |_| seen.set((signal.get(), Some(thread::current().id())))
        });
        settle().await;
        assert_eq!(seen.get().0, 0);

        let writer = signal.clone();
        thread::spawn(move || writer.set(1)).join().unwrap();
        settle().await;
        assert_eq!(seen.get(), (1, Some(thread::current().id())));
        owner.cleanup();
    });
}

#[test]
fn render_effect_dropped_on_another_thread_cleans_up_on_its_own_thread() {
    on_local_set(async || {
        let owner = Owner::new();
        owner.set();
        let cleaned_up = Arc::new(Mutex::new(None::<ThreadId>));
        let effect = RenderEffect::new({
            let cleaned_up = cleaned_up.clone();
            move |_| {
                let cleaned_up = cleaned_up.clone();
                on_cleanup(move || {
                    *cleaned_up.lock().unwrap() = Some(thread::current().id())
                });
            }
        });
        thread::spawn(move || drop(effect)).join().unwrap();
        settle().await;
        assert_eq!(*cleaned_up.lock().unwrap(), Some(thread::current().id()));
    });
}

#[derive(Debug, Clone, Copy)]
enum Writer {
    Local,
    // on the same thread, but outside the LocalSet
    TokioSpawn,
    OtherThread,
}

#[test]
fn writes_from_any_task_or_thread_reach_the_local_effect() {
    let writes = proptest::collection::vec(
        (
            prop_oneof![
                Just(Writer::Local),
                Just(Writer::TokioSpawn),
                Just(Writer::OtherThread),
            ],
            any::<bool>(),
        ),
        1..=5,
    );
    let mut runner = TestRunner::new(Config {
        cases: 32,
        failure_persistence: None,
        ..Config::default()
    });
    let result = runner.run(&writes, |writes| {
        on_local_set(async move || {
            let owner = Owner::new();
            owner.set();
            let signal = ArcRwSignal::new(0);
            let seen = Rc::new(Cell::new((0, None)));
            Effect::new({
                let signal = signal.clone();
                let seen = seen.clone();
                move |_| seen.set((signal.get(), Some(thread::current().id())))
            });
            settle().await;
            let here = Some(thread::current().id());
            for (value, (writer, wait)) in (1..).zip(writes) {
                let signal = signal.clone();
                match writer {
                    Writer::Local => signal.set(value),
                    Writer::TokioSpawn => {
                        tokio::spawn(async move { signal.set(value) })
                            .await
                            .unwrap()
                    }
                    Writer::OtherThread => {
                        thread::spawn(move || signal.set(value)).join().unwrap()
                    }
                }
                if wait {
                    settle().await;
                    assert_eq!(seen.get(), (value, here));
                }
            }
            settle().await;
            assert_eq!(seen.get(), (signal.get_untracked(), here));
            owner.cleanup();
        });
        Ok(())
    });
    if let Err(e) = result {
        panic!("{e}");
    }
}

// Dropping the last local effect on another thread leaves its runner to the
// relay, which drops it on the owner's thread. A cleanup that runs then and
// creates an effect keeps the relay alive.
#[test]
fn last_local_effect_dropped_on_another_thread_whose_cleanup_creates_an_effect()
{
    on_local_set(async || {
        let owner = Owner::new();
        owner.set();
        let keeper = owner.child();
        let ran_on = Arc::new(Mutex::new(None::<ThreadId>));
        let effect = RenderEffect::new({
            let keeper = keeper.clone();
            let ran_on = ran_on.clone();
            move |_| {
                let keeper = keeper.clone();
                let ran_on = ran_on.clone();
                on_cleanup(move || {
                    keeper.with(|| {
                        Effect::new(move |_| {
                            *ran_on.lock().unwrap() =
                                Some(thread::current().id())
                        });
                    })
                });
            }
        });
        thread::spawn(move || drop(effect)).join().unwrap();
        settle().await;
        assert_eq!(*ran_on.lock().unwrap(), Some(thread::current().id()));
        keeper.cleanup();
    });
}

// The first LocalSet ends after a write whose flush may be requested,
// scheduled or not yet either; its owner is cleaned up first. Effects in
// the next LocalSet on the same thread still run, and it still finishes.
// With other tasks ready, the flush can be spawned past the end of the
// LocalSet's last tick.
#[test]
fn effects_run_in_a_later_local_set_on_the_same_thread() {
    for busy in [0, 100] {
        for yields in 0..4 {
            for await_first in [false, true] {
                later_local_set(busy, yields, await_first);
            }
        }
    }
}

fn later_local_set(busy: usize, yields: usize, await_first: bool) {
    let case = format!("{busy} busy tasks, {yields} yields");
    within_two_seconds(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        _ = Executor::init_tokio();
        let owner = Owner::new();
        owner.set();

        let first = LocalSet::new();
        runtime.block_on(first.run_until(async {
            let signal = ArcRwSignal::new(0);
            Effect::new({
                let signal = signal.clone();
                move |_| signal.track()
            });
            settle().await;
            signal.set(1);
            for _ in 0..busy {
                tokio::task::spawn_local(async {});
            }
            for _ in 0..yields {
                tokio::task::yield_now().await;
            }
        }));
        owner.cleanup();
        if await_first {
            runtime.block_on(first);
        } else {
            drop(first);
        }

        let second = LocalSet::new();
        runtime.block_on(second.run_until(async {
            let signal = ArcRwSignal::new(0);
            let seen = Rc::new(Cell::new(None));
            Effect::new({
                let signal = signal.clone();
                let seen = seen.clone();
                move |_| seen.set(Some(signal.get()))
            });
            settle().await;
            assert_eq!(seen.get(), Some(0), "first run, {case}");
            signal.set(1);
            settle().await;
            assert_eq!(seen.get(), Some(1), "{case}");
            owner.cleanup();
        }));
        runtime.block_on(second);
    });
}
