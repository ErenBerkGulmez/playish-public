import { create } from "zustand";
import { ALL_EVENT_CATEGORIES, EVENT_CATEGORY_TYPES } from "./types";
import type {
  Clip,
  AudioStems,
  DriveFile,
  GoogleStatus,
  GameEvent,
  EventCategory,
  StemKind,
  HighlightClip,
  MatchRecord,
  WatcherState,
} from "./types";

export type AppView = "library" | "clips" | "drive" | "feed" | "settings" | "studio";

// ─── Trimmer Store ───────────────────────────────────────────────────────────

export interface TrimmerState {
  // Mevcut maç bilgileri
  currentMatch: MatchRecord | null;
  /** Oynatıcıda bir kayıt değil, kullanıcı klibi açıksa o klip */
  currentClip: Clip | null;
  /** Oynatıcıda Drive'dan akıtılan bir video açıksa o dosya */
  currentDrive: DriveFile | null;
  /** Google hesabı (giriş yapılmadıysa profile null) */
  google: GoogleStatus | null;
  /** Drive'a yüklemeler: yerel yol → ilerleme / sonuç (sayfa değişse de sürer) */
  driveJobs: Record<string, DriveJob>;
  videoDuration: number;
  currentTime: number;

  // Kırpma noktaları
  inPoint: number;
  outPoint: number;

  // Makas: klip aralığı seçme modu
  clipMode: boolean;

  // Oynatma durumu
  isPlaying: boolean;
  isLoopingRange: boolean;
  /** 0–1; oturumlar arasında hatırlanır */
  volume: number;
  muted: boolean;
  /** Kapatılan ses izleri (oyun / Discord / mikrofon); izleme ve klip için geçerli */
  stemsOff: StemKind[];
  /** Ses izlerinin seviyesi (0–1, varsayılan 1); izleme ve klip için geçerli */
  stemVolumes: Record<StemKind, number>;
  /** Açık kaydın ayrı ses izleri; yoksa boş */
  stems: AudioStems;
  /** Ayrı izler oynatıcı için hazır mı (çıkarıldı mı) */
  stemsState: "idle" | "loading" | "ready" | "error";

  // Olaylar ve filtre
  events: GameEvent[];
  /** Zaman çizelgesinde gösterilen olay grupları */
  eventFilters: EventCategory[];

  // Görünüm
  currentView: AppView;
  /** Stüdyodan geri dönülecek sayfa */
  previousView: AppView;
  searchQuery: string;

  // Game Watcher
  watcherState: WatcherState | null;
  /** Yeni bir kayıt tamamlandığında artar; listeler yeniden yüklenir. */
  libraryVersion: number;
  /** Ayarlar'dan elle güncelleme denetimi istendiğinde artar. */
  updateCheckRequest: number;

  // Eylemler
  setCurrentMatch: (match: MatchRecord | null) => void;
  openUserClip: (clip: Clip) => void;
  /** `owner`: başkasının (Akış) videosuysa paylaşanın adı */
  openDriveVideo: (file: DriveFile, url: string, owner?: string) => void;
  setGoogle: (google: GoogleStatus | null) => void;
  setDriveJob: (path: string, job: DriveJob) => void;
  /** Drive'dan silinen dosyanın "Paylaşıldı" durumlarını unutur. */
  forgetDriveFile: (fileId: string) => void;
  enterClipMode: (start?: number, end?: number) => void;
  exitClipMode: () => void;
  setHighlights: (highlights: HighlightClip[]) => void;
  setVideoDuration: (duration: number) => void;
  setCurrentTime: (time: number) => void;
  setInPoint: (time: number) => void;
  setOutPoint: (time: number) => void;
  setRange: (start: number, end: number) => void;
  setIsPlaying: (playing: boolean) => void;
  setVolume: (volume: number) => void;
  toggleMuted: () => void;
  toggleStem: (kind: StemKind) => void;
  setStemVolume: (kind: StemKind, volume: number) => void;
  resetStems: () => void;
  setStems: (stems: AudioStems) => void;
  setStemsState: (state: TrimmerState["stemsState"]) => void;
  toggleEventFilter: (category: EventCategory) => void;
  setEventFilters: (categories: EventCategory[]) => void;
  toggleLoopRange: () => void;
  setCurrentView: (view: AppView) => void;
  setSearchQuery: (query: string) => void;
  setWatcherState: (state: WatcherState | null) => void;
  bumpLibraryVersion: () => void;
  requestUpdateCheck: () => void;
  resetTrimPoints: () => void;

  // Hesaplanmış değerler
  getFilteredEvents: () => GameEvent[];
  getSelectedDuration: () => number;
  formatTime: (seconds: number) => string;
}

const VOLUME_KEY = "playish.volume";

function loadVolume(): { volume: number; muted: boolean } {
  try {
    const saved = JSON.parse(localStorage.getItem(VOLUME_KEY) ?? "null");
    if (saved && typeof saved.volume === "number") {
      return { volume: Math.max(0, Math.min(1, saved.volume)), muted: !!saved.muted };
    }
  } catch {
    // Kayıt okunamazsa varsayılan ses.
  }
  return { volume: 1, muted: false };
}

function saveVolume({ volume, muted }: { volume: number; muted: boolean }) {
  try {
    localStorage.setItem(VOLUME_KEY, JSON.stringify({ volume, muted }));
  } catch {
    // Depolama kapalıysa ses yalnızca bu oturumda geçerli olur.
  }
}

/** Bir videonun Drive'a yüklenme durumu. */
export type DriveJob =
  | { state: "uploading"; progress: number }
  | { state: "done"; file: DriveFile }
  | { state: "error"; message: string };

export const useTrimmerStore = create<TrimmerState>((set, get) => ({
  // Başlangıç değerleri
  currentMatch: null,
  videoDuration: 0,
  currentTime: 0,
  inPoint: 0,
  outPoint: 0,
  clipMode: false,
  currentClip: null,
  currentDrive: null,
  google: null,
  driveJobs: {},
  isPlaying: false,
  isLoopingRange: false,
  ...loadVolume(),
  stemsOff: [],
  stemVolumes: {},
  stems: { stems: [], gain: 1 },
  stemsState: "idle",
  events: [],
  eventFilters: ALL_EVENT_CATEGORIES,
  currentView: "library",
  previousView: "library",
  searchQuery: "",
  watcherState: null,
  libraryVersion: 0,
  updateCheckRequest: 0,

  // ─── Eylemler ────────────────────────────────────────────────────────────

  setCurrentMatch: (match) =>
    set((state) => ({
      currentMatch: match,
      currentClip: null,
      currentDrive: null,
      clipMode: false,
      events: match?.events ?? [],
      videoDuration: match?.durationSeconds ?? 0,
      inPoint: 0,
      outPoint: match?.durationSeconds ?? 0,
      currentTime: 0,
      isPlaying: false,
      isLoopingRange: false,
      currentView: match ? "studio" : state.previousView,
      previousView:
        match && state.currentView !== "studio"
          ? state.currentView
          : state.previousView,
    })),

  // Klip kendi başına bir video dosyasıdır; oynatıcıda kayıt gibi açılır.
  openUserClip: (clip) => {
    get().setCurrentMatch({
      matchId: `CLIP-${clip.id}`,
      recordedAt: clip.createdAt,
      durationSeconds: clip.duration,
      videoPath: clip.videoPath,
      activePlayer: { summonerName: clip.sourceName, championName: clip.name },
      events: [],
    });
    set({ currentClip: clip });
  },

  // Drive'daki video yerel aktarıcıdan akıtılır; klip kesme ve ses izleri yok.
  openDriveVideo: (file, url, owner) => {
    get().setCurrentMatch({
      matchId: `DRIVE-${file.id}`,
      recordedAt: file.createdTime ?? new Date().toISOString(),
      durationSeconds: file.durationSeconds ?? 0,
      videoPath: url,
      activePlayer: { summonerName: owner ?? "Google Drive", championName: file.name },
      events: [],
    });
    set({ currentDrive: file });
  },

  setGoogle: (google) => set({ google }),

  setDriveJob: (path, job) =>
    set((state) => ({ driveJobs: { ...state.driveJobs, [path]: job } })),
  forgetDriveFile: (fileId) =>
    set((state) => ({
      driveJobs: Object.fromEntries(
        Object.entries(state.driveJobs).filter(
          ([, job]) => !(job.state === "done" && job.file.id === fileId)
        )
      ),
    })),

  // Aralık verilmezse oynatma konumundan başlayan bir başlangıç seçimi yapılır;
  // kullanıcı iki ucu da istediği kadar taşıyabilir (süre sınırı yoktur).
  enterClipMode: (start, end) =>
    set((state) => {
      const duration = state.videoDuration;
      if (start != null && end != null) {
        return { clipMode: true, inPoint: Math.max(0, start), outPoint: Math.min(duration, end) };
      }
      const initial = Math.min(30, Math.max(1, duration * 0.1));
      const inPoint = Math.max(0, Math.min(state.currentTime, duration - initial));
      return {
        clipMode: true,
        inPoint,
        outPoint: Math.min(duration, inPoint + initial),
      };
    }),

  exitClipMode: () => set({ clipMode: false, isLoopingRange: false }),

  setHighlights: (highlights) =>
    set((state) => ({
      currentMatch: state.currentMatch
        ? { ...state.currentMatch, highlights }
        : null,
    })),

  // Kayıttaki süre ile dosyanın gerçek süresi farklı olabilir; kırpma
  // aralığı dosyanın dışına taşmasın.
  setVideoDuration: (duration) =>
    set((state) => ({
      videoDuration: duration,
      outPoint:
        state.outPoint === 0 ||
        state.outPoint === state.videoDuration ||
        state.outPoint > duration
          ? duration
          : state.outPoint,
      inPoint: state.inPoint >= duration ? 0 : state.inPoint,
    })),

  setCurrentTime: (time) => set({ currentTime: time }),

  setInPoint: (time) =>
    set((state) => ({
      inPoint: Math.max(0, Math.min(time, state.outPoint - 0.1)),
    })),

  setOutPoint: (time) =>
    set((state) => ({
      outPoint: Math.min(
        state.videoDuration,
        Math.max(time, state.inPoint + 0.1)
      ),
    })),

  setRange: (start, end) =>
    set({
      inPoint: Math.max(0, start),
      outPoint: Math.max(start + 0.1, end),
    }),

  setIsPlaying: (playing) => set({ isPlaying: playing }),

  // Kaydırıcı sıfırdan yukarı çekilince ses de açılır (YouTube gibi).
  setVolume: (volume) => {
    const v = Math.max(0, Math.min(1, volume));
    set({ volume: v, muted: v === 0 });
    saveVolume(get());
  },

  toggleStem: (kind) =>
    set((state) => ({
      stemsOff: state.stemsOff.includes(kind)
        ? state.stemsOff.filter((k) => k !== kind)
        : [...state.stemsOff, kind],
    })),

  // Kaydırıcıyı oynatmak, kapalı bir sesi de açar (Windows ses karıştırıcısı gibi).
  setStemVolume: (kind, volume) =>
    set((state) => ({
      stemVolumes: { ...state.stemVolumes, [kind]: Math.max(0, Math.min(1, volume)) },
      stemsOff: volume > 0 ? state.stemsOff.filter((k) => k !== kind) : state.stemsOff,
    })),

  resetStems: () => set({ stemsOff: [], stemVolumes: {} }),

  setStems: (stems) => set({ stems, stemsState: "idle" }),

  setStemsState: (stemsState) => set({ stemsState }),

  toggleMuted: () => {
    const { muted, volume } = get();
    // Ses sıfırdayken açmak, duyulabilir bir seviyeye getirir.
    set(muted ? { muted: false, volume: volume === 0 ? 0.5 : volume } : { muted: true });
    saveVolume(get());
  },

  toggleEventFilter: (category) =>
    set((state) => ({
      eventFilters: state.eventFilters.includes(category)
        ? state.eventFilters.filter((c) => c !== category)
        : [...state.eventFilters, category],
    })),

  setEventFilters: (categories) => set({ eventFilters: categories }),

  toggleLoopRange: () =>
    set((state) => ({ isLoopingRange: !state.isLoopingRange })),

  setCurrentView: (view) =>
    set(view === "studio" ? { currentView: view } : { currentView: view, currentMatch: null, isPlaying: false }),

  setSearchQuery: (query) => set({ searchQuery: query }),

  setWatcherState: (watcherState) => set({ watcherState }),

  bumpLibraryVersion: () =>
    set((state) => ({ libraryVersion: state.libraryVersion + 1 })),

  requestUpdateCheck: () =>
    set((state) => ({ updateCheckRequest: state.updateCheckRequest + 1 })),

  resetTrimPoints: () =>
    set((state) => ({
      inPoint: 0,
      outPoint: state.videoDuration,
    })),

  // ─── Hesaplanmış Değerler ────────────────────────────────────────────────

  getFilteredEvents: () => {
    const { events, eventFilters } = get();
    const types = new Set<string>(eventFilters.flatMap((c) => EVENT_CATEGORY_TYPES[c]));
    return events.filter((e) => types.has(e.type));
  },

  getSelectedDuration: () => {
    const { outPoint, inPoint } = get();
    return outPoint - inPoint;
  },

  formatTime: (seconds: number): string => {
    seconds = Math.max(0, seconds);
    const mins = Math.floor(seconds / 60);
    const secs = Math.floor(seconds % 60);
    const ms = Math.floor((seconds % 1) * 1000);
    return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}.${String(ms).padStart(3, "0")}`;
  },
}));

/** Bir ses izinin etkin seviyesi: kapalıysa 0. */
export function stemLevel(
  state: Pick<TrimmerState, "stemsOff" | "stemVolumes">,
  kind: StemKind
): number {
  return state.stemsOff.includes(kind) ? 0 : state.stemVolumes[kind] ?? 1;
}

/** Ses izlerinden biri kapatıldı ya da kısıldı mı (karışım yerine izler mi çalmalı)? */
export function stemsAdjusted(
  state: Pick<TrimmerState, "stems" | "stemsOff" | "stemVolumes">
): boolean {
  return state.stems.stems.some((s) => Math.abs(stemLevel(state, s.kind) - 1) > 0.001);
}
