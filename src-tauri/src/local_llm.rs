use crate::model_download::{self, Status};
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use tauri::{AppHandle, Emitter, Manager, State};

const MODEL_FILE_NAME: &str = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
const MODEL_URL: &str = "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/d7f438a3f394c3cefaf521b22d4c581aa240a7e2/Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
const MODEL_SHA256: &str = "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597";
const MODEL_BYTES: u64 = 2_497_281_120;
const N_CTX: u32 = 4096;
const MAX_PREDICT: i32 = 1024;
const STATUS_EVENT: &str = "local-llm-status";
const NOT_INSTALLED: &str = "On-device rewrite model is not installed.";

#[derive(Default)]
pub struct LocalLlmState {
    model: Mutex<Option<LlamaModel>>,
    download: Mutex<Status>,
    loading: tokio::sync::Mutex<()>,
}

#[tauri::command]
pub async fn local_llm_status(
    app: AppHandle,
    state: State<'_, LocalLlmState>,
) -> Result<Status, String> {
    snapshot(&app, &state)
}

#[tauri::command]
pub async fn local_llm_install(app: AppHandle) -> Result<(), String> {
    ensure_loaded(app, true).await
}

#[tauri::command]
pub async fn local_llm_preload(app: AppHandle) -> Result<(), String> {
    ensure_loaded(app, false).await
}

async fn ensure_loaded(app: AppHandle, allow_download: bool) -> Result<(), String> {
    let state = app.state::<LocalLlmState>();
    let _loading = state.loading.lock().await;
    if state.model.lock().map_err(lock_error)?.is_some() {
        return Ok(());
    }
    let task = if model_installed(&app)? {
        load_installed
    } else if allow_download {
        run_install
    } else {
        return Err(NOT_INSTALLED.to_string());
    };
    model_download::run(&app, &state.download, emit_status, task).await
}

#[tauri::command]
pub async fn local_llm_unload(app: AppHandle) -> Result<(), String> {
    let state = app.state::<LocalLlmState>();
    let _loading = state.loading.lock().await;
    *state.model.lock().map_err(lock_error)? = None;
    emit_status(&app)?;
    Ok(())
}

#[tauri::command]
pub async fn local_llm_improve(
    app: AppHandle,
    system_prompt: String,
    text: String,
) -> Result<String, String> {
    local_llm_preload(app.clone()).await?;

    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LocalLlmState>();
        let model = state.model.lock().map_err(lock_error)?;
        let model = model
            .as_ref()
            .ok_or_else(|| "On-device rewrite model is not loaded.".to_string())?;
        generate(model, &system_prompt, &text)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn run_install(app: AppHandle) -> Result<(), String> {
    set_phase(&app, "download", "Downloading rewrite model…")?;
    let models_dir = models_root(&app)?;
    fs::create_dir_all(&models_dir).map_err(|error| error.to_string())?;
    let dest = models_dir.join(MODEL_FILE_NAME);
    let state = app.state::<LocalLlmState>();
    model_download::download(MODEL_URL, &dest, MODEL_BYTES, MODEL_SHA256, |bytes| {
        state.download.lock().map_err(lock_error)?.bytes = bytes;
        emit_status(&app)
    })?;

    load_installed(app)
}

fn load_installed(app: AppHandle) -> Result<(), String> {
    set_phase(&app, "load", "Loading rewrite model…")?;
    let model = load_model(&model_path(&app)?)?;
    let state = app.state::<LocalLlmState>();
    *state.model.lock().map_err(lock_error)? = Some(model);
    Ok(())
}

fn load_model(path: &Path) -> Result<LlamaModel, String> {
    let backend = llama_backend()?;
    let mut params = LlamaModelParams::default();
    if !backend.supports_gpu_offload() {
        params = params.with_n_gpu_layers(0);
    }
    LlamaModel::load_from_file(backend, path, &params)
        .map_err(|error| format!("Could not load the on-device rewrite model: {error}"))
}

fn generate(model: &LlamaModel, system_prompt: &str, text: &str) -> Result<String, String> {
    let backend = llama_backend()?;
    let threads = thread_count();
    let ctx_params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(N_CTX))
        .with_n_batch(N_CTX)
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let mut ctx = model
        .new_context(backend, ctx_params)
        .map_err(|error| format!("Could not start the on-device rewrite model: {error}"))?;

    let template = match model.chat_template(None) {
        Ok(template) => template,
        Err(_) => LlamaChatTemplate::new("chatml").map_err(|error| error.to_string())?,
    };
    let messages = vec![
        LlamaChatMessage::new("system".into(), system_prompt.to_string())
            .map_err(|error| error.to_string())?,
        LlamaChatMessage::new("user".into(), text.to_string()).map_err(|error| error.to_string())?,
    ];
    let prompt = model
        .apply_chat_template(&template, &messages, true)
        .map_err(|error| error.to_string())?;

    let vocab = model.vocab();
    let tokens = vocab.tokenize(prompt.as_bytes(), false, true);
    if tokens.is_empty() {
        return Ok(String::new());
    }

    let n_ctx = ctx.n_ctx() as i32;
    let prompt_len = i32::try_from(tokens.len()).map_err(|_| "Prompt is too long.".to_string())?;
    if prompt_len >= n_ctx - 1 {
        return Err("Text is too long for the on-device rewrite model.".to_string());
    }

    let mut batch = LlamaBatch::new(N_CTX as usize, 1);
    let last_index = prompt_len - 1;
    for (i, token) in (0_i32..).zip(tokens) {
        batch
            .add(token, i, &[0], i == last_index)
            .map_err(|error| error.to_string())?;
    }
    ctx.decode(&mut batch)
        .map_err(|error| format!("Could not run the on-device rewrite model: {error}"))?;

    let mut sampler = LlamaSampler::chain_simple([LlamaSampler::greedy()]);
    // A UTF-8 character may span multiple tokens.
    let mut output = Vec::with_capacity(4096);
    let mut n_cur = batch.n_tokens();
    let n_limit = (prompt_len + MAX_PREDICT).min(n_ctx);

    while n_cur < n_limit {
        let token = sampler.sample(&ctx, batch.n_tokens() - 1);
        if vocab.is_eog(token) {
            break;
        }

        vocab.token_to_piece_into(token, &mut output, true, None);

        batch.clear();
        batch
            .add(token, n_cur, &[0], true)
            .map_err(|error| error.to_string())?;
        ctx.decode(&mut batch)
            .map_err(|error| format!("Could not run the on-device rewrite model: {error}"))?;
        n_cur += 1;
    }

    let text = String::from_utf8(output)
        .map_err(|_| "The on-device rewrite model returned invalid UTF-8.".to_string())?;
    Ok(text.trim().to_owned())
}

fn llama_backend() -> Result<&'static LlamaBackend, String> {
    static BACKEND: OnceLock<LlamaBackend> = OnceLock::new();
    if let Some(backend) = BACKEND.get() {
        return Ok(backend);
    }

    let mut backend = LlamaBackend::init().map_err(|error| error.to_string())?;
    backend.void_logs();
    match BACKEND.set(backend) {
        Ok(()) => BACKEND
            .get()
            .ok_or_else(|| "Could not initialize the on-device rewrite engine.".to_string()),
        Err(_) => BACKEND
            .get()
            .ok_or_else(|| "Could not initialize the on-device rewrite engine.".to_string()),
    }
}

fn thread_count() -> i32 {
    std::thread::available_parallelism()
        .map(|value| value.get().min(4) as i32)
        .unwrap_or(2)
}

fn snapshot(app: &AppHandle, state: &LocalLlmState) -> Result<Status, String> {
    let mut status = state.download.lock().map_err(lock_error)?.clone();
    status.loaded = state.model.lock().map_err(lock_error)?.is_some();
    status.installed = model_installed(app)?;
    status.total = MODEL_BYTES;
    if status.message.is_empty() && !status.installed && !status.downloading {
        status.message = "Download Qwen3-4B Instruct (~2.5 GB) to rewrite offline.".into();
    }
    Ok(status)
}

fn emit_status(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<LocalLlmState>();
    let status = snapshot(app, &state)?;
    app.emit(STATUS_EVENT, status).map_err(|error| error.to_string())
}

fn set_phase(app: &AppHandle, phase: &'static str, message: &str) -> Result<(), String> {
    {
        let state = app.state::<LocalLlmState>();
        let mut download = state.download.lock().map_err(lock_error)?;
        download.phase = phase;
        download.message = message.to_string();
    }
    emit_status(app)
}

fn models_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("models"))
}

fn model_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(models_root(app)?.join(MODEL_FILE_NAME))
}

fn model_installed(app: &AppHandle) -> Result<bool, String> {
    let models_dir = models_root(app)?;
    let dest = models_dir.join(MODEL_FILE_NAME);
    Ok(file_looks_complete(&dest) && !dest.with_added_extension("part").is_file())
}

fn file_looks_complete(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| path.is_file() && meta.len() == MODEL_BYTES)
        .unwrap_or(false)
}

fn lock_error<T>(_: std::sync::PoisonError<T>) -> String {
    "Local rewrite engine lock poisoned".to_string()
}

#[test]
#[ignore = "requires PASTEAI_TEST_MODEL_DIR with the installed Qwen GGUF"]
fn local_rewrite_returns_utf8_text() {
    let dir = PathBuf::from(std::env::var_os("PASTEAI_TEST_MODEL_DIR").unwrap());
    let model = load_model(&dir.join(MODEL_FILE_NAME)).unwrap();
    let text = generate(
        &model,
        "Repeat the input exactly, without commentary.",
        "Grüße aus München!",
    )
    .unwrap();
    assert!(text.contains("München"), "Unexpected output: {text:?}");
}
