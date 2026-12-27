use futures::channel::oneshot;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::hooks::use_navigate;
use leptos_router::hooks::use_params_map;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/5075
//
// A navigation holds what is on screen until the new page has loaded. The
// pages wait for gates that buttons release.

#[component]
pub fn Routes5075() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5075") view=Outlet>
            <Route path=path!("suspend") view=Suspend5075/>
            <ParentRoute path=path!("team/:id") view=Team5075>
                <Route path=path!("*any") view=|| view! { <p id="member">"member"</p> }/>
            </ParentRoute>
            <Route path=path!("router/*any") view=Router5075/>
        </ParentRoute>
    }
    .into_inner()
}

// a `Suspend` that is cleaned up between the end of its load and its render,
// which waits a tick
#[component]
fn Suspend5075() -> impl IntoView {
    let shown = RwSignal::new(true);
    let loads = RwSignal::new(0);
    let rendered_late = RwSignal::new(false);
    let load = move || {
        let loads = loads.get();
        Suspend::new(async move {
            if loads > 0 {
                spawn_local(async move { shown.set(false) });
            }
            move || {
                if !shown.get_untracked() {
                    rendered_late.set(true);
                }
                "loaded"
            }
        })
    };
    view! {
        <button id="load" on:click=move |_| loads.update(|n| *n += 1)>"load"</button>
        <p>"shown: " <span id="shown">{move || shown.get().to_string()}</span></p>
        <p>"rendered late: " <span id="late">{move || rendered_late.get().to_string()}</span></p>
        <Show when=move || shown.get()>{load}</Show>
    }
}

// a page with a <Routes> of its own
#[component]
fn Team5075() -> impl IntoView {
    let team = || use_params_map().read().get("id");
    view! {
        <Routes fallback=move || view! { <p id="result">"team " {team}</p> <Outlet/> }>
            <Route path=path!("5075/team/:any/list") view=|| view! { <p id="result">"list"</p> }/>
        </Routes>
        <p id="after">"team " {team}</p>
    }
}

// a router of its own, which is mounted in the browser
#[component]
fn Router5075() -> impl IntoView {
    let (mounted, set_mounted) = signal(false);
    let (is_routing, set_is_routing) = signal(false);
    view! {
        <button id="mount" on:click=move |_| set_mounted.set(true)>"mount"</button>
        <button id="unmount" on:click=move |_| set_mounted.set(false)>"unmount"</button>
        {["page"].map(release_button)}
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <Show when=move || mounted.get()>
            <Router base="/5075/router" set_is_routing>
                <Navigate5075/>
                <Routes fallback=|| view! { <p id="result">"not found"</p> }>
                    <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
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
    ["page"].map(|path| {
        let navigate = navigate.clone();
        let id = format!("to-{}", path.replace('/', "-"));
        view! {
            <button id=id on:click=move |_| navigate(&format!("/{path}"), Default::default())>
                {path}
            </button>
        }
    })
}

// shows its name once the gate `name` has been released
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

// a button that releases every pending gate `name`
fn release_button(name: &'static str) -> impl IntoView {
    let release = move |_| {
        let gates = GATES.take();
        for (gate, tx) in gates {
            if gate == name {
                _ = tx.send(());
            } else {
                GATES.with_borrow_mut(|gates| gates.push((gate, tx)));
            }
        }
    };
    view! { <button id=format!("release-{name}") on:click=release>{name}</button> }
}
