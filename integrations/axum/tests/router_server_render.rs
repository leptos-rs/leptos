//! The router must not panic while it renders a request on the server.
//!
//! `leptos_axum` builds the `RequestUrl` from the `Host` header without
//! checking it, so a header that is not a valid host must still render.

#![cfg(all(feature = "default", not(feature = "wasm")))]

use axum::{body::Body, http::Request};
use leptos::prelude::*;
use leptos_axum::render_app_async;
use leptos_router::{
    components::{Redirect, Route, Router, Routes},
    path,
};

fn app() -> impl IntoView {
    view! {
        <Router>
            <Routes fallback=|| view! { <Redirect path="/"/> }>
                <Route path=path!("/about") view=|| "about"/>
            </Routes>
        </Router>
    }
}

/// Renders `uri` in a separate task, so that a panic of the render shows up
/// as an error. Returns the status, the `Location` header and the body.
async fn render(
    host: &'static str,
    uri: &'static str,
) -> (u16, Option<String>, String) {
    _ = any_spawner::Executor::init_tokio();
    tokio::spawn(async move {
        let request = Request::builder()
            .uri(uri)
            .header("host", host)
            .header("accept", "text/html")
            .body(Body::empty())
            .unwrap();
        let response = render_app_async(app)(request).await;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            location,
            String::from_utf8_lossy(&body).into_owned(),
        )
    })
    .await
    .expect("rendering the request panicked")
}

#[tokio::test]
async fn request_with_an_invalid_host_header_is_routed_by_its_path() {
    let (status, _, body) = render("a b", "/about").await;
    assert_eq!(status, 200);
    assert!(body.contains("about"), "unexpected body: {body}");
}

#[tokio::test]
async fn redirect_in_the_routes_fallback_sets_the_location_header() {
    let (status, location, _) = render("localhost", "/missing").await;
    assert_eq!((status, location.as_deref()), (302, Some("/")));
}
