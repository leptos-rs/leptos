use any_spawner::Executor;
use reactive_graph::{effect::Effect, owner::Owner, traits::*};
use reactive_stores::{OptionStoreExt, Store};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Store)]
struct Page {
    group: Option<Group>,
}

#[derive(Clone, Store)]
struct Group {
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

// As in <Show when=group.is_some()> around a <For>.
fn guard(clear: impl FnOnce(Store<Page>)) {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    let store = owner.with(|| {
        Store::new(Page {
            group: Some(Group { rows: vec![1, 2] }),
        })
    });
    let (runs, stale) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    owner.with(|| {
        let (runs, stale) = (runs.clone(), stale.clone());
        Effect::new(move |_| {
            if store.group().with(|g| g.is_some()) {
                let (runs, stale) = (runs.clone(), stale.clone());
                Effect::new(move |_| {
                    runs.set(runs.get() + 1);
                    if store
                        .group()
                        .unwrap()
                        .rows()
                        .try_with(|r| r.len())
                        .is_none()
                    {
                        stale.set(stale.get() + 1);
                    }
                });
            }
        });
    });
    Executor::poll_local();
    assert_eq!((runs.get(), stale.get()), (1, 0));
    clear(store);
    Executor::poll_local();
    assert_eq!(
        (runs.get(), stale.get()),
        (1, 0),
        "guarded list ran after None"
    );
}

#[test]
fn field_set_none() {
    guard(|s| s.group().set(None));
}

#[test]
fn root_set_none() {
    guard(|s| s.set(Page { group: None }));
}
