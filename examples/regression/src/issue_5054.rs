use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::components::Routes;
use leptos_router::hooks::use_query_map;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/5054

#[component]
pub fn Routes5054() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("5054/*any") view=Nested5054/>
    }
    .into_inner()
}

// a <Routes> of its own, so that it has a fallback with state
#[component]
fn Nested5054() -> impl IntoView {
    view! {
        <Routes fallback=NotFound5054>
            <Route path=path!("/5054/found") view=|| "found"/>
        </Routes>
    }
}

#[component]
fn NotFound5054() -> impl IntoView {
    let clicks = RwSignal::new(0);
    let query = use_query_map();
    view! {
        <a href="/5054/missing?q=2">"query"</a>
        <button id="click" on:click=move |_| clicks.update(|n| *n += 1)>"click"</button>
        <p id="result">
            {move || {
                format!(
                    "q={} clicks={}",
                    query.read().get("q").unwrap_or_default(),
                    clicks.get(),
                )
            }}
        </p>
    }
}
