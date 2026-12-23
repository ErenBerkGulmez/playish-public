import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { AlertTriangle, CheckCircle2 } from "lucide-react";
import logoUrl from "./assets/logo.png";
import "./index.css";

// ─── Oyun İçi Bildirim ───────────────────────────────────────────────────────
// Oyunun üstünde, ekranın sağ üstünde beliren küçük bildirim penceresinin
// içeriği. Pencereyi Rust tarafı (desktop.rs) gösterip gizler; burada yalnızca
// gelen bildirim çizilir. Pencere tıklamaları geçirir ve odak almaz.

interface ToastPayload {
  kind: "started" | "finished" | "error";
  title: string;
  body: string;
}

function Toast() {
  const [toast, setToast] = useState<ToastPayload | null>(null);
  const [key, setKey] = useState(0);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    import("@tauri-apps/api/event").then(({ listen }) =>
      listen<ToastPayload>("toast", (e) => {
        setToast(e.payload);
        setKey((k) => k + 1);
      }).then((u) => (unlisten = u))
    );
    return () => unlisten?.();
  }, []);

  if (!toast) return null;

  const accent =
    toast.kind === "started" ? "ring-critical/60" : toast.kind === "error" ? "ring-amber/60" : "ring-tertiary/50";

  return (
    <div key={key} className="w-full h-full p-2 flex justify-end items-start">
      <div
        className={`toast-enter flex items-center gap-3 w-full pl-3 pr-4 py-3 rounded-xl bg-surface-container-lowest/95 ring-1 ${accent} shadow-[0_8px_30px_rgba(0,0,0,0.55)]`}
      >
        <img src={logoUrl} alt="" className="w-9 h-9 object-contain flex-shrink-0" draggable={false} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            {toast.kind === "started" && (
              <span className="w-2.5 h-2.5 rounded-full bg-critical animate-pulse flex-shrink-0" />
            )}
            {toast.kind === "finished" && <CheckCircle2 size={15} className="text-tertiary flex-shrink-0" />}
            {toast.kind === "error" && <AlertTriangle size={15} className="text-amber flex-shrink-0" />}
            <span className="type-title-sm text-on-surface truncate">{toast.title}</span>
          </div>
          <div className="type-body-sm text-on-surface-variant truncate mt-0.5">{toast.body}</div>
        </div>
      </div>
    </div>
  );
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <Toast />
  </React.StrictMode>
);
