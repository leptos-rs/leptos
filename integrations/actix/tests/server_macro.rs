#![cfg(feature = "actix-default")]

use actix_web::{
    App,
    http::StatusCode,
    test::{TestRequest, call_and_read_body, call_service, init_service},
};
use leptos::{prelude::*, server_fn::ServerFn};
use leptos_actix::handle_server_fns;
use std::rc::Rc;

// holds a `!Send` value across an `.await`, as Actix extractors do
#[server]
pub async fn not_send(name: String) -> Result<String, ServerFnError> {
    let name = Rc::new(name);
    tokio::task::yield_now().await;
    Ok(format!("hello {name}"))
}

#[actix_web::test]
async fn body_does_not_have_to_be_send() {
    let app =
        init_service(App::new().route("/api/{tail:.*}", handle_server_fns()))
            .await;
    let request = || {
        TestRequest::post()
            .uri(NotSend::PATH)
            .insert_header((
                "content-type",
                "application/x-www-form-urlencoded",
            ))
            .set_payload("name=a")
            .to_request()
    };

    assert_eq!(call_service(&app, request()).await.status(), StatusCode::OK);
    assert_eq!(call_and_read_body(&app, request()).await, r#""hello a""#);
    assert_eq!(not_send("a".into()).await.unwrap(), "hello a");
}
