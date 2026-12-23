//! "Yalnızca kill'ler" kayıt modu: maç bittikten sonra kayıt, oyuncunun
//! kill'lerinin çevresindeki bölümlere indirilir.
//!
//! - Kayıt yine maç boyunca yapılır (hangi anın kill olacağı önceden
//!   bilinmez); maç bitince her kill için ~10 sn öncesi → ~5 sn sonrası tutulur,
//!   yakın kill'ler tek bölümde birleşir.
//! - **Yeniden kodlama yok:** bölümler anahtar karelere (2 sn'de bir) genişletilir
//!   ve FFmpeg'in concat okuyucusuyla aynı dosyadan kopyalanarak tek bir MP4'te
//!   birleştirilir. Tüm ses izleri (karışım, mikrofon, uygulamalar) adları ve
//!   varsayılan iz bilgisiyle korunur.
//! - **Kesim noktaları:** başlangıç anahtar karenin gösterim zamanına (FFmpeg
//!   oraya atlar), bitiş bir sonraki anahtar karenin çözme zamanının hemen
//!   öncesine konur. Böylece B-kareleri yüzünden bir sonraki bölümün ilk karesi
//!   öncekine sızmaz; bölüm uzunluğu da ayrıca verildiği için zaman damgaları
//!   bölüm geçişlerinde çakışmaz.
//! - Olayların zamanı yeni videoya çevrilir; bölümlerin maç içindeki yeri
//!   `KillSegment` listesinde tutulur (oynatıcı oyun saatini buradan gösterir).

use crate::models::{GameEvent, GameEventType, KillSegment};

/// Kill'den önce tutulan süre (çatışmanın başı).
pub const BEFORE: f64 = 10.0;
/// Kill'den sonra tutulan süre.
pub const AFTER: f64 = 5.0;
/// Aralarında bundan az boşluk kalan bölümler birleştirilir.
pub const MERGE_GAP: f64 = 3.0;
/// Bitiş noktası anahtar karenin çözme zamanından bu kadar önce: ondalık
/// yuvarlama yüzünden o kare önceki bölüme girmesin (bir kareden çok daha kısa).
const OUT_EPSILON: f64 = 0.001;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Oyuncunun kill anları (kayıt zamanı, saniye).
pub fn kill_times(events: &[GameEvent]) -> Vec<f64> {
    events
        .iter()
        .filter(|e| e.event_type == GameEventType::ChampionKill)
        .filter_map(|e| e.recording_time)
        .collect()
}

/// Kill'lerin çevresindeki aralıklar, sıralı ve birleştirilmiş.
pub fn kill_windows(kills: &[f64], duration: f64) -> Vec<(f64, f64)> {
    let mut windows: Vec<(f64, f64)> = kills
        .iter()
        .filter(|t| t.is_finite() && **t >= 0.0 && **t <= duration)
        .map(|&t| ((t - BEFORE).max(0.0), (t + AFTER).min(duration)))
        .collect();
    windows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in windows {
        match merged.last_mut() {
            Some(last) if start <= last.1 + MERGE_GAP => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe {
    /// Gösterim zamanı (saniye)
    pub pts: f64,
    /// Çözme zamanı (saniye); B-kareleri varsa gösterimden biraz önce
    pub dts: f64,
}

/// `ffmpeg -i video -map 0:v:0 -c copy -f framecrc -` çıktısındaki anahtar
/// kareler. Kod çözülmez; yalnızca paketler okunur (uzun kayıtta da hızlı).
/// Anahtar olmayan paketlerin satırında `F=0x..` bayrağı bulunur.
pub fn parse_keyframes(framecrc: &str) -> Vec<Keyframe> {
    let mut timebase: Option<f64> = None;
    let mut out = Vec::new();
    for line in framecrc.lines() {
        if let Some(tb) = line.strip_prefix("#tb 0:") {
            let mut parts = tb.trim().split('/');
            let num: f64 = parts.next().and_then(|n| n.trim().parse().ok()).unwrap_or(0.0);
            let den: f64 = parts.next().and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
            if num > 0.0 && den > 0.0 {
                timebase = Some(num / den);
            }
            continue;
        }
        if line.starts_with('#') || line.contains("F=0x") {
            continue;
        }
        let Some(tb) = timebase else { continue };
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.len() < 6 || fields[0] != "0" {
            continue;
        }
        let (Ok(dts), Ok(pts)) = (fields[1].parse::<i64>(), fields[2].parse::<i64>()) else {
            continue;
        };
        out.push(Keyframe {
            pts: pts as f64 * tb,
            dts: dts as f64 * tb,
        });
    }
    out.sort_by(|a, b| a.pts.total_cmp(&b.pts));
    out
}

/// Kaynak videodan kopyalanacak bir bölüm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    /// Başlangıç anahtar karesinin gösterim zamanı
    pub start: f64,
    /// Bitiş: sonraki anahtar karenin gösterim zamanı (yoksa videonun sonu)
    pub end: f64,
    /// Bitiş anahtar karesinin çözme zamanı; `None` ise videonun sonuna kadar
    pub end_dts: Option<f64>,
}

/// Aralıkları anahtar karelere genişletir (başlangıç geriye, bitiş ileriye);
/// genişleyince birbirine değen bölümler birleşir.
pub fn plan_cuts(windows: &[(f64, f64)], keyframes: &[Keyframe], duration: f64) -> Vec<Cut> {
    let mut cuts: Vec<Cut> = Vec::new();
    for &(start, end) in windows {
        let from = keyframes
            .iter()
            .rev()
            .find(|k| k.pts <= start + 1e-6)
            .or_else(|| keyframes.first());
        let Some(from) = from else { continue };
        let to = keyframes.iter().find(|k| k.pts >= end - 1e-6 && k.pts > from.pts);
        let cut = Cut {
            start: from.pts,
            end: to.map_or(duration.max(from.pts), |k| k.pts),
            end_dts: to.map(|k| k.dts),
        };
        match cuts.last_mut() {
            Some(last) if cut.start <= last.end + 1e-6 => {
                if cut.end > last.end {
                    last.end = cut.end;
                    last.end_dts = cut.end_dts;
                }
            }
            _ => cuts.push(cut),
        }
    }
    cuts
}

/// FFmpeg concat listesi: aynı dosyadan sırayla bölümler.
pub fn concat_list(video_path: &str, cuts: &[Cut]) -> String {
    // Tek tırnak içinde her karakter olduğu gibi okunur; tırnağın kendisi '\''.
    let file = video_path.replace('\\', "/").replace('\'', r"'\''");
    let mut out = String::from("ffconcat version 1.0\n");
    for cut in cuts {
        out.push_str(&format!("file '{}'\ninpoint {:.6}\n", file, cut.start));
        if let Some(dts) = cut.end_dts {
            out.push_str(&format!(
                "outpoint {:.6}\nduration {:.6}\n",
                dts - OUT_EPSILON,
                cut.end - cut.start
            ));
        }
    }
    out
}

/// Bölümlerin yeni videodaki yeri. `shift`: FFmpeg'in negatif zaman
/// damgalarını önlemek için tüm izleri birlikte kaydırdığı süre.
pub fn segments_for(cuts: &[Cut], shift: f64, game_offset: Option<f64>) -> Vec<KillSegment> {
    let mut at = shift;
    cuts.iter()
        .map(|cut| {
            let segment = KillSegment {
                start: at,
                duration: cut.end - cut.start,
                source_start: cut.start,
                game_time: game_offset.map(|o| (cut.start + o).max(0.0)),
            };
            at += cut.end - cut.start;
            segment
        })
        .collect()
}

/// Asıl kayıttaki bir anın yeni videodaki karşılığı; bölümlerin dışındaysa `None`.
pub fn remap(t: f64, segments: &[KillSegment]) -> Option<f64> {
    segments
        .iter()
        .find(|s| t >= s.source_start - 1e-6 && t < s.source_start + s.duration)
        .map(|s| s.start + (t - s.source_start))
}

/// Oyun saati ile kayıt zamanı arasındaki fark (olaylardan, ortanca).
pub fn game_offset(events: &[GameEvent]) -> Option<f64> {
    let mut diffs: Vec<f64> = events
        .iter()
        .filter_map(|e| e.recording_time.map(|r| e.event_time - r))
        .filter(|d| d.is_finite())
        .collect();
    if diffs.is_empty() {
        return None;
    }
    diffs.sort_by(|a, b| a.total_cmp(b));
    Some(diffs[diffs.len() / 2])
}

/// Kısaltma sonucu.
pub struct KillCut {
    pub segments: Vec<KillSegment>,
    /// Yeni videonun süresi
    pub duration: f64,
}

/// `video_path`'teki (standart MP4'e çevrilmiş) kaydı kill bölümlerine
/// indirir; başarılıysa dosyanın yerine kısaltılmışı koyar. Başarısızsa
/// asıl kayda dokunmaz.
pub async fn cut_to_kills(
    ffmpeg_bin: &str,
    video_path: &str,
    events: &[GameEvent],
    duration: f64,
) -> Result<KillCut, String> {
    let windows = kill_windows(&kill_times(events), duration);
    if windows.is_empty() {
        return Err("kill yok".into());
    }

    let probe = command(ffmpeg_bin)
        .args(["-hide_banner", "-loglevel", "error", "-i", video_path])
        .args(["-map", "0:v:0", "-c", "copy", "-f", "framecrc", "-"])
        .output()
        .await
        .map_err(|e| format!("FFmpeg çalıştırılamadı: {}", e))?;
    let keyframes = parse_keyframes(&String::from_utf8_lossy(&probe.stdout));
    if keyframes.is_empty() {
        return Err("anahtar kareler okunamadı".into());
    }
    let cuts = plan_cuts(&windows, &keyframes, duration);
    if cuts.is_empty() {
        return Err("kesilecek bölüm yok".into());
    }

    let list_path = format!("{}.kills.ffconcat", video_path);
    let tmp_path = format!("{}.kills.tmp", video_path);
    std::fs::write(&list_path, concat_list(video_path, &cuts))
        .map_err(|e| format!("liste yazılamadı: {}", e))?;
    let output = command(ffmpeg_bin)
        .args(["-hide_banner", "-loglevel", "error"])
        .args(["-f", "concat", "-safe", "0", "-i", &list_path])
        .args(["-map", "0", "-c", "copy", "-f", "mp4", "-y", &tmp_path])
        .output()
        .await;
    let _ = std::fs::remove_file(&list_path);
    let output = output.map_err(|e| format!("FFmpeg çalıştırılamadı: {}", e))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(String::from_utf8_lossy(&output.stderr)
            .lines()
            .last()
            .unwrap_or("FFmpeg hatası")
            .to_string());
    }

    // Yeni süre ve izlerin ortak kayması
    let info = command(ffmpeg_bin)
        .args(["-hide_banner", "-i", &tmp_path])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let info = String::from_utf8_lossy(&info.stderr);
    let Some(new_duration) = crate::watcher::parse_ffmpeg_duration(&info) else {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("kısaltılmış video okunamadı".into());
    };
    let shift = crate::watcher::parse_video_lead(&info);

    std::fs::rename(&tmp_path, video_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("kısaltılmış video yerine taşınamadı: {}", e)
    })?;

    Ok(KillCut {
        segments: segments_for(&cuts, shift, game_offset(events)),
        duration: new_duration,
    })
}

fn command(ffmpeg_bin: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Testlerde kullanılan FFmpeg (`src-tauri/bin/ffmpeg.exe`).
#[cfg(test)]
fn test_ffmpeg() -> Option<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
    path.exists().then(|| path.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill(at: f64) -> GameEvent {
        event(GameEventType::ChampionKill, at)
    }

    fn event(event_type: GameEventType, at: f64) -> GameEvent {
        GameEvent {
            id: 0,
            event_time: at + 90.0,
            recording_time: Some(at),
            event_type,
            killer_name: None,
            victim_name: None,
            assisters: None,
            spell_name: None,
            dragon_type: None,
            confidence: None,
            metadata: None,
        }
    }

    #[test]
    fn windows_merge_close_kills() {
        // 100 ve 108'deki kill'ler tek bölüm, 300 ayrı; başta/sonda taşmaz.
        let w = kill_windows(&[300.0, 100.0, 108.0, 4.0, 598.0], 600.0);
        assert_eq!(w, vec![(0.0, 9.0), (90.0, 113.0), (290.0, 305.0), (588.0, 600.0)]);
        // Aradaki boşluk 3 sn'den azsa birleşir.
        assert_eq!(kill_windows(&[100.0, 117.0], 600.0), vec![(90.0, 122.0)]);
        assert_eq!(kill_windows(&[100.0, 119.0], 600.0).len(), 2);
    }

    #[test]
    fn only_own_kills_count() {
        let events = vec![
            kill(50.0),
            event(GameEventType::Death, 70.0),
            event(GameEventType::Assist, 80.0),
            event(GameEventType::DoubleKill, 50.0),
        ];
        assert_eq!(kill_times(&events), vec![50.0]);
    }

    #[test]
    fn keyframes_from_framecrc() {
        let crc = "#tb 0: 1/15360\n#media_type 0: video\n\
            0,       -512,          0,      256,     4573, 0xf7496f3b\n\
            0,       -256,        768,      256,     1370, 0x62c2ae58, F=0x0\n\
            0,      30208,      30720,      256,     5361, 0x79928a1f\n";
        let k = parse_keyframes(crc);
        assert_eq!(k.len(), 2);
        assert_eq!(k[1], Keyframe { pts: 2.0, dts: 30208.0 / 15360.0 });
    }

    #[test]
    fn cuts_snap_to_keyframes() {
        let kf: Vec<Keyframe> = (0..20)
            .map(|i| Keyframe { pts: i as f64 * 2.0, dts: i as f64 * 2.0 - 0.03125 })
            .collect();
        let cuts = plan_cuts(&[(5.0, 9.0), (10.5, 13.0), (33.0, 39.5)], &kf, 39.9);
        assert_eq!(
            cuts,
            vec![
                // 5–9 → 4–10, 10.5–13 → 10–14: değdikleri için birleşir
                Cut { start: 4.0, end: 14.0, end_dts: Some(13.96875) },
                // Son anahtar kareden sonrası videonun sonuna kadar
                Cut { start: 32.0, end: 39.9, end_dts: None },
            ]
        );
        let list = concat_list(r"C:\Kayıtlar\Ahri's game.mp4", &cuts);
        assert_eq!(
            list,
            "ffconcat version 1.0\n\
             file 'C:/Kayıtlar/Ahri'\\''s game.mp4'\ninpoint 4.000000\noutpoint 13.967750\nduration 10.000000\n\
             file 'C:/Kayıtlar/Ahri'\\''s game.mp4'\ninpoint 32.000000\n"
        );
    }

    #[test]
    fn events_move_to_the_short_video() {
        let cuts = [
            Cut { start: 90.0, end: 114.0, end_dts: Some(113.96) },
            Cut { start: 290.0, end: 306.0, end_dts: Some(305.96) },
        ];
        let segs = segments_for(&cuts, 0.25, Some(90.0));
        assert_eq!(segs[1].start, 24.25);
        assert_eq!(segs[1].game_time, Some(380.0));
        assert_eq!(remap(100.0, &segs), Some(10.25));
        assert_eq!(remap(300.0, &segs), Some(34.25));
        // Bölümlerin dışında kalan olaylar (ör. bir ölüm) yeni videoda yok.
        assert_eq!(remap(200.0, &segs), None);
        assert_eq!(game_offset(&[kill(10.0), kill(20.0)]), Some(90.0));
    }

    /// Gerçek FFmpeg ile: B-kareli, iki ses izli bir kayıt kill bölümlerine
    /// indirilir; görüntü hatasız çözülür, izler ve adları korunur.
    #[test]
    fn cuts_a_real_recording() {
        let Some(ffmpeg) = test_ffmpeg() else {
            eprintln!("bin/ffmpeg.exe yok; test atlandı");
            return;
        };
        let dir = std::env::temp_dir().join("playish_kill_cut_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("Ahri'nin maçı.mp4");
        let made = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error"])
            .args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=60:d=60"])
            .args(["-f", "lavfi", "-i", "sine=f=300:d=60"])
            .args(["-f", "lavfi", "-i", "sine=f=500:d=60"])
            .args(["-map", "0:v", "-map", "1:a", "-map", "2:a"])
            .args(["-c:v", "libx264", "-bf", "2", "-g", "120", "-c:a", "aac"])
            .args(["-metadata:s:a:0", "handler_name=playish:mix|Karışık"])
            .args(["-metadata:s:a:1", "handler_name=playish:game|Oyun", "-disposition:a:1", "0"])
            .arg("-y")
            .arg(&video)
            .status()
            .unwrap();
        assert!(made.success());

        // 15 ve 22'deki kill'ler tek bölüm (5–27 → 4–28), 50'deki ayrı (40–55 → 40–56).
        let events = vec![kill(15.0), kill(22.0), event(GameEventType::Death, 33.0), kill(50.0)];
        let path = video.to_string_lossy().to_string();
        let cut = tauri::async_runtime::block_on(cut_to_kills(&ffmpeg, &path, &events, 60.0))
            .unwrap();
        assert_eq!(cut.segments.len(), 2);
        assert_eq!(cut.segments[0].source_start, 4.0);
        assert_eq!(cut.segments[1].source_start, 40.0);
        assert!((cut.duration - 40.0).abs() < 0.15, "süre {}", cut.duration);

        let probe = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-i"])
            .arg(&video)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&probe.stderr);
        let tracks: Vec<String> = crate::audio_graph::parse_tracks(&info)
            .into_iter()
            .map(|t| t.map(|t| t.key).unwrap_or_default())
            .collect();
        assert_eq!(tracks, vec!["mix", "game"]);
        assert_eq!(info.matches("(default)").count(), 2, "görüntü + karışım varsayılan");

        // Bölüm geçişlerinde bozuk ya da çift kare yok.
        let decode = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-v", "error", "-i"])
            .arg(&video)
            .args(["-map", "0", "-f", "null", "-"])
            .output()
            .unwrap();
        assert!(decode.status.success());
        assert_eq!(String::from_utf8_lossy(&decode.stderr).trim(), "");
        assert!(!dir.join("Ahri'nin maçı.mp4.kills.tmp").exists());
        assert!(!dir.join("Ahri'nin maçı.mp4.kills.ffconcat").exists());
    }
}
