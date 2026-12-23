//! FFmpeg'in yeri ve kurulumu.
//!
//! FFmpeg (~100 MB) kurulum dosyasına gömülmez; aksi halde her güncelleme onu
//! yeniden indirip kurardı. Bunun yerine sabit bir sürümü bir kez
//! `%LOCALAPPDATA%\RiftPulse\ffmpeg.exe`'ye konur ve güncellemelerde dokunulmaz:
//!
//! 1. Orada doğru sürüm varsa (SHA-256 işaret dosyasıyla) hemen kullanılır.
//! 2. Yoksa eski sürümlerin kurduğu kopya (uygulama klasöründe `bin\ffmpeg.exe`)
//!    doğru sürümse oraya kopyalanır — güncelleyen kullanıcı bir şey indirmez.
//! 3. O da yoksa playish.co'nun GitHub sürümlerinden bir kez indirilir; zip'in
//!    ve exe'nin parmak izi doğrulanmadan kullanılmaz.
//!
//! FFmpeg sürümü değiştirilecekse yeni zip ayrı bir sürüm etiketiyle yüklenip
//! aşağıdaki sabitler güncellenir; kullanıcılar yeni sürümü bir kez indirir.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub const VERSION: &str = "9.0.1";
const EXE_SHA256: &str = "72a489eccd008c2ec2c0a5856c5c75bc3d8bbfa90166c4566865c246445e6aa3";
const ZIP_URL: &str = "https://github.com/ErenBerkGulmez/playish.co/releases/download/ffmpeg-9.0.1/ffmpeg-9.0.1-essentials.zip";
const ZIP_SHA256: &str = "b30beae607d3fefa77c988f08898db126f5fd3c035c2e8f3bca939b0d346ae00";

/// Arayüze bildirilen durum ("ffmpeg-status" olayı).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    /// Henüz bakılmadı / bakılıyor
    Checking,
    Ready,
    /// İndiriliyor, 0.0–1.0
    Downloading { progress: f64 },
    Failed { message: String },
}

fn status_cell() -> &'static Mutex<Status> {
    static CELL: OnceLock<Mutex<Status>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Status::Checking))
}

pub fn status() -> Status {
    status_cell().lock().unwrap().clone()
}

fn set_status(app: &AppHandle, status: Status) {
    *status_cell().lock().unwrap() = status.clone();
    let _ = app.emit("ffmpeg-status", status);
}

/// FFmpeg'in kalıcı yeri.
pub fn managed_path() -> PathBuf {
    crate::paths::data_dir().join("ffmpeg.exe")
}

/// Doğrulanmış sürümün işareti (her açılışta 100 MB'ı yeniden özetlememek için).
fn marker_path() -> PathBuf {
    crate::paths::data_dir().join("ffmpeg.version")
}

/// Doğru sürüm kurulu mu (hızlı: işaret dosyasına bakar).
pub fn installed() -> Option<PathBuf> {
    let path = managed_path();
    let marker = std::fs::read_to_string(marker_path()).ok()?;
    (path.exists() && marker.trim() == EXE_SHA256).then_some(path)
}

fn sha256_hex(path: &Path) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    Some(
        crate::google::sha256(&data)
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect(),
    )
}

fn mark_installed() -> Result<(), String> {
    std::fs::write(marker_path(), EXE_SHA256).map_err(|e| e.to_string())
}

/// Bilgisayarda zaten bulunan doğru sürümü kalıcı yere alır (indirmeden).
fn adopt_existing() -> bool {
    let target = managed_path();
    let mut candidates = vec![target.clone()];
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        candidates.push(dir.join("bin").join("ffmpeg.exe"));
        candidates.push(dir.join("ffmpeg.exe"));
    }
    for candidate in candidates {
        if !candidate.exists() || sha256_hex(&candidate).as_deref() != Some(EXE_SHA256) {
            continue;
        }
        if candidate != target {
            let tmp = target.with_extension("exe.tmp");
            if std::fs::copy(&candidate, &tmp).is_err() || std::fs::rename(&tmp, &target).is_err() {
                let _ = std::fs::remove_file(&tmp);
                continue;
            }
        }
        return mark_installed().is_ok();
    }
    false
}

/// Eski sürümlerin uygulama klasörüne kurduğu kopya (kalıcı yere alındıktan
/// sonra gereksiz; ~100 MB yer kaplar).
fn remove_legacy_copy() {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) else {
        return;
    };
    let legacy = dir.join("bin").join("ffmpeg.exe");
    if legacy.exists() && legacy != managed_path() {
        let _ = std::fs::remove_file(&legacy);
        let _ = std::fs::remove_dir(dir.join("bin")); // boşsa
    }
}

/// İndirir, doğrular ve kurar. `progress` 0.0–1.0 ile çağrılır.
async fn download(mut progress: impl FnMut(f64)) -> Result<(), String> {
    let dir = crate::paths::data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip_path = dir.join("ffmpeg-download.zip");
    let unpack = dir.join("ffmpeg-download");

    let mut resp = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?
        .get(ZIP_URL)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("FFmpeg indirilemedi: {}", e))?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut done: u64 = 0;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("FFmpeg indirmesi kesildi: {}", e))?
    {
        std::io::Write::write_all(&mut file, &chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        if total > 0 {
            progress((done as f64 / total as f64).min(1.0));
        }
    }
    drop(file);

    let result = (|| {
        if sha256_hex(&zip_path).as_deref() != Some(ZIP_SHA256) {
            return Err("İndirilen FFmpeg dosyası bozuk (parmak izi tutmuyor).".to_string());
        }
        let _ = std::fs::remove_dir_all(&unpack);
        std::fs::create_dir_all(&unpack).map_err(|e| e.to_string())?;
        // Windows 10/11'in kendi tar.exe'si zip açar.
        let mut tar = std::process::Command::new(r"C:\Windows\System32\tar.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            tar.creation_flags(0x08000000);
        }
        let status = tar
            .arg("-xf")
            .arg(&zip_path)
            .arg("-C")
            .arg(&unpack)
            .status()
            .map_err(|e| format!("FFmpeg açılamadı: {}", e))?;
        let exe = unpack.join("ffmpeg.exe");
        if !status.success() || sha256_hex(&exe).as_deref() != Some(EXE_SHA256) {
            return Err("FFmpeg dosyası açılamadı ya da doğrulanamadı.".to_string());
        }
        let target = managed_path();
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&exe, &target).map_err(|e| format!("FFmpeg yerine konamadı: {}", e))?;
        mark_installed()
    })();
    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&unpack);
    result
}

/// FFmpeg hazır değilse hazırlar (aynı anda yalnızca bir kez çalışır).
pub async fn ensure(app: AppHandle) {
    static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_guard) = RUNNING.try_lock() else { return };

    if installed().is_some() {
        remove_legacy_copy();
        set_status(&app, Status::Ready);
        return;
    }
    set_status(&app, Status::Checking);
    if tokio::task::spawn_blocking(adopt_existing).await.unwrap_or(false) {
        remove_legacy_copy();
        set_status(&app, Status::Ready);
        return;
    }
    set_status(&app, Status::Downloading { progress: 0.0 });
    let mut last = 0.0;
    let progress_app = app.clone();
    let result = download(move |p| {
        // Arayüze en fazla %1'lik adımlarla bildirilir.
        if p - last >= 0.01 || p >= 1.0 {
            last = p;
            set_status(&progress_app, Status::Downloading { progress: p });
        }
    })
    .await;
    match result {
        Ok(()) => set_status(&app, Status::Ready),
        Err(message) => set_status(&app, Status::Failed { message }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Testlerdeki FFmpeg ile yayınlanan sürüm aynı olmalı.
    #[test]
    fn bundled_test_ffmpeg_matches_the_pinned_version() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !path.exists() {
            eprintln!("bin/ffmpeg.exe yok; test atlandı");
            return;
        }
        assert_eq!(sha256_hex(&path).as_deref(), Some(EXE_SHA256));
    }

    #[test]
    fn status_is_sent_in_a_ui_friendly_shape() {
        let json = serde_json::to_value(Status::Downloading { progress: 0.5 }).unwrap();
        assert_eq!(json, serde_json::json!({"state": "downloading", "progress": 0.5}));
        let ready = serde_json::to_value(Status::Ready).unwrap();
        assert_eq!(ready, serde_json::json!({"state": "ready"}));
    }
}
