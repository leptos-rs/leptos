use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/5081

#[component]
pub fn Routes5081() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("5081") view=Page5081/>
    }
    .into_inner()
}

#[component]
fn Page5081() -> impl IntoView {
    let count = RwSignal::new(0);
    view! {
        <button id="open" popovertarget="popover">"open"</button>
        {move || {
            let n = count.get();
            view! {
                <div id="popover" popover="auto">
                    <button id="increment" on:click=move |_| count.set(n + 1)>"+1"</button>
                    // the text of an element in a closed popover is read as empty
                    <p id="result">{n}</p>
                </div>
            }
        }}
    }
}
