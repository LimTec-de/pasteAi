use std::{env, fmt::Write, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[cfg(test)]
mod tests;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let access = access(env::var("OPENAI_API_KEY"), env::var("PASTEAI_KEY_SHA256"))?;
    if access.is_none() {
        eprintln!("Server access is disabled. Configure OPENAI_API_KEY and PASTEAI_KEY_SHA256.");
    }
    let app = router(access, "https://api.openai.com/v1".into())?;
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await?;
    axum::serve(listener, app).await?;
    Ok(())
}

struct Access {
    api_key: String,
    hashes: Vec<String>,
}

fn access(
    api_key: Result<String, env::VarError>,
    hashes: Result<String, env::VarError>,
) -> Result<Option<Access>, &'static str> {
    match (api_key, hashes) {
        (Err(env::VarError::NotPresent), Err(env::VarError::NotPresent)) => Ok(None),
        (Ok(api_key), Ok(hashes))
            if !api_key.is_empty() && api_key.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            let hashes: Vec<_> = hashes
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
            if hashes
                .iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err("PASTEAI_KEY_SHA256 must contain comma-separated SHA-256 hex digests");
            }
            Ok(Some(Access { api_key, hashes }))
        }
        _ => Err("Configure both OPENAI_API_KEY and PASTEAI_KEY_SHA256 or leave both unset"),
    }
}

struct OpenAi {
    client: reqwest::Client,
    base_url: String,
    access: Access,
}

type Failure = (StatusCode, Json<Value>);

fn error(status: StatusCode, message: &str) -> Failure {
    (status, Json(json!({ "error": { "message": message } })))
}

fn router(access: Option<Access>, base_url: String) -> Result<Router, reqwest::Error> {
    let api = if let Some(access) = access {
        let state = Arc::new(OpenAi {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(60))
                .build()?,
            base_url,
            access,
        });
        Router::new()
            .route("/improve", post(improve))
            .route("/transcription", post(transcription))
            .route_layer(middleware::from_fn_with_state(state.clone(), authorize))
            .layer(DefaultBodyLimit::max(256 * 1024))
            .with_state(state)
    } else {
        Router::new().fallback(|| async {
            error(StatusCode::SERVICE_UNAVAILABLE, "Server access is disabled")
        })
    };
    Ok(Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(|| async { "ok" }))
        .nest("/api/v1", api))
}

async fn authorize(
    State(state): State<Arc<OpenAi>>,
    request: Request,
    next: Next,
) -> Result<Response, Failure> {
    let unauthorized = || error(StatusCode::UNAUTHORIZED, "Missing or invalid server key");
    let key = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(unauthorized)?;
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(key) {
        write!(&mut hash, "{byte:02x}").unwrap();
    }
    if !state.access.hashes.contains(&hash) {
        return Err(unauthorized());
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}

impl OpenAi {
    async fn request(&self, path: &str, body: Value, pointer: &str) -> Result<String, Failure> {
        let response = self
            .client
            .post(format!("{}{path}", self.base_url))
            .bearer_auth(&self.access.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "Could not reach OpenAI"))?;
        if !response.status().is_success() {
            return Err(error(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "OpenAI request failed (HTTP {})",
                    response.status().as_u16()
                ),
            ));
        }
        let invalid = || error(StatusCode::BAD_GATEWAY, "Invalid response from OpenAI");
        let data = response.json::<Value>().await.map_err(|_| invalid())?;
        data.pointer(pointer)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(invalid)
    }
}

fn invalid_json(rejection: JsonRejection) -> Failure {
    error(
        rejection.status(),
        "Invalid JSON request or request too large",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Improve {
    text: String,
    prompt: String,
}

async fn improve(
    State(openai): State<Arc<OpenAi>>,
    body: Result<Json<Improve>, JsonRejection>,
) -> Result<Json<Value>, Failure> {
    let Json(input) = body.map_err(invalid_json)?;
    if input.text.trim().is_empty() || input.prompt.trim().is_empty() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Text and prompt are required",
        ));
    }
    let response = openai
        .request(
            "/chat/completions",
            json!({
                "model": "gpt-5.6-luna",
                "reasoning_effort": "none",
                "messages": [
                    {"role": "system", "content": input.prompt},
                    {"role": "user", "content": input.text}
                ]
            }),
            "/choices/0/message/content",
        )
        .await?;
    Ok(Json(json!({ "response": response })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcription {
    languages: Vec<String>,
    prompt: String,
    #[serde(default)]
    keywords: Vec<String>,
}

async fn transcription(
    State(openai): State<Arc<OpenAi>>,
    body: Result<Json<Transcription>, JsonRejection>,
) -> Result<Json<Value>, Failure> {
    let Json(input) = body.map_err(invalid_json)?;
    if input.languages.is_empty()
        || input
            .languages
            .iter()
            .any(|s| !(2..=3).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_lowercase()))
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Expected lowercase ISO language codes",
        ));
    }
    if input.prompt.chars().count() > 1200
        || input.keywords.len() > 50
        || input.keywords.iter().any(|s| {
            s.trim().is_empty() || s.chars().count() > 64 || s.contains(['<', '>', '\r', '\n'])
        })
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Invalid transcription prompt or keywords",
        ));
    }
    let mut transcription = json!({
        "model": "gpt-transcribe",
        "languages": input.languages,
        "prompt": input.prompt
    });
    if !input.keywords.is_empty() {
        transcription["keywords"] = json!(input.keywords);
    }
    let value = openai
        .request(
            "/realtime/client_secrets",
            json!({
                "session": {
                    "type": "transcription",
                    "audio": {
                        "input": {
                            "format": { "type": "audio/pcm", "rate": 24000 },
                            "transcription": transcription,
                            "turn_detection": null
                        }
                    }
                }
            }),
            "/value",
        )
        .await?;
    Ok(Json(json!({ "value": value })))
}
