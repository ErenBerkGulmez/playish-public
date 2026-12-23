//! Tanılama günlüğü yardımcıları: günlük döndürme, FFmpeg günlük arşivi,
//! FFmpeg komut satırı ve hata kalıplarından otomatik teşhis.
//!
//! Amaç: kullanıcı `watcher.log` ile `logs/ffmpeg/` klasörünü gönderdiğinde
//! sorunun ne olduğu ilk bakışta anlaşılsın.

use std::path::Path;

/// `watcher.log` bu boyutu geçince `watcher.old.log`'a taşınır.
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// `logs/ffmpeg/` altında saklanan en fazla FFmpeg günlüğü.
pub const KEEP_FFMPEG_LOGS: usize = 10;

/// Günlük dosyası büyüdüyse bir öncekinin yerine taşır (tek yedek tutulur).
pub fn rotate_if_large(path: &Path, max_bytes: u64) {
    let too_big = std::fs::metadata(path)
        .map(|m| m.len() > max_bytes)
        .unwrap_or(false);
    if too_big {
        let old = path.with_extension("old.log");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(path, old);
    }
}

/// Bir önceki denemenin `ffmpeg_latest.log`'unu `logs/ffmpeg/` altına
/// kopyalar ve en yeni `keep` tanesini bırakır. Donan deneme yeniden
/// başlatılınca kanıtı kaybolmasın diye her yeni denemeden önce çağrılır.
pub fn archive_ffmpeg_log(log_dir: &Path, keep: usize) {
    let latest = log_dir.join("ffmpeg_latest.log");
    let Ok(meta) = std::fs::metadata(&latest) else {
        return;
    };
    if meta.len() == 0 {
        return;
    }
    let stamp = meta
        .modified()
        .map(chrono::DateTime::<chrono::Local>::from)
        .unwrap_or_else(|_| chrono::Local::now())
        .format("%Y%m%d_%H%M%S%.3f")
        .to_string()
        .replace('.', "_");
    let dir = log_dir.join("ffmpeg");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::copy(&latest, dir.join(format!("ffmpeg_{}.log", stamp)));

    let mut logs: Vec<_> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "log"))
                .collect()
        })
        .unwrap_or_default();
    // Adlar zaman damgalı olduğundan alfabetik sıra kronolojik sıradır.
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    for old in &logs[..excess] {
        let _ = std::fs::remove_file(old);
    }
}

/// Kopyalanıp terminalde çalıştırılabilecek komut satırı.
pub fn command_line(cmd: &std::process::Command) -> String {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| {
            let s = a.to_string_lossy();
            if s.is_empty() || s.contains([' ', '"', ';', '[', ']']) {
                format!("\"{}\"", s.replace('"', "\\\""))
            } else {
                s.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// FFmpeg günlüğündeki bilinen hata kalıpları ve anlamları.
const PATTERNS: &[(&[&str], &str)] = &[
    (
        &["out of range", "pts has no value"],
        "Ses zaman damgaları bozuk. Genelde 48 kHz dışı (ör. 192 kHz) ses aygıtından olur; \"Kayıt ayarları\" satırındaki Hz değerine bakın.",
    ),
    (
        &["Queue input is backward in time", "Non-monotonous DTS"],
        "Ses/görüntü zaman damgaları geriye gidiyor (aygıt saati atladı ya da akış koptu).",
    ),
    (
        &["Thread message queue blocking"],
        "Giriş kuyruğu doldu: kodlayıcı ya da filtreler gerçek zamana yetişemiyor.",
    ),
    (
        &[
            "OpenEncodeSessionEx failed",
            "No capable devices found",
            "Could not open encoder",
            "Error while opening encoder",
            "InitializeEncoder failed",
            "Cannot load nvcuda.dll",
            "Failed to create Direct3D device",
            "Error creating a MFX session",
        ],
        "GPU kodlayıcısı açılamadı: sürücü eski olabilir, kodlayıcı başka bir uygulamada meşgul olabilir ya da bu GPU seçilen kodlayıcıyı desteklemiyor.",
    ),
    (
        &["AcquireNextFrame", "DXGI_ERROR", "Failed to capture image", "ddagrab"],
        "Ekran yakalama (ddagrab/DXGI) hatası: tam ekran/HDR geçişi, birden çok GPU ya da sürücü sıfırlanması olabilir.",
    ),
    (
        &["Connection refused", "Connection timed out"],
        "FFmpeg uygulamanın ses köprüsüne (tcp://127.0.0.1) bağlanamadı.",
    ),
    (
        &["No space left on device"],
        "Diskte yer kalmadı.",
    ),
    (
        &["Permission denied", "Error opening output"],
        "Kayıt dosyası yazılamadı: klasör izni ya da dosya başka bir programda açık.",
    ),
    (
        &["arnndn", "Error initializing filter", "No such filter"],
        "Ses filtresi kurulamadı (gürültü bastırma modeli bulunamadı ya da filtre desteklenmiyor).",
    ),
    (
        &["Impossible to convert between the formats"],
        "Filtre zincirinde biçim uyuşmazlığı.",
    ),
];

/// Günlükteki bilinen hata kalıplarına göre olası nedenler (tekrarsız, sıralı).
pub fn diagnose_ffmpeg(log: &str) -> Vec<&'static str> {
    // `ddagrab` ve `arnndn` normal çalışmada da geçer; yalnızca hata satırlarına bakılır.
    let error_lines: Vec<&str> = log
        .split(['\r', '\n'])
        .filter(|l| {
            let lower = l.to_ascii_lowercase();
            lower.contains("error")
                || lower.contains("failed")
                || lower.contains("out of range")
                || lower.contains("no value")
                || lower.contains("refused")
                || lower.contains("timed out")
                || lower.contains("denied")
                || lower.contains("backward")
                || lower.contains("non-monotonous")
                || lower.contains("blocking")
                || lower.contains("cannot")
                || lower.contains("could not")
                || lower.contains("impossible")
                || lower.contains("no such")
                || lower.contains("no space")
                || lower.contains("no capable")
        })
        .collect();
    PATTERNS
        .iter()
        .filter(|(needles, _)| {
            error_lines
                .iter()
                .any(|l| needles.iter().any(|n| l.contains(n)))
        })
        .map(|(_, meaning)| *meaning)
        .collect()
}

/// FFmpeg'in son ilerleme satırı (frame/fps/drop/speed); kayıt sonu özeti için.
pub fn last_progress(log: &str) -> Option<String> {
    let line = log
        .split(['\r', '\n'])
        .rev()
        .find(|l| l.trim_start().starts_with("frame="))?;
    Some(line.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_sample_rate_overflow() {
        let log = "frame=  1 fps=0.1\n[aac @ 0x1] Packet duration: -123 / dts: 4 is out of range\n";
        let found = diagnose_ffmpeg(log);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("48 kHz"));
    }

    #[test]
    fn normal_lines_are_not_errors() {
        let log = "Stream #0:0 (ddagrab) -> hwdownload\n[Parsed_arnndn_2] model loaded\nframe= 500 fps= 60\n";
        assert!(diagnose_ffmpeg(log).is_empty());
    }

    #[test]
    fn last_progress_takes_final_line() {
        let log = "frame=  10 fps=10 q=20\rframe= 480 fps= 60 q=21 drop=2 speed=1x\r\n[out] done\n";
        assert_eq!(
            last_progress(log).as_deref(),
            Some("frame= 480 fps= 60 q=21 drop=2 speed=1x")
        );
    }

    #[test]
    fn command_line_quotes_spaces() {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-i", "C:\\a b\\c.mp4", "-y"]);
        assert_eq!(command_line(&cmd), "ffmpeg -i \"C:\\a b\\c.mp4\" -y");
    }

    #[test]
    fn archive_keeps_newest() {
        let dir = std::env::temp_dir().join(format!("diag_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ffmpeg")).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join("ffmpeg").join(format!("ffmpeg_2026010{}.log", i)), "x").unwrap();
        }
        std::fs::write(dir.join("ffmpeg_latest.log"), "frame=1").unwrap();
        archive_ffmpeg_log(&dir, 3);
        let n = std::fs::read_dir(dir.join("ffmpeg")).unwrap().count();
        assert_eq!(n, 3);
        assert!(!dir.join("ffmpeg").join("ffmpeg_20260100.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotates_large_log() {
        let dir = std::env::temp_dir().join(format!("diag_rot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("watcher.log");
        std::fs::write(&log, vec![b'x'; 20]).unwrap();
        rotate_if_large(&log, 10);
        assert!(!log.exists());
        assert!(dir.join("watcher.old.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
