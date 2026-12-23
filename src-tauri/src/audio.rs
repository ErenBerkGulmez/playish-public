use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDevicesInfo {
    pub default_output: String,
    pub output_devices: Vec<String>,
    pub input_devices: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub record_desktop: bool,
    pub record_microphone: bool,
    pub selected_microphone: Option<String>,
    /// Sesi kaydedilecek çıkış aygıtı (kulaklık/hoparlör). None = Windows varsayılanı.
    pub selected_output: Option<String>,
    pub desktop_volume: f32,
    pub mic_volume: f32,
    /// Mikrofondaki arka plan gürültüsünü (fan, uğultu, klavye) bastırma düzeyi.
    pub noise_suppression: NoiseSuppression,
    /// Oyun, Discord ve mikrofonu karışımın yanında ayrı izlere de kaydet.
    pub separate_tracks: bool,
}

/// Mikrofon gürültü bastırma seçenekleri, hafiften güçlüye.
/// Eski sürümlerin kaydettiği değerler (`Low`, `Medium`, `Strong`) takma adlarla okunur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoiseSuppression {
    Off,
    #[serde(alias = "Low")]
    Light,
    #[serde(alias = "Medium")]
    ClassicStrong,
    RnnoiseNatural,
    #[serde(alias = "Strong")]
    Rnnoise,
    RnnoiseGate,
    Maximum,
}

/// RNNoise modelinin dosya adı; FFmpeg bu klasörde çalıştırılır ki filtre
/// grafiğinde Windows yolu (C:\...) kaçışlamak gerekmesin.
pub const RNNOISE_MODEL: &str = "std.rnnn";

/// RNNoise modelinin bulunduğu klasör: kurulu uygulamada exe'nin yanındaki
/// `rnnoise/`, geliştirmede `src-tauri/resources/rnnoise/`.
pub fn rnnoise_model_dir() -> Option<std::path::PathBuf> {
    let next_to_exe = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("rnnoise")));
    let dev = std::path::absolute(std::path::Path::new("resources").join("rnnoise")).ok();
    [next_to_exe, dev]
        .into_iter()
        .flatten()
        .find(|dir| dir.join(RNNOISE_MODEL).is_file())
}

impl NoiseSuppression {
    fn uses_rnnoise(self) -> bool {
        matches!(
            self,
            Self::RnnoiseNatural | Self::Rnnoise | Self::RnnoiseGate | Self::Maximum
        )
    }

    /// Mikrofon girişinin FFmpeg filtre zinciri.
    ///
    /// Mikrofon önce tek kanala (mono) indirilir: çoğu mikrofon iki kanalı aynı
    /// gönderir ve kanalları ayrı ayrı işlemek sesi tuhaflaştırır. Sonda tekrar
    /// stereo yapılır ki oyun sesiyle karışırken oyun sesi mono'ya düşmesin.
    ///
    /// - `highpass`: masa titreşimi, rüzgâr gibi 80-100 Hz altı uğultuyu keser.
    /// - `afftdn`: sürekli gürültüyü (fan, klima, uğultu) öğrenip (`tn=1`) çıkarır.
    /// - `arnndn`: RNNoise sinir ağı; konuşmayı gürültüden ayırır, ani seslerde
    ///   (klavye, arkadan konuşma) de çalışır. `mix` < 1 orijinal sesin bir
    ///   kısmını geri katar, ses daha doğal kalır. FFmpeg model klasöründe
    ///   (`ffmpeg_cwd`) çalıştırılmalıdır; model yoksa Hafif'e düşülür.
    /// - `agate`: konuşma yokken kalan kırıntıları kısar.
    pub fn mic_filter(self) -> String {
        let rnn = format!("arnndn=m={}", RNNOISE_MODEL);
        let mode = if self.uses_rnnoise() && rnnoise_model_dir().is_none() {
            Self::Light
        } else {
            self
        };
        let chain = match mode {
            Self::Off => None,
            Self::Light => Some("highpass=f=80,afftdn=nr=10:nf=-50:tn=1".to_string()),
            Self::ClassicStrong => Some(
                "highpass=f=100,afftdn=nr=24:nf=-40:tn=1,agate=threshold=0.015:ratio=6:attack=5:release=300:range=0.05"
                    .to_string(),
            ),
            Self::RnnoiseNatural => Some(format!("highpass=f=80,{}:mix=0.8", rnn)),
            Self::Rnnoise => Some(format!("highpass=f=80,{}", rnn)),
            Self::RnnoiseGate => Some(format!(
                "highpass=f=80,{},agate=threshold=0.01:ratio=2:attack=10:release=400:range=0.25",
                rnn
            )),
            // RNNoise'u iki kez uygulamak bastırmayı belirgin biçimde artırır.
            Self::Maximum => Some(format!(
                "highpass=f=100,{r},{r},agate=threshold=0.012:ratio=3:attack=10:release=350:range=0.1,lowpass=f=14000",
                r = rnn
            )),
        };
        match chain {
            Some(c) => format!(
                "aformat=channel_layouts=mono,{},aformat=channel_layouts=stereo",
                c
            ),
            None => "aformat=channel_layouts=mono,aformat=channel_layouts=stereo".to_string(),
        }
    }

    /// FFmpeg'in çalıştırılması gereken klasör (yalnızca RNNoise için).
    pub fn ffmpeg_cwd(self) -> Option<std::path::PathBuf> {
        if self.uses_rnnoise() {
            rnnoise_model_dir()
        } else {
            None
        }
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            record_desktop: true,
            record_microphone: true,
            selected_microphone: None,
            selected_output: None,
            desktop_volume: 1.0,
            mic_volume: 1.0,
            noise_suppression: NoiseSuppression::RnnoiseNatural,
            separate_tracks: true,
        }
    }
}

/// Enumerate available system audio devices.
pub fn get_available_audio_devices() -> AudioDevicesInfo {
    let host = cpal::default_host();

    let default_output = host
        .default_output_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_else(|| "Varsayılan Ses Çıkışı (Kulaklık/Hoparlör)".to_string());

    let mut output_devices = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                if !output_devices.contains(&name) {
                    output_devices.push(name);
                }
            }
        }
    }

    let mut input_devices = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                if !input_devices.contains(&name) {
                    input_devices.push(name);
                }
            }
        }
    }

    AudioDevicesInfo {
        default_output,
        output_devices,
        input_devices,
    }
}

pub struct AudioCaptureSession {
    pub port: u16,
    pub sample_rate: u32,
    pub channels: u16,
    stop_signal: Arc<AtomicBool>,
    /// Şimdiye kadarki en yüksek örnek (0–32767); yalnızca uygulama yakalamada ölçülür.
    pub peak: Arc<AtomicU32>,
    /// Aygıttan gelen tampon sayısı; 0 kalırsa FFmpeg'e yalnızca sessizlik gidiyordur.
    pub device_buffers: Arc<AtomicU64>,
}

impl AudioCaptureSession {
    pub fn stop(&self) {
        self.stop_signal.store(true, Ordering::SeqCst);
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_signal.clone()
    }
}

/// Kaydedilecek ses kaynağı.
pub enum CaptureSource<'a> {
    /// Bir çıkış aygıtında (kulaklık/hoparlör) çalan sesin WASAPI loopback kaydı.
    DesktopLoopback(Option<&'a str>),
    Microphone(Option<&'a str>),
    /// Yalnızca bir uygulamanın (süreç ağacının) sesi; ör. oyun veya Discord.
    Application {
        pid: u32,
        label: &'a str,
    },
}

fn epoch_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn pick_device<I>(devices: Option<I>, name: Option<&str>) -> Option<cpal::Device>
where
    I: Iterator<Item = cpal::Device>,
{
    let name = name.filter(|n| !n.trim().is_empty())?;
    devices?.find(|d| d.name().map(|n| n == name).unwrap_or(false))
}

/// Bir ses kaynağını 16-bit PCM olarak yakalar ve yerel TCP soketi üzerinden
/// FFmpeg'e aktarır.
///
/// Senkron sözleşmesi: akıştaki `n`. örnek tam olarak `ts_ref + n / sample_rate`
/// duvar saati anına aittir. FFmpeg tarafında örnekler bu kurala göre
/// damgalandığında ses, görüntüyle aynı saate oturur. Sözleşmeyi korumak için:
///   - akış, `ts_ref` anından ilk örneğe kadar sessizlikle başlar;
///   - aygıt susup veri göndermediğinde boşluk sessizlikle doldurulur;
///   - ses kartı saati sistem saatinden saparsa fark, tampon başına 1 ms'lik
///     adımlarla (örnek ekleyerek/atarak) giderilir.
pub fn start_pcm_capture(
    source: CaptureSource,
    volume: f32,
    ts_ref: f64,
) -> Result<AudioCaptureSession, String> {
    if let CaptureSource::Application { pid, label } = source {
        return start_app_capture(pid, label, volume, ts_ref);
    }

    let host = cpal::default_host();

    // Seçili aygıt artık takılı değilse Windows varsayılanına düşülür.
    let (device, supported_config, label) = match source {
        CaptureSource::DesktopLoopback(name) => {
            let device = pick_device(host.output_devices().ok(), name)
                .or_else(|| host.default_output_device())
                .ok_or_else(|| "Varsayılan ses çıkış aygıtı bulunamadı.".to_string())?;
            let config = device
                .default_output_config()
                .map_err(|e| format!("Çıkış aygıtı yapılandırması alınamadı: {}", e))?;
            (device, config, "Masaüstü")
        }
        CaptureSource::Microphone(name) => {
            let device = pick_device(host.input_devices().ok(), name)
                .or_else(|| host.default_input_device())
                .ok_or_else(|| "Mikrofon bulunamadı.".to_string())?;
            let config = device
                .default_input_config()
                .map_err(|e| format!("Mikrofon yapılandırması alınamadı: {}", e))?;
            (device, config, "Mikrofon")
        }
        CaptureSource::Application { .. } => unreachable!(),
    };

    let sample_format = supported_config.sample_format();
    if !matches!(
        sample_format,
        cpal::SampleFormat::F32 | cpal::SampleFormat::I16
    ) {
        return Err(format!("Desteklenmeyen örnek biçimi: {:?}", sample_format));
    }

    let sample_rate = supported_config.sample_rate().0;
    let channels = supported_config.channels();
    let config: cpal::StreamConfig = supported_config.into();

    let (listener, port) = bind_listener()?;

    let stop_signal = Arc::new(AtomicBool::new(false));
    let stop_signal_thread = stop_signal.clone();
    let device_buffers = Arc::new(AtomicU64::new(0));
    let buffers = device_buffers.clone();

    std::thread::spawn(move || {
        let Some(mut stream) = accept_ffmpeg(&listener, &stop_signal_thread) else {
            eprintln!("[RiftPulse Audio] {}: FFmpeg bağlanmadı.", label);
            return;
        };
        let _ = stream.set_nodelay(true);

        let ch_count = channels as usize;

        // Her tampon, ilk örneğinin yakalandığı duvar saati anıyla birlikte gelir.
        let (tx, rx) = std::sync::mpsc::channel::<(f64, Vec<u8>)>();

        // Aktarım, aygıt açılmadan önce ayrı iş parçacığında başlar: FFmpeg
        // her girişten veri bekler; aygıt açılırken takılır (bazı sürücülerde
        // 192 kHz) ya da hiç veri vermezse boşluk sessizlikle dolar ve video
        // kaydı donmaz.
        let pump_stop = stop_signal_thread.clone();
        std::thread::spawn(move || {
            pump_to_ffmpeg(&mut stream, &rx, sample_rate, channels, ts_ref, &pump_stop);
            println!("[RiftPulse Audio] {} ses oturumu sonlandırıldı.", label);
        });

        let err_fn = move |err| eprintln!("[RiftPulse Audio] {} akış hatası: {}", label, err);

        let chunk_start = move |info: &cpal::InputCallbackInfo, frames: usize| {
            let ts = info.timestamp();
            let latency = ts
                .callback
                .duration_since(&ts.capture)
                .map(|d| d.as_secs_f64())
                .filter(|l| *l > 0.0 && *l < 0.5)
                .unwrap_or(frames as f64 / sample_rate as f64);
            epoch_now() - latency
        };

        let stream_res = match sample_format {
            cpal::SampleFormat::F32 => {
                let tx = tx.clone();
                let buffers = buffers.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[f32], info: &cpal::InputCallbackInfo| {
                        buffers.fetch_add(1, Ordering::Relaxed);
                        let t = chunk_start(info, data.len() / ch_count);
                        let mut bytes = Vec::with_capacity(data.len() * 2);
                        for &s in data {
                            let pcm = ((s * volume).clamp(-1.0, 1.0) * 32767.0) as i16;
                            bytes.extend_from_slice(&pcm.to_le_bytes());
                        }
                        let _ = tx.send((t, bytes));
                    },
                    err_fn,
                    None,
                )
            }
            _ => {
                let tx = tx.clone();
                let buffers = buffers.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[i16], info: &cpal::InputCallbackInfo| {
                        buffers.fetch_add(1, Ordering::Relaxed);
                        let t = chunk_start(info, data.len() / ch_count);
                        let mut bytes = Vec::with_capacity(data.len() * 2);
                        for &s in data {
                            let pcm = (s as f32 * volume).clamp(-32768.0, 32767.0) as i16;
                            bytes.extend_from_slice(&pcm.to_le_bytes());
                        }
                        let _ = tx.send((t, bytes));
                    },
                    err_fn,
                    None,
                )
            }
        };

        // Akış kurulamazsa da sessizlik gönderilir; video kaydı etkilenmez.
        let _capture_stream = match stream_res {
            Ok(st) => {
                let _ = st.play();
                println!(
                    "[RiftPulse Audio] {} kaydı aktif ({}Hz, {}ch).",
                    label, sample_rate, ch_count
                );
                Some(st)
            }
            Err(e) => {
                eprintln!("[RiftPulse Audio] {} akışı başlatılamadı: {}", label, e);
                None
            }
        };

        // Akış ve `tx` kayıt bitene kadar burada yaşar (`tx` düşerse aktarım
        // biter; akış kurulamasa da sessizlik sürmeli).
        while !stop_signal_thread.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(_capture_stream);
        drop(tx);
    });

    Ok(AudioCaptureSession {
        port,
        sample_rate,
        channels,
        stop_signal,
        peak: Arc::new(AtomicU32::new(0)),
        device_buffers,
    })
}

/// Tek bir uygulamanın (ve alt süreçlerinin) sesini yakalar; bkz. `app_audio`.
fn start_app_capture(
    pid: u32,
    label: &str,
    volume: f32,
    ts_ref: f64,
) -> Result<AudioCaptureSession, String> {
    let label = label.to_string();
    let sample_rate = crate::app_audio::SAMPLE_RATE;
    let channels = crate::app_audio::CHANNELS;
    let (listener, port) = bind_listener()?;

    let stop_signal = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<(f64, Vec<u8>)>();

    // Yakalama hemen başlar; FFmpeg bağlanana kadar gelen tamponlar kuyrukta
    // bekler ve zaman damgalarıyla doğru yere yazılır.
    let peak = Arc::new(AtomicU32::new(0));
    crate::app_audio::start_process_capture(
        pid,
        volume,
        tx.clone(),
        stop_signal.clone(),
        peak.clone(),
    )
    .map_err(|e| format!("{} sesi yakalanamadı: {}", label, e))?;
    println!("[RiftPulse Audio] {} kaydı aktif (PID {}).", label, pid);

    let stop_signal_thread = stop_signal.clone();
    std::thread::spawn(move || {
        // Uygulama kapanırsa yakalama biter; iz sessizlikle sürsün diye kanal açık tutulur.
        let _keep_open = tx;
        let Some(mut stream) = accept_ffmpeg(&listener, &stop_signal_thread) else {
            eprintln!("[RiftPulse Audio] {}: FFmpeg bağlanmadı.", label);
            stop_signal_thread.store(true, Ordering::SeqCst);
            return;
        };
        let _ = stream.set_nodelay(true);
        pump_to_ffmpeg(
            &mut stream,
            &rx,
            sample_rate,
            channels,
            ts_ref,
            &stop_signal_thread,
        );
        stop_signal_thread.store(true, Ordering::SeqCst);
        println!("[RiftPulse Audio] {} ses oturumu sonlandırıldı.", label);
    });

    Ok(AudioCaptureSession {
        port,
        sample_rate,
        channels,
        stop_signal,
        peak,
        device_buffers: Arc::new(AtomicU64::new(0)),
    })
}

fn bind_listener() -> Result<(TcpListener, u16), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("TCP listener başlatılamadı: {}", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Port alınamadı: {}", e))?
        .port();
    Ok((listener, port))
}

/// Gelen PCM tamponlarını senkron sözleşmesine göre FFmpeg soketine yazar
/// (bkz. `start_pcm_capture`).
fn pump_to_ffmpeg(
    stream: &mut TcpStream,
    rx: &std::sync::mpsc::Receiver<(f64, Vec<u8>)>,
    sample_rate: u32,
    channels: u16,
    ts_ref: f64,
    stop_signal_thread: &AtomicBool,
) {
    let sr = sample_rate as u64;
    let bytes_per_frame = channels as usize * 2; // 16-bit PCM

    let frames_at = |epoch: f64| ((epoch - ts_ref).max(0.0) * sr as f64) as i64;
    let large_gap = (sr / 10) as i64; // 100 ms: aygıt susmuş / veri kaybı
    let drift_tolerance = (sr / 100) as i64; // 10 ms
    let drift_step = (sr / 1000).max(1) as usize; // 1 ms
    let idle_threshold = (sr * 6 / 100) as i64; // 60 ms
    let idle_margin = (sr * 3 / 100) as i64; // 30 ms

    let mut sent: i64 = 0;
    let mut idle = false;

    let write_silence = |stream: &mut TcpStream, frames: i64| -> bool {
        let mut remaining = frames.max(0) as usize;
        let block = vec![0u8; (sr as usize / 10) * bytes_per_frame];
        while remaining > 0 {
            let n = remaining.min(sr as usize / 10);
            if stream.write_all(&block[..n * bytes_per_frame]).is_err() {
                return false;
            }
            remaining -= n;
        }
        true
    };

    while !stop_signal_thread.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(15)) {
            Ok((t_start, bytes)) => {
                // Sessizlikten sonra gelen ilk tampon tam yerine oturtulur.
                let resuming = idle || sent == 0;
                idle = false;
                let mut data: &[u8] = &bytes;
                let diff = frames_at(t_start) - sent; // + geride, - ileride

                if diff >= large_gap || (resuming && diff > 0) {
                    if !write_silence(stream, diff) {
                        break;
                    }
                    sent += diff;
                } else if diff <= -large_gap {
                    // Akış duvar saatinin çok ilerisinde: fazlalığı at.
                    let drop = ((-diff) as usize).min(data.len() / bytes_per_frame);
                    data = &data[drop * bytes_per_frame..];
                } else if diff > drift_tolerance {
                    let dup = drift_step.min(data.len() / bytes_per_frame);
                    if stream.write_all(&data[..dup * bytes_per_frame]).is_err() {
                        break;
                    }
                    sent += dup as i64;
                } else if diff < -drift_tolerance {
                    let drop = drift_step.min(data.len() / bytes_per_frame);
                    data = &data[drop * bytes_per_frame..];
                }

                if stream.write_all(data).is_err() {
                    break;
                }
                sent += (data.len() / bytes_per_frame) as i64;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // WASAPI, hiçbir şey çalmıyorken veri göndermez. Akışın
                // gerçek zamanlı kalması için eksik süre sessizlikle dolar.
                let deficit = frames_at(epoch_now()) - idle_margin - sent;
                if deficit > idle_threshold {
                    idle = true;
                }
                if idle && deficit > 0 {
                    if !write_silence(stream, deficit) {
                        break;
                    }
                    sent += deficit;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let _ = stream.flush();
}

/// FFmpeg'in sokete bağlanmasını bekler; kayıt iptal edilirse veya FFmpeg hiç
/// açılmazsa iş parçacığı sonsuza dek beklemesin diye süre sınırlıdır.
fn accept_ffmpeg(listener: &TcpListener, stop: &AtomicBool) -> Option<TcpStream> {
    listener.set_nonblocking(true).ok()?;
    let deadline = Instant::now() + Duration::from_secs(20);

    while Instant::now() < deadline && !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).ok()?;
                return Some(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
    None
}

// ─── Mikrofon testi ─────────────────────────────────────────────────────────

/// Mikrofondan `seconds` saniye kaydeder ve 16-bit WAV olarak yazar.
/// `on_level` yaklaşık her 50 ms'de o anki tepe seviyesiyle (0.0–1.0) çağrılır.
pub fn record_microphone_wav(
    device_name: Option<&str>,
    volume: f32,
    seconds: f32,
    out_path: &std::path::Path,
    mut on_level: impl FnMut(f32) + Send + 'static,
) -> Result<(), String> {
    let host = cpal::default_host();
    let device = pick_device(host.input_devices().ok(), device_name)
        .or_else(|| host.default_input_device())
        .ok_or_else(|| "Mikrofon bulunamadı.".to_string())?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Mikrofon yapılandırması alınamadı: {}", e))?;
    let sample_format = supported.sample_format();
    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels();
    let config: cpal::StreamConfig = supported.into();

    let (tx, rx) = std::sync::mpsc::channel::<Vec<i16>>();
    let err_fn = |err| eprintln!("[RiftPulse Audio] Mikrofon testi akış hatası: {}", err);

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let tx = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let pcm = data
                        .iter()
                        .map(|&s| ((s * volume).clamp(-1.0, 1.0) * 32767.0) as i16)
                        .collect();
                    let _ = tx.send(pcm);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let tx = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let pcm = data
                        .iter()
                        .map(|&s| (s as f32 * volume).clamp(-32768.0, 32767.0) as i16)
                        .collect();
                    let _ = tx.send(pcm);
                },
                err_fn,
                None,
            )
        }
        other => return Err(format!("Desteklenmeyen örnek biçimi: {:?}", other)),
    }
    .map_err(|e| format!("Mikrofon açılamadı: {}", e))?;
    stream
        .play()
        .map_err(|e| format!("Mikrofon başlatılamadı: {}", e))?;

    let wanted = (seconds * sample_rate as f32) as usize * channels as usize;
    let mut samples: Vec<i16> = Vec::with_capacity(wanted);
    let mut peak = 0f32;
    let mut last_emit = Instant::now();
    let deadline = Instant::now() + Duration::from_secs_f32(seconds + 3.0);

    while samples.len() < wanted && Instant::now() < deadline {
        if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
            for &s in &chunk {
                peak = peak.max((s as f32 / 32768.0).abs());
            }
            samples.extend_from_slice(&chunk);
        }
        if last_emit.elapsed() >= Duration::from_millis(50) {
            on_level(peak.min(1.0));
            peak = 0.0;
            last_emit = Instant::now();
        }
    }
    drop(stream);
    samples.truncate(wanted);
    on_level(0.0);

    if samples.is_empty() {
        return Err("Mikrofondan ses alınamadı.".into());
    }
    write_wav(out_path, &samples, sample_rate, channels)
}

fn write_wav(
    path: &std::path::Path,
    samples: &[i16],
    sample_rate: u32,
    channels: u16,
) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes()); // fmt bölümü boyutu
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    bytes.extend_from_slice(&(channels * 2).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| format!("Test kaydı yazılamadı: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [NoiseSuppression; 7] = [
        NoiseSuppression::Off,
        NoiseSuppression::Light,
        NoiseSuppression::ClassicStrong,
        NoiseSuppression::RnnoiseNatural,
        NoiseSuppression::Rnnoise,
        NoiseSuppression::RnnoiseGate,
        NoiseSuppression::Maximum,
    ];

    #[test]
    fn old_saved_levels_still_load() {
        let parse = |s: &str| serde_json::from_str::<NoiseSuppression>(s).unwrap();
        assert_eq!(parse("\"Low\""), NoiseSuppression::Light);
        assert_eq!(parse("\"Medium\""), NoiseSuppression::ClassicStrong);
        assert_eq!(parse("\"Strong\""), NoiseSuppression::Rnnoise);
        assert_eq!(parse("\"Maximum\""), NoiseSuppression::Maximum);
    }

    #[test]
    fn settings_without_noise_field_use_default() {
        let s: AudioSettings = serde_json::from_str(r#"{"record_desktop":true}"#).unwrap();
        assert_eq!(s.noise_suppression, NoiseSuppression::RnnoiseNatural);
    }

    #[test]
    fn mic_chain_is_mono_inside_and_stereo_out() {
        // Mono'da işlenip stereo'ya dönmezse oyun sesi karışımda mono'ya düşer.
        for mode in ALL {
            let chain = mode.mic_filter();
            assert!(
                chain.starts_with("aformat=channel_layouts=mono,"),
                "{:?}",
                mode
            );
            assert!(
                chain.ends_with(",aformat=channel_layouts=stereo"),
                "{:?}",
                mode
            );
        }
    }

    #[test]
    fn every_mic_chain_runs_in_bundled_ffmpeg() {
        let ffmpeg = std::path::absolute("bin/ffmpeg.exe").unwrap();
        if !ffmpeg.exists() {
            eprintln!("bin/ffmpeg.exe yok; test atlandı");
            return;
        }
        for mode in ALL {
            let mut cmd = std::process::Command::new(&ffmpeg);
            if let Some(dir) = mode.ffmpeg_cwd() {
                cmd.current_dir(dir);
            }
            let out = cmd
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
                .arg("anoisesrc=d=1:a=0.05,aformat=channel_layouts=stereo")
                .arg("-af")
                .arg(format!("aresample=48000,{}", mode.mic_filter()))
                .args(["-f", "null", "-"])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{:?}: {}",
                mode,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn rnnoise_model_is_found() {
        assert!(
            rnnoise_model_dir().is_some(),
            "resources/rnnoise/std.rnnn bulunamadı"
        );
    }

    #[test]
    fn wav_header_is_valid() {
        let path = std::env::temp_dir().join("playish_wav_test.wav");
        write_wav(&path, &[0, 1000, -1000, 0], 48000, 2).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 48000);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        assert_eq!(bytes.len(), 44 + 8);
    }
}
