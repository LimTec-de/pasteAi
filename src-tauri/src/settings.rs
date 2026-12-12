use crate::{
    dictation,
    dictionary::{self, Replacement},
    local_llm, tray,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};
use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    #[serde(default)]
    pub id: u64,
    pub title: String,
    pub prompt: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default = "clipboard")]
    pub output_mode: String,
    #[serde(default)]
    pub ask_for_context: bool,
}

fn clipboard() -> String {
    "clipboard".into()
}

static BUILTINS: LazyLock<Vec<Prompt>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("prompts.json")).expect("invalid bundled prompts")
});

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub llm_type: String,
    pub server_url: String,
    pub has_server_key: bool,
    pub has_openai_key: bool,
    pub show_start: bool,
    pub improve_html: bool,
    pub ask_every_time: bool,
    pub default_prompt_id: Option<u64>,
    pub dictate_shortcut: String,
    pub dictation_provider: String,
    pub dictate_languages: Vec<String>,
    pub dictate_downloaded_languages: Vec<String>,
    pub dictate_microphone_id: String,
    pub dictate_output_mode: String,
    pub dictate_prompt_id: Option<u64>,
    pub dictate_vocabulary: Vec<String>,
    pub dictate_replacements: Vec<Replacement>,
    prompts: Vec<Prompt>,
    builtin_output_modes: HashMap<u64, String>,
    builtin_ask_for_context: HashMap<u64, bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            llm_type: "openai".into(),
            server_url: option_env!("PASTEAI_BASE_URL").unwrap_or_default().into(),
            has_server_key: false,
            has_openai_key: false,
            show_start: true,
            improve_html: true,
            ask_every_time: true,
            default_prompt_id: None,
            dictate_shortcut: "CommandOrControl+Shift+Space".into(),
            dictation_provider: "openai".into(),
            dictate_languages: vec!["de".into(), "en".into()],
            dictate_downloaded_languages: vec!["de".into(), "en".into()],
            dictate_microphone_id: String::new(),
            dictate_output_mode: "insert".into(),
            dictate_prompt_id: Some(6),
            dictate_vocabulary: vec![],
            dictate_replacements: vec![],
            prompts: vec![],
            builtin_output_modes: HashMap::new(),
            builtin_ask_for_context: HashMap::new(),
        }
    }
}

impl Settings {
    pub fn prompts(&self) -> Vec<Prompt> {
        BUILTINS
            .iter()
            .cloned()
            .map(|mut p| {
                if let Some(mode) = self.builtin_output_modes.get(&p.id) {
                    p.output_mode.clone_from(mode);
                }
                p.ask_for_context = self
                    .builtin_ask_for_context
                    .get(&p.id)
                    .copied()
                    .unwrap_or(false);
                p
            })
            .chain(self.prompts.iter().cloned())
            .collect()
    }

    pub fn dictation_prompt(&self) -> Option<String> {
        let id = self.dictate_prompt_id?;
        self.prompts()
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| p.prompt)
    }

    fn validate(&mut self) -> Result<(), String> {
        for provider in [&self.llm_type, &self.dictation_provider] {
            if !matches!(provider.as_str(), "openai" | "pasteai" | "apple" | "local") {
                return Err("Unknown provider".into());
            }
        }
        if !matches!(self.dictate_output_mode.as_str(), "insert" | "clipboard") {
            return Err("Invalid dictation output".into());
        }
        if !self.server_url.is_empty() {
            self.server_url = server_origin(&self.server_url)?;
        }
        if self.dictate_languages.is_empty() {
            return Err("Select at least one dictation language".into());
        }
        for language in &self.dictate_languages {
            if !self.dictate_downloaded_languages.contains(language) {
                self.dictate_downloaded_languages.push(language.clone());
            }
        }
        dictionary::normalize(&mut self.dictate_vocabulary, &mut self.dictate_replacements);
        let exists = |id| BUILTINS.iter().chain(&self.prompts).any(|p| p.id == id);
        if !self.default_prompt_id.is_some_and(exists) {
            self.default_prompt_id = None;
            self.ask_every_time = true;
        }
        if self.dictate_prompt_id.is_some_and(|id| !exists(id)) {
            self.dictate_prompt_id = Some(6);
        }
        Ok(())
    }

    fn edit_prompt(&mut self, id: Option<u64>, mut prompt: Prompt) -> Result<u64, String> {
        if !matches!(prompt.output_mode.as_str(), "window" | "clipboard") {
            return Err("Choose an output destination".into());
        }
        if let Some(id) = id.filter(|id| BUILTINS.iter().any(|p| p.id == *id)) {
            self.builtin_output_modes.insert(id, prompt.output_mode);
            self.builtin_ask_for_context
                .insert(id, prompt.ask_for_context);
            return Ok(id);
        }
        if prompt.prompt.trim().is_empty() || prompt.title.trim().is_empty() {
            return Err("Enter a title and instructions".into());
        }
        prompt.id =
            id.unwrap_or_else(|| self.prompts.iter().map(|p| p.id).max().unwrap_or(999) + 1);
        prompt.identifier = slug(&prompt);
        if BUILTINS
            .iter()
            .chain(&self.prompts)
            .any(|p| p.id != prompt.id && p.identifier.eq_ignore_ascii_case(&prompt.identifier))
        {
            return Err(format!(
                "The identifier “{}” is already in use.",
                prompt.identifier
            ));
        }
        let saved_id = prompt.id;
        if id.is_some() {
            *self
                .prompts
                .iter_mut()
                .find(|p| p.id == saved_id)
                .ok_or("Unknown prompt")? = prompt;
        } else {
            self.prompts.push(prompt);
        }
        Ok(saved_id)
    }
}

fn slug(p: &Prompt) -> String {
    for source in [&p.identifier, &p.title] {
        let slug = source
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase();
        if !slug.is_empty() {
            return slug;
        }
    }
    format!("prompt-{}", p.id)
}

fn server_origin(input: &str) -> Result<String, String> {
    let invalid = "Enter an HTTPS server URL without credentials, path, query or fragment.";
    let url = reqwest::Url::parse(input.trim()).map_err(|_| invalid)?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid.into());
    }
    Ok(url.origin().ascii_serialization())
}

// Keep the production service and file compatible with installed versions.
const fn profile(dev: bool) -> (&'static str, &'static str) {
    if dev {
        ("com.pasteai.app.dev", "pastai-dev.json")
    } else {
        ("com.pasteai.app", "pastai.json")
    }
}

const PROFILE: (&str, &str) = profile(cfg!(debug_assertions) || tauri::is_dev());

fn credential(account: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(PROFILE.0, account)
        .map_err(|e| format!("Cannot access the system keychain: {e}"))
}

fn read_key(account: &str) -> Result<String, String> {
    credential(account)?
        .get_password()
        .map_err(|e| format!("Cannot read your key in Keys & models: {e}"))
}

fn write_key(account: &str, key: &str) -> Result<(), String> {
    let entry = credential(account)?;
    if key.is_empty() {
        return match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Cannot delete key: {e}")),
        };
    }
    entry
        .set_password(key)
        .map_err(|e| format!("Cannot save key: {e}"))
}

type Secret = Arc<Zeroizing<String>>;

// Separate from serializable Settings. Serialize first reads and writes so a
// concurrent request cannot cause a second prompt or restore a removed key.
#[derive(Default)]
struct SessionKeys(Mutex<HashMap<String, Secret>>);

impl SessionKeys {
    fn get(
        &self,
        account: String,
        read: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Secret, String> {
        let mut keys = self.0.lock().unwrap();
        if let Some(key) = keys.get(&account) {
            return Ok(key.clone());
        }
        let key = Arc::new(Zeroizing::new(read(&account)?));
        keys.insert(account, key.clone());
        Ok(key)
    }

    fn save(
        &self,
        account: &str,
        value: &str,
        write: impl FnOnce(&str, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        if !value.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("The key must not contain whitespace or control characters.".into());
        }
        let mut keys = self.0.lock().unwrap();
        keys.remove(account);
        write(account, value)?;
        if !value.is_empty() {
            keys.insert(
                account.to_owned(),
                Arc::new(Zeroizing::new(value.to_owned())),
            );
        }
        Ok(())
    }
}

fn key_account(settings: &Settings, provider: &str) -> Result<String, String> {
    match provider {
        "openai" if settings.has_openai_key => Ok("openai".to_owned()),
        "openai" => Err("Add your OpenAI key in Keys & models.".into()),
        "pasteai" if settings.has_server_key => server_origin(&settings.server_url),
        _ => Err("Configure your server URL and access key in Keys & models.".into()),
    }
}

pub async fn key(app: &AppHandle, settings: &Settings, provider: &str) -> Result<Secret, String> {
    let account = key_account(settings, provider)?;
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<Store>().keys.get(account, read_key))
        .await
        .map_err(|e| e.to_string())?
}

struct Store {
    path: PathBuf,
    settings: Mutex<Settings>,
    keys: SessionKeys,
}

impl Store {
    fn persist(&self, value: &Settings) -> Result<(), String> {
        let temp = self.path.with_extension("tmp");
        let body = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
        fs::write(&temp, body)
            .and_then(|_| fs::rename(&temp, &self.path))
            .map_err(|e| e.to_string())
    }

    fn commit(&self, current: &mut Settings, next: Settings) -> Result<Option<String>, String> {
        if let Err(error) = self.persist(&next) {
            if next.has_server_key && next.server_url != current.server_url {
                self.keys.0.lock().unwrap().remove(&next.server_url);
            }
            return Err(error);
        }
        let previous = std::mem::replace(current, next);
        // Keep the old credential until the new server is on disk.
        Ok((previous.has_server_key
            && current.has_server_key
            && previous.server_url != current.server_url)
            .then_some(previous.server_url))
    }
}

fn load(mut raw: Value, keys: &SessionKeys) -> Result<Settings, String> {
    let data = raw.as_object_mut().ok_or("Invalid settings file")?;
    for (old, new) in [
        ("llm_type", "llmType"),
        ("show_start", "showStart"),
        ("openai_api_key", "openaiApiKey"),
    ] {
        if let Some(v) = data.remove(old) {
            data.entry(new).or_insert(v);
        }
    }
    if data.get("llmType") == Some(&json!("ollama")) {
        data.insert("llmType".into(), json!("local"));
    }
    if let Some(lang) = data.remove("dictateLanguage") {
        if lang != "auto" {
            data.entry("dictateLanguages").or_insert(json!([lang]));
        }
    }
    let old_key = data.remove("openaiApiKey");
    if !data.contains_key("askEveryTime")
        && data.get("defaultPromptId").is_some_and(Value::is_number)
    {
        data.insert("askEveryTime".into(), json!(false));
    }
    let mut settings: Settings =
        serde_json::from_value(raw).map_err(|e| format!("Invalid settings: {e}"))?;
    for prompt in &mut settings.prompts {
        if prompt.identifier.is_empty() {
            prompt.identifier = slug(prompt);
        }
    }
    settings.validate()?;
    if let Some(key) = old_key
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        keys.save("openai", key, |account, value| {
            write_key(account, value)?;
            // Verify migration before removing the legacy copy from disk.
            if Zeroizing::new(read_key(account)?).as_str() != value {
                return Err("Could not verify the saved key.".into());
            }
            Ok(())
        })?;
        settings.has_openai_key = true;
    }
    Ok(settings)
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(PROFILE.1);
    let raw = match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| format!("Invalid settings: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.to_string()),
    };
    let keys = SessionKeys::default();
    let settings = load(raw, &keys)?;
    let store = Store {
        path,
        settings: Mutex::new(settings),
        keys,
    };
    store.persist(&store.settings.lock().unwrap())?;
    app.manage(store);
    Ok(())
}

pub fn snapshot(app: &AppHandle) -> Settings {
    app.state::<Store>().settings.lock().unwrap().clone()
}

pub fn warmup(app: &AppHandle, local: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = if local {
            match local_llm::local_llm_status(app.clone(), app.state()).await {
                Ok(status) if status.installed => local_llm::local_llm_preload(app.clone()).await,
                Ok(_) => Ok(()),
                Err(e) => Err(e),
            }
        } else {
            local_llm::local_llm_unload(app).await
        };
        if let Err(e) = result {
            log::error!("Could not prepare local model: {e}");
        }
    });
}

fn change<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut Settings) -> Result<T, String>,
) -> Result<T, String> {
    let store = app.state::<Store>();
    let mut current = store.settings.lock().unwrap();
    let mut next = current.clone();
    let result = f(&mut next)?;
    next.validate()?;
    if next == *current {
        return Ok(result);
    }
    let update_dictation = current.dictation_provider != next.dictation_provider;
    let provider_changed = current.llm_type != next.llm_type;
    let prompts_changed = current.prompts != next.prompts
        || current.builtin_output_modes != next.builtin_output_modes
        || current.builtin_ask_for_context != next.builtin_ask_for_context;
    let local = next.llm_type == "local";
    let replaced_server = store.commit(&mut current, next)?;
    let cleanup = replaced_server.map(|old| store.keys.save(&old, "", write_key));
    drop(current);
    if provider_changed {
        warmup(app, local);
    }
    if update_dictation {
        dictation::reregister(app);
    }
    tray::refresh(app)?;
    app.emit_to(
        "dashboard",
        if prompts_changed {
            "prompts:changed"
        } else {
            "settings:changed"
        },
        (),
    )
    .map_err(|e| e.to_string())?;
    if let Some(Err(error)) = cleanup {
        return Err(format!(
            "Server changed, but the previous key could not be removed. {error}"
        ));
    }
    Ok(result)
}

pub fn patch(app: &AppHandle, values: Value) -> Result<(), String> {
    change(app, |settings| {
        let mut raw = serde_json::to_value(&*settings).map_err(|e| e.to_string())?;
        for (k, v) in values.as_object().ok_or("Invalid settings patch")? {
            if raw.get(k).is_none()
                || matches!(
                    k.as_str(),
                    "serverUrl"
                        | "hasServerKey"
                        | "hasOpenaiKey"
                        | "prompts"
                        | "builtinOutputModes"
                        | "builtinAskForContext"
                )
            {
                return Err(format!("Cannot change {k} here"));
            }
            raw[k] = v.clone();
        }
        *settings = serde_json::from_value(raw).map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Settings {
    snapshot(&app)
}

#[tauri::command]
pub fn get_prompts(app: AppHandle) -> Vec<Prompt> {
    snapshot(&app).prompts()
}

#[tauri::command]
pub async fn update_settings(app: AppHandle, values: Value) -> Result<(), String> {
    if values.get("dictateShortcut").is_some() {
        return dictation::set_shortcut(&app, values).await;
    }
    patch(&app, values)
}

#[tauri::command]
pub async fn save_prompt(app: AppHandle, id: Option<u64>, prompt: Prompt) -> Result<u64, String> {
    change(&app, |s| s.edit_prompt(id, prompt))
}

#[tauri::command]
pub async fn delete_prompt(app: AppHandle, id: u64) -> Result<(), String> {
    change(&app, |s| {
        let index = s
            .prompts
            .iter()
            .position(|p| p.id == id)
            .ok_or("Unknown custom prompt")?;
        s.prompts.remove(index);
        Ok(())
    })
}

#[tauri::command]
pub async fn save_openai_key(app: AppHandle, key: String) -> Result<(), String> {
    let key = Zeroizing::new(key);
    tauri::async_runtime::spawn_blocking(move || {
        change(&app, |settings| {
            app.state::<Store>()
                .keys
                .save("openai", key.trim(), write_key)?;
            settings.has_openai_key = !key.trim().is_empty();
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_server(app: AppHandle, url: String, key: String) -> Result<(), String> {
    let key = Zeroizing::new(key);
    tauri::async_runtime::spawn_blocking(move || {
        change(&app, |settings| {
            let store = app.state::<Store>();
            let url = if url.trim().is_empty() && key.trim().is_empty() {
                String::new()
            } else {
                if key.trim().is_empty() {
                    return Err("Enter the server access key".into());
                }
                server_origin(&url)?
            };
            if !url.is_empty() {
                store.keys.save(&url, key.trim(), write_key)?;
            }
            if settings.has_server_key && url.is_empty() {
                store.keys.save(&settings.server_url, "", write_key)?;
            }
            settings.has_server_key = !url.is_empty();
            settings.server_url = url;
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(raw: Value) -> Result<Settings, String> {
        super::load(raw, &SessionKeys::default())
    }

    #[test]
    fn development_keeps_both_keys_and_settings_separate_from_installed_apps() {
        assert_eq!(profile(false), ("com.pasteai.app", "pastai.json"));
        assert_ne!(profile(true).0, profile(false).0);
        assert_ne!(profile(true).1, profile(false).1);
    }

    #[test]
    fn dictation_and_cleanup_share_one_read_per_origin_and_session() {
        let keys = SessionKeys::default();
        let mut s = Settings {
            has_openai_key: true,
            has_server_key: true,
            server_url: "https://EXAMPLE.org:443/".into(),
            dictation_provider: "pasteai".into(),
            llm_type: "pasteai".into(),
            ..Default::default()
        };
        let audio = key_account(&s, &s.dictation_provider).unwrap();
        assert_eq!(audio, "https://example.org");
        keys.get(audio.clone(), |_| Ok("server".into())).unwrap();
        let direct = key_account(&s, "openai").unwrap();
        assert_eq!(
            keys.get(direct, |_| Ok("direct".into())).unwrap().as_str(),
            "direct"
        );
        s.server_url = "https://example.org".into();
        let cleanup = key_account(&s, &s.llm_type).unwrap();
        assert_eq!(
            keys.get(cleanup, |_| panic!("second read"))
                .unwrap()
                .as_str(),
            "server"
        );
        s.server_url = "https://example.org:9443".into();
        let other = key_account(&s, "pasteai").unwrap();
        assert!(keys.get(other, |_| Err("no key".into())).is_err());
        s.has_server_key = false;
        assert!(key_account(&s, "pasteai").is_err());
        assert!(SessionKeys::default()
            .get(audio, |_| Err("locked".into()))
            .is_err());
    }

    #[test]
    fn simultaneous_requests_read_the_keychain_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let keys = SessionKeys::default();
        let reads = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    keys.get("openai".into(), |_| {
                        reads.fetch_add(1, Ordering::Relaxed);
                        Ok("key".into())
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(reads.into_inner(), 1);
    }

    #[test]
    fn saving_replaces_the_session_key_and_removal_clears_it() {
        let keys = SessionKeys::default();
        let account = "openai";
        assert!(keys.get(account.into(), |_| Err("denied".into())).is_err());
        keys.get(account.into(), |_| Ok("old".into())).unwrap();
        keys.save(account, "new", |_, _| Ok(())).unwrap();
        assert!(keys.save(account, "bad key", |_, _| panic!()).is_err());
        assert_eq!(
            keys.get(account.into(), |_| panic!("read after save"))
                .unwrap()
                .as_str(),
            "new"
        );
        keys.save(account, "", |_, _| Ok(())).unwrap();
        assert!(keys.get(account.into(), |_| Err("deleted".into())).is_err());
        keys.save(account, "saved", |_, _| Ok(())).unwrap();
        assert!(keys
            .save(account, "unsaved", |_, _| Err("failed".into()))
            .is_err());
        assert!(keys.get(account.into(), |_| Err("locked".into())).is_err());
    }

    #[test]
    fn server_switch_retires_the_old_key_only_after_persisting_the_new_origin() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let old = "https://old.example.org";
        let new = "https://new.example.org";
        let store = Store {
            path: dir.join("settings.json"),
            settings: Mutex::new(Settings {
                server_url: old.into(),
                has_server_key: true,
                ..Default::default()
            }),
            keys: SessionKeys::default(),
        };
        let mut current = store.settings.lock().unwrap();
        let mut next = current.clone();
        next.server_url = new.into();
        store.keys.save(old, "old", |_, _| Ok(())).unwrap();
        store.keys.save(new, "new", |_, _| Ok(())).unwrap();
        assert!(store.commit(&mut current, next.clone()).is_err());
        assert_eq!(current.server_url, old);
        assert!(store.keys.get(old.into(), |_| panic!()).is_ok());
        assert!(store
            .keys
            .get(new.into(), |_| Err("missing".into()))
            .is_err());

        fs::create_dir(&dir).unwrap();
        assert_eq!(
            store.commit(&mut current, next).unwrap().as_deref(),
            Some(old)
        );
        assert_eq!(current.server_url, new);
        fs::remove_file(store.path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn new_installation_requires_explicit_credentials() {
        let s = load(json!({})).unwrap();
        assert!(!s.has_server_key && !s.has_openai_key);
        assert_eq!(
            s.server_url,
            option_env!("PASTEAI_BASE_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
        );
        assert_eq!(s.prompts()[0].id, 0);
        assert!(s.dictation_prompt().is_some());
    }

    #[test]
    fn preferences_round_trip_preserves_prompt_overrides_and_local_dictionary() {
        let s = load(json!({
            "llm_type":"ollama","defaultPromptId":0,
            "builtinOutputModes":{"0":"window"},"builtinAskForContext":{"0":true},
            "prompts":[{"id":1000,"title":"My prompt","prompt":"Refine this"}],
            "dictateReplacements":[{"from":"my name","to":"MyName"}],
            "dictateLanguage":"fr"
        }))
        .unwrap();
        let restored = load(serde_json::to_value(s).unwrap()).unwrap();
        assert_eq!(restored.llm_type, "local");
        assert!(restored.prompts()[0].ask_for_context);
        assert_eq!(restored.prompts()[0].output_mode, "window");
        assert_eq!(restored.prompts().last().unwrap().identifier, "my-prompt");
        assert_eq!(restored.dictate_languages, ["fr"]);
        assert!(!restored.dictate_replacements[0].id.is_empty());
    }

    #[test]
    fn legacy_ids_are_not_server_authorization() {
        let s = load(
            json!({"llmType":"pasteai","appId":"old","email":"a@example.org","defaultPromptId":0}),
        )
        .unwrap();
        assert!(!s.has_server_key && !s.ask_every_time);
        let output = serde_json::to_value(s).unwrap();
        assert!(
            output.get("appId").is_none()
                && output.get("email").is_none()
                && output.get("openaiApiKey").is_none()
        );
    }
    #[test]
    fn origin_must_not_include_credentials_or_request_data() {
        assert_eq!(
            server_origin("https://example.org:9443/").unwrap(),
            "https://example.org:9443"
        );
        for s in [
            "http://example.org",
            "https://user@example.com",
            "https://example.com/api",
            "https://example.com?a=b",
            "https://example.com/#test",
            "",
        ] {
            assert!(server_origin(s).is_err());
        }
    }
    #[test]
    fn prompt_ids_are_unique_and_builtins_keep_their_instructions() {
        let mut s = Settings::default();
        let mut p = BUILTINS[0].clone();
        assert!(s.edit_prompt(None, p.clone()).is_err());
        p.identifier = "New idea".into();
        assert_eq!(s.edit_prompt(None, p.clone()).unwrap(), 1000);
        p.prompt = "Modified".into();
        p.ask_for_context = true;
        s.edit_prompt(Some(0), p).unwrap();
        assert_eq!(s.prompts()[0].prompt, BUILTINS[0].prompt);
        assert!(s.prompts()[0].ask_for_context);
    }
}
