use reactive_graph::{
    computed::ArcMemo,
    traits::{Get, GetUntracked, Set},
};
use reactive_stores::{ArcStore, Patch, Store};

#[derive(Store, Patch)]
struct Table {
    #[store(key: u32 = |line| line.id)]
    lines: Vec<Line>,
}

#[derive(Store, Patch, Clone)]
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
fn parent_patch_changes_a_row_read_only_by_key() {
    let store = ArcStore::new(Table {
        lines: vec![line(1, "a"), line(2, "b")],
    });
    let row = store.clone().lines().at_key(2).text();
    assert_eq!(row.get_untracked(), "b");

    store.patch(Table {
        lines: vec![line(1, "a"), line(2, "B")],
    });

    assert_eq!(row.get_untracked(), "B");
}

#[test]
fn keyed_patch_changes_a_row_read_only_by_key() {
    let store = ArcStore::new(Table {
        lines: vec![line(1, "a"), line(2, "b")],
    });
    let row = store.clone().lines().at_key(2).text();
    assert_eq!(row.get_untracked(), "b");

    store
        .clone()
        .lines()
        .patch(vec![line(1, "a"), line(2, "B")]);

    assert_eq!(row.get_untracked(), "B");
}

#[derive(Store, Patch)]
struct Book {
    #[store(key: String = |page| page.title.clone())]
    pages: Vec<Page>,
}

#[derive(Store, Patch, Clone)]
struct Page {
    title: String,
    #[store(key: u32 = |line| line.id)]
    lines: Vec<Line>,
}

fn page(title: &str, lines: Vec<Line>) -> Page {
    Page {
        title: title.into(),
        lines,
    }
}

#[test]
fn parent_patch_moving_a_keyed_row_keeps_its_inner_rows_reachable() {
    let store = ArcStore::new(Book {
        pages: vec![
            page("dropped", vec![line(1, "x")]),
            page("kept", vec![line(1, "gone"), line(2, "same")]),
        ],
    });
    let survivor = store
        .clone()
        .pages()
        .at_key("kept".into())
        .lines()
        .at_key(2)
        .text();
    assert_eq!(survivor.get_untracked(), "same");

    // "kept" moves from index 1 to index 0, and loses its line 1, so line 2
    // moves from index 1 to index 0 as well
    store.patch(Book {
        pages: vec![page("kept", vec![line(2, "same")])],
    });

    assert_eq!(survivor.get_untracked(), "same");
}

#[test]
fn parent_patch_changing_a_moved_rows_inner_row() {
    let store = ArcStore::new(Book {
        pages: vec![
            page("dropped", vec![line(1, "x")]),
            page("kept", vec![line(1, "gone"), line(2, "old")]),
        ],
    });
    let survivor = store
        .clone()
        .pages()
        .at_key("kept".into())
        .lines()
        .at_key(2)
        .text();
    assert_eq!(survivor.get_untracked(), "old");

    store.patch(Book {
        pages: vec![page("kept", vec![line(2, "new")])],
    });

    assert_eq!(survivor.get_untracked(), "new");
}

#[test]
fn parent_patch_reaches_inner_rows_when_segments_and_indices_differ() {
    let store = ArcStore::new(Book {
        pages: vec![
            page("dropped", vec![line(1, "x")]),
            page("kept", vec![line(1, "a"), line(2, "old")]),
        ],
    });
    // iterating creates keys for both pages: "dropped" gets segment 0 and
    // "kept" segment 1; after the patch, "kept" is at index 0 but keeps its
    // segment 1
    assert_eq!(store.clone().pages().into_iter().count(), 2);
    store
        .clone()
        .pages()
        .patch(vec![page("kept", vec![line(1, "a"), line(2, "old")])]);
    let survivor = store
        .clone()
        .pages()
        .at_key("kept".into())
        .lines()
        .at_key(2)
        .text();
    assert_eq!(survivor.get_untracked(), "old");

    store.patch(Book {
        pages: vec![page("kept", vec![line(2, "new")])],
    });

    assert_eq!(survivor.get_untracked(), "new");
}

// https://github.com/leptos-rs/leptos/issues/5044
fn patch_nested_list_of_added_row(add: impl FnOnce(&ArcStore<Book>, Book)) {
    let store = ArcStore::new(Book { pages: vec![] });
    // as a `<For>` would
    assert_eq!(store.clone().pages().into_iter().count(), 0);
    add(
        &store,
        Book {
            pages: vec![page("added", vec![])],
        },
    );
    let lines = store.clone().pages().at_key("added".into()).lines();
    let count = ArcMemo::new({
        let lines = lines.clone();
        move |_| lines.clone().into_iter().count()
    });
    assert_eq!(count.get(), 0);

    lines.patch(vec![line(7, "new")]);

    assert_eq!(count.get(), 1);
    assert_eq!(lines.at_key(7).text().get_untracked(), "new");
}

#[test]
fn keyed_patch_reaches_the_nested_list_of_a_row_added_by_set() {
    patch_nested_list_of_added_row(|store, book| store.set(book));
}

#[test]
fn keyed_patch_reaches_the_nested_list_of_a_row_added_by_patch() {
    patch_nested_list_of_added_row(|store, book| store.patch(book));
}
