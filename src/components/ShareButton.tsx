import { useEffect, useState } from "react";
import { Check, Copy, ExternalLink, Loader2, Share2 } from "lucide-react";
import { useTrimmerStore } from "../store";
import {
  NO_DRIVE_MESSAGE,
  driveUpload,
  driveUploads,
  googleCancelLogin,
  googleLogin,
  googleStatus,
  isNoDrive,
} from "../services/tauri";

// ─── Paylaş (Google Drive) ───────────────────────────────────────────────────
// Yalnızca kullanıcı bastığında videoyu Google Drive'a yükler (gerekirse önce
// Google girişi), yüzde ilerlemeyi gösterir ve paylaşım bağlantısını verir.
// Yükleme sayfa değişse de sürer; durumu store'da tutulur.

export async function openLink(url: string) {
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}

export default function ShareButton({ path }: { path: string }) {
  const google = useTrimmerStore((s) => s.google);
  const setGoogle = useTrimmerStore((s) => s.setGoogle);
  const job = useTrimmerStore((s) => s.driveJobs[path]);
  const setDriveJob = useTrimmerStore((s) => s.setDriveJob);
  const [copied, setCopied] = useState(false);
  const [loggingIn, setLoggingIn] = useState(false);

  // Daha önce yüklenmişse bağlantısı hazır.
  useEffect(() => {
    if (job) return;
    driveUploads()
      .then((index) => {
        if (index[path]) setDriveJob(path, { state: "done", file: index[path] });
      })
      .catch(() => {});
  }, [path, job, setDriveJob]);

  if (!google?.configured) return null;

  // Girişte Drive kutusu işaretlenmemiş: düğme yeniden izin ister.
  const needsDrive =
    (!!google.profile && !google.profile.drive) ||
    (job?.state === "error" && isNoDrive(job.message));

  const share = async () => {
    try {
      if (!google.profile || needsDrive) {
        setLoggingIn(true);
        const profile = await googleLogin();
        setGoogle({ configured: true, profile });
        setLoggingIn(false);
        if (!profile.drive) {
          setDriveJob(path, { state: "error", message: NO_DRIVE_MESSAGE });
          return;
        }
      }
      setDriveJob(path, { state: "uploading", progress: 0 });
      const file = await driveUpload(path, (progress) =>
        setDriveJob(path, { state: "uploading", progress })
      );
      setDriveJob(path, { state: "done", file });
    } catch (e) {
      setLoggingIn(false);
      setDriveJob(path, { state: "error", message: String(e) });
      // Arka uç izin eksikliğini oturuma işledi; profil güncellensin.
      if (isNoDrive(e)) googleStatus().then(setGoogle).catch(() => {});
    }
  };

  const copy = async (link: string) => {
    await navigator.clipboard.writeText(link);
    setCopied(true);
    setTimeout(() => setCopied(false), 1800);
  };

  if (loggingIn) {
    return (
      <span className="flex items-center gap-1.5 px-2 type-body-sm text-on-surface-variant">
        <Loader2 size={14} className="animate-spin" />
        {needsDrive
          ? 'Tarayıcıda "Google Drive" kutusunu işaretleyin…'
          : "Tarayıcıda Google'a giriş yapın…"}
        <button
          onClick={() => googleCancelLogin()}
          className="underline hover:text-on-surface cursor-pointer"
        >
          İptal
        </button>
      </span>
    );
  }

  if (job?.state === "uploading") {
    const pct = Math.round(job.progress * 100);
    return (
      <div
        className="flex items-center gap-2 px-2"
        role="progressbar"
        aria-valuenow={pct}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <span className="type-body-sm text-on-surface-variant whitespace-nowrap">
          Drive'a yükleniyor
        </span>
        <div className="w-28 h-1.5 rounded-full bg-surface-container-high overflow-hidden">
          <div
            className="h-full bg-primary-container transition-[width] duration-300"
            style={{ width: `${pct}%` }}
          />
        </div>
        <span className="w-9 text-right type-code-stats text-on-surface">%{pct}</span>
      </div>
    );
  }

  if (job?.state === "done") {
    return (
      <div className="flex items-center gap-1">
        <button
          onClick={() => copy(job.file.link)}
          title={job.file.link}
          className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg type-body-sm font-medium bg-surface-container-low hover:bg-surface-container-high text-on-surface transition-colors cursor-pointer"
        >
          {copied ? <Check size={14} className="text-tertiary" /> : <Copy size={14} />}
          {copied ? "Kopyalandı" : "Bağlantıyı kopyala"}
        </button>
        <button
          onClick={() => openLink(job.file.link)}
          title="Drive'da aç"
          aria-label="Drive'da aç"
          className="p-2 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors cursor-pointer"
        >
          <ExternalLink size={15} />
        </button>
      </div>
    );
  }

  return (
    <div className="flex items-center gap-2">
      {job?.state === "error" && (
        <span className="type-body-sm text-error max-w-72 truncate" title={job.message}>
          {job.message}
        </span>
      )}
      <button
        onClick={share}
        title={
          needsDrive
            ? 'Google\'da "Google Drive" kutusunu işaretleyerek izin ver'
            : "Google Drive'a yükle ve paylaşım bağlantısı al"
        }
        className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg type-body-sm font-medium bg-primary-container hover:bg-primary-container/85 text-on-primary-container transition-colors cursor-pointer"
      >
        <Share2 size={14} />
        {needsDrive ? "Drive iznini ver" : job?.state === "error" ? "Tekrar dene" : "Paylaş"}
      </button>
    </div>
  );
}
