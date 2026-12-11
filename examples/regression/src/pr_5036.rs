use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::hooks::query_signal;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/pull/5036

#[component]
pub fn Routes5036() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5036") view=Links5036>
            <Route path=path!("") view=|| ()/>
            <Route path=path!("list") view=|| "list"/>
            <Route path=path!("detail") view=|| "detail"/>
            <Route path=path!("query") view=QuerySignal5036/>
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
        <a href="/5036/query">"query"</a>
        <Outlet/>
    }
}

#[component]
fn QuerySignal5036() -> impl IntoView {
    let (page_in_url, set_page_in_url) = query_signal::<i32>("page");
    let (page, set_page) = signal(0);
    Effect::new(move |_| set_page_in_url.set(Some(page.get())));

    view! {
        <button id="twice" on:click=move |_| {
            set_page.set(1);
            // the effect runs for both values before the next frame
            queue_microtask(move || set_page.set(2));
        }>"twice"</button>
        <p id="page_in_url">{move || page_in_url.get()}</p>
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
