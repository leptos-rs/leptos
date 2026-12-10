//! Regression tests for https://github.com/leptos-rs/leptos/issues/5033.

use reactive_graph::{computed::ArcMemo, traits::Get};
use reactive_stores::{ArcStore, Patch, Store};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Store, Patch)]
struct Page {
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

/// A memo that reads the row at `key` and counts how often it runs.
fn row_reader(
    store: &ArcStore<Page>,
    key: u32,
) -> (ArcMemo<Option<u32>>, Arc<AtomicUsize>) {
    let row = store.clone().rows().at_key(key);
    let runs = Arc::new(AtomicUsize::new(0));
    let reader = ArcMemo::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            row.try_get()
        }
    });
    (reader, runs)
}

#[test]
fn removing_a_row_does_not_rerun_another_rows_reader() {
    let store = ArcStore::new(Page { rows: vec![1, 2] });
    let (reader, runs) = row_reader(&store, 2);
    assert_eq!(reader.get(), Some(2));

    store.patch(Page { rows: vec![2] });

    assert_eq!(reader.get(), Some(2));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn reordering_rows_does_not_rerun_row_readers() {
    let store = ArcStore::new(Page {
        rows: vec![1, 2, 3],
    });
    let (reader1, runs1) = row_reader(&store, 1);
    let (reader3, runs3) = row_reader(&store, 3);
    assert_eq!(reader1.get(), Some(1));
    assert_eq!(reader3.get(), Some(3));

    store.patch(Page {
        rows: vec![3, 2, 1],
    });

    assert_eq!(reader1.get(), Some(1));
    assert_eq!(reader3.get(), Some(3));
    assert_eq!(runs1.load(Ordering::SeqCst), 1);
    assert_eq!(runs3.load(Ordering::SeqCst), 1);
}

#[test]
fn inserting_a_row_does_not_rerun_existing_row_readers() {
    let store = ArcStore::new(Page { rows: vec![1, 2] });
    let (reader1, runs1) = row_reader(&store, 1);
    let (reader2, runs2) = row_reader(&store, 2);
    assert_eq!(reader1.get(), Some(1));
    assert_eq!(reader2.get(), Some(2));

    // one row appended, one inserted in front (which shifts both indices)
    store.patch(Page {
        rows: vec![0, 1, 2, 3],
    });

    assert_eq!(reader1.get(), Some(1));
    assert_eq!(reader2.get(), Some(2));
    assert_eq!(runs1.load(Ordering::SeqCst), 1);
    assert_eq!(runs2.load(Ordering::SeqCst), 1);
}

#[test]
fn removing_a_row_does_not_rerun_its_own_reader() {
    let store = ArcStore::new(Page { rows: vec![1, 2] });
    let (reader, runs) = row_reader(&store, 1);
    assert_eq!(reader.get(), Some(1));

    store.patch(Page { rows: vec![2] });

    // the memo is lazy: reading it here reruns it only if it was notified
    reader.get();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn collection_readers_still_see_structural_changes() {
    let store = ArcStore::new(Page { rows: vec![1, 2] });
    let rows = store.clone().rows();
    let runs = Arc::new(AtomicUsize::new(0));
    let reader = ArcMemo::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            rows.clone().into_iter().count()
        }
    });
    assert_eq!(reader.get(), 2);

    store.patch(Page { rows: vec![2] });

    assert_eq!(reader.get(), 1);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[derive(Store, Patch)]
struct Table {
    #[store(key: u32 = |line| line.id)]
    lines: Vec<Line>,
}

#[derive(Store, Patch, Clone, PartialEq, Debug)]
struct Line {
    id: u32,
    text: String,
}

fn line(id: u32, text: &str) -> Line {
    Line {
        id,
        text: text.into(),
    }
}

#[test]
fn a_changed_row_still_reruns_its_reader_alongside_a_removal() {
    let store = ArcStore::new(Table {
        lines: vec![line(1, "a"), line(2, "b")],
    });

    assert_eq!(store.clone().lines().into_iter().count(), 2);
    let row = store.clone().lines().at_key(2);
    let runs = Arc::new(AtomicUsize::new(0));
    let reader = ArcMemo::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            row.try_get().map(|line| line.text)
        }
    });
    assert_eq!(reader.get().as_deref(), Some("b"));

    store.patch(Table {
        lines: vec![line(2, "B")],
    });

    assert_eq!(reader.get().as_deref(), Some("B"));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}
