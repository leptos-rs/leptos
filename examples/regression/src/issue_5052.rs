use leptos::prelude::*;
use leptos_router::{
    components::{Outlet, ParentRoute, Route},
    hooks::use_params_map,
    path, Lazy, LazyRoute, MatchNestedRoutes,
};

// https://github.com/leptos-rs/leptos/issues/5052

#[component]
pub fn Routes5052() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5052") view=Outlet>
            <Route path=path!("") view=New5052/>
            <Route path=path!("item/:id") view={Lazy::<Item5052>::new()}/>
        </ParentRoute>
    }
    .into_inner()
}

/// A route without an `id` param.
#[component]
fn New5052() -> impl IntoView {
    let params = use_params_map();
    view! {
        <a href="/5052/item/2">"item"</a>
        <p id="result">
            {move || params.read().get("id").unwrap_or_else(|| "no id".into())}
        </p>
    }
}

/// A route that takes a while to load, so the route before it stays mounted.
#[derive(Clone)]
struct Item5052;

impl LazyRoute for Item5052 {
    fn data() -> Self {
        Self
    }

    async fn preload() {
        _ = delay_5052().await;
    }

    async fn view(_this: Self) -> AnyView {
        view! { <p id="result">"item"</p> }.into_any()
    }
}

#[server]
async fn delay_5052() -> Result<(), ServerFnError> {
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    Ok(())
}
