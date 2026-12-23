import { useRef, useCallback, useEffect, useMemo, useState } from "react";
import { useTrimmerStore } from "../store";
import { EVENT_COLORS, EVENT_LABELS } from "../types";
import type { GameEvent } from "../types";
import { formatClock, gameClockAt } from "../format";
import { EVENT_ICONS } from "./eventIcons";
import { ZoomOut } from "lucide-react";

// ─── Timeline Component ──────────────────────────────────────────────────────
// Outplayed tarzı sade zaman çizelgesi: üstte olay ikonları, ortada ince
// ilerleme çubuğu, altta cetvel. Fare tekerleği imlecin olduğu yere doğru
// yakınlaştırır, Shift+tekerlek yakınlaştırılmış görünümü kaydırır. Klip
// modunda seçim bandı ve sürüklenebilir başlangıç/bitiş tutamaçları eklenir.
// "Yalnızca kill'ler" kaydında video yalnızca kill bölümlerinden oluşur:
// bölümler ayraçla ayrılır, etiketler ve süreler oyun saatini gösterir.

interface TimelineProps {
  seekTo: (time: number) => void;
}

/** Cetvel etiket aralığı (saniye): görünür sürede en fazla ~8 etiket olacak şekilde seçilir. */
const LABEL_STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];

/** Kill bölümü etiketleri arasındaki en az boşluk (piksel). */
const LABEL_MIN_PX = 48;

/** En fazla bu kadar saniyelik görünüme kadar yakınlaştırılabilir. */
const MIN_VIEW_SECONDS = 5;
/** Tekerleğin bir çentiği (~100 px) görünümü ~1.5 kat yakınlaştırır. */
const ZOOM_PER_PIXEL = 0.004;

function rulerLabel(seconds: number, step: number): string {
  if (step >= 60) return `${Math.round(seconds / 60)}m`;
  return seconds === 0 ? "0s" : formatClock(seconds);
}

export default function Timeline({ seekTo }: TimelineProps) {
  const areaRef = useRef<HTMLDivElement>(null);
  const {
    videoDuration,
    currentTime,
    inPoint,
    outPoint,
    isPlaying,
    setInPoint,
    setOutPoint,
    setCurrentTime,
    getFilteredEvents,
    clipMode,
    currentMatch,
  } = useTrimmerStore();
  const segments = currentMatch?.segments ?? null;
  /** Fare/olay ipuçlarındaki saat: kill kaydında oyun saati, yoksa video zamanı. */
  const clockAt = useCallback(
    (time: number) => formatClock((segments && gameClockAt(segments, time)) ?? time),
    [segments]
  );

  const [hoverTime, setHoverTime] = useState<number | null>(null);
  // Çizelgenin piksel genişliği (bölüm etiketlerinin üst üste binmemesi için).
  const [areaWidth, setAreaWidth] = useState(0);
  useEffect(() => {
    const area = areaRef.current;
    if (!area) return;
    const observer = new ResizeObserver(([entry]) => setAreaWidth(entry.contentRect.width));
    observer.observe(area);
    return () => observer.disconnect();
  }, []);
  // Görünen zaman aralığı; yakınlaştırılmamışken tüm video.
  const [view, setView] = useState<{ start: number; end: number } | null>(null);
  const viewStart = view?.start ?? 0;
  const viewEnd = view?.end ?? videoDuration;
  const span = Math.max(0.001, viewEnd - viewStart);
  const zoomed = view !== null;

  // Başka bir video açılınca yakınlaştırma sıfırlanır.
  useEffect(() => setView(null), [videoDuration]);

  const setViewClamped = useCallback(
    (start: number, end: number) => {
      const len = Math.min(videoDuration, Math.max(MIN_VIEW_SECONDS, end - start));
      if (len >= videoDuration - 0.001) {
        setView(null);
        return;
      }
      const s = Math.max(0, Math.min(start, videoDuration - len));
      setView({ start: s, end: s + len });
    },
    [videoDuration]
  );

  const pct = useCallback((time: number) => ((time - viewStart) / span) * 100, [viewStart, span]);

  const timeAt = useCallback(
    (clientX: number) => {
      const area = areaRef.current;
      if (!area || videoDuration <= 0) return 0;
      const rect = area.getBoundingClientRect();
      const x = Math.max(0, Math.min(clientX - rect.left, rect.width));
      return viewStart + (x / rect.width) * span;
    },
    [videoDuration, viewStart, span]
  );

  // ─── Yakınlaştırma (tekerlek) ─────────────────────────────────────────
  // React'in onWheel'i pasif olduğu için sayfanın kaymasını engelleyemez.
  useEffect(() => {
    const area = areaRef.current;
    if (!area) return;
    const onWheel = (e: WheelEvent) => {
      if (videoDuration <= 0) return;
      e.preventDefault();
      const rect = area.getBoundingClientRect();
      // Satır cinsinden gelen tekerlek değerleri piksele çevrilir.
      const unit = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? rect.width : 1;
      const dx = e.deltaX * unit;
      const dy = e.deltaY * unit;
      const horizontal = e.shiftKey || Math.abs(dx) > Math.abs(dy);
      if (horizontal) {
        const delta = (e.shiftKey ? dy : dx) || dy;
        const shift = (delta / rect.width) * span;
        setViewClamped(viewStart + shift, viewEnd + shift);
        return;
      }
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      const anchor = viewStart + ratio * span;
      const nextSpan = span * Math.exp(Math.max(-300, Math.min(300, dy)) * ZOOM_PER_PIXEL);
      setViewClamped(anchor - ratio * nextSpan, anchor + (1 - ratio) * nextSpan);
    };
    area.addEventListener("wheel", onWheel, { passive: false });
    return () => area.removeEventListener("wheel", onWheel);
  }, [videoDuration, viewStart, viewEnd, span, setViewClamped]);

  // Yakınlaştırılmışken oynatma görünümün dışına çıkarsa görünüm onu takip eder.
  useEffect(() => {
    if (!zoomed || !isPlaying) return;
    if (currentTime > viewEnd || currentTime < viewStart) {
      setViewClamped(currentTime - span * 0.1, currentTime + span * 0.9);
    }
  }, [zoomed, isPlaying, currentTime, viewStart, viewEnd, span, setViewClamped]);

  // ─── Sürükleme (oynatma konumu veya klip uçları) ──────────────────────
  // Tutamaç sürüklenirken video o kareyi gösterir; bitiş bırakılınca klibin
  // başına dönülür.

  const startDrag = useCallback(
    (type: "in" | "out" | "scrub") => (e: React.MouseEvent) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();

      const apply = (clientX: number) => {
        const time = timeAt(clientX);
        if (type === "in") setInPoint(time);
        else if (type === "out") setOutPoint(time);
        const { inPoint: inP, outPoint: outP } = useTrimmerStore.getState();
        const target = type === "in" ? inP : type === "out" ? outP : time;
        setCurrentTime(target);
        seekTo(target);
      };
      apply(e.clientX);

      const onMove = (ev: MouseEvent) => apply(ev.clientX);
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        if (type === "out") {
          const start = useTrimmerStore.getState().inPoint;
          setCurrentTime(start);
          seekTo(start);
        }
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [timeAt, setInPoint, setOutPoint, setCurrentTime, seekTo]
  );

  const ruler = useMemo(() => {
    if (videoDuration <= 0) return { labels: [] as number[], ticks: [] as number[], step: 60 };
    const step = LABEL_STEPS.find((s) => span / s <= 8) ?? 3600;
    const minor = step >= 60 ? (step >= 300 ? 60 : step / 2) : step >= 5 ? step / 5 : step / 2;
    const range = (every: number) => {
      const out: number[] = [];
      for (let t = Math.ceil(viewStart / every) * every; t <= viewEnd + 1e-6; t += every) {
        out.push(Math.round(t * 1000) / 1000);
      }
      return out;
    };
    return { labels: range(step), ticks: range(minor), step };
  }, [videoDuration, viewStart, viewEnd, span]);

  const events = getFilteredEvents().filter((e) => {
    // Kill kaydında bölümlerin dışında kalan olayların (ör. bir ölüm) videosu yok.
    if (segments && e.recordingTime == null) return false;
    const t = e.recordingTime ?? e.eventTime;
    return t >= viewStart && t <= viewEnd;
  });

  // Kill kaydında cetvel etiketleri bölüm başlarıdır (oyun saatiyle); üst üste
  // binenler atlanır.
  const segmentLabels = useMemo(() => {
    if (!segments) return [];
    const out: { at: number; text: string }[] = [];
    segments.forEach((s, i) => {
      if (s.start + s.duration < viewStart || s.start > viewEnd) return;
      const at = Math.max(s.start, viewStart);
      const last = out[out.length - 1];
      if (last && ((at - last.at) / span) * areaWidth < LABEL_MIN_PX) return;
      out.push({ at, text: s.gameTime != null ? formatClock(s.gameTime + (at - s.start)) : `Kill ${i + 1}` });
    });
    return out;
  }, [segments, viewStart, viewEnd, span, areaWidth]);
  const inView = (t: number) => t >= viewStart && t <= viewEnd;
  const clampPct = (t: number) => Math.max(0, Math.min(100, pct(t)));

  return (
    <div className="relative">
      {zoomed && (
        <button
          onClick={() => setView(null)}
          title="Tüm videoyu göster"
          className="absolute -top-1 right-0 z-30 flex items-center gap-1 px-2 py-0.5 rounded-md bg-surface-container-high hover:bg-surface-container-highest type-code-stats text-on-surface-variant hover:text-on-surface cursor-pointer"
        >
          <ZoomOut size={12} />
          Tümünü göster · {(videoDuration / span).toFixed(1)}×
        </button>
      )}

      <div
        ref={areaRef}
        className="relative select-none cursor-pointer overflow-x-clip"
        onMouseDown={startDrag("scrub")}
        onMouseMove={(e) => setHoverTime(timeAt(e.clientX))}
        onMouseLeave={() => setHoverTime(null)}
        title={zoomed ? undefined : "Yakınlaştırmak için fare tekerleğini kullanın"}
      >
        {/* ─── Olay ikonları ─────────────────────────────────────────────── */}
        <div className="relative h-7">
          {events.map((event) => (
            <EventMarker
              key={event.id}
              event={event}
              clock={formatClock(segments ? event.eventTime : (event.recordingTime ?? event.eventTime))}
              left={pct(event.recordingTime ?? event.eventTime)}
              onSelect={() => {
                // Çatışmanın başını da görmek için olaydan 6 sn önceye sar.
                const t = Math.max(0, (event.recordingTime ?? event.eventTime) - 6);
                setCurrentTime(t);
                seekTo(t);
              }}
            />
          ))}
        </div>

        {/* ─── İlerleme çubuğu ───────────────────────────────────────────── */}
        <div className="relative h-1.5 mt-1 rounded-full bg-surface-container-high">
          <div
            className="absolute inset-y-0 left-0 rounded-full bg-primary-container"
            style={{ width: `${clampPct(currentTime)}%` }}
          />
          {/* Kill bölümleri arasındaki ayraçlar */}
          {segments?.slice(1).map(
            (s) =>
              inView(s.start) && (
                <div
                  key={s.start}
                  className="absolute -inset-y-1 w-1 -translate-x-1/2 bg-surface z-10"
                  style={{ left: `${pct(s.start)}%` }}
                />
              )
          )}
          {clipMode && outPoint >= viewStart && inPoint <= viewEnd && (
            <div
              className="absolute -inset-y-1 bg-secondary/25 ring-1 ring-secondary/60 rounded-sm"
              style={{
                left: `${clampPct(inPoint)}%`,
                width: `${clampPct(outPoint) - clampPct(inPoint)}%`,
              }}
            />
          )}
        </div>

        {/* ─── Cetvel ────────────────────────────────────────────────────── */}
        <div className="relative h-5 mt-1">
          {ruler.ticks.map((t) => (
            <div
              key={`t${t}`}
              className="absolute top-0 w-px h-1.5 bg-outline-variant"
              style={{ left: `${pct(t)}%` }}
            />
          ))}
          {segments
            ? segmentLabels.map((l) => (
                <span
                  key={`s${l.at}`}
                  className="absolute top-1.5 pl-1 type-code-stats text-on-surface-variant whitespace-nowrap"
                  style={{ left: `${pct(l.at)}%` }}
                >
                  {l.text}
                </span>
              ))
            : ruler.labels.map((t) => (
                <span
                  key={`l${t}`}
                  className={`absolute top-1.5 type-code-stats text-on-surface-variant ${
                    pct(t) < 2 ? "" : "-translate-x-1/2"
                  }`}
                  style={{ left: `${pct(t)}%` }}
                >
                  {rulerLabel(t, ruler.step)}
                </span>
              ))}
        </div>

        {/* ─── Oynatma konumu ────────────────────────────────────────────── */}
        {inView(currentTime) && (
          <div
            className="absolute top-0 bottom-5 w-0.5 -translate-x-1/2 bg-critical pointer-events-none z-20"
            style={{ left: `${pct(currentTime)}%` }}
          >
            <div className="absolute -bottom-1 left-1/2 -translate-x-1/2 w-2.5 h-2.5 rounded-full bg-critical" />
          </div>
        )}

        {/* ─── Fareyle gezinme ───────────────────────────────────────────── */}
        {hoverTime !== null && (
          <div
            className="absolute top-0 bottom-5 w-px bg-on-surface/25 pointer-events-none z-10"
            style={{ left: `${pct(hoverTime)}%` }}
          />
        )}

        {/* ─── Klip tutamaçları ──────────────────────────────────────────── */}
        {clipMode && (
          <>
            {inView(inPoint) && (
              <Handle
                left={pct(inPoint)}
                label={`Başlangıç ${formatClock(inPoint)}`}
                onMouseDown={startDrag("in")}
              />
            )}
            {inView(outPoint) && (
              <Handle
                left={pct(outPoint)}
                label={`Bitiş ${formatClock(outPoint)}`}
                onMouseDown={startDrag("out")}
              />
            )}
          </>
        )}
      </div>

      {/* Fare konumundaki zaman (overflow dışında kalsın diye kapsayıcının dışında) */}
      {hoverTime !== null && (
        <span
          className="absolute -top-6 -translate-x-1/2 px-1.5 py-0.5 rounded bg-surface-container-highest type-code-stats text-on-surface whitespace-nowrap pointer-events-none z-30"
          style={{ left: `${clampPct(hoverTime)}%` }}
        >
          {clockAt(hoverTime)}
        </span>
      )}
    </div>
  );
}

function EventMarker({
  event,
  clock,
  left,
  onSelect,
}: {
  event: GameEvent;
  clock: string;
  left: number;
  onSelect: () => void;
}) {
  const Icon = EVENT_ICONS[event.type];
  const who =
    event.killerName && event.victimName
      ? ` · ${event.killerName} → ${event.victimName}`
      : "";
  return (
    <button
      onMouseDown={(e) => e.stopPropagation()}
      onClick={onSelect}
      title={`${EVENT_LABELS[event.type]}${who} · ${clock}`}
      aria-label={EVENT_LABELS[event.type]}
      className="absolute bottom-0 -translate-x-1/2 p-1 rounded-md text-on-surface-variant hover:bg-surface-container-high hover:scale-110 transition-transform cursor-pointer"
      style={{ left: `${left}%`, color: EVENT_COLORS[event.type] }}
    >
      <Icon size={15} strokeWidth={2} />
    </button>
  );
}

function Handle({
  left,
  label,
  onMouseDown,
}: {
  left: number;
  label: string;
  onMouseDown: (e: React.MouseEvent) => void;
}) {
  return (
    <div
      role="slider"
      aria-label={label}
      title={label}
      onMouseDown={onMouseDown}
      className="absolute top-6 h-5 w-3 -translate-x-1/2 z-30 flex justify-center cursor-col-resize group"
      style={{ left: `${left}%` }}
    >
      <div className="w-1 h-full rounded-full bg-secondary group-hover:bg-on-surface" />
    </div>
  );
}
