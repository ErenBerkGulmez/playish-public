import { RefObject, useEffect, useState } from "react";
import { stemLevel, stemsAdjusted, useTrimmerStore } from "../store";
import { createClip } from "../services/tauri";
import { formatClock, gameClockAt } from "../format";
import EventFilters from "./EventFilters";
import VolumeControl from "./VolumeControl";
import AudioTracksMenu from "./AudioTracksMenu";
import { Pause, Play, Repeat, Scissors, X } from "lucide-react";

// ─── Trim Controls Component ─────────────────────────────────────────────────
// Videonun altındaki tek satırlık araç çubuğu: oynat/duraklat, süre, olay
// filtresi ve makas. Makasa basılınca aynı satır klip paneline dönüşür; klip
// yalnızca "Klip Oluştur"a basıldığında Klipler klasörüne yazılır.

interface TrimControlsProps {
  seekTo: (time: number) => void;
  videoRef: RefObject<HTMLVideoElement | null>;
  /** Klip modunda yalnızca seçili aralığı oynatır (TimelineStudio). */
  togglePlayPause: () => void;
}

type Feedback =
  | { kind: "success"; text: string }
  | { kind: "error"; text: string }
  | null;

export default function TrimControls({ seekTo, videoRef, togglePlayPause }: TrimControlsProps) {
  const {
    inPoint,
    outPoint,
    isPlaying,
    isLoopingRange,
    setInPoint,
    setOutPoint,
    toggleLoopRange,
    getSelectedDuration,
    currentTime,
    videoDuration,
    currentMatch,
    currentClip,
    currentDrive,
    clipMode,
    enterClipMode,
    exitClipMode,
    setCurrentView,
    bumpLibraryVersion,
  } = useTrimmerStore();

  const [isCreating, setIsCreating] = useState(false);
  const [progress, setProgress] = useState(0);
  const [clipName, setClipName] = useState("");
  const [feedback, setFeedback] = useState<Feedback>(null);

  // Esc: seçim modundan çık
  useEffect(() => {
    if (!clipMode) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !isCreating) exitClipMode();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [clipMode, isCreating, exitClipMode]);

  const handleCreate = async () => {
    if (!currentMatch) return;

    setIsCreating(true);
    setProgress(0);
    setFeedback(null);
    videoRef.current?.pause();

    try {
      // Kapatılan sesler (ör. Discord) klibe girmez, kısılanlar kısık girer;
      // hiçbirine dokunulmadıysa kayıttaki karışım aynen kullanılır.
      const state = useTrimmerStore.getState();
      const audioTracks = stemsAdjusted(state)
        ? state.stems.stems
            .map((s) => ({ index: s.index, volume: stemLevel(state, s.kind) }))
            .filter((t) => t.volume > 0)
        : null;
      const clip = await createClip(
        currentMatch.videoPath,
        currentClip?.name ?? currentMatch.activePlayer.championName,
        inPoint,
        outPoint,
        clipName.trim() || null,
        setProgress,
        audioTracks
      );
      setFeedback({ kind: "success", text: `“${clip.name}” Klipler'e eklendi.` });
      setClipName("");
      exitClipMode();
      bumpLibraryVersion();
    } catch (err) {
      setFeedback({ kind: "error", text: `Klip oluşturulamadı: ${err}` });
    } finally {
      setIsCreating(false);
    }
  };

  const playButton = (
    <button
      className="w-9 h-9 flex-shrink-0 rounded-full flex items-center justify-center bg-surface-container-high hover:bg-primary-container text-on-surface transition-colors cursor-pointer"
      onClick={togglePlayPause}
      title={clipMode ? "Seçili aralığı oynat [Space]" : "Oynat / Duraklat [Space]"}
      aria-label={isPlaying ? "Duraklat" : "Oynat"}
    >
      {isPlaying ? <Pause size={16} /> : <Play size={16} className="ml-0.5" />}
    </button>
  );

  // Yalnızca kill'ler kaydında video maçın tamamı değil; oyun saati ayrıca gösterilir.
  const gameClock = currentMatch?.segments ? gameClockAt(currentMatch.segments, currentTime) : null;

  // ─── Normal mod ───────────────────────────────────────────────────────
  if (!clipMode) {
    return (
      <div className="flex items-center gap-3 min-h-9">
        {playButton}
        <VolumeControl />
        <span className="type-code-timecode text-on-surface-variant">
          {formatClock(currentTime)} / {formatClock(videoDuration)}
        </span>
        {gameClock != null && (
          <span
            title="Yalnızca kill'ler kaydı: bu anın oyun saati"
            className="type-code-stats text-on-surface-variant bg-surface-container-high px-2 py-0.5 rounded-full"
          >
            Oyun {formatClock(gameClock)}
          </span>
        )}

        <div className="flex-1" />

        {feedback && (
          <span
            role="status"
            className={`type-body-sm flex items-center gap-2 truncate ${
              feedback.kind === "success" ? "text-tertiary" : "text-error"
            }`}
          >
            {feedback.text}
            {feedback.kind === "success" && (
              <button
                className="underline text-on-surface hover:text-primary cursor-pointer"
                onClick={() => setCurrentView("clips")}
              >
                Aç
              </button>
            )}
          </span>
        )}

        {!currentClip && !currentDrive && <AudioTracksMenu />}
        {!currentClip && !currentDrive && <EventFilters />}
        {!currentDrive && <button
          onClick={() => {
            setFeedback(null);
            enterClipMode();
          }}
          disabled={videoDuration <= 0}
          title="Klip kes"
          aria-label="Klip kes"
          className="p-2 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
        >
          <Scissors size={17} />
        </button>}
      </div>
    );
  }

  // ─── Klip modu ────────────────────────────────────────────────────────
  const selectedDuration = getSelectedDuration();

  return (
    <div className="flex items-center gap-3 flex-wrap min-h-9">
      {playButton}
      <VolumeControl />

      <TimeField
        label="Başlangıç"
        value={inPoint}
        onChange={setInPoint}
        onSetCurrent={() => setInPoint(currentTime)}
        onJump={() => seekTo(inPoint)}
        shortcut="I"
        disabled={isCreating}
      />
      <TimeField
        label="Bitiş"
        value={outPoint}
        onChange={setOutPoint}
        onSetCurrent={() => setOutPoint(currentTime)}
        onJump={() => seekTo(Math.max(inPoint, outPoint - 2))}
        shortcut="O"
        disabled={isCreating}
      />
      <span className="type-code-stats text-on-surface-variant">
        {formatClock(selectedDuration)}
      </span>
      <button
        onClick={toggleLoopRange}
        aria-pressed={isLoopingRange}
        title="Seçili aralığı döngüde izle"
        aria-label="Seçili aralığı döngüde izle"
        className={`p-2 rounded-lg transition-colors cursor-pointer ${
          isLoopingRange
            ? "text-primary bg-primary-container/20"
            : "text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high"
        }`}
      >
        <Repeat size={15} />
      </button>

      <div className="flex-1" />

      {!currentClip && <AudioTracksMenu />}
      {isCreating ? (
        <div
          className="flex items-center gap-2 w-56"
          role="progressbar"
          aria-valuenow={Math.round(progress * 100)}
          aria-valuemin={0}
          aria-valuemax={100}
        >
          <div className="flex-1 h-1.5 bg-surface-container-high rounded-full overflow-hidden">
            <div
              className="h-full bg-primary-container transition-[width] duration-200"
              style={{ width: `${progress * 100}%` }}
            />
          </div>
          <span className="type-code-stats text-on-surface-variant">
            %{Math.round(progress * 100)}
          </span>
        </div>
      ) : (
        <>
          {feedback?.kind === "error" && (
            <span role="alert" className="type-body-sm text-error truncate">
              {feedback.text}
            </span>
          )}
          <input
            type="text"
            value={clipName}
            onChange={(e) => setClipName(e.target.value)}
            placeholder="Klip adı (isteğe bağlı)"
            aria-label="Klip adı"
            maxLength={80}
            className="w-48 bg-surface-container-low px-3 py-1.5 rounded-lg type-body-sm text-on-surface placeholder:text-outline focus:outline-none focus:ring-1 focus:ring-primary"
          />
          <button
            className="btn btn-ghost btn-sm"
            onClick={exitClipMode}
            title="İptal [Esc]"
          >
            <X size={13} />
            İptal
          </button>
          <button
            className="btn btn-primary btn-sm"
            onClick={handleCreate}
            disabled={selectedDuration < 0.1}
          >
            <Scissors size={13} />
            Klip Oluştur
          </button>
        </>
      )}
    </div>
  );
}

// ─── Başlangıç / bitiş zamanı ───────────────────────────────────────────────

function parseTime(value: string): number | null {
  // MM:SS(.mmm) veya H:MM:SS
  const parts = value.trim().split(":").map(Number);
  if (parts.some((p) => Number.isNaN(p)) || parts.length < 2 || parts.length > 3) return null;
  return parts.reduce((total, part) => total * 60 + part, 0);
}

function formatPrecise(seconds: number): string {
  const s = Math.max(0, seconds);
  const tenths = Math.floor((s % 1) * 10);
  return `${formatClock(s)}.${tenths}`;
}

function TimeField({
  label,
  value,
  onChange,
  onSetCurrent,
  onJump,
  shortcut,
  disabled,
}: {
  label: string;
  value: number;
  onChange: (time: number) => void;
  onSetCurrent: () => void;
  onJump: () => void;
  shortcut: string;
  disabled: boolean;
}) {
  const display = formatPrecise(value);
  // Yazarken alan kendi metnini tutar; dışarıdan değer değişince eşitlenir.
  const [text, setText] = useState(display);
  useEffect(() => setText(display), [display]);

  return (
    <div className="flex items-center gap-1 bg-surface-container-low rounded-lg pl-2.5 pr-1 py-0.5">
      <button
        onClick={onJump}
        className="type-code-stats text-on-surface-variant uppercase hover:text-on-surface cursor-pointer"
        title={`${label} noktasına git`}
      >
        {label}
      </button>
      <input
        type="text"
        className="w-20 bg-transparent px-1 py-1 type-code-timecode text-on-surface text-center focus:outline-none focus:ring-1 focus:ring-primary rounded"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          const t = parseTime(text);
          if (t != null) onChange(t);
          setText(display);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
        aria-label={`${label} (DD:SS)`}
        disabled={disabled}
      />
      <button
        className="px-1.5 py-0.5 rounded type-code-stats text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high cursor-pointer"
        onClick={onSetCurrent}
        title={`Oynatma konumunu ${label.toLocaleLowerCase("tr")} yap [${shortcut}]`}
        disabled={disabled}
      >
        <kbd>{shortcut}</kbd>
      </button>
    </div>
  );
}
