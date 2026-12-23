use crate::frontmost;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Mutex};
use tauri::{
    utils::config::BackgroundThrottlingPolicy, AppHandle, Emitter, Listener, LogicalPosition,
    LogicalSize, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

const WINDOWS: [(&str, f64, f64); 5] = [
    ("dashboard", 900.0, 700.0),
    ("prompt", 560.0, 500.0),
    ("status", 360.0, 92.0),
    ("dictate", 200.0, 148.0),
    ("answer", 600.0, 440.0),
];

// An entry exists until that webview has registered its listeners. Only the latest
// show request matters, and hiding a window cancels an outstanding request.
type Waiting = Mutex<HashMap<&'static str, Option<(String, Value)>>>;

pub fn init(app: &AppHandle) -> Result<(), String> {
    app.manage(Waiting::new(
        WINDOWS.iter().map(|&(label, _, _)| (label, None)).collect(),
    ));
    let handle = app.clone();
    app.listen("app:window-ready", move |event| {
        let Ok(payload) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        let Some(label) = payload["windowId"].as_str() else {
            return;
        };
        let pending = handle.state::<Waiting>().lock().unwrap().remove(label);
        if let Some(Some((name, data))) = pending {
            if let Err(e) = reveal(&handle, label, &name, data) {
                log::error!("Could not open {label}: {e}");
            }
        }
    });

    for (label, width, height) in WINDOWS {
        let dashboard = label == "dashboard";
        let transparent = matches!(label, "dictate" | "status");
        let url = WebviewUrl::App(format!("{label}.html").into());
        let mut builder = WebviewWindowBuilder::new(app, label, url)
            .title("pasteAI")
            .inner_size(width, height)
            .visible(false)
            .focused(false)
            .focusable(!transparent)
            .accept_first_mouse(!dashboard)
            .decorations(dashboard)
            .resizable(dashboard || label == "answer")
            .always_on_top(!dashboard)
            .skip_taskbar(!dashboard)
            .transparent(transparent)
            .shadow(!transparent);
        if dashboard {
            builder = builder.min_inner_size(580.0, 425.0).center();
        } else if label == "dictate" {
            // The microphone stop event must run even after the overlay is hidden.
            builder = builder.background_throttling(BackgroundThrottlingPolicy::Disabled);
        }
        let window = builder
            .build()
            .map_err(|e| format!("Could not create {label}: {e}"))?;
        // Prompt and dictation handle native close requests in their own cancellation flows.
        if !matches!(label, "prompt" | "dictate") {
            let handle = app.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if let Err(e) = hide(&handle, label) {
                        log::error!("Could not hide {label}: {e}");
                    }
                    if label == "answer" {
                        frontmost::restore_frontmost_app(handle.clone(), handle.state());
                    }
                }
            });
        }
    }
    Ok(())
}

pub fn show(app: &AppHandle, label: &str, event: &str, payload: Value) -> Result<(), String> {
    if let Some(pending) = app.state::<Waiting>().lock().unwrap().get_mut(label) {
        *pending = Some((event.to_owned(), payload));
        return Ok(());
    }
    reveal(app, label, event, payload).map_err(|e| format!("Could not show {label}: {e}"))
}

fn reveal(app: &AppHandle, label: &str, event: &str, payload: Value) -> tauri::Result<()> {
    let window = app
        .get_webview_window(label)
        .ok_or(tauri::Error::WindowNotFound)?;
    if matches!(label, "prompt" | "answer") {
        frontmost::remember_frontmost_app(app.state());
    }
    if window.is_minimized()? {
        window.unminimize()?;
    }
    if label != "dashboard" {
        let resize = (label == "prompt").then(|| {
            if payload["mode"] == "extra" {
                LogicalSize::new(480.0, 222.0)
            } else {
                LogicalSize::new(560.0, 500.0)
            }
        });
        position_overlay(&window, resize)?;
    }
    app.emit_to(label, event, payload)?;
    window.show()?;
    if label == "dictate" {
        window.set_ignore_cursor_events(true)?;
    }
    if !matches!(label, "dictate" | "status") {
        frontmost::activate_this_app(app.clone());
        window.set_focus()?;
    }
    Ok(())
}

pub fn hide(app: &AppHandle, label: &str) -> Result<(), String> {
    if let Some(pending) = app.state::<Waiting>().lock().unwrap().get_mut(label) {
        *pending = None;
        return Ok(());
    }
    match label {
        "status" => {
            return app
                .emit_to(label, "status:hide", ())
                .map_err(|e| e.to_string())
        }
        "dictate" => app
            .emit_to(label, "dictate:hide", ())
            .map_err(|e| e.to_string())?,
        _ => {}
    }
    app.get_webview_window(label)
        .ok_or_else(|| format!("Missing window: {label}"))?
        .hide()
        .map_err(|e| e.to_string())
}

/// The dictation overlay floats above other apps, so clicks pass through it
/// except while it shows buttons.
pub fn accept_dictate_clicks(app: &AppHandle, accept: bool) -> Result<(), String> {
    app.get_webview_window("dictate")
        .ok_or("Missing window: dictate")?
        .set_ignore_cursor_events(!accept)
        .map_err(|e| e.to_string())
}

pub fn status(app: &AppHandle, payload: Value) -> Result<(), String> {
    show(app, "status", "status:show", payload)
}

pub fn dashboard(app: &AppHandle, section: &str) -> Result<(), String> {
    show(
        app,
        "dashboard",
        "dashboard:open",
        json!({ "section": section }),
    )
}

#[tauri::command]
pub async fn resize_status(window: WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    if window.label() != "status" {
        return Err("Only the status window can resize the toast.".into());
    }
    position_overlay(&window, Some(LogicalSize::new(width, height))).map_err(|e| e.to_string())
}

fn position_overlay(window: &WebviewWindow, resize: Option<LogicalSize<f64>>) -> tauri::Result<()> {
    let cursor = window.cursor_position()?;
    // Tao uses physical screen coordinates on Windows and logical ones on macOS and GTK.
    #[cfg(target_os = "linux")]
    let cursor = cursor.to_logical::<f64>(window.scale_factor()?);
    #[cfg(target_os = "macos")]
    let cursor = cursor.to_logical::<f64>(
        window
            .primary_monitor()?
            .ok_or_else(|| std::io::Error::other("No primary monitor"))?
            .scale_factor(),
    );
    let monitor = window
        .monitor_from_point(cursor.x, cursor.y)?
        .ok_or_else(|| std::io::Error::other("No monitor at the cursor"))?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let origin = area.position.to_logical::<f64>(scale);
    let bounds = area.size.to_logical::<f64>(scale);
    let size = match resize {
        Some(size) => {
            window.set_size(size)?;
            size
        }
        None => window
            .outer_size()?
            .to_logical::<f64>(window.scale_factor()?),
    };
    let position = if window.label() == "dictate" {
        LogicalPosition::new(origin.x + bounds.width - size.width, origin.y)
    } else {
        LogicalPosition::new(
            origin.x + ((bounds.width - size.width) / 2.0).max(0.0),
            origin.y + (bounds.height / 6.0 - size.height / 2.0).max(0.0),
        )
    };
    #[cfg(target_os = "windows")]
    let position = position.to_physical::<i32>(scale);
    window.set_position(position)
}
