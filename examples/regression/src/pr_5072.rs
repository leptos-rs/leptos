use futures::channel::oneshot;
use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::hooks::use_params_map;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/5072
//
// A navigation keeps waiting for its new child when the layout creates its
// `<Outlet/>` again while the child loads. The loads wait for gates that
// buttons release.

#[component]
pub fn Routes5072() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5072/:id") view=Layout5072>
            <Route path=path!("posts") view=|| view! { <p id="result">"posts"</p> }/>
            <Route path=path!("photos") view=Photos5072/>
        </ParentRoute>
    }
    .into_inner()
}

// loads its user again when its param changes, and creates its `<Outlet/>`
// again once the user has loaded
#[component]
fn Layout5072() -> impl IntoView {
    let params = use_params_map();
    let is_routing = expect_context::<ReadSignal<bool>>();
    let user = Resource::new(
        move || params.read().get("id"),
        |id| async move {
            // the first user is there at once
            if id.as_deref() != Some("1") {
                gate("user").await;
            }
            id
        },
    );
    view! {
        <a href="/5072/2/photos">"photos-2"</a>
        <button id="release-user" on:click=|_| release("user")>"release-user"</button>
        <button id="release-photos" on:click=|_| release("photos")>"release-photos"</button>
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <Suspense>
            {move || Suspend::new(async move {
                let id = user.await;
                view! {
                    <p>"user: " <span id="user">{id}</span></p>
                    <Outlet/>
                }
            })}
        </Suspense>
    }
}

// a page that is only chosen once the gate "photos" has been released
#[component]
fn Photos5072() -> impl IntoView {
    let loaded = AsyncDerived::new(|| gate("photos"));
    view! {
        <Suspense>
            <p id="result">
                {move || Suspend::new(async move {
                    loaded.await;
                    "photos"
                })}
            </p>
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
