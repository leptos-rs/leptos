#[cfg(feature = "effects")]
pub mod imports {
    pub use any_spawner::Executor;
    pub use reactive_graph::{
        effect::{Effect, RenderEffect},
        owner::Owner,
        prelude::*,
        signal::RwSignal,
    };
    pub use std::{
        mem,
        sync::{Arc, RwLock},
    };
    pub use tokio::task;
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn render_effect_runs() {
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    task::LocalSet::new()
        .run_until(async {
            let a = RwSignal::new(-1);

            // simulate an arbitrary side effect
            let b = Arc::new(RwLock::new(String::new()));

            // we forget it so it continues running
            // if it's dropped, it will stop listening
            mem::forget(RenderEffect::new({
                let b = b.clone();
                move |_| {
                    let formatted = format!("Value is {}", a.get());
                    *b.write().unwrap() = formatted;
                }
            }));

            Executor::tick().await;
            assert_eq!(b.read().unwrap().as_str(), "Value is -1");

            println!("setting to 1");
            a.set(1);

            Executor::tick().await;
            assert_eq!(b.read().unwrap().as_str(), "Value is 1");
        })
        .await;
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn effect_runs() {
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();

    task::LocalSet::new()
        .run_until(async {
            let a = RwSignal::new(-1);

            // simulate an arbitrary side effect
            let b = Arc::new(RwLock::new(String::new()));

            Effect::new({
                let b = b.clone();
                move || {
                    let formatted = format!("Value is {}", a.get());
                    *b.write().unwrap() = formatted;
                }
            });

            Executor::tick().await;
            assert_eq!(b.read().unwrap().as_str(), "Value is -1");

            println!("setting to 1");
            a.set(1);

            Executor::tick().await;
            assert_eq!(b.read().unwrap().as_str(), "Value is 1");
        })
        .await
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn dynamic_dependencies() {
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();

    task::LocalSet::new()
        .run_until(async {
            let first = RwSignal::new("Greg");
            let last = RwSignal::new("Johnston");
            let use_last = RwSignal::new(true);

            let combined_count = Arc::new(RwLock::new(0));

            mem::forget(RenderEffect::new({
                let combined_count = Arc::clone(&combined_count);
                move |_| {
                    *combined_count.write().unwrap() += 1;
                    if use_last.get() {
                        println!("{} {}", first.get(), last.get());
                    } else {
                        println!("{}", first.get());
                    }
                }
            }));

            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 1);

            println!("\nsetting `first` to Bob");
            first.set("Bob");
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 2);

            println!("\nsetting `last` to Bob");
            last.set("Thompson");
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 3);

            println!("\nsetting `use_last` to false");
            use_last.set(false);
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 4);

            println!("\nsetting `last` to Jones");
            last.set("Jones");
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 4);

            println!("\nsetting `last` to Jones");
            last.set("Smith");
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 4);

            println!("\nsetting `last` to Stevens");
            last.set("Stevens");
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 4);

            println!("\nsetting `use_last` to true");
            use_last.set(true);
            Executor::tick().await;
            assert_eq!(*combined_count.read().unwrap(), 5);
        })
        .await
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn recursive_effect_runs_recursively() {
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    task::LocalSet::new()
        .run_until(async {
            let s = RwSignal::new(0);

            let logged_values = Arc::new(RwLock::new(Vec::new()));

            mem::forget(RenderEffect::new({
                let logged_values = Arc::clone(&logged_values);
                move |_| {
                    let a = s.get();
                    println!("a = {a}");
                    logged_values.write().unwrap().push(a);
                    if a == 0 {
                        return;
                    }
                    s.set(0);
                }
            }));

            s.set(1);
            Executor::tick().await;
            s.set(2);
            Executor::tick().await;
            s.set(3);
            Executor::tick().await;

            assert_eq!(0, s.get_untracked());
            assert_eq!(&*logged_values.read().unwrap(), &[0, 1, 0, 2, 0, 3, 0]);
        })
        .await;
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn paused_effect_pauses() {
    use imports::*;
    use reactive_graph::owner::StoredValue;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();

    task::LocalSet::new()
        .run_until(async {
            let a = RwSignal::new(-1);

            // simulate an arbitrary side effect
            let runs = StoredValue::new(0);

            let owner = StoredValue::new(None);

            Effect::new({
                move || {
                    *owner.write_value() = Owner::current();

                    let _ = a.get();
                    *runs.write_value() += 1;
                }
            });

            Executor::tick().await;
            assert_eq!(runs.get_value(), 1);

            println!("setting to 1");
            a.set(1);

            Executor::tick().await;
            assert_eq!(runs.get_value(), 2);

            println!("pausing");
            owner.get_value().unwrap().pause();

            println!("setting to 2");
            a.set(2);

            Executor::tick().await;
            assert_eq!(runs.get_value(), 2);

            println!("resuming");
            owner.get_value().unwrap().resume();

            println!("setting to 3");
            a.set(3);

            Executor::tick().await;
            println!("checking value");
            assert_eq!(runs.get_value(), 3);
        })
        .await
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn async_render_effect_cleans_up_its_first_value_on_rerun() {
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();

    task::LocalSet::new()
        .run_until(async {
            let a = RwSignal::new(0);
            let cleaned_up = Arc::new(RwLock::new(Vec::new()));

            let record_cleanup = {
                let cleaned_up = cleaned_up.clone();
                move |value: i32| {
                    let cleaned_up = cleaned_up.clone();
                    Owner::on_cleanup(move || {
                        cleaned_up.write().unwrap().push(value)
                    });
                }
            };

            let effect = RenderEffect::new_with_async_value(
                {
                    let record_cleanup = record_cleanup.clone();
                    move |_| {
                        let value = a.get();
                        record_cleanup(value);
                        value
                    }
                },
                async move {
                    let value = a.get();
                    record_cleanup(value);
                    value
                },
            )
            .await;

            a.set(1);
            Executor::tick().await;
            assert_eq!(*cleaned_up.read().unwrap(), vec![0]);

            a.set(2);
            Executor::tick().await;
            assert_eq!(*cleaned_up.read().unwrap(), vec![0, 1]);

            mem::forget(effect);
        })
        .await
}

#[cfg(feature = "effects")]
#[tokio::test]
async fn effect_reruns_when_reading_derived_memo_before_its_source() {
    use imports::*;
    use reactive_graph::computed::Memo;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    task::LocalSet::new()
        .run_until(async {
            let count = RwSignal::new(1);
            let source = Memo::new(move |_| count.get());
            let positive = Memo::new(move |_| source.get() > 0);

            let seen = Arc::new(RwLock::new(0));
            mem::forget(RenderEffect::new({
                let seen = seen.clone();
                move |_| {
                    positive.get();
                    *seen.write().unwrap() = source.get();
                }
            }));

            Executor::tick().await;
            assert_eq!(*seen.read().unwrap(), 1);

            count.set(2);
            Executor::tick().await;
            assert_eq!(*seen.read().unwrap(), 2);

            count.set(3);
            Executor::tick().await;
            assert_eq!(*seen.read().unwrap(), 3);
        })
        .await;
}

// https://github.com/leptos-rs/leptos/issues/5095
#[cfg(feature = "effects")]
#[tokio::test]
async fn dropping_render_effect_cancels_nested_effects_that_are_already_queued()
{
    use imports::*;

    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    task::LocalSet::new()
        .run_until(async {
            let logged_in = RwSignal::new(true);
            let name = RwSignal::new("Alice");
            let seen = Arc::new(RwLock::new(Vec::new()));

            mem::forget(RenderEffect::new({
                let seen = seen.clone();
                move |_| {
                    logged_in.get().then(|| {
                        let greeting = RwSignal::new("Hello");
                        let local = RenderEffect::new({
                            let seen = seen.clone();
                            move |_| {
                                let seen = seen.clone();
                                RenderEffect::new(move |_| {
                                    let value =
                                        (greeting.try_get(), name.get());
                                    seen.write().unwrap().push(value);
                                })
                            }
                        });
                        let isomorphic = RenderEffect::new_isomorphic({
                            let seen = seen.clone();
                            move |_| {
                                let seen = seen.clone();
                                RenderEffect::new_isomorphic(move |_| {
                                    let value =
                                        (greeting.try_get(), name.get());
                                    seen.write().unwrap().push(value);
                                })
                            }
                        });
                        (local, isomorphic)
                    })
                }
            }));

            Executor::tick().await;
            assert_eq!(
                mem::take(&mut *seen.write().unwrap()),
                vec![(Some("Hello"), "Alice"); 2]
            );

            // the outer effect runs first, and disposes of `greeting`
            logged_in.set(false);
            name.set("nobody");

            for _ in 0..5 {
                Executor::tick().await;
            }
            assert_eq!(*seen.read().unwrap(), vec![]);
        })
        .await;
}
