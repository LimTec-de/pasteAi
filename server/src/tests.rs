use super::*;
use axum::{
    body::{Body, to_bytes},
    http::HeaderMap,
};
use tower::ServiceExt;

const HASH: &str = "d5fe82513196ca977d8166092b9a47dc27ce80a93dd16f6680f2111ef703c268";
const AUTH: &str = "Bearer test-client";

fn enabled(url: String) -> Router {
    let access = access(
        Ok("test-server".to_string()),
        Ok(format!("{}, {HASH}", "0".repeat(64))),
    )
    .unwrap();
    router(access, url).unwrap()
}

fn api_request(path: &str, auth: &str, body: Value) -> Request {
    Request::post(format!("/api/v1/{path}"))
        .header(header::AUTHORIZATION, auth)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn response_json(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn missing_config_locks_api_but_partial_or_invalid_config_fails_startup() {
    use env::VarError::NotPresent;
    assert!(access(Ok("test-server".into()), Err(NotPresent)).is_err());
    assert!(access(Err(NotPresent), Ok(HASH.into())).is_err());
    assert!(access(Ok("test-server".into()), Ok(format!("{HASH},bad"))).is_err());
    let app = router(
        access(Err(NotPresent), Err(NotPresent)).unwrap(),
        String::new(),
    )
    .unwrap();
    for path in ["/healthz", "/readyz"] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 200);
    }
    for path in ["improve", "transcription"] {
        let request = api_request(path, AUTH, json!({}));
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 503);
    }
}

#[tokio::test]
async fn rejects_unknown_keys_and_untrusted_session_options() {
    let app = enabled(String::new());
    for path in ["improve", "transcription"] {
        let request = api_request(path, "Bearer wrong", json!({}));
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 401);
    }
    for (input, status) in [
        (
            json!({"languages":["de"],"prompt":"test","model":"other"}),
            422,
        ),
        (
            json!({"languages":["de"],"prompt":"test","keywords":["<bad>"]}),
            400,
        ),
        (json!({"languages":[],"prompt":"test"}), 400),
    ] {
        let request = api_request("transcription", AUTH, input);
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), status);
    }
    let too_large = json!({"prompt":"test","text":"x".repeat(256 * 1024)});
    assert_eq!(
        app.oneshot(api_request("improve", AUTH, too_large))
            .await
            .unwrap()
            .status(),
        413
    );
}

async fn with_upstream(upstream: Router) -> Router {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    enabled(url)
}

#[tokio::test]
async fn preserves_long_html_and_keeps_server_credentials_private() {
    let html = r#"<b title="A &amp; B">Ü 💡 C:\drafts</b>"#.repeat(350);
    let expected = html.clone();
    let upstream = Router::new().route(
        "/chat/completions",
        post(async move |headers: HeaderMap, Json(data): Json<Value>| {
            assert_eq!(headers[header::AUTHORIZATION], "Bearer test-server");
            assert_eq!(data["messages"][0]["content"], "Fix");
            assert_eq!(data["messages"][1]["content"], expected);
            Json(json!({"choices":[{"message":{"content":"Done"}}],"internal":"private"}))
        }),
    );
    let app = with_upstream(upstream).await;
    let request = api_request("improve", AUTH, json!({"text":html,"prompt":"Fix"}));
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response_json(response).await, json!({"response":"Done"}));
}

#[tokio::test]
async fn mints_only_transcription_and_returns_only_ephemeral_value() {
    let upstream = Router::new().route(
        "/realtime/client_secrets",
        post(async |Json(data): Json<Value>| {
            assert_eq!(data["session"]["type"], "transcription");
            let input = &data["session"]["audio"]["input"];
            assert_eq!(input["format"]["rate"], 24000);
            assert_eq!(input.get("turn_detection"), Some(&Value::Null));
            assert_eq!(
                input["transcription"],
                json!({
                    "model":"gpt-transcribe","languages":["de","en"],"prompt":"Dictation"
                })
            );
            Json(json!({"value":"short-lived","session":{"private":true}}))
        }),
    );
    let app = with_upstream(upstream).await;
    let request = api_request(
        "transcription",
        AUTH,
        json!({"languages":["de","en"],"prompt":"Dictation"}),
    );
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response_json(response).await,
        json!({"value":"short-lived"})
    );
}

#[tokio::test]
async fn upstream_error_bodies_never_reach_the_client() {
    let upstream = Router::new().route(
        "/chat/completions",
        post(|| async { (StatusCode::TOO_MANY_REQUESTS, "private provider message") }),
    );
    let app = with_upstream(upstream).await;
    let request = api_request("improve", AUTH, json!({"text":"test","prompt":"Fix"}));
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(
        response_json(response).await,
        json!({"error":{"message":"OpenAI request failed (HTTP 429)"}})
    );
}
