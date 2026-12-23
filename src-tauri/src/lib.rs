pub mod app_audio;
pub mod app_tracks;
pub mod audio;
pub mod audio_graph;
pub mod commands;
pub mod db;
pub mod desktop;
pub mod diag;
pub mod encoder;
pub mod feed;
pub mod ffmpeg_setup;
pub mod google;
pub mod highlights;
pub mod kill_cut;
pub mod models;
pub mod paths;
pub mod process_job;
pub mod settings;
pub mod watcher;

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use watcher::GameWatcher;

/// Uygulama genelinde paylaşılan state.
/// Tauri managed state olarak kullanılır.
pub struct AppState {
    pub watcher: Arc<GameWatcher>,
    pub recordings_dir: String,
    pub audio_settings: Arc<Mutex<audio::AudioSettings>>,
    pub db: Arc<db::Database>,
    pub recording_mode: Arc<Mutex<models::RecordingMode>>,
    pub video_settings: Arc<Mutex<settings::VideoSettings>>,
    pub google: Arc<google::Google>,
}

#[cfg(windows)]
fn kill_other_instances() {
    use std::os::windows::process::CommandExt;
    let my_pid = std::process::id();
    let filter = format!("PID ne {}", my_pid);
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/FI", &filter, "/IM", "riftpulse.exe"])
        .creation_flags(0x08000000)
        .output();
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/FI", &filter, "/IM", "RiftPulse.exe"])
        .creation_flags(0x08000000)
        .output();
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/FI", &filter, "/IM", "playish.co.exe"])
        .creation_flags(0x08000000)
        .output();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        kill_other_instances();
    }

    // Kayıt klasörü: daha önce kullanılan masaüstü klasörü varsa o, yoksa
    // Videolar\\playish.co.
    let recordings_dir = {
        let profile = std::env::var("USERPROFILE").ok().map(PathBuf::from);
        let existing = profile.as_ref().and_then(|p| {
            [
                p.join("OneDrive").join("Masaüstü").join("recordings"),
                p.join("Desktop").join("recordings"),
            ]
            .into_iter()
            .find(|dir| dir.exists())
        });

        existing
            .or_else(|| profile.map(|p| p.join("Videos").join("playish.co")))
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("recordings")))
            })
            .unwrap_or_else(|| PathBuf::from("recordings"))
            .to_string_lossy()
            .to_string()
    };

    // Ensure directory exists
    let _ = std::fs::create_dir_all(&recordings_dir);

    // Kayıt klasöründe yalnızca videolar kalsın: veritabanı, metadata,
    // günlükler ve küçük resimler uygulama veri klasörüne taşınır.
    paths::migrate_from_recordings_dir(&recordings_dir);

    // Güncelleme sonrası hangi sürümün açıldığı günlükten görülebilsin.
    commands::append_update_log(
        &format!("Uygulama başlatıldı: sürüm {}", env!("CARGO_PKG_VERSION")),
    );

    // Initialize SQLite persistence
    let db_path = paths::database_path();
    let db = Arc::new(db::Database::open(&db_path).expect("Failed to initialize SQLite database"));
    db.sync_json_directory(&paths::matches_dir().to_string_lossy());

    let saved = settings::AppSettings::load();
    let recording_mode = Arc::new(Mutex::new(saved.recording_mode));
    let audio_settings = Arc::new(Mutex::new(saved.audio));
    let video_settings = Arc::new(Mutex::new(saved.video));
    let watcher = Arc::new(GameWatcher::new(
        recordings_dir.clone(),
        audio_settings.clone(),
        db.clone(),
        recording_mode.clone(),
        video_settings.clone(),
    ));
    let watcher_clone = watcher.clone();
    let asset_scope_dir = recordings_dir.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // F8: oyun içindeyken ve uygulama tepsideyken de kaydı başlatır/durdurur.
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        desktop::toggle_recording(app);
                    }
                })
                .build(),
        )
        .manage(AppState {
            watcher,
            recordings_dir,
            audio_settings,
            db,
            recording_mode,
            video_settings,
            google: google::Google::new(),
        })
        .invoke_handler(tauri::generate_handler![
            commands::trim_video_range,
            commands::get_recorded_matches,
            commands::get_watcher_status,
            commands::get_recordings_dir,
            commands::get_match_record,
            commands::open_in_explorer,
            commands::delete_match,
            commands::get_system_info,
            commands::get_audio_devices,
            commands::get_audio_settings,
            commands::set_audio_settings,
            commands::get_recording_mode,
            commands::set_recording_mode,
            commands::get_available_encoders,
            commands::generate_match_highlights,
            commands::start_recording,
            commands::stop_recording,
            commands::get_video_settings,
            commands::set_video_settings,
            commands::get_video_thumbnail,
            commands::get_storage_info,
            commands::create_clip,
            commands::get_clips,
            commands::rename_clip,
            commands::delete_clip,
            commands::log_update_event,
            commands::test_microphone,
            commands::prepare_audio_stems,
            commands::ffmpeg_status,
            commands::ffmpeg_retry,
            commands::google_status,
            commands::google_login,
            commands::google_logout,
            commands::google_cancel_login,
            commands::drive_upload,
            commands::drive_uploads,
            commands::drive_list,
            commands::drive_stream_url,
            commands::drive_delete,
            commands::drive_rename,
            commands::get_drive_thumbnail,
            commands::feed_publish,
            commands::feed_remove,
            commands::feed_list,
            commands::feed_stream_url,
        ])
        .setup(move |app| {
            // Oynatıcının kayıt dosyalarını asset protokolüyle okuyabilmesi için.
            use tauri::Manager;
            if let Err(e) = app
                .asset_protocol_scope()
                .allow_directory(&asset_scope_dir, true)
            {
                eprintln!("[RiftPulse] Asset scope ayarlanamadı: {}", e);
            }
            // Küçük resimler ve mikrofon testi kayıtları uygulama veri klasöründe.
            for dir in [
                paths::thumbnails_dir(),
                paths::mic_test_dir(),
                paths::audio_cache_dir(),
            ] {
                if let Err(e) = app.asset_protocol_scope().allow_directory(&dir, true) {
                    eprintln!("[RiftPulse] Asset scope ayarlanamadı: {}", e);
                }
            }

            // Tepsi menüsü, oyun içi bildirim ve kayıt sırasında tepsiye inme.
            if let Err(e) = desktop::setup(app) {
                eprintln!("[playish] Tepsi/bildirim kurulamadı: {}", e);
            }
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut};
                if let Err(e) = app.global_shortcut().register(Shortcut::new(None, Code::F8)) {
                    eprintln!("[playish] F8 kısayolu kaydedilemedi: {}", e);
                }
            }

            // FFmpeg kurulum dosyasında gelmez: yoksa bir kez hazırlanır.
            tauri::async_runtime::spawn(ffmpeg_setup::ensure(app.handle().clone()));

            // Game Watcher Daemon'ı arka planda başlat (Supervisor Loop)
            let watcher = watcher_clone;
            tauri::async_runtime::spawn(async move {
                loop {
                    watcher.start_polling().await;
                    tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
                }
            });
            Ok(())
        })
        // Ana pencere kapanınca uygulama kapanır (bildirim penceresi açık kalsa da).
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { .. } = event {
                    use tauri::Manager;
                    window.app_handle().exit(0);
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("playish.co başlatılırken hata oluştu");
}
