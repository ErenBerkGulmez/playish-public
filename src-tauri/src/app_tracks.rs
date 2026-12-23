//! Kayıt sırasında ses çalan her uygulamayı ayrı bir ize kaydeder.
//!
//! Birkaç saniyede bir Windows ses oturumları taranır; yeni bir uygulama
//! (Spotify, Chrome, Discord, oyun...) görülünce sesi `app_audio` ile kendi
//! sürecinden yakalanır ve ayrı bir geçici dosyaya (AAC) yazılır. MP4'e kayıt
//! başladıktan sonra iz eklenemediği için bu dosyalar maç bitince remux
//! adımında videoya eklenir (bkz. `GameWatcher::remux_to_standard_mp4`).
//!
//! Her dosya, ana kayıtla aynı zaman sözleşmesini kullanır: örnekler `ts_ref`
//! anından itibaren sayılır; uygulama sonradan açılmışsa baş tarafı sessizdir.
//! Hiç ses çıkarmayan uygulamaların izi sonunda atılır.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app_audio::{self, ProcessInfo};
use crate::audio::{AudioCaptureSession, CaptureSource};

/// Yeni uygulamalar bu aralıkla aranır.
const SCAN_INTERVAL: Duration = Duration::from_secs(1);
/// Bir kayıtta en fazla bu kadar ayrı uygulama izi.
const MAX_TRACKS: usize = 12;
/// Bu tepe değerinin altında kalan iz sessiz sayılır (~-60 dBFS).
const AUDIBLE_PEAK: u32 = 32;

/// Diğer uygulamaların sesini kendi üzerinden geçiren ses yönlendiricileri.
/// Bunların izi her şeyi ikinci kez içerirdi.
const AUDIO_ROUTERS: &[&str] = &[
    "nvidia broadcast.exe",
    "nvidia rtx voice.exe",
    "rtx voice.exe",
    "steelseriessonar.exe",
    "steelseriesgg.exe",
    "steelseriesengine.exe",
    "voicemeeter.exe",
    "voicemeeterpro.exe",
    "voicemeeter8.exe",
    "voicemeeter8x64.exe",
    "voicemeeterpro_x64.exe",
    "voicemeeter_x64.exe",
    "krisp.exe",
    "wavelink.exe",
    "elgato wave link.exe",
    "audiodg.exe",
];

/// Remux'ta videoya eklenecek bir uygulama izi.
#[derive(Clone, Debug)]
pub struct StemFile {
    /// "game", "discord" ya da "app:<exe>"; MP4'te `handler_name=playish:<key>`
    pub key: String,
    pub title: String,
    pub path: PathBuf,
}

/// Exe adından iz anahtarı ve görünen ad.
pub fn app_identity(exe: &str) -> (String, String) {
    let stem = exe
        .strip_suffix(".exe")
        .or_else(|| exe.strip_suffix(".EXE"))
        .unwrap_or(exe);
    let lower = stem.to_ascii_lowercase();
    let known = |key: &str, title: &str| (key.to_string(), title.to_string());
    match lower.as_str() {
        "league of legends" => known("game", "Oyun"),
        "discord" | "discordptb" | "discordcanary" => known("discord", "Discord"),
        "spotify" => known("app:spotify", "Spotify"),
        "chrome" => known("app:chrome", "Chrome"),
        "msedge" => known("app:msedge", "Edge"),
        "firefox" => known("app:firefox", "Firefox"),
        "opera" => known("app:opera", "Opera"),
        "brave" => known("app:brave", "Brave"),
        "steam" | "steamwebhelper" => known("app:steam", "Steam"),
        "leagueclientux" | "leagueclientuxrender" | "leagueclient" => {
            known("app:leagueclient", "LoL İstemcisi")
        }
        "riotclientservices" | "riotclientux" => known("app:riotclient", "Riot İstemcisi"),
        _ => {
            let key: String = lower
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            let mut title = stem.to_string();
            if let Some(first) = title.get(..1) {
                title = first.to_uppercase() + &title[1..];
            }
            (format!("app:{}", key), title)
        }
    }
}

/// Kayıt edilecek uygulama kökleri: ses oturumu olan süreçlerin, aynı exe'li
/// en üst süreci. Bizim uygulamamız, ses yönlendiriciler ve başka bir adayın
/// atası olan kökler (ağacı o adayın sesini de içerirdi) elenir.
pub fn candidate_roots(procs: &[ProcessInfo], session_pids: &[u32], own_pid: u32) -> Vec<u32> {
    let exe_of = |pid: u32| {
        procs
            .iter()
            .find(|p| p.pid == pid)
            .map(|p| p.exe.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let mut roots: Vec<u32> = Vec::new();
    for &pid in session_pids {
        if app_audio::is_in_tree(procs, pid, own_pid) {
            continue;
        }
        let root = app_audio::app_root(procs, pid);
        if AUDIO_ROUTERS.contains(&exe_of(root).as_str()) || roots.contains(&root) {
            continue;
        }
        roots.push(root);
    }
    let all = roots.clone();
    roots.retain(|&r| {
        !all.iter()
            .any(|&o| o != r && app_audio::is_in_tree(procs, o, r))
    });
    roots
}

struct Running {
    key: String,
    title: String,
    path: PathBuf,
    session: AudioCaptureSession,
    ffmpeg: std::process::Child,
}

/// Arka planda çalışan uygulama izi kaydedicisi.
pub struct AppTrackRecorder {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<Vec<StemFile>>>,
}

pub struct RecorderConfig {
    pub ffmpeg_bin: String,
    /// Geçici iz dosyalarının klasörü (kayıt klasörü dışında).
    pub dir: PathBuf,
    pub ts_ref: f64,
    pub volume: f32,
    pub bitrate_kbps: u32,
    /// Bu süreç ağacındaki sesler kaydedilmez (uygulamanın kendisi).
    pub own_pid: u32,
}

impl AppTrackRecorder {
    pub fn start(config: RecorderConfig, log: impl Fn(String) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || run(config, stop_thread, log));
        Self {
            stop,
            handle: Some(handle),
        }
    }

    /// Kaydı durdurur; ses içeren izlerin dosyalarını döndürür (sessizler silinir).
    pub fn finish(mut self) -> Vec<StemFile> {
        self.stop.store(true, Ordering::SeqCst);
        self.handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

impl Drop for AppTrackRecorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run(config: RecorderConfig, stop: Arc<AtomicBool>, log: impl Fn(String)) -> Vec<StemFile> {
    let _ = std::fs::create_dir_all(&config.dir);
    let mut running: Vec<Running> = Vec::new();
    let mut seen_roots: Vec<u32> = Vec::new();
    let mut last_scan: Option<Instant> = None;

    while !stop.load(Ordering::SeqCst) {
        if last_scan
            .map(|t| t.elapsed() >= SCAN_INTERVAL)
            .unwrap_or(true)
        {
            last_scan = Some(Instant::now());
            let procs = app_audio::process_snapshot();
            let sessions = app_audio::audio_session_pids();
            for root in candidate_roots(&procs, &sessions, config.own_pid) {
                if seen_roots.contains(&root) || running.len() >= MAX_TRACKS {
                    continue;
                }
                seen_roots.push(root);
                let exe = procs
                    .iter()
                    .find(|p| p.pid == root)
                    .map(|p| p.exe.clone())
                    .unwrap_or_default();
                let (mut key, title) = app_identity(&exe);
                // Aynı programdan ikinci bir kök (ör. iki Chrome profili)
                let n = running.iter().filter(|r| r.key.starts_with(&key)).count();
                if n > 0 {
                    key = format!("{}-{}", key, n + 1);
                }
                match start_track(&config, root, &key, &title) {
                    Ok(track) => {
                        log(format!("🎚️ Ayrı iz: {} ({}, PID {})", title, exe, root));
                        running.push(track);
                    }
                    Err(e) => log(format!("⚠️ {} sesi ayrı kaydedilemedi: {}", title, e)),
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    // Durdur: önce yakalama, sonra kodlayıcıların dosyayı düzgün kapatması.
    for t in &running {
        t.session.stop();
    }
    let mut out = Vec::new();
    for mut t in running {
        if let Some(mut stdin) = t.ffmpeg.stdin.take() {
            let _ = stdin.write_all(b"q\n");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(t.ffmpeg.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = t.ffmpeg.kill();
        let _ = t.ffmpeg.wait();

        let audible = t.session.peak.load(Ordering::Relaxed) >= AUDIBLE_PEAK;
        let written = std::fs::metadata(&t.path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);
        if audible && written {
            out.push(StemFile {
                key: t.key,
                title: t.title,
                path: t.path,
            });
        } else {
            let _ = std::fs::remove_file(&t.path);
        }
    }
    out
}

fn start_track(
    config: &RecorderConfig,
    pid: u32,
    key: &str,
    title: &str,
) -> Result<Running, String> {
    let session = crate::audio::start_pcm_capture(
        CaptureSource::Application { pid, label: title },
        config.volume,
        config.ts_ref,
    )?;
    let file_key: String = key
        .chars()
        .map(|c| if c == ':' { '_' } else { c })
        .collect();
    let path = config.dir.join(format!("{}.m4a", file_key));

    // Ana kayıttaki ses zinciriyle aynı zaman damgalama (bkz. watcher).
    let resample = crate::audio_graph::input_chain(session.sample_rate, config.ts_ref);
    let mut cmd = std::process::Command::new(&config.ffmpeg_bin);
    crate::encoder::hide_console(&mut cmd);
    cmd.args(["-hide_banner", "-loglevel", "error", "-copyts"])
        .args(["-thread_queue_size", "1024", "-f", "s16le"])
        .args(["-ar", &session.sample_rate.to_string()])
        .args(["-ac", &session.channels.to_string()])
        .args(["-i", &format!("tcp://127.0.0.1:{}", session.port)])
        .args(["-af", &resample])
        .args(["-c:a", "aac", "-b:a", &format!("{}k", config.bitrate_kbps)])
        .args(["-output_ts_offset", &format!("-{:.3}", config.ts_ref)])
        // Parçalı yazılır: kayıt yarıda kesilse de okunabilir kalır.
        .args([
            "-f",
            "mp4",
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
        ])
        .args(["-frag_duration", "1000000", "-y"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let ffmpeg = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            session.stop();
            return Err(format!("FFmpeg başlatılamadı: {}", e));
        }
    };
    crate::process_job::assign_std_child(&ffmpeg);

    Ok(Running {
        key: key.to_string(),
        title: title.to_string(),
        path,
        session,
        ffmpeg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, parent: u32, exe: &str) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent,
            exe: exe.to_string(),
        }
    }

    #[test]
    fn identities() {
        assert_eq!(app_identity("League of Legends.exe").0, "game");
        assert_eq!(
            app_identity("Discord.exe"),
            ("discord".into(), "Discord".into())
        );
        assert_eq!(app_identity("Spotify.exe").1, "Spotify");
        assert_eq!(app_identity("vlc.exe"), ("app:vlc".into(), "Vlc".into()));
        assert_eq!(app_identity("My Game.exe").0, "app:my-game");
    }

    #[test]
    fn roots_are_grouped_and_filtered() {
        let procs = vec![
            p(1, 0, "explorer.exe"),
            p(10, 1, "chrome.exe"),
            p(11, 10, "chrome.exe"), // ses servisi
            p(20, 1, "Discord.exe"),
            p(21, 20, "Discord.exe"),
            p(30, 1, "NVIDIA Broadcast.exe"),
            p(40, 1, "playish.co.exe"),
            p(41, 40, "msedgewebview2.exe"),
            p(50, 1, "LeagueClient.exe"),
            p(51, 50, "League of Legends.exe"),
        ];
        let sessions = [11, 21, 30, 41, 50, 51];
        let roots = candidate_roots(&procs, &sessions, 40);
        // Chrome ve Discord en üst süreçte toplanır; Broadcast ve bizim oynatıcı
        // elenir; oyunu da içeren LoL istemcisi ağacı elenir, oyun kalır.
        assert_eq!(roots, vec![10, 20, 51]);
    }

    /// Kayıttaki yolun aynısı: ana kayıt (karışım + mikrofon, parçalı MP4) ve
    /// kaydedicinin yazdığı biçimde iki uygulama izi → remux → izler, adları ve
    /// süreleri doğru olmalı; Spotify kapalı klip tek izli çıkmalı.
    #[test]
    fn stems_are_merged_into_the_video_by_remux() {
        use crate::audio_graph::{self, Role};
        let ffmpeg = std::path::absolute("bin/ffmpeg.exe").unwrap();
        if !ffmpeg.exists() {
            eprintln!("bin/ffmpeg.exe yok; test atlandı");
            return;
        }
        let dir = std::env::temp_dir().join("playish_stem_merge_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ts_ref = 1000.0;
        let resample = audio_graph::input_chain(48_000, ts_ref);
        let run = |args: Vec<String>| {
            let out = std::process::Command::new(&ffmpeg)
                .args(&args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stderr).to_string()
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();

        // Ana kayıt: masaüstü + mikrofon, 3 sn; video 0.5 sn sonra başlıyor (lead).
        let raw = dir.join("match.mp4");
        let graph = audio_graph::build(
            &[
                (Role::Desktop, resample.as_str(), None),
                (Role::Mic, resample.as_str(), None),
            ],
            true,
        )
        .unwrap();
        let mut args = s(&["-hide_banner", "-loglevel", "error", "-copyts"]);
        args.extend(s(&[
            "-f",
            "lavfi",
            "-i",
            "sine=f=300:d=3",
            "-f",
            "lavfi",
            "-i",
            "sine=f=400:d=3",
        ]));
        args.extend(s(&["-f", "lavfi", "-i", "testsrc2=s=320x240:r=30:d=2.5"]));
        args.extend(s(&[
            "-filter_complex",
            &format!("[2:v]setpts=PTS+{}/TB,format=yuv420p[v]", ts_ref + 0.5),
        ]));
        args.extend(s(&["-filter_complex", &graph.filter, "-map", "[v]"]));
        for (i, (label, key)) in graph.outputs.iter().enumerate() {
            args.extend([
                "-map".into(),
                label.clone(),
                format!("-metadata:s:a:{}", i),
                format!(
                    "handler_name={}",
                    audio_graph::handler_for(key, audio_graph::title_for(key))
                ),
            ]);
        }
        args.extend(s(&[
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
            "-output_ts_offset",
            "-1000.000",
        ]));
        args.extend(s(&[
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
            "-y",
        ]));
        args.push(raw.to_string_lossy().to_string());
        run(args);

        // Uygulama izleri: kaydedicideki (start_track) zincirle, PCM yerine ton.
        let mut stems = Vec::new();
        for (key, title, freq) in [("game", "Oyun", 500), ("app:spotify", "Spotify", 600)] {
            let path = dir.join(format!("{}.m4a", key.replace(':', "_")));
            let mut a = s(&["-hide_banner", "-loglevel", "error", "-copyts"]);
            a.extend(s(&[
                "-f",
                "lavfi",
                "-i",
                &format!("sine=f={}:d=3", freq),
                "-af",
                &resample,
            ]));
            a.extend(s(&[
                "-c:a",
                "aac",
                "-output_ts_offset",
                "-1000.000",
                "-f",
                "mp4",
            ]));
            a.extend(s(&[
                "-movflags",
                "+frag_keyframe+empty_moov+default_base_moof",
            ]));
            a.extend(s(&["-frag_duration", "1000000", "-y"]));
            a.push(path.to_string_lossy().to_string());
            run(a);
            stems.push(StemFile {
                key: key.into(),
                title: title.into(),
                path,
            });
        }

        // Remux (watcher ile aynı argümanlar)
        let probe = |p: &std::path::Path| {
            let out = std::process::Command::new(&ffmpeg)
                .arg("-hide_banner")
                .arg("-i")
                .arg(p)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stderr).to_string()
        };
        let raw_probe = probe(&raw);
        let existing = audio_graph::parse_tracks(&raw_probe).len();
        assert_eq!(existing, 2);
        let fixed = dir.join("fixed.mp4");
        let mut remux = vec!["-loglevel".to_string(), "error".to_string()];
        remux.extend(crate::watcher::remux_args(
            &raw.to_string_lossy(),
            0.5,
            existing,
            &stems,
            &fixed.to_string_lossy(),
        ));
        run(remux);

        let fixed_probe = probe(&fixed);
        let tracks = audio_graph::parse_tracks(&fixed_probe);
        let keys: Vec<(String, String)> = tracks
            .iter()
            .map(|t| {
                t.as_ref()
                    .map(|t| (t.key.clone(), t.title.clone()))
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                ("mix".into(), "Karışık".into()),
                ("mic".into(), "Mikrofon".into()),
                ("game".into(), "Oyun".into()),
                ("app:spotify".into(), "Spotify".into()),
            ]
        );
        let dur = crate::watcher::parse_ffmpeg_duration(&fixed_probe).unwrap();
        assert!((2.3..=2.7).contains(&dur), "süre {:.2}", dur);

        // Spotify kapalı klip: karışım değil, oyun + mikrofon tek izde
        let clip = dir.join("clip.mp4");
        let mut c = s(&["-hide_banner", "-loglevel", "error", "-ss", "0.5", "-i"]);
        c.push(fixed.to_string_lossy().to_string());
        c.extend(s(&["-t", "1", "-map", "0:v:0"]));
        c.extend(audio_graph::clip_audio_args(
            &tracks,
            Some(&[
                audio_graph::ClipTrack {
                    index: 1,
                    volume: 1.0,
                },
                audio_graph::ClipTrack {
                    index: 2,
                    volume: 0.4,
                },
            ]),
        ));
        c.extend(s(&["-c:v", "libx264", "-c:a", "aac", "-y"]));
        c.push(clip.to_string_lossy().to_string());
        run(c);
        assert_eq!(audio_graph::parse_tracks(&probe(&clip)).len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, windows))]
mod live_tests {
    use super::*;

    /// Gerçek kaydedici: ton çalan bir süreci kendisi bulmalı, ayrı dosyaya
    /// kaydetmeli; sessiz oturumları atmalı. Ses çıkardığı için: --ignored.
    #[test]
    #[ignore]
    fn recorder_finds_and_records_a_playing_app() {
        let ffmpeg = std::path::absolute("bin/ffmpeg.exe").unwrap();
        let dir = std::env::temp_dir().join("playish_recorder_live");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        assert!(std::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:d=6,volume=0.05"
            ])
            .args(["-ac", "2", "-ar", "48000", "-y"])
            .arg(&wav)
            .status()
            .unwrap()
            .success());

        let ts_ref = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let recorder = AppTrackRecorder::start(
            RecorderConfig {
                ffmpeg_bin: ffmpeg.to_string_lossy().to_string(),
                dir: dir.join("stems"),
                ts_ref,
                volume: 1.0,
                bitrate_kbps: 128,
                // Ton çalan PowerShell bu testin alt süreci; testi "kendi
                // uygulamamız" sayarsak onu da eleriz.
                own_pid: u32::MAX,
            },
            |m| println!("LOG {}", m),
        );
        // Kayıt başladıktan sonra açılan uygulama (ortada başlayan iz)
        std::thread::sleep(Duration::from_millis(1500));
        let mut player = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command"])
            .arg(format!(
                "(New-Object Media.SoundPlayer '{}').PlaySync()",
                wav.display()
            ))
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(5500));
        let stems = recorder.finish();
        let _ = player.kill();

        for s in &stems {
            let out = std::process::Command::new(&ffmpeg)
                .arg("-hide_banner")
                .arg("-i")
                .arg(&s.path)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stderr);
            println!(
                "STEM {} ({}) dur={:?}",
                s.title,
                s.key,
                crate::watcher::parse_ffmpeg_duration(&text)
            );
        }
        assert!(
            stems.iter().any(|s| s.key == "app:powershell"),
            "ton çalan PowerShell izi bulunmalı"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
