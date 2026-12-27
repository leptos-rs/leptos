use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/pull/5075
//
// A navigation holds what is on screen until the new page has loaded.

#[component]
pub fn Routes5075() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("5075/suspend") view=Suspend5075/>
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
