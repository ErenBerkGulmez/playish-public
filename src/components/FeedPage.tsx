import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  Copy,
  ExternalLink,
  EyeOff,
  Loader2,
  MoreVertical,
  Play,
  RefreshCw,
} from "lucide-react";
import { useTrimmerStore } from "../store";
import { askConfirm, driveList, feedList, feedRemove, feedStreamUrl } from "../services/tauri";
import { formatBytes, formatClock, formatWhen } from "../format";
import { openLink } from "./ShareButton";
import Thumbnail from "./Thumbnail";
import { MenuItem } from "./ClipsPage";
import type { FeedItem } from "../types";

// ─── Akış ────────────────────────────────────────────────────────────────────
// Herkesin uygulamadan Drive'a paylaştığı videolar, en yeni önce. Liste bir
// Google Formu'nun yanıt tablosundan okunur (bkz. feed.rs); videolar giriş
// yapmadan, Drive'dan akıtılarak izlenir.

export default function FeedPage() {
  const google = useTrimmerStore((s) => s.google);
  const openDriveVideo = useTrimmerStore((s) => s.openDriveVideo);
  const libraryVersion = useTrimmerStore((s) => s.libraryVersion);
  const [items, setItems] = useState<FeedItem[] | null>(null);
  /** Kendi Drive'ımızdaki dosyalar: yalnızca bunlar Akış'tan kaldırılabilir */
  const [mine, setMine] = useState<Set<string>>(new Set());
  const [deleting, setDeleting] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const enabled = !!google?.feed;
  const hasDrive = !!google?.profile?.drive;

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setItems(await feedList());
      if (hasDrive) {
        driveList()
          .then((files) => setMine(new Set(files.map((f) => f.id))))
          .catch(() => {});
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [hasDrive]);

  useEffect(() => {
    if (enabled) load();
  }, [enabled, load, libraryVersion]);

  const play = async (item: FeedItem) => {
    try {
      openDriveVideo(item, await feedStreamUrl(item.id), item.uploader || "Akış");
    } catch (e) {
      setError(String(e));
    }
  };

  const remove = async (item: FeedItem) => {
    const name = item.name.replace(/\.mp4$/i, "");
    if (!(await askConfirm(`“${name}” Akış'tan kaldırılsın mı? Video Drive'ında kalır.`, "Kaldır")))
      return;
    setDeleting(item.id);
    try {
      await feedRemove(item.id);
      setItems((list) => list?.filter((i) => i.id !== item.id) ?? null);
    } catch (e) {
      setError(String(e));
    } finally {
      setDeleting(null);
    }
  };

  if (!enabled) {
    return (
      <div className="h-full flex items-center justify-center p-8">
        <p className="type-body-md text-on-surface-variant">Akış bu sürümde kullanılamıyor.</p>
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto p-5">
      <div className="flex flex-col gap-4">
        <div className="flex items-center justify-between bg-surface-container-low px-5 py-3 rounded-xl">
          <div className="flex items-baseline gap-2">
            <h1 className="type-headline-lg tracking-tight">Akış</h1>
            {items && (
              <span className="type-code-stats text-on-surface-variant bg-surface-container px-2 py-0.5 rounded-full">
                {items.length} Video
              </span>
            )}
          </div>
          <button
            onClick={load}
            disabled={loading}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg type-body-sm text-on-surface bg-surface-container-high hover:bg-surface-container-highest cursor-pointer disabled:opacity-60"
          >
            <RefreshCw size={14} className={loading ? "animate-spin" : ""} />
            Yenile
          </button>
        </div>

        {error && <p className="type-body-sm text-error">{error}</p>}

        {items && items.length === 0 && !loading && (
          <p className="type-body-md text-on-surface-variant text-center p-8">
            Henüz kimse video paylaşmadı. Bir klibi açıp "Paylaş"a bastığında burada herkes görür.
          </p>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3 w-full">
          {items?.map((item) => (
            <FeedCard
              key={item.id}
              item={item}
              mine={mine.has(item.id)}
              busy={deleting === item.id}
              copied={copied === item.id}
              onPlay={() => play(item)}
              onCopy={async () => {
                await navigator.clipboard.writeText(item.link);
                setCopied(item.id);
                setTimeout(() => setCopied(null), 1800);
              }}
              onDelete={() => remove(item)}
            />
          ))}
        </div>
      </div>
    </div>
  );
}

// Drive ve Klipler'deki kartların aynısı; Akış'tan kaldırma yalnızca kendi
// videolarında (dosya Drive'da kalır, silmek Drive sayfasından).
function FeedCard({
  item,
  mine,
  busy,
  copied,
  onPlay,
  onCopy,
  onDelete,
}: {
  item: FeedItem;
  mine: boolean;
  busy: boolean;
  copied: boolean;
  onPlay: () => void;
  onCopy: () => void;
  onDelete: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const shownName = item.name.replace(/\.mp4$/i, "");
  const duration = item.durationSeconds ?? 0;

  useEffect(() => {
    if (!menuOpen) return;
    const close = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menuOpen]);

  return (
    <div className="group flex flex-col bg-surface-container-low hover:bg-surface-container transition-all duration-200 rounded-xl shadow-sm">
      <button
        onClick={onPlay}
        aria-label={`${shownName} oynat`}
        className="relative w-full aspect-video overflow-hidden rounded-t-xl bg-surface-container-lowest cursor-pointer"
      >
        <Thumbnail
          driveFileId={item.id}
          publicDrive
          seekSeconds={duration * 0.3}
          fallbackLabel={shownName}
          alt={shownName}
        />
        <div className="absolute inset-0 bg-gradient-to-t from-surface-container-lowest/80 via-transparent to-transparent" />
        {duration > 0 && (
          <div className="absolute bottom-2.5 right-2.5 bg-surface-container-lowest/90 px-2 py-0.5 rounded type-code-timecode backdrop-blur-md">
            {formatClock(duration)}
          </div>
        )}
      </button>

      <div className="p-3 flex flex-col gap-2">
        <div>
          <div className="type-title-sm truncate" title={shownName}>
            {shownName}
          </div>
          <p className="type-body-sm text-on-surface-variant truncate mt-1">
            {[
              item.uploader,
              item.createdTime && formatWhen(item.createdTime),
              item.size && formatBytes(item.size),
            ]
              .filter(Boolean)
              .join(" • ")}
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

          <div className="flex items-center gap-1">
            {busy && <Loader2 size={15} className="animate-spin text-on-surface-variant" />}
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
                    icon={copied ? <Check size={14} /> : <Copy size={14} />}
                    label={copied ? "Kopyalandı" : "Bağlantıyı Kopyala"}
                    onClick={() => {
                      setMenuOpen(false);
                      onCopy();
                    }}
                  />
                  <MenuItem
                    icon={<ExternalLink size={14} />}
                    label="Drive'da Aç"
                    onClick={() => {
                      setMenuOpen(false);
                      openLink(item.link);
                    }}
                  />
                  {mine && (
                    <MenuItem
                      icon={<EyeOff size={14} />}
                      label="Akış'tan Kaldır"
                      danger
                      onClick={() => {
                        setMenuOpen(false);
                        onDelete();
                      }}
                    />
                  )}
                </div>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
