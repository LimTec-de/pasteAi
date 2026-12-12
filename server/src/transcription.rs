use super::OpenAi;
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::header,
    response::Response,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message as Upstream, client::IntoClientRequest, protocol::WebSocketConfig},
};

const IDLE: Duration = Duration::from_secs(15);
const SESSION_LIMIT: Duration = Duration::from_secs(630);
const MAX_FRAME: usize = 32 * 1024;
const MAX_CHUNKS: usize = 6_000; // 10 minutes at 100 ms per chunk
const INVALID: &str = "Invalid transcription event";
const PROVIDER: &str = "Transcription provider unavailable";
const TIMEOUT: &str = "Transcription timed out";

pub(super) async fn upgrade(ws: WebSocketUpgrade, State(api): State<Arc<OpenAi>>) -> Response {
    ws.max_frame_size(MAX_FRAME)
        .max_message_size(MAX_FRAME)
        .on_upgrade(move |mut desktop| async move {
            let result = timeout(SESSION_LIMIT, relay(&mut desktop, &api)).await;
            if let Err(reason) = result.unwrap_or(Err(TIMEOUT)) {
                let error = json!({"type": "error", "error": {"message": reason}});
                let _ = send(&mut desktop, error).await;
            }
            let _ = timeout(IDLE, desktop.send(Message::Close(None))).await;
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcription {
    model: String,
    languages: Vec<String>,
    prompt: String,
    #[serde(default)]
    keywords: Vec<String>,
}

fn validate_session(event: &Value) -> Result<(), &'static str> {
    let config = event
        .pointer("/session/audio/input/transcription")
        .ok_or(INVALID)?;
    let input: Transcription = serde_json::from_value(config.clone()).map_err(|_| INVALID)?;
    if input.model != "gpt-transcribe"
        || input.languages.is_empty()
        || input.languages.len() > 64
        || input
            .languages
            .iter()
            .any(|s| !(2..=3).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_lowercase()))
        || input.prompt.chars().count() > 1200
        || input.keywords.len() > 50
        || input.keywords.iter().any(|s| {
            s.trim().is_empty() || s.chars().count() > 64 || s.contains(['<', '>', '\r', '\n'])
        })
    {
        return Err(INVALID);
    }
    // Only the validated transcription hints may vary. Reject all extra session or event fields.
    let expected = json!({
        "type": "session.update",
        "session": {
            "type": "transcription",
            "audio": {"input": {
                "format": {"type": "audio/pcm", "rate": 24000},
                "transcription": config,
                "turn_detection": null
            }}
        }
    });
    if *event != expected {
        return Err(INVALID);
    }
    Ok(())
}

#[derive(PartialEq)]
enum Phase {
    Connecting,
    Recording(usize),
    Committed,
}

impl Phase {
    fn accept_audio(&mut self, event: &Value) -> Result<(), &'static str> {
        let Self::Recording(chunks) = self else {
            return Err(INVALID);
        };
        if *chunks > 0 && *event == json!({"type":"input_audio_buffer.commit"}) {
            *self = Self::Committed;
            return Ok(());
        }
        let audio = event["audio"].as_str().ok_or(INVALID)?;
        if *chunks >= MAX_CHUNKS
            || event["type"] != "input_audio_buffer.append"
            || event.as_object().is_none_or(|obj| obj.len() != 2)
        {
            return Err(INVALID);
        }
        let bytes = STANDARD.decode(audio).map_err(|_| INVALID)?.len();
        if !(2..=4800).contains(&bytes) || !bytes.is_multiple_of(2) {
            return Err(INVALID);
        }
        *chunks += 1;
        Ok(())
    }
}

async fn receive(desktop: &mut WebSocket) -> Result<Option<Value>, &'static str> {
    while let Some(frame) = desktop.recv().await {
        match frame {
            Ok(Message::Text(text)) => {
                return serde_json::from_str(&text).map(Some).map_err(|_| INVALID);
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => continue,
            Ok(Message::Close(_)) => break,
            _ => return Err(INVALID),
        }
    }
    Ok(None)
}

async fn send(desktop: &mut WebSocket, event: Value) -> Result<(), &'static str> {
    timeout(IDLE, desktop.send(Message::Text(event.to_string().into())))
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(|_| "Desktop disconnected")
}

async fn relay(desktop: &mut WebSocket, api: &OpenAi) -> Result<(), &'static str> {
    let Some(session) = timeout(IDLE, receive(desktop))
        .await
        .map_err(|_| TIMEOUT)??
    else {
        return Ok(());
    };
    validate_session(&session)?;
    let base = api.base_url.replacen("http", "ws", 1);
    let mut request = format!("{base}/realtime?intent=transcription")
        .into_client_request()
        .map_err(|_| PROVIDER)?;
    let mut auth = header::HeaderValue::from_str(&format!("Bearer {}", api.access.api_key))
        .map_err(|_| PROVIDER)?;
    auth.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, auth);
    let config = WebSocketConfig::default()
        .max_frame_size(Some(128 * 1024))
        .max_message_size(Some(128 * 1024));
    let connect = connect_async_with_config(request, Some(config), true);
    let (mut upstream, _) = tokio::select! {
        socket = timeout(IDLE, connect) => socket.map_err(|_| TIMEOUT)?.map_err(|_| PROVIDER)?,
        input = receive(desktop) => return if input?.is_none() { Ok(()) } else { Err(INVALID) },
    };
    timeout(IDLE, upstream.send(Upstream::text(session.to_string())))
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(|_| PROVIDER)?;

    let mut phase = Phase::Connecting;
    let mut deadline = Instant::now() + IDLE;
    loop {
        tokio::select! {
            _ = sleep_until(deadline) => return Err(TIMEOUT),
            input = receive(desktop) => {
                let Some(event) = input? else { return Ok(()) };
                phase.accept_audio(&event)?;
                timeout(IDLE, upstream.send(Upstream::text(event.to_string())))
                    .await.map_err(|_| TIMEOUT)?.map_err(|_| PROVIDER)?;
                deadline = Instant::now() + IDLE;
            }
            frame = upstream.next() => {
                let text = match frame {
                    Some(Ok(Upstream::Text(text))) => text,
                    Some(Ok(Upstream::Ping(_) | Upstream::Pong(_))) => continue,
                    _ => return Err(PROVIDER),
                };
                let data: Value = serde_json::from_str(&text).map_err(|_| PROVIDER)?;
                let kind = data["type"].as_str().ok_or(PROVIDER)?;
                match kind {
                    "session.updated" if phase == Phase::Connecting => {
                        phase = Phase::Recording(0);
                        deadline = Instant::now() + IDLE;
                    }
                    "input_audio_buffer.committed" if phase == Phase::Committed => {}
                    "conversation.item.input_audio_transcription.completed" if phase == Phase::Committed => {
                        let transcript = data["transcript"].as_str().ok_or(PROVIDER)?;
                        return send(desktop, json!({"type":kind, "transcript":transcript})).await;
                    }
                    "conversation.item.input_audio_transcription.failed" => {
                        return send(desktop, json!({"type":kind,"error":{"message":"Could not transcribe the audio"}})).await;
                    }
                    "error" => return Err("Transcription failed"),
                    _ => continue,
                }
                send(desktop, json!({"type":kind})).await?;
            }
        }
    }
}

#[test]
fn accepts_bounded_pcm_only_after_setup_and_before_a_single_commit() {
    let append = json!({"type":"input_audio_buffer.append","audio":"AAA="});
    let commit = json!({"type":"input_audio_buffer.commit"});
    assert!(Phase::Connecting.accept_audio(&append).is_err());
    let mut phase = Phase::Recording(0);
    for invalid in [
        json!({"type":"input_audio_buffer.append","audio":"invalid!"}),
        json!({"type":"input_audio_buffer.append","audio":"AA=="}),
        json!({"type":"input_audio_buffer.append","audio":STANDARD.encode([1;4802])}),
        json!({"type":"input_audio_buffer.append","audio":"AAA=","other":true}),
        json!({"type":"response.create"}),
        commit.clone(),
    ] {
        assert!(phase.accept_audio(&invalid).is_err());
    }
    phase.accept_audio(&append).unwrap();
    phase.accept_audio(&commit).unwrap();
    assert!(phase.accept_audio(&append).is_err());
    assert!(phase.accept_audio(&commit).is_err());
    assert!(Phase::Recording(MAX_CHUNKS).accept_audio(&append).is_err());
}
