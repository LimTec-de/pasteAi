use super::*;
use axum::{
    body::{Body, to_bytes},
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::{HeaderMap, Uri},
};
use futures_util::{SinkExt, StreamExt};
use tokio::time::timeout;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message as Frame, client::IntoClientRequest},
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
    let method = if path == "transcription" {
        "GET"
    } else {
        "POST"
    };
    Request::builder()
        .method(method)
        .uri(format!("/api/v1/{path}"))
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
async fn rejects_unknown_keys_oversized_bodies_and_legacy_transcription_post() {
    let app = enabled(String::new());
    for path in ["improve", "transcription"] {
        let request = api_request(path, "Bearer wrong", json!({}));
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 401);
    }
    let legacy = Request::post("/api/v1/transcription")
        .header(header::AUTHORIZATION, AUTH)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.clone().oneshot(legacy).await.unwrap().status(), 405);
    let too_large = json!({"prompt":"test","text":"x".repeat(256 * 1024)});
    assert_eq!(
        app.oneshot(api_request("improve", AUTH, too_large))
            .await
            .unwrap()
            .status(),
        413
    );
}

async fn serve(upstream: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    url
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
    let app = enabled(serve(upstream).await);
    let request = api_request("improve", AUTH, json!({"text":html,"prompt":"Fix"}));
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response_json(response).await, json!({"response":"Done"}));
}

#[tokio::test]
async fn upstream_error_bodies_never_reach_the_client() {
    let upstream = Router::new().route(
        "/chat/completions",
        post(|| async { (StatusCode::TOO_MANY_REQUESTS, "private provider message") }),
    );
    let app = enabled(serve(upstream).await);
    let request = api_request("improve", AUTH, json!({"text":"test","prompt":"Fix"}));
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(
        response_json(response).await,
        json!({"error":{"message":"OpenAI request failed (HTTP 429)"}})
    );
}

type Client = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn client(upstream: Router, initial: Value) -> Client {
    let url = serve(enabled(serve(upstream).await))
        .await
        .replacen("http", "ws", 1);
    let mut request = format!("{url}/api/v1/transcription")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(header::AUTHORIZATION, AUTH.parse().unwrap());
    let (mut client, response) = connect_async(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    client.send(Frame::text(initial.to_string())).await.unwrap();
    client
}

fn session() -> Value {
    json!({
        "type":"session.update",
        "session":{"type":"transcription","audio":{"input":{
            "format":{"type":"audio/pcm","rate":24000},"turn_detection":null,
            "transcription":{"model":"gpt-transcribe","languages":["de","en"],"prompt":"Dictation","keywords":["pasteAI"]}
        }}}
    })
}

async fn read_client(client: &mut Client) -> Value {
    let frame = timeout(Duration::from_secs(2), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn read_upstream(socket: &mut WebSocket) -> Value {
    let frame = socket.recv().await.unwrap().unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn emit(socket: &mut WebSocket, event: Value) {
    socket
        .send(Message::Text(event.to_string().into()))
        .await
        .unwrap();
}

#[tokio::test]
async fn relays_pcm_and_only_returns_the_transcript_and_acknowledgements() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    fn audio() -> Value {
        json!({"type":"input_audio_buffer.append","audio":STANDARD.encode([1;4800])})
    }
    let upstream = Router::new().route("/realtime", get(async |ws: WebSocketUpgrade, uri: Uri, headers: HeaderMap| {
        assert_eq!(headers[header::AUTHORIZATION], "Bearer test-server");
        assert_eq!(uri.query(), Some("intent=transcription"));
        ws.on_upgrade(async |mut socket| {
            assert_eq!(read_upstream(&mut socket).await, session());
            emit(&mut socket, json!({"type":"session.created","private":true})).await;
            emit(&mut socket, json!({"type":"session.updated","session":{"private":true}})).await;
            assert_eq!(read_upstream(&mut socket).await, audio());
            assert_eq!(read_upstream(&mut socket).await, json!({"type":"input_audio_buffer.commit"}));
            emit(&mut socket, json!({"type":"input_audio_buffer.committed","item_id":"private"})).await;
            emit(&mut socket, json!({"type":"conversation.item.input_audio_transcription.completed","transcript":"Grüße","usage":"private"})).await;
        })
    }));
    let mut desktop = client(upstream, session()).await;
    assert_eq!(
        read_client(&mut desktop).await,
        json!({"type":"session.updated"})
    );
    desktop
        .send(Frame::text(audio().to_string()))
        .await
        .unwrap();
    desktop
        .send(Frame::text(r#"{"type":"input_audio_buffer.commit"}"#))
        .await
        .unwrap();
    assert_eq!(
        read_client(&mut desktop).await,
        json!({"type":"input_audio_buffer.committed"})
    );
    assert_eq!(
        read_client(&mut desktop).await,
        json!({"type":"conversation.item.input_audio_transcription.completed","transcript":"Grüße"})
    );
    assert!(matches!(desktop.next().await, Some(Ok(Frame::Close(_)))));
}

#[tokio::test]
async fn rejects_untrusted_session_options_before_connecting_upstream() {
    for (field, value) in [
        ("/format/rate", json!(48000)),
        ("/turn_detection", json!({"type":"server_vad"})),
        ("/transcription/model", json!("other-model")),
        ("/transcription/languages", json!([])),
        ("/transcription/prompt", json!("a".repeat(1201))),
        ("/transcription/keywords", json!(["<bad>"])),
    ] {
        let mut invalid = session();
        *invalid["session"]["audio"]["input"]
            .pointer_mut(field)
            .unwrap() = value;
        let mut desktop = client(Router::new(), invalid).await;
        assert_eq!(
            read_client(&mut desktop).await,
            json!({"type":"error","error":{"message":"Invalid transcription event"}})
        );
    }
    let mut invalid = session();
    invalid["session"]["tools"] = json!([]);
    let mut desktop = client(Router::new(), invalid).await;
    assert_eq!(read_client(&mut desktop).await["type"], "error");
}

#[tokio::test]
async fn redacts_provider_failures() {
    for (kind, message) in [
        ("error", "Transcription failed"),
        (
            "conversation.item.input_audio_transcription.failed",
            "Could not transcribe the audio",
        ),
    ] {
        let upstream = Router::new().route(
            "/realtime",
            get(async move |ws: WebSocketUpgrade| {
                ws.on_upgrade(async move |mut socket| {
                    read_upstream(&mut socket).await;
                    emit(
                        &mut socket,
                        json!({"type":kind,"error":{"message":"private provider message"}}),
                    )
                    .await;
                })
            }),
        );
        let mut desktop = client(upstream, session()).await;
        assert_eq!(
            read_client(&mut desktop).await,
            json!({"type":kind,"error":{"message":message}})
        );
    }
}

#[tokio::test]
async fn dropping_desktop_disconnects_the_provider() {
    let canceled = Arc::new(tokio::sync::Notify::new());
    let signal = canceled.clone();
    let upstream = Router::new().route(
        "/realtime",
        get(async move |ws: WebSocketUpgrade| {
            ws.on_upgrade(async move |mut socket| {
                read_upstream(&mut socket).await;
                emit(&mut socket, json!({"type":"session.updated"})).await;
                if matches!(
                    socket.recv().await,
                    None | Some(Err(_) | Ok(Message::Close(_)))
                ) {
                    signal.notify_one();
                }
            })
        }),
    );
    let mut desktop = client(upstream, session()).await;
    assert_eq!(
        read_client(&mut desktop).await,
        json!({"type":"session.updated"})
    );
    desktop.close(None).await.unwrap();
    timeout(Duration::from_secs(2), canceled.notified())
        .await
        .unwrap();
}
