use leptos::prelude::*;
use leptos_router::{
    components::{Outlet, ParentRoute, Route},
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
