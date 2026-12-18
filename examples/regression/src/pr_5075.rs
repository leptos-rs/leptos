use futures::channel::oneshot;
use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/5075
//
// A navigation to a page in a new layout holds the previous page until the
// page has loaded, as it does for a page in the layout on screen. The pages
// wait for gates that buttons release.

#[component]
pub fn Routes5075() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5075") view=Outlet>
            <ParentRoute path=path!("links") view=Links5075>
                <Route path=path!("") view=|| view! { <p id="result">"home"</p> }/>
                <ParentRoute path=path!("layout") view=Layout5075>
                    <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                    <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                </ParentRoute>
            </ParentRoute>
        </ParentRoute>
    }
    .into_inner()
}

// the app's router only completes a link click once it shows the page
#[component]
fn Links5075() -> impl IntoView {
    let is_routing = expect_context::<ReadSignal<bool>>();
    view! {
        <a href="/5075/links/layout/page">"page"</a>
        " "
        <a href="/5075/links/layout/other">"other"</a>
        <button id="release-page" on:click=|_| release("page")>"release-page"</button>
        <button id="release-other" on:click=|_| release("other")>"release-other"</button>
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <Outlet/>
    }
}

#[component]
fn Layout5075() -> impl IntoView {
    view! {
        <p id="layout">"layout"</p>
        <Outlet/>
    }
}

// shows `name` once the gate `name` has been released
#[component]
fn Gated5075(name: &'static str) -> impl IntoView {
    let loaded = AsyncDerived::new(move || async move {
        gate(name).await;
        name
    });
    view! {
        <Suspense fallback=|| view! { <p id="result">"loading"</p> }>
            <p id="result">{move || Suspend::new(async move { loaded.await })}</p>
        </Suspense>
    }
}

thread_local! {
    static GATES: RefCell<Vec<(&'static str, oneshot::Sender<()>)>> =
        const { RefCell::new(Vec::new()) };
}

async fn gate(name: &'static str) {
    let (tx, rx) = oneshot::channel();
    GATES.with_borrow_mut(|gates| gates.push((name, tx)));
    _ = rx.await;
}

// releases every pending gate `name`
fn release(name: &str) {
    let released = GATES.with_borrow_mut(|gates| {
        let mut released = Vec::new();
        while let Some(index) = gates.iter().position(|(gate, _)| *gate == name)
        {
            released.push(gates.remove(index).1);
        }
        released
    });
    for tx in released {
        _ = tx.send(());
    }
}
