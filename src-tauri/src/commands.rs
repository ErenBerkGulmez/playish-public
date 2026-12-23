use crate::models::*;
use std::path::{Path, PathBuf};

/// Tauri IPC komutları
///
/// Frontend'den çağrılabilen tüm Tauri komutlarını tanımlar.
/// Video kırpma, maç listeleme ve watcher durumu sorgulama işlevlerini sağlar.

// ─── Video Kırpma (Fast Stream Copy) ────────────────────────────────────────

/// Seçilen zaman aralığını FFmpeg stream-copy ile anında dışa aktarır.
/// Re-encode gerektirmez, 1 saniyenin altında tamamlanır.
#[tauri::command]
pub async fn trim_video_range(
    source_path: String,
    start_time: f64,
    end_time: f64,
    output_path: String,
) -> Result<String, String> {
    let duration = end_time - start_time;
    if duration <= 0.0 {
        return Err("Geçersiz zaman aralığı: Bitiş süresi başlangıçtan büyük olmalıdır.".into());
    }

    let ffmpeg_bin = resolve_ffmpeg_path().unwrap_or_else(|| "ffmpeg".to_string());

    let mut cmd = std::process::Command::new(&ffmpeg_bin);
    crate::encoder::hide_console(&mut cmd);
    let status = cmd
        .args([
            "-ss",
            &format!("{:.3}", start_time),
            "-i",
            &source_path,
            "-t",
            &format!("{:.3}", duration),
            "-c",
            "copy",
            "-avoid_negative_ts",
            "make_zero",
            "-y",
            &output_path,
        ])
        .status()
        .map_err(|e| format!("FFmpeg yürütülemedi: {}", e))?;

    if status.success() {
        Ok(output_path)
    } else {
        Err("FFmpeg kesme işlemi hata ile sonuçlandı.".into())
    }
}

// ─── Kayıtlı Maçları Listeleme ─────────────────────────────────────────────

/// JSON metadata'sı olmayan (kayıt sırasında uygulama kapanmış) MP4 dosyalarını
/// bulur. O an yazılmakta olan kayıt atlanır.
fn find_orphan_recordings(dir_path: &Path, active_video: Option<&Path>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir_path) else {
        return Vec::new();
    };
    let active_name = active_video.and_then(|p| p.file_name());

    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|mp4_path| {
            let is_mp4 = mp4_path
                .extension()
                .and_then(|s| s.to_str())
                .map(|e| e.eq_ignore_ascii_case("mp4"))
                .unwrap_or(false);
            is_mp4
                && !crate::paths::match_json_path(&mp4_path.to_string_lossy()).exists()
                && !(active_name.is_some() && mp4_path.file_name() == active_name)
        })
        .collect()
}

/// Yarım kalmış bir kaydı kütüphaneye ekler: standart MP4'e çevirir ve
/// metadata dosyasını yazar.
async fn index_orphan_recording(mp4_path: &Path) {
    let video_path = mp4_path.to_string_lossy().to_string();
    let remuxed = match resolve_ffmpeg_path() {
        Some(ffmpeg_bin) => {
            crate::watcher::GameWatcher::remux_to_standard_mp4(
                &ffmpeg_bin,
                &video_path,
                &crate::paths::logs_dir().to_string_lossy(),
                &[],
            )
            .await
        }
        None => None,
    };
    let duration = remuxed
        .map(|r| r.0)
        .or_else(|| probe_video_duration(mp4_path))
        .unwrap_or(0.0);

    let filename = mp4_path.file_stem().and_then(|s| s.to_str()).unwrap_or("match");
    let recorded_at = std::fs::metadata(mp4_path)
        .ok()
        .and_then(|m| m.created().or_else(|_| m.modified()).ok())
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());

    let record = MatchRecord {
        match_id: format!("LOCAL-{}", filename),
        recorded_at,
        duration_seconds: duration.max(1.0),
        video_path,
        active_player: ActivePlayer {
            summoner_name: "Player".to_string(),
            champion_name: "League of Legends".to_string(),
        },
        events: Vec::new(),
        highlights: Vec::new(),
        creep_score: None,
        position: None,
        game_mode: None,
        segments: None,
        size_bytes: 0,
    };

    if let Ok(json_str) = serde_json::to_string_pretty(&record) {
        let _ = std::fs::write(crate::paths::match_json_path(&record.video_path), json_str);
    }
}

/// Videonun süresini FFmpeg ile okur.
fn probe_video_duration(video: &Path) -> Option<f64> {
    let ffmpeg_bin = resolve_ffmpeg_path()?;
    let mut cmd = std::process::Command::new(ffmpeg_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.arg("-hide_banner").arg("-i").arg(video).output().ok()?;
    crate::watcher::parse_ffmpeg_duration(&String::from_utf8_lossy(&output.stderr))
}

/// Kayıt dizinini tarar, SQLite ile eşitler ve kayıtlı maçları döndürür.
#[tauri::command]
pub async fn get_recorded_matches(
    recordings_dir: String,
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<MatchRecord>, String> {
    let dir_path = PathBuf::from(&recordings_dir);
    if !dir_path.exists() {
        return Ok(Vec::new());
    }

    let active_video = state.watcher.current_video_path().await.map(PathBuf::from);
    for orphan in find_orphan_recordings(&dir_path, active_video.as_deref()) {
        index_orphan_recording(&orphan).await;
    }

    state.db.sync_json_directory(&crate::paths::matches_dir().to_string_lossy());

    let mut matches = state.db.get_all_matches().map_err(|e| e.to_string())?;

    // Dosyası silinmiş kayıtları gösterme (yalnızca klipleri kalanlar hariç).
    matches.retain(|m| {
        Path::new(&m.video_path).exists()
            || m.highlights.iter().any(|h| Path::new(&h.video_path).exists())
    });

    let file_len = |path: &str| std::fs::metadata(path).map(|md| md.len()).unwrap_or(0);
    for m in &mut matches {
        m.size_bytes = file_len(&m.video_path)
            + m.highlights.iter().map(|h| file_len(&h.video_path)).sum::<u64>();
    }

    Ok(matches)
}

// ─── Watcher Durumu Sorgulama ───────────────────────────────────────────────

/// Game Watcher'ın mevcut durumunu döndürür.
#[tauri::command]
pub async fn get_watcher_status(
    state: tauri::State<'_, crate::AppState>,
) -> Result<WatcherState, String> {
    let watcher_state = state.watcher.state.lock().await;
    Ok(watcher_state.clone())
}

// ─── Kayıt Dizinini Al ─────────────────────────────────────────────────────

/// Kayıtların saklandığı dizin yolunu döndürür.
#[tauri::command]
pub async fn get_recordings_dir(
    state: tauri::State<'_, crate::AppState>,
) -> Result<String, String> {
    Ok(state.recordings_dir.clone())
}

// ─── Tek Bir Maç Kaydını Oku ───────────────────────────────────────────────

/// Belirtilen JSON dosyasından tek bir maç kaydını okur.
#[tauri::command]
pub async fn get_match_record(json_path: String) -> Result<MatchRecord, String> {
    let content =
        std::fs::read_to_string(&json_path).map_err(|e| format!("Dosya okunamadı: {}", e))?;
    let record: MatchRecord =
        serde_json::from_str(&content).map_err(|e| format!("JSON parse hatası: {}", e))?;
    Ok(record)
}

// ─── Dosya / Klasörü Explorer'da Aç ────────────────────────────────────────

/// Belirtilen dosya veya klasörü Windows Dosya Gezgini'nde açar ve seçer.
#[tauri::command]
pub async fn open_in_explorer(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let p = std::path::Path::new(&path);
        if p.is_file() {
            std::process::Command::new("explorer")
                .args(["/select,", &path])
                .spawn()
                .map_err(|e| format!("Explorer açılamadı: {}", e))?;
        } else {
            std::process::Command::new("explorer")
                .arg(&path)
                .spawn()
                .map_err(|e| format!("Explorer açılamadı: {}", e))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Ok(())
    }
}

// ─── Maç Kaydını Sil ───────────────────────────────────────────────────────

/// Belirtilen match_id'ye sahip JSON ve MP4 dosyalarını ve veritabanı kaydını siler.
#[tauri::command]
pub async fn delete_match(
    match_id: String,
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    // Maça ait klip ve küçük resim dosyalarını da temizle.
    if let Ok(all) = state.db.get_all_matches() {
        if let Some(record) = all.iter().find(|m| m.match_id == match_id) {
            for hl in &record.highlights {
                let _ = std::fs::remove_file(&hl.video_path);
                let _ = std::fs::remove_file(thumbnail_path(&hl.video_path));
            }
            let _ = std::fs::remove_file(thumbnail_path(&record.video_path));
        }
    }

    let _ = state.db.delete_match(&match_id);
    let _ = std::fs::remove_dir_all(crate::paths::audio_cache_dir());

    let matches_dir = crate::paths::matches_dir();
    let pattern = format!("{}/*.json", matches_dir.to_string_lossy().replace('\\', "/"));
    let paths: Vec<PathBuf> = glob::glob(&pattern)
        .map_err(|e| format!("Glob hatası: {}", e))?
        .filter_map(|entry| entry.ok())
        .collect();

    for json_path in paths {
        if let Ok(content) = std::fs::read_to_string(&json_path) {
            if let Ok(record) = serde_json::from_str::<MatchRecord>(&content) {
                if record.match_id == match_id {
                    let _ = std::fs::remove_file(&json_path);
                    let _ = std::fs::remove_file(&record.video_path);
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

// ─── Sistem ve FFmpeg Durumu ────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
pub struct SystemInfo {
    pub ffmpeg_available: bool,
    pub ffmpeg_path: Option<String>,
    pub hardware_encoder: String,
    pub encoder_description: String,
}

/// Searches for the FFmpeg executable across multiple reliable system and application locations.
pub fn resolve_ffmpeg_path() -> Option<String> {
    // 0. Uygulamanın yönettiği, doğrulanmış sürüm (bkz. ffmpeg_setup)
    if let Some(path) = crate::ffmpeg_setup::installed() {
        return Some(path.to_string_lossy().to_string());
    }

    // 1. Check next to running executable or its bin/ directory
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            let next_to_exe = parent.join("ffmpeg.exe");
            if next_to_exe.exists() {
                return Some(next_to_exe.to_string_lossy().to_string());
            }
            let in_bin = parent.join("bin").join("ffmpeg.exe");
            if in_bin.exists() {
                return Some(in_bin.to_string_lossy().to_string());
            }
        }
    }

    // 2. Check %LOCALAPPDATA%\RiftPulse\ffmpeg.exe (Standard installed location)
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let app_ffmpeg = std::path::PathBuf::from(&local_app_data)
            .join("RiftPulse")
            .join("ffmpeg.exe");
        if app_ffmpeg.exists() {
            return Some(app_ffmpeg.to_string_lossy().to_string());
        }
        let app_bin_ffmpeg = std::path::PathBuf::from(&local_app_data)
            .join("RiftPulse")
            .join("bin")
            .join("ffmpeg.exe");
        if app_bin_ffmpeg.exists() {
            return Some(app_bin_ffmpeg.to_string_lossy().to_string());
        }
    }

    // 3. Check C:\ProgramData\RiftPulse\ffmpeg.exe
    let prog_data = std::path::Path::new("C:\\ProgramData\\RiftPulse\\ffmpeg.exe");
    if prog_data.exists() {
        return Some(prog_data.to_string_lossy().to_string());
    }

    // 5. Check local bin/ relative to CWD
    let local_bin = std::path::PathBuf::from("bin").join("ffmpeg.exe");
    if local_bin.exists() {
        return Some(local_bin.to_string_lossy().to_string());
    }

    // 6. WinGet Links & Packages
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let winget_path = format!("{}\\Microsoft\\WinGet\\Links\\ffmpeg.exe", local_app_data);
        if std::path::Path::new(&winget_path).exists() {
            return Some(winget_path);
        }

        let pkg_pattern = format!(
            "{}\\Microsoft\\WinGet\\Packages\\*ffmpeg*\\*\\bin\\ffmpeg.exe",
            local_app_data
        );
        if let Ok(entries) = glob::glob(&pkg_pattern) {
            for entry in entries.flatten() {
                if entry.exists() {
                    return Some(entry.to_string_lossy().to_string());
                }
            }
        }
    }

    // 7. Check system PATH
    let mut version_cmd = std::process::Command::new("ffmpeg");
    crate::encoder::hide_console(&mut version_cmd);
    if let Ok(status) = version_cmd
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        if status.success() {
            return Some("ffmpeg".to_string());
        }
    }

    // 8. Common fallback paths
    let common_paths = [
        "C:\\ffmpeg\\bin\\ffmpeg.exe",
        "C:\\ProgramData\\chocolatey\\bin\\ffmpeg.exe",
    ];
    for cp in common_paths {
        if std::path::Path::new(cp).exists() {
            return Some(cp.to_string());
        }
    }

    None
}

/// Sistemdeki FFmpeg ve GPU donanım hızlandırma durumunu algılar.
#[tauri::command]
pub async fn get_system_info() -> Result<SystemInfo, String> {
    let ffmpeg_path = resolve_ffmpeg_path();

    if let Some(ref path) = ffmpeg_path {
        // Encoders çıktısını kontrol et
        let mut cmd = std::process::Command::new(path);
        crate::encoder::hide_console(&mut cmd);
        let output = cmd
            .arg("-encoders")
            .output()
            .map_err(|e| format!("FFmpeg çalıştırılamadı: {}", e))?;

        let stdout = String::from_utf8_lossy(&output.stdout);

        let (encoder, desc) = if stdout.contains("h264_nvenc") {
            (
                "h264_nvenc".to_string(),
                "NVIDIA NVENC (Donanım Hızlandırmalı - Zero FPS Overhead)".to_string(),
            )
        } else if stdout.contains("h264_amf") {
            (
                "h264_amf".to_string(),
                "AMD AMF (Donanım Hızlandırmalı - Zero FPS Overhead)".to_string(),
            )
        } else if stdout.contains("h264_qsv") {
            (
                "h264_qsv".to_string(),
                "Intel QuickSync (Donanım Hızlandırmalı)".to_string(),
            )
        } else {
            (
                "libx264".to_string(),
                "CPU x264 Ultrafast (Yazılımsal Fallback)".to_string(),
            )
        };

        Ok(SystemInfo {
            ffmpeg_available: true,
            ffmpeg_path: Some(path.clone()),
            hardware_encoder: encoder,
            encoder_description: desc,
        })
    } else {
        Ok(SystemInfo {
            ffmpeg_available: false,
            ffmpeg_path: None,
            hardware_encoder: "none".to_string(),
            encoder_description: "FFmpeg bulunamadı".to_string(),
        })
    }
}

// ─── Ses Aygıtları & Ayarları ──────────────────────────────────────────────

/// Sistemdeki ses aygıtlarını listeler (varsayılan kulaklık/hoparlör ve mikrofonlar).
#[tauri::command]
pub async fn get_audio_devices() -> Result<crate::audio::AudioDevicesInfo, String> {
    Ok(crate::audio::get_available_audio_devices())
}

/// Mevcut ses kayıt ayarlarını döndürür.
#[tauri::command]
pub async fn get_audio_settings(
    state: tauri::State<'_, crate::AppState>,
) -> Result<crate::audio::AudioSettings, String> {
    let settings = state.audio_settings.lock().await;
    Ok(settings.clone())
}

/// Ses kayıt ayarlarını günceller.
#[tauri::command]
pub async fn set_audio_settings(
    state: tauri::State<'_, crate::AppState>,
    settings: crate::audio::AudioSettings,
) -> Result<(), String> {
    *state.audio_settings.lock().await = settings;
    persist_settings(&state).await;
    Ok(())
}

// ─── Kayıt Modu (Phase 2 & 6 Recording Mode) ────────────────────────────────

/// Mevcut kayıt modunu döndürür (FullGame, FullGameAndHighlights, HighlightsOnly).
#[tauri::command]
pub async fn get_recording_mode(
    state: tauri::State<'_, crate::AppState>,
) -> Result<RecordingMode, String> {
    let mode = state.recording_mode.lock().await;
    Ok(*mode)
}

/// Kayıt modunu günceller.
#[tauri::command]
pub async fn set_recording_mode(
    state: tauri::State<'_, crate::AppState>,
    mode: RecordingMode,
) -> Result<(), String> {
    *state.recording_mode.lock().await = mode;
    println!("[RiftPulse] Kayıt Modu Değiştirildi: {:?}", mode);
    persist_settings(&state).await;
    Ok(())
}

// ─── Donanım Kodlayıcıları Listele (Phase 4) ───────────────────────────────

/// Sistemdeki tüm desteklenen video kodlayıcılarını listeler (NVENC, AMF, QSV, x264).
#[tauri::command]
pub async fn get_available_encoders() -> Result<Vec<crate::encoder::EncoderInfo>, String> {
    let ffmpeg_bin = resolve_ffmpeg_path().unwrap_or_else(|| "ffmpeg".to_string());
    Ok(crate::encoder::EncoderManager::detect_available_encoders(&ffmpeg_bin))
}

// ─── İsteğe Bağlı Highlight Klibi Üretme (Phase 6) ─────────────────────────

/// Belirtilen maç için öne çıkan an aralıklarını yeniden hesaplar ve kaydeder.
#[tauri::command]
pub async fn generate_match_highlights(
    state: tauri::State<'_, crate::AppState>,
    match_id: String,
) -> Result<Vec<HighlightClip>, String> {
    let matches = state.db.get_all_matches().map_err(|e| e.to_string())?;
    let mut match_rec = matches
        .into_iter()
        .find(|m| m.match_id == match_id)
        .ok_or_else(|| "Maç bulunamadı".to_string())?;

    // Yalnızca zaman aralıkları hesaplanır; ayrı klip dosyası üretilmez.
    let highlights = crate::highlights::HighlightEngine::calculate_merged_highlights(
        &match_rec.match_id,
        &match_rec.events,
        match_rec.duration_seconds,
    );

    match_rec.highlights = highlights.clone();
    let _ = state.db.save_match(&match_rec);

    Ok(highlights)
}

// ─── Manuel Kayıt Kontrolü (Test & Acil Durdurma) ───────────────────────────

/// Kullanıcı arayüzünden test amaçlı manuel kayıt başlatır.
#[tauri::command]
pub async fn start_recording(
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    state.watcher.start_recording_now().await
}

/// Devam eden kaydı manuel olarak durdurur ve temiz bir şekilde kaydeder.
#[tauri::command]
pub async fn stop_recording(
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    state.watcher.stop_recording_now().await
}

// ─── Video Kalite Ayarları ─────────────────────────────────────────────────

/// Ses, video ve kayıt modu ayarlarını diske yazar.
async fn persist_settings(state: &crate::AppState) {
    let settings = crate::settings::AppSettings {
        audio: state.audio_settings.lock().await.clone(),
        video: state.video_settings.lock().await.clone(),
        recording_mode: *state.recording_mode.lock().await,
    };
    if let Err(e) = settings.save() {
        eprintln!("[RiftPulse] Ayarlar kaydedilemedi: {}", e);
    }
}

/// Mevcut video kayıt kalitesi ayarlarını döndürür.
#[tauri::command]
pub async fn get_video_settings(
    state: tauri::State<'_, crate::AppState>,
) -> Result<crate::settings::VideoSettings, String> {
    Ok(state.video_settings.lock().await.clone())
}

/// Video kayıt kalitesi ayarlarını günceller. Bir sonraki kayıtta geçerli olur.
#[tauri::command]
pub async fn set_video_settings(
    state: tauri::State<'_, crate::AppState>,
    settings: crate::settings::VideoSettings,
) -> Result<crate::settings::VideoSettings, String> {
    let sanitized = settings.sanitized();
    *state.video_settings.lock().await = sanitized.clone();
    persist_settings(&state).await;
    Ok(sanitized)
}

// ─── Küçük Resimler ────────────────────────────────────────────────────────

fn thumbnail_path(video_path: &str) -> PathBuf {
    let stem = Path::new(video_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    crate::paths::thumbnails_dir().join(format!("{}.jpg", stem))
}

/// Videodan bir kare alıp küçük resim üretir (varsa mevcut dosyayı döndürür).
#[tauri::command]
pub async fn get_video_thumbnail(
    video_path: String,
    seek_seconds: f64,
) -> Result<String, String> {
    let out = thumbnail_path(&video_path);
    let out_str = out.to_string_lossy().to_string();
    if out.exists() {
        return Ok(out_str);
    }
    if !Path::new(&video_path).exists() {
        return Err("Video dosyası bulunamadı.".into());
    }
    render_thumbnail(&video_path, &out, seek_seconds).await
}

/// Drive'daki bir videonun küçük resmi: kare, yerel aktarıcıdan (Range ile
/// yalnızca gereken kısım indirilerek) FFmpeg ile alınır; sonuç önbelleğe yazılır.
#[tauri::command]
pub async fn get_drive_thumbnail(
    state: tauri::State<'_, crate::AppState>,
    file_id: String,
    seek_seconds: f64,
    public: Option<bool>,
) -> Result<String, String> {
    if !crate::feed::is_file_id(&file_id) {
        return Err("Geçersiz dosya kimliği.".into());
    }
    let out = crate::paths::thumbnails_dir().join(format!("drive_{}.jpg", file_id));
    if out.exists() {
        return Ok(out.to_string_lossy().to_string());
    }
    // Akış'taki başkalarının videoları kendi jetonumuzla okunamaz.
    let url = if public.unwrap_or(false) {
        state.google.public_stream_url(&file_id).await?
    } else {
        state.google.stream_url(&file_id).await?
    };
    render_thumbnail(&url, &out, seek_seconds).await
}

/// `input`'tan (dosya ya da adres) bir kare alıp `out`'a JPEG yazar.
async fn render_thumbnail(input: &str, out: &Path, seek_seconds: f64) -> Result<String, String> {
    let out_str = out.to_string_lossy().to_string();
    if let Some(parent) = out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let ffmpeg_bin = resolve_ffmpeg_path().ok_or_else(|| "FFmpeg bulunamadı.".to_string())?;

    // İstenen an videonun sonundan ötedeyse ilk kareye düş.
    for seek in [seek_seconds.max(0.0), 0.0] {
        let mut cmd = tokio::process::Command::new(&ffmpeg_bin);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let _ = cmd
            .args([
                "-hide_banner",
                "-ss",
                &format!("{:.2}", seek),
                "-i",
                input,
                "-frames:v",
                "1",
                "-vf",
                "scale=640:-2",
                "-q:v",
                "4",
                "-y",
                &out_str,
            ])
            .output()
            .await;

        if std::fs::metadata(out).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(out_str);
        }
    }

    let _ = std::fs::remove_file(out);
    Err("Küçük resim üretilemedi.".into())
}

// ─── Depolama Bilgisi ──────────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
pub struct StorageInfo {
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

fn directory_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => directory_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(windows)]
fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;

    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free_available = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;

    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_available, &mut total, &mut total_free)
    };
    if ok != 0 {
        Some((total, free_available))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn disk_space(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// Kayıtların kapladığı alanı ve kayıt diskinin kapasitesini döndürür.
#[tauri::command]
pub async fn get_storage_info(
    state: tauri::State<'_, crate::AppState>,
) -> Result<StorageInfo, String> {
    let dir = PathBuf::from(&state.recordings_dir);
    let (total_bytes, free_bytes) = disk_space(&dir).unwrap_or((0, 0));
    Ok(StorageInfo {
        used_bytes: directory_size(&dir),
        total_bytes,
        free_bytes,
    })
}

// ─── Klipler (kullanıcının elle kestiği bağımsız videolar) ──────────────────

/// Saniyeyi dosya adında kullanılacak `HH-MM-SS` biçimine çevirir.
fn clip_stamp(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    format!("{:02}-{:02}-{:02}", total / 3600, (total % 3600) / 60, total % 60)
}

#[derive(Debug, Clone, serde::Serialize)]
struct ClipProgress {
    /// 0.0 – 1.0
    progress: f64,
}

/// Seçilen aralığı kare hassasiyetinde yeniden kodlayarak yeni bir dosyaya yazar.
/// Kaynak dosya yalnızca okunur.
async fn encode_clip(
    app: &tauri::AppHandle,
    ffmpeg_bin: &str,
    source_path: &str,
    start_time: f64,
    duration: f64,
    encoder_type: crate::encoder::EncoderType,
    video: &crate::settings::VideoSettings,
    out_path: &str,
    audio_args: &[String],
) -> bool {
    use tauri::Emitter;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.kill_on_drop(true);

    // -ss girişten önce + yeniden kodlama: kesim tam istenen karede başlar,
    // ses ve görüntü aynı noktadan kesildiği için senkron korunur.
    cmd.args([
        "-hide_banner",
        "-nostats",
        "-ss",
        &format!("{:.3}", start_time),
        "-i",
        source_path,
        "-t",
        &format!("{:.3}", duration),
        "-map",
        "0:v:0",
    ]);
    cmd.args(audio_args);
    for arg in crate::encoder::EncoderManager::get_encoding_args(encoder_type, video) {
        cmd.arg(arg);
    }
    cmd.args([
        "-pix_fmt",
        crate::encoder::EncoderManager::system_pix_fmt(encoder_type),
        "-c:a",
        "aac",
        "-b:a",
        &format!("{}k", video.audio_bitrate_kbps),
        "-movflags",
        "+faststart",
        "-progress",
        "pipe:1",
        "-y",
        out_path,
    ]);

    let Ok(mut child) = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };

    if let Some(stdout) = child.stdout.take() {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(us) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = us.trim().parse::<f64>() {
                    let progress = (us / 1_000_000.0 / duration).clamp(0.0, 1.0);
                    let _ = app.emit("clip-progress", ClipProgress { progress });
                }
            }
        }
    }

    let ok = child.wait().await.map(|s| s.success()).unwrap_or(false);
    ok && std::fs::metadata(out_path).map(|m| m.len() > 0).unwrap_or(false)
}

/// Bir kayıttan seçilen aralığı keserek bağımsız bir video dosyası (klip) üretir.
/// Kaynak kayıt değiştirilmez.
#[tauri::command]
pub async fn create_clip(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    source_path: String,
    source_name: String,
    start_time: f64,
    end_time: f64,
    name: Option<String>,
    audio_tracks: Option<Vec<crate::audio_graph::ClipTrack>>,
) -> Result<Clip, String> {
    let duration = end_time - start_time;
    if !(start_time >= 0.0) || !(duration >= 0.1) {
        return Err("Geçersiz aralık: bitiş, başlangıçtan sonra olmalıdır.".into());
    }
    if !Path::new(&source_path).exists() {
        return Err("Kaynak video dosyası bulunamadı.".into());
    }

    let ffmpeg_bin = resolve_ffmpeg_path().ok_or_else(|| "FFmpeg bulunamadı.".to_string())?;

    let clips_dir = PathBuf::from(&state.recordings_dir).join("clips");
    std::fs::create_dir_all(&clips_dir).map_err(|e| format!("Klip klasörü oluşturulamadı: {}", e))?;

    // clip_01-23-14_to_01-27-52.mp4; aynı aralık tekrar kesilirse _2, _3 ...
    let base = format!("clip_{}_to_{}", clip_stamp(start_time), clip_stamp(end_time));
    let mut out = clips_dir.join(format!("{}.mp4", base));
    let mut n = 2;
    while out.exists() {
        out = clips_dir.join(format!("{}_{}.mp4", base, n));
        n += 1;
    }
    let out_str = out.to_string_lossy().to_string();

    // Klip, kayıt ayarlarındaki kaliteden düşük olmasın diye en fazla CQ 18.
    let mut video = state.video_settings.lock().await.clone();
    video.quality = video.quality.min(18);
    let preferred =
        crate::encoder::EncoderManager::select_encoder(&ffmpeg_bin, &video.encoder).encoder_type;

    // Seçilen sesler (oyun, Discord, mikrofon, diğer uygulamalar) kendi
    // seviyeleriyle klipte tek bir ize karıştırılır.
    let tracks = probe_audio_tracks(&ffmpeg_bin, &source_path);
    let audio_args = crate::audio_graph::clip_audio_args(&tracks, audio_tracks.as_deref());

    let mut ok = encode_clip(
        &app,
        &ffmpeg_bin,
        &source_path,
        start_time,
        duration,
        preferred,
        &video,
        &out_str,
        &audio_args,
    )
    .await;

    // Ekran kartı kodlayıcısı kullanılamıyorsa işlemciyle dene.
    if !ok && preferred != crate::encoder::EncoderType::Software {
        ok = encode_clip(
            &app,
            &ffmpeg_bin,
            &source_path,
            start_time,
            duration,
            crate::encoder::EncoderType::Software,
            &video,
            &out_str,
            &audio_args,
        )
        .await;
    }

    if !ok {
        let _ = std::fs::remove_file(&out);
        return Err("Klip oluşturulamadı: video işlenirken hata oluştu.".into());
    }

    let default_name = format!(
        "{} — {} → {}",
        source_name,
        clip_stamp(start_time).replace('-', ":"),
        clip_stamp(end_time).replace('-', ":")
    );
    let clip = Clip {
        id: uuid::Uuid::new_v4().to_string(),
        name: name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or(default_name),
        video_path: out_str,
        source_video_path: source_path,
        source_name,
        start_time,
        end_time,
        duration: probe_video_duration(&out).unwrap_or(duration),
        created_at: chrono::Utc::now().to_rfc3339(),
        size_bytes: std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0),
    };

    state.db.save_clip(&clip).map_err(|e| e.to_string())?;
    Ok(clip)
}

/// Kullanıcının oluşturduğu klipleri (dosyası hâlâ duranları) listeler.
#[tauri::command]
pub async fn get_clips(state: tauri::State<'_, crate::AppState>) -> Result<Vec<Clip>, String> {
    let mut clips = state.db.get_clips().map_err(|e| e.to_string())?;
    clips.retain(|c| Path::new(&c.video_path).exists());
    Ok(clips)
}

#[tauri::command]
pub async fn rename_clip(
    state: tauri::State<'_, crate::AppState>,
    clip_id: String,
    name: String,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Klip adı boş olamaz.".into());
    }
    state.db.rename_clip(&clip_id, name).map_err(|e| e.to_string())
}

/// Klip dosyasını ve kaydını siler. Kaynak kayda dokunmaz.
#[tauri::command]
pub async fn delete_clip(
    state: tauri::State<'_, crate::AppState>,
    clip_id: String,
) -> Result<(), String> {
    let clips = state.db.get_clips().map_err(|e| e.to_string())?;
    if let Some(clip) = clips.iter().find(|c| c.id == clip_id) {
        let _ = std::fs::remove_file(&clip.video_path);
        let _ = std::fs::remove_file(thumbnail_path(&clip.video_path));
    }
    state.db.delete_clip(&clip_id).map_err(|e| e.to_string())
}

// ─── Güncelleme Günlüğü ────────────────────────────────────────────────────

/// Güncelleme adımlarını `updater.log` dosyasına zaman damgasıyla yazar.
pub fn append_update_log(message: &str) {
    use std::io::Write;
    let path = crate::paths::logs_dir().join("updater.log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let _ = writeln!(file, "[{}] {}", time, message);
    }
}

/// Arayüzdeki güncelleme akışının her adımını günlüğe yazar.
#[tauri::command]
pub async fn log_update_event(message: String) -> Result<(), String> {
    append_update_log(&message);
    Ok(())
}

// ─── Mikrofon Testi ────────────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
struct MicLevel {
    /// 0.0 – 1.0 tepe seviyesi
    level: f32,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct MicTestResult {
    /// Filtresiz kayıt
    pub raw_path: String,
    /// Seçili gürültü bastırma uygulanmış kayıt
    pub filtered_path: String,
}

/// Mikrofondan birkaç saniye kaydeder, kayıt sırasında `mic-level` olayıyla
/// seviye gönderir ve kaydın filtresiz/filtreli iki kopyasını döndürür.
#[tauri::command]
pub async fn test_microphone(
    app: tauri::AppHandle,
    device: Option<String>,
    volume: f32,
    noise_suppression: crate::audio::NoiseSuppression,
    seconds: Option<f32>,
) -> Result<MicTestResult, String> {
    use tauri::Emitter;

    let dir = crate::paths::mic_test_dir();
    // Önceki testlerin dosyaları gereksiz; oynatıcı önbelleğe takılmasın diye
    // her test yeni adla yazılır.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Test klasörü oluşturulamadı: {}", e))?;
    let stamp = chrono::Local::now().format("%H%M%S%3f").to_string();
    let raw = dir.join(format!("mic_{}_raw.wav", stamp));
    let filtered = dir.join(format!("mic_{}_filtered.wav", stamp));

    let seconds = seconds.unwrap_or(5.0).clamp(1.0, 15.0);
    let raw_for_thread = raw.clone();
    let volume = volume.clamp(0.0, 4.0);
    tokio::task::spawn_blocking(move || {
        crate::audio::record_microphone_wav(
            device.as_deref(),
            volume,
            seconds,
            &raw_for_thread,
            move |level| {
                let _ = app.emit("mic-level", MicLevel { level });
            },
        )
    })
    .await
    .map_err(|e| format!("Mikrofon testi çalıştırılamadı: {}", e))??;

    let ffmpeg_bin = resolve_ffmpeg_path().ok_or_else(|| "FFmpeg bulunamadı.".to_string())?;
    let mut cmd = tokio::process::Command::new(
        std::path::absolute(&ffmpeg_bin).unwrap_or_else(|_| ffmpeg_bin.clone().into()),
    );
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    if let Some(dir) = noise_suppression.ffmpeg_cwd() {
        cmd.current_dir(dir);
    }
    let status = cmd
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(&raw)
        .arg("-af")
        .arg(format!("aresample=48000,{}", noise_suppression.mic_filter()))
        .arg("-y")
        .arg(&filtered)
        .status()
        .await
        .map_err(|e| format!("FFmpeg yürütülemedi: {}", e))?;
    if !status.success() {
        return Err("Gürültü filtresi uygulanamadı.".into());
    }

    Ok(MicTestResult {
        raw_path: raw.to_string_lossy().to_string(),
        filtered_path: filtered.to_string_lossy().to_string(),
    })
}

// ─── Ayrı Ses İzleri ───────────────────────────────────────────────────────

/// Videodaki ses izlerinin türleri (sırayla). Eski kayıtlarda tek iz, `None`.
fn probe_audio_tracks(ffmpeg_bin: &str, video_path: &str) -> Vec<Option<crate::audio_graph::Track>> {
    let mut cmd = std::process::Command::new(ffmpeg_bin);
    crate::encoder::hide_console(&mut cmd);
    cmd.arg("-hide_banner").arg("-i").arg(video_path);
    match cmd.output() {
        Ok(out) => crate::audio_graph::parse_tracks(&String::from_utf8_lossy(&out.stderr)),
        Err(_) => Vec::new(),
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStem {
    /// Videodaki ses izi sırası (0:a:N); klip oluştururken kullanılır.
    pub index: u32,
    /// "mic", "game", "discord" ya da "app:<exe>"
    pub kind: String,
    pub title: String,
    /// Çıkarılmış ses dosyası (oynatıcıda videoyla eş zamanlı çalınır).
    pub path: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStems {
    pub stems: Vec<AudioStem>,
    /// Ayrı izlerin, kayıttaki karışımla aynı seviyede duyulması için katsayısı.
    pub gain: f64,
}

/// Kaydın ayrı ses izlerini (varsa) listeler; `extract` ise oynatıcının
/// okuyabileceği ayrı dosyalara da çıkarır. Yeniden kodlama yapılmaz; dosya bir
/// kez okunur ve sonuç önbelleğe alınır. Ayrı izi olmayan (eski) kayıtlar için
/// boş liste döner.
#[tauri::command]
pub async fn prepare_audio_stems(video_path: String, extract: bool) -> Result<AudioStems, String> {
    let ffmpeg_bin = resolve_ffmpeg_path().ok_or_else(|| "FFmpeg bulunamadı.".to_string())?;
    let tracks = {
        let (bin, path) = (ffmpeg_bin.clone(), video_path.clone());
        tokio::task::spawn_blocking(move || probe_audio_tracks(&bin, &path))
            .await
            .map_err(|e| e.to_string())?
    };
    let gain = crate::audio_graph::stem_gain(&tracks);

    let stem_name = Path::new(&video_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video")
        .to_string();
    let cache_root = crate::paths::audio_cache_dir();
    let dir = cache_root.join(&stem_name);

    let stems: Vec<AudioStem> = tracks
        .iter()
        .enumerate()
        .filter_map(|(i, track)| match track {
            Some(t) if t.key != crate::audio_graph::MIX => {
                let file: String = t
                    .key
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
                    .collect();
                Some(AudioStem {
                    index: i as u32,
                    kind: t.key.clone(),
                    title: t.title.clone(),
                    path: dir.join(format!("{}_{}.m4a", i, file)).to_string_lossy().to_string(),
                })
            }
            _ => None,
        })
        .collect();
    if stems.is_empty() || !extract {
        return Ok(AudioStems { stems, gain });
    }

    // Önbellek videodan yeniyse yeniden çıkarmaya gerek yok.
    let video_mtime = std::fs::metadata(&video_path).and_then(|m| m.modified()).ok();
    let fresh = stems.iter().all(|s| {
        std::fs::metadata(&s.path)
            .and_then(|m| m.modified())
            .ok()
            .zip(video_mtime)
            .map(|(cached, video)| cached >= video)
            .unwrap_or(false)
    });
    if fresh {
        return Ok(AudioStems { stems, gain });
    }

    // Yalnızca açık olan kaydın izleri tutulur.
    let _ = std::fs::remove_dir_all(&cache_root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Önbellek klasörü oluşturulamadı: {}", e))?;

    let mut cmd = tokio::process::Command::new(&ffmpeg_bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.args(["-hide_banner", "-loglevel", "error", "-i", &video_path]);
    for s in &stems {
        cmd.args(["-map", &format!("0:a:{}", s.index), "-c", "copy", "-vn", "-y", &s.path]);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("FFmpeg yürütülemedi: {}", e))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "Ses izleri ayrılamadı: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(AudioStems { stems, gain })
}

// ─── Google Hesabı ve Drive ────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
pub struct GoogleStatus {
    /// Bu sürümde Google girişi yapılandırılmış mı
    pub configured: bool,
    pub profile: Option<crate::google::Profile>,
    /// Bu sürümde Akış yapılandırılmış mı
    pub feed: bool,
}

#[tauri::command]
pub async fn google_status(state: tauri::State<'_, crate::AppState>) -> Result<GoogleStatus, String> {
    Ok(GoogleStatus {
        configured: crate::google::is_configured(),
        profile: state.google.profile().await,
        feed: crate::feed::is_configured(),
    })
}

/// Tarayıcıda Google girişini açar ve kullanıcı bitirene kadar bekler.
#[tauri::command]
pub async fn google_login(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
) -> Result<crate::google::Profile, String> {
    use tauri_plugin_opener::OpenerExt;
    state
        .google
        .login(|url| {
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|e| format!("Tarayıcı açılamadı: {}", e))
        })
        .await
}

#[tauri::command]
pub async fn google_cancel_login(state: tauri::State<'_, crate::AppState>) -> Result<(), String> {
    state.google.cancel_login().await;
    Ok(())
}

#[tauri::command]
pub async fn google_logout(state: tauri::State<'_, crate::AppState>) -> Result<(), String> {
    state.google.logout().await;
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
struct UploadProgress {
    path: String,
    /// 0.0 – 1.0
    progress: f64,
}

/// Bir videoyu (yalnızca kullanıcı istediğinde) Drive'a yükler; bağlantıyı döndürür.
#[tauri::command]
pub async fn drive_upload(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    path: String,
) -> Result<crate::google::DriveFile, String> {
    use tauri::Emitter;
    let emit_path = path.clone();
    let file = state
        .google
        .upload(&path, move |progress| {
            let _ = app.emit(
                "drive-upload-progress",
                UploadProgress {
                    path: emit_path.clone(),
                    progress,
                },
            );
        })
        .await?;
    // Paylaşılan her video Akış'ta da görünür; eklenemezse yükleme yine başarılı.
    if crate::feed::is_configured() {
        let uploader = state.google.profile().await.map(|p| p.name).unwrap_or_default();
        if let Err(e) = crate::feed::publish(state.google.http(), &file, &uploader).await {
            eprintln!("{}", e);
        }
    }
    Ok(file)
}

/// Daha önce Drive'a yüklenmiş yerel videolar (yerel yol → Drive dosyası).
#[tauri::command]
pub async fn drive_uploads() -> Result<std::collections::HashMap<String, crate::google::DriveFile>, String> {
    Ok(crate::google::load_upload_index())
}

#[tauri::command]
pub async fn drive_list(state: tauri::State<'_, crate::AppState>) -> Result<Vec<crate::google::DriveFile>, String> {
    state.google.list().await
}

#[tauri::command]
pub async fn drive_stream_url(
    state: tauri::State<'_, crate::AppState>,
    file_id: String,
) -> Result<String, String> {
    state.google.stream_url(&file_id).await
}

/// Drive'daki videonun adını değiştirir.
#[tauri::command]
pub async fn drive_rename(
    state: tauri::State<'_, crate::AppState>,
    file_id: String,
    name: String,
) -> Result<crate::google::DriveFile, String> {
    state.google.rename(&file_id, &name).await
}

/// Videoyu Drive'dan siler; Akış da onu artık göstermez.
#[tauri::command]
pub async fn drive_delete(state: tauri::State<'_, crate::AppState>, file_id: String) -> Result<(), String> {
    state.google.delete(&file_id).await?;
    let _ = std::fs::remove_file(
        crate::paths::thumbnails_dir().join(format!("drive_{}.jpg", file_id)),
    );
    Ok(())
}

/// Daha önce Drive'a yüklenmiş bir videoyu Akış'a ekler.
#[tauri::command]
pub async fn feed_publish(
    state: tauri::State<'_, crate::AppState>,
    file: crate::google::DriveFile,
) -> Result<(), String> {
    let uploader = state.google.profile().await.map(|p| p.name).unwrap_or_default();
    crate::feed::publish(state.google.http(), &file, &uploader).await
}

/// Kendi videosunu Akış'tan kaldırır; Drive'da kalır.
#[tauri::command]
pub async fn feed_remove(
    state: tauri::State<'_, crate::AppState>,
    file_id: String,
) -> Result<(), String> {
    let uploader = state.google.profile().await.map(|p| p.name).unwrap_or_default();
    crate::feed::unpublish(state.google.http(), &file_id, &uploader).await
}

/// Herkesin paylaştığı videolar (en yeni önce).
#[tauri::command]
pub async fn feed_list(state: tauri::State<'_, crate::AppState>) -> Result<Vec<crate::feed::FeedItem>, String> {
    crate::feed::list(state.google.http()).await
}

#[tauri::command]
pub async fn feed_stream_url(
    state: tauri::State<'_, crate::AppState>,
    file_id: String,
) -> Result<String, String> {
    state.google.public_stream_url(&file_id).await
}

// ─── FFmpeg kurulumu ────────────────────────────────────────────────────────

/// FFmpeg hazır mı / indiriliyor mu (bkz. ffmpeg_setup).
#[tauri::command]
pub async fn ffmpeg_status() -> Result<crate::ffmpeg_setup::Status, String> {
    Ok(crate::ffmpeg_setup::status())
}

/// İndirme başarısız olduysa yeniden dener; sonuç "ffmpeg-status" olayıyla gelir.
#[tauri::command]
pub async fn ffmpeg_retry(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(crate::ffmpeg_setup::ensure(app));
    Ok(())
}
