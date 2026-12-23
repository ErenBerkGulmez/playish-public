//! Tek bir uygulamanın sesini (ör. yalnızca oyun veya yalnızca Discord) yakalar.
//!
//! Windows'un süreç loopback API'si kullanılır (`ActivateAudioInterfaceAsync` +
//! `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`; Windows 10 20H1+/Windows 11).
//! Hedef sürecin ve alt süreçlerinin çaldığı ses, diğer uygulamalardan ayrı
//! gelir. Oyunun sürecine dokunulmaz; yalnızca Windows ses sistemi okunur
//! (OBS'in "Uygulama Sesi Yakalama" özelliğiyle aynı yöntem).
//!
//! Tamponlar `audio::start_pcm_capture` ile aynı biçimde, ilk örneklerinin
//! duvar saati anıyla birlikte 16-bit PCM olarak gönderilir.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;

/// Yakalamayı arka planda başlatır; ses istemcisi açılamazsa hata döner.
/// `peak`, şimdiye kadarki en yüksek örnek değerini (0–32767) tutar; hiç ses
/// çıkarmayan uygulamaların izi buna bakılarak atılır.
pub fn start_process_capture(
    pid: u32,
    volume: f32,
    tx: Sender<(f64, Vec<u8>)>,
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU32>,
) -> Result<(), String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        imp::capture_thread(pid, volume, tx, stop, peak, ready_tx);
    });
    ready_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .map_err(|_| "Windows ses istemcisi yanıt vermedi.".to_string())?
}

/// Çalışan bir süreç.
#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: u32,
    pub exe: String,
}

pub fn process_snapshot() -> Vec<ProcessInfo> {
    imp::list_processes()
        .into_iter()
        .map(|(pid, parent, exe)| ProcessInfo { pid, parent, exe })
        .collect()
}

/// Herhangi bir ses aygıtında ses oturumu açmış süreçler (sistem sesleri hariç).
/// Ses çalan her uygulamanın bir oturumu vardır; çalmadığı anda da kalabilir.
pub fn audio_session_pids() -> Vec<u32> {
    imp::audio_session_pids()
}

/// `pid`'den yukarı, aynı exe adını taşıyan en üst süreç. Çok süreçli
/// uygulamalarda (Chrome, Discord) sesin tamamı bu sürecin ağacındadır.
pub fn app_root(procs: &[ProcessInfo], pid: u32) -> u32 {
    let find = |p: u32| procs.iter().find(|i| i.pid == p);
    let Some(mut current) = find(pid) else {
        return pid;
    };
    for _ in 0..64 {
        match find(current.parent) {
            Some(parent)
                if parent.pid != current.pid && parent.exe.eq_ignore_ascii_case(&current.exe) =>
            {
                current = parent
            }
            _ => break,
        }
    }
    current.pid
}

/// `ancestor`, `pid`'in kendisi ya da atalarından biri mi?
pub fn is_in_tree(procs: &[ProcessInfo], pid: u32, ancestor: u32) -> bool {
    let mut current = pid;
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match procs.iter().find(|i| i.pid == current) {
            Some(info) if info.parent != current && info.parent != 0 => current = info.parent,
            _ => return false,
        }
    }
    false
}

/// Bir programın kök sürecinin PID'i (alt süreçleri kendisinden doğan süreç).
/// Discord gibi çok süreçli uygulamalarda tüm ses bu ağacın içindedir.
pub fn find_root_process(exe_names: &[&str]) -> Option<u32> {
    let procs = imp::list_processes();
    let is_target = |name: &str| exe_names.iter().any(|n| n.eq_ignore_ascii_case(name));
    let targets: Vec<&(u32, u32, String)> = procs.iter().filter(|(_, _, n)| is_target(n)).collect();
    targets
        .iter()
        .find(|(_, parent, _)| {
            !procs
                .iter()
                .any(|(pid, _, name)| pid == parent && is_target(name))
        })
        .map(|(pid, _, _)| *pid)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::{implement, Interface, Ref, HRESULT};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::{
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
        IAudioCaptureClient, IAudioClient, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS,
        AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVE_FORMAT_PCM,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, BLOB, COINIT_MULTITHREADED};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;

    /// Etkinleştirme bitince olay tetikleyen tamamlama nesnesi. Ses sistemi
    /// onu başka bir iş parçacığından çağırdığı için "agile" olmalıdır;
    /// `implement` IAgileObject'i kendisi ekler (elle eklemek nesneyi bozar).
    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Completion {
        done: HANDLE,
    }

    impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
        fn ActivateCompleted(
            &self,
            _op: Ref<IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            unsafe { SetEvent(self.done) }
        }
    }

    struct Event(HANDLE);
    impl Drop for Event {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn activate(pid: u32) -> Result<IAudioClient, String> {
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        // PROPVARIANT'in Drop'u PropVariantClear çağırıp blob'u CoTaskMemFree ile
        // serbest bırakmaya çalışır; blob burada yığında olduğundan bu yığını
        // bozar. Bellek bize ait, temizlenmemeli.
        let prop = std::mem::ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB {
                            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                            pBlobData: &params as *const _ as *mut u8,
                        },
                    },
                }),
            },
        });

        unsafe {
            let done = Event(CreateEventW(None, false, false, None).map_err(|e| e.to_string())?);
            let handler: IActivateAudioInterfaceCompletionHandler =
                Completion { done: done.0 }.into();
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*prop),
                &handler,
            )
            .map_err(|e| format!("etkinleştirilemedi ({})", e))?;

            if WaitForSingleObject(done.0, 5000) != WAIT_OBJECT_0 {
                return Err("etkinleştirme zaman aşımına uğradı".into());
            }

            let mut hr = HRESULT(0);
            let mut unknown = None;
            op.GetActivateResult(&mut hr, &mut unknown)
                .map_err(|e| e.to_string())?;
            hr.ok().map_err(|e| format!("etkinleştirilemedi ({})", e))?;
            unknown
                .ok_or_else(|| "ses istemcisi alınamadı".to_string())?
                .cast::<IAudioClient>()
                .map_err(|e| e.to_string())
        }
    }

    /// Ses kartının saatinden (QPC, 100 ns) duvar saatine çevirmek için.
    fn qpc_100ns_now() -> u64 {
        unsafe {
            let mut now = 0i64;
            let mut freq = 0i64;
            let _ = QueryPerformanceCounter(&mut now);
            let _ = QueryPerformanceFrequency(&mut freq);
            if freq <= 0 {
                return 0;
            }
            ((now as i128) * 10_000_000 / freq as i128) as u64
        }
    }

    fn epoch_now() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    pub fn capture_thread(
        pid: u32,
        volume: f32,
        tx: Sender<(f64, Vec<u8>)>,
        stop: Arc<AtomicBool>,
        peak: Arc<AtomicU32>,
        ready: Sender<Result<(), String>>,
    ) {
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED);
            let result = run(pid, volume, &tx, &stop, &peak, &ready);
            if let Err(e) = result {
                let _ = ready.send(Err(e.clone()));
                eprintln!("[RiftPulse Audio] Uygulama sesi (PID {}): {}", pid, e);
            }
            if com.is_ok() {
                CoUninitialize();
            }
        }
    }

    unsafe fn run(
        pid: u32,
        volume: f32,
        tx: &Sender<(f64, Vec<u8>)>,
        stop: &AtomicBool,
        peak: &AtomicU32,
        ready: &Sender<Result<(), String>>,
    ) -> Result<(), String> {
        let client = activate(pid)?;

        let block_align = CHANNELS * 2;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * block_align as u32,
            nBlockAlign: block_align,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        unsafe {
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                    200_000, // 20 ms
                    0,
                    &format,
                    None,
                )
                .map_err(|e| format!("başlatılamadı ({})", e))?;

            let event = Event(CreateEventW(None, false, false, None).map_err(|e| e.to_string())?);
            client.SetEventHandle(event.0).map_err(|e| e.to_string())?;
            let capture: IAudioCaptureClient = client.GetService().map_err(|e| e.to_string())?;
            client.Start().map_err(|e| e.to_string())?;
            let _ = ready.send(Ok(()));

            let bytes_per_frame = block_align as usize;
            'outer: while !stop.load(Ordering::SeqCst) {
                WaitForSingleObject(event.0, 100);
                loop {
                    let packet = match capture.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(_) => break 'outer, // süreç kapandı veya aygıt değişti
                    };
                    if packet == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    let mut qpc = 0u64;
                    if capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))
                        .is_err()
                    {
                        break 'outer;
                    }

                    let len = frames as usize * bytes_per_frame;
                    let mut bytes = vec![0u8; len];
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !data.is_null() {
                        let src = std::slice::from_raw_parts(data as *const i16, len / 2);
                        let mut chunk_peak = 0u32;
                        for (i, &s) in src.iter().enumerate() {
                            let v = (s as f32 * volume).clamp(-32768.0, 32767.0) as i16;
                            chunk_peak = chunk_peak.max(v.unsigned_abs() as u32);
                            bytes[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                        }
                        peak.fetch_max(chunk_peak, Ordering::Relaxed);
                    }
                    let _ = capture.ReleaseBuffer(frames);

                    // İlk örneğin yakalandığı an: şimdiki zamandan, örneğin
                    // QPC damgasıyla şimdi arasındaki fark kadar önce.
                    let now = qpc_100ns_now();
                    let age = if qpc > 0 && now >= qpc {
                        ((now - qpc) as f64 / 10_000_000.0).min(0.5)
                    } else {
                        frames as f64 / SAMPLE_RATE as f64
                    };
                    if tx.send((epoch_now() - age, bytes)).is_err() {
                        break 'outer;
                    }
                }
            }
            let _ = client.Stop();
        }
        Ok(())
    }

    pub fn audio_session_pids() -> Vec<u32> {
        use windows::Win32::Media::Audio::{
            eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

        let mut pids = Vec::new();
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut collect = || -> windows::core::Result<()> {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
                for d in 0..devices.GetCount()? {
                    let Ok(device) = devices.Item(d) else {
                        continue;
                    };
                    let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
                    else {
                        continue;
                    };
                    let Ok(sessions) = manager.GetSessionEnumerator() else {
                        continue;
                    };
                    for i in 0..sessions.GetCount().unwrap_or(0) {
                        let Ok(control) = sessions.GetSession(i) else {
                            continue;
                        };
                        let Ok(control) = control.cast::<IAudioSessionControl2>() else {
                            continue;
                        };
                        // S_OK: sistem sesleri oturumu (Windows bildirim sesleri)
                        if control.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
                            continue;
                        }
                        if let Ok(pid) = control.GetProcessId() {
                            if pid > 4 && !pids.contains(&pid) {
                                pids.push(pid);
                            }
                        }
                    }
                }
                Ok(())
            };
            let _ = collect();
            if com.is_ok() {
                CoUninitialize();
            }
        }
        pids
    }

    /// (PID, üst PID, exe adı)
    pub fn list_processes() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    out.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn capture_thread(
        _pid: u32,
        _volume: f32,
        _tx: Sender<(f64, Vec<u8>)>,
        _stop: Arc<AtomicBool>,
        _peak: Arc<AtomicU32>,
        ready: Sender<Result<(), String>>,
    ) {
        let _ = ready.send(Err(
            "Uygulama sesi yakalama yalnızca Windows'ta desteklenir.".into(),
        ));
    }

    pub fn list_processes() -> Vec<(u32, u32, String)> {
        Vec::new()
    }

    pub fn audio_session_pids() -> Vec<u32> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_some_running_root_process() {
        // Testi çalıştıran süreç her zaman listededir.
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().to_string();
        assert!(find_root_process(&[&name]).is_some());
    }
}

#[cfg(all(test, windows))]
mod live_tests {
    use super::*;

    /// Gerçek bir süreçten ses yakalar: ayrı bir PowerShell süreci sessiz bir
    /// ton çalar, yalnızca o sürecin sesi alınır. Hoparlörden kısa bir ses
    /// çıkardığı için elle çalıştırılır: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn captures_only_the_target_process() {
        let dir = std::env::temp_dir().join("playish_app_audio_test");
        let _ = std::fs::create_dir_all(&dir);
        let wav = dir.join("tone.wav");
        let ok = std::process::Command::new(std::path::absolute("bin/ffmpeg.exe").unwrap())
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("sine=f=440:d=4,volume=0.05")
            .args(["-ac", "2", "-ar", "48000", "-y"])
            .arg(&wav)
            .status()
            .unwrap()
            .success();
        assert!(ok);

        let mut player = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command"])
            .arg(format!(
                "(New-Object Media.SoundPlayer '{}').PlaySync()",
                wav.display()
            ))
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(800));

        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        start_process_capture(player.id(), 1.0, tx, stop.clone(), Default::default())
            .expect("capture should start");
        // Aynı anda ses çalmayan ayrı bir süreci dinle: tonu duymamalı. (Bu testin
        // kendi süreci olmaz; ton çalan PowerShell onun alt süreci, ağaca dahil.)
        let mut idle = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 5"])
            .spawn()
            .unwrap();
        let (quiet_tx, quiet_rx) = std::sync::mpsc::channel();
        start_process_capture(idle.id(), 1.0, quiet_tx, stop.clone(), Default::default())
            .expect("capture should start");
        std::thread::sleep(std::time::Duration::from_millis(2000));
        stop.store(true, Ordering::SeqCst);
        let _ = player.kill();
        let _ = idle.kill();

        let mut quiet_peak = 0i16;
        while let Ok((_, bytes)) = quiet_rx.try_recv() {
            for c in bytes.chunks_exact(2) {
                quiet_peak = quiet_peak.max(i16::from_le_bytes([c[0], c[1]]).saturating_abs());
            }
        }

        let mut frames = 0usize;
        let mut peak = 0i16;
        let mut first_t = None;
        while let Ok((t, bytes)) = rx.try_recv() {
            first_t.get_or_insert(t);
            frames += bytes.len() / 4;
            for c in bytes.chunks_exact(2) {
                peak = peak.max(i16::from_le_bytes([c[0], c[1]]).saturating_abs());
            }
        }
        println!(
            "frames={} ({:.2}s) peak={} quiet_peak={}",
            frames,
            frames as f64 / 48000.0,
            peak,
            quiet_peak
        );
        assert!(frames > 48_000, "en az 1 sn ses gelmeli");
        assert!(peak > 50, "ton duyulmalı (peak {})", peak);
        // ±1-2: Windows'un biçim dönüştürmesinin yuvarlama gürültüsü (~-90 dB).
        assert!(
            quiet_peak <= 2,
            "başka sürecin sesi sızmamalı (peak {})",
            quiet_peak
        );
        let age = super::imp_epoch_now_for_test() - first_t.unwrap();
        assert!(
            age > 1.0 && age < 3.5,
            "zaman damgası makul olmalı ({:.2}s önce)",
            age
        );
    }
}

#[cfg(test)]
fn imp_epoch_now_for_test() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[cfg(all(test, windows))]
mod session_tests {
    use super::*;

    /// Bu bilgisayarda ses oturumu olan uygulamaları listeler (elle: --ignored).
    #[test]
    #[ignore]
    fn lists_audio_sessions() {
        let procs = process_snapshot();
        let pids = audio_session_pids();
        for pid in &pids {
            let exe = procs
                .iter()
                .find(|p| p.pid == *pid)
                .map(|p| p.exe.clone())
                .unwrap_or_default();
            let root = app_root(&procs, *pid);
            let root_exe = procs
                .iter()
                .find(|p| p.pid == root)
                .map(|p| p.exe.clone())
                .unwrap_or_default();
            println!(
                "SESSION pid={} exe={} -> root={} ({})",
                pid, exe, root, root_exe
            );
        }
        assert!(!procs.is_empty());
    }
}
