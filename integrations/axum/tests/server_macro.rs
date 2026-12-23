use axum::{
    body::Body,
    http::{Request, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use leptos::{
    prelude::*,
    server_fn::{ServerFn, codec::Json},
};
use leptos_axum::handle_server_fns;
use tower::util::MapResponseLayer;

#[server(input = Json)]
#[middleware(MapResponseLayer::new(|_| StatusCode::IM_A_TEAPOT.into_response()))]
pub async fn with_middleware() -> Result<(), ServerFnError> {
    Ok(())
}

#[tokio::test]
async fn middleware_attribute_is_applied() {
    let response = post::<WithMiddleware>("{}").await;
    assert_eq!(response.status(), StatusCode::IM_A_TEAPOT);
}

async fn post<S: ServerFn>(body: &'static str) -> Response {
    let request = Request::post(S::PATH)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    handle_server_fns(request).await.into_response()
}
