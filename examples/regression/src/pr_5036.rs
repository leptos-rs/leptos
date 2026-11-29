use leptos::prelude::*;
use leptos_router::{
    components::{Outlet, ParentRoute, Route, Router, Routes},
    hooks::query_signal,
    path, MatchNestedRoutes,
};

// https://github.com/leptos-rs/leptos/pull/5036

#[component]
pub fn Routes5036() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5036") view=Links5036>
            <Route path=path!("") view=|| ()/>
            <Route path=path!("list") view=|| "list"/>
            <Route path=path!("detail") view=|| "detail"/>
            <Route path=path!("base/*any") view=BaseRouter5036/>
        </ParentRoute>
    }
    .into_inner()
}

#[component]
fn Links5036() -> impl IntoView {
    view! {
        <a href="/5036/list">"list"</a>
        <a href="/5036/detail">"detail"</a>
        <Outlet/>
    }
}

// the app's own <Router> has no base
#[component]
fn BaseRouter5036() -> impl IntoView {
    view! {
        <Router base="/5036/base">
            <Routes fallback=|| "not found">
                <Route path=path!("page") view=BasePage5036/>
            </Routes>
        </Router>
    }
}

#[component]
fn BasePage5036() -> impl IntoView {
    let (count, set_count) = query_signal::<i32>("count");

    view! {
        <button id="count_one" on:click=move |_| set_count.set(Some(1))>"count 1"</button>
        <p id="count">{move || count.get()}</p>
    }
}
