use crate::models::*;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Game Watcher Daemon
///
/// LoL Live Client Data API'yi (127.0.0.1:2999), LCU gameflow oturumunu,
/// RiotWindowClass penceresini, kayıt sırasında bağlanan League of Legends.exe
/// PID'ini ve güncel r3dlog dosyasını birlikte izler.
///
/// Maç başladığında GPU donanım hızlandırmalı FFmpeg kayıt sürecini başlatır.
/// Maç bittiğinde güvenilir bir sonlandırma sinyali yakalanır yakalanmaz
/// kaydı finalize eder; özet kliplerini üretir ve SQLite + JSON'a kaydeder.
pub struct GameWatcher {
    pub state: Arc<Mutex<WatcherState>>,
    pub events: Arc<Mutex<Vec<GameEvent>>>,
    pub active_player_name: Arc<Mutex<Option<String>>>,
    pub recording_start_time: Arc<Mutex<Option<f64>>>,
    pub audio_settings: Arc<Mutex<crate::audio::AudioSettings>>,
    pub db: Arc<crate::db::Database>,
    pub recording_mode: Arc<Mutex<RecordingMode>>,
    pub video_settings: Arc<Mutex<crate::settings::VideoSettings>>,
    match_meta: Arc<Mutex<MatchMeta>>,
    audio_sessions: Arc<Mutex<Vec<crate::audio::AudioCaptureSession>>>,
    ffmpeg_process: Arc<Mutex<Option<tokio::process::Child>>>,
    last_processed_event_id: Arc<Mutex<u32>>,
    last_ult_on_cooldown: Arc<Mutex<bool>>,
    last_r_level: Arc<Mutex<u32>>,
    event_counter: Arc<Mutex<u32>>,
    video_path: Arc<Mutex<Option<String>>>,
    recordings_dir: String,
    /// Günlük dosyaları (watcher.log, ffmpeg_latest.log); kayıt klasörü dışında.
    log_dir: String,
    game_end_detected: Arc<Mutex<bool>>,
    event_dedup_set: Arc<Mutex<HashSet<String>>>,
    player_kills_history: Arc<Mutex<Vec<f64>>>,
    pub game_pid: Arc<Mutex<Option<u32>>>,
    /// Kaydı biten (veya manuel durdurulan) maçın PID'i. Bu oyun süreci
    /// kapanana kadar aynı maç için yeniden kayıt başlatılmaz.
    ended_game_pid: Arc<Mutex<Option<u32>>>,
    block_restart: AtomicBool,
    /// Arayüzden başlatılan test kaydı: maç sonu katmanları uygulanmaz.
    manual_recording: AtomicBool,
    /// start_recording() çalışırken true: FFmpeg henüz açılmadı (birkaç saniye sürebilir).
    starting: AtomicBool,
    /// Ses çalan her uygulamayı ayrı ize kaydeden yardımcı (kayıt sırasında).
    app_tracks: Arc<Mutex<Option<crate::app_tracks::AppTrackRecorder>>>,
    /// (ayar anahtarı, sıradaki kayıt yolunun sırası). Açılamayan yollar atlanır.
    capture_plan: Arc<Mutex<(String, usize)>>,
    capture_plan_count: std::sync::atomic::AtomicUsize,
    capture_restarts: std::sync::atomic::AtomicU32,
    ffmpeg_started_at: Arc<Mutex<Option<std::time::Instant>>>,
    gpu_logged: AtomicBool,
    /// Bu kayıt "yalnızca kill'ler" modunda mı (kayıt başlarken ayardan alınır).
    kills_only: AtomicBool,
    /// Son kaydın sonucu için "Kayıt tamamlandı" bildiriminde gösterilecek not.
    pub finish_note: Arc<Mutex<Option<String>>>,
    /// Kayıt mikrofonla dondu: bu maç mikrofonsuz kaydedilir.
    skip_mic: AtomicBool,
    /// Bir sonraki açılış denemesi sıradaki yola geçmeden aynı yolla yapılır.
    retry_same_plan: AtomicBool,
}

/// Bir kayıt yolu: hangi kodlayıcı, kareler nereden ve nasıl alınıyor.
/// Bir yol bu bilgisayarda açılamazsa sıradaki denenir (bkz. `capture_plans`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct CapturePlan {
    encoder: crate::encoder::EncoderType,
    /// Kareler ekran kartında kalır (ddagrab → donanım kodlayıcı).
    gpu_frames: bool,
    /// Desktop Duplication yerine GDI ile ekran yakalama (en uyumlu, en yavaş).
    gdigrab: bool,
}

impl CapturePlan {
    fn describe(&self) -> String {
        let backend = if self.gdigrab {
            "gdigrab"
        } else if self.gpu_frames {
            "ddagrab (kareler GPU'da)"
        } else {
            "ddagrab (kareler belleğe indirilir)"
        };
        format!("Capture backend: {} | Encoder: {:?}", backend, self.encoder)
    }
}

/// En hızlıdan en uyumluya doğru denenecek kayıt yolları.
fn capture_plans(preferred: crate::encoder::EncoderType, wants_scaling: bool) -> Vec<CapturePlan> {
    use crate::encoder::{EncoderManager, EncoderType};

    let mut plans = Vec::new();
    if preferred == EncoderType::Qsv {
        // Intel: kareleri belleğe indiren yol önce. GPU'da tutan yol
        // (hwmap → scale_qsv) Arc B580'de ilk kareden sonra donup kaldı;
        // yalnızca yedek olarak denenir.
        plans.push(CapturePlan { encoder: preferred, gpu_frames: false, gdigrab: false });
        plans.push(CapturePlan { encoder: preferred, gpu_frames: true, gdigrab: false });
    } else if preferred != EncoderType::Software {
        if EncoderManager::accepts_gpu_frames(preferred) && !wants_scaling {
            plans.push(CapturePlan { encoder: preferred, gpu_frames: true, gdigrab: false });
        }
        plans.push(CapturePlan { encoder: preferred, gpu_frames: false, gdigrab: false });
    }
    plans.push(CapturePlan { encoder: EncoderType::Software, gpu_frames: false, gdigrab: false });
    plans.push(CapturePlan { encoder: EncoderType::Software, gpu_frames: false, gdigrab: true });
    plans
}

/// Kayıt yolunun video filtre zinciri (`[v]` çıkışlı). `gdigrab_input`: GDI
/// yakalamada ekran girişinin sırası (ses girişlerinden sonra gelir).
fn video_filter_chain(
    plan: &CapturePlan,
    fps: u32,
    cursor: bool,
    target_height: Option<u32>,
    gdigrab_input: usize,
) -> String {
    use crate::encoder::EncoderType;
    let scale_step = target_height.map(|height| format!("scale=-2:{}:flags=bicubic", height));

    let mut chain = if plan.gdigrab {
        // GDI ile yakalanan kareler girişten gelir ve duvar saatiyle damgalıdır.
        let mut steps: Vec<String> = scale_step.into_iter().collect();
        steps.push("format=yuv420p".to_string());
        format!("[{}:v]{}", gdigrab_input, steps.join(","))
    } else {
        // ddagrab kareleri ilk kareden itibaren düzgün aralıklarla damgalar;
        // RTCSTART (ilk karenin duvar saati) eklenerek ses ile aynı saate taşınır.
        let mut chain = format!(
            "ddagrab=0:framerate={}:draw_mouse={},setpts=PTS-STARTPTS+RTCSTART/(TB*1000000)",
            fps,
            if cursor { 1 } else { 0 }
        );
        if plan.gpu_frames && plan.encoder == EncoderType::Qsv {
            // Intel: D3D11 kareleri Quick Sync'e eşlenir; RGB→NV12 dönüşümü ve
            // ölçekleme de GPU'da yapılır, kareler belleğe hiç inmez (iGPU'da
            // bellek bant genişliği işlemciyle ortak olduğundan önemli).
            chain.push_str(",hwmap=derive_device=qsv,format=qsv,scale_qsv=");
            if let Some(height) = target_height {
                chain.push_str(&format!("w=-1:h={}:", height));
            }
            chain.push_str("format=nv12");
        } else if !plan.gpu_frames {
            // Kareler GPU'da kalamıyorsa belleğe indirilir.
            chain.push_str(",hwdownload,format=bgra");
            if let Some(scale) = scale_step {
                chain.push(',');
                chain.push_str(&scale);
            }
            chain.push_str(if plan.encoder == EncoderType::Qsv {
                ",format=nv12"
            } else {
                ",format=yuv420p"
            });
        }
        chain
    };
    // Kodlayıcı RGB'yi BT.601 sınırlı aralığa çevirir; dosya etiketleri de
    // aynı olmalı, yoksa oynatıcılar renkleri yanlış yorumlar.
    chain.push_str(",setparams=range=tv:colorspace=bt470bg[v]");
    chain
}

/// Mikrofon bu süre içinde hiç veri vermezse günlüğe yazılır.
const MIC_SILENCE_CHECK_SECS: u64 = 5;
/// FFmpeg bu süreden kısa çalışıp kapanırsa kayıt yolu açılamamış sayılır.
const STARTUP_FAILURE_SECS: f64 = 15.0;
/// Bu kadar çalıştığı hâlde neredeyse hiç kare yazmayan FFmpeg donmuş sayılır
/// (kapanmadığı için yoksa yedek yola hiç geçilmezdi).
const STALL_CHECK_SECS: f64 = 8.0;

/// FFmpeg ilerleme satırlarındaki son `frame=` değeri.
fn last_frame_count(log: &str) -> Option<u64> {
    let at = log.rfind("frame=")?;
    log[at + 6..]
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}
/// Bir maç içinde, çalışırken kopan kayıt en fazla bu kadar kez yeniden başlatılır.
const MAX_MIDGAME_RESTARTS: u32 = 3;

/// Maç boyunca Live Client API'den toplanan özet bilgiler.
#[derive(Clone, Debug, Default)]
struct MatchMeta {
    creep_score: Option<u32>,
    position: Option<String>,
    game_mode: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LolWindowInfo {
    pub exists: bool,
    pub visible: bool,
    pub pid: Option<u32>,
    pub title: String,
}

#[cfg(windows)]
pub fn inspect_lol_game_window() -> LolWindowInfo {
    extern "system" {
        fn FindWindowA(
            lp_class_name: *const u8,
            lp_window_name: *const u8,
        ) -> *mut std::ffi::c_void;
        fn IsWindow(hwnd: *mut std::ffi::c_void) -> i32;
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, lpdw_process_id: *mut u32) -> u32;
        fn GetWindowTextA(hwnd: *mut std::ffi::c_void, lp_string: *mut u8, n_max_count: i32)
            -> i32;
    }

    unsafe {
        let class_name = b"RiotWindowClass\0";
        let hwnd = FindWindowA(class_name.as_ptr(), std::ptr::null());

        if hwnd.is_null() || IsWindow(hwnd) == 0 {
            LolWindowInfo {
                exists: false,
                visible: false,
                pid: None,
                title: String::new(),
            }
        } else {
            let visible = IsWindowVisible(hwnd) != 0;
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);

            let mut title_buf = [0u8; 256];
            let len = GetWindowTextA(hwnd, title_buf.as_mut_ptr(), 256);
            let title = if len > 0 {
                String::from_utf8_lossy(&title_buf[..len as usize]).to_string()
            } else {
                String::new()
            };

            LolWindowInfo {
                exists: true,
                visible,
                pid: if pid != 0 { Some(pid) } else { None },
                title,
            }
        }
    }
}

#[cfg(not(windows))]
pub fn inspect_lol_game_window() -> LolWindowInfo {
    LolWindowInfo {
        exists: false,
        visible: false,
        pid: None,
        title: String::new(),
    }
}

pub fn get_lol_window_status() -> (bool, bool) {
    let info = inspect_lol_game_window();
    (info.exists, info.visible)
}

pub fn is_lol_game_window_open() -> bool {
    let info = inspect_lol_game_window();
    info.exists && info.visible
}

#[cfg(windows)]
pub fn get_lol_process_id() -> Option<u32> {
    #[repr(C)]
    struct PROCESSENTRY32 {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [i8; 260],
    }

    extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut std::ffi::c_void;
        fn Process32First(h_snapshot: *mut std::ffi::c_void, lppe: *mut PROCESSENTRY32) -> i32;
        fn Process32Next(h_snapshot: *mut std::ffi::c_void, lppe: *mut PROCESSENTRY32) -> i32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    unsafe {
        let snap = CreateToolhelp32Snapshot(0x00000002, 0); // TH32CS_SNAPPROCESS
        if snap.is_null() || snap as isize == -1 {
            return None;
        }

        let mut entry: PROCESSENTRY32 = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<PROCESSENTRY32>() as u32;

        let mut pid = None;
        if Process32First(snap, &mut entry) != 0 {
            loop {
                let name = std::ffi::CStr::from_ptr(entry.sz_exe_file.as_ptr());
                if let Ok(name_str) = name.to_str() {
                    if name_str.eq_ignore_ascii_case("League of Legends.exe") {
                        pid = Some(entry.th32_process_id);
                        break;
                    }
                }

                if Process32Next(snap, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snap);
        pid
    }
}

#[cfg(not(windows))]
pub fn get_lol_process_id() -> Option<u32> {
    None
}

#[cfg(windows)]
pub fn is_process_alive_by_pid(pid: u32) -> bool {
    extern "system" {
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(h_handle: *mut std::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    const SYNCHRONIZE: u32 = 0x00100000;
    const WAIT_TIMEOUT: u32 = 0x00000102;

    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return false;
        }

        let wait_res = WaitForSingleObject(handle, 0);
        CloseHandle(handle);
        wait_res == WAIT_TIMEOUT
    }
}

#[cfg(not(windows))]
pub fn is_process_alive_by_pid(_pid: u32) -> bool {
    false
}

#[cfg(windows)]
pub fn is_lol_process_running() -> bool {
    get_lol_process_id().is_some()
}

#[cfg(not(windows))]
pub fn is_lol_process_running() -> bool {
    false
}

pub fn is_lol_active() -> bool {
    let (is_win, is_vis) = get_lol_window_status();
    is_win && is_vis
}

fn current_unix_seconds() -> Option<f64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

/// FFmpeg stderr çıktısındaki "Duration: HH:MM:SS.xx" satırını saniyeye çevirir.
pub fn parse_ffmpeg_duration(stderr: &str) -> Option<f64> {
    let rest = stderr.split("Duration: ").nth(1)?;
    let stamp = rest.split(',').next()?.trim();
    let mut parts = stamp.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

/// Görüntü akışının dosya başlangıcına göre kaç saniye geç başladığını
/// FFmpeg'in `-i` çıktısından okur ("... start: 0.000000" ve video satırındaki
/// "start 1.523000").
pub fn parse_video_lead(stderr: &str) -> f64 {
    let number = |text: &str| -> Option<f64> {
        let end = text
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(text.len());
        text[..end].parse().ok()
    };

    let format_start = stderr
        .lines()
        .find(|l| l.contains("Duration: "))
        .and_then(|l| l.split("start: ").nth(1))
        .and_then(number)
        .unwrap_or(0.0);

    // Akış başlangıcı dosya başlangıcıyla aynıysa FFmpeg satıra yazmaz.
    let video_start = stderr
        .lines()
        .find(|l| l.contains("Video:"))
        .and_then(|l| l.split(", start ").nth(1))
        .and_then(number)
        .unwrap_or(format_start);

    (video_start - format_start).max(0.0)
}

/// Remux argümanları: ana kayıt (tüm izleriyle) + uygulama izleri, kopyalanarak.
/// Uygulama izleri ana kayıtla aynı zaman eksenindedir (`ts_ref`'ten başlar);
/// ikisinden de aynı `lead` kesilir.
pub fn remux_args(
    video_path: &str,
    lead: f64,
    existing_audio: usize,
    stems: &[crate::app_tracks::StemFile],
    out_path: &str,
) -> Vec<String> {
    let mut args: Vec<String> = vec!["-hide_banner".into()];
    let ss = format!("{:.6}", lead);
    args.extend(["-ss".into(), ss.clone(), "-i".into(), video_path.into()]);
    for stem in stems {
        args.extend([
            "-ss".into(),
            ss.clone(),
            "-i".into(),
            stem.path.to_string_lossy().to_string(),
        ]);
    }
    // Tüm izler korunur; -map olmadan FFmpeg yalnızca ilk ses izini alır.
    args.extend(["-map".into(), "0".into()]);
    for (i, stem) in stems.iter().enumerate() {
        let out_index = existing_audio + i;
        args.extend(["-map".into(), format!("{}:a:0", i + 1)]);
        args.extend([
            format!("-metadata:s:a:{}", out_index),
            format!(
                "handler_name={}",
                crate::audio_graph::handler_for(&stem.key, &stem.title)
            ),
            // Yalnızca karışım varsayılan iz kalsın; diğer oynatıcılar onu çalar.
            format!("-disposition:a:{}", out_index),
            "0".into(),
        ]);
    }
    args.extend(
        ["-c", "copy", "-f", "mp4", "-y"]
            .into_iter()
            .map(String::from),
    );
    args.push(out_path.into());
    args
}

/// Riot Games GameLogs klasöründeki en son r3dlog dosyasından oyunun bitip
/// bitmediğini kontrol eder.
///
/// `recording_start_epoch` verildiğinde, kayıt başlamadan önce değişmiş eski
/// logların GAME_COMPLETED satırlarının yanlış pozitif üretmesi engellenir.
pub fn check_game_log_ended_since(recording_start_epoch: Option<f64>) -> bool {
    let candidate_dirs = [
        r"C:\Riot Games\League of Legends\Logs\GameLogs",
        r"D:\Riot Games\League of Legends\Logs\GameLogs",
        r"E:\Riot Games\League of Legends\Logs\GameLogs",
        r"C:\Program Files\Riot Games\League of Legends\Logs\GameLogs",
        r"C:\Program Files (x86)\Riot Games\League of Legends\Logs\GameLogs",
    ];

    for dir in candidate_dirs {
        let p = Path::new(dir);
        if !p.exists() {
            continue;
        }

        let mut dirs: Vec<_> = match std::fs::read_dir(p) {
            Ok(entries) => entries.flatten().filter(|e| e.path().is_dir()).collect(),
            Err(_) => continue,
        };

        dirs.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());

        let Some(newest) = dirs.last() else {
            continue;
        };

        if let Ok(files) = std::fs::read_dir(newest.path()) {
            for f in files.flatten() {
                let path = f.path();
                if path.extension().and_then(|e| e.to_str()) != Some("txt")
                    || !path.to_string_lossy().contains("r3dlog")
                {
                    continue;
                }

                // Eski bir maçın logunu okumayı engelle.
                if let Some(start_epoch) = recording_start_epoch {
                    if let Ok(metadata) = std::fs::metadata(&path) {
                        if let Ok(modified) = metadata.modified() {
                            if let Ok(modified_epoch) = modified.duration_since(UNIX_EPOCH) {
                                if modified_epoch.as_secs_f64() + 2.0 < start_epoch {
                                    continue;
                                }
                            }
                        }
                    }
                }

                if let Ok(file) = std::fs::File::open(&path) {
                    use std::io::{Read, Seek, SeekFrom};
                    let mut file = file;
                    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                    let start = len.saturating_sub(4096);

                    if file.seek(SeekFrom::Start(start)).is_ok() {
                        let mut buf = Vec::new();
                        if file.read_to_end(&mut buf).is_ok() {
                            let text = String::from_utf8_lossy(&buf);

                            if text.contains("GAMEFLOW_EVENT.GAME_COMPLETED")
                                || text.contains("Exiting Application")
                                || text.contains("Destroying the renderer")
                                || text.contains("r3dRenderLayer::Close")
                            {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }

    false
}

/// Backwards-compatible wrapper.
pub fn check_game_log_ended() -> bool {
    check_game_log_ended_since(None)
}

#[derive(Clone, Debug)]
pub struct LcuAuth {
    pub port: u16,
    pub auth_header: String,
}

pub fn get_lcu_auth() -> Option<LcuAuth> {
    let candidate_paths = [
        r"C:\Riot Games\League of Legends\lockfile",
        r"D:\Riot Games\League of Legends\lockfile",
        r"E:\Riot Games\League of Legends\lockfile",
        r"C:\Program Files\Riot Games\League of Legends\lockfile",
        r"C:\Program Files (x86)\Riot Games\League of Legends\lockfile",
    ];

    for path in candidate_paths {
        if let Ok(content) = std::fs::read_to_string(path) {
            let parts: Vec<&str> = content.split(':').collect();
            if parts.len() >= 4 {
                if let Ok(port) = parts[2].parse::<u16>() {
                    let token = parts[3];
                    let pair = format!("riot:{}", token);
                    let encoded = base64_encode(pair.as_bytes());
                    return Some(LcuAuth {
                        port,
                        auth_header: format!("Basic {}", encoded),
                    });
                }
            }
        }
    }

    None
}

fn base64_encode(data: &[u8]) -> String {
    const CHARSET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut result = String::with_capacity((data.len() + 2) / 3 * 4);

    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };

        result.push(CHARSET[(b0 >> 2) as usize] as char);
        result.push(CHARSET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            result.push(CHARSET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            result.push('=');
        }
        if chunk.len() > 2 {
            result.push(CHARSET[(b2 & 0x3f) as usize] as char);
        } else {
            result.push('=');
        }
    }

    result
}

/// LCU Gameflow durumunu hem doğrudan gameflow-phase endpointinden hem de
/// session endpointinden çeker.
///
/// None döndürmesi "oyun devam ediyor" anlamına gelmez; yalnızca LCU'nun bu
/// turda güvenilir bir phase veremediğini ifade eder. Bu nedenle caller,
/// None durumunu birkaç ardışık polling turuyla değerlendirmelidir.
pub async fn get_lcu_gameflow_phase(client: &reqwest::Client) -> Option<String> {
    let auth = get_lcu_auth()?;

    // 1. Doğrudan gameflow-phase endpoint'i.
    let phase_url = format!(
        "https://127.0.0.1:{}/lol-gameflow/v1/gameflow-phase",
        auth.port
    );

    if let Ok(resp) = client
        .get(&phase_url)
        .header("Authorization", &auth.auth_header)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                let trimmed = text.trim().trim_matches('"');
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }

    // 2. Yedek session endpoint'i.
    let session_url = format!("https://127.0.0.1:{}/lol-gameflow/v1/session", auth.port);

    if let Ok(resp) = client
        .get(&session_url)
        .header("Authorization", &auth.auth_header)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if let Some(phase) = val.get("phase").and_then(|p| p.as_str()) {
                    return Some(phase.to_string());
                }
            }
        } else if resp.status().as_u16() == 404 {
            // 404: aktif gameflow session yok.
            return Some("None".to_string());
        }
    }

    None
}

impl GameWatcher {
    pub fn append_log(log_dir: &str, msg: &str) {
        let log_path = format!("{}/watcher.log", log_dir);
        crate::diag::rotate_if_large(Path::new(&log_path), crate::diag::MAX_LOG_BYTES);
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let line = format!("[{}] {}\n", time, msg);

        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }

        println!("{}", msg);
    }

    pub fn new(
        recordings_dir: String,
        audio_settings: Arc<Mutex<crate::audio::AudioSettings>>,
        db: Arc<crate::db::Database>,
        recording_mode: Arc<Mutex<RecordingMode>>,
        video_settings: Arc<Mutex<crate::settings::VideoSettings>>,
    ) -> Self {
        let watcher = Self {
            state: Arc::new(Mutex::new(WatcherState {
                status: WatcherStatus::Idle,
                game_time: 0.0,
                event_count: 0,
                active_player: None,
            })),
            events: Arc::new(Mutex::new(Vec::new())),
            active_player_name: Arc::new(Mutex::new(None)),
            recording_start_time: Arc::new(Mutex::new(None)),
            audio_settings,
            db,
            recording_mode,
            video_settings,
            match_meta: Arc::new(Mutex::new(MatchMeta::default())),
            audio_sessions: Arc::new(Mutex::new(Vec::new())),
            ffmpeg_process: Arc::new(Mutex::new(None)),
            last_processed_event_id: Arc::new(Mutex::new(0)),
            last_ult_on_cooldown: Arc::new(Mutex::new(false)),
            last_r_level: Arc::new(Mutex::new(0)),
            event_counter: Arc::new(Mutex::new(0)),
            video_path: Arc::new(Mutex::new(None)),
            recordings_dir,
            log_dir: crate::paths::logs_dir().to_string_lossy().to_string(),
            game_end_detected: Arc::new(Mutex::new(false)),
            event_dedup_set: Arc::new(Mutex::new(HashSet::new())),
            player_kills_history: Arc::new(Mutex::new(Vec::new())),
            game_pid: Arc::new(Mutex::new(None)),
            ended_game_pid: Arc::new(Mutex::new(None)),
            block_restart: AtomicBool::new(false),
            manual_recording: AtomicBool::new(false),
            starting: AtomicBool::new(false),
            app_tracks: Arc::new(Mutex::new(None)),
            capture_plan: Arc::new(Mutex::new((String::new(), 0))),
            capture_plan_count: std::sync::atomic::AtomicUsize::new(0),
            capture_restarts: std::sync::atomic::AtomicU32::new(0),
            ffmpeg_started_at: Arc::new(Mutex::new(None)),
            gpu_logged: AtomicBool::new(false),
            kills_only: AtomicBool::new(false),
            finish_note: Arc::new(Mutex::new(None)),
            skip_mic: AtomicBool::new(false),
            retry_same_plan: AtomicBool::new(false),
        };

        // Kaza kurtarma ve yetim dosya indeksleme.
        watcher.run_crash_recovery();

        watcher
    }

    /// O an yazılmakta olan kayıt dosyası (varsa).
    pub async fn current_video_path(&self) -> Option<String> {
        self.video_path.lock().await.clone()
    }

    /// Kaza kurtarma ve yetim dosya denetimi.
    pub fn run_crash_recovery(&self) {
        let dir = Path::new(&self.recordings_dir);

        if !dir.exists() {
            let _ = std::fs::create_dir_all(dir);
            return;
        }

        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();

                if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                    if ext.eq_ignore_ascii_case("tmp") {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }

                    if ext.eq_ignore_ascii_case("mp4") {
                        if let Ok(metadata) = std::fs::metadata(&path) {
                            if metadata.len() == 0 {
                                let _ = std::fs::remove_file(&path);
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // Çökme sonrası kalan geçici uygulama izleri (videoya eklenemedi).
        let _ = std::fs::remove_dir_all(crate::paths::recording_stems_dir());
        self.db.sync_json_directory(&crate::paths::matches_dir().to_string_lossy());
    }

    /// Ana yoklama döngüsü.
    ///
    /// Kayıt sırasında sonlandırma sinyallerini API'den bağımsız olarak da takip
    /// eder. Bu özellikle Practice Tool / Training Mode + End Game / Alt+F4
    /// senaryolarındaki kısa LCU/API geçişlerini yakalamak için önemlidir.
    pub async fn start_polling(&self) {
        Self::append_log(&self.log_dir, &format!(
            "🚀 Game Watcher Daemon başlatıldı. playish.co v{}",
            env!("CARGO_PKG_VERSION")
        ));
        self.log_gpus_once();

        let client = match reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .connect_timeout(tokio::time::Duration::from_millis(600))
            .timeout(tokio::time::Duration::from_millis(1000))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                Self::append_log(&self.log_dir,
                    &format!("HTTP istemcisi oluşturulamadı: {}", e),
                );
                return;
            }
        };

        // API kesintileri için ardışık hata sayısı.
        let mut consecutive_api_misses: u32 = 0;

        // RiotWindowClass geçici kaybolabilir; 2 ardışık tur bekle.
        let mut consecutive_window_misses: u32 = 0;

        // LCU terminal fazı birkaç ardışık tur görülünce finalize et.
        let mut consecutive_lcu_terminal: u32 = 0;

        // LCU okunamaması tek başına maç sonu değildir. Ancak diğer sinyallerle
        // birlikte debug edilebilmesi için sayacını tut.
        let mut consecutive_lcu_misses: u32 = 0;

        // Debug için durum değişince log at.
        let mut last_watchdog_signature = String::new();
        // API sonrası imza ayrı tutulur: ikisi tek değişkende tutulunca her turda
        // birbirinden farklı çıkıp her turda iki satır yazılıyordu.
        let mut last_post_signature = String::new();

        loop {
            let (was_recording, has_ffmpeg) = {
                let state = self.state.lock().await;
                let rec = state.status == WatcherStatus::Recording;
                let ffmpeg = self.ffmpeg_process.lock().await.is_some();
                (rec, ffmpeg)
            };

            let is_actively_recording = was_recording || has_ffmpeg;

            // Her tur yeni snapshot değerleriyle başla.
            let mut window_info = LolWindowInfo {
                exists: false,
                visible: false,
                pid: None,
                title: String::new(),
            };
            let mut tracked_pid: Option<u32> = None;
            let mut pid_alive: Option<bool> = None;
            let mut lcu_phase: Option<String> = None;
            let mut api_debug_status = "not-polled".to_string();

            if is_actively_recording {
                // ------------------------------------------------------------
                // 0. FFmpeg süreç sağlık kontrolü
                // ------------------------------------------------------------
                let mut ffmpeg_crashed = false;
                {
                    let mut proc_lock = self.ffmpeg_process.lock().await;
                    if let Some(ref mut child) = *proc_lock {
                        if let Ok(Some(status)) = child.try_wait() {
                            Self::append_log(&self.log_dir,
                                &format!(
                                    "⚠️ [Watchdog - FFmpeg] FFmpeg beklenmedik şekilde sonlandı: {}",
                                    status
                                ),
                            );
                            ffmpeg_crashed = true;
                        }
                    }
                }

                // Açılmış ama kare üretmeyen kayıt: kapatılıp sıradaki yola geçilir.
                // Donma tüm yollarda aynı görüldü (Intel + 192 kHz mikrofon); önce
                // aynı yol mikrofonsuz denenir, o da donarsa sıradaki yola geçilir.
                if !ffmpeg_crashed && self.capture_stalled().await {
                    let mic_on = self.audio_settings.lock().await.record_microphone;
                    if mic_on && !self.skip_mic.swap(true, Ordering::SeqCst) {
                        Self::append_log(&self.log_dir,
                            "🎙️ Aynı kayıt yolu mikrofonsuz yeniden denenecek.",
                        );
                        self.retry_same_plan.store(true, Ordering::SeqCst);
                    }
                    let mut proc_lock = self.ffmpeg_process.lock().await;
                    if let Some(ref mut child) = *proc_lock {
                        let _ = child.start_kill();
                        let _ = tokio::time::timeout(
                            tokio::time::Duration::from_secs(3),
                            child.wait(),
                        )
                        .await;
                    }
                    ffmpeg_crashed = true;
                }

                if ffmpeg_crashed {
                    self.handle_ffmpeg_exit().await;
                    consecutive_api_misses = 0;
                    consecutive_window_misses = 0;
                    consecutive_lcu_terminal = 0;
                    consecutive_lcu_misses = 0;
                    tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                    continue;
                }

                // Manuel test kaydını yalnızca kullanıcı durdurur.
                if self.manual_recording.load(Ordering::SeqCst) {
                    tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                    continue;
                }

                // ------------------------------------------------------------
                // 1. Katman: Win32 RiotWindowClass Pencere Denetimi
                // ------------------------------------------------------------
                window_info = inspect_lol_game_window();

                if !window_info.exists {
                    consecutive_window_misses += 1;
                    Self::append_log(&self.log_dir,
                        &format!(
                            "⚠️ [Katman 1 - Pencere] RiotWindowClass bulunamadı (miss: {}, visible: {}, title: '{}')",
                            consecutive_window_misses,
                            window_info.visible,
                            window_info.title
                        ),
                    );

                    if consecutive_window_misses >= 2 {
                        Self::append_log(&self.log_dir,
                            "🏁 [Katman 1 - Pencere] RiotWindowClass 2 ardışık polling turunda kapalı. Kayıt derhal sonlandırılıyor...",
                        );
                        self.finalize_recording().await;
                        consecutive_api_misses = 0;
                        consecutive_window_misses = 0;
                        consecutive_lcu_terminal = 0;
                        consecutive_lcu_misses = 0;
                        tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                        continue;
                    }
                } else {
                    if consecutive_window_misses > 0 {
                        Self::append_log(&self.log_dir,
                            &format!(
                                "✅ [Katman 1 - Pencere] RiotWindowClass yeniden bulundu. pid={:?}, visible={}, title='{}'",
                                window_info.pid,
                                window_info.visible,
                                window_info.title
                            ),
                        );
                    }
                    consecutive_window_misses = 0;
                }

                // ------------------------------------------------------------
                // 2. Katman: Kayıt başlangıcında bağlanan League of Legends.exe PID
                // ------------------------------------------------------------
                tracked_pid = *self.game_pid.lock().await;

                if let Some(pid) = tracked_pid {
                    let alive = is_process_alive_by_pid(pid);
                    pid_alive = Some(alive);

                    if !alive {
                        Self::append_log(&self.log_dir,
                            &format!(
                                "🏁 [Katman 2 - Kernel] Kayıtla bağlanan League of Legends.exe PID {} kapandı. Kayıt derhal sonlandırılıyor...",
                                pid
                            ),
                        );
                        self.finalize_recording().await;
                        consecutive_api_misses = 0;
                        consecutive_window_misses = 0;
                        consecutive_lcu_terminal = 0;
                        consecutive_lcu_misses = 0;
                        tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                        continue;
                    }
                } else if let Some(pid) = window_info.pid.or_else(get_lol_process_id) {
                    *self.game_pid.lock().await = Some(pid);
                    tracked_pid = Some(pid);
                    pid_alive = Some(is_process_alive_by_pid(pid));
                    Self::append_log(&self.log_dir,
                        &format!(
                            "🔗 [Katman 2 - Kernel] League of Legends.exe PID bağlandı: {}",
                            pid
                        ),
                    );
                } else {
                    pid_alive = Some(false);
                    Self::append_log(&self.log_dir,
                        "⚠️ [Katman 2 - Kernel] Aktif League of Legends.exe PID'i bulunamadı; LCU/API ve log katmanlarıyla izlemeye devam ediliyor.",
                    );
                }

                // ------------------------------------------------------------
                // 3. Katman: LCU Gameflow
                // ------------------------------------------------------------
                let lcu_result = tokio::time::timeout(
                    tokio::time::Duration::from_millis(600),
                    get_lcu_gameflow_phase(&client),
                )
                .await;

                match lcu_result {
                    Ok(Some(phase)) => {
                        lcu_phase = Some(phase.clone());
                        consecutive_lcu_misses = 0;

                        let active_phase =
                            matches!(phase.as_str(), "InProgress" | "GameStart" | "Reconnect");

                        if active_phase {
                            if consecutive_lcu_terminal > 0 {
                                Self::append_log(&self.log_dir,
                                    &format!(
                                        "✅ [Katman 3 - LCU] Gameflow yeniden aktif faza döndü: '{}'",
                                        phase
                                    ),
                                );
                            }
                            consecutive_lcu_terminal = 0;
                        } else {
                            consecutive_lcu_terminal += 1;
                            Self::append_log(&self.log_dir,
                                &format!(
                                    "⚠️ [Katman 3 - LCU] Terminal/aktif olmayan gameflow fazı: '{}' (terminal miss: {})",
                                    phase,
                                    consecutive_lcu_terminal
                                ),
                            );

                            if consecutive_lcu_terminal >= 2 {
                                Self::append_log(&self.log_dir,
                                    &format!(
                                        "🏁 [Katman 3 - LCU] Gameflow fazı '{}' 2 ardışık tur terminal kaldı. Kayıt derhal sonlandırılıyor...",
                                        phase
                                    ),
                                );
                                self.finalize_recording().await;
                                consecutive_api_misses = 0;
                                consecutive_window_misses = 0;
                                consecutive_lcu_terminal = 0;
                                consecutive_lcu_misses = 0;
                                tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                                continue;
                            }
                        }
                    }
                    Ok(None) => {
                        consecutive_lcu_misses += 1;
                        lcu_phase = None;

                        Self::append_log(&self.log_dir,
                            &format!(
                                "⚠️ [Katman 3 - LCU] Gameflow fazı alınamadı (miss: {}). Bu tek başına maç sonu kabul edilmiyor.",
                                consecutive_lcu_misses
                            ),
                        );

                        // LCU okunamıyorsa hemen finalize ETME.
                        // PID + window + r3dlog + API gibi diğer katmanlar devrede.
                    }
                    Err(_) => {
                        consecutive_lcu_misses += 1;
                        lcu_phase = None;

                        Self::append_log(&self.log_dir,
                            &format!(
                                "⚠️ [Katman 3 - LCU] Gameflow sorgusu timeout oldu (miss: {}). Bu tek başına maç sonu kabul edilmiyor.",
                                consecutive_lcu_misses
                            ),
                        );
                    }
                }

                // ------------------------------------------------------------
                // 4. Katman: r3dlog GAME_COMPLETED / renderer kapanışı
                // ------------------------------------------------------------
                let recording_start = *self.recording_start_time.lock().await;
                if check_game_log_ended_since(recording_start) {
                    Self::append_log(&self.log_dir,
                        "🏁 [Katman 4 - Log] Güncel r3dlog içinde GAME_COMPLETED / renderer kapanışı tespit edildi. Kayıt derhal sonlandırılıyor...",
                    );
                    self.finalize_recording().await;
                    consecutive_api_misses = 0;
                    consecutive_window_misses = 0;
                    consecutive_lcu_terminal = 0;
                    consecutive_lcu_misses = 0;
                    tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                    continue;
                }

                // ------------------------------------------------------------
                // Watchdog diagnostic log: sadece durum değiştiğinde
                // ------------------------------------------------------------
                let signature = format!(
                    "window_exists={} window_visible={} window_pid={:?} tracked_pid={:?} pid_alive={:?} lcu={:?} lcu_misses={} lcu_terminal={} window_misses={}",
                    window_info.exists,
                    window_info.visible,
                    window_info.pid,
                    tracked_pid,
                    pid_alive,
                    lcu_phase,
                    consecutive_lcu_misses,
                    consecutive_lcu_terminal,
                    consecutive_window_misses
                );

                if signature != last_watchdog_signature {
                    Self::append_log(&self.log_dir,
                        &format!("🔎 [Watchdog] {}", signature),
                    );
                    last_watchdog_signature = signature;
                }
            } else {
                // Kayıt yokken state sayaçlarını temiz tut.
                consecutive_window_misses = 0;
                consecutive_lcu_terminal = 0;
                consecutive_lcu_misses = 0;
                last_watchdog_signature.clear();
                last_post_signature.clear();
            }

            // ---------------------------------------------------------------
            // 5. Katman: LoL Live Client Data API
            // ---------------------------------------------------------------
            let poll_fut = client
                .get("https://127.0.0.1:2999/liveclientdata/allgamedata")
                .send();

            let result =
                tokio::time::timeout(tokio::time::Duration::from_millis(350), poll_fut).await;

            match result {
                Ok(Ok(response)) => {
                    api_debug_status = format!("HTTP {}", response.status().as_u16());

                    if response.status().is_success() {
                        consecutive_api_misses = 0;

                        match response.text().await {
                            Ok(text) => {
                                if let Ok(data) = serde_json::from_str::<LolAllGameData>(&text) {
                                    self.handle_game_data(&data).await;
                                } else if let Ok(val) =
                                    serde_json::from_str::<serde_json::Value>(&text)
                                {
                                    self.handle_fallback_json(&val).await;
                                } else if is_actively_recording {
                                    Self::append_log(&self.log_dir,
                                        "⚠️ [Katman 5 - API] HTTP başarılı ancak allgamedata JSON parse edilemedi.",
                                    );
                                }
                            }
                            Err(e) => {
                                Self::append_log(&self.log_dir,
                                    &format!("⚠️ [Katman 5 - API] Response body okunamadı: {}", e),
                                );
                            }
                        }
                    } else if is_actively_recording {
                        consecutive_api_misses += 1;

                        Self::append_log(&self.log_dir,
                            &format!(
                                "⚠️ [Katman 5 - API] HTTP {} (miss: {})",
                                response.status().as_u16(),
                                consecutive_api_misses
                            ),
                        );

                        // API iki tur yoksa VE pencere de artık aktif değilse finalize et.
                        if consecutive_api_misses >= 2 && !is_lol_active() {
                            Self::append_log(&self.log_dir,
                                "🏁 [Katman 5 - API] Port 2999 hata veriyor ve LoL oyun penceresi artık aktif değil. Kayıt sonlandırılıyor...",
                            );
                            self.finalize_recording().await;
                            consecutive_api_misses = 0;
                            consecutive_window_misses = 0;
                            consecutive_lcu_terminal = 0;
                            consecutive_lcu_misses = 0;
                            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                            continue;
                        }
                    } else {
                        consecutive_api_misses = 0;
                        let mut state = self.state.lock().await;
                        // Bu tur başladıktan sonra kayıt başlatılmış olabilir
                        // (manuel kayıt); o durumu ezme.
                        if matches!(state.status, WatcherStatus::Idle | WatcherStatus::Error(_)) {
                            state.status = WatcherStatus::WaitingForGame;
                            state.game_time = 0.0;
                        }
                    }
                }
                Ok(Err(error)) => {
                    api_debug_status = format!("ERR {}", error);
                    if is_actively_recording {
                        consecutive_api_misses += 1;

                        Self::append_log(&self.log_dir,
                            &format!(
                                "⚠️ [Katman 5 - API] Network/TCP hatası (miss: {}): {}",
                                consecutive_api_misses, error
                            ),
                        );

                        if consecutive_api_misses >= 2 && !is_lol_active() {
                            Self::append_log(&self.log_dir,
                                "🏁 [Katman 5 - API] Port 2999 erişilemiyor ve LoL oyun penceresi artık aktif değil. Kayıt sonlandırılıyor...",
                            );
                            self.finalize_recording().await;
                            consecutive_api_misses = 0;
                            consecutive_window_misses = 0;
                            consecutive_lcu_terminal = 0;
                            consecutive_lcu_misses = 0;
                            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                            continue;
                        }
                    } else {
                        consecutive_api_misses = 0;
                        self.release_restart_block_if_game_gone().await;
                        let mut state = self.state.lock().await;
                        // Bu tur başladıktan sonra kayıt başlatılmış olabilir
                        // (manuel kayıt); o durumu ezme.
                        if matches!(state.status, WatcherStatus::Idle | WatcherStatus::Error(_)) {
                            state.status = WatcherStatus::WaitingForGame;
                            state.game_time = 0.0;
                        }
                    }
                }
                Err(_) => {
                    api_debug_status = "TIMEOUT".to_string();

                    if is_actively_recording {
                        consecutive_api_misses += 1;

                        Self::append_log(&self.log_dir,
                            &format!(
                                "⚠️ [Katman 5 - API] Port 2999 timeout (miss: {})",
                                consecutive_api_misses
                            ),
                        );

                        if consecutive_api_misses >= 2 && !is_lol_active() {
                            Self::append_log(&self.log_dir,
                                "🏁 [Katman 5 - API] Port 2999 timeout + LoL oyun penceresi kapalı. Kayıt sonlandırılıyor...",
                            );
                            self.finalize_recording().await;
                            consecutive_api_misses = 0;
                            consecutive_window_misses = 0;
                            consecutive_lcu_terminal = 0;
                            consecutive_lcu_misses = 0;
                            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                            continue;
                        }
                    } else {
                        consecutive_api_misses = 0;
                        self.release_restart_block_if_game_gone().await;
                        let mut state = self.state.lock().await;
                        // Bu tur başladıktan sonra kayıt başlatılmış olabilir
                        // (manuel kayıt); o durumu ezme.
                        if matches!(state.status, WatcherStatus::Idle | WatcherStatus::Error(_)) {
                            state.status = WatcherStatus::WaitingForGame;
                            state.game_time = 0.0;
                        }
                    }
                }
            }

            // API sonucu sonrası final diagnostic signature.
            if is_actively_recording {
                let post_signature = format!(
                    "window_exists={} window_visible={} window_pid={:?} tracked_pid={:?} pid_alive={:?} lcu={:?} api={} api_misses={} lcu_misses={} lcu_terminal={} window_misses={}",
                    window_info.exists,
                    window_info.visible,
                    window_info.pid,
                    tracked_pid,
                    pid_alive,
                    lcu_phase,
                    api_debug_status,
                    consecutive_api_misses,
                    consecutive_lcu_misses,
                    consecutive_lcu_terminal,
                    consecutive_window_misses
                );

                if post_signature != last_post_signature {
                    Self::append_log(&self.log_dir,
                        &format!("🔎 [Watchdog] {}", post_signature),
                    );
                    last_post_signature = post_signature;
                }
            }

            // ---------------------------------------------------------------
            // GameEnd eventi ayrı bir sinyal olarak geldiğinde API cevabından
            // bağımsız şekilde finalize et.
            // ---------------------------------------------------------------
            {
                let mut ged = self.game_end_detected.lock().await;
                if *ged {
                    *ged = false;
                    drop(ged);

                    let is_recording = {
                        let state = self.state.lock().await;
                        state.status == WatcherStatus::Recording
                    };

                    let has_ffmpeg_now = self.ffmpeg_process.lock().await.is_some();

                    if is_recording || has_ffmpeg_now {
                        Self::append_log(&self.log_dir,
                            "🏁 [GameEnd Event] GameEnd olayı alındı. Kayıt derhal sonlandırılıyor...",
                        );
                        self.finalize_recording().await;
                        consecutive_api_misses = 0;
                        consecutive_window_misses = 0;
                        consecutive_lcu_terminal = 0;
                        consecutive_lcu_misses = 0;
                        last_watchdog_signature.clear();
                        last_post_signature.clear();
                    }
                }
            }

            tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
        }
    }

    /// Kaydı biten maçın oyun istemcisi hâlâ açıkken (zafer/bozgun ekranı,
    /// Vanguard teardown) Port 2999 yanıt vermeye devam eder. Aynı süreç için
    /// yeniden kayıt başlatılmasını engeller; yeni bir oyun süreci görülünce
    /// kilidi kaldırır.
    async fn should_start_recording(&self) -> bool {
        if !self.block_restart.load(Ordering::SeqCst) {
            return true;
        }

        let ended = *self.ended_game_pid.lock().await;
        match (ended, get_lol_process_id()) {
            (Some(old), Some(current)) if old != current => {
                self.block_restart.store(false, Ordering::SeqCst);
                self.capture_restarts.store(0, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    /// API erişilemezken çağrılır: biten maçın süreci de kapandıysa kilidi kaldırır.
    async fn release_restart_block_if_game_gone(&self) {
        if !self.block_restart.load(Ordering::SeqCst) {
            return;
        }

        let ended = *self.ended_game_pid.lock().await;
        let current = get_lol_process_id();
        if current.is_none() || current != ended {
            self.block_restart.store(false, Ordering::SeqCst);
            self.capture_restarts.store(0, Ordering::SeqCst);
            Self::append_log(&self.log_dir,
                "🔓 Biten maçın oyun süreci kapandı. Yeni maç için kayıt serbest.",
            );
        }
    }

    /// Gelen oyun verisini işler. Maç aktifse olayları toplar.
    async fn handle_game_data(&self, data: &LolAllGameData) {
        let game_time = data
            .game_data
            .as_ref()
            .and_then(|gd| gd.game_time)
            .unwrap_or(0.0);

        let mut resolved_name = "Player".to_string();
        let mut resolved_champ = "Champion".to_string();

        if let Some(ap) = &data.active_player {
            if let Some(ref n) = ap.riot_id_game_name {
                resolved_name = n.clone();
            } else if let Some(ref n) = ap.summoner_name {
                resolved_name = n.clone();
            } else if let Some(ref n) = ap.riot_id {
                resolved_name = n.clone();
            }

            if let Some(ref c) = ap.champion_name {
                resolved_champ = c.clone();
            }
        }

        if resolved_champ == "Champion" || resolved_champ.is_empty() {
            if let Some(all_p) = &data.all_players {
                for p in all_p {
                    let matches_name = p.summoner_name.as_deref() == Some(&resolved_name)
                        || p.riot_id_game_name.as_deref() == Some(&resolved_name)
                        || p.riot_id.as_deref() == Some(&resolved_name);

                    if matches_name || all_p.len() == 1 {
                        if let Some(ref c) = p.champion_name {
                            resolved_champ = c.clone();
                            if resolved_name == "Player" {
                                if let Some(ref sn) = p.summoner_name {
                                    resolved_name = sn.clone();
                                }
                            }
                            break;
                        }
                    }
                }
            }
        }

        *self.active_player_name.lock().await = Some(resolved_name.clone());

        let allow_start = self.should_start_recording().await;

        let (needs_start_recording, is_recording) = {
            let mut state = self.state.lock().await;

            if state.status == WatcherStatus::Recording {
                state.game_time = game_time;
                (false, true)
            } else if allow_start {
                state.active_player = Some(ActivePlayer {
                    summoner_name: resolved_name.clone(),
                    champion_name: resolved_champ.clone(),
                });
                state.game_time = game_time;
                Self::append_log(&self.log_dir,
                    &format!(
                        "🎮 LoL Maçı Başladı! Şampiyon: {}, Oyuncu: {}, Süre: {:.1}s",
                        resolved_champ, resolved_name, game_time
                    ),
                );
                state.status = WatcherStatus::Recording;
                (true, true)
            } else {
                (false, false)
            }
        };

        if needs_start_recording {
            self.start_recording().await;
        }

        // Biten maçın istemcisi hâlâ açık: olayları bir sonraki maça taşıma.
        if !is_recording {
            return;
        }

        {
            let mut meta = self.match_meta.lock().await;
            if let Some(mode) = data.game_data.as_ref().and_then(|gd| gd.game_mode.clone()) {
                meta.game_mode = Some(mode);
            }
            if let Some(all_p) = &data.all_players {
                let me = all_p.iter().find(|p| {
                    p.riot_id_game_name.as_deref() == Some(&resolved_name)
                        || p.summoner_name.as_deref() == Some(&resolved_name)
                        || p.riot_id.as_deref() == Some(&resolved_name)
                });
                if let Some(me) = me.or(if all_p.len() == 1 { all_p.first() } else { None }) {
                    if let Some(cs) = me.scores.as_ref().and_then(|sc| sc.creep_score) {
                        meta.creep_score = Some(cs.max(0.0) as u32);
                    }
                    if let Some(pos) = me.position.as_ref().filter(|p| !p.is_empty()) {
                        meta.position = Some(pos.clone());
                    }
                }
            }
        }

        if let Some(events_data) = &data.events {
            if let Some(events) = &events_data.events {
                self.process_events(events, game_time).await;
            }
        }

        if let Some(ap) = &data.active_player {
            self.detect_ultimate_usage(ap, game_time).await;
        }

        let event_count = self.events.lock().await.len();
        {
            let mut state = self.state.lock().await;
            state.event_count = event_count;
        }
    }

    async fn handle_fallback_json(&self, val: &serde_json::Value) {
        let game_time = val
            .get("gameData")
            .and_then(|gd| gd.get("gameTime"))
            .and_then(|gt| gt.as_f64())
            .unwrap_or(0.0);

        let champion = val
            .get("allPlayers")
            .and_then(|ap| ap.as_array())
            .and_then(|arr| arr.first())
            .and_then(|p| p.get("championName"))
            .and_then(|cn| cn.as_str())
            .unwrap_or("Champion");

        let summoner = val
            .get("activePlayer")
            .and_then(|ap| ap.get("summonerName").or_else(|| ap.get("riotIdGameName")))
            .and_then(|sn| sn.as_str())
            .unwrap_or("Player");

        let allow_start = self.should_start_recording().await;

        let needs_start_recording = {
            let mut state = self.state.lock().await;

            if state.status != WatcherStatus::Recording && !allow_start {
                return;
            }

            state.active_player = Some(ActivePlayer {
                summoner_name: summoner.to_string(),
                champion_name: champion.to_string(),
            });
            state.game_time = game_time;

            if state.status != WatcherStatus::Recording {
                Self::append_log(&self.log_dir,
                    &format!(
                        "🎮 [Fallback] LoL Maçı Başladı! Şampiyon: {}, Oyuncu: {}, Süre: {:.1}s",
                        champion, summoner, game_time
                    ),
                );
                state.status = WatcherStatus::Recording;
                true
            } else {
                false
            }
        };

        *self.active_player_name.lock().await = Some(summoner.to_string());

        if needs_start_recording {
            self.start_recording().await;
        }
    }

    /// Kapsamlı ve Deterministik Olay Motoru.
    async fn process_events(&self, raw_events: &[LolEvent], _game_time: f64) {
        let mut last_id = self.last_processed_event_id.lock().await;
        let player_name_lock = self.active_player_name.lock().await;
        let player_name = player_name_lock.clone().unwrap_or_default();
        drop(player_name_lock);

        let rec_start = *self.recording_start_time.lock().await;
        let rec_time = rec_start.map(|s| current_unix_seconds().unwrap_or(s) - s);

        for event in raw_events {
            let event_id = event.event_id.unwrap_or(0);
            if event_id <= *last_id {
                continue;
            }
            *last_id = event_id;

            let event_name = event.event_name.as_deref().unwrap_or("");
            let event_time = event.event_time.unwrap_or(0.0);

            let killer_raw = event.killer_name.as_deref().unwrap_or("");
            let dedup_key = format!("{}:{:.1}:{}", event_name, event_time, killer_raw);

            {
                let mut dedup_set = self.event_dedup_set.lock().await;
                if dedup_set.contains(&dedup_key) {
                    continue;
                }
                dedup_set.insert(dedup_key);
            }

            match event_name {
                "ChampionKill" => {
                    let killer = event.killer_name.as_deref().unwrap_or("");
                    let victim = event.victim_name.as_deref().unwrap_or("");
                    let assisters = event.assisters.clone().unwrap_or_default();

                    if killer == player_name {
                        let streak = {
                            let mut kills = self.player_kills_history.lock().await;
                            kills.retain(|&t| (event_time - t) <= 10.5 && (event_time - t) >= 0.0);
                            kills.push(event_time);
                            kills.len()
                        };

                        let multi_type = match streak {
                            2 => Some(GameEventType::DoubleKill),
                            3 => Some(GameEventType::TripleKill),
                            4 => Some(GameEventType::QuadraKill),
                            n if n >= 5 => Some(GameEventType::PentaKill),
                            _ => None,
                        };

                        if let Some(mt) = multi_type {
                            self.add_event(GameEvent {
                                id: self.next_event_id().await,
                                event_time,
                                recording_time: rec_time,
                                event_type: mt,
                                killer_name: Some(killer.to_string()),
                                victim_name: Some(victim.to_string()),
                                assisters: Some(assisters.clone()),
                                spell_name: None,
                                dragon_type: None,
                                confidence: Some(1.0),
                                metadata: None,
                            })
                            .await;
                        }

                        self.add_event(GameEvent {
                            id: self.next_event_id().await,
                            event_time,
                            recording_time: rec_time,
                            event_type: GameEventType::ChampionKill,
                            killer_name: Some(killer.to_string()),
                            victim_name: Some(victim.to_string()),
                            assisters: Some(assisters),
                            spell_name: None,
                            dragon_type: None,
                            confidence: Some(1.0),
                            metadata: None,
                        })
                        .await;
                    } else if victim == player_name {
                        self.add_event(GameEvent {
                            id: self.next_event_id().await,
                            event_time,
                            recording_time: rec_time,
                            event_type: GameEventType::Death,
                            killer_name: Some(killer.to_string()),
                            victim_name: Some(victim.to_string()),
                            assisters: None,
                            spell_name: None,
                            dragon_type: None,
                            confidence: Some(1.0),
                            metadata: None,
                        })
                        .await;
                    } else if assisters.contains(&player_name) {
                        self.add_event(GameEvent {
                            id: self.next_event_id().await,
                            event_time,
                            recording_time: rec_time,
                            event_type: GameEventType::Assist,
                            killer_name: Some(killer.to_string()),
                            victim_name: Some(victim.to_string()),
                            assisters: Some(assisters),
                            spell_name: None,
                            dragon_type: None,
                            confidence: Some(1.0),
                            metadata: None,
                        })
                        .await;
                    }
                }
                "Multikill" => {
                    let killer = event.killer_name.as_deref().unwrap_or("");
                    if killer == player_name {
                        let streak = event.kill_streak.unwrap_or(0);
                        let multi_type = match streak {
                            2 => Some(GameEventType::DoubleKill),
                            3 => Some(GameEventType::TripleKill),
                            4 => Some(GameEventType::QuadraKill),
                            n if n >= 5 => Some(GameEventType::PentaKill),
                            _ => None,
                        };

                        if let Some(mt) = multi_type {
                            self.add_event(GameEvent {
                                id: self.next_event_id().await,
                                event_time,
                                recording_time: rec_time,
                                event_type: mt,
                                killer_name: Some(killer.to_string()),
                                victim_name: None,
                                assisters: None,
                                spell_name: None,
                                dragon_type: None,
                                confidence: Some(1.0),
                                metadata: None,
                            })
                            .await;
                        }
                    }
                }
                "Ace" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::Ace,
                        killer_name: event.acer.clone().or_else(|| event.acing_team.clone()),
                        victim_name: None,
                        assisters: None,
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "TurretKilled" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::Tower,
                        killer_name: event.killer_name.clone(),
                        victim_name: event.turret_killed.clone(),
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "InhibKilled" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::Inhibitor,
                        killer_name: event.killer_name.clone(),
                        victim_name: event.inhib_killed.clone(),
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "HeraldKill" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::RiftHerald,
                        killer_name: event.killer_name.clone(),
                        victim_name: None,
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "HordeKill" | "AtakhanKill" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::Atakhan,
                        killer_name: event.killer_name.clone(),
                        victim_name: None,
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "DragonKill" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::DragonKill,
                        killer_name: event.killer_name.clone(),
                        victim_name: None,
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: event.dragon_type.clone(),
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "BaronKill" => {
                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::BaronKill,
                        killer_name: event.killer_name.clone(),
                        victim_name: None,
                        assisters: event.assisters.clone(),
                        spell_name: None,
                        dragon_type: None,
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;
                }
                "GameEnd" => {
                    let result = event.result.as_deref().unwrap_or("Unknown");

                    Self::append_log(&self.log_dir,
                        &format!("🏁 GameEnd olayı alındı! Sonuç: {}", result),
                    );

                    self.add_event(GameEvent {
                        id: self.next_event_id().await,
                        event_time,
                        recording_time: rec_time,
                        event_type: GameEventType::GameEnd,
                        killer_name: None,
                        victim_name: None,
                        assisters: None,
                        spell_name: None,
                        dragon_type: Some(result.to_string()),
                        confidence: Some(1.0),
                        metadata: None,
                    })
                    .await;

                    *self.game_end_detected.lock().await = true;
                }
                _ => {}
            }
        }
    }

    /// Ulti kullanımını yetenek seviyesi ve cooldown kontrolü ile tespit eder.
    async fn detect_ultimate_usage(&self, active_player: &LolActivePlayer, game_time: f64) {
        if let Some(abilities) = &active_player.abilities {
            if let Some(r_ability) = &abilities.r_ability {
                let level = r_ability.ability_level.unwrap_or(0);
                if level > 0 {
                    let mut last_level = self.last_r_level.lock().await;
                    if *last_level == 0 {
                        *last_level = level;
                    }
                    let _ = game_time;
                }
            }
        }
    }

    /// FFmpeg kayıt sürecini başlatır.
    pub async fn start_recording(&self) {
        self.starting.store(true, Ordering::SeqCst);
        // Ayar maç ortasında değişse de bu kayıt başladığı moda göre biter.
        let kills_only = *self.recording_mode.lock().await == RecordingMode::KillsOnly;
        self.kills_only.store(kills_only, Ordering::SeqCst);
        *self.finish_note.lock().await = None;
        self.start_recording_inner().await;
        self.starting.store(false, Ordering::SeqCst);
    }

    async fn start_recording_inner(&self) {
        let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
        let video_filename = format!("match_{}.mp4", timestamp);
        let video_path = format!("{}/{}", self.recordings_dir, video_filename);

        let _ = std::fs::create_dir_all(&self.recordings_dir);

        Self::append_log(&self.log_dir,
            &format!("🔴 start_recording() başlatıldı: {}", video_path),
        );

        let ffmpeg_bin =
            crate::commands::resolve_ffmpeg_path().unwrap_or_else(|| "ffmpeg".to_string());

        // Recording başladığı anda o anki League of Legends.exe PID'ini bağla.
        if let Some(pid) = get_lol_process_id() {
            *self.game_pid.lock().await = Some(pid);
            Self::append_log(&self.log_dir,
                &format!("🔗 LoL Process ID bağlandı: {}", pid),
            );
        }

        let video = self.video_settings.lock().await.clone();
        let encoder_info =
            crate::encoder::EncoderManager::select_encoder(&ffmpeg_bin, &video.encoder);

        // Seçili ayar için denenecek yollar; daha önce açılamayanlar atlanır.
        let plans = capture_plans(encoder_info.encoder_type, video.target_height().is_some());
        let plan_key = format!("{:?}/{}", encoder_info.encoder_type, video.resolution);
        let plan_index = {
            let mut current = self.capture_plan.lock().await;
            if current.0 != plan_key {
                *current = (plan_key, 0);
            }
            current.1 = current.1.min(plans.len() - 1);
            current.1
        };
        let plan = plans[plan_index];
        self.capture_plan_count.store(plans.len(), Ordering::SeqCst);
        Self::append_log(&self.log_dir,
            &format!(
                "🎛️ {} | yol {}/{} | {} fps",
                plan.describe(),
                plan_index + 1,
                plans.len(),
                video.fps
            ),
        );

        #[cfg(windows)]
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let player_state = self.state.lock().await;
        let champ_name = player_state
            .active_player
            .as_ref()
            .map(|p| p.champion_name.clone())
            .unwrap_or_else(|| "League of Legends".to_string());
        drop(player_state);

        let enc_desc = encoder_info.description.clone();
        tokio::spawn(async move {
            let script = format!(
                r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
$template = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$textNodes = $template.GetElementsByTagName("text")
$textNodes.Item(0).AppendChild($template.CreateTextNode("🔴 playish.co — Kayıt Başladı")) | Out-Null
$textNodes.Item(1).AppendChild($template.CreateTextNode("Şampiyon: {} | {}")) | Out-Null
$toast = [Windows.UI.Notifications.ToastNotification]::new($template)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier("playish.co").Show($toast)"#,
                champ_name, enc_desc
            );

            let mut ps_cmd = tokio::process::Command::new("powershell");
            ps_cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]);
            #[cfg(windows)]
            ps_cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = ps_cmd.spawn();
        });

        let audio_settings = self.audio_settings.lock().await.clone();

        // ── Ses/görüntü senkronu ───────────────────────────────────────────
        // Ekran, oyun sesi ve mikrofon FFmpeg'e ayrı kaynaklardan gelir ve her
        // biri kendi "sıfır" anından saymaya başlar; girişlerin açılma süresi
        // kadar başlangıç kayması oluşur. Bunun yerine hepsi tek bir duvar
        // saatine (Unix zamanı) bağlanır: ses akışlarında n. örnek
        // `ts_ref + n/sr` anına aittir (bkz. audio::start_pcm_capture), video
        // kareleri ilk karenin duvar saatiyle damgalanır ve -copyts bu
        // damgaları korur. Çıkışta zaman ekseni ts_ref kadar geri kaydırılır.
        let ts_ref = current_unix_seconds().unwrap_or(0.0);

        let desktop_session = if audio_settings.record_desktop {
            crate::audio::start_pcm_capture(
                crate::audio::CaptureSource::DesktopLoopback(
                    audio_settings.selected_output.as_deref(),
                ),
                audio_settings.desktop_volume,
                ts_ref,
            )
            .map_err(|e| Self::append_log(&self.log_dir, &format!("⚠️ Oyun sesi: {}", e)))
            .ok()
        } else {
            None
        };

        let mic_session = if audio_settings.record_microphone && !self.skip_mic.load(Ordering::SeqCst) {
            crate::audio::start_pcm_capture(
                crate::audio::CaptureSource::Microphone(
                    audio_settings.selected_microphone.as_deref(),
                ),
                audio_settings.mic_volume.clamp(0.0, 4.0),
                ts_ref,
            )
            .map_err(|e| Self::append_log(&self.log_dir, &format!("⚠️ Mikrofon: {}", e)))
            .ok()
        } else {
            None
        };
        if let Some(mic) = &mic_session {
            Self::append_log(&self.log_dir, &format!(
                "🎙️ Mikrofon aygıtı: {} Hz, {} kanal",
                mic.sample_rate, mic.channels
            ));
            // Aygıt hiç veri vermezse kayıt mikrofonsuz (sessizlikle) sürer; nedeni
            // günlükte görünsün.
            let buffers = mic.device_buffers.clone();
            let stopped = mic.stop_flag();
            let rate = mic.sample_rate;
            let log_dir = self.log_dir.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(MIC_SILENCE_CHECK_SECS)).await;
                if !stopped.load(Ordering::SeqCst) && buffers.load(Ordering::Relaxed) == 0 {
                    Self::append_log(&log_dir, &format!(
                        "⚠️ Mikrofondan {} sn'dir hiç ses gelmedi (aygıt {} Hz); kayıt mikrofonsuz sürüyor. Windows ses ayarlarında mikrofonu 48000 Hz yapmayı deneyin.",
                        MIC_SILENCE_CHECK_SECS, rate
                    ));
                }
            });
        } else if self.skip_mic.load(Ordering::SeqCst) {
            Self::append_log(&self.log_dir, "🎙️ Mikrofon bu maç için kapalı (önceki deneme dondu).");
        }

        // Ayrı izler: mikrofon ana kayıtta ayrıca yazılır; ses çalan her
        // uygulama (oyun, Discord, Spotify...) kendi sürecinden yakalanıp ayrı
        // dosyalara kaydedilir ve maç bitince videoya eklenir (bkz. app_tracks).
        // Masaüstü sesi kapalıysa uygulama sesleri de kaydedilmez.
        let separate = audio_settings.separate_tracks && desktop_session.is_some();

        // (port, örnekleme hızı, kanal, rol, girişe özel ek filtre)
        use crate::audio_graph::Role;
        let mic_filter_owned = audio_settings.noise_suppression.mic_filter();
        let mut audio_inputs: Vec<(u16, u32, u16, Role, Option<&str>)> = Vec::new();
        for (session, role) in [
            (&desktop_session, Role::Desktop),
            (&mic_session, Role::Mic),
        ] {
            if let Some(s) = session {
                let extra = (role == Role::Mic).then_some(mic_filter_owned.as_str());
                audio_inputs.push((s.port, s.sample_rate, s.channels, role, extra));
            }
        }

        let mic_session_active = mic_session.is_some();
        *self.audio_sessions.lock().await =
            [desktop_session, mic_session].into_iter().flatten().collect();

        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/IM", "ffmpeg.exe"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }

        // RNNoise modeli göreli adla verildiği için FFmpeg model klasöründe çalışır;
        // program yolu da o yüzden mutlak olmalı.
        let mut cmd = tokio::process::Command::new(
            std::path::absolute(&ffmpeg_bin).unwrap_or_else(|_| ffmpeg_bin.clone().into()),
        );
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.kill_on_drop(true);
        if mic_session_active {
            if let Some(dir) = audio_settings.noise_suppression.ffmpeg_cwd() {
                cmd.current_dir(dir);
            }
        }

        if !plan.gdigrab {
            cmd.args(["-init_hw_device", "d3d11va"]);
        }
        cmd.arg("-copyts");

        for (port, sr, ch, _, _) in &audio_inputs {
            cmd.args([
                "-thread_queue_size",
                "1024",
                "-f",
                "s16le",
                "-ar",
                &sr.to_string(),
                "-ac",
                &ch.to_string(),
                "-i",
                &format!("tcp://127.0.0.1:{}", port),
            ]);
        }

        if plan.gdigrab {
            cmd.args([
                "-use_wallclock_as_timestamps",
                "1",
                "-thread_queue_size",
                "256",
                "-f",
                "gdigrab",
                "-framerate",
                &video.fps.to_string(),
                "-draw_mouse",
                if video.capture_cursor { "1" } else { "0" },
                "-i",
                "desktop",
            ]);
        }

        let video_chain = video_filter_chain(
            &plan,
            video.fps,
            video.capture_cursor,
            video.target_height(),
            audio_inputs.len(),
        );

        // Zaman damgası/örnekleme zinciri girişin örnekleme hızına göre kurulur
        // (bkz. `audio_graph::input_chain`). Gürültü bastırma yalnızca mikrofon
        // girişine uygulanır; oyun sesi olduğu gibi kalır.
        let chains: Vec<String> = audio_inputs
            .iter()
            .map(|(_, sr, _, _, _)| crate::audio_graph::input_chain(*sr, ts_ref))
            .collect();
        let graph_inputs: Vec<(Role, &str, Option<&str>)> = audio_inputs
            .iter()
            .zip(&chains)
            .map(|((_, _, _, role, extra), chain)| (*role, chain.as_str(), *extra))
            .collect();
        let audio_graph = crate::audio_graph::build(&graph_inputs, separate);
        if mic_session_active {
            Self::append_log(&self.log_dir,
                &format!(
                    "🎙️ Mikrofon filtresi ({:?}): {}",
                    audio_settings.noise_suppression, mic_filter_owned
                ),
            );
        }

        match audio_graph {
            Some(graph) => {
                // Video ve ses ayrı filtre grafiklerinde çalışır: aynı grafikte
                // olduklarında ekran yakalama, ses paketlerinin geliş temposuna
                // bağlanıp kare atlıyordu.
                cmd.args([
                    "-filter_complex",
                    &video_chain,
                    "-filter_complex",
                    &graph.filter,
                    "-map",
                    "[v]",
                ]);
                // İz 1 karışım; oynatıcı izleri handler_name'den tanır.
                for (i, (label, key)) in graph.outputs.iter().enumerate() {
                    cmd.args(["-map", label.as_str()]);
                    cmd.arg(format!("-metadata:s:a:{}", i)).arg(format!(
                        "handler_name={}",
                        crate::audio_graph::handler_for(key, crate::audio_graph::title_for(key))
                    ));
                }
                cmd.args([
                    "-c:a",
                    "aac",
                    "-b:a",
                    &format!("{}k", video.audio_bitrate_kbps),
                ]);
            }
            None => {
                cmd.args(["-filter_complex", &video_chain, "-map", "[v]"]);
            }
        }

        for arg in
            crate::encoder::EncoderManager::get_encoding_args(plan.encoder, &video)
        {
            cmd.arg(arg);
        }

        cmd.args([
            "-output_ts_offset",
            &format!("-{:.3}", ts_ref),
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
            "-y",
            &video_path,
        ]);

        // Tek satırda bu denemenin her şeyi: günlük gelince ilk bakılacak yer.
        let inputs_desc = audio_inputs
            .iter()
            .map(|(_, sr, ch, role, _)| format!("{:?} {} Hz/{} kanal", role, sr, ch))
            .collect::<Vec<_>>()
            .join(", ");
        Self::append_log(&self.log_dir, &format!(
            "📋 Kayıt ayarları: {} | çözünürlük {} | {} fps | kalite {} | tavan {} Mbps | ön ayar {} | ses girişleri: [{}] | ses {} kbps | gürültü bastırma {:?} | ayrı izler {}",
            plan.describe(),
            video.resolution,
            video.fps,
            video.quality,
            video.max_bitrate_mbps,
            video.encoder_preset,
            if inputs_desc.is_empty() { "yok".to_string() } else { inputs_desc },
            video.audio_bitrate_kbps,
            audio_settings.noise_suppression,
            if separate { "açık" } else { "kapalı" },
        ));
        Self::append_log(&self.log_dir, &format!(
            "🧾 FFmpeg komutu: {}",
            crate::diag::command_line(cmd.as_std())
        ));

        // Önceki denemenin FFmpeg günlüğü üzerine yazılmadan önce saklanır.
        crate::diag::archive_ffmpeg_log(Path::new(&self.log_dir), crate::diag::KEEP_FFMPEG_LOGS);
        let log_file = std::fs::File::create(format!("{}/ffmpeg_latest.log", self.log_dir))
            .map(std::process::Stdio::from)
            .unwrap_or_else(|_| std::process::Stdio::null());

        let child = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(log_file)
            .spawn();

        match child {
            Ok(process) => {
                // Uygulama beklenmedik biçimde kapanırsa FFmpeg de kapansın.
                crate::process_job::assign_child(&process);
                *self.ffmpeg_started_at.lock().await = Some(std::time::Instant::now());
                *self.ffmpeg_process.lock().await = Some(process);
                *self.recording_start_time.lock().await = Some(ts_ref);

                if separate {
                    let log_dir = self.log_dir.clone();
                    let recorder = crate::app_tracks::AppTrackRecorder::start(
                        crate::app_tracks::RecorderConfig {
                            ffmpeg_bin: std::path::absolute(&ffmpeg_bin)
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|_| ffmpeg_bin.clone()),
                            dir: crate::paths::stems_dir_for(&video_path),
                            ts_ref,
                            volume: audio_settings.desktop_volume,
                            bitrate_kbps: video.audio_bitrate_kbps,
                            own_pid: std::process::id(),
                        },
                        move |msg| Self::append_log(&log_dir, &msg),
                    );
                    *self.app_tracks.lock().await = Some(recorder);
                }
                *self.video_path.lock().await = Some(video_path);

                Self::append_log(&self.log_dir,
                    "🎥 FFmpeg video + ses kaydı başarıyla başlatıldı.",
                );
            }
            Err(e) => {
                Self::append_log(&self.log_dir,
                    &format!("❌ FFmpeg başlatılamadı: {}", e),
                );
                self.manual_recording.store(false, Ordering::SeqCst);

                let mut state = self.state.lock().await;
                state.status = WatcherStatus::Error(format!("FFmpeg başlatılamadı: {}", e));
            }
        }
    }

    /// FFmpeg kendiliğinden kapandığında çağrılır. Açılışta kapanma (kalıcı
    /// hata: bu yol bu makinede çalışmıyor) ile çalışırken kopmayı ayırır;
    /// hiçbir durumda sınırsız yeniden başlatma yapmaz.
    async fn handle_ffmpeg_exit(&self) {
        let lifetime = self
            .ffmpeg_started_at
            .lock()
            .await
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let reason = Self::ffmpeg_failure_reason(&self.log_dir);
        Self::append_log(&self.log_dir,
            &format!(
                "❌ Encoder error ({:.1}s çalıştıktan sonra kapandı): {}",
                lifetime, reason
            ),
        );
        let ffmpeg_log = std::fs::read(format!("{}/ffmpeg_latest.log", self.log_dir))
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default();
        Self::log_diagnosis(&self.log_dir, &ffmpeg_log);

        if lifetime < STARTUP_FAILURE_SECS {
            self.discard_failed_start().await;

            let retry = self.retry_same_plan.swap(false, Ordering::SeqCst);
            let next = {
                let mut plan = self.capture_plan.lock().await;
                if !retry {
                    plan.1 += 1;
                }
                plan.1
            };
            let total = self.capture_plan_count.load(Ordering::SeqCst);

            if retry {
                self.start_recording().await;
            } else if next < total {
                Self::append_log(&self.log_dir,
                    &format!(
                        "↪️ Fallback activated: kayıt yolu {}/{} açılamadı, sıradaki deneniyor.",
                        next, total
                    ),
                );
                self.start_recording().await;
            } else {
                self.capture_plan.lock().await.1 = 0;
                self.skip_mic.store(false, Ordering::SeqCst);
                self.give_up_recording(&format!(
                    "Hiçbir kayıt yolu açılamadı. Son hata: {}",
                    reason
                ))
                .await;
            }
            return;
        }

        // Bir süre çalıştıktan sonra koptu (ör. sürücü sıfırlandı): eldeki
        // bölüm kaydedilir, sınırlı sayıda yeniden başlatılır.
        let restarts = self.capture_restarts.fetch_add(1, Ordering::SeqCst) + 1;
        if restarts > MAX_MIDGAME_RESTARTS {
            self.finalize_recording_inner(true).await;
            Self::append_log(&self.log_dir,
                "⛔ Capture restart limit reached; bu maç için kayıt durduruldu.",
            );
            self.state.lock().await.status = WatcherStatus::Error(format!(
                "Kayıt bu maçta {} kez koptu ve durduruldu. Son hata: {}",
                MAX_MIDGAME_RESTARTS, reason
            ));
        } else {
            Self::append_log(&self.log_dir,
                &format!(
                    "🔁 Capture restart reason: FFmpeg çalışırken kapandı ({}/{}).",
                    restarts, MAX_MIDGAME_RESTARTS
                ),
            );
            self.finalize_recording_inner(false).await;
        }
    }

    /// Kayıt açılışta donmuş mu: birkaç saniyedir çalışıyor ama kare yok.
    async fn capture_stalled(&self) -> bool {
        let lifetime = self
            .ffmpeg_started_at
            .lock()
            .await
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        if !(STALL_CHECK_SECS..STARTUP_FAILURE_SECS - 1.0).contains(&lifetime) {
            return false;
        }
        let log = std::fs::read(format!("{}/ffmpeg_latest.log", self.log_dir))
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default();
        let frames = last_frame_count(&log).unwrap_or(0);
        if frames > 2 {
            return false;
        }
        Self::append_log(&self.log_dir,
            &format!(
                "🧊 Kayıt donmuş: {:.0} sn'de yalnızca {} kare yazıldı; yol kapatılıyor.",
                lifetime, frames
            ),
        );
        Self::log_diagnosis(&self.log_dir, &log);
        true
    }

    /// FFmpeg günlüğündeki bilinen hata kalıplarından olası nedenleri yazar.
    fn log_diagnosis(log_dir: &str, ffmpeg_log: &str) {
        let causes = crate::diag::diagnose_ffmpeg(ffmpeg_log);
        if causes.is_empty() {
            Self::append_log(log_dir,
                "🩺 Olası neden: bilinen bir hata kalıbı yok; ayrıntı için logs/ffmpeg_latest.log.",
            );
        }
        for cause in causes {
            Self::append_log(log_dir, &format!("🩺 Olası neden: {}", cause));
        }
    }

    /// FFmpeg günlüğünün son anlamlı satırları (ilerleme satırları hariç).
    fn ffmpeg_failure_reason(log_dir: &str) -> String {
        let text = std::fs::read(format!("{}/ffmpeg_latest.log", log_dir))
            .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
            .unwrap_or_default();
        let lines: Vec<&str> = text
            .split(['\r', '\n'])
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("frame="))
            .collect();
        let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
        if tail.is_empty() {
            "FFmpeg çıktı üretmedi".to_string()
        } else {
            tail.chars().take(500).collect()
        }
    }

    /// Açılamayan bir kayıt denemesinin artıklarını temizler; maç kaydı oluşturmaz.
    async fn discard_failed_start(&self) {
        if let Some(recorder) = self.app_tracks.lock().await.take() {
            let _ = tokio::task::spawn_blocking(move || recorder.finish()).await;
        }
        if let Some(path) = self.video_path.lock().await.as_deref() {
            let _ = std::fs::remove_dir_all(crate::paths::stems_dir_for(path));
        }
        *self.ffmpeg_process.lock().await = None;
        *self.ffmpeg_started_at.lock().await = None;
        for sess in self.audio_sessions.lock().await.drain(..) {
            sess.stop();
        }
        if let Some(path) = self.video_path.lock().await.take() {
            let tiny = std::fs::metadata(&path)
                .map(|m| m.len() < 1_000_000)
                .unwrap_or(false);
            if tiny {
                let _ = std::fs::remove_file(&path);
            }
        }
        *self.recording_start_time.lock().await = None;
    }

    /// Kalıcı hata: bu oyun kapanana kadar yeniden denemeden hatayı gösterir.
    async fn give_up_recording(&self, message: &str) {
        Self::append_log(&self.log_dir, &format!("⛔ {}", message));

        let pid = (*self.game_pid.lock().await).or_else(get_lol_process_id);
        self.reset().await;
        *self.ended_game_pid.lock().await = pid;
        self.block_restart.store(true, Ordering::SeqCst);
        self.state.lock().await.status = WatcherStatus::Error(message.to_string());
    }

    /// Ekran kartı, Windows ve FFmpeg sürümünü günlüğe bir kez yazar (tanılama için).
    fn log_gpus_once(&self) {
        if self.gpu_logged.swap(true, Ordering::SeqCst) {
            return;
        }
        let log_dir = self.log_dir.clone();
        tokio::spawn(async move {
            // Çıktı UTF-8'e zorlanır; yoksa konsol kod sayfası Türkçe
            // karakterleri bozuyordu ("sürücü" → "s�r�c�").
            let query = |script: &'static str| async move {
                let mut cmd = tokio::process::Command::new("powershell");
                #[cfg(windows)]
                cmd.creation_flags(CREATE_NO_WINDOW);
                cmd.args([
                    "-NoProfile",
                    "-Command",
                    &format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {}", script),
                ])
                .output()
                .await
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "okunamadı".to_string())
            };
            let gpus = query(
                "(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name + ' [sürücü ' + $_.DriverVersion + ']' }) -join '; '",
            )
            .await;
            Self::append_log(&log_dir, &format!("🖥️ GPU detected: {}", gpus));
            let os = query(
                "$o = Get-CimInstance Win32_OperatingSystem; $o.Caption + ' (build ' + $o.BuildNumber + ')'",
            )
            .await;
            Self::append_log(&log_dir, &format!("🪟 Windows: {}", os));

            let ffmpeg_bin =
                crate::commands::resolve_ffmpeg_path().unwrap_or_else(|| "ffmpeg".to_string());
            let mut cmd = tokio::process::Command::new(&ffmpeg_bin);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let version = cmd
                .arg("-version")
                .output()
                .await
                .ok()
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .next()
                        .map(|l| l.trim().to_string())
                })
                .unwrap_or_else(|| "çalıştırılamadı".to_string());
            Self::append_log(&log_dir, &format!("🎞️ FFmpeg: {} ({})", version, ffmpeg_bin));
        });
    }

    /// Kullanıcı arayüzünden manuel olarak kaydı durdurur ve temiz kaydeder.
    pub async fn stop_recording_now(&self) -> Result<(), String> {
        let is_rec = {
            let state = self.state.lock().await;
            state.status == WatcherStatus::Recording
        };

        let has_ffmpeg = self.ffmpeg_process.lock().await.is_some();

        if is_rec || has_ffmpeg {
            Self::append_log(&self.log_dir,
                "⏹️ [Manuel Buton] Kullanıcı kaydı durdur butonuna bastı.",
            );
            self.finalize_recording().await;
            Ok(())
        } else {
            Self::append_log(&self.log_dir,
                "⚠️ [Manuel Buton] Aktif kayıt bulunmuyor.",
            );
            Err("Aktif bir kayıt bulunmuyor.".to_string())
        }
    }

    /// Kullanıcı arayüzünden manuel olarak test kaydı başlatır.
    pub async fn start_recording_now(&self) -> Result<(), String> {
        let is_rec = {
            let state = self.state.lock().await;
            matches!(
                state.status,
                WatcherStatus::Recording | WatcherStatus::Finalizing
            )
        } || self.ffmpeg_process.lock().await.is_some();

        if !is_rec {
            Self::append_log(&self.log_dir,
                "🔴 [Manuel Buton] Test kaydı başlatıldı.",
            );

            {
                let mut state = self.state.lock().await;
                state.status = WatcherStatus::Recording;
                state.game_time = 0.0;
                state.event_count = 0;
                state.active_player = Some(ActivePlayer {
                    summoner_name: "TestUser".to_string(),
                    champion_name: "TestKaydi".to_string(),
                });
            }

            *self.active_player_name.lock().await = Some("TestUser".to_string());
            self.manual_recording.store(true, Ordering::SeqCst);
            self.start_recording().await;
            Ok(())
        } else {
            Err("Zaten aktif bir kayıt devam ediyor.".to_string())
        }
    }

    /// Kaydı sonlandırır: FFmpeg'i durdurur, highlight kliplerini üretir,
    /// SQLite ve JSON'a kaydeder.
    pub async fn finalize_recording(&self) {
        self.finalize_recording_inner(true).await;
    }

    /// `block_restart`: true ise, o an açık olan oyun süreci kapanana kadar
    /// otomatik kayıt yeniden başlatılmaz (maç bitti / kullanıcı durdurdu).
    async fn finalize_recording_inner(&self, block_restart: bool) {
        // Kayıt daha açılırken durdurulursa (ör. F8'e iki kez hızlıca basmak)
        // FFmpeg açılana kadar bekle; aksi halde durdurma boşa gider ve FFmpeg
        // ardından sahipsiz bir kayıt başlatır.
        for _ in 0..150 {
            if !self.starting.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        {
            let mut state = self.state.lock().await;

            if state.status == WatcherStatus::Finalizing {
                return;
            }

            let has_ffmpeg = self.ffmpeg_process.lock().await.is_some();
            if state.status != WatcherStatus::Recording && !has_ffmpeg {
                return;
            }

            state.status = WatcherStatus::Finalizing;
        }

        if block_restart {
            let pid = (*self.game_pid.lock().await).or_else(get_lol_process_id);
            *self.ended_game_pid.lock().await = pid;
            self.block_restart.store(true, Ordering::SeqCst);
        }

        // Remux başarısız olursa kullanılacak yaklaşık video süresi.
        let elapsed_seconds = {
            let rec_start = *self.recording_start_time.lock().await;
            rec_start.and_then(|s| current_unix_seconds().map(|now| (now - s).max(0.0)))
        };

        Self::append_log(&self.log_dir,
            "⏹️ finalize_recording() başlatıldı. FFmpeg ve ses oturumu kapatılıyor...",
        );

        // 1. FFmpeg sürecini temiz sonlandır.
        {
            let mut process_lock = self.ffmpeg_process.lock().await;

            if let Some(ref mut process) = *process_lock {
                let pid = process.id();
                let is_alive = process.try_wait().map(|s| s.is_none()).unwrap_or(false);

                if is_alive {
                    if let Some(mut stdin) = process.stdin.take() {
                        use tokio::io::AsyncWriteExt;
                        let _ =
                            tokio::time::timeout(tokio::time::Duration::from_millis(300), async {
                                let _ = stdin.write_all(b"q\n").await;
                                let _ = stdin.flush().await;
                            })
                            .await;
                        drop(stdin);
                    }

                    // NVENC'in son kareleri yazıp dosyayı kapatmasına zaman tanı;
                    // zorla sonlandırılan FFmpeg okunamaz dosya bırakabilir.
                    let wait_res = tokio::time::timeout(
                        tokio::time::Duration::from_millis(5000),
                        process.wait(),
                    )
                    .await;

                    if wait_res.is_err()
                        || !process.try_wait().map(|s| s.is_some()).unwrap_or(false)
                    {
                        Self::append_log(&self.log_dir,
                            "⚠️ FFmpeg yanıt vermedi, taskkill ile sonlandırılıyor...",
                        );

                        if let Some(p) = pid {
                            #[cfg(windows)]
                            {
                                let _ = std::process::Command::new("taskkill")
                                    .args(["/F", "/T", "/PID", &p.to_string()])
                                    .creation_flags(CREATE_NO_WINDOW)
                                    .output();
                            }
                        }

                        let _ = process.kill().await;
                    } else {
                        Self::append_log(&self.log_dir, "✅ FFmpeg temiz sonlandı.");
                        // Son ilerleme satırı: toplam kare, düşen/çoğaltılan kare, hız.
                        let ffmpeg_log =
                            std::fs::read(format!("{}/ffmpeg_latest.log", self.log_dir))
                                .map(|b| String::from_utf8_lossy(&b).to_string())
                                .unwrap_or_default();
                        if let Some(progress) = crate::diag::last_progress(&ffmpeg_log) {
                            Self::append_log(&self.log_dir,
                                &format!("📊 Kayıt sonu: {}", progress),
                            );
                        }
                    }
                } else {
                    Self::append_log(&self.log_dir, "ℹ️ FFmpeg süreci zaten sonlanmış.");
                }
            }

            *process_lock = None;
        }

        // 2. Ses oturumunu durdur.
        for sess in self.audio_sessions.lock().await.drain(..) {
            sess.stop();
        }

        // 3. Metadata ve öne çıkan an aralıklarını kaydet.
        let video_path = self.video_path.lock().await.clone();
        let events = self.events.lock().await.clone();
        let state = self.state.lock().await;
        let active_player = state.active_player.clone();
        let game_time = state.game_time;
        drop(state);
        let meta = self.match_meta.lock().await.clone();

        if let Some(vpath) = &video_path {
            let match_id = format!("LOCAL-{}", uuid::Uuid::new_v4());
            let json_path = crate::paths::match_json_path(vpath);

            let ffmpeg_bin =
                crate::commands::resolve_ffmpeg_path().unwrap_or_else(|| "ffmpeg".to_string());

            // Kayıt sırasında çökmeye dayanıklı fragmented MP4 yazılır; kayıt
            // bitince süre/seek bilgisi tam olan standart MP4'e çevrilir.
            let has_video = std::fs::metadata(vpath).map(|m| m.len() > 0).unwrap_or(false);
            if !has_video {
                Self::append_log(&self.log_dir,
                    "⚠️ Kayıt dosyası oluşmadı (FFmpeg görüntü yazamadan kapandı); kütüphaneye eklenmedi.",
                );
                let _ = std::fs::remove_file(vpath);
                if let Some(recorder) = self.app_tracks.lock().await.take() {
                    let _ = tokio::task::spawn_blocking(move || recorder.finish()).await;
                }
                let _ = std::fs::remove_dir_all(crate::paths::stems_dir_for(vpath));
                self.reset().await;
                return;
            }

            // Uygulama izleri (oyun, Discord, Spotify...) ayrı dosyalarda; ses
            // içerenler remux'ta videoya eklenir.
            let stems = match self.app_tracks.lock().await.take() {
                Some(recorder) => tokio::task::spawn_blocking(move || recorder.finish())
                    .await
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            if !stems.is_empty() {
                let names: Vec<&str> = stems.iter().map(|s| s.title.as_str()).collect();
                Self::append_log(&self.log_dir,
                    &format!("🎚️ Ayrı uygulama izleri: {}", names.join(", ")),
                );
            }

            let remuxed =
                Self::remux_to_standard_mp4(&ffmpeg_bin, vpath, &self.log_dir, &stems).await;
            let _ = std::fs::remove_dir_all(crate::paths::stems_dir_for(vpath));
            let video_duration = remuxed
                .map(|r| r.0)
                .or(elapsed_seconds)
                .unwrap_or(game_time)
                .max(1.0);

            // Olaylar kayıt komutunun verildiği ana göre damgalandı; videonun
            // ilk karesi FFmpeg'in açılış süresi kadar sonra başlar.
            let startup_delay = remuxed.map(|r| r.1).unwrap_or(0.0);
            let events: Vec<GameEvent> = events
                .into_iter()
                .map(|mut e| {
                    e.recording_time = e.recording_time.map(|t| (t - startup_delay).max(0.0));
                    e
                })
                .collect();

            // "Yalnızca kill'ler": kayıt kill bölümlerine indirilir, olaylar yeni
            // videoya taşınır. Kısaltma başarısız olursa tüm maç kaydı kalır.
            // Oyun verisi hiç gelmediyse (maç dışında F8 ile test kaydı) kayıt
            // olduğu gibi saklanır.
            let mut video_duration = video_duration;
            let mut events = events;
            let mut segments = None;
            let had_game = game_time > 0.0;
            if self.kills_only.load(Ordering::SeqCst) && had_game && remuxed.is_some() {
                if crate::kill_cut::kill_times(&events).is_empty() {
                    Self::append_log(&self.log_dir,
                        "🗡️ Yalnızca kill'ler modu: bu maçta kill yok, video saklanmadı.",
                    );
                    let _ = std::fs::remove_file(vpath);
                    *self.finish_note.lock().await =
                        Some("Bu maçta kill yok, video saklanmadı".into());
                    self.reset().await;
                    return;
                }
                let full_size = std::fs::metadata(vpath).map(|m| m.len()).unwrap_or(0);
                match crate::kill_cut::cut_to_kills(&ffmpeg_bin, vpath, &events, video_duration)
                    .await
                {
                    Ok(cut) => {
                        let kept = std::fs::metadata(vpath).map(|m| m.len()).unwrap_or(0);
                        Self::append_log(&self.log_dir, &format!(
                            "🗡️ Yalnızca kill'ler: {} bölüm, {:.0} sn → {:.0} sn ({:.0} MB → {:.0} MB).",
                            cut.segments.len(),
                            video_duration,
                            cut.duration,
                            full_size as f64 / 1e6,
                            kept as f64 / 1e6,
                        ));
                        *self.finish_note.lock().await = Some(format!(
                            "Yalnızca kill anları · {} bölüm",
                            cut.segments.len()
                        ));
                        for e in events.iter_mut() {
                            e.recording_time = e
                                .recording_time
                                .and_then(|t| crate::kill_cut::remap(t, &cut.segments));
                        }
                        video_duration = cut.duration.max(1.0);
                        segments = Some(cut.segments);
                    }
                    Err(e) => {
                        Self::append_log(&self.log_dir, &format!(
                            "⚠️ Kill bölümleri kesilemedi ({}); tüm maç kaydı saklandı.",
                            e
                        ));
                    }
                }
            }

            // Öne çıkan anlar yalnızca zaman aralığı olarak tutulur (zaman
            // çizelgesinde atlama noktaları). Kullanıcı istemedikçe ayrı klip
            // dosyası üretilmez; kayıt klasöründe yalnızca maç videosu durur.
            let placed: Vec<GameEvent> = if segments.is_some() {
                events.iter().filter(|e| e.recording_time.is_some()).cloned().collect()
            } else {
                events.clone()
            };
            let highlights = crate::highlights::HighlightEngine::calculate_merged_highlights(
                &match_id,
                &placed,
                video_duration,
            );

            let match_record = MatchRecord {
                match_id: match_id.clone(),
                recorded_at: chrono::Utc::now().to_rfc3339(),
                duration_seconds: video_duration,
                video_path: vpath.clone(),
                active_player: active_player.unwrap_or(ActivePlayer {
                    summoner_name: "Player".to_string(),
                    champion_name: "League of Legends".to_string(),
                }),
                events,
                highlights,
                creep_score: meta.creep_score,
                position: meta.position,
                game_mode: meta.game_mode,
                segments,
                size_bytes: 0,
            };

            if let Err(e) = self.db.save_match(&match_record) {
                eprintln!("[RiftPulse SQLite] Veritabanı kayıt hatası: {}", e);
            } else {
                println!("[RiftPulse SQLite] Maç başarıyla veritabanına kaydedildi.");
            }

            if let Ok(json_str) = serde_json::to_string_pretty(&match_record) {
                let _ = std::fs::write(&json_path, json_str);
            }

            // "Kayıt tamamlandı" bildirimi: bkz. desktop::spawn_state_monitor.
        }

        self.reset().await;

        Self::append_log(&self.log_dir,
            "✅ Kayıt ve özet klipler tamamlandı. Yeni maç bekleniyor.",
        );
    }

    /// Fragmented MP4'ü yeniden kodlamadan standart (faststart) MP4'e çevirir.
    ///
    /// Ham kayıtta ses `ts_ref` anında, görüntü ise FFmpeg ekranı yakalamaya
    /// başladığında (1-2 sn sonra) başlar. Bu baştaki yalnızca-ses bölümü
    /// kesilir; ses ile görüntünün birbirine göre konumu değişmez.
    ///
    /// Başarılıysa `(video süresi, baştan kesilen süre)` döndürür; başarısızsa
    /// orijinal dosyaya dokunmaz.
    pub async fn remux_to_standard_mp4(
        ffmpeg_bin: &str,
        video_path: &str,
        log_dir: &str,
        stems: &[crate::app_tracks::StemFile],
    ) -> Option<(f64, f64)> {
        let tmp_path = format!("{}.tmp", video_path);

        let mut probe = tokio::process::Command::new(ffmpeg_bin);
        #[cfg(windows)]
        probe.creation_flags(CREATE_NO_WINDOW);
        let probe_out = probe
            .args(["-hide_banner", "-i", video_path])
            .output()
            .await
            .ok()?;
        let probe_text = String::from_utf8_lossy(&probe_out.stderr);
        let total = parse_ffmpeg_duration(&probe_text)?;
        let lead = parse_video_lead(&probe_text);

        let existing_audio = crate::audio_graph::parse_tracks(&probe_text).len();
        let build = |stems: &[crate::app_tracks::StemFile]| {
            let mut cmd = tokio::process::Command::new(ffmpeg_bin);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.args(remux_args(video_path, lead, existing_audio, stems, &tmp_path));
            cmd
        };
        // +faststart kullanılmaz: dosyanın tamamını ikinci kez yazdırır ve
        // çok GB'lık kayıtlarda bekleme süresini iki katına çıkarır.
        let mut cmd = build(stems);
        let mut output = cmd.output().await.ok()?;
        if !output.status.success() && !stems.is_empty() {
            // Uygulama izleri yüzünden başarısız olduysa video kaybolmasın.
            Self::append_log(
                log_dir,
                &format!(
                    "⚠️ Uygulama izleri eklenemedi, yalnızca ana kayıt dönüştürülüyor: {}",
                    String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("")
                ),
            );
            output = build(&[]).output().await.ok()?;
        }
        if !output.status.success() {
            let _ = std::fs::remove_file(&tmp_path);
            Self::append_log(
                log_dir,
                "⚠️ MP4 remux başarısız; fragmented kayıt olduğu gibi bırakıldı.",
            );
            return None;
        }

        if let Err(e) = std::fs::rename(&tmp_path, video_path) {
            let _ = std::fs::remove_file(&tmp_path);
            Self::append_log(
                log_dir,
                &format!("⚠️ Remux dosyası yerine taşınamadı: {}", e),
            );
            return Some((total, 0.0));
        }

        let duration = (total - lead).max(0.0);
        Self::append_log(
            log_dir,
            &format!(
                "📦 Kayıt standart MP4'e çevrildi (süre: {:.1}s, açılış gecikmesi: {:.2}s).",
                duration, lead
            ),
        );
        Some((duration, lead))
    }

    async fn reset(&self) {
        self.manual_recording.store(false, Ordering::SeqCst);

        let mut state = self.state.lock().await;
        state.status = WatcherStatus::WaitingForGame;
        state.game_time = 0.0;
        state.event_count = 0;
        state.active_player = None;
        drop(state);

        *self.events.lock().await = Vec::new();
        *self.active_player_name.lock().await = None;
        *self.recording_start_time.lock().await = None;
        *self.video_path.lock().await = None;
        *self.game_pid.lock().await = None;
        *self.match_meta.lock().await = MatchMeta::default();
        *self.last_processed_event_id.lock().await = 0;
        *self.last_ult_on_cooldown.lock().await = false;
        *self.last_r_level.lock().await = 0;
        *self.event_counter.lock().await = 0;
        *self.game_end_detected.lock().await = false;
        self.skip_mic.store(false, Ordering::SeqCst);
        self.event_dedup_set.lock().await.clear();
        self.player_kills_history.lock().await.clear();
    }

    async fn add_event(&self, event: GameEvent) {
        println!(
            "[RiftPulse Olay] {:?} @ {:.1}s (Video: {:.1}s)",
            event.event_type,
            event.event_time,
            event.recording_time.unwrap_or(0.0)
        );
        self.events.lock().await.push(event);
    }

    async fn next_event_id(&self) -> u32 {
        let mut counter = self.event_counter.lock().await;
        *counter += 1;
        *counter
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use crate::encoder::EncoderType;

    fn plan(encoder: EncoderType, gpu_frames: bool) -> CapturePlan {
        CapturePlan { encoder, gpu_frames, gdigrab: false }
    }

    #[test]
    fn intel_downloads_frames_first() {
        // Arc B580'de GPU yolu ilk kareden sonra dondu; belleğe indiren yol önce.
        let plans = capture_plans(EncoderType::Qsv, false);
        assert_eq!(plans[0], plan(EncoderType::Qsv, false));
        assert_eq!(plans[1], plan(EncoderType::Qsv, true));
        let chain = video_filter_chain(&plans[0], 60, true, None, 2);
        assert!(chain.contains(",hwdownload,format=bgra,format=nv12,"));
        // Yedek: kareler GPU'da, Quick Sync'e eşlenir.
        let gpu = video_filter_chain(&plans[1], 60, true, None, 2);
        assert!(gpu.contains(",hwmap=derive_device=qsv,format=qsv,scale_qsv=format=nv12,"));
        assert!(!gpu.contains("hwdownload"));
    }

    #[test]
    fn intel_scaling_paths() {
        let plans = capture_plans(EncoderType::Qsv, true);
        let first = video_filter_chain(&plans[0], 60, false, Some(720), 2);
        assert!(first.contains(",hwdownload,format=bgra,scale=-2:720:flags=bicubic,format=nv12,"));
        let gpu = video_filter_chain(&plans[1], 60, false, Some(720), 2);
        assert!(gpu.contains("scale_qsv=w=-1:h=720:format=nv12"));
    }

    #[test]
    fn stalled_capture_is_detected_from_the_log() {
        // Arc B580'deki gerçek günlükten: ilk kareden sonra ilerlemiyor.
        let log = "frame=    0 fps=0.0 q=0.0 size=       0KiB
frame=    1 fps=1.0 q=20.0 size=       0KiB
frame=    1 fps=0.1 q=20.0 size=       0KiB elapsed=0:00:12.90    ";
        assert_eq!(last_frame_count(log), Some(1));
        assert_eq!(last_frame_count("frame= 4512 fps= 60 q=21.0"), Some(4512));
        assert_eq!(last_frame_count("Input #0, s16le"), None);
    }

    #[test]
    fn nvidia_scaling_still_downloads() {
        let plans = capture_plans(EncoderType::Nvenc, true);
        assert_eq!(plans[0], plan(EncoderType::Nvenc, false));
        assert_eq!(capture_plans(EncoderType::Nvenc, false)[0], plan(EncoderType::Nvenc, true));
        let chain = video_filter_chain(&plan(EncoderType::Nvenc, true), 60, true, None, 2);
        assert!(!chain.contains("hwmap") && !chain.contains("hwdownload"));
    }

    #[test]
    fn fallbacks_end_with_software_and_gdi() {
        let plans = capture_plans(EncoderType::Qsv, false);
        let last = plans.last().unwrap();
        assert_eq!(last.encoder, EncoderType::Software);
        assert!(last.gdigrab);
    }
}
