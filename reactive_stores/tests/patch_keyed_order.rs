//! When a patch removes a row from a keyed list, whatever iterates over the
//! list must be notified before the row's own effects, so that it can dispose
//! of the row before they try to read it.

use any_spawner::Executor;
use reactive_graph::{
    computed::ArcMemo,
    effect::{Effect, ImmediateEffect},
    owner::Owner,
    traits::{Get, GetUntracked, With},
};
use reactive_stores::{Patch, Store};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Store, Patch)]
struct Page {
    // declared before the lists, so it is patched first
    total: u32,
    #[store(key: u32 = |row| row.id)]
    a: Vec<Row>,
    #[store(key: u32 = |row| row.id)]
    b: Vec<Row>,
}

#[derive(Store, Patch, Clone)]
struct Row {
    id: u32,
    text: String,
}

fn row(id: u32, text: &str) -> Row {
    Row {
        id,
        text: text.into(),
    }
}

fn rows(ids: &[u32]) -> Vec<Row> {
    ids.iter().map(|id| row(*id, "")).collect()
}

fn page(total: u32, a: &[u32], b: &[u32]) -> Page {
    Page {
        total,
        a: rows(a),
        b: rows(b),
    }
}

async fn tick() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

/// Mounts a row as `<For>` would, disposing of it once it leaves the list.
/// The result is set to `true` if the row's effect runs after its removal.
fn mount_row(
    in_list: impl Fn() -> bool + Send + Sync + 'static,
    read_row: impl Fn() -> bool + Send + Sync + 'static,
) -> Arc<AtomicBool> {
    let row_owner = Owner::current().unwrap().child();
    Effect::new_sync({
        let row_owner = row_owner.clone();
        move |_| {
            if !in_list() {
                row_owner.cleanup();
            }
        }
    });
    let ran_without_row = Arc::new(AtomicBool::new(false));
    row_owner.with(|| {
        let ran_without_row = ran_without_row.clone();
        Effect::new_sync(move |_| {
            if !read_row() {
                ran_without_row.store(true, Ordering::SeqCst);
            }
        });
    });
    ran_without_row
}

fn set_up() -> (Owner, Store<Page>) {
    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    (owner, Store::new(page(2, &[1, 2], &[1, 2])))
}

#[tokio::test]
async fn removed_row_that_reads_an_earlier_sibling_field_does_not_run() {
    let (_owner, store) = set_up();
    let ran = mount_row(
        move || store.a().get().iter().any(|row| row.id == 1),
        move || {
            store.total().get();
            store.a().at_key(1).try_get().is_some()
        },
    );
    tick().await;

    store.patch(page(1, &[2], &[1, 2]));
    tick().await;

    assert!(!ran.load(Ordering::SeqCst));
}

#[tokio::test]
async fn removed_rows_of_two_lists_that_read_the_whole_store_do_not_run() {
    let (_owner, store) = set_up();
    let ran_a = mount_row(
        move || store.a().get().iter().any(|row| row.id == 1),
        move || {
            store.with(|_| ());
            store.a().at_key(1).try_get().is_some()
        },
    );
    let ran_b = mount_row(
        move || store.b().get().iter().any(|row| row.id == 1),
        move || {
            store.with(|_| ());
            store.b().at_key(1).try_get().is_some()
        },
    );
    tick().await;

    store.patch(page(2, &[2], &[2]));
    tick().await;

    assert!(!ran_a.load(Ordering::SeqCst));
    assert!(!ran_b.load(Ordering::SeqCst));
}

#[tokio::test]
async fn row_removed_by_patching_the_list_itself_does_not_run() {
    let (_owner, store) = set_up();
    let ran = mount_row(
        move || store.a().get().iter().any(|row| row.id == 1),
        move || {
            store.with(|_| ());
            store.a().at_key(1).try_get().is_some()
        },
    );
    tick().await;

    store.a().patch(rows(&[2]));
    tick().await;

    assert!(!ran.load(Ordering::SeqCst));
}

/// An `ImmediateEffect` that iterates over the list updates its keys while the
/// patch is still notifying. The changed row must be notified regardless.
#[test]
fn changed_row_is_notified_if_keys_update_while_notifying() {
    let owner = Owner::new();
    owner.set();
    let store = Store::new(page(0, &[1, 2], &[]));
    let _list = ImmediateEffect::new(move || {
        _ = store.a().into_iter().count();
    });
    let text = ArcMemo::new(move |_| store.a().at_key(2).text().get());
    assert_eq!(text.get_untracked(), "");

    store.patch(Page {
        a: vec![row(2, "new"), row(1, "")],
        ..page(0, &[], &[])
    });

    assert_eq!(text.get_untracked(), "new");
}
