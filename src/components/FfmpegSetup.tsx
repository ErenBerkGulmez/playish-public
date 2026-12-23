import { useEffect, useState } from "react";
import { AlertTriangle, Download, RefreshCw } from "lucide-react";
import { ffmpegRetry, ffmpegStatus, isTauri } from "../services/tauri";
import type { FfmpegStatus } from "../types";

// ─── FFmpeg kurulumu ─────────────────────────────────────────────────────────
// FFmpeg kurulum dosyasında gelmez; ilk açılışta bir kez indirilir (bkz.
// ffmpeg_setup.rs). Güncelleyen kullanıcıda eski kopya kullanıldığından bu çubuk
// çoğu zaman hiç görünmez; yalnızca indirme sürerken ya da başarısız olunca çıkar.

export default function FfmpegSetup() {
  const [status, setStatus] = useState<FfmpegStatus | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      unlisten = await listen<FfmpegStatus>("ffmpeg-status", (e) => setStatus(e.payload));
      setStatus(await ffmpegStatus());
    })();
    return () => unlisten?.();
  }, []);

  if (!status || status.state === "ready" || status.state === "checking") return null;

  if (status.state === "failed") {
    return (
      <Bar tone="error">
        <AlertTriangle size={15} className="flex-shrink-0" />
        <span className="truncate">
          Kayıt aracı (FFmpeg) indirilemedi; kayıt yapılamaz. {status.message}
        </span>
        <button
          onClick={() => ffmpegRetry()}
          className="ml-auto flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-surface-container-high hover:bg-surface-container-highest text-on-surface cursor-pointer whitespace-nowrap"
        >
          <RefreshCw size={13} />
          Tekrar dene
        </button>
      </Bar>
    );
  }

  const pct = Math.round(status.progress * 100);
  return (
    <Bar>
      <Download size={15} className="flex-shrink-0 text-primary" />
      <span className="whitespace-nowrap">Kayıt aracı (FFmpeg) bir kereliğine indiriliyor</span>
      <div className="flex-1 max-w-64 h-1.5 rounded-full bg-surface-container-high overflow-hidden">
        <div
          className="h-full bg-primary-container transition-[width] duration-300"
          style={{ width: `${pct}%` }}
        />
      </div>
      <span className="type-code-stats text-on-surface w-10 text-right">%{pct}</span>
    </Bar>
  );
}

function Bar({ tone, children }: { tone?: "error"; children: React.ReactNode }) {
  return (
    <div
      role="status"
      className={`flex-shrink-0 flex items-center gap-3 px-5 py-2 type-body-sm ${
        tone === "error"
          ? "bg-error/10 text-error"
          : "bg-surface-container-low text-on-surface-variant"
      }`}
    >
      {children}
    </div>
  );
}
