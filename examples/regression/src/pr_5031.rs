use leptos::prelude::*;
use leptos::web_sys::HtmlButtonElement;
use leptos_router::components::Form;
use leptos_router::components::Route;
use leptos_router::hooks::use_navigate;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/pull/5031

#[component]
pub fn Routes5031() -> impl MatchNestedRoutes + Clone {
    view! { <Route path=path!("5031") view=Page5031/> }.into_inner()
}

#[component]
fn Page5031() -> impl IntoView {
    let posts = RwSignal::new(0);
    let navigate = use_navigate();
    let (result, set_result) = signal("not clicked");

    view! {
        <Form method="POST" action="/5031" version=posts>
            <input type="hidden" name="password" value="hunter2"/>
            <button type="button" id="request_submit" on:click=|ev| {
                // a submission without a submitter
                if let Some(form) = event_target::<HtmlButtonElement>(&ev).form() {
                    _ = form.request_submit();
                }
            }>"request submit"</button>
        </Form>
        <p id="posts">{move || posts.get()}</p>
        <button id="javascript_url" on:click=move |_| {
            set_result.set("clicked");
            navigate(
                "javascript:void(document.getElementById('result').textContent='script ran')",
                Default::default(),
            );
        }>"navigate"</button>
        <p id="result">{move || result.get()}</p>
    }
}
