import { useEffect, useMemo, useState } from "react";
import { Check, Trash2, X } from "lucide-react";
import { formatBytes } from "../format";
import { askConfirm } from "../services/tauri";

// ─── Toplu Silme ─────────────────────────────────────────────────────────────
// Maçlar ve Klipler sayfalarının ortak seçim modu: üst çubuktaki çöp kutusu
// seçim moduna geçirir, kartlarda onay kutuları çıkar, seçilenler tek onayla
// silinir.

interface BulkItem {
  id: string;
  sizeBytes: number;
}

/**
 * Seçim modunun durumunu tutar. `items` o an görünen (aramaya uyan) öğelerdir;
 * "Tümünü seç" yalnızca onları seçer, listeden düşen öğeler seçimden çıkar.
 */
export function useBulkSelection(items: BulkItem[]) {
  const [active, setActive] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());

  // Silinen ya da aramayla gizlenen öğeleri seçimden çıkar.
  useEffect(() => {
    setSelected((prev) => {
      const ids = new Set(items.map((i) => i.id));
      const next = new Set([...prev].filter((id) => ids.has(id)));
      return next.size === prev.size ? prev : next;
    });
  }, [items]);

  const exit = () => {
    setActive(false);
    setSelected(new Set());
  };

  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") exit();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active]);

  const toggle = (id: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const allSelected = items.length > 0 && selected.size === items.length;
  const toggleAll = () => setSelected(allSelected ? new Set() : new Set(items.map((i) => i.id)));

  const totalBytes = useMemo(
    () => items.filter((i) => selected.has(i.id)).reduce((sum, i) => sum + i.sizeBytes, 0),
    [items, selected]
  );

  return {
    active,
    enter: () => setActive(true),
    exit,
    selected,
    isSelected: (id: string) => selected.has(id),
    toggle,
    allSelected,
    toggleAll,
    totalBytes,
  };
}

export type BulkSelection = ReturnType<typeof useBulkSelection>;

/** Üst çubuktaki çöp kutusu; seçim modundayken seçim araçlarına dönüşür. */
export function BulkDeleteToolbar({
  selection,
  disabled,
  unit,
  onDelete,
}: {
  selection: BulkSelection;
  disabled?: boolean;
  /** "maç kaydı", "klip" ... — onay metninde kullanılır */
  unit: string;
  /** Seçilen kimlikleri siler; başarıyla silinenleri döndürür */
  onDelete: (ids: string[]) => Promise<string[]>;
}) {
  const [deleting, setDeleting] = useState(false);
  const count = selection.selected.size;

  if (!selection.active) {
    return (
      <button
        onClick={selection.enter}
        disabled={disabled}
        title="Toplu sil"
        aria-label="Toplu sil"
        className="p-2 rounded-lg text-on-surface-variant hover:text-error bg-surface-container-lowest ring-1 ring-surface-variant/40 transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default disabled:hover:text-on-surface-variant"
      >
        <Trash2 size={18} />
      </button>
    );
  }

  const handleDelete = async () => {
    if (count === 0) return;
    const size = selection.totalBytes > 0 ? ` (${formatBytes(selection.totalBytes)})` : "";
    if (!(await askConfirm(`${count} ${unit}${size} kalıcı olarak silinsin mi? Bu işlem geri alınamaz.`))) return;
    setDeleting(true);
    try {
      const deleted = await onDelete([...selection.selected]);
      if (deleted.length === count) selection.exit();
      else alert(`${count - deleted.length} ${unit} silinemedi.`);
    } finally {
      setDeleting(false);
    }
  };

  return (
    <div className="flex flex-wrap items-center gap-2">
      <span className="type-body-sm text-on-surface-variant whitespace-nowrap">
        {count} seçildi
        {count > 0 && selection.totalBytes > 0 && ` • ${formatBytes(selection.totalBytes)}`}
      </span>
      <button
        onClick={selection.toggleAll}
        disabled={deleting}
        className="px-3 py-1.5 rounded-lg type-body-sm text-on-surface bg-surface-container-lowest ring-1 ring-surface-variant/40 hover:bg-surface-container-high transition-colors cursor-pointer disabled:opacity-40"
      >
        {selection.allSelected ? "Seçimi kaldır" : "Tümünü seç"}
      </button>
      <button
        onClick={handleDelete}
        disabled={count === 0 || deleting}
        className="px-3 py-1.5 rounded-lg type-body-sm font-medium flex items-center gap-1.5 bg-critical text-white hover:brightness-110 transition cursor-pointer disabled:opacity-40 disabled:cursor-default"
      >
        <Trash2 size={14} />
        {deleting ? "Siliniyor..." : count > 0 ? `Sil (${count})` : "Sil"}
      </button>
      <button
        onClick={selection.exit}
        disabled={deleting}
        className="px-3 py-1.5 rounded-lg type-body-sm text-on-surface-variant hover:text-on-surface flex items-center gap-1 transition-colors cursor-pointer disabled:opacity-40"
      >
        <X size={14} />
        Vazgeç
      </button>
    </div>
  );
}

/**
 * Seçim modunda kartın tamamını kaplar: tıklama kartı açmak yerine seçer.
 * Kartın kökü `relative` olmalı.
 */
export function SelectOverlay({
  checked,
  label,
  onToggle,
}: {
  checked: boolean;
  label: string;
  onToggle: () => void;
}) {
  return (
    <button
      onClick={onToggle}
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      className={`absolute inset-0 z-20 rounded-xl cursor-pointer transition-colors ${
        checked
          ? "ring-2 ring-primary-container bg-primary-container/10"
          : "hover:bg-surface-container-highest/20"
      }`}
    >
      <span
        className={`absolute top-2 left-2 w-6 h-6 rounded-md flex items-center justify-center ring-2 transition-colors ${
          checked
            ? "bg-primary-container ring-primary-container text-on-primary-container"
            : "bg-surface-container-lowest/80 ring-on-surface-variant/70 backdrop-blur-sm"
        }`}
      >
        {checked && <Check size={16} strokeWidth={3} />}
      </span>
    </button>
  );
}
