//! Regression tests for `Patch` on a struct with a `#[store(key)]` field.
//!
//! The derive looked the keys up under the struct's path instead of the
//! field's, so patching panicked with "could not find key for index" once a
//! row changed. Rows that nothing had read through their keys kept their old
//! values, and the lookup left an empty key set behind for later reads.

use reactive_graph::{
    computed::ArcMemo,
    effect::Effect,
    owner::Owner,
    traits::{Get, GetUntracked},
};
use reactive_stores::{ArcStore, Patch, Store};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

async fn tick() {
    tokio::time::sleep(Duration::from_micros(10)).await;
}

#[derive(Debug, Clone, PartialEq, Store, Patch)]
struct Page {
    title: String,
    #[store(key: u32 = |row| row.id)]
    rows: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Store, Patch)]
struct Line {
    id: u32,
    text: String,
}

fn page(first: &str) -> Page {
    Page {
        title: "t".into(),
        rows: vec![
            Line {
                id: 1,
                text: first.into(),
            },
            Line {
                id: 2,
                text: "same".into(),
            },
        ],
    }
}

fn texts(store: Store<Page>) -> Vec<String> {
    store
        .rows()
        .into_iter()
        .map(|row| row.text().get_untracked())
        .collect()
}

#[test]
fn patch_updates_keyed_rows_that_were_read() {
    let owner = Owner::new();
    owner.set();
    let store = Store::new(page("old"));
    assert_eq!(texts(store), ["old", "same"]);

    // previously: "could not find key for index (StorePath([]), 1)"
    store.patch(page("new"));
    assert_eq!(texts(store), ["new", "same"]);
}

#[test]
fn patch_updates_keyed_rows_never_read() {
    let owner = Owner::new();
    owner.set();
    let store = Store::new(page("old"));

    store.patch(page("new"));
    assert_eq!(store.get_untracked(), page("new"));

    // rows read only now follow the next patch
    assert_eq!(texts(store), ["new", "same"]);
    store.patch(page("newer"));
    assert_eq!(texts(store), ["newer", "same"]);
}

#[tokio::test]
async fn patch_runs_only_the_readers_of_the_row_that_changed() {
    _ = any_spawner::Executor::init_tokio();
    let store = Store::new(page("old"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    for row in store.rows().into_iter() {
        let seen = seen.clone();
        Effect::new_sync(move |_| {
            seen.lock().unwrap().push(row.text().get());
        });
    }
    tick().await;
    tick().await;
    assert_eq!(*seen.lock().unwrap(), ["old", "same"]);

    store.patch(page("new"));
    tick().await;
    tick().await;
    assert_eq!(*seen.lock().unwrap(), ["old", "same", "new"]);
}

#[derive(Store, Patch)]
struct Ids {
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

#[test]
fn parent_patch_removing_a_row_does_not_rerun_another_rows_reader() {
    let store = ArcStore::new(Ids { rows: vec![1, 2] });
    let row2 = store.clone().rows().at_key(2);
    let runs = Arc::new(AtomicUsize::new(0));
    let reader = ArcMemo::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            row2.try_get()
        }
    });
    assert_eq!(reader.get(), Some(2));

    store.patch(Ids { rows: vec![2] });

    assert_eq!(reader.get(), Some(2));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[derive(Store, Patch)]
struct Pages {
    #[store(key: String = |page| page.title.clone())]
    pages: Vec<Page>,
}

#[test]
fn parent_patch_moving_a_keyed_row_keeps_its_inner_rows_reachable() {
    let owner = Owner::new();
    owner.set();
    let mut kept = page("removed");
    kept.title = "kept".into();
    let store = Store::new(Pages {
        pages: vec![page("discarded"), kept.clone()],
    });
    let survivor = store.pages().at_key("kept".into()).rows().at_key(2).text();
    assert_eq!(survivor.get_untracked(), "same");

    // "kept" moves from index 1 to 0 and loses its row 1
    kept.rows.remove(0);
    store.patch(Pages { pages: vec![kept] });

    assert_eq!(survivor.get_untracked(), "same");
}
