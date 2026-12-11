use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Routes;
use leptos_router::path;
use leptos_router::Lazy;
use leptos_router::LazyRoute;
use leptos_router::MatchNestedRoutes;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

// https://github.com/leptos-rs/leptos/pull/5042

#[component]
pub fn Routes5042() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5042") view=Links5042>
            <Route path=path!("") view=|| ()/>
            <Route path=path!("*any") view=Nested5042/>
        </ParentRoute>
    }
    .into_inner()
}

#[component]
fn Links5042() -> impl IntoView {
    view! {
        <a href="/5042/nowhere">"nowhere"</a>
        <a href="/5042/static">"static"</a>
        <a href="/5042/slow">"slow"</a>
        <a href="/5042/slow/child">"slow child"</a>
        <a href="/5042/sync/slow">"sync slow"</a>
        <a href="/5042/sync/static">"sync static"</a>
        <Outlet/>
    }
}

// a <Routes> of its own, so that it has a fallback and is first built in the
// browser, when the app navigates to it
#[component]
fn Nested5042() -> impl IntoView {
    view! {
        <Routes fallback=|| view! { <p id="result">"not found"</p> }>
            <Route path=path!("/5042/static") view=|| view! { <p id="result">"static"</p> }/>
            <ParentRoute path=path!("/5042/slow") view={Lazy::<Slow5042>::new()}>
                <Route path=path!("") view=|| view! { <p id="result">"slow"</p> }/>
                <Route path=path!("child") view=|| view! { <p id="result">"child"</p> }/>
            </ParentRoute>
            <ParentRoute path=path!("/5042/sync") view=Sync5042>
                <Route path=path!("slow") view={Lazy::<Slow5042>::new()}/>
                <Route path=path!("static") view=|| view! { <p id="result">"sync static"</p> }/>
            </ParentRoute>
        </Routes>
    }
}

/// A layout that tells how many times it has been rendered.
#[component]
fn Sync5042() -> impl IntoView {
    static RENDERED: AtomicUsize = AtomicUsize::new(0);
    let rendered = RENDERED.fetch_add(1, Ordering::Relaxed) + 1;
    view! {
        <p id="rendered">{rendered}</p>
        <Outlet/>
    }
}

/// A route that takes a while to load.
#[derive(Clone)]
struct Slow5042;

impl LazyRoute for Slow5042 {
    fn data() -> Self {
        Self
    }

    async fn preload() {
        _ = delay_5042().await;
    }

    async fn view(_this: Self) -> AnyView {
        view! { <Outlet/> }.into_any()
    }
}

#[server]
async fn delay_5042() -> Result<(), ServerFnError> {
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    Ok(())
}
