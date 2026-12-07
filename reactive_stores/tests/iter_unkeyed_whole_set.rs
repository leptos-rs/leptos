//! Regression tests for <https://github.com/leptos-rs/leptos/issues/5043>.
//!
//! `iter_unkeyed()` used to track only its own field, so it did not rerun
//! when an ancestor (here, the whole store) was replaced with `.set()`.

use reactive_graph::{
    computed::ArcMemo,
    traits::{Get, Set},
};
use reactive_stores::{ArcStore, Store, StoreFieldIterator};

#[derive(Store)]
struct Page {
    items: Vec<u32>,
}

#[test]
fn iter_unkeyed_follows_a_whole_set() {
    let store = ArcStore::new(Page { items: vec![] });
    let items = store.clone().items();
    let count = ArcMemo::new(move |_| items.clone().iter_unkeyed().count());
    assert_eq!(count.get(), 0);

    store.set(Page { items: vec![1] });

    assert_eq!(count.get(), 1);
}

#[derive(Store)]
struct KeyedPage {
    #[store(key: u32 = |id| *id)]
    items: Vec<u32>,
}

#[test]
fn keyed_iter_unkeyed_follows_a_whole_set() {
    let store = ArcStore::new(KeyedPage { items: vec![] });
    let items = store.clone().items();
    let count = ArcMemo::new(move |_| items.clone().iter_unkeyed().count());
    assert_eq!(count.get(), 0);

    store.set(KeyedPage { items: vec![1] });

    assert_eq!(count.get(), 1);
}

#[derive(Store)]
struct TwoLists {
    items: Vec<u32>,
    other: Vec<u32>,
}

#[test]
fn iter_unkeyed_follows_its_own_field_but_not_a_sibling() {
    let store = ArcStore::new(TwoLists {
        items: vec![],
        other: vec![],
    });
    let items = store.clone().items();
    let runs = ArcMemo::new(move |prev: Option<&usize>| {
        items.clone().iter_unkeyed().count();
        prev.copied().unwrap_or(0) + 1
    });
    assert_eq!(runs.get(), 1);

    store.clone().items().set(vec![1]);
    assert_eq!(runs.get(), 2);

    store.clone().other().set(vec![1]);
    assert_eq!(runs.get(), 2);
}
