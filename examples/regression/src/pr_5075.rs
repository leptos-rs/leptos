use futures::channel::oneshot;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Redirect;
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
use std::collections::HashMap;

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
            <Route path=path!("away") view=|| view! { <Gated5075 name="page"/> }/>
            <ParentRoute path=path!("links") view=Links5075>
                <Route path=path!("") view=|| view! { <p id="result">"home"</p> }/>
                <Route path=path!("data") view={Lazy::<LazyPage5075>::new()}/>
                <Route path=path!("first") view=first_5075/>
                <Route path=path!("second") view=second_5075/>
                <ParentRoute path=path!("layout") view=|| view! { <Layout5075 name="layout"/> }>
                    <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                    <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                    <Route path=path!("data") view={Lazy::<LazyPage5075>::new()}/>
                    <Route path=path!("error") view=Throws5075/>
                    <Route path=path!("item/:id") view=item_5075/>
                    <Route path=path!("version") view=version_5075/>
                </ParentRoute>
                <ParentRoute path=path!("hidden") view=Hidden5075>
                    <Route path=path!("data") view={Lazy::<LazyPage5075>::new()}/>
                    <Route path=path!("redirect") view=|| view! { <Redirect path="/5075/links"/> }/>
                    <Route path=path!("slow") view={Lazy::<SlowPage5075>::new()}/>
                </ParentRoute>
            </ParentRoute>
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
    let slow_loads = SLOW_LOADS.with(Clone::clone);
    view! {
        <button id="mount" on:click=move |_| set_mounted.set(true)>"mount"</button>
        <button id="unmount" on:click=move |_| set_mounted.set(false)>"unmount"</button>
        {["page", "other", "data", "item", "chunk", "slow"].map(release_button)}
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <p>"slow loads: " <span id="slow-loads">{move || slow_loads.get()}</span></p>
        <Show when=move || mounted.get()>
            <Router base="/5075/router" set_is_routing>
                <Navigate5075/>
                <Routes fallback=|| view! { <p id="result">"not found"</p> }>
                    <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                    <Route path=path!("late") view=|| view! { <p id="result">"late"</p> }/>
                    <Route path=path!("item/:id") view=item_5075/>
                    <ParentRoute path=path!("layout") view=|| view! { <Layout5075 name="layout"/> }>
                        <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                    </ParentRoute>
                    <ParentRoute path=path!("lazy") view={Lazy::<LazyLayout5075>::new()}>
                        <Route path=path!("page") view=|| view! { <Gated5075 name="page"/> }/>
                        <Route path=path!("other") view=|| view! { <Gated5075 name="other"/> }/>
                        <Route path=path!("item/:id") view=item_5075/>
                        <Route path=path!("redirect") view=|| view! { <Redirect path="/late"/> }/>
                        <Route path=path!("slow") view={Lazy::<SlowPage5075>::new()}/>
                        <ParentRoute path=path!("nested") view=|| view! { <Layout5075 name="nested"/> }>
                            <Route path=path!("data") view={Lazy::<LazyPage5075>::new()}/>
                        </ParentRoute>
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
        "item/1",
        "item/2",
        "layout/other",
        "lazy/page",
        "lazy/other",
        "lazy/item/1",
        "lazy/item/2",
        "lazy/redirect",
        "lazy/slow",
        "lazy/nested/data",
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

// the app's router only completes a link click once it shows the page
#[component]
fn Links5075() -> impl IntoView {
    let is_routing = expect_context::<ReadSignal<bool>>();
    let live_data = LIVE_DATA.with(Clone::clone);
    let version = RwSignal::new(1);
    provide_context(version);
    let again = RwSignal::new(());
    view! {
        {[
            "data",
            "first",
            "second",
            "layout/page",
            "layout/other",
            "layout/data",
            "layout/error",
            "layout/item/1",
            "layout/item/2",
            "layout/version",
            "hidden/data",
            "hidden/redirect",
            "hidden/slow",
        ]
            .map(|path| view! { <a href=format!("/5075/links/{path}")>{path}</a> " " })}
        <a href="/5075/away">"away"</a>
        <button id="next-version" on:click=move |_| version.update(|n| *n += 1)>"next version"</button>
        <button id="again" on:click=move |_| again.set(())>"create the outlet again"</button>
        {["page", "other", "data", "item", "version", "slow"].map(release_button)}
        <p>"is_routing: " <span id="is_routing">{move || is_routing.get().to_string()}</span></p>
        <p>"live data: " <span id="live-data">{move || live_data.get()}</span></p>
        {move || {
            again.track();
            view! { <Outlet/> }
        }}
    }
}

// shows how often it has been created since the app was loaded
#[component]
fn Layout5075(name: &'static str) -> impl IntoView {
    let created = CREATED.with_borrow_mut(|created| {
        let created = created.entry(name).or_insert(0);
        *created += 1;
        *created
    });
    view! {
        <p id=name>{name} " " {created}</p>
        <ErrorBoundary fallback=|_| view! { <p id="result">"caught"</p> }>
            <Outlet/>
        </ErrorBoundary>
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
        view! { <Layout5075 name="layout"/> }.into_any()
    }

    async fn preload() {
        gate("chunk").await
    }
}

// a layout that shows its <Outlet/> on demand
#[component]
fn Hidden5075() -> impl IntoView {
    let shown = RwSignal::new(false);
    view! {
        <p id="hidden">"hidden"</p>
        <button id="show" on:click=move |_| shown.set(true)>"show the outlet"</button>
        {move || shown.get().then(|| view! { <Outlet/> })}
    }
}

// a lazy page, whose code loads when the gate "slow" is released
#[derive(Clone)]
struct SlowPage5075;

impl LazyRoute for SlowPage5075 {
    fn data() -> Self {
        Self
    }

    async fn view(_this: Self) -> AnyView {
        view! { <p id="result">"slow"</p> }.into_any()
    }

    async fn preload() {
        gate("slow").await;
        SLOW_LOADS.with(|loads| loads.update(|n| *n += 1));
    }
}

// a lazy page, which starts to load its data before its view
#[derive(Clone)]
struct LazyPage5075(AsyncDerived<&'static str>);

impl LazyRoute for LazyPage5075 {
    fn data() -> Self {
        let live_data = LIVE_DATA.with(Clone::clone);
        live_data.update(|n| *n += 1);
        on_cleanup(move || live_data.update(|n| *n -= 1));
        Self(gated("data"))
    }

    async fn view(this: Self) -> AnyView {
        view! { <Loaded5075 loaded=this.0/> }.into_any()
    }
}

// throws while it is created, which is before it is rendered
#[component]
fn Throws5075() -> impl IntoView {
    std::mem::forget(leptos::error::throw(std::fmt::Error));
}

// these are not components, so that they are created again when what they read
// changes

fn item_5075() -> impl IntoView {
    let id = use_params_map().read().get("id").unwrap_or_default();
    view! { <Gated5075 name="item" id/> }
}

fn version_5075() -> impl IntoView {
    let id = expect_context::<RwSignal<i32>>().get().to_string();
    view! { <Gated5075 name="version" id/> }
}

// the views of these two have the same type, so that a `Suspend` in the second
// one keeps the first one on screen until it has loaded

fn first_5075() -> Suspend<AnyView> {
    let version = expect_context::<RwSignal<i32>>();
    let name = RwSignal::new("version");
    Suspend::new(async move {
        view! { <p id="result">{move || format!("{} {}", name.get(), version.get())}</p> }
            .into_any()
    })
}

fn second_5075() -> Suspend<AnyView> {
    Suspend::new(async move {
        gate("other").await;
        view! { <p id="result">"second"</p> }.into_any()
    })
}

// shows its name once the gate `name` has been released
#[component]
fn Gated5075(
    name: &'static str,
    #[prop(optional)] id: String,
) -> impl IntoView {
    view! { <Loaded5075 loaded=gated(name) id/> }
}

fn gated(name: &'static str) -> AsyncDerived<&'static str> {
    AsyncDerived::new(move || async move {
        gate(name).await;
        name
    })
}

#[component]
fn Loaded5075(
    loaded: AsyncDerived<&'static str>,
    #[prop(optional)] id: String,
) -> impl IntoView {
    view! {
        <Suspense fallback=|| view! { <p id="result">"loading"</p> }>
            <p id="result">{move || Suspend::new(async move { loaded.await })} {id.clone()}</p>
        </Suspense>
    }
}

thread_local! {
    static CREATED: RefCell<HashMap<&'static str, usize>> = RefCell::default();
    static LIVE_DATA: ArcRwSignal<i32> = ArcRwSignal::new(0);
    static SLOW_LOADS: ArcRwSignal<i32> = ArcRwSignal::new(0);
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
