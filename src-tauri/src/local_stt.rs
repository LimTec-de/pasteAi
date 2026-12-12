use crate::model_download::{self, Status};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bzip2::read::BzDecoder;
use sherpa_onnx::{
    LinearResampler, OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig,
};
use tar::Archive;
use tauri::{AppHandle, Emitter, Manager, State};

const MODEL_DIR_NAME: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
const MODEL_ARCHIVE: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2";
const MODEL_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2";
const MODEL_BYTES: u64 = 487_211_443;
const MODEL_SHA256: &str = "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9";
const TARGET_SAMPLE_RATE: i32 = 16_000;
const STATUS_EVENT: &str = "local-stt-status";

#[derive(Default)]
pub struct LocalSttState {
    recognizer: Mutex<Option<OfflineRecognizer>>,
    download: Mutex<Status>,
    loading: tokio::sync::Mutex<()>,
}

#[tauri::command]
pub async fn local_stt_status(
    app: AppHandle,
    state: State<'_, LocalSttState>,
) -> Result<Status, String> {
    snapshot(&app, &state)
}

#[tauri::command]
pub async fn local_stt_install(app: AppHandle) -> Result<(), String> {
    ensure_loaded(app, true).await
}

#[tauri::command]
pub async fn local_stt_preload(app: AppHandle) -> Result<(), String> {
    ensure_loaded(app, false).await
}

async fn ensure_loaded(app: AppHandle, allow_download: bool) -> Result<(), String> {
    let state = app.state::<LocalSttState>();
    let _loading = state.loading.lock().await;
    if state.recognizer.lock().map_err(lock_error)?.is_some() {
        return Ok(());
    }
    let task = if model_installed(&app)? {
        load_installed
    } else if allow_download {
        run_install
    } else {
        return Err("On-device speech model is not installed.".to_string());
    };
    model_download::run(&app, &state.download, emit_status, task).await
}

#[tauri::command]
pub async fn local_stt_transcribe(
    app: AppHandle,
    pcm: Vec<u8>,
    sample_rate: u32,
) -> Result<String, String> {
    if pcm.is_empty() {
        return Ok(String::new());
    }

    local_stt_preload(app.clone()).await?;
    let samples = pcm16le_to_f32(&pcm)?;
    let rate = i32::try_from(sample_rate).map_err(|_| "Invalid sample rate".to_string())?;

    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LocalSttState>();
        let recognizer = state.recognizer.lock().map_err(lock_error)?;
        let recognizer = recognizer
            .as_ref()
            .ok_or_else(|| "On-device speech model is not loaded.".to_string())?;
        decode(recognizer, &samples, rate)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn run_install(app: AppHandle) -> Result<(), String> {
    set_phase(&app, "download", "Downloading speech model…")?;
    let models_dir = models_root(&app)?;
    fs::create_dir_all(&models_dir).map_err(|error| error.to_string())?;
    let archive_path = models_dir.join(MODEL_ARCHIVE);
    let staging = staging_dir(&models_dir);
    let state = app.state::<LocalSttState>();
    model_download::download(MODEL_URL, &archive_path, MODEL_BYTES, MODEL_SHA256, |bytes| {
        state.download.lock().map_err(lock_error)?.bytes = bytes;
        emit_status(&app)
    })?;
    set_phase(&app, "extract", "Extracting speech model…")?;
    extract_archive(&archive_path, &models_dir, &staging)?;
    if !model_files_present(&model_dir(&app)?) {
        let _ = fs::remove_dir_all(model_dir(&app)?);
        return Err("Speech model archive was missing required files.".to_string());
    }

    let _ = fs::remove_file(&archive_path);
    let _ = fs::remove_dir_all(&staging);

    load_installed(app)
}

fn load_installed(app: AppHandle) -> Result<(), String> {
    set_phase(&app, "load", "Loading speech model…")?;
    let dir = model_dir(&app)?;
    let recognizer = create_recognizer(&dir)?;
    let state = app.state::<LocalSttState>();
    *state.recognizer.lock().map_err(lock_error)? = Some(recognizer);
    Ok(())
}

fn extract_archive(archive_path: &Path, models_dir: &Path, staging: &Path) -> Result<(), String> {
    let dest = models_dir.join(MODEL_DIR_NAME);
    let _ = fs::remove_dir_all(staging);
    fs::create_dir_all(staging).map_err(|error| error.to_string())?;

    let result = (|| {
        let file = File::open(archive_path).map_err(|error| error.to_string())?;
        let decoder = BzDecoder::new(file);
        let mut archive = Archive::new(decoder);
        archive.unpack(staging).map_err(|error| error.to_string())?;

        let unpacked = staging.join(MODEL_DIR_NAME);
        if !unpacked.is_dir() || !model_files_present(&unpacked) {
            return Err("Speech model archive was missing required files.".to_string());
        }

        let _ = fs::remove_dir_all(&dest);
        fs::rename(&unpacked, &dest).map_err(|error| error.to_string())?;
        Ok(())
    })();

    let _ = fs::remove_dir_all(staging);
    result
}

fn create_recognizer(dir: &Path) -> Result<OfflineRecognizer, String> {
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.transducer = OfflineTransducerModelConfig {
        encoder: Some(path_string(dir.join("encoder.int8.onnx"))),
        decoder: Some(path_string(dir.join("decoder.int8.onnx"))),
        joiner: Some(path_string(dir.join("joiner.int8.onnx"))),
    };
    config.model_config.tokens = Some(path_string(dir.join("tokens.txt")));
    config.model_config.model_type = Some("nemo_transducer".into());
    config.model_config.provider = Some("cpu".into());
    config.decoding_method = Some("greedy_search".into());
    config.model_config.num_threads = std::thread::available_parallelism()
        .map(|value| value.get().min(4) as i32)
        .unwrap_or(2);

    OfflineRecognizer::create(&config).ok_or_else(|| {
        "Could not load the on-device speech model.".to_string()
    })
}

fn decode(recognizer: &OfflineRecognizer, samples: &[f32], sample_rate: i32) -> Result<String, String> {
    let resampled = if sample_rate == TARGET_SAMPLE_RATE {
        samples.to_vec()
    } else {
        let resampler = LinearResampler::create(sample_rate, TARGET_SAMPLE_RATE)
            .ok_or_else(|| "Could not resample microphone audio.".to_string())?;
        resampler.resample(samples, true)
    };

    if resampled.is_empty() {
        return Ok(String::new());
    }

    let stream = recognizer.create_stream();
    stream.accept_waveform(TARGET_SAMPLE_RATE, &resampled);
    recognizer.decode(&stream);
    Ok(stream
        .get_result()
        .map(|result| result.text.trim().to_string())
        .unwrap_or_default())
}

fn pcm16le_to_f32(pcm: &[u8]) -> Result<Vec<f32>, String> {
    let (samples, remainder) = pcm.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err("Audio buffer is truncated.".to_string());
    }
    Ok(samples
        .iter()
        .map(|&s| i16::from_le_bytes(s) as f32 / 32768.0)
        .collect())
}

#[test]
fn decodes_little_endian_pcm_and_rejects_truncated_samples() {
    let samples = pcm16le_to_f32(&[0, 128, 0, 0, 0, 64]).unwrap();
    assert_eq!(samples, [-1.0, 0.0, 0.5]);
    assert!(pcm16le_to_f32(&[0, 0, 1]).is_err());
}

fn snapshot(app: &AppHandle, state: &LocalSttState) -> Result<Status, String> {
    let mut status = state.download.lock().map_err(lock_error)?.clone();
    status.loaded = state.recognizer.lock().map_err(lock_error)?.is_some();
    status.installed = model_installed(app)?;
    status.total = MODEL_BYTES;
    if status.message.is_empty() && !status.installed && !status.downloading {
        status.message = "Download NVIDIA Parakeet TDT v3 (~487 MB) to dictate offline.".into();
    }
    Ok(status)
}

fn emit_status(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<LocalSttState>();
    let status = snapshot(app, &state)?;
    app.emit(STATUS_EVENT, status).map_err(|error| error.to_string())
}

fn set_phase(app: &AppHandle, phase: &'static str, message: &str) -> Result<(), String> {
    {
        let state = app.state::<LocalSttState>();
        let mut download = state.download.lock().map_err(lock_error)?;
        download.phase = phase;
        download.message = message.to_string();
    }
    emit_status(app)
}

fn model_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(models_root(app)?.join(MODEL_DIR_NAME))
}

fn models_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("models"))
}

fn staging_dir(models_dir: &Path) -> PathBuf {
    models_dir.join(format!("{MODEL_DIR_NAME}.partial"))
}

fn model_installed(app: &AppHandle) -> Result<bool, String> {
    let models_dir = models_root(app)?;
    Ok(model_files_present(&models_dir.join(MODEL_DIR_NAME))
        && !models_dir.join(MODEL_ARCHIVE).is_file()
        && !models_dir.join(MODEL_ARCHIVE).with_added_extension("part").is_file()
        && !staging_dir(&models_dir).is_dir())
}

fn model_files_present(dir: &Path) -> bool {
    dir.join("encoder.int8.onnx").is_file()
        && dir.join("decoder.int8.onnx").is_file()
        && dir.join("joiner.int8.onnx").is_file()
        && dir.join("tokens.txt").is_file()
}

fn path_string(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

fn lock_error<T>(_: std::sync::PoisonError<T>) -> String {
    "Local speech engine lock poisoned".to_string()
}
