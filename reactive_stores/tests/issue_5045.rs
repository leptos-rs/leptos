use any_spawner::Executor;
use reactive_graph::{
    effect::Effect,
    owner::Owner,
    signal::RwSignal,
    traits::{Get, Set, With},
};
use reactive_stores::Store;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Store)]
struct Page {
    #[store(key: u32 = |id| *id)]
    other: Vec<u32>,
    group: Group,
    selected: Option<u32>,
}

#[derive(Clone, Store)]
struct Group {
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

fn page(rows: Vec<u32>) -> Page {
    Page {
        other: vec![9],
        selected: rows.contains(&1).then_some(1),
        group: Group { rows },
    }
}

fn remove_at_root(store: Store<Page>) {
    store.set(page(vec![2]));
}

fn rerun(_: Store<Page>, signal: RwSignal<bool>) {
    signal.set(true);
}

fn read_root(store: Store<Page>) {
    store.with(|_| ());
}

fn iterates(store: Store<Page>) -> bool {
    store.group().rows().into_iter().any(|item| item.key() == 1)
}

#[test]
fn replace_root_with_whole_store_reader() {
    check(iterates, read_root, |_, _| {}, remove_at_root);
}

#[test]
fn row_reads_another_keyed_list() {
    check(
        iterates,
        |s| s.other().with(|_| ()),
        |_, _| {},
        remove_at_root,
    );
}

#[test]
fn nested_list_reads_a_shallower_path() {
    check(
        iterates,
        |s| {
            let _ = s.other().into_iter().count();
        },
        |_, _| {},
        remove_at_root,
    );
}

#[test]
fn nested_list_reads_the_same_path_after_outer_rerun() {
    check(
        iterates,
        |s| {
            let _ = s.group().rows().into_iter().count();
        },
        rerun,
        remove_at_root,
    );
}

#[test]
fn replace_parent_field() {
    check(
        iterates,
        read_root,
        |_, _| {},
        |s| s.group().set(Group { rows: vec![2] }),
    );
}

#[test]
fn rerun_list_then_replace_root() {
    check(iterates, |_| {}, rerun, remove_at_root);
}

#[test]
fn patch_list_then_replace_root() {
    check(
        iterates,
        |_| {},
        |s, _| s.group().rows().patch(vec![1, 2, 3]),
        remove_at_root,
    );
}

#[test]
fn direct_list_read_then_replace_root() {
    check(
        |s| s.group().rows().get().contains(&1),
        |_| {},
        rerun,
        remove_at_root,
    );
}

#[test]
fn option_guard_reruns_then_replace_root() {
    check(
        |s| s.selected().with(|selected| selected.is_some()),
        |s| assert!(s.selected().get().is_some()),
        rerun,
        remove_at_root,
    );
}

// As in <For>, the list cleans up the row owner when key 1 disappears.
fn check(
    contains_row: impl Fn(Store<Page>) -> bool + 'static,
    read_extra: impl Fn(Store<Page>) + 'static,
    before: impl FnOnce(Store<Page>, RwSignal<bool>),
    remove: impl FnOnce(Store<Page>),
) {
    _ = Executor::init_futures_executor();
    let owner = Owner::new();
    let store = owner.with(|| Store::new(page(vec![1, 2])));
    let rerun = owner.with(|| RwSignal::new(false));
    let row = owner.child();

    owner.with(|| {
        let row = row.clone();
        Effect::new(move |_| {
            rerun.get();
            if !contains_row(store) {
                row.cleanup();
            }
        });
    });

    let runs = Rc::new(Cell::new(0));
    row.with(|| {
        let runs = runs.clone();
        Effect::new(move |_| {
            read_extra(store);
            runs.set(runs.get() + 1);
            assert_eq!(store.group().rows().at_key(1).try_get(), Some(1));
        });
    });

    Executor::poll_local();
    before(store, rerun);
    Executor::poll_local();
    assert_eq!(runs.get(), 1);

    remove(store);
    Executor::poll_local();
    assert_eq!(runs.get(), 1, "removed row reader ran");
}
