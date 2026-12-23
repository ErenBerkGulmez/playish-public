use crate::audio::AudioSettings;
use crate::models::RecordingMode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Video kayıt kalitesi ayarları.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    /// "native" | "1440p" | "1080p" | "720p"
    pub resolution: String,
    /// 30 | 60
    pub fps: u32,
    /// "auto" | "nvenc" | "amf" | "qsv" | "software"
    pub encoder: String,
    /// Sabit kalite seviyesi (CQ / CRF). Düşük değer = daha yüksek kalite.
    pub quality: u32,
    /// Bit hızı tavanı (Mbps).
    pub max_bitrate_mbps: u32,
    /// "speed" | "balanced" | "quality"
    pub encoder_preset: String,
    pub capture_cursor: bool,
    pub audio_bitrate_kbps: u32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            resolution: "native".to_string(),
            fps: 60,
            encoder: "auto".to_string(),
            quality: 21,
            max_bitrate_mbps: 30,
            encoder_preset: "balanced".to_string(),
            capture_cursor: false,
            audio_bitrate_kbps: 192,
        }
    }
}

impl VideoSettings {
    /// Arayüzden gelen değerleri FFmpeg'in kabul ettiği aralıklara çeker.
    pub fn sanitized(mut self) -> Self {
        if !matches!(self.resolution.as_str(), "native" | "1440p" | "1080p" | "720p") {
            self.resolution = "native".to_string();
        }
        if !matches!(self.encoder.as_str(), "auto" | "nvenc" | "amf" | "qsv" | "software") {
            self.encoder = "auto".to_string();
        }
        if !matches!(self.encoder_preset.as_str(), "speed" | "balanced" | "quality") {
            self.encoder_preset = "balanced".to_string();
        }
        self.fps = if self.fps <= 30 { 30 } else { 60 };
        self.quality = self.quality.clamp(14, 32);
        self.max_bitrate_mbps = self.max_bitrate_mbps.clamp(4, 80);
        self.audio_bitrate_kbps = self.audio_bitrate_kbps.clamp(96, 320);
        self
    }

    /// Çıkış yüksekliği; `None` ekranın yerel çözünürlüğü demektir.
    pub fn target_height(&self) -> Option<u32> {
        match self.resolution.as_str() {
            "1440p" => Some(1440),
            "1080p" => Some(1080),
            "720p" => Some(720),
            _ => None,
        }
    }
}

/// Diske yazılan tüm kullanıcı ayarları.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub audio: AudioSettings,
    pub video: VideoSettings,
    pub recording_mode: RecordingMode,
}

fn settings_path() -> Option<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").ok()?;
    Some(PathBuf::from(base).join("RiftPulse").join("settings.json"))
}

impl AppSettings {
    pub fn load() -> Self {
        settings_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .map(|mut s| {
                s.video = s.video.sanitized();
                s
            })
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path().ok_or_else(|| "LOCALAPPDATA bulunamadı".to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}
