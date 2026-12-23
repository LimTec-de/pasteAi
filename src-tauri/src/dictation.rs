use crate::settings::{self, Settings};
use crate::{apple, clipboard, dictionary, frontmost, local_stt, provider, realtime, windows};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tauri::async_runtime::{self, spawn, Sender};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Listener, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

// server/src/transcription.rs permits 6,000 100 ms packets per session.
const SERVER_MAX_BYTES: usize = 6_000 * realtime::FRAME_BYTES;
const SUCCESS_VISIBLE: Duration = Duration::from_millis(1300);

#[derive(Deserialize)]
struct Commit {
    id: u64,
    error: Option<String>,
}

enum Event {
    WindowReady,
    Configure,
    SetShortcut(Value, Sender<Result<(), String>>),
    Shortcut(ShortcutState, Instant),
    Done(u64),
    Discard(u64),
    Retry(u64),
    Audio(u64, Vec<u8>, u32),
    Commit(Commit),
    Transcribed(u64, Result<String, String>),
    Improved(u64, Result<String, String>),
    Hide(u64),
}

enum Phase {
    Idle,
    Held(Instant),
    Latched,
    Transcribing,
    RetryAvailable,
    Improving(String),
}

impl Phase {
    fn recording(&self) -> bool {
        matches!(self, Self::Held(_) | Self::Latched)
    }

    fn capturing(&self) -> bool {
        self.recording() || matches!(self, Self::Transcribing)
    }

    fn tap(&self, released: Instant) -> bool {
        matches!(self, Self::Held(start) if released.duration_since(*start) < Duration::from_millis(450))
    }
}

struct Controller {
    app: AppHandle,
    shortcut: Option<Shortcut>,
    settings: Settings,
    phase: Phase,
    request: Option<async_runtime::JoinHandle<()>>,
    stream: Option<UnboundedSender<Vec<u8>>>,
    recording: Vec<u8>,
    sample_rate: u32,
    id: u64,
}

// Serialize key edges and window events. Timestamp in the shortcut callback so
// opening the overlay or starting the audio device cannot change a tap into a hold.
pub fn init(app: &AppHandle) {
    let (tx, mut rx) = async_runtime::channel(64);
    app.manage(tx);
    let handle = app.clone();
    app.listen("app:window-ready", move |event| {
        if let Ok(payload) = serde_json::from_str::<Value>(event.payload()) {
            if payload["windowId"] == "dictate" {
                send(&handle, Event::WindowReady);
            }
        }
    });
    for (name, make) in [
        ("dictate:cancel", Event::Discard as fn(u64) -> Event),
        ("dictate:done", Event::Done),
        ("dictate:retry", Event::Retry),
    ] {
        let handle = app.clone();
        app.listen(name, move |event| {
            if let Ok(id) = serde_json::from_str(event.payload()) {
                send(&handle, make(id));
            }
        });
    }
    let handle = app.clone();
    app.listen("dictate:commit", move |event| {
        if let Ok(reply) = serde_json::from_str(event.payload()) {
            send(&handle, Event::Commit(reply));
        }
    });
    let mut controller = Controller {
        app: app.clone(),
        shortcut: None,
        settings: settings::snapshot(app),
        phase: Phase::Idle,
        request: None,
        stream: None,
        recording: Vec::new(),
        sample_rate: 0,
        id: 0,
    };
    spawn(async move {
        // Only the opening payload is queued by windows::show. Register the
        // shortcut after all listeners for the session and release are live.
        let mut ready = false;
        while let Some(event) = rx.recv().await {
            ready |= matches!(event, Event::WindowReady);
            if !ready {
                continue;
            }
            if let Err(message) = controller.handle(event).await {
                controller.failure(message, None, false).await;
            }
        }
    });
}

fn send(app: &AppHandle, event: Event) {
    if let Err(error) = app.state::<Sender<Event>>().try_send(event) {
        log::error!("Could not queue dictation event: {error}");
    }
}

pub async fn set_shortcut(app: &AppHandle, values: Value) -> Result<(), String> {
    let (tx, mut rx) = async_runtime::channel(1);
    app.state::<Sender<Event>>()
        .send(Event::SetShortcut(values, tx))
        .await
        .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("Dictation is not ready yet.")?
}

pub fn reregister(app: &AppHandle) {
    send(app, Event::Configure);
}

#[tauri::command]
pub fn dictation_audio(window: tauri::WebviewWindow, request: Request<'_>) -> Result<(), String> {
    if window.label() != "dictate" {
        return Err("Only the dictation window can submit audio.".into());
    }
    let InvokeBody::Raw(pcm) = request.body() else {
        return Err("Expected binary PCM audio.".into());
    };
    if pcm.is_empty() || pcm.len() % 2 != 0 {
        return Err("Invalid PCM16 frame.".into());
    }
    let header = |key| {
        request
            .headers()
            .get(key)
            .and_then(|value| value.to_str().ok())
    };
    let id = header("x-session-id")
        .and_then(|s| s.parse().ok())
        .ok_or("Missing dictation session.")?;
    let rate = header("x-sample-rate")
        .and_then(|s| s.parse().ok())
        .filter(|rate| *rate > 0)
        .ok_or("Invalid sample rate.")?;
    window
        .state::<Sender<Event>>()
        .try_send(Event::Audio(id, pcm.clone(), rate))
        .map_err(|error| error.to_string())
}

fn parse_shortcut(text: &str) -> Result<Shortcut, String> {
    let shortcut = text
        .parse::<Shortcut>()
        .map_err(|error| error.to_string())?;
    if shortcut
        .mods
        .intersects(Modifiers::SUPER | Modifiers::CONTROL)
        && !shortcut.mods.intersects(Modifiers::SHIFT | Modifiers::ALT)
    {
        return Err("Add Shift or Alt to avoid overriding a menu shortcut.".into());
    }
    Ok(shortcut)
}

fn microphone_missing(saved: &str, devices: &[apple::AudioInputDevice]) -> bool {
    !saved.is_empty() && devices.iter().all(|device| device.id != saved)
}

impl Controller {
    fn configure(&mut self) -> Result<(), String> {
        let current = settings::snapshot(&self.app);
        if current.dictation_provider == "local" {
            let app = self.app.clone();
            spawn(async move {
                if let Err(error) = local_stt::local_stt_preload(app).await {
                    log::warn!("Could not preload the speech model: {error}");
                }
            });
        }
        self.register(&current.dictate_shortcut)
    }

    fn register(&mut self, text: &str) -> Result<(), String> {
        let shortcut = parse_shortcut(text)?;
        if self.shortcut == Some(shortcut) {
            return Ok(());
        }
        let keys = self.app.global_shortcut();
        // Keep the previous binding active until the OS accepts the replacement.
        keys.on_shortcut(shortcut, |app, _, key| {
            send(app, Event::Shortcut(key.state, Instant::now()));
        })
        .map_err(|e| format!("Could not register {text}: {e}"))?;
        if let Some(old) = self.shortcut {
            if let Err(error) = keys.unregister(old) {
                let _ = keys.unregister(shortcut);
                return Err(error.to_string());
            }
        }
        self.shortcut = Some(shortcut);
        Ok(())
    }

    fn change_shortcut(&mut self, values: Value) -> Result<(), String> {
        self.register(
            values["dictateShortcut"]
                .as_str()
                .ok_or("Invalid shortcut")?,
        )?;
        if let Err(e) = settings::patch(&self.app, values) {
            self.register(&settings::snapshot(&self.app).dictate_shortcut)?;
            return Err(e);
        }
        Ok(())
    }

    async fn handle(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::SetShortcut(values, result) => {
                let _ = result.try_send(self.change_shortcut(values));
            }
            Event::WindowReady | Event::Configure => {
                if let Err(message) = self.configure() {
                    self.status(json!({ "message": message, "type": "error" }));
                }
            }
            Event::Shortcut(ShortcutState::Pressed, at) => match self.phase {
                Phase::Latched => self.finish().await?,
                Phase::Idle | Phase::RetryAvailable if clipboard::begin_dictation(&self.app) => {
                    self.start(at).await?;
                }
                _ => {}
            },
            Event::Shortcut(ShortcutState::Released, at)
                if matches!(self.phase, Phase::Held(_)) =>
            {
                if self.phase.tap(at) {
                    self.phase = Phase::Latched;
                    self.notify("dictate:latch")?;
                    windows::accept_dictate_clicks(&self.app, true)?;
                } else {
                    self.finish().await?;
                }
            }
            Event::Done(id) if id == self.id && matches!(self.phase, Phase::Latched) => {
                self.finish().await?
            }
            Event::Discard(id) if id == self.id && self.phase.recording() => {
                if self.settings.dictation_provider == "apple" {
                    apple::apple_dictation_cancel().await?;
                }
                self.close()?;
                self.recording = Vec::new();
                self.phase = Phase::Idle;
                clipboard::end_dictation(&self.app);
            }
            Event::Audio(id, mut pcm, rate) if id == self.id && self.phase.capturing() => {
                let server = self.settings.dictation_provider == "pasteai";
                if server {
                    // Finish and key-up can race with the microphone's final flush.
                    pcm.truncate(SERVER_MAX_BYTES - self.recording.len());
                    if pcm.is_empty() {
                        return Ok(());
                    }
                }
                if !self.recording.is_empty() && self.sample_rate != rate {
                    return Err("Microphone sample rate changed during recording.".into());
                }
                self.sample_rate = rate;
                self.recording.extend_from_slice(&pcm);
                if let Some(stream) = &self.stream {
                    if rate != 24000 {
                        return Err("Expected 24 kHz audio for transcription.".into());
                    }
                    // A closed channel means Transcribed already carries the error.
                    let _ = stream.send(pcm);
                }
                if server && self.recording.len() == SERVER_MAX_BYTES && self.phase.recording() {
                    self.finish().await?;
                }
            }
            Event::Commit(reply) if reply.id == self.id && self.phase.capturing() => {
                if let Some(message) = reply.error {
                    return Err(message);
                } else if matches!(self.phase, Phase::Transcribing) {
                    if self.recording.is_empty() {
                        self.transcribed(String::new()).await?;
                    } else if let Some(stream) = self.stream.take() {
                        let _ = stream.send(Vec::new());
                    } else if self.settings.dictation_provider == "local" {
                        let text = local_stt::local_stt_transcribe(
                            self.app.clone(),
                            std::mem::take(&mut self.recording),
                            self.sample_rate,
                        )
                        .await?;
                        self.transcribed(text).await?;
                    }
                }
            }
            Event::Transcribed(id, result) if id == self.id && self.phase.capturing() => {
                match result {
                    Ok(text) => self.transcribed(text).await?,
                    Err(error) => {
                        self.failure(
                            "Transcription failed".into(),
                            Some(error),
                            !self.recording.is_empty(),
                        )
                        .await
                    }
                }
            }
            Event::Improved(id, result) if id == self.id => {
                if let Phase::Improving(raw) = &self.phase {
                    match result {
                        Ok(improved) => self.deliver(improved, None).await?,
                        Err(error) => self.deliver(raw.clone(), Some(error)).await?,
                    }
                }
            }
            Event::Retry(id)
                if id == self.id
                    && matches!(self.phase, Phase::RetryAvailable)
                    && clipboard::begin_dictation(&self.app) =>
            {
                self.id += 1;
                self.phase = Phase::Transcribing;
                windows::show(&self.app, "dictate", "dictate:retry", json!(self.id))?;
                self.restore();
                let stream = self.start_stream();
                let _ = stream.send(self.recording.clone());
                let _ = stream.send(Vec::new());
            }
            // A clipboard operation can replace the toast just as Retry is clicked.
            Event::Discard(id) | Event::Retry(id)
                if id == self.id && matches!(self.phase, Phase::RetryAvailable) =>
            {
                self.phase = Phase::Idle;
                self.recording = Vec::new();
            }
            Event::Retry(id) if id == self.id => {
                if let Phase::Improving(text) = &self.phase {
                    self.improve(text.clone())?;
                }
            }
            Event::Discard(id) if id == self.id => {
                if let Phase::Improving(raw) = &self.phase {
                    self.deliver(raw.clone(), None).await?;
                }
            }
            // A new recording reuses the overlay under the next ID.
            Event::Hide(id) if id == self.id && matches!(self.phase, Phase::Idle) => {
                windows::hide(&self.app, "dictate")?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn start(&mut self, at: Instant) -> Result<(), String> {
        self.id += 1;
        self.recording = Vec::new();
        self.phase = Phase::Held(at);
        self.settings = settings::snapshot(&self.app);
        let s = &self.settings;
        frontmost::remember_frontmost_app(self.app.state());
        windows::hide(&self.app, "status")?;
        let problem = match s.dictation_provider.as_str() {
            "apple" => {
                let speech = apple::apple_speech_availability().await;
                (!speech.available).then_some(speech.message)
            }
            "local" => {
                let model = local_stt::local_stt_status(self.app.clone(), self.app.state()).await?;
                (!model.installed).then_some("Download the speech model first.".to_owned())
            }
            "openai" if !s.has_openai_key => Some("Enter an OpenAI API key to dictate.".to_owned()),
            "pasteai" if s.server_url.is_empty() || !s.has_server_key => {
                Some("Enter the server URL and API key to dictate.".to_owned())
            }
            _ => None,
        };
        if let Some(message) = problem {
            self.failure(message, None, false).await;
            windows::dashboard(&self.app, "providers")?;
            return Ok(());
        }
        let engine = match s.dictation_provider.as_str() {
            "openai" | "pasteai" => "remote",
            "local" => "local",
            "apple" => "apple",
            _ => return Err("Unknown dictation provider.".into()),
        };
        // The other engines detect this in the webview, which has its own device IDs.
        let microphone_missing = engine == "apple"
            && microphone_missing(
                &s.dictate_microphone_id,
                &apple::apple_list_input_devices().await?,
            );
        windows::show(
            &self.app,
            "dictate",
            "dictate:open",
            json!({
                "id": self.id, "engine": engine,
                "microphoneId": s.dictate_microphone_id, "microphoneMissing": microphone_missing,
            }),
        )?;
        self.restore();
        if engine == "apple" {
            apple::apple_dictation_start(
                self.app.clone(),
                s.dictate_languages.clone(),
                (!microphone_missing).then(|| s.dictate_microphone_id.clone()),
            )
            .await?;
            self.notify("dictate:ready")?;
        } else if engine == "remote" {
            self.stream = Some(self.start_stream());
        }
        Ok(())
    }

    fn start_stream(&mut self) -> UnboundedSender<Vec<u8>> {
        let app = self.app.clone();
        let s = self.settings.clone();
        let id = self.id;
        let (tx, rx) = unbounded_channel();
        self.request = Some(spawn(async move {
            let (prompt, keywords) =
                dictionary::transcription(&s.dictate_vocabulary, &s.dictate_replacements);
            let session = provider::transcription_session(&s.dictate_languages, &prompt, &keywords);
            let result = match settings::key(&app, &s, &s.dictation_provider).await {
                Ok(key) => {
                    realtime::transcribe(&s.dictation_provider, &s.server_url, &key, session, rx)
                        .await
                }
                Err(error) => Err(error),
            };
            let _ = app
                .state::<Sender<Event>>()
                .send(Event::Transcribed(id, result))
                .await;
        }));
        tx
    }

    async fn finish(&mut self) -> Result<(), String> {
        self.phase = Phase::Transcribing;
        self.notify("dictate:finish")?;
        windows::accept_dictate_clicks(&self.app, false)?;
        if self.settings.dictation_provider == "apple" {
            let text = apple::apple_dictation_stop().await?;
            self.transcribed(text).await?;
        }
        Ok(())
    }

    async fn transcribed(&mut self, text: String) -> Result<(), String> {
        self.recording = Vec::new();
        let text = text.trim().to_owned();
        if text.is_empty() {
            self.close()?;
            self.phase = Phase::Idle;
            clipboard::end_dictation(&self.app);
            self.status(json!({ "message": "No speech detected", "type": "info" }));
        } else if self.settings.dictate_prompt_id.is_some() {
            self.improve(text)?;
        } else {
            self.deliver(text, None).await?;
        }
        Ok(())
    }

    fn improve(&mut self, text: String) -> Result<(), String> {
        self.cancel_request();
        let s = self.settings.clone();
        let system = s.dictation_prompt().ok_or("Dictation prompt not found.")?;
        let prompt =
            dictionary::cleanup_prompt(system, &s.dictate_vocabulary, &s.dictate_replacements);
        self.id += 1;
        let id = self.id;
        self.phase = Phase::Improving(text.clone());
        let original = if s.dictate_output_mode == "insert" {
            "Insert original"
        } else {
            "Copy original"
        };
        self.app
            .emit_to(
                "dictate",
                "dictate:improve",
                json!({ "id": id, "original": original }),
            )
            .map_err(|e| e.to_string())?;
        windows::accept_dictate_clicks(&self.app, true)?;
        self.restore();
        let app = self.app.clone();
        self.request = Some(spawn(async move {
            let result = provider::improve(&app, &s, &text, &prompt).await;
            let _ = app
                .state::<Sender<Event>>()
                .send(Event::Improved(id, result))
                .await;
        }));
        Ok(())
    }

    async fn deliver(&mut self, text: String, error: Option<String>) -> Result<(), String> {
        self.cancel_request();
        let text = dictionary::apply(text, &self.settings.dictate_replacements)?;
        clipboard::write_dictation(&self.app, &text)?;
        self.phase = Phase::Idle;
        let insert = self.settings.dictate_output_mode == "insert";
        if insert {
            if let Err(message) =
                frontmost::paste_into_frontmost(self.app.clone(), self.app.state()).await
            {
                windows::hide(&self.app, "dictate")?;
                self.status(json!({ "message": format!("Copied, but could not paste: {message}"), "type": "error" }));
                return Ok(());
            }
        } else {
            self.restore();
        }
        if let Some(message) = error {
            windows::hide(&self.app, "dictate")?;
            let result = if insert {
                "Inserted original"
            } else {
                "Copied original"
            };
            self.status(json!({ "message": format!("{result}. Could not improve dictation: {message}"), "type": "error" }));
            if message.contains("Keys & models")
                || message == "On-device rewrite model is not installed."
            {
                windows::dashboard(&self.app, "providers")?;
            }
        } else {
            self.notify("dictate:success")?;
            windows::accept_dictate_clicks(&self.app, false)?;
            let app = self.app.clone();
            let id = self.id;
            spawn(async move {
                tokio::time::sleep(SUCCESS_VISIBLE).await;
                send(&app, Event::Hide(id));
            });
        }
        Ok(())
    }

    fn notify(&self, event: &str) -> Result<(), String> {
        self.app
            .emit_to("dictate", event, self.id)
            .map_err(|e| e.to_string())
    }

    fn restore(&self) {
        frontmost::restore_frontmost_app(self.app.clone(), self.app.state());
    }

    fn cancel_request(&mut self) {
        self.stream = None;
        if let Some(task) = self.request.take() {
            task.abort();
        }
    }

    fn close(&mut self) -> Result<(), String> {
        self.cancel_request();
        windows::hide(&self.app, "dictate")?;
        self.restore();
        Ok(())
    }

    async fn failure(&mut self, message: String, detail: Option<String>, retryable: bool) {
        if self.settings.dictation_provider == "apple" && self.phase.recording() {
            if let Err(error) = apple::apple_dictation_cancel().await {
                log::error!("Could not stop Apple dictation: {error}");
            }
        }
        if let Err(error) = self.close() {
            log::error!("Could not close the dictation overlay: {error}");
        }
        self.phase = if retryable {
            Phase::RetryAvailable
        } else {
            self.recording = Vec::new();
            Phase::Idle
        };
        clipboard::end_dictation(&self.app);
        self.status(json!({
            "type": "error", "message": message, "detail": detail,
            "retryRecordingId": retryable.then_some(self.id), "autohide": !retryable,
        }));
    }

    fn status(&self, value: Value) {
        if let Err(error) = windows::status(&self.app, value) {
            log::error!("Could not show dictation status: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_tap_latches_while_holding_commits_on_release() {
        let at = Instant::now();
        let phase = Phase::Held(at);
        assert!(phase.tap(at + Duration::from_millis(449)));
        assert!(!phase.tap(at + Duration::from_millis(450)));
        assert!(!Phase::Latched.tap(at));
    }

    #[test]
    fn a_disconnected_saved_microphone_is_missing_but_the_default_never_is() {
        let devices = [apple::AudioInputDevice {
            id: "office".into(),
            label: "Office headset".into(),
        }];
        assert!(microphone_missing("home", &devices));
        assert!(!microphone_missing("office", &devices));
        assert!(!microphone_missing("", &devices));
    }

    #[test]
    fn do_not_register_menu_shortcuts() {
        assert!(parse_shortcut("CommandOrControl+C").is_err());
        assert!(parse_shortcut("CommandOrControl+Shift+Space").is_ok());
        assert!(parse_shortcut("Alt+Space").is_ok());
        assert!(parse_shortcut("CommandOrControl+Shift+Enter").is_ok());
    }
}
