use leptos::prelude::*;
use leptos_router::{
    components::{Outlet, ParentRoute, Route},
    hooks::use_navigate,
    path, MatchNestedRoutes,
};

// https://github.com/leptos-rs/leptos/pull/5030

#[component]
pub fn Routes5030() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5030") view=Outlet>
            <Route path=path!("redirected") view=|| "redirected"/>
            <Route path=path!("navigate") view=Navigate5030/>
        </ParentRoute>
    }
    .into_inner()
}

// navigates while it renders, also on the server
#[component]
fn Navigate5030() -> impl IntoView {
    use_navigate()("/5030/redirected", Default::default());
}
