import { useEffect, useRef, useState } from "react";
import { useTrimmerStore } from "../store";
import { ALL_EVENT_CATEGORIES, EVENT_CATEGORY_TYPES, EVENT_COLORS } from "../types";
import type { EventCategory } from "../types";
import { Check, Filter, Handshake, LayoutGrid, Skull, Sword, Target } from "lucide-react";

// ─── Event Filters Component ─────────────────────────────────────────────────
// Zaman çizelgesindeki olay ikonlarını süzen açılır menü. Birden fazla grup
// seçilebilir; "Tüm olaylar" hepsini birden açar ya da kapatır.

const CATEGORIES: { key: EventCategory; label: string; icon: typeof Sword; color: string }[] = [
  { key: "KILLS", label: "Kill", icon: Sword, color: EVENT_COLORS.ChampionKill },
  { key: "DEATHS", label: "Death", icon: Skull, color: EVENT_COLORS.Death },
  { key: "ASSISTS", label: "Asist", icon: Handshake, color: EVENT_COLORS.Assist },
  { key: "OBJECTIVES", label: "Baron & Ejderha", icon: Target, color: EVENT_COLORS.DragonKill },
];

export default function EventFilters() {
  const { eventFilters, toggleEventFilter, setEventFilters, events } = useTrimmerStore();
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

  const count = (category: EventCategory) =>
    events.filter((e) => EVENT_CATEGORY_TYPES[category].includes(e.type)).length;
  const allSelected = ALL_EVENT_CATEGORIES.every((c) => eventFilters.includes(c));
  const total = ALL_EVENT_CATEGORIES.reduce((sum, c) => sum + count(c), 0);

  return (
    <div className="relative" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title="Olayları filtrele"
        aria-label="Olayları filtrele"
        className={`p-2 rounded-lg transition-colors cursor-pointer ${
          allSelected
            ? "text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high"
            : "text-primary bg-primary-container/20"
        }`}
      >
        <Filter size={17} />
      </button>

      {open && (
        <div
          role="group"
          aria-label="Gösterilecek olaylar"
          className="absolute right-0 bottom-full mb-2 z-40 w-56 py-1 rounded-lg bg-surface-container-high ring-1 ring-surface-variant shadow-xl"
        >
          <Option
            icon={<LayoutGrid size={14} />}
            label="Tüm olaylar"
            count={total}
            checked={allSelected}
            onToggle={() => setEventFilters(allSelected ? [] : ALL_EVENT_CATEGORIES)}
          />
          <div className="h-px my-1 bg-surface-variant/60" />
          {CATEGORIES.map(({ key, label, icon: Icon, color }) => (
            <Option
              key={key}
              icon={<Icon size={14} style={{ color }} />}
              label={label}
              count={count(key)}
              checked={eventFilters.includes(key)}
              onToggle={() => toggleEventFilter(key)}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function Option({
  icon,
  label,
  count,
  checked,
  onToggle,
}: {
  icon: React.ReactNode;
  label: string;
  count: number;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      role="checkbox"
      aria-checked={checked}
      onClick={onToggle}
      className="w-full flex items-center gap-2.5 px-3 py-2 type-body-sm text-on-surface hover:bg-surface-container-highest cursor-pointer"
    >
      <span
        className={`w-4 h-4 flex-shrink-0 rounded flex items-center justify-center ring-1 transition-colors ${
          checked
            ? "bg-primary-container ring-primary-container text-white"
            : "ring-outline-variant"
        }`}
      >
        {checked && <Check size={12} strokeWidth={3} />}
      </span>
      {icon}
      <span className="flex-1 text-left">{label}</span>
      <span className="type-code-stats text-on-surface-variant">{count}</span>
    </button>
  );
}
