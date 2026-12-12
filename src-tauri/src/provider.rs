use crate::{
    apple, local_llm,
    settings::{self, Settings},
};
use reqwest::{redirect, Client, StatusCode};
use serde_json::{json, Value};
use std::{sync::LazyLock, time::Duration};
use tauri::AppHandle;

static HTTP: LazyLock<Result<Client, String>> = LazyLock::new(|| {
    Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("Could not initialize HTTPS: {e}"))
});

fn read_result(status: StatusCode, data: &Value, pointer: &str) -> Result<String, String> {
    if !status.is_success() {
        let detail = data
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Err(format!("Provider request failed (HTTP {status}) {detail}")
            .trim_end()
            .to_owned());
    }
    data.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "The provider returned an empty or invalid result.".to_owned())
}

async fn post(
    app: &AppHandle,
    settings: &Settings,
    provider: &str,
    path: &str,
    body: Value,
    pointer: &str,
) -> Result<String, String> {
    let base = match provider {
        "openai" => "https://api.openai.com/v1".to_owned(),
        "pasteai" => format!("{}/api/v1", settings.server_url),
        _ => return Err("Unknown remote provider.".to_owned()),
    };
    let key = settings::key(app, settings, provider).await?;
    let response = HTTP
        .as_ref()
        .map_err(Clone::clone)?
        .post(format!("{base}/{path}"))
        .bearer_auth(key.as_str())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Could not reach the provider: {}", e.without_url()))?;
    let status = response.status();
    let data = response
        .json()
        .await
        .map_err(|_| format!("Invalid provider response (HTTP {status})."))?;
    read_result(status, &data, pointer)
}

pub async fn improve(
    app: &AppHandle,
    settings: &Settings,
    text: &str,
    prompt: &str,
) -> Result<String, String> {
    let provider = settings.llm_type.as_str();
    let output = match provider {
        "apple" => apple::apple_improve(prompt.into(), text.into()).await?,
        "local" => local_llm::local_llm_improve(app.clone(), prompt.into(), text.into()).await?,
        "openai" => {
            post(
                app,
                settings,
                provider,
                "chat/completions",
                json!({
                    "model": "gpt-5.6-luna",
                    "reasoning_effort": "none",
                    "messages": [
                        { "role": "system", "content": prompt },
                        { "role": "user", "content": text }
                    ]
                }),
                "/choices/0/message/content",
            )
            .await?
        }
        "pasteai" => {
            post(
                app,
                settings,
                provider,
                "improve",
                json!({"text": text, "prompt": prompt}),
                "/response",
            )
            .await?
        }
        _ => return Err("Unknown text provider.".to_owned()),
    };
    if output.trim().is_empty() {
        return Err("The text provider returned an empty result.".to_owned());
    }
    Ok(output.trim().to_owned())
}

pub fn transcription_session(languages: &[String], prompt: &str, keywords: &[String]) -> Value {
    let mut transcription = json!({
        "model": "gpt-transcribe",
        "languages": languages,
        "prompt": prompt
    });
    if !keywords.is_empty() {
        transcription["keywords"] = json!(keywords);
    }
    json!({
        "type": "transcription",
        "audio": { "input": {
            "format": { "type": "audio/pcm", "rate": 24000 },
            "transcription": transcription,
            "turn_detection": null
        }}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_response_formats_and_rejects_empty_or_redirected_responses() {
        let chat = json!({"choices":[{"message":{"content":" Edited "}}]});
        assert_eq!(
            read_result(StatusCode::OK, &chat, "/choices/0/message/content").unwrap(),
            "Edited"
        );
        let server = json!({"response":"Edited"});
        assert_eq!(
            read_result(StatusCode::OK, &server, "/response").unwrap(),
            "Edited"
        );
        assert!(read_result(StatusCode::OK, &json!({"response":"  "}), "/response").is_err());
        assert!(read_result(StatusCode::TEMPORARY_REDIRECT, &server, "/response").is_err());
        let error = json!({"error":{"message":"Missing or invalid server key"}});
        assert!(read_result(StatusCode::UNAUTHORIZED, &error, "/response")
            .unwrap_err()
            .contains("Missing or invalid server key"));
    }

    #[test]
    fn session_uses_manual_commit_and_omits_empty_keywords() {
        let languages = vec!["de".into(), "en".into()];
        let session = transcription_session(&languages, "Test", &[]);
        let input = &session["audio"]["input"];
        assert_eq!(input["format"]["rate"], 24000);
        assert_eq!(input.get("turn_detection"), Some(&Value::Null));
        assert_eq!(input["transcription"]["languages"], json!(languages));
        assert!(input["transcription"].get("keywords").is_none());
        let session = transcription_session(&languages, "Test", &["PasteAI".into()]);
        assert_eq!(
            session["audio"]["input"]["transcription"]["keywords"],
            json!(["PasteAI"])
        );
    }
}
