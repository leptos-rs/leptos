//! A field must rerun when one of its ancestors is replaced with `.set()`.
//!
//! `Subfield`, `AtIndex`, `OptionSubfield`, `KeyedSubfield` and `AtKeyed`
//! each tracked their ancestors in their own `track_field`. Field types that
//! kept the default `track_field` (`DerefedField`, `Field`, `ArcField`)
//! tracked only their own path, so a `.set()` on the parent or on the whole
//! store did not reach them.

use reactive_graph::{
    computed::ArcMemo,
    traits::{Get, Set},
};
use reactive_stores::{
    ArcField, ArcStore, DerefField, Field, Store, StoreFieldIterator,
};

#[derive(Store)]
struct Boxed {
    value: Box<u32>,
    other: u32,
}

#[test]
fn deref_field_follows_a_whole_set() {
    let store = ArcStore::new(Boxed {
        value: Box::new(1),
        other: 0,
    });
    let value = store.clone().value().deref_field();
    let memo = ArcMemo::new(move |_| value.get());
    assert_eq!(memo.get(), 1);

    store.set(Boxed {
        value: Box::new(2),
        other: 0,
    });

    assert_eq!(memo.get(), 2);
}

#[derive(Store)]
struct Nested {
    boxed: Boxed,
}

#[test]
fn deref_field_follows_a_parent_set() {
    let store = ArcStore::new(Nested {
        boxed: Boxed {
            value: Box::new(1),
            other: 0,
        },
    });
    let value = store.clone().boxed().value().deref_field();
    let memo = ArcMemo::new(move |_| value.get());
    assert_eq!(memo.get(), 1);

    store.clone().boxed().set(Boxed {
        value: Box::new(2),
        other: 0,
    });

    assert_eq!(memo.get(), 2);
}

#[test]
fn deref_field_does_not_follow_a_sibling() {
    let store = ArcStore::new(Boxed {
        value: Box::new(1),
        other: 0,
    });
    let value = store.clone().value().deref_field();
    let runs = ArcMemo::new(move |prev: Option<&usize>| {
        value.get();
        prev.copied().unwrap_or(0) + 1
    });
    assert_eq!(runs.get(), 1);

    store.clone().other().set(1);

    assert_eq!(runs.get(), 1);
}

#[derive(Store)]
struct Page {
    items: Vec<u32>,
}

#[test]
fn arc_field_iter_unkeyed_follows_a_whole_set() {
    let store = ArcStore::new(Page { items: vec![] });
    let items: ArcField<Vec<u32>> = store.clone().items().into();
    let count = ArcMemo::new(move |_| items.clone().iter_unkeyed().count());
    assert_eq!(count.get(), 0);

    store.set(Page { items: vec![1] });

    assert_eq!(count.get(), 1);
}

#[test]
fn field_iter_unkeyed_follows_a_whole_set() {
    let store = Store::new(Page { items: vec![] });
    let items: Field<Vec<u32>> = store.items().into();
    let count = ArcMemo::new(move |_| items.iter_unkeyed().count());
    assert_eq!(count.get(), 0);

    store.set(Page { items: vec![1] });

    assert_eq!(count.get(), 1);
}
