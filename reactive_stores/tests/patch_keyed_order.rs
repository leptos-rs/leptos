//! After a parent patch removes a row, the row's reader must not run before
//! what iterates its keyed list has dropped it, even when the reader also
//! reads a value the same patch changed elsewhere.

use any_spawner::Executor;
use reactive_graph::{
    effect::Effect,
    owner::Owner,
    traits::{Get, Read, With},
};
use reactive_stores::{KeyedSubfield, Patch, Store, StoreField};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

async fn tick() {
    tokio::time::sleep(Duration::from_micros(10)).await;
}

#[derive(Store, Patch)]
struct Page {
    total: u32,
    #[store(key: u32 = |row| row.id)]
    a: Vec<Line>,
    #[store(key: u32 = |row| row.id)]
    b: Vec<Line>,
}

#[derive(Store, Patch)]
struct Line {
    id: u32,
    text: String,
}

fn page(total: u32, a: &[u32], b: &[u32]) -> Page {
    let lines = |ids: &[u32]| {
        ids.iter()
            .map(|&id| Line {
                id,
                text: "x".into(),
            })
            .collect()
    };
    Page {
        total,
        a: lines(a),
        b: lines(b),
    }
}

type Rows<Inner> = KeyedSubfield<Inner, Page, u32, Vec<Line>>;

/// Mounts rows 1 and 2 of a list as `<For>` does: a list effect drops the
/// owner of a row whose key left, and each row's reader runs `also` before
/// reading its row. Records the ids of readers that ran without their row.
fn mount<Inner>(
    rows: Rows<Inner>,
    also: impl Fn() + Clone + Send + Sync + 'static,
    ran_without_row: &Arc<Mutex<Vec<u32>>>,
) where
    Rows<Inner>: StoreField<Value = Vec<Line>> + Clone + Send + Sync + 'static,
    Inner: StoreField<Value = Page> + Clone + Send + Sync + 'static,
{
    let owner = Owner::current().unwrap();
    let row_owners: Arc<Mutex<HashMap<u32, Owner>>> = Default::default();
    {
        let (rows, row_owners) = (rows.clone(), row_owners.clone());
        Effect::new_sync(move |_| {
            rows.track_field();
            let keys: Vec<u32> =
                rows.reader().unwrap().iter().map(|row| row.id).collect();
            row_owners.lock().unwrap().retain(|id, row_owner| {
                let kept = keys.contains(id);
                if !kept {
                    row_owner.cleanup();
                }
                kept
            });
        });
    }
    for id in [1, 2] {
        let row_owner = owner.child();
        let row = rows.clone().at_key(id);
        let (also, ran_without_row) = (also.clone(), ran_without_row.clone());
        row_owner.with(|| {
            Effect::new_sync(move |_| {
                also();
                if row.clone().text().try_read().is_none() {
                    ran_without_row.lock().unwrap().push(id);
                }
            });
        });
        row_owners.lock().unwrap().insert(id, row_owner);
    }
}

/// The reader also reads a field declared before the list.
#[tokio::test]
async fn a_removed_rows_reader_of_a_sibling_field_runs_after_the_list_drops_it()
{
    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    let store = Store::new(page(2, &[1, 2], &[]));
    let ran_without_row = Arc::new(Mutex::new(Vec::new()));
    mount(store.a(), move || _ = store.total().get(), &ran_without_row);
    tick().await;

    store.patch(page(1, &[2], &[]));
    tick().await;

    assert_eq!(*ran_without_row.lock().unwrap(), Vec::<u32>::new());
}

/// One patch removes a row from each of two lists, and the readers also
/// read the whole page.
#[tokio::test]
async fn removed_rows_of_two_lists_run_after_both_lists_drop_them() {
    _ = Executor::init_tokio();
    let owner = Owner::new();
    owner.set();
    let store = Store::new(page(0, &[1, 2], &[1, 2]));
    let ran_without_row = Arc::new(Mutex::new(Vec::new()));
    mount(store.a(), move || store.with(|_| ()), &ran_without_row);
    mount(store.b(), move || store.with(|_| ()), &ran_without_row);
    tick().await;

    store.patch(page(0, &[2], &[2]));
    tick().await;

    assert_eq!(*ran_without_row.lock().unwrap(), Vec::<u32>::new());
}
