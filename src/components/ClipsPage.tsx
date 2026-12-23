import { useEffect, useMemo, useRef, useState } from "react";
import { useTrimmerStore } from "../store";
import { askConfirm, deleteClip, getClips, openInExplorer, renameClip } from "../services/tauri";
import { formatBytes, formatClock } from "../format";
import type { Clip } from "../types";
import Thumbnail from "./Thumbnail";
import { BulkDeleteToolbar, SelectOverlay, useBulkSelection } from "./BulkDelete";
import { FolderOpen, MoreVertical, Pencil, Play, Scissors, Trash2 } from "lucide-react";

// ─── Klipler ─────────────────────────────────────────────────────────────────
// Kullanıcının kayıtlardan makasla kestiği, her biri bağımsız bir video dosyası
// olan klipler. (Otomatik öne çıkan anlar burada listelenmez.)

function formatCreated(dateStr: string): string {
  const d = new Date(dateStr);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleString("tr-TR", {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export default function ClipsPage() {
  const { openUserClip, searchQuery, libraryVersion } = useTrimmerStore();
  const [clips, setClips] = useState<Clip[]>([]);
  const [isLoading, setIsLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    getClips().then((loaded) => {
      if (!cancelled) {
        setClips(loaded);
        setIsLoading(false);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [libraryVersion]);

  const visible = useMemo(() => {
    const q = searchQuery.trim().toLocaleLowerCase("tr");
    return q
      ? clips.filter((c) => `${c.name} ${c.sourceName}`.toLocaleLowerCase("tr").includes(q))
      : clips;
  }, [clips, searchQuery]);

  const bulkItems = useMemo(() => visible.map((c) => ({ id: c.id, sizeBytes: c.sizeBytes })), [visible]);
  const selection = useBulkSelection(bulkItems);

  const handleBulkDelete = async (ids: string[]) => {
    const deleted: string[] = [];
    for (const id of ids) {
      if (await deleteClip(id)) deleted.push(id);
    }
    const gone = new Set(deleted);
    setClips((prev) => prev.filter((c) => !gone.has(c.id)));
    return deleted;
  };

  const handleDelete = async (clip: Clip) => {
    if (!(await askConfirm(`“${clip.name}” klibi kalıcı olarak silinsin mi? Kaynak kayıt silinmez.`))) return;
    if (await deleteClip(clip.id)) {
      setClips((prev) => prev.filter((c) => c.id !== clip.id));
    }
  };

  const handleRename = async (clip: Clip, name: string) => {
    const trimmed = name.trim();
    if (!trimmed || trimmed === clip.name) return;
    if (await renameClip(clip.id, trimmed)) {
      setClips((prev) => prev.map((c) => (c.id === clip.id ? { ...c, name: trimmed } : c)));
    }
  };

  return (
    <div className="h-full overflow-y-auto p-5">
      <div className="flex flex-col w-full gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3 bg-surface-container-low px-5 py-3 rounded-xl">
          <div className="flex items-baseline gap-2">
            <h1 className="type-headline-lg tracking-tight">Klipler</h1>
            <span className="type-code-stats text-on-surface-variant bg-surface-container px-2 py-0.5 rounded-full">
              {clips.length} Klip
            </span>
          </div>
          <BulkDeleteToolbar
            selection={selection}
            unit="klip"
            disabled={visible.length === 0}
            onDelete={handleBulkDelete}
          />
        </div>

        {isLoading ? (
          <p className="type-body-md text-on-surface-variant px-1">Klipler yükleniyor...</p>
        ) : visible.length === 0 ? (
          <div className="flex flex-col items-center gap-3 text-center max-w-md mx-auto py-16">
            <div className="p-4 rounded-xl bg-surface-container-low">
              <Scissors size={36} className="text-on-surface-variant" />
            </div>
            <h2 className="type-headline-md">
              {clips.length > 0 ? "Eşleşen klip yok" : "Henüz klip yok"}
            </h2>
            <p className="type-body-md text-on-surface-variant">
              Bir kaydı açın, oynatıcıdaki <span className="text-on-surface">Klip Kes</span>{" "}
              düğmesine basın ve zaman çizelgesinde başlangıç ile bitişi seçin. Kestiğiniz bölüm ayrı
              bir video dosyası olarak burada görünür.
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3 w-full">
            {visible.map((clip) => (
              <ClipCard
                key={clip.id}
                clip={clip}
                selecting={selection.active}
                selected={selection.isSelected(clip.id)}
                onToggleSelect={() => selection.toggle(clip.id)}
                onPlay={() => openUserClip(clip)}
                onDelete={() => handleDelete(clip)}
                onRename={(name) => handleRename(clip, name)}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function ClipCard({
  clip,
  selecting,
  selected,
  onToggleSelect,
  onPlay,
  onDelete,
  onRename,
}: {
  clip: Clip;
  selecting: boolean;
  selected: boolean;
  onToggleSelect: () => void;
  onPlay: () => void;
  onDelete: () => void;
  onRename: (name: string) => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(clip.name);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const close = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menuOpen]);

  const commitRename = () => {
    setRenaming(false);
    onRename(draft);
  };

  return (
    <div className="group relative flex flex-col bg-surface-container-low hover:bg-surface-container transition-all duration-200 rounded-xl shadow-sm">
      {selecting && (
        <SelectOverlay checked={selected} label={`${clip.name} klibini seç`} onToggle={onToggleSelect} />
      )}
      <button
        onClick={onPlay}
        aria-label={`${clip.name} klibini oynat`}
        className="relative w-full aspect-video overflow-hidden rounded-t-xl bg-surface-container-lowest cursor-pointer"
      >
        <Thumbnail
          videoPath={clip.videoPath}
          seekSeconds={clip.duration * 0.3}
          fallbackLabel={clip.name}
          alt={clip.name}
        />
        <div className="absolute inset-0 bg-gradient-to-t from-surface-container-lowest/80 via-transparent to-transparent" />
        <div className="absolute bottom-2.5 right-2.5 bg-surface-container-lowest/90 px-2 py-0.5 rounded type-code-timecode backdrop-blur-md">
          {formatClock(clip.duration)}
        </div>
      </button>

      <div className="p-3 flex flex-col gap-2">
        <div>
          {renaming ? (
            <input
              autoFocus
              value={draft}
              maxLength={80}
              onChange={(e) => setDraft(e.target.value)}
              onBlur={commitRename}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitRename();
                if (e.key === "Escape") {
                  setDraft(clip.name);
                  setRenaming(false);
                }
              }}
              aria-label="Klip adı"
              className="w-full bg-surface-container-lowest px-2 py-1 rounded type-title-sm text-on-surface focus:outline-none focus:ring-1 focus:ring-primary"
            />
          ) : (
            <div className="type-title-sm truncate" title={clip.name}>
              {clip.name}
            </div>
          )}
          <p className="type-body-sm text-on-surface-variant truncate mt-1">
            {formatClock(clip.duration)} • {formatCreated(clip.createdAt)} •{" "}
            {formatBytes(clip.sizeBytes)}
          </p>
        </div>

        <div className="flex items-center justify-between pt-1">
          <button
            onClick={onPlay}
            className="bg-surface-container-high hover:bg-primary-container hover:text-on-primary-container text-on-surface px-3 py-1.5 rounded-lg type-body-sm font-medium transition-colors flex items-center gap-1.5 cursor-pointer"
          >
            <Play size={13} fill="currentColor" />
            <span>Oynat</span>
          </button>

          <div className="relative" ref={menuRef}>
            <button
              onClick={() => setMenuOpen((o) => !o)}
              aria-label="Diğer işlemler"
              aria-expanded={menuOpen}
              className="p-1.5 text-on-surface-variant hover:text-on-surface rounded-lg transition-colors cursor-pointer"
            >
              <MoreVertical size={18} />
            </button>
            {menuOpen && (
              <div className="absolute right-0 bottom-full mb-1 z-30 w-48 py-1 rounded-lg bg-surface-container-high ring-1 ring-surface-variant shadow-xl">
                <MenuItem
                  icon={<Pencil size={14} />}
                  label="Yeniden Adlandır"
                  onClick={() => {
                    setMenuOpen(false);
                    setDraft(clip.name);
                    setRenaming(true);
                  }}
                />
                <MenuItem
                  icon={<FolderOpen size={14} />}
                  label="Klasörde Göster"
                  onClick={() => {
                    setMenuOpen(false);
                    openInExplorer(clip.videoPath);
                  }}
                />
                <MenuItem
                  icon={<Trash2 size={14} />}
                  label="Klibi Sil"
                  danger
                  onClick={() => {
                    setMenuOpen(false);
                    onDelete();
                  }}
                />
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

export function MenuItem({
  icon,
  label,
  danger,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      className={`w-full flex items-center gap-2 px-3 py-2 type-body-sm hover:bg-surface-container-highest cursor-pointer ${
        danger ? "text-error" : "text-on-surface"
      }`}
    >
      {icon}
      {label}
    </button>
  );
}
