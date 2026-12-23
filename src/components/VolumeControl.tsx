import { Volume1, Volume2, VolumeX } from "lucide-react";
import { useTrimmerStore } from "../store";

// ─── Ses Kontrolü ────────────────────────────────────────────────────────────
// YouTube gibi: simgeye tıklamak sesi kapatıp açar, üzerine gelince ses
// seviyesi kaydırıcısı açılır.

export default function VolumeControl() {
  const { volume, muted, setVolume, toggleMuted } = useTrimmerStore();
  const level = muted ? 0 : volume;
  const Icon = level === 0 ? VolumeX : level < 0.5 ? Volume1 : Volume2;

  return (
    <div className="group/vol flex items-center">
      <button
        onClick={toggleMuted}
        title={muted ? "Sesi aç [M]" : "Sesi kapat [M]"}
        aria-label={muted ? "Sesi aç" : "Sesi kapat"}
        className="p-2 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors cursor-pointer"
      >
        <Icon size={17} />
      </button>
      <div className="w-0 opacity-0 overflow-hidden group-hover/vol:w-24 group-hover/vol:opacity-100 group-focus-within/vol:w-24 group-focus-within/vol:opacity-100 transition-all duration-200">
        <input
          type="range"
          min={0}
          max={100}
          step={1}
          value={Math.round(level * 100)}
          onChange={(e) => setVolume(Number(e.target.value) / 100)}
          aria-label="Ses seviyesi"
          className="field-range w-20 mx-2 align-middle"
        />
      </div>
    </div>
  );
}
