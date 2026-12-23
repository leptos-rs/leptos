use leptos::prelude::*;
use leptos_router::components::Outlet;
use leptos_router::components::ParentRoute;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/5079

#[component]
pub fn Routes5079() -> impl MatchNestedRoutes + Clone {
    view! {
        <ParentRoute path=path!("5079") view=Outlet>
            <Route path=path!("") view=Page5079/>
            <Route path=path!("outer") view=Outer5079/>
        </ParentRoute>
    }
    .into_inner()
}

#[component]
fn Page5079() -> impl IntoView {
    let failed = RwSignal::new(false);
    view! {
        <button id="fail" on:click=move |_| failed.set(true)>"fail"</button>
        <button id="recover" on:click=move |_| failed.set(false)>"recover"</button>
        <ErrorBoundary fallback=|_| view! { <p id="error">"error"</p> }>
            <p id="value">
                {move || if failed.get() { "x".parse::<i32>() } else { Ok(1) }}
            </p>
            <Show when=|| true>
                <Counter5079/>
            </Show>
        </ErrorBoundary>
    }
}

#[component]
fn Outer5079() -> impl IntoView {
    let failed = RwSignal::new(true);
    let runs = StoredValue::new(0);
    view! {
        <button id="recover-outer" on:click=move |_| failed.set(false)>"recover"</button>
        {move || {
            runs.update_value(|n| *n += 1);
            view! {
                <p id="runs">{runs.get_value()}</p>
                <ErrorBoundary fallback=|errors| {
                    let n = errors.get().into_iter().count();
                    view! { <p id="errors">{n} " error(s)"</p> }
                }>
                    <p id="outer-value">
                        {move || if failed.get() { "x".parse::<i32>() } else { Ok(1) }}
                    </p>
                </ErrorBoundary>
            }
        }}
    }
}

#[component]
fn Counter5079() -> impl IntoView {
    let count = RwSignal::new(0);
    view! {
        <button id="count" on:click=move |_| count.update(|n| *n += 1)>"count"</button>
        <p id="result">{count}</p>
    }
}
