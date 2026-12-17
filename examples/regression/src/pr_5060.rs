use futures::channel::oneshot;
use leptos::prelude::*;
use leptos_router::components::FlatRoutes;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::hooks::use_navigate;
use leptos_router::hooks::use_params_map;
use leptos_router::path;
use leptos_router::Lazy;
use leptos_router::LazyRoute;
use leptos_router::MatchNestedRoutes;
use std::cell::RefCell;

// https://github.com/leptos-rs/leptos/pull/5060
//
// Only the newest navigation completes: an earlier one that finishes
// loading clears neither `is_routing` nor the URL. The routes wait for gates
// that buttons release.

#[component]
pub fn Routes5060() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5060") view=Outlet>
            <Route path=path!("nested/*any") view=|| view! { <Router5060 flat=false/> }/>
            <Route path=path!("flat/*any") view=|| view! { <Router5060 flat=true/> }/>
            <ParentRoute path=path!("links") view=Links5060>
                <Route path=path!("") view=|| view! { <p id="result">"home"</p> }/>
                <Route path=path!("page") view=|| view! { <Gated5060 name="page"/> }/>
                <Route path=path!("other") view=|| view! { <Gated5060 name="other"/> }/>
            </ParentRoute>
            <ParentRoute path=path!("recreated/:id") view=Recreated5060>
                <Route path=path!("posts") view=|| view! { <p id="result">"posts"</p> }/>
                <Route path=path!("photos") view=|| view! { <Gated5060 name="photos"/> }/>
            </ParentRoute>
        </ParentRoute>
    }
    .into_inner()
}

// the app's router only completes a link click once it shows the page
#[component]
fn Links5060() -> impl IntoView {
    view! {
        <a href="/5060/links/page">"page"</a>
        <a href="/5060/links/other">"other"</a>
        {release_button("release-page", "page", true)}
        {release_button("release-other", "other", true)}
        <Outlet/>
    }
}

// a layout that creates its `<Outlet/>` again whenever its own param changes
#[component]
fn Recreated5060() -> impl IntoView {
    let params = use_params_map();
    let is_routing = expect_context::<ReadSignal<bool>>();
    view! {
        <a href="/5060/recreated/1/posts">"posts-1"</a>
        " "
        <a href="/5060/recreated/1/photos">"photos-1"</a>
        " "
        <a href="/5060/recreated/2/photos">"photos-2"</a>
        " "
        {release_button("release-photos", "photos", true)}
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        {move || {
            let id = params.read().get("id");
            view! {
                <p>"user: " <span id="user">{id}</span></p>
                <Outlet/>
            }
        }}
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

// releases the oldest pending gate `name`, or all of them
fn release(name: &str, all: bool) {
    let released = GATES.with_borrow_mut(|gates| {
        let mut released = Vec::new();
        while let Some(index) = gates.iter().position(|(gate, _)| *gate == name)
        {
            released.push(gates.remove(index).1);
            if !all {
                break;
            }
        }
        released
    });
    for tx in released {
        _ = tx.send(());
    }
}

fn release_button(
    id: &'static str,
    name: &'static str,
    all: bool,
) -> impl IntoView {
    view! { <button id=id on:click=move |_| release(name, all)>{id}</button> }
}

// a router of its own, mounted in the browser, so that nothing else sets
// its `is_routing`
#[component]
fn Router5060(flat: bool) -> impl IntoView {
    let base = if flat { "/5060/flat" } else { "/5060/nested" };
    let (mounted, set_mounted) = signal(false);
    let (is_routing, set_is_routing) = signal(false);
    let releases = [
        ("release-page-first", "page", false),
        ("release-page", "page", true),
        ("release-other", "other", true),
        ("release-item", "item", true),
        ("release-layout", "layout", true),
        ("release-y", "y", true),
    ]
    .map(|(id, name, all)| release_button(id, name, all));
    let fallback = || view! { <p id="result">"not found"</p> };

    view! {
        <button id="mount" on:click=move |_| set_mounted.set(true)>"mount"</button>
        {releases}
        <p id="is_routing">{move || is_routing.get().to_string()}</p>
        <Show when=move || mounted.get()>
            <Router base set_is_routing>
                <Navigate5060/>
                {if flat {
                    view! {
                        <FlatRoutes fallback>
                            <Route path=path!("") view=|| view! { <p id="result">"home"</p> }/>
                            <Route path=path!("page") view=|| view! { <Gated5060 name="page"/> }/>
                            <Route path=path!("other") view=|| view! { <Gated5060 name="other"/> }/>
                            <Route path=path!("item/:id") view=Item5060/>
                        </FlatRoutes>
                    }
                        .into_any()
                } else {
                    view! {
                        <Routes fallback>
                            <Route path=path!("") view=|| view! { <p id="result">"home"</p> }/>
                            <Route path=path!("page") view=|| view! { <Gated5060 name="page"/> }/>
                            <Route path=path!("other") view=|| view! { <Gated5060 name="other"/> }/>
                            // a layout that does not render its child routes
                            <ParentRoute path=path!("hidden") view=|| view! { <p id="result">"hidden"</p> }>
                                <Route path=path!("x") view=|| ()/>
                                <Route path=path!("y") view=|| ()/>
                                <ParentRoute path=path!("mid") view=Outlet>
                                    <Route path=path!("a") view=|| ()/>
                                    <Route path=path!("b") view=|| ()/>
                                </ParentRoute>
                            </ParentRoute>
                            <ParentRoute path=path!("layout") view={Lazy::<Layout5060>::new()}>
                                <Route path=path!("x") view=|| view! { <p id="result">"x"</p> }/>
                                <Route path=path!("y") view=|| view! { <Gated5060 name="y"/> }/>
                            </ParentRoute>
                            <ParentRoute path=path!("toggle") view=Toggle5060>
                                <Route path=path!("x") view=|| view! { <p id="result">"x"</p> }/>
                                <Route path=path!("y") view={Lazy::<Layout5060>::new()}/>
                            </ParentRoute>
                        </Routes>
                    }
                        .into_any()
                }}
            </Router>
        </Show>
    }
}

#[component]
fn Navigate5060() -> impl IntoView {
    let navigate = use_navigate();
    [
        "", "page", "other", "nowhere", "item/1", "item/2", "hidden/x",
        "hidden/y", "hidden/mid/a", "hidden/mid/b", "layout/x", "layout/y",
        "toggle/x", "toggle/y",
    ]
    .map(|path| {
        let navigate = navigate.clone();
        let id = format!("to-{}", if path.is_empty() { "home" } else { path })
            .replace('/', "-");
        view! {
            <button id=id on:click=move |_| navigate(&format!("/{path}"), Default::default())>
                {path}
            </button>
        }
    })
}

// a layout that can hide its child routes
#[component]
fn Toggle5060() -> impl IntoView {
    let (shown, set_shown) = signal(true);
    view! {
        <button id="hide-outlet" on:click=move |_| set_shown.set(false)>"hide"</button>
        <Show when=move || shown.get()>
            <Outlet/>
        </Show>
    }
}

// shows `name` once the gate `name` has been released
#[component]
fn Gated5060(name: &'static str) -> impl IntoView {
    let loaded = AsyncDerived::new(move || async move {
        gate(name).await;
        name
    });
    view! {
        <Suspense>
            <p id="result">{move || Suspend::new(async move { loaded.await })}</p>
        </Suspense>
    }
}

#[component]
fn Item5060() -> impl IntoView {
    let params = use_params_map();
    let loaded = AsyncDerived::new(|| gate("item"));
    view! {
        <Suspense>
            <p id="result">
                {move || Suspend::new(async move {
                    loaded.await;
                    params.read().get("id")
                })}
            </p>
        </Suspense>
    }
}

#[derive(Clone)]
struct Layout5060;

impl LazyRoute for Layout5060 {
    fn data() -> Self {
        Self
    }

    async fn preload() {
        gate("layout").await;
    }

    async fn view(_this: Self) -> AnyView {
        view! { <Outlet/> }.into_any()
    }
}
