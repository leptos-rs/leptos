use futures::channel::oneshot;
use leptos::prelude::*;
use leptos_router::components::FlatRoutes;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::hooks::use_navigate;
use leptos_router::path;
use leptos_router::Lazy;
use leptos_router::LazyRoute;
use leptos_router::MatchNestedRoutes;
use std::cell::Cell;
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/4861
//
// When a router is built on the client, its first matched route renders
// asynchronously. If that route is lazy and slow, the stale initial view
// shouldn't overwrite a navigation that happens while it's loading.

#[component]
pub fn Routes4861() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("4861") view=Outlet>
            <Route path=path!("flat/*any") view=|| view! { <Race4861 flat=true/> }/>
            <Route path=path!("nested/*any") view=|| view! { <Race4861 flat=false/> }/>
        </ParentRoute>
    }
    .into_inner()
}

thread_local! {
    static RELEASED: Cell<bool> = const { Cell::new(false) };
    static WAITERS: RefCell<Vec<oneshot::Sender<()>>> =
        const { RefCell::new(Vec::new()) };
}

async fn slow_chunk() {
    if RELEASED.get() {
        return;
    }
    let (tx, rx) = oneshot::channel();
    WAITERS.with_borrow_mut(|waiters| waiters.push(tx));
    _ = rx.await;
}

fn release_slow_chunk() {
    RELEASED.set(true);
    for tx in WAITERS.take() {
        _ = tx.send(());
    }
}

#[derive(Clone)]
struct SlowC;

impl LazyRoute for SlowC {
    fn data() -> Self {
        Self
    }

    async fn view(_this: Self) -> AnyView {
        slow_chunk().await;
        view! { <p id="race_view">"C"</p> }.into_any()
    }

    async fn preload() {
        slow_chunk().await;
    }
}

#[component]
fn ViewB() -> impl IntoView {
    view! { <p id="race_view">"B"</p> }
}

#[component]
fn NavigateToB() -> impl IntoView {
    let navigate = use_navigate();
    view! { <button id="navigate_b" on:click=move |_| navigate("/b", Default::default())>"b"</button> }
}

#[component]
fn Race4861(flat: bool) -> impl IntoView {
    let base = if flat { "/4861/flat" } else { "/4861/nested" };
    let (mounted, set_mounted) = signal(false);

    view! {
        <button id="mount" on:click=move |_| set_mounted.set(true)>"mount"</button>
        <button id="release" on:click=|_| release_slow_chunk()>"release"</button>
        <Show when=move || mounted.get()>
            <Router base>
                <NavigateToB/>
                {if flat {
                    view! {
                        <FlatRoutes fallback=|| "not found">
                            <Route path=path!("c") view={Lazy::<SlowC>::new()}/>
                            <Route path=path!("b") view=ViewB/>
                        </FlatRoutes>
                    }
                        .into_any()
                } else {
                    view! {
                        <Routes fallback=|| "not found">
                            <Route path=path!("c") view={Lazy::<SlowC>::new()}/>
                            <Route path=path!("b") view=ViewB/>
                        </Routes>
                    }
                        .into_any()
                }}
            </Router>
        </Show>
    }
}
