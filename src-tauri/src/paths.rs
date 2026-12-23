//! Uygulamanın kendi dosyalarının (veritabanı, maç metadata'sı, günlükler,
//! küçük resimler) yeri.
//!
//! Kayıt klasöründe yalnızca maç videoları (`match_*.mp4`) ve kullanıcının
//! elle kestiği klipler (`clips/`) durur; geri kalan her şey burada tutulur.

use std::path::{Path, PathBuf};

/// `%LOCALAPPDATA%\RiftPulse` (ayarlar dosyasıyla aynı yer). Kaldırıcı bu
/// klasöre dokunmaz, böylece güncelleme/yeniden kurulumda kütüphane korunur.
pub fn data_dir() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("RiftPulse")
}

/// Maç başına bir JSON metadata dosyası.
pub fn matches_dir() -> PathBuf {
    data_dir().join("matches")
}

pub fn thumbnails_dir() -> PathBuf {
    data_dir().join("thumbnails")
}

/// watcher.log, ffmpeg_latest.log, updater.log
pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Ayarlar'daki mikrofon testinin geçici kayıtları.
pub fn mic_test_dir() -> PathBuf {
    data_dir().join("mic-test")
}

/// Oynatıcı için kayıttan çıkarılan ayrı ses izleri (oyun/Discord/mikrofon).
/// Yalnızca açık olan kaydınki tutulur.
pub fn audio_cache_dir() -> PathBuf {
    data_dir().join("audio-cache")
}

/// Kayıt sırasında uygulama izlerinin geçici dosyaları; maç bitince videoya eklenir.
pub fn recording_stems_dir() -> PathBuf {
    data_dir().join("recording-stems")
}

pub fn stems_dir_for(video_path: &str) -> PathBuf {
    let stem = Path::new(video_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("match");
    recording_stems_dir().join(stem)
}

pub fn database_path() -> PathBuf {
    data_dir().join("riftpulse.db")
}

/// Bir maç videosunun metadata dosyası: `matches/<video adı>.json`.
pub fn match_json_path(video_path: &str) -> PathBuf {
    let stem = Path::new(video_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("match");
    matches_dir().join(format!("{}.json", stem))
}

pub fn ensure_dirs() {
    for dir in [matches_dir(), thumbnails_dir(), logs_dir()] {
        let _ = std::fs::create_dir_all(dir);
    }
}

/// Eski sürümler her şeyi kayıt klasörüne yazıyordu. Uygulamanın kendi
/// dosyalarını buraya taşır; videolara ve kliplere dokunmaz.
pub fn migrate_from_recordings_dir(recordings_dir: &str) {
    ensure_dirs();
    let rec = Path::new(recordings_dir);

    let move_file = |from: PathBuf, to: PathBuf| {
        if !from.is_file() {
            return;
        }
        if to.exists() {
            // Hedefte daha yenisi var; eski kopya gereksiz.
            let _ = std::fs::remove_file(&from);
        } else if std::fs::rename(&from, &to).is_err() {
            // Farklı sürücüler arasında rename çalışmaz.
            if std::fs::copy(&from, &to).is_ok() {
                let _ = std::fs::remove_file(&from);
            }
        }
    };

    move_file(rec.join("riftpulse.db"), database_path());
    for log in ["watcher.log", "ffmpeg_latest.log", "updater.log"] {
        move_file(rec.join(log), logs_dir().join(log));
    }

    if let Ok(entries) = std::fs::read_dir(rec) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Some(name) = path.file_name() {
                    move_file(path.clone(), matches_dir().join(name));
                }
            }
        }
    }

    let old_thumbs = rec.join("thumbnails");
    if let Ok(entries) = std::fs::read_dir(&old_thumbs) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name() {
                move_file(path.clone(), thumbnails_dir().join(name));
            }
        }
    }

    // Boş kalan eski klasörleri kaldır (içinde dosya varsa remove_dir başarısız olur).
    for dir in ["thumbnails", "highlights"] {
        let _ = std::fs::remove_dir(rec.join(dir));
    }
}
