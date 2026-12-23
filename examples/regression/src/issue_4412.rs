use leptos::html::custom;
use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;

// https://github.com/leptos-rs/leptos/issues/4412

#[component]
pub fn Routes4412() -> impl MatchNestedRoutes + Clone {
    view! {
        <Route path=path!("4412") view=Page4412/>
    }
    .into_inner()
}

#[component]
fn Page4412() -> impl IntoView {
    let tag = RwSignal::new("my-first");
    let count = RwSignal::new(0);
    let result = RwSignal::new(String::new());
    let target = || document().get_element_by_id("target").unwrap();
    let mark = move |_| {
        _ = js_sys::Reflect::set(&target(), &"marked".into(), &true.into());
    };
    let read = move |_| {
        let target = target();
        let marked = js_sys::Reflect::get(&target, &"marked".into())
            .unwrap()
            .is_truthy();
        result.set(format!(
            "{} {}",
            target.tag_name().to_lowercase(),
            if marked { "kept" } else { "new" }
        ));
    };
    view! {
        <button id="mark" on:click=mark>"mark"</button>
        <button id="rerender" on:click=move |_| *count.write() += 1>"rerender"</button>
        <button id="switch" on:click=move |_| tag.set("my-second")>"switch"</button>
        <button id="read" on:click=read>"read"</button>
        {move || custom(tag.get()).id("target").child(count.get())}
        <p id="result">{result}</p>
    }
}
