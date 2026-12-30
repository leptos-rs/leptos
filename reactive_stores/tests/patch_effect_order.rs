use any_spawner::Executor;
use reactive_graph::{effect::Effect, owner::Owner, traits::Get};
use reactive_stores::{Patch, Store};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Store, Patch, PartialEq)]
struct Page {
    selected: u32,
    visible: bool,
    #[store(key: u32 = |id| *id)]
    rows: Vec<u32>,
}

#[test]
fn patch_hides_child_before_it_reads_the_new_selection() {
    check(|page| page.selected().get());
}

#[test]
fn patch_hides_child_before_it_reads_the_new_collection() {
    // Collection changes and ordinary field updates use separate trigger lists.
    check(|page| page.rows().into_iter().count() as u32);
}

fn check(read: impl Fn(Store<Page>) -> u32 + 'static) {
    _ = Executor::init_futures_executor();
    let root = Owner::new();
    root.set();
    let page = Store::new(Page {
        selected: 1,
        visible: true,
        rows: vec![1],
    });
    let child = root.child();
    let cleanup = child.clone();
    Effect::new(move |_| {
        if !page.visible().get() {
            cleanup.cleanup();
        }
    });
    let last = Rc::new(Cell::new(0));
    child.with(|| {
        let last = last.clone();
        Effect::new(move |_| last.set(read(page)))
    });
    Executor::poll_local();
    assert_eq!(last.get(), 1);

    page.patch(Page {
        selected: 2,
        visible: false,
        rows: vec![1, 2],
    });
    Executor::poll_local();
    assert_eq!(last.get(), 1);
}
