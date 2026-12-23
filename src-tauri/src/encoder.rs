use crate::settings::VideoSettings;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EncoderType {
    Nvenc,
    Amf,
    Qsv,
    Software,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderInfo {
    pub encoder_type: EncoderType,
    pub codec_name: String,
    pub vendor_name: String,
    pub description: String,
    pub is_hardware: bool,
}

/// Konsol uygulamaları (FFmpeg) arka planda çalışırken ekranda CMD penceresi
/// açmasın diye CREATE_NO_WINDOW bayrağını ekler.
pub fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

pub struct EncoderManager;

impl EncoderManager {
    /// Bir kodlayıcının bu bilgisayarda gerçekten açılıp açılmadığını birkaç
    /// karelik deneme kodlamasıyla sınar. FFmpeg derlemesinde bir kodlayıcının
    /// bulunması, donanımın onu desteklediği anlamına gelmez (ör. AMD ekran
    /// kartında h264_nvenc açılmaz). Sonuç uygulama açıkken önbellekte tutulur.
    pub fn encoder_works(ffmpeg_bin: &str, encoder_type: EncoderType) -> bool {
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        static CACHE: OnceLock<Mutex<HashMap<EncoderType, bool>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

        if let Some(known) = cache.lock().unwrap().get(&encoder_type) {
            return *known;
        }

        let codec = match encoder_type {
            EncoderType::Nvenc => "h264_nvenc",
            EncoderType::Amf => "h264_amf",
            EncoderType::Qsv => "h264_qsv",
            EncoderType::Software => "libx264",
        };
        let mut cmd = std::process::Command::new(ffmpeg_bin);
        hide_console(&mut cmd);
        let works = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=640x360:r=30",
                "-frames:v",
                "5",
                "-vf",
                "format=nv12",
                "-c:v",
                codec,
                "-f",
                "null",
                "-",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);

        cache.lock().unwrap().insert(encoder_type, works);
        works
    }

    /// Detects the video encoders that are compiled into FFmpeg AND initialise
    /// on this machine's hardware.
    pub fn detect_available_encoders(ffmpeg_bin: &str) -> Vec<EncoderInfo> {
        let mut encoders = Self::detect_compiled_encoders(ffmpeg_bin);
        encoders.retain(|e| Self::encoder_works(ffmpeg_bin, e.encoder_type));

        if encoders.is_empty() {
            encoders.push(EncoderInfo {
                encoder_type: EncoderType::Software,
                codec_name: "libx264".to_string(),
                vendor_name: "CPU".to_string(),
                description: "Software libx264".to_string(),
                is_hardware: false,
            });
        }
        encoders
    }

    /// Lists the encoders FFmpeg was built with (says nothing about hardware).
    fn detect_compiled_encoders(ffmpeg_bin: &str) -> Vec<EncoderInfo> {
        let mut encoders = Vec::new();

        let mut cmd = std::process::Command::new(ffmpeg_bin);
        hide_console(&mut cmd);
        let output = cmd.arg("-encoders").output();

        let stdout = match output {
            Ok(out) => String::from_utf8_lossy(&out.stdout).to_string(),
            Err(_) => String::new(),
        };

        if stdout.contains("h264_nvenc") {
            encoders.push(EncoderInfo {
                encoder_type: EncoderType::Nvenc,
                codec_name: "h264_nvenc".to_string(),
                vendor_name: "NVIDIA".to_string(),
                description: "NVIDIA NVENC Hardware Acceleration (Zero-Copy GPU D3D11)".to_string(),
                is_hardware: true,
            });
        }

        if stdout.contains("h264_amf") {
            encoders.push(EncoderInfo {
                encoder_type: EncoderType::Amf,
                codec_name: "h264_amf".to_string(),
                vendor_name: "AMD".to_string(),
                description: "AMD AMF Hardware Acceleration".to_string(),
                is_hardware: true,
            });
        }

        if stdout.contains("h264_qsv") {
            encoders.push(EncoderInfo {
                encoder_type: EncoderType::Qsv,
                codec_name: "h264_qsv".to_string(),
                vendor_name: "Intel".to_string(),
                description: "Intel QuickSync Video Hardware Acceleration".to_string(),
                is_hardware: true,
            });
        }

        if stdout.contains("libx264") {
            encoders.push(EncoderInfo {
                encoder_type: EncoderType::Software,
                codec_name: "libx264".to_string(),
                vendor_name: "CPU".to_string(),
                description: "Software libx264 (Ultrafast / Zero Latency Fallback)".to_string(),
                is_hardware: false,
            });
        }

        encoders
    }

    /// Selects the best available encoder for recording.
    pub fn select_best_encoder(ffmpeg_bin: &str) -> EncoderInfo {
        let available = Self::detect_available_encoders(ffmpeg_bin);
        // Priority: NVENC -> AMF -> QSV -> Software
        if let Some(nvenc) = available.iter().find(|e| e.encoder_type == EncoderType::Nvenc) {
            return nvenc.clone();
        }
        if let Some(amf) = available.iter().find(|e| e.encoder_type == EncoderType::Amf) {
            return amf.clone();
        }
        if let Some(qsv) = available.iter().find(|e| e.encoder_type == EncoderType::Qsv) {
            return qsv.clone();
        }
        available.first().cloned().unwrap_or(EncoderInfo {
            encoder_type: EncoderType::Software,
            codec_name: "libx264".to_string(),
            vendor_name: "CPU".to_string(),
            description: "libx264 Fallback".to_string(),
            is_hardware: false,
        })
    }

    /// Picks the encoder requested in settings when it is available, otherwise the best one.
    pub fn select_encoder(ffmpeg_bin: &str, preferred: &str) -> EncoderInfo {
        let wanted = match preferred {
            "nvenc" => Some(EncoderType::Nvenc),
            "amf" => Some(EncoderType::Amf),
            "qsv" => Some(EncoderType::Qsv),
            "software" => Some(EncoderType::Software),
            _ => None,
        };

        if let Some(wanted) = wanted {
            let available = Self::detect_available_encoders(ffmpeg_bin);
            if let Some(found) = available.into_iter().find(|e| e.encoder_type == wanted) {
                return found;
            }
        }

        Self::select_best_encoder(ffmpeg_bin)
    }

    /// Whether the encoder can take Desktop Duplication GPU frames directly.
    /// The others need the frame downloaded to system memory first. Intel QSV
    /// takes them after `hwmap=derive_device=qsv` (see `video_filter_chain`).
    pub fn accepts_gpu_frames(encoder_type: EncoderType) -> bool {
        matches!(
            encoder_type,
            EncoderType::Nvenc | EncoderType::Amf | EncoderType::Qsv
        )
    }

    /// Pixel format the encoder expects for frames coming from system memory
    /// (clip re-encoding). Intel QSV only takes NV12.
    pub fn system_pix_fmt(encoder_type: EncoderType) -> &'static str {
        match encoder_type {
            EncoderType::Qsv => "nv12",
            _ => "yuv420p",
        }
    }

    /// Generates FFmpeg encoding arguments from the user's video quality settings.
    /// Keyframe interval is 2 seconds so fragments and clip cuts stay short.
    pub fn get_encoding_args(encoder_type: EncoderType, video: &VideoSettings) -> Vec<String> {
        let quality = video.quality.to_string();
        let gop = (video.fps * 2).to_string();
        let maxrate = format!("{}M", video.max_bitrate_mbps);
        let bufsize = format!("{}M", video.max_bitrate_mbps * 2);
        let preset = video.encoder_preset.as_str();
        let amf_target = format!("{}k", video.max_bitrate_mbps * 600);

        let args: Vec<&str> = match encoder_type {
            EncoderType::Nvenc => vec![
                "-c:v", "h264_nvenc",
                "-preset", match preset {
                    "speed" => "p3",
                    "quality" => "p7",
                    _ => "p5",
                },
                "-tune", "hq",
                "-rc:v", "vbr",
                "-cq", &quality,
                "-b:v", "0",
                "-maxrate", &maxrate,
                "-bufsize", &bufsize,
                "-spatial-aq", "1",
                "-temporal-aq", "1",
                "-bf", "2",
                "-b_ref_mode", "middle",
                "-g", &gop,
            ],
            EncoderType::Amf => vec![
                "-c:v", "h264_amf",
                "-usage", "transcoding",
                "-quality", match preset {
                    "speed" => "speed",
                    "quality" => "quality",
                    _ => "balanced",
                },
                // Tepe sınırlı değişken bit hızı: dosya boyutu öngörülebilir kalır.
                "-rc", "vbr_peak",
                "-b:v", &amf_target,
                "-maxrate", &maxrate,
                "-bufsize", &bufsize,
                "-g", &gop,
            ],
            EncoderType::Qsv => vec![
                "-c:v", "h264_qsv",
                "-preset", match preset {
                    "speed" => "veryfast",
                    "quality" => "slow",
                    _ => "medium",
                },
                "-global_quality", &quality,
                "-maxrate", &maxrate,
                "-bufsize", &bufsize,
                "-g", &gop,
            ],
            EncoderType::Software => vec![
                "-c:v", "libx264",
                "-preset", match preset {
                    "speed" => "superfast",
                    "quality" => "faster",
                    _ => "veryfast",
                },
                "-crf", &quality,
                "-maxrate", &maxrate,
                "-bufsize", &bufsize,
                "-g", &gop,
            ],
        };

        args.into_iter().map(String::from).collect()
    }
}
