use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;
use reactive_stores::Field;
use reactive_stores::Store;

// https://github.com/leptos-rs/leptos/issues/5045
// https://github.com/leptos-rs/leptos/issues/5061

#[derive(Store, Clone)]
struct Page5045 {
    #[store(key: u32 = |row| row.id)]
    rows: Vec<Row5045>,
}

#[derive(Store, Clone)]
struct Row5045 {
    id: u32,
    label: String,
}

fn row(id: u32) -> Row5045 {
    Row5045 {
        id,
        label: ["zero", "one", "two", "three"][id as usize].to_string(),
    }
}

#[component]
pub fn Routes5045() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5045") view=Links5045>
            <Route path=path!("") view=|| view! { <List5045 whole_store=true/> }/>
            <Route path=path!("own-row") view=|| view! { <List5045 whole_store=false/> }/>
            <Route path=path!("two-lists") view=TwoLists5045/>
        </ParentRoute>
    }
    .into_inner()
}

#[component]
fn Links5045() -> impl IntoView {
    view! {
        <a href="/5045">"whole store"</a>
        <a href="/5045/own-row">"own row"</a>
        <a href="/5045/two-lists">"two lists"</a>
        <Outlet/>
    }
}

#[component]
fn List5045(whole_store: bool) -> impl IntoView {
    let store = Store::new(Page5045 {
        rows: vec![row(1), row(2)],
    });
    let stale_reads = RwSignal::new(0);

    view! {
        <button id="add-3" on:click=move |_| store.update(|page| page.rows.push(row(3)))>
            "add row 3"
        </button>
        <button
            id="remove-1"
            on:click=move |_| store.update(|page| page.rows.retain(|row| row.id != 1))
        >
            "remove row 1"
        </button>
        <p id="stale-reads">{stale_reads}</p>
        <ul>
            <For each=move || store.rows() key=|row| row.id().get() let:row>
                <RowView5045 store row whole_store stale_reads/>
            </For>
        </ul>
    }
}

#[component]
fn RowView5045(
    store: Store<Page5045>,
    #[prop(into)] row: Field<Row5045>,
    whole_store: bool,
    stale_reads: RwSignal<usize>,
) -> impl IntoView {
    let id = row.id().get_untracked();

    let text = move || {
        let total = whole_store.then(|| store.with(|page| page.rows.len()));
        match (row.label().try_get(), total) {
            (Some(label), Some(total)) => format!("{label} of {total}"),
            (Some(label), None) => label,
            (None, _) => {
                *stale_reads.write() += 1;
                "missing".to_string()
            }
        }
    };

    view! { <li id=format!("row-{id}")>{text}</li> }
}

#[derive(Store, Clone)]
struct TwoLists5045 {
    #[store(key: u32 = |row| row.id)]
    other: Vec<Row5045>,
    group: Group5045,
}

#[derive(Store, Clone)]
struct Group5045 {
    #[store(key: u32 = |row| row.id)]
    rows: Vec<Row5045>,
}

fn two_lists(other: &[u32], group: &[u32]) -> TwoLists5045 {
    TwoLists5045 {
        other: other.iter().copied().map(row).collect(),
        group: Group5045 {
            rows: group.iter().copied().map(row).collect(),
        },
    }
}

#[component]
fn TwoLists5045() -> impl IntoView {
    let store = Store::new(two_lists(&[1, 2], &[1, 2]));
    let stale_reads = RwSignal::new(0);

    view! {
        <button id="remove-group-1" on:click=move |_| store.set(two_lists(&[1, 2], &[2]))>
            "remove row 1 from group"
        </button>
        <button id="remove-both-1" on:click=move |_| store.set(two_lists(&[2], &[2]))>
            "remove row 1 from both"
        </button>
        <p id="stale-reads">{stale_reads}</p>
        <ul>
            <For each=move || store.other() key=|row| row.id().get() let:row>
                <OtherRow5045 store row stale_reads/>
            </For>
        </ul>
        <ul>
            <For each=move || store.group().rows() key=|row| row.id().get() let:row>
                <GroupRow5045 store row stale_reads/>
            </For>
        </ul>
    }
}

#[component]
fn OtherRow5045(
    store: Store<TwoLists5045>,
    #[prop(into)] row: Field<Row5045>,
    stale_reads: RwSignal<usize>,
) -> impl IntoView {
    let id = row.id().get_untracked();

    let text = move || {
        let group_len = store.group().rows().with(|rows| rows.len());
        match row.label().try_get() {
            Some(label) => format!("{label} / {group_len}"),
            None => {
                *stale_reads.write() += 1;
                "missing".to_string()
            }
        }
    };

    view! { <li id=format!("other-{id}")>{text}</li> }
}

#[component]
fn GroupRow5045(
    store: Store<TwoLists5045>,
    #[prop(into)] row: Field<Row5045>,
    stale_reads: RwSignal<usize>,
) -> impl IntoView {
    let id = row.id().get_untracked();

    let text = move || {
        let other_len = store.other().with(|rows| rows.len());
        match row.label().try_get() {
            Some(label) => format!("{label} / {other_len}"),
            None => {
                *stale_reads.write() += 1;
                "missing".to_string()
            }
        }
    };

    view! { <li id=format!("group-{id}")>{text}</li> }
}
