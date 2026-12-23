import { useCallback, useEffect, useRef, useState } from "react";
import type { Update } from "@tauri-apps/plugin-updater";
import { Download, RefreshCw, X } from "lucide-react";
import { useTrimmerStore } from "../store";
import { isTauri, logUpdateEvent } from "../services/tauri";
import { formatBytes } from "../format";

// Güncelleme ekranı: açılışta ve Ayarlar'dan istenince yeni sürüm denetlenir;
// varsa sürüm notlarıyla birlikte gösterilir, indirilip kurulur ve uygulama
// yeniden başlatılır.

type Phase =
  | { kind: "hidden" }
  | { kind: "checking" }
  | { kind: "upToDate" }
  | { kind: "available"; update: Update }
  | { kind: "downloading"; update: Update; received: number; total: number | null }
  | { kind: "installing" }
  | { kind: "error"; message: string };

export default function UpdateDialog() {
  const updateCheckRequest = useTrimmerStore((s) => s.updateCheckRequest);
  const isBusy = useTrimmerStore(
    (s) => s.watcherState?.status === "Recording" || s.watcherState?.status === "Finalizing"
  );
  const [phase, setPhase] = useState<Phase>({ kind: "hidden" });
  const dismissedVersion = useRef<string | null>(null);

  const runCheck = useCallback(async (manual: boolean) => {
    if (!isTauri()) return;
    if (manual) setPhase({ kind: "checking" });

    try {
      const { check } = await import("@tauri-apps/plugin-updater");
      const update = await check();
      await logUpdateEvent(
        update
          ? `Update available: ${update.currentVersion} -> ${update.version}`
          : "Güncelleme denetlendi: uygulama güncel"
      );
      if (update) {
        // Açılıştaki denetimde, bu oturumda "Sonra" denmiş sürüm tekrar sorulmaz.
        if (!manual && dismissedVersion.current === update.version) return;
        setPhase({ kind: "available", update });
      } else if (manual) {
        setPhase({ kind: "upToDate" });
      }
    } catch (err) {
      // Açılışta sessiz kal (çevrimdışı olabilir); elle denetimde hatayı göster.
      await logUpdateEvent(`Güncelleme denetimi başarısız: ${err}`);
      if (manual) setPhase({ kind: "error", message: String(err) });
    }
  }, []);

  useEffect(() => {
    runCheck(false);
  }, [runCheck]);

  useEffect(() => {
    if (updateCheckRequest > 0) runCheck(true);
  }, [updateCheckRequest, runCheck]);

  // İndirme ve kurulum ayrı adımlardır. İndirilen dosyanın imzası doğrulanmadan
  // kurulum başlamaz; herhangi bir adım başarısız olursa çalışan sürüme
  // dokunulmaz ve uygulama açık kalır.
  const install = async (update: Update) => {
    setPhase({ kind: "downloading", update, received: 0, total: null });

    try {
      await logUpdateEvent(`Update download started: v${update.version}`);
      let received = 0;
      let total: number | null = null;
      await update.download((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? null;
        } else if (event.event === "Progress") {
          received += event.data.chunkLength;
          setPhase({ kind: "downloading", update, received, total });
        }
      });
      await logUpdateEvent(
        `Update download completed and signature verified: ${received} bytes`
      );
    } catch (err) {
      await logUpdateEvent(`Update download or validation failed: ${err}`);
      setPhase({ kind: "error", message: `Güncelleme indirilemedi: ${err}` });
      return;
    }

    try {
      setPhase({ kind: "installing" });
      // Windows'ta kurulum programı başlatılır ve dosyaları değiştirebilmesi
      // için uygulama kapanır; kurulum bitince yeni sürümü kendisi açar.
      await logUpdateEvent(
        "Updater launch requested; application will exit so the installer can replace it"
      );
      await update.install();

      // Uygulamanın kapanmadığı platformlarda yeniden başlat.
      await logUpdateEvent("Install finished without exit; relaunching");
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    } catch (err) {
      await logUpdateEvent(`Update install failed: ${err}`);
      setPhase({
        kind: "error",
        message: `Güncelleme kurulamadı; mevcut sürüm çalışmaya devam ediyor. (${err})`,
      });
    }
  };

  if (phase.kind === "hidden") return null;

  const close = () => {
    if (phase.kind === "available") dismissedVersion.current = phase.update.version;
    setPhase({ kind: "hidden" });
  };
  const closable = phase.kind !== "downloading" && phase.kind !== "installing";

  return (
    <div
      className="fixed inset-0 z-[60] flex items-center justify-center bg-black/60 backdrop-blur-sm p-6"
      role="dialog"
      aria-modal="true"
      aria-labelledby="update-title"
    >
      <div className="w-full max-w-md rounded-xl bg-surface-container-high ring-1 ring-surface-variant shadow-2xl p-5 flex flex-col gap-4">
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2 text-primary">
            <RefreshCw size={18} className={phase.kind === "checking" ? "animate-spin" : ""} />
            <h2 id="update-title" className="type-headline-md text-on-surface">
              {phase.kind === "checking" && "Güncellemeler denetleniyor"}
              {phase.kind === "upToDate" && "Uygulama güncel"}
              {phase.kind === "available" && "Yeni sürüm hazır"}
              {phase.kind === "downloading" && "Güncelleme indiriliyor"}
              {phase.kind === "installing" && "Güncelleme kuruluyor"}
              {phase.kind === "error" && "Güncelleme denetlenemedi"}
            </h2>
          </div>
          {closable && (
            <button
              onClick={close}
              aria-label="Kapat"
              className="p-1 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-highest cursor-pointer"
            >
              <X size={16} />
            </button>
          )}
        </div>

        {phase.kind === "upToDate" && (
          <p className="type-body-md text-on-surface-variant">En son sürümü kullanıyorsunuz.</p>
        )}

        {phase.kind === "error" && (
          <p className="type-body-md text-error break-words select-text">{phase.message}</p>
        )}

        {phase.kind === "available" && (
          <>
            <p className="type-body-md text-on-surface-variant">
              <span className="type-code-timecode text-on-surface">v{phase.update.version}</span>{" "}
              yayınlandı. Şu anki sürümünüz{" "}
              <span className="type-code-timecode">v{phase.update.currentVersion}</span>.
            </p>
            {phase.update.body && (
              <div className="max-h-48 overflow-y-auto rounded-lg bg-surface-container-lowest px-3 py-2 type-body-sm text-on-surface-variant whitespace-pre-wrap select-text">
                {phase.update.body}
              </div>
            )}
            {isBusy && (
              <p className="type-body-sm text-amber">
                Şu anda kayıt sürüyor. Güncelleme uygulamayı yeniden başlatır; kayıt bitince
                güncelleyin.
              </p>
            )}
            <div className="flex items-center justify-end gap-2">
              <button className="btn btn-secondary btn-sm" onClick={close}>
                Sonra
              </button>
              <button
                className="btn btn-primary btn-sm"
                onClick={() => install(phase.update)}
                disabled={isBusy}
              >
                <Download size={14} />
                Şimdi Güncelle
              </button>
            </div>
          </>
        )}

        {phase.kind === "downloading" && (
          <div className="flex flex-col gap-2">
            <div
              className="w-full h-1.5 bg-surface-container rounded-full overflow-hidden"
              role="progressbar"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={phase.total ? Math.round((phase.received / phase.total) * 100) : undefined}
            >
              <div
                className="h-full bg-primary-container transition-[width] duration-200"
                style={{
                  width: phase.total ? `${Math.min(100, (phase.received / phase.total) * 100)}%` : "30%",
                }}
              />
            </div>
            <span className="type-code-stats text-on-surface-variant">
              {formatBytes(phase.received)}
              {phase.total ? ` / ${formatBytes(phase.total)}` : ""}
            </span>
          </div>
        )}

        {phase.kind === "installing" && (
          <p className="type-body-md text-on-surface-variant">
            Uygulama kapanacak, kurulum penceresi açılacak ve bitince yeni sürüm kendiliğinden
            başlayacak.
          </p>
        )}

        {(phase.kind === "upToDate" || phase.kind === "error") && (
          <div className="flex justify-end">
            <button className="btn btn-primary btn-sm" onClick={close}>
              Tamam
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
