use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

#[component]
pub fn RoutesKeyedLists() -> impl MatchNestedRoutes + Clone {
    view! { <Route path=path!("keyed-lists") view=PageKeyedLists/> }
        .into_inner()
}

#[component]
fn PageKeyedLists() -> impl IntoView {
    let names = RwSignal::new(vec!["a", "b", "c"]);
    let numbers = RwSignal::new(vec![1u32, 2, 3]);
    let selected = RwSignal::new(None::<&'static str>);

    view! {
        <button id="reverse" on:click=move |_| {
            names.write().reverse();
            numbers.write().reverse();
        }>"reverse"</button>
        <button id="remove" on:click=move |_| {
            names.write().retain(|name| *name != "b");
            numbers.write().retain(|number| *number != 2);
        }>"remove"</button>
        <button id="insert" on:click=move |_| {
            names.write().insert(1, "d");
            numbers.write().insert(1, 4);
        }>"insert"</button>
        <button id="clear" on:click=move |_| {
            names.write().clear();
            numbers.write().clear();
        }>"clear"</button>
        <button id="select-x" on:click=move |_| selected.set(Some("x"))>"x"</button>
        <button id="select-y" on:click=move |_| selected.set(Some("y"))>"y"</button>
        <button id="select-none" on:click=move |_| selected.set(None)>"none"</button>

        <p id="names">
            <For each=move || names.get() key=|name| *name let:name>
                <Row name/>
            </For>
            "end"
        </p>
        <p id="numbers">
            <ForEnumerate each=move || numbers.get() key=|number| *number let(index, number)>
                <span>{move || index.get()} "=" {number} ";"</span>
            </ForEnumerate>
            "end"
        </p>
        <p id="selected">
            <ShowLet some=selected fallback=|| "nothing" let:name>
                {name}
            </ShowLet>
        </p>
    }
}

/// Keeps its own count, which only survives an update if the list keeps the row.
#[component]
fn Row(name: &'static str) -> impl IntoView {
    let count = RwSignal::new(0);
    view! {
        <span id=format!("row-{name}") on:click=move |_| *count.write() += 1>
            {name}
            {count}
            ";"
        </span>
    }
}
