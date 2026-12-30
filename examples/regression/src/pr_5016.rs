use leptos::html::Textarea;
use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/pull/5016

#[component]
pub fn Routes5016() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("5016") view=Page5016/>
    }
    .into_inner()
}

#[component]
fn Page5016() -> impl IntoView {
    let has_value = RwSignal::new(true);
    let draft = NodeRef::<Textarea>::new();
    let result = RwSignal::new(String::new());
    view! {
        <button id="clear" on:click=move |_| has_value.set(false)>"clear"</button>
        <button
            id="read"
            on:click=move |_| {
                if let Some(draft) = draft.get() {
                    result.set(format!("[{}]", draft.value()));
                }
            }
        >
            "read"
        </button>
        {move || {
            if has_value.get() {
                view! { <textarea node_ref=draft prop:value="hello"/> }.into_any()
            } else {
                view! { <textarea node_ref=draft/> }.into_any()
            }
        }}
        <p id="result">{result}</p>
    }
}
