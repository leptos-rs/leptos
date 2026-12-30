use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Redirect;
use leptos_router::components::Route;
use leptos_router::components::Routes;
use leptos_router::hooks::use_navigate;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/pull/5030

#[component]
pub fn Routes5030() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5030") view=Outlet>
            <Route path=path!("redirected") view=|| "redirected"/>
            <Route path=path!("navigate") view=Navigate5030/>
            <Route path=path!("fallback") view=Fallback5030/>
        </ParentRoute>
    }
    .into_inner()
}

// navigates while it renders, also on the server
#[component]
fn Navigate5030() -> impl IntoView {
    use_navigate()("/5030/redirected", Default::default());
}

// none of its routes matches, so this <Routes> builds its fallback
#[component]
fn Fallback5030() -> impl IntoView {
    view! {
        <Routes fallback=|| view! { <Redirect path="/5030/redirected"/> }>
            <Route path=path!("/5030/fallback/unused") view=|| ()/>
        </Routes>
    }
}
