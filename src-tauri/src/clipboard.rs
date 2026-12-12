use crate::{
    dictation,
    dictionary::{self, Replacement},
    provider,
    settings::{self, Prompt, Settings},
    windows,
};
use regex::Regex;
use scraper::{ElementRef, Html};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tauri::{
    async_runtime::{self, spawn, Sender},
    AppHandle, Listener, Manager,
};
use tauri_plugin_clipboard::Clipboard;

#[derive(Default)]
struct Copies {
    last: Option<Instant>,
    digest: [u8; 32],
    count: u8,
}

#[derive(Debug, PartialEq)]
struct Input {
    text: String,
    html: Option<String>,
    identifier: Option<String>,
}

impl Copies {
    fn observe(&mut self, text: String, now: Instant) -> Option<Input> {
        let delta = self
            .last
            .replace(now)
            .map(|t| now.saturating_duration_since(t));
        if delta.is_some_and(|d| d < Duration::from_millis(100)) {
            return None;
        }
        if let Some(rest) = text
            .get(8..)
            .filter(|_| text[..8].eq_ignore_ascii_case("pasteai:"))
        {
            let (identifier, body) = match rest.split_once(':') {
                Some((name, body))
                    if !name.is_empty()
                        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') =>
                {
                    (Some(name.to_owned()), body)
                }
                _ => (None, rest),
            };
            *self = Self::default();
            return (!body.trim().is_empty()).then(|| Input {
                text: body.trim_start().into(),
                html: None,
                identifier,
            });
        }
        // Avoid retaining the last arbitrary clipboard value between copy events.
        let digest: [u8; 32] = Sha256::digest(&text).into();
        if digest != self.digest || delta.is_some_and(|d| d > Duration::from_secs(3)) {
            self.count = 0;
            self.digest = digest;
        }
        self.count += 1;
        if self.count < 3 {
            return None;
        }
        *self = Self::default();
        (!text.trim().is_empty()).then_some(Input {
            text,
            html: None,
            identifier: None,
        })
    }
}

fn plain(html: &str) -> String {
    static BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
    let mut output = String::new();
    let doc = Html::parse_fragment(html);
    let mut pending = vec![*doc.root_element()];
    while let Some(node) = pending.pop() {
        if let Some(text) = node.value().as_text() {
            output.push_str(text);
            continue;
        }
        let Some(element) = ElementRef::wrap(node) else {
            continue;
        };
        if element.attr("itemtype") == Some("http://schema.skype.com/Emoji") {
            if let Some(label) = [element.attr("itemscope"), element.attr("aria-label")]
                .into_iter()
                .flatten()
                .find(|s| !s.trim().is_empty())
            {
                output.push_str(label);
                continue;
            }
        }
        match element.value().name() {
            "img" => output.push_str(element.attr("alt").unwrap_or_default()),
            "script" | "style" | "head" => (),
            _ => pending.extend(element.children().rev()),
        }
    }
    BREAKS
        .replace_all(output.trim(), "\n\n")
        .replace('\u{a0}', " ")
}

fn unfence(value: &str) -> &str {
    static FENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)^```(?:html)?\s*(.*?)```$").unwrap());
    let value = value.trim();
    FENCE
        .captures(value)
        .map_or(value, |m| m.get(1).unwrap().as_str().trim())
}

#[derive(Default)]
enum Mode {
    #[default]
    Idle,
    Dictation,
    Text,
}

#[derive(Default)]
struct Monitor {
    mode: Mode,
    copies: Copies,
    cooldown: Option<Instant>,
    learn: Option<(Instant, String)>,
    suggestions: Vec<Replacement>,
}

fn monitor(app: &AppHandle) -> tauri::State<'_, Mutex<Monitor>> {
    app.state()
}

pub fn begin_dictation(app: &AppHandle) -> bool {
    let state = monitor(app);
    let mut state = state.lock().unwrap();
    if !matches!(state.mode, Mode::Idle) {
        return false;
    }
    *state = Monitor {
        mode: Mode::Dictation,
        ..Monitor::default()
    };
    true
}

pub fn end_dictation(app: &AppHandle) {
    let state = monitor(app);
    let mut state = state.lock().unwrap();
    if matches!(state.mode, Mode::Dictation) {
        state.mode = Mode::Idle;
    }
}

pub fn write_dictation(app: &AppHandle, text: &str) -> Result<(), String> {
    app.state::<Clipboard>().write_text(text.into())?;
    let now = Instant::now();
    *monitor(app).lock().unwrap() = Monitor {
        cooldown: Some(now + Duration::from_millis(250)),
        learn: Some((now, text.into())),
        ..Monitor::default()
    };
    Ok(())
}

#[derive(Clone)]
struct Rewrite {
    settings: Settings,
    text: String,
    prompt: String,
    html: bool,
    answer: bool,
}

impl Rewrite {
    fn new(input: Input, prompt: Prompt, extra: &str, settings: Settings) -> Result<Self, String> {
        let mut instructions = prompt.prompt;
        if !extra.trim().is_empty() {
            instructions.push_str("\n\nAdditional instruction from the user (this takes priority for this request):\n");
            instructions.push_str(extra.trim());
        }
        let answer = prompt.output_mode == "window";
        let html = settings.improve_html
            && !answer
            && input
                .html
                .as_ref()
                .is_some_and(|h| h.encode_utf16().count() <= 20_000);
        let text = match input.html {
            Some(fragment) if html => {
                instructions.push_str("\n\nThe input is an HTML fragment. Apply your instructions only to the visible text content. Preserve every HTML tag, attribute, inline style, emoji, image, link, list, and table exactly as given. Do not add, remove, or reorder elements. Output only the resulting HTML fragment with no explanation and no markdown code fences.");
                fragment
            }
            Some(fragment) => plain(&fragment),
            None => input.text,
        };
        if !html && text.encode_utf16().count() > 3000 {
            return Err("Text exceeds 3,000 characters.".into());
        }
        Ok(Self {
            settings,
            text,
            prompt: instructions,
            html,
            answer,
        })
    }
}

enum Event {
    Copy(Instant),
    Selected(u64, String),
    Cancelled,
    Action(String),
    Result(u64, Result<String, String>),
}

#[derive(Default)]
struct Controller {
    choosing: Option<Input>,
    job: Option<Rewrite>,
    generation: u64,
    request: Option<async_runtime::JoinHandle<()>>,
}

impl Controller {
    fn finish(&mut self, app: &AppHandle, wrote: bool) {
        self.choosing = None;
        self.job = None;
        if let Some(task) = self.request.take() {
            task.abort();
        }
        let state = monitor(app);
        let mut state = state.lock().unwrap();
        if matches!(state.mode, Mode::Text) {
            state.mode = Mode::Idle;
            state.cooldown = wrote.then(|| Instant::now() + Duration::from_millis(250));
        }
    }

    fn copied(&mut self, app: &AppHandle, now: Instant) -> Result<(), String> {
        let clipboard = app.state::<Clipboard>();
        let state = monitor(app);
        let mut state = state.lock().unwrap();
        if !matches!(state.mode, Mode::Idle)
            || state.cooldown.is_some_and(|until| now < until)
            || !clipboard.has_text()?
        {
            return Ok(());
        }
        let text = clipboard.read_text()?;
        if let Some((at, original)) = &state.learn {
            if now.saturating_duration_since(*at) >= Duration::from_secs(300) {
                state.learn = None;
            } else if let Some(pairs) = dictionary::learn(
                original,
                &text,
                &settings::snapshot(app).dictate_replacements,
            ) {
                state.learn = None;
                state.suggestions = pairs.clone();
                drop(state);
                if pairs.is_empty() {
                    return Ok(());
                }
                return windows::status(
                    app,
                    json!({"message":"Add these dictionary rules?","type":"info","pairs":pairs,
                    "actions":[{"id":"add","label":"Add"},{"id":"skip","label":"Skip"}]}),
                );
            }
        }
        let prefix = text
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("pasteai:"));
        let Some(mut input) = state.copies.observe(text, now) else {
            return Ok(());
        };
        state.mode = Mode::Text;
        state.suggestions.clear();
        drop(state);
        if input.text.encode_utf16().count() > 3000 {
            return Err("Text exceeds 3,000 characters.".into());
        }
        if !prefix && clipboard.has_html()? {
            let html = clipboard.read_html()?;
            if !html.trim().is_empty() {
                input.html = Some(html);
            }
        }
        let settings = settings::snapshot(app);
        let prompts = settings.prompts();
        if let Some(name) = input.identifier.take() {
            if let Some(prompt) = prompts
                .iter()
                .find(|p| p.identifier.eq_ignore_ascii_case(&name))
            {
                return self.start(app, input, prompt.clone(), "", settings);
            }
            input.text = format!("{name}: {}", input.text);
        }
        let default = prompts
            .iter()
            .find(|p| Some(p.id) == settings.default_prompt_id);
        let mode = match default {
            Some(p) if !settings.ask_every_time && !p.ask_for_context => {
                return self.start(app, input, p.clone(), "", settings)
            }
            Some(_) if !settings.ask_every_time => "extra",
            _ => "full",
        };
        self.choosing = Some(input);
        windows::show(
            app,
            "prompt",
            "prompt:open",
            json!({
                "mode":mode, "prompts":prompts, "defaultPromptId":settings.default_prompt_id, "preselected":default
            }),
        )
    }

    fn start(
        &mut self,
        app: &AppHandle,
        input: Input,
        prompt: Prompt,
        extra: &str,
        settings: Settings,
    ) -> Result<(), String> {
        self.job = Some(Rewrite::new(input, prompt, extra, settings)?);
        windows::status(
            app,
            json!({"message":"Improving text…","type":"working","autohide":false,"cancellable":true}),
        )?;
        self.run(app);
        Ok(())
    }

    fn run(&mut self, app: &AppHandle) {
        if let Some(task) = self.request.take() {
            task.abort();
        }
        self.generation += 1;
        let generation = self.generation;
        let app = app.clone();
        let job = self.job.clone().unwrap();
        self.request = Some(spawn(async move {
            let result = provider::improve(&app, &job.settings, &job.text, &job.prompt).await;
            let _ = app
                .state::<Sender<Event>>()
                .send(Event::Result(generation, result))
                .await;
        }));
    }

    async fn handle(&mut self, app: &AppHandle, event: Event) -> Result<(), String> {
        match event {
            Event::Copy(now) => return self.copied(app, now),
            Event::Selected(id, extra) => {
                if let Some(input) = self.choosing.take() {
                    let settings = settings::snapshot(app);
                    let prompt = settings
                        .prompts()
                        .into_iter()
                        .find(|p| p.id == id)
                        .ok_or("This prompt no longer exists.")?;
                    self.start(app, input, prompt, &extra, settings)?;
                }
            }
            Event::Cancelled if self.choosing.is_some() => self.finish(app, false),
            Event::Action(action) => match action.as_str() {
                "cancel" if self.job.is_some() => self.finish(app, false),
                "retry" if self.job.is_some() => self.run(app),
                "add" | "skip" => {
                    let pairs = std::mem::take(&mut monitor(app).lock().unwrap().suggestions);
                    if action == "add" && !pairs.is_empty() {
                        let mut s = settings::snapshot(app);
                        for pair in pairs {
                            if dictionary::speakable(&pair.to) {
                                s.dictate_vocabulary.push(pair.to.clone());
                            }
                            s.dictate_replacements.push(pair);
                        }
                        settings::patch(
                            app,
                            json!({"dictateVocabulary":s.dictate_vocabulary,"dictateReplacements":s.dictate_replacements}),
                        )?;
                        windows::status(app, json!({"message":"Dictionary updated","type":"ok"}))?;
                    }
                }
                _ => dictation::action(app, &action).await,
            },
            Event::Result(id, result) if self.generation == id && self.job.is_some() => {
                let result = result?;
                let job = self.job.as_ref().unwrap();
                if job.answer {
                    windows::hide(app, "status")?;
                    windows::show(app, "answer", "answer:show", json!({"text": result}))?;
                    self.finish(app, false);
                } else {
                    let clipboard = app.state::<Clipboard>();
                    if job.html {
                        let html = unfence(&result);
                        clipboard.write_html_and_text(html.into(), plain(html))?;
                    } else {
                        clipboard.write_text(result)?;
                    }
                    self.finish(app, true);
                    windows::status(app, json!({"message":"Improved text ready","type":"ok"}))?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    let (tx, mut rx) = async_runtime::channel(64);
    app.manage(Mutex::new(Monitor::default()));
    app.manage(tx.clone());
    for name in [
        "plugin:clipboard://clipboard-monitor/update",
        "prompt:selected",
        "prompt:cancelled",
        "status:action",
    ] {
        let tx = tx.clone();
        app.listen(name, move |event| {
            let payload = || serde_json::from_str::<Value>(event.payload()).unwrap_or_default();
            let message = match name {
                "prompt:selected" => {
                    let data = payload();
                    let Some(id) = data["prompt"]["id"].as_u64() else {
                        return;
                    };
                    Event::Selected(
                        id,
                        data["extraInstruction"].as_str().unwrap_or_default().into(),
                    )
                }
                "prompt:cancelled" => Event::Cancelled,
                "status:action" => {
                    Event::Action(payload()["action"].as_str().unwrap_or_default().into())
                }
                _ => Event::Copy(Instant::now()),
            };
            if let Err(error) = tx.try_send(message) {
                log::error!("Could not queue clipboard event: {error}");
            }
        });
    }
    let handle = app.clone();
    spawn(async move {
        let mut controller = Controller::default();
        while let Some(event) = rx.recv().await {
            if let Err(message) = controller.handle(&handle, event).await {
                controller.finish(&handle, false);
                if message.contains("Keys & models")
                    || message == "On-device rewrite model is not installed."
                {
                    let _ = windows::dashboard(&handle, "providers");
                }
                if let Err(e) = windows::status(&handle, json!({"message":message,"type":"error"}))
                {
                    log::error!("Could not show clipboard error: {e}");
                }
            }
        }
    });
    app.state::<Clipboard>().start_monitor(app.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_three_matching_copies_in_time_trigger_a_rewrite() {
        let start = Instant::now();
        let mut copies = Copies::default();
        let mut copy =
            |text: &str, ms| copies.observe(text.to_owned(), start + Duration::from_millis(ms));
        assert!(copy("a", 0).is_none());
        assert!(copy("a", 50).is_none());
        assert!(copy("a", 200).is_none());
        assert!(copy("a", 3201).is_none());
        assert!(copy("a", 3500).is_none());
        assert!(copy("b", 4000).is_none());
        assert!(copy("b", 4100).is_none());
        assert_eq!(copy("b", 7100).unwrap().text, "b");
        assert!(copy("b", 7500).is_none());
    }

    #[test]
    fn prefix_accepts_identifier_and_preserves_body() {
        let parse = |s: &str| Copies::default().observe(s.to_string(), Instant::now());
        let input = parse("PASTEAI:my-prompt:  hello:there").unwrap();
        assert_eq!(input.identifier.as_deref(), Some("my-prompt"));
        assert_eq!(input.text, "hello:there");
        assert_eq!(parse("PasteAI:  Grüße").unwrap().text, "Grüße");
        assert!(parse("pasteai:grammar: ").is_none());
        assert!(parse("1234567😀").is_none());
    }

    #[test]
    fn teams_emoji_and_html_fences_preserve_plain_alternative() {
        let html = "```HTML\n<p>Hi&nbsp;<span itemtype=\"http://schema.skype.com/Emoji\" itemscope=\"🙂\"><img alt=\"wrong\"></span> <img alt=\"Ana\"></p>\n```";
        assert_eq!(plain(unfence(html)), "Hi 🙂 Ana");
        assert_eq!(unfence("<p>Test</p>"), "<p>Test</p>");
    }

    #[test]
    fn rich_text_only_for_clipboard_and_extra_context_is_ephemeral() {
        let s = Settings::default();
        let mut prompt = s.prompts()[0].clone();
        let input = || Input {
            text: "Hi".into(),
            html: Some("<b>Hi</b>".into()),
            identifier: None,
        };
        let rich = Rewrite::new(input(), prompt.clone(), "  Formal  ", s.clone()).unwrap();
        assert!(rich.html && rich.prompt.contains("\nFormal\n"));
        assert_eq!(rich.text, "<b>Hi</b>");
        prompt.output_mode = "window".into();
        let answer = Rewrite::new(input(), prompt, "", s).unwrap();
        assert!(answer.answer && !answer.html);
        assert_eq!(answer.text, "Hi");
        assert!(!answer.prompt.contains("Formal"));
    }
}
