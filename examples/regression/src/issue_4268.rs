use leptos::attr::custom::custom_attribute;
use leptos::either::Either;
use leptos::prelude::*;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/4268

#[component]
pub fn Routes4268() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("4268") view=leptos_router::components::Outlet>
            <Route path=path!("views") view=Views/>
            <Route path=path!("either") view=EitherAttr/>
            <Route path=path!("custom") view=CustomKeys/>
        </ParentRoute>
    }
    .into_inner()
}

/// Lists which of the attributes used on this page are present on `#target`.
#[component]
fn Controls(on: RwSignal<bool>) -> impl IntoView {
    let result = RwSignal::new(String::new());
    let read = move |_| {
        let target = document().get_element_by_id("target").unwrap();
        let present = ["class", "title", "data-a", "data-b", "data-c"]
            .into_iter()
            .filter(|name| target.has_attribute(name))
            .collect::<Vec<_>>();
        result.set(present.join(" "));
    };
    view! {
        <button id="toggle" on:click=move |_| on.update(|on| *on = !*on)>"toggle"</button>
        <button id="read" on:click=read>"read"</button>
        <p id="result">{result}</p>
    }
}

#[component]
fn Views() -> impl IntoView {
    let on = RwSignal::new(true);
    view! {
        <Controls on/>
        {move || {
            if on.get() {
                view! { <div id="target" class="auth-box">"target"</div> }.into_any()
            } else {
                view! { <div id="target" title="home">"target"</div> }.into_any()
            }
        }}
    }
}

#[component]
fn EitherAttr() -> impl IntoView {
    let on = RwSignal::new(true);
    view! {
        <Controls on/>
        {move || {
            let attr = if on.get() {
                Either::Left(leptos::tachys::html::class::class("auth-box"))
            } else {
                Either::Right(custom_attribute("data-a", "home"))
            };
            view! { <div id="target" {..attr}>"target"</div> }
        }}
    }
}

#[component]
fn CustomKeys() -> impl IntoView {
    let on = RwSignal::new(true);
    view! {
        <Controls on/>
        {move || {
            if on.get() {
                view! { <div id="target" data-a="1" data-b="1">"target"</div> }.into_any()
            } else {
                view! { <div id="target" data-b="1" data-c="1">"target"</div> }.into_any()
            }
        }}
    }
}
