#[cfg(feature = "ssr")]
use leptos::html::HtmlElement;

#[cfg(feature = "ssr")]
#[test]
fn simple_ssr_test() {
    use leptos::prelude::*;

    let (value, set_value) = signal(0);
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div>
            <button on:click=move |_| set_value.update(|value| *value -= 1)>"-1"</button>
            <span>"Value: " {move || value.get().to_string()} "!"</span>
            <button on:click=move |_| set_value.update(|value| *value += 1)>"+1"</button>
        </div>
    };

    let expected = if cfg!(erase_components) {
        "<div><button>-1<!></button><span>Value: \
         <!>0<!>!<!><!></span><button>+1<!></button><!><!></div>"
    } else {
        "<div><button>-1</button><span>Value: \
         <!>0<!>!</span><button>+1</button></div>"
    };
    assert_eq!(rendered.to_html(), expected);
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_test_with_components() {
    use leptos::prelude::*;

    #[component]
    fn Counter(initial_value: i32) -> impl IntoView {
        let (value, set_value) = signal(initial_value);
        view! {
            <div>
                <button on:click=move |_| set_value.update(|value| *value -= 1)>"-1"</button>
                <span>"Value: " {move || value.get().to_string()} "!"</span>
                <button on:click=move |_| set_value.update(|value| *value += 1)>"+1"</button>
            </div>
        }
    }

    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div class="counters">
            <Counter initial_value=1/>
            <Counter initial_value=2/>
        </div>
    };

    let expected = if cfg!(erase_components) {
        "<div class=\"counters\"><div><button>-1<!></button><span>Value: \
         <!>1<!>!<!><!></span><button>+1<!></button><!><!></\
         div><div><button>-1<!></button><span>Value: \
         <!>2<!>!<!><!></span><button>+1<!></button><!><!></div><!><!></div>"
    } else {
        "<div class=\"counters\"><div><button>-1</button><span>Value: \
         <!>1<!>!</span><button>+1</button></div><div><button>-1</\
         button><span>Value: <!>2<!>!</span><button>+1</button></div></div>"
    };
    assert_eq!(rendered.to_html(), expected);
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_test_with_snake_case_components() {
    use leptos::prelude::*;

    #[component]
    fn snake_case_counter(initial_value: i32) -> impl IntoView {
        let (value, set_value) = signal(initial_value);
        view! {
            <div>
                <button on:click=move |_| set_value.update(|value| *value -= 1)>"-1"</button>
                <span>"Value: " {move || value.get().to_string()} "!"</span>
                <button on:click=move |_| set_value.update(|value| *value += 1)>"+1"</button>
            </div>
        }
    }
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div class="counters">
            <SnakeCaseCounter initial_value=1/>
            <SnakeCaseCounter initial_value=2/>
        </div>
    };

    let expected = if cfg!(erase_components) {
        "<div class=\"counters\"><div><button>-1<!></button><span>Value: \
         <!>1<!>!<!><!></span><button>+1<!></button><!><!></\
         div><div><button>-1<!></button><span>Value: \
         <!>2<!>!<!><!></span><button>+1<!></button><!><!></div><!><!></div>"
    } else {
        "<div class=\"counters\"><div><button>-1</button><span>Value: \
         <!>1<!>!</span><button>+1</button></div><div><button>-1</\
         button><span>Value: <!>2<!>!</span><button>+1</button></div></div>"
    };
    assert_eq!(rendered.to_html(), expected);
}

#[cfg(feature = "ssr")]
#[test]
fn components_can_return_early() {
    use leptos::prelude::*;

    #[component]
    fn EarlyReturn(name: Option<&'static str>) -> impl IntoView {
        let Some(name) = name else {
            return "nobody".into_any();
        };
        view! { <b>{name}</b> }.into_any()
    }

    #[component]
    fn QuestionMark(name: Option<&'static str>) -> impl IntoView {
        let name = name?;
        Some(view! { <b>{name}</b> })
    }

    let render = |name| {
        [
            view! { <EarlyReturn name/> }.to_html(),
            view! { <QuestionMark name/> }.to_html(),
        ]
    };

    let [early_return, question_mark] = render(Some("Alice"));
    assert!(early_return.contains("<b>Alice"), "{early_return}");
    assert!(question_mark.contains("<b>Alice"), "{question_mark}");

    let [early_return, question_mark] = render(None);
    assert!(early_return.contains("nobody"), "{early_return}");
    assert!(!early_return.contains("<b>"), "{early_return}");
    assert!(!question_mark.contains("<b>"), "{question_mark}");
}

#[cfg(feature = "ssr")]
#[test]
fn test_classes() {
    use leptos::prelude::*;

    let (value, _set_value) = signal(5);
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div
            class="my big"
            class:a=move || { value.get() > 10 }
            class:red=true
            class:car=move || { value.get() > 1 }
        ></div>
    };

    assert_eq!(rendered.to_html(), "<div class=\"my big  red car\"></div>");
}

#[cfg(feature = "ssr")]
#[test]
fn test_class_with_class_directive_merge() {
    use leptos::prelude::*;

    // class= followed by class: should merge
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div class="foo" class:bar=true></div>
    };

    assert_eq!(rendered.to_html(), "<div class=\"foo bar\"></div>");
}

#[cfg(feature = "ssr")]
#[test]
fn test_solo_class_directive() {
    use leptos::prelude::*;

    // Solo class: directive should work without class attribute
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div class:foo=true></div>
    };

    assert_eq!(rendered.to_html(), "<div class=\"foo\"></div>");
}

#[cfg(feature = "ssr")]
#[test]
fn test_class_directive_with_static_class() {
    use leptos::prelude::*;

    // class:foo comes after class= due to macro sorting
    // The class= clears buffer, then class:foo appends
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div class:foo=true class="bar"></div>
    };

    // After macro sorting: class="bar" class:foo=true
    // Expected: "bar foo"
    assert_eq!(rendered.to_html(), "<div class=\"bar foo\"></div>");
}

#[cfg(feature = "ssr")]
#[test]
fn test_global_class_applied() {
    use leptos::prelude::*;

    // Test that a global class is properly applied
    let rendered: View<HtmlElement<_, _, _>> = view! { class="global",
        <div></div>
    };

    assert_eq!(rendered.to_html(), "<div class=\"global\"></div>");
}

#[cfg(feature = "ssr")]
#[test]
fn test_multiple_class_attributes_overwrite() {
    use leptos::prelude::*;

    // When multiple class attributes are applied, the last one should win (browser behavior)
    // This simulates what happens when attributes are combined programmatically
    let el = leptos::html::div().class("first").class("second");

    let html = el.to_html();

    // The second class attribute should overwrite the first
    assert_eq!(html, "<div class=\"second\"></div>");
}

// The attribute tests below expect the same HTML with and without
// `--cfg erase_components`. The signals change after the view is built, to check
// that each closure is read when rendering.

#[cfg(feature = "ssr")]
#[test]
fn reactive_attribute_closures_render_current_values() {
    use leptos::prelude::*;

    let count = RwSignal::new(1);
    let label = RwSignal::new(String::from("one"));
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div
            class=move || if count.get() % 2 == 0 { "even" } else { "odd" }
            class:active={move || count.get() > 1}
            style:color=move || if count.get() == 2 { "red" } else { "blue" }
            title=move || label.get()
            aria-label={move || label.get()}
            data-count=move || count.get().to_string()
        ></div>
    };
    count.set(2);
    label.set(String::from("two"));

    assert_eq!(
        rendered.to_html(),
        "<div title=\"two\" aria-label=\"two\" data-count=\"2\" class=\"even \
         active\" style=\"color:red;\"></div>"
    );
}

#[cfg(feature = "ssr")]
#[test]
fn reactive_class_and_style_tuples_render_current_values() {
    use leptos::prelude::*;

    let count = RwSignal::new(1);
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div
            class=("big", move || count.get() == 2)
            class=(["a", "b"], {move || count.get() > 1})
            style=("width", move || format!("{}px", count.get()))
        ></div>
    };
    count.set(2);

    assert_eq!(
        rendered.to_html(),
        "<div class=\"big a b\" style=\"width:2px;\"></div>"
    );
}

#[cfg(feature = "ssr")]
#[test]
fn reactive_component_attribute_closures_render_current_values() {
    use leptos::prelude::*;

    #[component]
    fn Inner() -> impl IntoView {
        view! { <p></p> }
    }

    let count = RwSignal::new(1);
    let label = RwSignal::new(String::from("one"));
    let rendered = view! {
        <Inner
            attr:title=move || label.get()
            {..}
            class=move || if count.get() % 2 == 0 { "even" } else { "odd" }
            data-count={move || count.get().to_string()}
        />
    };
    count.set(2);
    label.set(String::from("two"));

    assert_eq!(
        rendered.to_html(),
        "<p title=\"two\" data-count=\"2\" class=\"even\"></p>"
    );
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_with_styles() {
    use leptos::prelude::*;

    let (_, set_value) = signal(0);
    let styles = "myclass";
    let rendered: View<HtmlElement<_, _, _>> = view! { class=styles,
        <div>
            <button class="btn" on:click=move |_| set_value.update(|value| *value -= 1)>
                "-1"
            </button>
        </div>
    };

    let expected = if cfg!(erase_components) {
        "<div class=\"myclass\"><button class=\"btn \
         myclass\">-1<!></button><!></div>"
    } else {
        "<div class=\"myclass\"><button class=\"btn myclass\">-1</button></div>"
    };
    assert_eq!(rendered.to_html(), expected);
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_option() {
    use leptos::prelude::*;

    let (_, _) = signal(0);
    let rendered: View<HtmlElement<_, _, _>> = view! { <option></option> };

    assert_eq!(rendered.to_html(), "<option></option>");
}

#[cfg(feature = "ssr")]
fn render_hydration_scripts(defer: bool) -> String {
    use leptos::prelude::*;

    let options: LeptosOptions =
        serde_json::from_str(r#"{ "output-name": "app" }"#).unwrap();
    let rendered = view! { <HydrationScripts options=options defer=defer /> };

    rendered.to_html()
}

/// The tail of the hydration script invocation for the `app` output name.
///
/// Outside of cargo-leptos (no `LEPTOS_OUTPUT_NAME` at compile time),
/// `HydrationScripts` assumes wasm-bindgen's default `<name>_bg.wasm`.
#[cfg(feature = "ssr")]
fn hydration_script_args(defer: bool) -> String {
    let wasm_name = if std::option_env!("LEPTOS_OUTPUT_NAME").is_none() {
        "app_bg"
    } else {
        "app"
    };
    format!(r#""pkg", "app", "{wasm_name}", {defer});"#)
}

#[cfg(feature = "ssr")]
#[test]
fn hydration_scripts_default_output() {
    let html = render_hydration_scripts(false);

    assert!(!html.contains("fetchpriority"), "{html}");
    assert!(html.contains("requestIdleCallback"), "{html}");

    assert!(html.contains(&hydration_script_args(false)), "{html}");
}

#[cfg(feature = "ssr")]
#[test]
fn hydration_scripts_deferred_output() {
    // With `defer`, the resource hints drop to `low` priority so they don't
    // compete with the render-blocking resources, and the hydration script is
    // told to wait for an idle callback.
    let html = render_hydration_scripts(true);

    assert_eq!(html.matches(r#"fetchpriority="low""#).count(), 2, "{html}");
    assert!(html.contains(&hydration_script_args(true)), "{html}");
}

#[cfg(feature = "ssr")]
#[test]
fn hydration_scripts_defer_is_a_no_op_in_islands_mode() {
    use leptos::prelude::*;

    let options: LeptosOptions =
        serde_json::from_str(r#"{ "output-name": "app" }"#).unwrap();
    let rendered =
        view! { <HydrationScripts options=options islands=true defer=true /> };
    let html = rendered.to_html();

    assert!(!html.contains("fetchpriority"), "{html}");
    assert!(html.contains(&hydration_script_args(false)), "{html}");
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_textarea_escapes_static_content() {
    use leptos::prelude::*;

    // Nested (non-top-level) static textarea exercises the macro's inert
    // HTML path; its content must be HTML-escaped.
    let rendered: View<HtmlElement<_, _, _>> = view! {
        <div><textarea>"a < b & c"</textarea></div>
    };

    let expected = if cfg!(erase_components) {
        "<div><textarea>a &lt; b &amp; c</textarea><!></div>"
    } else {
        "<div><textarea>a &lt; b &amp; c</textarea></div>"
    };
    assert_eq!(rendered.to_html(), expected);
}

#[cfg(feature = "ssr")]
#[test]
fn ssr_textarea_has_no_placeholder_for_empty_view() {
    use leptos::{either::Either, prelude::*};

    let note = None::<&str>;
    let rendered = view! {
        <textarea>
            {move || match note {
                Some(note) => Either::Left(note),
                None => Either::Right(()),
            }}
        </textarea>
    };
    assert_eq!(rendered.to_html(), "<textarea></textarea>");
}

#[cfg(feature = "ssr")]
#[test]
fn resolved_views_render_the_same_html() {
    use futures::FutureExt;
    use leptos::{either::Either, prelude::*};

    // the server resolves the children of `<Suspense>`, but the browser hydrates them unresolved
    let view =
        || Suspend::new(async { Either::<(), &str>::Left(()) }).into_any();
    let resolved = view().resolve().now_or_never().unwrap();
    assert_eq!(resolved.to_html(), view().to_html());
}

// NOTE: This test was added in 12e1d7c.
//
// It never ran in CI due to issues described in https://github.com/leptos-rs/leptos/pull/4840
// It was added as a test for the code changes in that commmit. However, the changes are irrelevant
// here; this example does not actually exercise the InertElement path, because it contains
// a non-inert text node `{untrusted}`. (`is_inert_element` bails on anything that is not an element
// or static text node.)
//
// This scenario has already been fixed with a new approach on the `leptos_0.9` branch. Leaving this
// here for clarity, but the test will be restored for 0.9.
//
// #[cfg(feature = "ssr")]
// #[test]
// fn ssr_textarea_escapes_dynamic_content() {
//     use leptos::prelude::*;

//     // A dynamic child makes the textarea non-inert, exercising the runtime
//     // render path; its content must also be HTML-escaped.
//     let untrusted = "</textarea><script>alert('xss')</script>".to_string();
//     let rendered: View<HtmlElement<_, _, _>> = view! {
//         <textarea>{untrusted}</textarea>
//     };

//     assert_eq!(
//         rendered.to_html(),
//         "<textarea>&lt;/textarea&gt;&lt;script&gt;alert('xss')&lt;/script&gt;\
//          </textarea>"
//     );
// }
