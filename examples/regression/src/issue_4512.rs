use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/4512

#[component]
pub fn Routes4512() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("4512") view=Page4512/>
    }
    .into_inner()
}

#[component]
fn ErasedButton(large: bool) -> impl IntoView {
    if large {
        view! { <button id="target"><b>"target"</b></button> }.into_any()
    } else {
        view! { <button id="target">"target"</button> }.into_any()
    }
}

#[component]
fn Page4512() -> impl IntoView {
    let count = RwSignal::new(0);
    let result = RwSignal::new(String::new());
    view! {
        <button id="rerender" on:click=move |_| *count.write() += 1>"rerender"</button>
        {move || {
            let n = count.get();
            let on_click = move |_| {
                let target = document().get_element_by_id("target").unwrap();
                let title = target.get_attribute("title").unwrap_or_default();
                result.set(format!("{n} [{title}]"));
            };
            // the first two renders use the same view, the third replaces it
            view! {
                <ErasedButton
                    large={n > 1}
                    on:click=on_click
                    attr:title=(n != 1).then(|| format!("title {n}"))
                />
            }
        }}
        <p id="result">{result}</p>
    }
}
