use crate::{settings, windows};
use serde_json::json;
use tauri::{
    async_runtime::{spawn, spawn_blocking},
    menu::{CheckMenuItem, MenuBuilder, MenuItem, PredefinedMenuItem, Submenu, SubmenuBuilder},
    tray::TrayIconBuilder,
    AppHandle, Manager, Wry,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_updater::UpdaterExt;

struct Controls {
    text: Submenu<Wry>,
    dictation: MenuItem<Wry>,
    providers: MenuItem<Wry>,
}

fn shortcut(value: &str) -> String {
    let mac = cfg!(target_os = "macos");
    value
        .split('+')
        .map(|key| match key {
            "CommandOrControl" | "Command" | "Cmd" if mac => "⌘",
            "Control" | "Ctrl" if mac => "⌃",
            "Alt" | "Option" if mac => "⌥",
            "Shift" if mac => "⇧",
            "CommandOrControl" | "Command" | "Cmd" | "Control" => "Ctrl",
            "Option" => "Alt",
            key => key,
        })
        .collect::<Vec<_>>()
        .join(if mac { "" } else { "+" })
}

impl Controls {
    fn sync(&self, app: &AppHandle) -> tauri::Result<()> {
        let s = settings::snapshot(app);
        self.dictation
            .set_text(format!("Dictation · {}", shortcut(&s.dictate_shortcut)))?;
        let uses = |provider| s.llm_type == provider || s.dictation_provider == provider;
        self.providers
            .set_text(if uses("openai") && !s.has_openai_key {
                "Add OpenAI key…"
            } else if uses("pasteai") && (s.server_url.is_empty() || !s.has_server_key) {
                "Connect your server…"
            } else {
                "Keys && models…"
            })?;

        while self.text.remove_at(0)?.is_some() {}
        self.text.append(&CheckMenuItem::with_id(
            app,
            "tray:ask",
            "Ask every time",
            s.default_prompt_id.is_some(),
            s.ask_every_time,
            None::<&str>,
        )?)?;
        self.text.append(&PredefinedMenuItem::separator(app)?)?;
        for prompt in s.prompts() {
            self.text.append(&CheckMenuItem::with_id(
                app,
                format!("tray:prompt:{}", prompt.id),
                prompt.title.replace('&', "&&"),
                true,
                Some(prompt.id) == s.default_prompt_id,
                None::<&str>,
            )?)?;
        }
        self.text.append_items(&[
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "tray:text", "Text settings…", true, None::<&str>)?,
            &MenuItem::with_id(app, "tray:prompts", "Manage prompts…", true, None::<&str>)?,
        ])
    }
}

fn report(app: &AppHandle, message: String) {
    if let Err(error) = windows::status(app, json!({"message": message, "type": "error"})) {
        log::error!("Could not show tray error: {error}");
    }
}

pub fn refresh(app: &AppHandle) -> Result<(), String> {
    // Linux keeps the original tray menu. Apply the whole change in one UI task.
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(error) = handle.state::<Controls>().sync(&handle) {
            report(&handle, error.to_string());
        }
    })
    .map_err(|e| e.to_string())
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    let icon = app.default_window_icon().ok_or("Missing tray icon")?;
    let menu = build_menu(app).map_err(|e| e.to_string())?;
    TrayIconBuilder::with_id("pasteai")
        .icon(icon.clone())
        .tooltip("pasteAI")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| {
            let Some(action) = event.id().as_ref().strip_prefix("tray:") else {
                return;
            };
            let app = app.clone();
            let action = action.to_owned();
            spawn(async move {
                if let Err(error) = dispatch(&app, &action).await {
                    report(&app, error);
                }
            });
        })
        .build(app)
        .map_err(|e| e.to_string())?;
    if !cfg!(debug_assertions) {
        let app = app.clone();
        spawn(async move {
            if let Err(error) = update(&app, false).await {
                report(&app, error);
            }
        });
    }
    Ok(())
}

fn build_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<Wry>> {
    let copy = shortcut("CommandOrControl+C");
    let controls = Controls {
        text: Submenu::new(app, format!("Improve text · 3× {copy}"), true)?,
        dictation: MenuItem::with_id(app, "tray:dictation", "Dictation", true, None::<&str>)?,
        providers: MenuItem::with_id(app, "tray:providers", "Keys && models…", true, None::<&str>)?,
    };
    controls.sync(app)?;
    let help = SubmenuBuilder::new(app, "Help")
        .text("tray:welcome", "Getting started")
        .text("tray:shell", "Shell integration")
        .separator()
        .text("tray:about", "About pasteAI")
        .text("tray:updates", "Check for updates…")
        .build()?;
    let menu = MenuBuilder::new(app)
        .item(&controls.text)
        .item(&controls.dictation)
        .separator()
        .item(&controls.providers)
        .text("tray:general", "Settings…")
        .item(&help)
        .separator()
        .text("tray:quit", "Quit pasteAI")
        .build()?;
    app.manage(controls);
    Ok(menu)
}

async fn dispatch(app: &AppHandle, action: &str) -> Result<(), String> {
    if let Some(id) = action.strip_prefix("prompt:") {
        let id = id.parse::<u64>().map_err(|e| e.to_string())?;
        // A second click unchecks the native item without changing the saved default.
        if settings::snapshot(app).default_prompt_id == Some(id) {
            return refresh(app);
        }
        return settings::patch(app, json!({"defaultPromptId": id}));
    }
    match action {
        "quit" => {
            app.exit(0);
            Ok(())
        }
        "updates" => update(app, true).await,
        "ask" => {
            let ask = !settings::snapshot(app).ask_every_time;
            settings::patch(app, json!({"askEveryTime": ask}))
        }
        page => windows::dashboard(app, page),
    }
}

#[tauri::command]
pub async fn autostart_enabled(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn toggle_autostart(app: AppHandle) -> Result<bool, String> {
    let launch = app.autolaunch();
    let enabled = launch.is_enabled().map_err(|e| e.to_string())?;
    if enabled {
        launch.disable()
    } else {
        launch.enable()
    }
    .map_err(|e| e.to_string())?;
    Ok(!enabled)
}

#[tauri::command]
pub async fn check_updates(app: AppHandle) -> Result<(), String> {
    update(&app, true).await
}

async fn update(app: &AppHandle, manual: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Err("Update checks are available in release builds.".into());
    }
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater
        .check()
        .await
        .map_err(|e| format!("Could not check for updates. {e}"))?
    else {
        if manual {
            app.dialog()
                .message("pasteAI is up to date.")
                .title("pasteAI")
                .show(|_| {});
        }
        return Ok(());
    };
    let dialog = app
        .dialog()
        .message(format!("Install pasteAI {} and restart?", update.version))
        .title("pasteAI")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Install".into(),
            "Later".into(),
        ));
    if spawn_blocking(move || dialog.blocking_show())
        .await
        .map_err(|e| e.to_string())?
    {
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|e| format!("Could not install the update. {e}"))?;
        app.restart();
    }
    Ok(())
}
