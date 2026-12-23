import { useEffect, useState } from "react";
import { Minus, Square, Copy, X } from "lucide-react";
import { isTauri } from "../services/tauri";

// ─── Pencere düğmeleri ───────────────────────────────────────────────────────
// Windows'un başlık çubuğu kapalı (tauri.conf.json: decorations=false); küçült,
// büyüt/eski boyut ve kapat düğmeleri uygulamanın kendi üst çubuğunda durur.
// Pencere üst çubuktan (data-tauri-drag-region) sürüklenir, çift tıkla büyür.

async function appWindow() {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

export default function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    appWindow().then(async (win) => {
      setMaximized(await win.isMaximized());
      unlisten = await win.onResized(async () => setMaximized(await win.isMaximized()));
    });
    return () => unlisten?.();
  }, []);

  if (!isTauri()) return null;

  const button =
    "w-10 h-8 flex items-center justify-center rounded-md text-on-surface-variant transition-colors cursor-pointer";
  return (
    <div className="flex items-center gap-0.5 pl-3 ml-1 border-l border-surface-variant/60">
      <button
        onClick={async () => (await appWindow()).minimize()}
        title="Küçült"
        aria-label="Küçült"
        className={`${button} hover:bg-surface-container-high hover:text-on-surface`}
      >
        <Minus size={16} />
      </button>
      <button
        onClick={async () => (await appWindow()).toggleMaximize()}
        title={maximized ? "Eski boyut" : "Büyüt"}
        aria-label={maximized ? "Eski boyut" : "Büyüt"}
        className={`${button} hover:bg-surface-container-high hover:text-on-surface`}
      >
        {maximized ? <Copy size={13} className="-scale-x-100" /> : <Square size={13} />}
      </button>
      <button
        onClick={async () => (await appWindow()).close()}
        title="Kapat"
        aria-label="Kapat"
        className={`${button} hover:bg-[#e81123] hover:text-white`}
      >
        <X size={17} />
      </button>
    </div>
  );
}
