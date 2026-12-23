// ─── Game Event Types ────────────────────────────────────────────────────────

export type GameEventType =
  | "ChampionKill"
  | "DoubleKill"
  | "TripleKill"
  | "QuadraKill"
  | "PentaKill"
  | "Death"
  | "Assist"
  | "UltimateUsed"
  | "Ace"
  | "DragonKill"
  | "BaronKill"
  | "RiftHerald"
  | "Atakhan"
  | "Tower"
  | "Inhibitor"
  | "GameEnd";

export interface GameEvent {
  id: number;
  eventTime: number;
  recordingTime?: number;
  type: GameEventType;
  killerName?: string;
  victimName?: string;
  assisters?: string[];
  spellName?: string;
  dragonType?: string;
  confidence?: number;
  metadata?: Record<string, unknown>;
}

// ─── Highlight Clip ─────────────────────────────────────────────────────────

export interface HighlightClip {
  id: string;
  matchId: string;
  startTime: number;
  endTime: number;
  duration: number;
  videoPath: string;
  events: GameEvent[];
  title: string;
}

// ─── User Clip ──────────────────────────────────────────────────────────────

/** Kullanıcının bir kayıttan elle kestiği, bağımsız bir video dosyası. */
export interface Clip {
  id: string;
  name: string;
  videoPath: string;
  sourceVideoPath: string;
  sourceName: string;
  startTime: number;
  endTime: number;
  duration: number;
  createdAt: string;
  sizeBytes: number;
}

// ─── Active Player ───────────────────────────────────────────────────────────

export interface ActivePlayer {
  summonerName: string;
  championName: string;
}

// ─── Match Record ────────────────────────────────────────────────────────────

export interface MatchRecord {
  matchId: string;
  recordedAt: string;
  durationSeconds: number;
  videoPath: string;
  activePlayer: ActivePlayer;
  events: GameEvent[];
  highlights?: HighlightClip[];
  creepScore?: number | null;
  /** TOP | JUNGLE | MIDDLE | BOTTOM | UTILITY */
  position?: string | null;
  /** CLASSIC | ARAM | PRACTICETOOL ... */
  gameMode?: string | null;
  /** "Yalnızca kill'ler" kaydında videonun bölümleri; tüm maç kaydında yok */
  segments?: KillSegment[] | null;
  /** Diskte kapladığı yer (video + öne çıkan anlar), bayt */
  sizeBytes?: number;
}

/** Yalnızca kill'ler kaydında videonun bir bölümü (saniye). */
export interface KillSegment {
  /** Videodaki başlangıcı */
  start: number;
  duration: number;
  /** Tüm maç kaydındaki başlangıcı */
  sourceStart: number;
  /** Bölüm başındaki oyun saati */
  gameTime?: number | null;
}

// ─── Recording Mode ─────────────────────────────────────────────────────────

export type RecordingMode =
  | "FullGame"
  | "FullGameAndHighlights"
  | "HighlightsOnly"
  /** Maç bitince kayıt yalnızca kill'lerin çevresine indirilir */
  | "KillsOnly";

// ─── Hardware Encoder Info ──────────────────────────────────────────────────

export interface EncoderInfo {
  encoder_type: string;
  codec_name: string;
  vendor_name: string;
  description: string;
  is_hardware: boolean;
}

// ─── Watcher State ───────────────────────────────────────────────────────────

export type WatcherStatus =
  | "Idle"
  | "WaitingForGame"
  | "Recording"
  | "Finalizing"
  | { Error: string };

export interface WatcherState {
  status: WatcherStatus;
  gameTime: number;
  eventCount: number;
  activePlayer: ActivePlayer | null;
}

// ─── Event Filter ────────────────────────────────────────────────────────────

/** Zaman çizelgesinde gösterilebilen olay grupları; birden fazlası seçilebilir. */
export type EventCategory = "KILLS" | "DEATHS" | "ASSISTS" | "OBJECTIVES";

export const ALL_EVENT_CATEGORIES: EventCategory[] = ["KILLS", "DEATHS", "ASSISTS", "OBJECTIVES"];

/**
 * Her grubun kapsadığı olay tipleri. Multi-kill olayları aynı anda ayrıca bir
 * ChampionKill olarak da kaydedildiği için Kill yalnızca ChampionKill'dir.
 * Bu listelerde olmayan olaylar (kule, ulti vb.) zaman çizelgesinde gösterilmez.
 */
export const EVENT_CATEGORY_TYPES: Record<EventCategory, GameEventType[]> = {
  KILLS: ["ChampionKill"],
  DEATHS: ["Death"],
  ASSISTS: ["Assist"],
  OBJECTIVES: ["DragonKill", "BaronKill"],
};

// ─── Marker Colors ───────────────────────────────────────────────────────────

export const EVENT_COLORS: Record<GameEventType, string> = {
  ChampionKill: "#EAB308", // Sarı
  DoubleKill: "#F59E0B",   // Turuncu
  TripleKill: "#F97316",   // Koyu turuncu
  QuadraKill: "#EF4444",   // Kırmızı
  PentaKill: "#DC2626",    // Derin Kırmızı (Ateş)
  Death: "#991B1B",        // Koyu kırmızı
  Assist: "#3B82F6",       // Mavi
  UltimateUsed: "#A855F7", // Mor
  Ace: "#F43F5E",          // Pembe/Kırmızı
  DragonKill: "#10B981",   // Zümrüt
  BaronKill: "#8B5CF6",    // Eflatun
  RiftHerald: "#06B6D4",   // Camgöbeği
  Atakhan: "#EC4899",      // Fuşya
  Tower: "#E2E8F0",        // Gri/Gümüş
  Inhibitor: "#60A5FA",    // Açık Mavi
  GameEnd: "#64748B",      // Nötr Gri
};

export const EVENT_LABELS: Record<GameEventType, string> = {
  ChampionKill: "Kill",
  DoubleKill: "Double Kill",
  TripleKill: "Triple Kill",
  QuadraKill: "Quadra Kill",
  PentaKill: "PENTAKILL 🔥",
  Death: "Death",
  Assist: "Assist",
  UltimateUsed: "Ultimate",
  Ace: "ACE 👑",
  DragonKill: "Dragon",
  BaronKill: "Baron Nashor",
  RiftHerald: "Rift Herald",
  Atakhan: "Atakhan",
  Tower: "Kule",
  Inhibitor: "İnhibitör",
  GameEnd: "Maç Sonu",
};

export const EVENT_ICONS: Record<GameEventType, string> = {
  ChampionKill: "⚔️",
  DoubleKill: "⚔️⚔️",
  TripleKill: "💥",
  QuadraKill: "⚡",
  PentaKill: "🔥",
  Death: "💀",
  Assist: "🤝",
  UltimateUsed: "⚡",
  Ace: "👑",
  DragonKill: "🐉",
  BaronKill: "👾",
  RiftHerald: "👁️",
  Atakhan: "👹",
  Tower: "🏰",
  Inhibitor: "💎",
  GameEnd: "🏁",
};

export const MARKER_CLASS: Record<GameEventType, string> = {
  ChampionKill: "marker-kill",
  DoubleKill: "marker-kill",
  TripleKill: "marker-kill",
  QuadraKill: "marker-kill",
  PentaKill: "marker-penta",
  Death: "marker-death",
  Assist: "marker-assist",
  UltimateUsed: "marker-ultimate",
  Ace: "marker-penta",
  DragonKill: "marker-objective",
  BaronKill: "marker-objective",
  RiftHerald: "marker-objective",
  Atakhan: "marker-objective",
  Tower: "marker-objective",
  Inhibitor: "marker-objective",
  GameEnd: "marker-objective",
};

// ─── Ses Ayarları & Aygıtları ───────────────────────────────────────────────

export interface AudioSettings {
  record_desktop: boolean;
  record_microphone: boolean;
  selected_microphone: string | null;
  /** null = Windows varsayılan çıkış aygıtı */
  selected_output: string | null;
  desktop_volume: number;
  mic_volume: number;
  /** Mikrofondaki arka plan gürültüsünü bastırma düzeyi */
  noise_suppression: NoiseSuppression;
  /** Oyun, Discord ve mikrofonu karışımın yanında ayrı izlere de kaydet */
  separate_tracks: boolean;
}

/** Kayıttaki ayrı bir ses izinin anahtarı: "mic", "game", "discord" ya da "app:<exe>". */
export type StemKind = string;

export interface AudioStem {
  /** Videodaki ses izi sırası; klip oluştururken kullanılır */
  index: number;
  kind: StemKind;
  title: string;
  /** Çıkarılmış ses dosyası (yalnızca hazırlandıktan sonra var) */
  path: string;
}

export interface AudioStems {
  stems: AudioStem[];
  /** Ayrı izlerin karışımla aynı seviyede duyulması için katsayı */
  gain: number;
}

export type NoiseSuppression =
  | "Off"
  | "Light"
  | "ClassicStrong"
  | "RnnoiseNatural"
  | "Rnnoise"
  | "RnnoiseGate"
  | "Maximum";

export interface MicTestResult {
  raw_path: string;
  filtered_path: string;
}

export interface AudioDevicesInfo {
  default_output: string;
  output_devices: string[];
  input_devices: string[];
}

// ─── Video Kalite Ayarları ──────────────────────────────────────────────────

export interface VideoSettings {
  resolution: "native" | "1440p" | "1080p" | "720p";
  fps: number;
  encoder: "auto" | "nvenc" | "amf" | "qsv" | "software";
  /** CQ / CRF: düşük değer daha yüksek kalite */
  quality: number;
  max_bitrate_mbps: number;
  encoder_preset: "speed" | "balanced" | "quality";
  capture_cursor: boolean;
  audio_bitrate_kbps: number;
}

export const DEFAULT_VIDEO_SETTINGS: VideoSettings = {
  resolution: "native",
  fps: 60,
  encoder: "auto",
  quality: 21,
  max_bitrate_mbps: 30,
  encoder_preset: "balanced",
  capture_cursor: false,
  audio_bitrate_kbps: 192,
};

// ─── Depolama ───────────────────────────────────────────────────────────────

export interface StorageInfo {
  used_bytes: number;
  total_bytes: number;
  free_bytes: number;
}

// ─── Google / Drive ─────────────────────────────────────────────────────────

export interface GoogleProfile {
  name: string;
  email: string;
  picture?: string | null;
  /** Girişte Drive izni verildi mi (izin sayfasında ayrı kutu) */
  drive: boolean;
}

/** FFmpeg kurulumu (bkz. ffmpeg_setup.rs) */
export type FfmpegStatus =
  | { state: "checking" }
  | { state: "ready" }
  | { state: "downloading"; progress: number }
  | { state: "failed"; message: string };

export interface GoogleStatus {
  /** Bu sürümde Google girişi yapılandırılmış mı */
  configured: boolean;
  profile: GoogleProfile | null;
  /** Bu sürümde Akış yapılandırılmış mı */
  feed?: boolean;
}

export interface DriveFile {
  id: string;
  name: string;
  /** Paylaşım bağlantısı (bağlantıya sahip olan herkes görüntüleyebilir) */
  link: string;
  size?: number | null;
  createdTime?: string | null;
  durationSeconds?: number | null;
}

/** Akış: herkesin Drive'a paylaştığı bir video */
export interface FeedItem {
  id: string;
  name: string;
  link: string;
  /** Paylaşanın Google adı */
  uploader: string;
  createdTime?: string | null;
  size?: number | null;
  durationSeconds?: number | null;
}
