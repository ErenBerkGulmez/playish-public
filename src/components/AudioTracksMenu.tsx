import { useEffect, useRef, useState } from "react";
import {
  AppWindow,
  AudioLines,
  Gamepad2,
  Globe,
  Headphones,
  Loader2,
  Mic,
  Music,
  Volume1,
  Volume2,
  VolumeX,
} from "lucide-react";
import { stemLevel, stemsAdjusted, useTrimmerStore } from "../store";
import type { StemKind } from "../types";

// ─── Ses İzleri Menüsü ───────────────────────────────────────────────────────
// Windows ses karıştırıcısı gibi: mikrofonun ve kayıt sırasında ses çalan her
// uygulamanın (oyun, Discord, Spotify, tarayıcı...) sesini ayrı ayrı kısar ya
// da kapatır. Ayar hem izlerken hem klip oluştururken geçerlidir. Yalnızca
// ayrı izlerle kaydedilmiş maçlarda görünür.

const BROWSERS = ["app:chrome", "app:msedge", "app:firefox", "app:opera", "app:brave"];

function iconFor(kind: StemKind): typeof Mic {
  if (kind === "mic") return Mic;
  if (kind === "game") return Gamepad2;
  if (kind === "discord") return Headphones;
  if (kind === "app:spotify") return Music;
  if (BROWSERS.some((b) => kind === b || kind.startsWith(`${b}-`))) return Globe;
  return AppWindow;
}

export default function AudioTracksMenu() {
  const { stems, stemsOff, stemVolumes, stemsState, toggleStem, setStemVolume, resetStems } =
    useTrimmerStore();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  if (stems.stems.length === 0) return null;
  const anyOff = stemsAdjusted({ stems, stemsOff, stemVolumes });

  return (
    <div className="relative" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title="Sesler: oyun, Discord, mikrofon ve diğer uygulamalar"
        aria-label="Ses izleri"
        className={`p-2 rounded-lg transition-colors cursor-pointer ${
          anyOff
            ? "text-primary bg-primary-container/20"
            : "text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high"
        }`}
      >
        <AudioLines size={17} />
      </button>

      {open && (
        <div
          role="group"
          aria-label="Duyulacak sesler"
          className="absolute right-0 bottom-full mb-2 z-40 w-80 py-1 rounded-lg bg-surface-container-high ring-1 ring-surface-variant shadow-xl"
        >
          <div className="flex items-center justify-between px-3 pt-1.5 pb-1">
            <p className="type-code-stats text-on-surface-variant uppercase">
              Sesler · izleme ve klip
            </p>
            {anyOff && (
              <button
                onClick={resetStems}
                className="type-body-sm text-primary hover:underline cursor-pointer"
              >
                Sıfırla
              </button>
            )}
          </div>
          {stems.stems.map((s) => {
            const Icon = iconFor(s.kind);
            const off = stemsOff.includes(s.kind);
            const level = stemLevel({ stemsOff, stemVolumes }, s.kind);
            const shown = off ? stemVolumes[s.kind] ?? 1 : level;
            const Speaker = level === 0 ? VolumeX : level < 0.5 ? Volume1 : Volume2;
            return (
              <div key={s.kind} className="flex items-center gap-2 px-3 py-1.5">
                <Icon size={14} className="flex-shrink-0 text-on-surface-variant" />
                <span
                  className={`w-24 truncate type-body-sm ${off ? "text-outline line-through" : "text-on-surface"}`}
                  title={s.title}
                >
                  {s.title}
                </span>
                <button
                  onClick={() => toggleStem(s.kind)}
                  title={off ? `${s.title} sesini aç` : `${s.title} sesini kapat`}
                  aria-label={off ? `${s.title} sesini aç` : `${s.title} sesini kapat`}
                  aria-pressed={off}
                  className={`p-1 rounded-md transition-colors cursor-pointer ${
                    off
                      ? "text-error hover:bg-surface-container-highest"
                      : "text-on-surface-variant hover:text-on-surface hover:bg-surface-container-highest"
                  }`}
                >
                  <Speaker size={15} />
                </button>
                <input
                  type="range"
                  min={0}
                  max={100}
                  step={1}
                  value={Math.round(shown * 100)}
                  onChange={(e) => setStemVolume(s.kind, Number(e.target.value) / 100)}
                  aria-label={`${s.title} ses seviyesi`}
                  className={`field-range flex-1 min-w-0 ${off ? "opacity-40" : ""}`}
                />
                <span className="w-9 text-right type-code-stats text-on-surface-variant">
                  {Math.round(level * 100)}%
                </span>
              </div>
            );
          })}
          {stemsState === "loading" && (
            <p className="flex items-center gap-2 px-3 py-2 type-body-sm text-on-surface-variant">
              <Loader2 size={13} className="animate-spin" />
              Ses izleri hazırlanıyor…
            </p>
          )}
          {stemsState === "error" && (
            <p className="px-3 py-2 type-body-sm text-error">
              Ses izleri ayrılamadı; video karışık sesle oynuyor.
            </p>
          )}
          {anyOff && stemsState !== "error" && (
            <p className="px-3 pt-1 pb-2 type-body-sm text-on-surface-variant">
              Kapalı sesler klibe girmez, kısılanlar kısık girer.
            </p>
          )}
        </div>
      )}
    </div>
  );
}
