use any_spawner::Executor;
use reactive_graph::{
    effect::Effect,
    owner::Owner,
    traits::{Get, Set, With},
};
use reactive_stores::Store;
use std::{cell::Cell, rc::Rc};

#[derive(Store)]
struct Page {
    group: Group,
}

#[derive(Store)]
struct Group {
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

/// Mounts rows 1 and 2, runs `write` (which removes row 1), and returns the
/// last read of row 1's reader, which also reads the whole store.
fn last_read_after(write: impl FnOnce(Store<Page>)) -> Option<Option<u32>> {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    owner.set();
    let store = Store::new(Page {
        group: Group { rows: vec![1, 2] },
    });

    // The list disposes row 1 when its key disappears.
    let row = owner.child();
    Effect::new({
        let row = row.clone();
        move |_| {
            if !store.group().rows().get().contains(&1) {
                row.cleanup()
            }
        }
    });
    let last_read = Rc::new(Cell::new(None));
    row.with(|| {
        let ran = last_read.clone();
        Effect::new(move |_| {
            store.with(|_| ());
            ran.set(Some(store.group().rows().at_key(1).try_get()));
        })
    });
    Executor::poll_local();
    assert_eq!(last_read.get(), Some(Some(1)));

    write(store);
    Executor::poll_local();
    last_read.get()
}

#[test]
fn a_whole_set_that_removes_a_row_does_not_run_its_reader() {
    let last = last_read_after(|store| {
        store.set(Page {
            group: Group { rows: vec![2] },
        })
    });
    assert_eq!(last, Some(Some(1)));
}

#[test]
fn a_subfield_set_that_removes_a_row_does_not_run_its_reader() {
    let last =
        last_read_after(|store| store.group().set(Group { rows: vec![2] }));
    assert_eq!(last, Some(Some(1)));
}
