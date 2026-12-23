use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use leptos::{
    prelude::*,
    server_fn::{
        ServerFn,
        codec::Json,
        serde::{Deserialize, Serialize},
    },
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

#[server(input = Json)]
pub async fn search(search: String) -> Result<String, ServerFnError> {
    Ok(format!("results for {search}"))
}

#[tokio::test]
async fn argument_can_have_the_name_of_the_function() {
    let response = post::<Search>(r#"{"search":"a"}"#).await;
    assert_eq!(text(response).await, r#""results for a""#);
    assert_eq!(search("a".into()).await.unwrap(), "results for a");
}

#[derive(Serialize, Deserialize)]
#[serde(crate = "leptos::server_fn::serde", transparent)]
pub struct Wrapper<T>(T);

#[server(input = Json, custom = Wrapper)]
pub async fn args(args: u32, data: u32) -> Result<u32, ServerFnError> {
    Ok(args - data)
}

#[tokio::test]
async fn custom_wrapper_is_unwrapped() {
    let response = post::<Wrapper<Args>>(r#"{"args":3,"data":1}"#).await;
    assert_eq!(text(response).await, "2");
    assert_eq!(args(3, 1).await.unwrap(), 2);
}

async fn post<S: ServerFn>(body: &'static str) -> Response {
    let request = Request::post(S::PATH)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    handle_server_fns(request).await.into_response()
}

async fn text(response: Response) -> String {
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}
