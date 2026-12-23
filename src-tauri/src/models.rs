#![allow(dead_code)]

use serde::{Deserialize, Serialize};

// ─── Game Event Types ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum GameEventType {
    ChampionKill,
    DoubleKill,
    TripleKill,
    QuadraKill,
    PentaKill,
    Death,
    Assist,
    UltimateUsed,
    Ace,
    DragonKill,
    BaronKill,
    RiftHerald,
    Atakhan,
    Tower,
    Inhibitor,
    GameEnd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEvent {
    pub id: u32,
    #[serde(rename = "eventTime")]
    pub event_time: f64,
    #[serde(rename = "recordingTime", default)]
    pub recording_time: Option<f64>,
    #[serde(rename = "type")]
    pub event_type: GameEventType,
    #[serde(rename = "killerName")]
    pub killer_name: Option<String>,
    #[serde(rename = "victimName")]
    pub victim_name: Option<String>,
    pub assisters: Option<Vec<String>>,
    #[serde(rename = "spellName")]
    pub spell_name: Option<String>,
    #[serde(rename = "dragonType")]
    pub dragon_type: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

// ─── Active Player Info ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivePlayer {
    #[serde(rename = "summonerName")]
    pub summoner_name: String,
    #[serde(rename = "championName")]
    pub champion_name: String,
}

// ─── Highlight Clip ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighlightClip {
    pub id: String,
    #[serde(rename = "matchId")]
    pub match_id: String,
    #[serde(rename = "startTime")]
    pub start_time: f64,
    #[serde(rename = "endTime")]
    pub end_time: f64,
    pub duration: f64,
    #[serde(rename = "videoPath")]
    pub video_path: String,
    pub events: Vec<GameEvent>,
    pub title: String,
}

// ─── User Clip ──────────────────────────────────────────────────────────────

/// Kullanıcının bir kayıttan elle kestiği, bağımsız bir video dosyası olan klip.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub name: String,
    /// Klibin kendi video dosyası
    pub video_path: String,
    /// Kesildiği kaynak kayıt (silinmiş olabilir; klip ondan bağımsızdır)
    pub source_video_path: String,
    pub source_name: String,
    /// Kaynak kayıttaki başlangıç / bitiş anı (saniye)
    pub start_time: f64,
    pub end_time: f64,
    pub duration: f64,
    pub created_at: String,
    pub size_bytes: u64,
}

// ─── Recording Modes ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RecordingMode {
    FullGame,
    FullGameAndHighlights,
    HighlightsOnly,
    /// Maç bitince kayıt yalnızca kill'lerin çevresine indirilir (bkz. kill_cut).
    KillsOnly,
}

/// "Yalnızca kill'ler" kaydında videonun bir bölümü.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillSegment {
    /// Bölümün kısaltılmış videodaki başlangıcı (saniye)
    pub start: f64,
    pub duration: f64,
    /// Bölümün asıl (tüm maç) kayıttaki başlangıcı
    pub source_start: f64,
    /// Bölüm başındaki oyun saati
    #[serde(default)]
    pub game_time: Option<f64>,
}

impl Default for RecordingMode {
    fn default() -> Self {
        Self::FullGameAndHighlights
    }
}

// ─── Match Record ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchRecord {
    #[serde(rename = "matchId")]
    pub match_id: String,
    #[serde(rename = "recordedAt")]
    pub recorded_at: String,
    #[serde(rename = "durationSeconds")]
    pub duration_seconds: f64,
    #[serde(rename = "videoPath")]
    pub video_path: String,
    #[serde(rename = "activePlayer")]
    pub active_player: ActivePlayer,
    pub events: Vec<GameEvent>,
    #[serde(default)]
    pub highlights: Vec<HighlightClip>,
    #[serde(rename = "creepScore", default)]
    pub creep_score: Option<u32>,
    /// TOP | JUNGLE | MIDDLE | BOTTOM | UTILITY
    #[serde(default)]
    pub position: Option<String>,
    /// CLASSIC | ARAM | PRACTICETOOL ...
    #[serde(rename = "gameMode", default)]
    pub game_mode: Option<String>,
    /// Yalnızca kill'ler kaydında videonun bölümleri; tüm maç kaydında `None`.
    #[serde(default)]
    pub segments: Option<Vec<KillSegment>>,
    /// Maçın diskte kapladığı yer (video + öne çıkan anlar); listelenirken hesaplanır.
    #[serde(rename = "sizeBytes", default)]
    pub size_bytes: u64,
}

// ─── LoL Live Client Data API Response Types ────────────────────────────────
// Bu alanlar API'den deserialize edilir, bazıları henüz aktif olarak
// kullanılmamaktadır ancak gelecekte ihtiyaç duyulacaktır.

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct LolAllGameData {
    #[serde(rename = "activePlayer")]
    pub active_player: Option<LolActivePlayer>,
    #[serde(rename = "allPlayers")]
    pub all_players: Option<Vec<LolPlayer>>,
    #[serde(rename = "events")]
    pub events: Option<LolEvents>,
    #[serde(rename = "gameData")]
    pub game_data: Option<LolGameData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolActivePlayer {
    #[serde(rename = "summonerName")]
    pub summoner_name: Option<String>,
    #[serde(rename = "riotId")]
    pub riot_id: Option<String>,
    #[serde(rename = "riotIdGameName")]
    pub riot_id_game_name: Option<String>,
    #[serde(rename = "championName")]
    pub champion_name: Option<String>,
    pub abilities: Option<LolAbilities>,
    pub level: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolAbilities {
    #[serde(rename = "R")]
    pub r_ability: Option<LolAbility>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolAbility {
    #[serde(rename = "abilityLevel")]
    pub ability_level: Option<u32>,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    pub id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolPlayer {
    #[serde(rename = "summonerName")]
    pub summoner_name: Option<String>,
    #[serde(rename = "riotId")]
    pub riot_id: Option<String>,
    #[serde(rename = "riotIdGameName")]
    pub riot_id_game_name: Option<String>,
    #[serde(rename = "championName")]
    pub champion_name: Option<String>,
    #[serde(rename = "rawChampionName")]
    pub raw_champion_name: Option<String>,
    pub team: Option<String>,
    #[serde(rename = "isDead")]
    pub is_dead: Option<bool>,
    pub position: Option<String>,
    pub scores: Option<LolScores>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolScores {
    #[serde(rename = "creepScore")]
    pub creep_score: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolEvents {
    #[serde(rename = "Events")]
    pub events: Option<Vec<LolEvent>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolEvent {
    #[serde(rename = "EventID")]
    pub event_id: Option<u32>,
    #[serde(rename = "EventName")]
    pub event_name: Option<String>,
    #[serde(rename = "EventTime")]
    pub event_time: Option<f64>,
    #[serde(rename = "KillerName")]
    pub killer_name: Option<String>,
    #[serde(rename = "VictimName")]
    pub victim_name: Option<String>,
    #[serde(rename = "Assisters")]
    pub assisters: Option<Vec<String>>,
    #[serde(rename = "DragonType")]
    pub dragon_type: Option<String>,
    #[serde(rename = "Stolen")]
    pub stolen: Option<String>,
    #[serde(rename = "Result")]
    pub result: Option<String>,
    #[serde(rename = "KillStreak")]
    pub kill_streak: Option<u32>,
    #[serde(rename = "TurretKilled")]
    pub turret_killed: Option<String>,
    #[serde(rename = "InhibKilled")]
    pub inhib_killed: Option<String>,
    #[serde(rename = "Acer")]
    pub acer: Option<String>,
    #[serde(rename = "AcingTeam")]
    pub acing_team: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LolGameData {
    #[serde(rename = "gameMode")]
    pub game_mode: Option<String>,
    #[serde(rename = "gameTime")]
    pub game_time: Option<f64>,
    #[serde(rename = "mapName")]
    pub map_name: Option<String>,
    #[serde(rename = "mapNumber")]
    pub map_number: Option<u32>,
}

// ─── Watcher State ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum WatcherStatus {
    Idle,
    WaitingForGame,
    Recording,
    Finalizing,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherState {
    pub status: WatcherStatus,
    #[serde(rename = "gameTime")]
    pub game_time: f64,
    #[serde(rename = "eventCount")]
    pub event_count: usize,
    #[serde(rename = "activePlayer")]
    pub active_player: Option<ActivePlayer>,
}
