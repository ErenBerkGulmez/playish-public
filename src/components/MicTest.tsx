import { useEffect, useRef, useState } from "react";
import { Mic, Pause, Play } from "lucide-react";
import { testMicrophone } from "../services/tauri";
import type { NoiseSuppression } from "../types";
import { noiseLabel } from "../noise";

// ─── Mikrofon Testi ──────────────────────────────────────────────────────────
// Seçili mikrofondan birkaç saniye kaydeder (canlı seviye göstergesiyle), sonra
// kaydı filtresiz ve seçili gürültü bastırma ile dinletir.

const TEST_SECONDS = 5;


type Phase =
  | { kind: "idle" }
  | { kind: "recording"; startedAt: number }
  | { kind: "done"; rawUrl: string; filteredUrl: string; level: NoiseSuppression }
  | { kind: "error"; message: string };

export default function MicTest({
  device,
  volume,
  noiseSuppression,
  disabled,
}: {
  device: string | null;
  volume: number;
  noiseSuppression: NoiseSuppression;
  disabled?: boolean;
}) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [level, setLevel] = useState(0);
  const [now, setNow] = useState(Date.now());
  const [playing, setPlaying] = useState<"raw" | "filtered" | null>(null);
  const audioRef = useRef<HTMLAudioElement>(null);

  // Geri sayım için saat.
  useEffect(() => {
    if (phase.kind !== "recording") return;
    const id = setInterval(() => setNow(Date.now()), 100);
    return () => clearInterval(id);
  }, [phase.kind]);

  const start = async () => {
    audioRef.current?.pause();
    setPlaying(null);
    setLevel(0);
    setPhase({ kind: "recording", startedAt: Date.now() });
    try {
      const result = await testMicrophone(device, volume, noiseSuppression, TEST_SECONDS, setLevel);
      setPhase({ kind: "done", ...result, level: noiseSuppression });
    } catch (err) {
      setPhase({ kind: "error", message: String(err) });
    } finally {
      setLevel(0);
    }
  };

  const play = (which: "raw" | "filtered") => {
    if (phase.kind !== "done" || !audioRef.current) return;
    const audio = audioRef.current;
    if (playing === which) {
      audio.pause();
      setPlaying(null);
      return;
    }
    audio.src = which === "raw" ? phase.rawUrl : phase.filteredUrl;
    audio.currentTime = 0;
    audio.play();
    setPlaying(which);
  };

  const busy = phase.kind === "recording";
  const remaining =
    phase.kind === "recording"
      ? Math.max(0, TEST_SECONDS - (now - phase.startedAt) / 1000)
      : 0;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <button
          onClick={start}
          disabled={disabled || busy}
          className="flex items-center gap-1.5 bg-surface-container-high hover:bg-surface-container-highest text-on-surface px-3 py-2 rounded-lg type-body-sm font-medium transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-default whitespace-nowrap"
        >
          <Mic size={14} className={phase.kind === "recording" ? "text-critical animate-pulse" : ""} />
          {phase.kind === "recording"
            ? remaining > 0
              ? `Konuşun… ${Math.ceil(remaining)}`
              : "Hazırlanıyor…"
            : phase.kind === "done"
                ? "Tekrar Test Et"
                : "Mikrofonu Test Et"}
        </button>

        {/* Seviye göstergesi */}
        <div
          className="flex-1 h-2 rounded-full bg-surface-container-lowest ring-1 ring-surface-variant/60 overflow-hidden"
          role="meter"
          aria-label="Mikrofon seviyesi"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(level * 100)}
        >
          <div
            className={`h-full transition-[width] duration-75 ${
              level > 0.9 ? "bg-critical" : level > 0.6 ? "bg-amber" : "bg-tertiary"
            }`}
            style={{ width: `${Math.min(100, Math.sqrt(level) * 100)}%` }}
          />
        </div>
      </div>

      {phase.kind === "recording" && remaining > 0 && (
        <p className="type-body-sm text-on-surface-variant">
          Normal sesinizle konuşun; arka planda fan veya klavye sesi varsa onu da bırakın.
        </p>
      )}

      {phase.kind === "error" && (
        <p role="alert" className="type-body-sm text-error">
          {phase.message}
        </p>
      )}

      {phase.kind === "done" && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="type-body-sm text-on-surface-variant mr-1">Dinle:</span>
          <PlayButton active={playing === "raw"} onClick={() => play("raw")}>
            Filtresiz
          </PlayButton>
          <PlayButton active={playing === "filtered"} onClick={() => play("filtered")}>
            {noiseLabel(phase.level)}
          </PlayButton>
        </div>
      )}

      <audio ref={audioRef} onEnded={() => setPlaying(null)} className="hidden" />
    </div>
  );
}

function PlayButton({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={onClick}
      aria-pressed={active}
      className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg type-body-sm font-medium transition-colors cursor-pointer ${
        active
          ? "bg-primary-container text-on-primary-container"
          : "bg-surface-container hover:bg-surface-container-high text-on-surface"
      }`}
    >
      {active ? <Pause size={13} /> : <Play size={13} />}
      {children}
    </button>
  );
}
