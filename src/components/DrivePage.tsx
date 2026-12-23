import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  Cloud,
  Copy,
  ExternalLink,
  EyeOff,
  Loader2,
  MoreVertical,
  Pencil,
  Play,
  RefreshCw,
  Trash2,
  Users,
} from "lucide-react";
import { useTrimmerStore } from "../store";
import {
  NO_DRIVE_MESSAGE,
  askConfirm,
  driveDelete,
  driveList,
  driveRename,
  driveStreamUrl,
  feedList,
  feedPublish,
  feedRemove,
  googleCancelLogin,
  googleLogin,
  googleStatus,
  isNoDrive,
} from "../services/tauri";
import { formatBytes, formatClock, formatWhen } from "../format";
import { openLink } from "./ShareButton";
import Thumbnail from "./Thumbnail";
import { MenuItem } from "./ClipsPage";
import type { DriveFile } from "../types";

// ─── Drive ───────────────────────────────────────────────────────────────────
// Uygulamadan Google Drive'a paylaşılmış videolar. Video bilgisayarda yer
// kaplamadan, Drive'dan akıtılarak oynatıcıda açılır (yerel kopya silinmiş
// olsa da). Uygulama yalnızca kendi yüklediği dosyaları görebilir. Buradan
// silinen video Akış'tan da kalkar; eskiden yüklenenler Akış'a eklenebilir.

export default function DrivePage() {
  const google = useTrimmerStore((s) => s.google);
  const setGoogle = useTrimmerStore((s) => s.setGoogle);
  const openDriveVideo = useTrimmerStore((s) => s.openDriveVideo);
  const libraryVersion = useTrimmerStore((s) => s.libraryVersion);
  const forgetDriveFile = useTrimmerStore((s) => s.forgetDriveFile);
  const [files, setFiles] = useState<DriveFile[] | null>(null);
  /** Akış'ta görünen dosyalar (Akış kapalıysa null) */
  const [inFeed, setInFeed] = useState<Set<string> | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [busyLogin, setBusyLogin] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  const signedIn = !!google?.profile;
  // Girişte Drive kutusu işaretlenmemişse liste yerine izin istenir.
  const hasDrive = !!google?.profile?.drive;
  const feedEnabled = !!google?.feed;

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setFiles(await driveList());
      if (feedEnabled) {
        feedList()
          .then((items) => setInFeed(new Set(items.map((i) => i.id))))
          .catch(() => setInFeed(null));
      }
    } catch (e) {
      setError(String(e));
      if (isNoDrive(e)) googleStatus().then(setGoogle).catch(() => {});
    } finally {
      setLoading(false);
    }
  }, [setGoogle, feedEnabled]);

  useEffect(() => {
    if (hasDrive) load();
  }, [hasDrive, load, libraryVersion]);

  const play = async (file: DriveFile) => {
    try {
      openDriveVideo(file, await driveStreamUrl(file.id));
    } catch (e) {
      setError(String(e));
    }
  };

  const remove = async (file: DriveFile) => {
    if (!(await askConfirm(`“${file.name}” Drive'dan kalıcı olarak silinsin mi? Akış'tan da kalkar.`))) return;
    setBusy(file.id);
    try {
      await driveDelete(file.id);
      forgetDriveFile(file.id);
      setFiles((list) => list?.filter((f) => f.id !== file.id) ?? null);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  // Akış'taki video yeni adla tekrar eklenir; aynı dosyada en son satır geçerli.
  const rename = async (file: DriveFile, name: string) => {
    const trimmed = name.trim();
    if (!trimmed || trimmed === file.name) return;
    setBusy(file.id);
    try {
      const updated = await driveRename(file.id, trimmed);
      setFiles((list) => list?.map((f) => (f.id === file.id ? { ...f, name: updated.name } : f)) ?? null);
      if (inFeed?.has(file.id)) await feedPublish({ ...file, name: updated.name });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const unpublish = async (file: DriveFile) => {
    setBusy(file.id);
    try {
      await feedRemove(file.id);
      setInFeed((ids) => {
        const next = new Set(ids);
        next.delete(file.id);
        return next;
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const publish = async (file: DriveFile) => {
    setBusy(file.id);
    try {
      await feedPublish(file);
      setInFeed((ids) => new Set(ids).add(file.id));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  if (!google?.configured) {
    return (
      <Centered>
        <p className="type-body-md text-on-surface-variant">
          Google Drive bu sürümde kullanılamıyor.
        </p>
      </Centered>
    );
  }

  if (!hasDrive) {
    return (
      <Centered>
        <Cloud size={40} className="text-primary" />
        <h2 className="type-headline-md">Google Drive</h2>
        <p className="type-body-md text-on-surface-variant max-w-md text-center">
          {signedIn
            ? 'Girişte Drive izni verilmemiş. Butona bas, açılan Google sayfasında "Google Drive" kutusunu işaretle.'
            : "Paylaştığın videolar burada listelenir ve bilgisayarında yer kaplamadan izlenebilir. Uygulama yalnızca kendi yüklediği dosyaları görebilir."}
        </p>
        <button
          onClick={async () => {
            if (busyLogin) return;
            setBusyLogin(true);
            setError(null);
            try {
              const profile = await googleLogin();
              setGoogle({ configured: true, profile });
              if (!profile.drive) setError(NO_DRIVE_MESSAGE);
            } catch (e) {
              setError(String(e));
            } finally {
              setBusyLogin(false);
            }
          }}
          className="btn btn-primary"
        >
          {busyLogin ? <Loader2 size={15} className="animate-spin" /> : <Cloud size={15} />}
          {busyLogin
            ? "Tarayıcıda giriş yapın…"
            : signedIn
              ? "Drive iznini ver"
              : "Google ile giriş"}
        </button>
        {busyLogin && (
          <button
            onClick={() => googleCancelLogin()}
            className="type-body-sm text-on-surface-variant underline hover:text-on-surface cursor-pointer"
          >
            Girişi iptal et
          </button>
        )}
        {error && <p className="type-body-sm text-error">{error}</p>}
      </Centered>
    );
  }

  return (
    <div className="h-full overflow-y-auto p-5">
      <div className="flex flex-col gap-4">
        <div className="flex items-center justify-between bg-surface-container-low px-5 py-3 rounded-xl">
          <div className="flex items-baseline gap-2">
            <h1 className="type-headline-lg tracking-tight">Drive</h1>
            {files && (
              <span className="type-code-stats text-on-surface-variant bg-surface-container px-2 py-0.5 rounded-full">
                {files.length} Video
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

        {files && files.length === 0 && !loading && (
          <Centered>
            <p className="type-body-md text-on-surface-variant">
              Henüz paylaşılmış video yok. Bir maçı ya da klibi açıp "Paylaş"a bas.
            </p>
          </Centered>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3 w-full">
          {files?.map((file) => (
            <DriveCard
              key={file.id}
              file={file}
              busy={busy === file.id}
              copied={copied === file.id}
              feedState={!inFeed ? null : inFeed.has(file.id) ? "in" : "out"}
              onPlay={() => play(file)}
              onRename={(name) => rename(file, name)}
              onCopy={async () => {
                await navigator.clipboard.writeText(file.link);
                setCopied(file.id);
                setTimeout(() => setCopied(null), 1800);
              }}
              onAddToFeed={() => publish(file)}
              onRemoveFromFeed={() => unpublish(file)}
              onDelete={() => remove(file)}
            />
          ))}
        </div>
      </div>
    </div>
  );
}

function Centered({ children }: { children: React.ReactNode }) {
  return (
    <div className="h-full min-h-64 flex flex-col items-center justify-center gap-3 p-8">
      {children}
    </div>
  );
}

function DriveCard({
  file,
  busy,
  copied,
  feedState,
  onPlay,
  onRename,
  onCopy,
  onAddToFeed,
  onRemoveFromFeed,
  onDelete,
}: {
  file: DriveFile;
  busy: boolean;
  copied: boolean;
  /** Akış'ta mı (Akış kapalıysa null) */
  feedState: "in" | "out" | null;
  onPlay: () => void;
  onRename: (name: string) => void;
  onCopy: () => void;
  onAddToFeed: () => void;
  onRemoveFromFeed: () => void;
  onDelete: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  // Uzantı adın parçası gibi görünmesin; Drive'a yine .mp4 ile kaydedilir.
  const shownName = file.name.replace(/\.mp4$/i, "");
  const [draft, setDraft] = useState(shownName);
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
    if (draft.trim() && draft.trim() !== shownName) onRename(draft);
  };

  const duration = file.durationSeconds ?? 0;

  return (
    <div className="group flex flex-col bg-surface-container-low hover:bg-surface-container transition-all duration-200 rounded-xl shadow-sm">
      <button
        onClick={onPlay}
        aria-label={`${shownName} oynat`}
        className="relative w-full aspect-video overflow-hidden rounded-t-xl bg-surface-container-lowest cursor-pointer"
      >
        <Thumbnail
          driveFileId={file.id}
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
                  setDraft(shownName);
                  setRenaming(false);
                }
              }}
              aria-label="Video adı"
              className="w-full bg-surface-container-lowest px-2 py-1 rounded type-title-sm text-on-surface focus:outline-none focus:ring-1 focus:ring-primary"
            />
          ) : (
            <div className="type-title-sm truncate" title={shownName}>
              {shownName}
            </div>
          )}
          <p className="type-body-sm text-on-surface-variant truncate mt-1">
            {[
              duration > 0 && formatClock(duration),
              file.createdTime && formatWhen(file.createdTime),
              file.size && formatBytes(file.size),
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
                    icon={<Pencil size={14} />}
                    label="Yeniden Adlandır"
                    onClick={() => {
                      setMenuOpen(false);
                      setDraft(shownName);
                      setRenaming(true);
                    }}
                  />
                  <MenuItem
                    icon={copied ? <Check size={14} /> : <Copy size={14} />}
                    label={copied ? "Kopyalandı" : "Bağlantıyı Kopyala"}
                    onClick={() => {
                      setMenuOpen(false);
                      onCopy();
                    }}
                  />
                  {feedState === "in" && (
                    <MenuItem
                      icon={<EyeOff size={14} />}
                      label="Akış'tan Kaldır"
                      onClick={() => {
                        setMenuOpen(false);
                        onRemoveFromFeed();
                      }}
                    />
                  )}
                  {feedState === "out" && (
                    <MenuItem
                      icon={<Users size={14} />}
                      label="Akış'a Ekle"
                      onClick={() => {
                        setMenuOpen(false);
                        onAddToFeed();
                      }}
                    />
                  )}
                  <MenuItem
                    icon={<ExternalLink size={14} />}
                    label="Drive'da Aç"
                    onClick={() => {
                      setMenuOpen(false);
                      openLink(file.link);
                    }}
                  />
                  <MenuItem
                    icon={<Trash2 size={14} />}
                    label="Drive'dan Sil"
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
    </div>
  );
}
