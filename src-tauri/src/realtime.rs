use base64::prelude::{Engine, BASE64_STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc::UnboundedReceiver,
    time::timeout,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        client::IntoClientRequest,
        handshake::client::Request,
        http::{header::AUTHORIZATION, HeaderValue},
        Error, Message,
    },
    WebSocketStream,
};

const TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const FRAME_BYTES: usize = 4800; // 100 ms of 24 kHz mono PCM16.

fn request(provider: &str, server_url: &str, key: &str) -> Result<Request, String> {
    let url = match provider {
        "openai" => "wss://api.openai.com/v1/realtime?intent=transcription".to_owned(),
        "pasteai" => {
            // Settings validates and stores a bare HTTPS origin, bound to its own key.
            let origin = server_url
                .strip_prefix("https://")
                .ok_or("Expected an HTTPS server URL.")?;
            format!("wss://{origin}/api/v1/transcription")
        }
        _ => return Err("Unknown transcription provider.".into()),
    };
    let mut request = url
        .into_client_request()
        .map_err(|_| "Invalid transcription URL.")?;
    let mut auth =
        HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "Invalid API key.")?;
    auth.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, auth);
    Ok(request)
}

pub(crate) async fn transcribe(
    provider: &str,
    server_url: &str,
    key: &str,
    session: Value,
    packets: UnboundedReceiver<Vec<u8>>,
) -> Result<String, String> {
    let request = request(provider, server_url, key)?;
    // reqwest and ureq enable different rustls providers. Select one before
    // tungstenite builds its TLS config, even if this is the first network call.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
    // connect_async performs a single handshake, including for HTTP redirects.
    let (socket, _) = timeout(TIMEOUT, connect_async(request))
        .await
        .map_err(|_| "Transcription connection timed out.")?
        .map_err(|error| match error {
            Error::Http(response) => format!(
                "Transcription connection failed (HTTP {}).",
                response.status()
            ),
            _ => "Could not connect to the transcription provider.".into(),
        })?;
    exchange(socket, session, packets).await
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    session: Value,
    mut packets: UnboundedReceiver<Vec<u8>>,
) -> Result<String, String> {
    let update = json!({"type": "session.update", "session": session});
    send(&mut socket, update).await?;
    timeout(TIMEOUT, async {
        while receive(&mut socket).await?["type"] != "session.updated" {}
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Transcription session did not start in time.")??;

    loop {
        tokio::select! {
            event = receive(&mut socket) => { event?; }
            packet = packets.recv() => {
                // Commit only on an explicit marker. Discarding drops the channel.
                let pcm = packet.ok_or("Recording cancelled.")?;
                if pcm.is_empty() {
                    break;
                }
                for frame in pcm.chunks(FRAME_BYTES) {
                    send(&mut socket, json!({
                        "type": "input_audio_buffer.append",
                        "audio": BASE64_STANDARD.encode(frame)
                    })).await?;
                }
            }
        }
    }

    send(&mut socket, json!({"type": "input_audio_buffer.commit"})).await?;
    timeout(TIMEOUT, async {
        loop {
            let event = receive(&mut socket).await?;
            if event["type"] == "conversation.item.input_audio_transcription.completed" {
                return event["transcript"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Missing transcript.".to_owned());
            }
        }
    })
    .await
    .map_err(|_| "Timed out waiting for the transcript.")?
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    event: Value,
) -> Result<(), String> {
    timeout(
        TIMEOUT,
        socket.send(Message::Text(event.to_string().into())),
    )
    .await
    .map_err(|_| "Timed out sending the recording.")?
    .map_err(|_| "Transcription connection lost.".to_owned())
}

async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
) -> Result<Value, String> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(data))) => {
                let event: Value =
                    serde_json::from_str(&data).map_err(|_| "Invalid transcription response.")?;
                if matches!(
                    event["type"].as_str(),
                    Some("error" | "conversation.item.input_audio_transcription.failed")
                ) {
                    return Err(event["error"]["message"]
                        .as_str()
                        .unwrap_or("Transcription failed.")
                        .to_owned());
                }
                return Ok(event);
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Err("Transcription connection closed unexpectedly.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::duplex, sync::mpsc::unbounded_channel};
    use tokio_tungstenite::tungstenite::protocol::Role;

    #[test]
    fn only_connects_to_the_selected_secure_endpoint() {
        let url = "https://example.org:8443";
        let server = request("pasteai", url, "personal").unwrap();
        assert_eq!(server.uri(), "wss://example.org:8443/api/v1/transcription");
        assert_eq!(server.headers()[AUTHORIZATION], "Bearer personal");
        assert!(server.headers()[AUTHORIZATION].is_sensitive());
        let direct = request("openai", url, "own").unwrap();
        assert_eq!(
            direct.uri(),
            "wss://api.openai.com/v1/realtime?intent=transcription"
        );
        assert_eq!(direct.headers()[AUTHORIZATION], "Bearer own");
        assert!(request("pasteai", "http://example.org", "key").is_err());
        assert!(request("local", url, "key").is_err());
        assert!(request("openai", url, "invalid\nkey").is_err());
    }

    #[tokio::test]
    async fn streams_only_after_session_update_and_commits_after_the_last_packet() {
        let (client, server) = duplex(16384);
        let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let (tx, rx) = unbounded_channel();
        tx.send(vec![3; FRAME_BYTES + 2]).unwrap();
        let task = tokio::spawn(exchange(client, json!({"type": "transcription"}), rx));
        let update = receive(&mut server).await.unwrap();
        assert_eq!(update["type"], "session.update");
        assert_eq!(update["session"]["type"], "transcription");
        send(&mut server, json!({"type":"session.created"}))
            .await
            .unwrap();
        assert!(timeout(Duration::from_millis(20), server.next())
            .await
            .is_err());
        send(&mut server, json!({"type":"session.updated"}))
            .await
            .unwrap();
        for size in [FRAME_BYTES, 2] {
            let frame = receive(&mut server).await.unwrap();
            assert_eq!(frame["type"], "input_audio_buffer.append");
            assert_eq!(frame["audio"], BASE64_STANDARD.encode(vec![3; size]));
        }
        tx.send(Vec::new()).unwrap();
        assert_eq!(
            receive(&mut server).await.unwrap()["type"],
            "input_audio_buffer.commit"
        );
        send(&mut server, json!({"type":"input_audio_buffer.committed"}))
            .await
            .unwrap();
        send(
            &mut server,
            json!({
                "type":"conversation.item.input_audio_transcription.completed",
                "transcript":"Hallo"
            }),
        )
        .await
        .unwrap();
        assert_eq!(task.await.unwrap().unwrap(), "Hallo");
    }

    #[tokio::test]
    async fn surfaces_server_errors_before_commit() {
        let (client, server) = duplex(1024);
        let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let (_tx, rx) = unbounded_channel();
        let task = tokio::spawn(exchange(client, json!({}), rx));
        receive(&mut server).await.unwrap();
        send(&mut server, json!({"type":"session.updated"}))
            .await
            .unwrap();
        send(
            &mut server,
            json!({"type":"error","error":{"message":"Session expired"}}),
        )
        .await
        .unwrap();
        assert_eq!(task.await.unwrap().unwrap_err(), "Session expired");
    }

    #[tokio::test]
    async fn dropping_the_audio_channel_does_not_commit() {
        let (client, server) = duplex(1024);
        let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let (tx, rx) = unbounded_channel();
        let task = tokio::spawn(exchange(client, json!({}), rx));
        receive(&mut server).await.unwrap();
        send(&mut server, json!({"type":"session.updated"}))
            .await
            .unwrap();
        tx.send(vec![0; 16]).unwrap();
        receive(&mut server).await.unwrap();
        drop(tx);
        assert_eq!(task.await.unwrap().unwrap_err(), "Recording cancelled.");
        assert!(!matches!(server.next().await, Some(Ok(Message::Text(_)))));
    }
}
