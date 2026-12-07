use reactive_graph::{
    computed::ArcMemo,
    traits::{Get, Write},
};
use reactive_stores::{ArcStore, Patch, Store};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Store, Patch)]
struct Page {
    #[store(key: u32 = |row| row.id)]
    rows: Vec<Row>,
}

#[derive(Store, Patch, Clone, PartialEq)]
struct Row {
    id: u32,
    text: u32,
}

fn page(rows: &[(u32, u32)]) -> Page {
    Page {
        rows: rows.iter().map(|&(id, text)| Row { id, text }).collect(),
    }
}

fn reader(
    store: &ArcStore<Page>,
    key: u32,
) -> (ArcMemo<Option<u32>>, Arc<AtomicUsize>) {
    let text = store.clone().rows().at_key(key).text();
    let runs = Arc::new(AtomicUsize::new(0));
    let memo = ArcMemo::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            text.try_get()
        }
    });
    (memo, runs)
}

#[test]
fn a_row_that_leaves_and_returns_reads_its_new_value() {
    let store = ArcStore::new(page(&[(1, 2)]));
    let (reader, _) = reader(&store, 1);
    assert_eq!(reader.get(), Some(2));

    store.patch(page(&[]));
    store.patch(page(&[(1, 0)]));

    assert_eq!(reader.get(), Some(0));
}

#[test]
fn a_row_that_leaves_and_returns_through_a_keyed_patch_reads_its_new_value() {
    let store = ArcStore::new(page(&[(1, 2)]));
    let (reader, _) = reader(&store, 1);
    assert_eq!(reader.get(), Some(2));

    store.clone().rows().patch(vec![]);
    store.clone().rows().patch(page(&[(1, 0)]).rows);

    assert_eq!(reader.get(), Some(0));
}

#[test]
fn a_row_that_returns_after_its_list_was_iterated_reads_its_new_value() {
    let store = ArcStore::new(page(&[(1, 2)]));
    let (reader, _) = reader(&store, 1);
    assert_eq!(reader.get(), Some(2));

    store.patch(page(&[]));
    // as a `<For>` would, which updates the keys
    assert_eq!(store.clone().rows().into_iter().count(), 0);
    store.patch(page(&[(1, 0)]));

    assert_eq!(reader.get(), Some(0));
}

#[test]
fn a_key_that_arrives_wakes_the_reader_waiting_for_it() {
    let store = ArcStore::new(page(&[(2, 2)]));
    let (reader, _) = reader(&store, 1);
    assert_eq!(reader.get(), None);

    store.patch(page(&[(2, 2), (1, 0)]));

    assert_eq!(reader.get(), Some(0));
}

#[test]
fn a_row_removed_by_a_write_and_returned_by_a_patch_reads_its_new_value() {
    let store = ArcStore::new(page(&[(1, 2)]));
    let (reader, _) = reader(&store, 1);
    assert_eq!(reader.get(), Some(2));

    store.clone().rows().write().clear();
    assert_eq!(reader.get(), None);
    store.patch(page(&[(1, 0)]));

    assert_eq!(reader.get(), Some(0));
}

#[test]
fn a_new_key_does_not_take_over_a_removed_keys_slot() {
    let store = ArcStore::new(page(&[(1, 2)]));
    let (reader, runs) = reader(&store, 1);
    assert_eq!(reader.get(), Some(2));

    store.patch(page(&[]));
    assert_eq!(store.clone().rows().into_iter().count(), 0);
    // key 9 is new: it must not be given the slot that key 1 had
    store.patch(page(&[(9, 9)]));
    assert_eq!(store.clone().rows().into_iter().count(), 1);
    store.patch(page(&[(9, 10)]));

    reader.get();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn adding_a_key_does_not_rerun_readers_of_other_keys() {
    let store = ArcStore::new(page(&[(1, 1)]));
    let (present, present_runs) = reader(&store, 1);
    let (waiting, waiting_runs) = reader(&store, 3);
    assert_eq!(present.get(), Some(1));
    assert_eq!(waiting.get(), None);

    store.patch(page(&[(1, 1), (2, 2)]));

    assert_eq!(present.get(), Some(1));
    assert_eq!(waiting.get(), None);
    assert_eq!(present_runs.load(Ordering::SeqCst), 1);
    assert_eq!(waiting_runs.load(Ordering::SeqCst), 1);
}

#[derive(Store, Patch)]
struct Index {
    #[store(key: String = |(name, _)| name.clone())]
    entries: HashMap<String, u32>,
}

#[test]
fn a_map_entry_that_leaves_and_returns_reads_its_new_value() {
    let entries = |items: &[(&str, u32)]| Index {
        entries: items.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
    };
    let store = ArcStore::new(entries(&[("a", 1)]));
    let entry = store.clone().entries().at_key("a".into());
    let reader = ArcMemo::new(move |_| entry.try_get());
    assert_eq!(reader.get(), Some(1));

    store.patch(entries(&[]));
    store.patch(entries(&[("a", 2)]));

    assert_eq!(reader.get(), Some(2));
}
