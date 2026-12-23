import type { GameEvent, KillSegment, MatchRecord } from "./types";

/** Saniyeyi `28:45` (bir saati aşarsa `1:02:10`) biçiminde yazar. */
export function formatClock(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1e12) return `${(bytes / 1e12).toFixed(bytes >= 1e13 ? 0 : 1)} TB`;
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(bytes >= 1e10 ? 0 : 1)} GB`;
  if (bytes >= 1e6) return `${Math.round(bytes / 1e6)} MB`;
  return `${Math.max(0, Math.round(bytes / 1e3))} KB`;
}

const KILL_TYPES = ["ChampionKill"];

export function getKda(events: GameEvent[]) {
  return {
    kills: events.filter((e) => KILL_TYPES.includes(e.type)).length,
    deaths: events.filter((e) => e.type === "Death").length,
    assists: events.filter((e) => e.type === "Assist").length,
  };
}

const POSITION_LABELS: Record<string, string> = {
  TOP: "Üst Koridor",
  JUNGLE: "Orman",
  MIDDLE: "Orta Koridor",
  BOTTOM: "Alt Koridor",
  UTILITY: "Destek",
};

const GAME_MODE_LABELS: Record<string, string> = {
  CLASSIC: "Sihirdar Vadisi",
  ARAM: "ARAM",
  PRACTICETOOL: "Antrenman",
  TUTORIAL: "Eğitim",
  URF: "URF",
  CHERRY: "Arena",
  NEXUSBLITZ: "Nexus Blitz",
  SWIFTPLAY: "Hızlı Oyun",
};

/** Kart alt satırı: `Üst Koridor • Sihirdar Vadisi`; veri yoksa oyuncu adı. */
export function getMatchSubtitle(match: MatchRecord): string {
  const parts: string[] = [];
  if (match.position && POSITION_LABELS[match.position]) {
    parts.push(POSITION_LABELS[match.position]);
  }
  if (match.gameMode) {
    parts.push(GAME_MODE_LABELS[match.gameMode] ?? match.gameMode);
  }
  if (parts.length === 0) {
    parts.push(match.activePlayer.summonerName);
  }
  if (match.segments) parts.push("Yalnızca kill'ler");
  return parts.join(" • ");
}

function startOfDay(d: Date): number {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

/** Bugüne göre kaç takvim günü önce kaydedildiği. */
export function daysAgo(dateStr: string, now = new Date()): number {
  const then = new Date(dateStr);
  if (Number.isNaN(then.getTime())) return Number.MAX_SAFE_INTEGER;
  return Math.round((startOfDay(now) - startOfDay(then)) / 86_400_000);
}

export function formatLongDate(d: Date): string {
  return d.toLocaleDateString("tr-TR", {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

/** Bugün/dün için saat, daha eskiler için `3 Gün Önce`. */
export function formatWhen(dateStr: string): string {
  const days = daysAgo(dateStr);
  const d = new Date(dateStr);
  if (Number.isNaN(d.getTime())) return "";
  if (days <= 1) {
    return d.toLocaleTimeString("tr-TR", { hour: "2-digit", minute: "2-digit" });
  }
  if (days < 30) return `${days} Gün Önce`;
  return d.toLocaleDateString("tr-TR", { day: "numeric", month: "short", year: "numeric" });
}

/** Yalnızca kill'ler kaydında videonun `time` anındaki bölüm. */
export function segmentAt(segments: KillSegment[], time: number): KillSegment | undefined {
  return (
    segments.find((s) => time >= s.start && time < s.start + s.duration) ??
    (time < (segments[0]?.start ?? 0) ? segments[0] : segments[segments.length - 1])
  );
}

/** Yalnızca kill'ler kaydında videonun `time` anındaki oyun saati. */
export function gameClockAt(segments: KillSegment[], time: number): number | null {
  const segment = segmentAt(segments, time);
  if (segment?.gameTime == null) return null;
  return segment.gameTime + Math.max(0, time - segment.start);
}
