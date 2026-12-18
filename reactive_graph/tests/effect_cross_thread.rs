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
    mem,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    task::Poll,
    thread::{self, ThreadId},
    time::Duration,
};
use tokio::task::LocalSet;

// Returns once the test's thread has exited.
fn within_two_seconds<T: Send + 'static>(
    test: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        _ = done.send(test());
    });
    let Ok(result) = finished.recv_timeout(Duration::from_secs(2)) else {
        if worker.is_finished()
            && let Err(panic) = worker.join()
        {
            std::panic::resume_unwind(panic);
        }
        panic!("a local task outlived the effects");
    };
    worker.join().unwrap();
    result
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

// Two effects that keep notifying each other leave other local tasks their
// turn.
#[test]
fn effects_notifying_each_other_do_not_starve_other_tasks() {
    on_local_set(async || {
        let owner = Owner::new();
        owner.set();
        let ping = ArcRwSignal::new(0u32);
        let pong = ArcRwSignal::new(0u32);
        let stop = Rc::new(Cell::new(false));
        let runs = Rc::new(Cell::new(0));
        for (from, to) in [(ping.clone(), pong.clone()), (pong, ping)] {
            let stop = stop.clone();
            let runs = runs.clone();
            Effect::new(move |_| {
                runs.set(runs.get() + 1);
                let value = from.get();
                if !stop.get() {
                    to.set(value + 1);
                }
            });
        }
        // Needs several turns. Unlike `yield_now`, which defers its wakeup
        // until the scheduler parks, it is requeued at once.
        Executor::spawn_local({
            let stop = stop.clone();
            async move {
                for _ in 0..3 {
                    let mut yielded = false;
                    std::future::poll_fn(|cx| {
                        if mem::replace(&mut yielded, true) {
                            return Poll::Ready(());
                        }
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    })
                    .await;
                }
                stop.set(true);
            }
        });
        while !stop.get() {
            tokio::task::yield_now().await;
        }
        // one flush pass per turn
        assert!(runs.get() <= 4 * 1024, "{} runs", runs.get());
        settle().await;
        owner.cleanup();
    });
}

// Hostile executor lifecycles: LocalSets are created and dropped around
// effects, writes from this and other threads, and RenderEffects dropped
// on other threads, also after this thread has exited.
#[derive(Debug, Clone, Copy)]
enum Op {
    NewLocalSet,
    DropLocalSet,
    CreateEffect { render: bool },
    WriteLocal,
    WriteRemote,
    DropEffectOffThread(usize),
    PollLocalSet,
}

enum Handle {
    Effect(Owner),
    Render(RenderEffect<()>),
}

fn hostile_lifecycle(ops: Vec<Op>, outlive_thread: bool) {
    let leftovers = within_two_seconds(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        _ = Executor::init_tokio();
        let root = Owner::new();
        root.set();
        let signal = ArcRwSignal::new(0);
        let mut local = None::<LocalSet>;
        // whether the relay runs on `local`, if any effect is live
        let mut relayed = false;
        let mut effects = Vec::<(Rc<Cell<Option<i32>>>, Option<Handle>)>::new();
        for op in ops.iter().copied() {
            match op {
                Op::NewLocalSet => {
                    local = Some(LocalSet::new());
                    relayed = false;
                }
                Op::DropLocalSet => {
                    local = None;
                    relayed = false;
                }
                Op::CreateEffect { render } => {
                    let Some(local) = &local else { continue };
                    let _local = local.enter();
                    let seen = Rc::new(Cell::new(None));
                    let run = {
                        let seen = seen.clone();
                        let signal = signal.clone();
                        move |_| seen.set(Some(signal.get()))
                    };
                    let handle = if render {
                        Handle::Render(RenderEffect::new(run))
                    } else {
                        let owner = root.child();
                        owner.with(|| Effect::new(run));
                        Handle::Effect(owner)
                    };
                    relayed = true;
                    effects.push((seen, Some(handle)));
                }
                Op::WriteLocal => signal.update(|value| *value += 1),
                Op::WriteRemote => {
                    let signal = signal.clone();
                    thread::spawn(move || signal.update(|value| *value += 1))
                        .join()
                        .unwrap();
                }
                Op::DropEffectOffThread(index) => {
                    let Some((_, handle)) = effects.get_mut(index % ops.len())
                    else {
                        continue;
                    };
                    match handle.take() {
                        Some(Handle::Render(effect)) => {
                            thread::spawn(move || drop(effect)).join().unwrap()
                        }
                        Some(Handle::Effect(owner)) => owner.cleanup(),
                        None => {}
                    }
                }
                Op::PollLocalSet => {
                    let Some(local) = &local else { continue };
                    runtime.block_on(local.run_until(settle()));
                    if relayed {
                        let latest = signal.get_untracked();
                        for (index, (seen, handle)) in
                            effects.iter().enumerate()
                        {
                            if handle.is_some() {
                                assert_eq!(seen.get(), Some(latest), "{index}");
                            }
                        }
                    }
                }
            }
        }
        let mut leftovers = Vec::new();
        for (_, handle) in effects {
            match handle {
                Some(Handle::Render(effect)) if outlive_thread => {
                    leftovers.push(effect)
                }
                Some(Handle::Render(effect)) => drop(effect),
                Some(Handle::Effect(owner)) => owner.cleanup(),
                None => {}
            }
        }
        if !outlive_thread {
            root.cleanup();
            if let Some(local) = local {
                runtime.block_on(local);
            }
        }
        leftovers
    });
    drop(leftovers);
}

#[test]
fn hostile_executor_lifecycles() {
    let op = prop_oneof![
        2 => Just(Op::NewLocalSet),
        1 => Just(Op::DropLocalSet),
        3 => any::<bool>().prop_map(|render| Op::CreateEffect { render }),
        2 => Just(Op::WriteLocal),
        2 => Just(Op::WriteRemote),
        2 => (0..24usize).prop_map(Op::DropEffectOffThread),
        3 => Just(Op::PollLocalSet),
    ];
    let case = (proptest::collection::vec(op, 1..=24), any::<bool>());
    let mut runner = TestRunner::new(Config {
        cases: 128,
        failure_persistence: None,
        ..Config::default()
    });
    let result = runner.run(&case, |(ops, outlive_thread)| {
        hostile_lifecycle(ops, outlive_thread);
        Ok(())
    });
    if let Err(e) = result {
        panic!("{e}");
    }
}
