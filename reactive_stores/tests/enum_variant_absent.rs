use reactive_graph::{
    computed::ArcMemo,
    traits::{Get, GetUntracked, Set, With},
};
use reactive_stores::{ArcStore, Patch, Store};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Store, Patch)]
enum Screen {
    Active(u32),
    Editing { value: u32 },
    Inactive,
}

#[test]
fn named_payload_is_absent_until_its_variant_returns() {
    let store = ArcStore::new(Screen::Editing { value: 1 });
    let payload = store.clone().editing_value().unwrap();
    assert_eq!(payload.try_get(), Some(1));
    store.patch(Screen::Inactive);

    assert_eq!(payload.try_get(), None);

    store.patch(Screen::Editing { value: 2 });
    assert_eq!(payload.try_get(), Some(2));
    payload.set(3);
    assert_eq!(payload.try_get(), Some(3));
}

#[test]
fn refused_old_payload_write_does_not_wake_the_store_reader() {
    let store = ArcStore::new(Screen::Active(1));
    let payload = store.clone().active_0().unwrap();
    store.patch(Screen::Inactive);

    let runs = Arc::new(AtomicUsize::new(0));
    let reader = ArcMemo::new({
        let store = store.clone();
        let runs = runs.clone();
        move |_| {
            store.with(|screen| {
                runs.fetch_add(1, Ordering::Relaxed);
                matches!(screen, Screen::Inactive)
            })
        }
    });
    assert!(reader.get_untracked());
    payload.set(2);
    assert!(reader.get_untracked());
    assert_eq!(runs.load(Ordering::Relaxed), 1);
}
