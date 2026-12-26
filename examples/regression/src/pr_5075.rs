use futures::channel::oneshot;
use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::hooks::use_navigate;
use leptos_router::path;
use leptos_router::{Lazy, LazyRoute, MatchNestedRoutes};
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/5075
//
// A navigation to a page in a new layout holds the previous page until the
// page has loaded, as it does for a page in the layout on screen, and a
// navigation away from the fallback holds the fallback. The pages wait for
// gates that buttons release.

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
            <Route path=path!("fallback/*any") view=Router5075/>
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

// a router of its own, mounted in the browser, which starts on its fallback
#[component]
fn Router5075() -> impl IntoView {
    let (mounted, set_mounted) = signal(false);
    let (is_routing, set_is_routing) = signal(false);
    let fallback = || view! { <p id="result">"not found"</p> };
    view! {
        <button id="mount" on:click=move |_| set_mounted.set(true)>"mount"</button>
        <button id="release-page" on:click=|_| release("page")>"release-page"</button>
        <button id="release-other" on:click=|_| release("other")>"release-other"</button>
        <button id="release-chunk" on:click=|_| release("chunk")>"release-chunk"</button>
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <Show when=move || mounted.get()>
            <Router base="/5075/fallback" set_is_routing>
                <Navigate5075/>
                <Routes fallback>
                    <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                    <ParentRoute path=path!("layout") view=Layout5075>
                        <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                    </ParentRoute>
                    <ParentRoute path=path!("lazy") view={Lazy::<LazyLayout5075>::new()}>
                        <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                        <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                        <Route path=path!("id/:id") view=|| view! { <Gated5075 name="page"/> }/>
                    </ParentRoute>
                </Routes>
            </Router>
        </Show>
    }
}

// buttons that navigate, as a router mounted in another one does not follow
// links
#[component]
fn Navigate5075() -> impl IntoView {
    let navigate = use_navigate();
    [
        "page",
        "layout/other",
        "lazy/page",
        "lazy/other",
        "lazy/id/1",
        "lazy/id/2",
    ]
    .map(|path| {
        let navigate = navigate.clone();
        let id = format!("to-{}", path.replace('/', "-"));
        view! {
            <button id=id on:click=move |_| navigate(&format!("/{path}"), Default::default())>
                {path}
            </button>
        }
    })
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

// a lazy layout, whose code loads when the gate "chunk" is released
#[derive(Clone)]
struct LazyLayout5075;

impl LazyRoute for LazyLayout5075 {
    fn data() -> Self {
        Self
    }

    async fn view(_this: Self) -> AnyView {
        view! { <Layout5075/> }.into_any()
    }

    async fn preload() {
        gate("chunk").await
    }
}
