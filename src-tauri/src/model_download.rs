use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;

#[derive(Clone, Default, Serialize)]
pub struct Status {
    pub installed: bool,
    pub downloading: bool,
    pub phase: &'static str,
    pub loaded: bool,
    pub bytes: u64,
    pub total: u64,
    pub message: String,
}

pub async fn run(
    app: &AppHandle,
    state: &Mutex<Status>,
    emit: fn(&AppHandle) -> Result<(), String>,
    install: fn(AppHandle) -> Result<(), String>,
) -> Result<(), String> {
    let lock = || {
        state
            .lock()
            .map_err(|_| "Model download lock poisoned".to_string())
    };
    {
        let mut status = lock()?;
        if status.downloading {
            return Ok(());
        }
        *status = Status {
            downloading: true,
            phase: "download",
            ..Status::default()
        };
    }

    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        emit(&worker)?;
        install(worker)
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result);
    {
        let mut status = lock()?;
        status.downloading = false;
        status.phase = "";
        status.message = result.as_ref().err().cloned().unwrap_or_default();
    }
    emit(app)?;
    result
}

// Called from the model installers' blocking workers. Never publish or extract
// a partial file, including an archive left over from an interrupted install.
pub fn download(
    url: &str,
    dest: &Path,
    bytes: u64,
    sha256: &str,
    progress: impl FnMut(u64) -> Result<(), String>,
) -> Result<(), String> {
    let part = dest.with_added_extension("part");
    if part.exists() {
        fs::remove_file(&part).map_err(|e| e.to_string())?;
    }
    if dest.is_file() {
        let file = File::open(dest).map_err(|e| e.to_string())?;
        let verified = copy_verified(file, io::sink(), bytes, sha256, |_| Ok(()));
        if verified
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
        {
            fs::remove_file(dest).map_err(|e| e.to_string())?;
        }
        return verified.map_err(|e| e.to_string());
    }

    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .user_agent("pasteAI")
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(3600))
        .build()
        .and_then(|client| client.get(url).send())
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| format!("Could not download model: {}", e.without_url()))?;
    let mut file = File::create_new(&part).map_err(|e| e.to_string())?;
    let result =
        copy_verified(response, &mut file, bytes, sha256, progress).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&part, dest));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result.map_err(|e| e.to_string())
}

fn copy_verified(
    mut source: impl Read,
    mut output: impl Write,
    expected: u64,
    sha256: &str,
    mut progress: impl FnMut(u64) -> Result<(), String>,
) -> io::Result<()> {
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    let mut last = 0;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Model download exceeds the expected size.",
            ));
        }
        output.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        if bytes - last >= 8 * 1024 * 1024 || bytes == expected {
            progress(bytes).map_err(io::Error::other)?;
            last = bytes;
        }
    }
    let mut digest = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut digest, "{byte:02x}").unwrap();
    }
    if bytes != expected || digest != sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Model file failed its size or SHA-256 check. Download it again.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_file_before_installation() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut output = Vec::new();
        let mut bytes = 0;
        copy_verified(&b"abc"[..], &mut output, 3, hash, |n| {
            bytes = n;
            Ok(())
        })
        .unwrap();
        assert_eq!(output, b"abc");
        assert_eq!(bytes, 3);
        for bad in ["ab", "abd", "abcd"] {
            assert!(copy_verified(bad.as_bytes(), io::sink(), 3, hash, |_| Ok(())).is_err());
        }
    }
}
