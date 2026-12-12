mod apple;
mod clipboard;
mod dictation;
mod dictionary;
mod frontmost;
mod local_llm;
mod local_stt;
mod model_download;
mod provider;
mod realtime;
mod settings;
mod tray;
mod windows;

use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_log::{Target, TargetKind};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Err(error) = windows::dashboard(app, "welcome") {
                log::error!("Could not open settings: {error}");
            }
        }))
        .manage(frontmost::PreviousApp::default())
        .manage(local_stt::LocalSttState::default())
        .manage(local_llm::LocalLlmState::default())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .level_for("tao", log::LevelFilter::Warn)
                .targets([Target::new(TargetKind::Stdout)])
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let handle = app.handle();
            settings::init(handle)?;
            clipboard::init(handle)?;
            dictation::init(handle);
            windows::init(handle)?;
            tray::init(handle)?;
            let settings = settings::snapshot(handle);
            if settings.show_start && !std::env::args().any(|arg| arg == "--autostart") {
                windows::dashboard(handle, "welcome")?;
            }
            if settings.llm_type == "local" {
                settings::warmup(handle, true);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            clipboard::copy_text,
            settings::get_settings,
            settings::get_prompts,
            settings::update_settings,
            settings::save_prompt,
            settings::delete_prompt,
            settings::save_openai_key,
            settings::save_server,
            tray::autostart_enabled,
            tray::toggle_autostart,
            tray::check_updates,
            windows::resize_status,
            frontmost::restore_frontmost_app,
            dictation::dictation_audio,
            apple::apple_text_availability,
            apple::apple_speech_availability,
            apple::apple_list_input_devices,
            apple::apple_list_speech_languages,
            apple::apple_install_speech_language,
            local_stt::local_stt_status,
            local_stt::local_stt_install,
            local_llm::local_llm_status,
            local_llm::local_llm_install
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
