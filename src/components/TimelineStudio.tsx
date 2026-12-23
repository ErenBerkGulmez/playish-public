import { useRef, useCallback, useEffect, useMemo, useState } from "react";
import { useTrimmerStore } from "../store";
import VideoPlayer from "./VideoPlayer";
import Timeline from "./Timeline";
import TrimControls from "./TrimControls";
import Thumbnail from "./Thumbnail";
import { useMatches } from "./MatchLibrary";
import { useStemPlayback } from "./useStemPlayback";
import ShareButton, { openLink } from "./ShareButton";
import { askConfirm, deleteClip, deleteMatch, openInExplorer } from "../services/tauri";
import { formatClock, formatWhen, getKda, getMatchSubtitle } from "../format";
import type { MatchRecord } from "../types";
import { ChevronLeft, ChevronsLeft, ChevronsRight, ExternalLink, FolderOpen, Trash2 } from "lucide-react";

/** Ok tuşuna bu süreden kısa basılırsa 5 sn atlanır, daha uzun basılı tutulursa 2× sarılır. */
const HOLD_MS = 300;
const SKIP_SECONDS = 5;
/** Geri sarma: her 100 ms'de 0,2 sn geri (≈ 2× hızla geri). */
const REWIND_TICK_MS = 100;
const REWIND_STEP = 0.2;

type ArrowHold = {
  key: "ArrowLeft" | "ArrowRight";
  timer: number;
  interval?: number;
  active: boolean;
  wasPaused: boolean;
  rate: number;
};

// ─── Timeline Studio Component ───────────────────────────────────────────────
// Outplayed tarzı oynatıcı ekranı: üstte maç şeridi, ince başlık satırı,
// video, tek satırlık araç çubuğu ve olay ikonlu zaman çizelgesi.

export default function TimelineStudio() {
  const videoRef = useRef<HTMLVideoElement>(null);
  const {
    currentMatch,
    isPlaying,
    clipMode,
    setCurrentTime,
    setIsPlaying,
    setInPoint,
    setOutPoint,
    setVideoDuration,
    setCurrentMatch,
    currentClip,
    currentDrive,
    bumpLibraryVersion,
  } = useTrimmerStore();

  // Ses izlerinden biri kapatıldıysa video susar, açık izler ayrıca çalınır.
  const { active: stemPlayback } = useStemPlayback(videoRef);

  /** Videoyu sarar; klip modunda oynatma konumu seçili aralığın dışına çıkamaz. */
  const seekTo = useCallback((time: number) => {
    const video = videoRef.current;
    if (!video) return;
    const { clipMode, inPoint, outPoint } = useTrimmerStore.getState();
    const max = Number.isFinite(video.duration) ? video.duration : time;
    const t = clipMode
      ? Math.max(inPoint, Math.min(outPoint, time))
      : Math.max(0, Math.min(max, time));
    video.currentTime = t;
    setCurrentTime(t);
  }, [setCurrentTime]);

  /** Klip modunda aralığın dışına çıkıldıysa düzeltir; oynamaya devam ediyorsa true. */
  function enforceClipRange(): boolean {
    const video = videoRef.current;
    const { clipMode, inPoint, outPoint, isLoopingRange } = useTrimmerStore.getState();
    if (!video || !clipMode || video.paused) return false;
    if (video.currentTime < inPoint - 0.05) {
      video.currentTime = inPoint;
    } else if (video.currentTime >= outPoint) {
      if (!isLoopingRange) {
        video.pause();
        video.currentTime = outPoint;
        return false;
      }
      video.currentTime = inPoint;
    }
    return true;
  }

  // Klip modunda oynatma her zaman seçili aralığın içinden başlar.
  const togglePlayPause = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (!video.paused) {
      video.pause();
      return;
    }
    const { clipMode, inPoint, outPoint } = useTrimmerStore.getState();
    if (clipMode && (video.currentTime < inPoint || video.currentTime >= outPoint - 0.05)) {
      video.currentTime = inPoint;
    }
    video.play();
  }, []);

  // ─── Ok tuşları: kısa bas 5 sn atla, basılı tut 2× ileri/geri sar ─────
  const holdRef = useRef<ArrowHold | null>(null);
  const [holdMode, setHoldMode] = useState<"forward" | "backward" | null>(null);

  const startArrow = useCallback(
    (key: "ArrowLeft" | "ArrowRight") => {
      const video = videoRef.current;
      if (!video || holdRef.current) return;
      const hold: ArrowHold = {
        key,
        active: false,
        wasPaused: video.paused,
        rate: video.playbackRate,
        timer: window.setTimeout(() => {
          hold.active = true;
          if (key === "ArrowRight") {
            video.playbackRate = 2;
            if (video.paused) video.play();
            setHoldMode("forward");
          } else {
            video.pause();
            hold.interval = window.setInterval(
              () => seekTo(video.currentTime - REWIND_STEP),
              REWIND_TICK_MS
            );
            setHoldMode("backward");
          }
        }, HOLD_MS),
      };
      holdRef.current = hold;
    },
    [seekTo]
  );

  /** `skip`: kısa basışta 5 sn atlanır (pencere odağı kaybolunca atlanmaz). */
  const endArrow = useCallback(
    (skip: boolean) => {
      const hold = holdRef.current;
      const video = videoRef.current;
      holdRef.current = null;
      if (!hold || !video) return;
      window.clearTimeout(hold.timer);
      if (hold.interval) window.clearInterval(hold.interval);
      if (!hold.active) {
        if (skip) {
          seekTo(video.currentTime + (hold.key === "ArrowRight" ? SKIP_SECONDS : -SKIP_SECONDS));
        }
        return;
      }
      if (hold.key === "ArrowRight") {
        video.playbackRate = hold.rate;
        if (hold.wasPaused) video.pause();
      } else if (!hold.wasPaused) {
        video.play();
      }
      setHoldMode(null);
    },
    [seekTo]
  );

  useEffect(() => {
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === holdRef.current?.key) endArrow(true);
    };
    const onBlur = () => endArrow(false);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
      endArrow(false);
    };
  }, [endArrow]);

  // ─── Klavye Kısayolları ────────────────────────────────────────────────

  const handleKeyDown = useCallback(
    (e: KeyboardEvent) => {
      // Input alanlarında kısayolları devre dışı bırak
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement
      ) {
        return;
      }

      const video = videoRef.current;
      if (!video) return;

      switch (e.key) {
        case " ": // Space: Oynat / Duraklat
          e.preventDefault();
          togglePlayPause();
          break;

        case "m":
        case "M": // M: sesi kapat / aç
          e.preventDefault();
          useTrimmerStore.getState().toggleMuted();
          break;

        case "i":
        case "I":
        case "[": // I veya [: klip başlangıcını ata
          if (!useTrimmerStore.getState().clipMode) break;
          e.preventDefault();
          setInPoint(video.currentTime);
          break;

        case "o":
        case "O":
        case "]": // O veya ]: klip bitişini ata
          if (!useTrimmerStore.getState().clipMode) break;
          e.preventDefault();
          setOutPoint(video.currentTime);
          break;

        case "j":
        case "J": // J: 5 saniye geri
          e.preventDefault();
          seekTo(video.currentTime - 5);
          break;

        case "l":
        case "L": // L: 5 saniye ileri
          e.preventDefault();
          seekTo(video.currentTime + 5);
          break;

        case "ArrowLeft": // Sol ok: kısa bas 5 sn geri, basılı tut 2× geri sar
        case "ArrowRight": // Sağ ok: kısa bas 5 sn ileri, basılı tut 2× ileri
          e.preventDefault();
          if (!e.repeat) startArrow(e.key);
          break;

        case ",": // Virgül: 1 kare (frame) geri (~1/60s)
          e.preventDefault();
          seekTo(video.currentTime - 1 / 60);
          break;

        case ".": // Nokta: 1 kare ileri
          e.preventDefault();
          seekTo(video.currentTime + 1 / 60);
          break;
      }
    },
    [setInPoint, setOutPoint, togglePlayPause, seekTo, startArrow]
  );

  useEffect(() => {
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [handleKeyDown]);

  // ─── Video Event Handlers ─────────────────────────────────────────────

  const handleTimeUpdate = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;

    setCurrentTime(video.currentTime);
    enforceClipRange();
  }, [setCurrentTime]);

  // Klip modunda yalnızca seçili aralık oynar: bitişte durur (döngü açıksa
  // başa sarar). timeupdate saniyede ~4 kez geldiği için ayrıca her karede
  // bakılır; pencere küçültülüp kareler çizilmezse timeupdate yine yakalar.
  useEffect(() => {
    if (!clipMode || !isPlaying) return;
    let frame = 0;
    const check = () => {
      if (enforceClipRange()) frame = requestAnimationFrame(check);
    };
    frame = requestAnimationFrame(check);
    return () => cancelAnimationFrame(frame);
  }, [clipMode, isPlaying]);

  // Klip moduna girilince oynatma klibin başına gider. Aralık değişip oynatma
  // konumu dışarıda kalırsa da başa alınır.
  const inPoint = useTrimmerStore((s) => s.inPoint);
  const outPoint = useTrimmerStore((s) => s.outPoint);
  useEffect(() => {
    if (clipMode) seekTo(useTrimmerStore.getState().inPoint);
  }, [clipMode, seekTo]);
  useEffect(() => {
    const video = videoRef.current;
    if (!clipMode || !video) return;
    if (video.currentTime < inPoint - 0.05 || video.currentTime > outPoint + 0.05) {
      seekTo(inPoint);
    }
  }, [clipMode, inPoint, outPoint, seekTo]);

  const handleLoadedMetadata = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;

    // Yarım kalmış (fragmented) kayıtlarda süre başta bilinmeyebilir.
    if (Number.isFinite(video.duration) && video.duration > 0) {
      setVideoDuration(video.duration);
    }
  }, [setVideoDuration]);

  const handlePlayPause = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;

    setIsPlaying(!video.paused);
  }, [setIsPlaying]);

  if (!currentMatch) return null;

  const handleDelete = async () => {
    const what = currentClip ? "klip" : "maç kaydı";
    if (!(await askConfirm(`Bu ${what} kalıcı olarak silinsin mi?`))) return;
    if (currentClip) {
      if (!(await deleteClip(currentClip.id))) return;
    } else if (!(await deleteMatch(currentMatch.matchId))) {
      return;
    }
    setCurrentMatch(null);
    bumpLibraryVersion();
  };

  const title = currentClip ? currentClip.name : currentMatch.activePlayer.championName;
  const subtitle = currentDrive
    ? `${currentMatch.activePlayer.summonerName} · ${formatWhen(currentMatch.recordedAt)}`
    : currentClip
      ? `${currentClip.sourceName} kaydından`
      : `${getMatchSubtitle(currentMatch)} · ${formatWhen(currentMatch.recordedAt)}`;

  return (
    <div className="flex flex-col h-full animate-fade-in">
      {!currentClip && !currentDrive && <MatchStrip current={currentMatch} />}

      {/* ─── Başlık satırı ──────────────────────────────────────────────── */}
      <div className="flex-shrink-0 flex items-center gap-2 px-4 pt-3 pb-2">
        <button
          onClick={() => setCurrentMatch(null)}
          title="Geri"
          aria-label="Geri"
          className="p-1.5 -ml-1.5 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors cursor-pointer"
        >
          <ChevronLeft size={18} />
        </button>
        <h1 className="type-title-sm text-on-surface truncate">{title}</h1>
        <span className="type-body-sm text-on-surface-variant truncate">{subtitle}</span>

        <div className="flex-1" />

        {currentDrive ? (
          <IconButton label="Drive'da aç" onClick={() => openLink(currentDrive.link)}>
            <ExternalLink size={16} />
          </IconButton>
        ) : (
          <>
            <ShareButton path={currentMatch.videoPath} />
            <IconButton
              label="Klasörde göster"
              onClick={() => openInExplorer(currentMatch.videoPath)}
            >
              <FolderOpen size={16} />
            </IconButton>
            <IconButton label="Sil" onClick={handleDelete} danger>
              <Trash2 size={16} />
            </IconButton>
          </>
        )}
      </div>

      {/* ─── Video ──────────────────────────────────────────────────────── */}
      <div className="relative flex-1 min-h-0 px-4">
        {holdMode && (
          <div className="absolute top-4 left-1/2 -translate-x-1/2 z-20 flex items-center gap-1 px-3 py-1.5 rounded-full bg-surface-container-lowest/85 backdrop-blur-md type-title-sm text-on-surface pointer-events-none">
            {holdMode === "backward" ? <ChevronsLeft size={16} /> : null}
            2×
            {holdMode === "forward" ? <ChevronsRight size={16} /> : null}
          </div>
        )}
        <VideoPlayer
          videoRef={videoRef}
          videoPath={currentMatch.videoPath}
          onTimeUpdate={handleTimeUpdate}
          onLoadedMetadata={handleLoadedMetadata}
          onPlay={handlePlayPause}
          onPause={handlePlayPause}
          isPlaying={isPlaying}
          togglePlayPause={togglePlayPause}
          forceMuted={stemPlayback}
        />
      </div>

      {/* ─── Araç çubuğu + zaman çizelgesi ──────────────────────────────── */}
      <div className="flex-shrink-0 px-4 pt-3 pb-4 flex flex-col gap-2">
        <TrimControls seekTo={seekTo} videoRef={videoRef} togglePlayPause={togglePlayPause} />
        <Timeline seekTo={seekTo} />
      </div>
    </div>
  );
}

function IconButton({
  label,
  onClick,
  danger,
  children,
}: {
  label: string;
  onClick: () => void;
  danger?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={onClick}
      title={label}
      aria-label={label}
      className={`p-2 rounded-lg text-on-surface-variant hover:bg-surface-container-high transition-colors cursor-pointer ${
        danger ? "hover:text-error" : "hover:text-on-surface"
      }`}
    >
      {children}
    </button>
  );
}

// ─── Maç şeridi ─────────────────────────────────────────────────────────────
// Outplayed'deki gibi diğer maçlara tek tıkla geçiş.

function MatchStrip({ current }: { current: MatchRecord }) {
  const { matches } = useMatches();
  const setCurrentMatch = useTrimmerStore((s) => s.setCurrentMatch);
  const activeRef = useRef<HTMLButtonElement>(null);

  const sorted = useMemo(
    () =>
      [...matches].sort(
        (a, b) => new Date(b.recordedAt).getTime() - new Date(a.recordedAt).getTime()
      ),
    [matches]
  );

  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [current.matchId, sorted.length]);

  if (sorted.length < 2) return null;

  return (
    <div
      className="flex-shrink-0 flex gap-2 overflow-x-auto px-4 pt-3 pb-1 [scrollbar-width:none]"
      onWheel={(e) => {
        // Fare tekerleği şeridi yatay kaydırsın.
        if (e.deltaY !== 0) e.currentTarget.scrollLeft += e.deltaY;
      }}
    >
      {sorted.map((match) => {
        const active = match.matchId === current.matchId;
        const { kills, deaths, assists } = getKda(match.events);
        return (
          <button
            key={match.matchId}
            ref={active ? activeRef : undefined}
            onClick={() => !active && setCurrentMatch(match)}
            aria-current={active ? "true" : undefined}
            className={`group flex-shrink-0 w-52 flex items-center gap-2.5 p-1.5 pr-3 rounded-lg text-left transition-colors cursor-pointer ${
              active
                ? "bg-surface-container-high ring-1 ring-primary-container"
                : "bg-surface-container-low hover:bg-surface-container opacity-70 hover:opacity-100"
            }`}
          >
            <div className="w-16 h-10 flex-shrink-0 rounded-md overflow-hidden">
              <Thumbnail
                videoPath={match.videoPath}
                seekSeconds={Math.min(60, match.durationSeconds / 2)}
                fallbackLabel={match.activePlayer.championName}
                alt=""
                small
              />
            </div>
            <div className="min-w-0 flex flex-col">
              <span className="type-body-sm font-semibold text-on-surface truncate">
                {match.activePlayer.championName}
              </span>
              <span className="type-code-stats text-on-surface-variant truncate">
                {kills}/{deaths}/{assists} · {formatClock(match.durationSeconds)}
              </span>
              <span className="type-code-stats text-outline truncate">
                {formatWhen(match.recordedAt)}
              </span>
            </div>
          </button>
        );
      })}
    </div>
  );
}
