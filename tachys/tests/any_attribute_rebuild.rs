//! Rebuilding a `Vec<AnyAttribute>` (an element's attributes under
//! `erase_components`) keeps attributes that line up instead of removing them.
//!
//! Run in a browser: `wasm-pack test --headless --chrome -p tachys`.
#![cfg(target_family = "wasm")]

use tachys::html::attribute::{
    Attribute,
    any_attribute::{AnyAttribute, IntoAnyAttribute},
    custom::custom_attribute,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

fn element() -> web_sys::HtmlElement {
    let document = web_sys::window().unwrap().document().unwrap();
    let el = document.create_element("div").unwrap();
    document.body().unwrap().append_child(&el).unwrap();
    el.unchecked_into()
}

fn attrs(pairs: &[(&'static str, &'static str)]) -> Vec<AnyAttribute> {
    pairs
        .iter()
        .map(|&(key, value)| custom_attribute(key, value).into_any_attr())
        .collect()
}

#[wasm_bindgen_test]
fn rebuild_keeps_an_open_popover_open() {
    let el = element();
    let mut state = attrs(&[("popover", "manual"), ("data-n", "1")]).build(&el);
    el.show_popover().unwrap();

    attrs(&[("popover", "manual"), ("data-n", "2")]).rebuild(&mut state);

    assert!(el.matches(":popover-open").unwrap());
    assert_eq!(el.get_attribute("data-n").as_deref(), Some("2"));
}

#[wasm_bindgen_test]
fn rebuild_replaces_an_attribute_whose_key_changed() {
    let el = element();
    let mut state = attrs(&[("data-a", "1"), ("data-b", "1")]).build(&el);

    attrs(&[("data-a", "1"), ("data-c", "1")]).rebuild(&mut state);

    assert_eq!(el.get_attribute("data-a").as_deref(), Some("1"));
    assert!(!el.has_attribute("data-b"));
    assert_eq!(el.get_attribute("data-c").as_deref(), Some("1"));
}
