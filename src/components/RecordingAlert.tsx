import { AlertTriangle, Square } from "lucide-react";
import { useTrimmerStore } from "../store";
import { stopRecording } from "../services/tauri";
import { formatClock } from "../format";

// Kayıt sırasında ve kayıt hatasında sağ üstte beliren bildirim.
export default function RecordingAlert() {
  const watcherState = useTrimmerStore((s) => s.watcherState);

  if (!watcherState) {
    return null;
  }

  if (typeof watcherState.status === "object" && "Error" in watcherState.status) {
    return (
      <div className="fixed top-20 right-5 z-50 max-w-md animate-slide-in-up">
        <div className="flex items-start gap-3 p-3 rounded-xl bg-surface-container-high/95 ring-1 ring-critical/60 shadow-2xl backdrop-blur-md">
          <AlertTriangle size={18} className="text-critical mt-0.5 flex-shrink-0" />
          <div className="min-w-0">
            <div className="type-title-sm text-critical">Kayıt başlatılamadı</div>
            <div className="type-code-stats text-on-surface-variant mt-1 break-all select-text">
              {String(watcherState.status.Error)}
            </div>
          </div>
        </div>
      </div>
    );
  }

  if (watcherState.status !== "Recording") {
    return null;
  }

  const champion = watcherState.activePlayer?.championName || "League of Legends";

  return (
    <div className="fixed top-20 right-5 z-50 animate-slide-in-up">
      <div className="flex items-center gap-3 pl-4 pr-3 py-2.5 rounded-xl bg-surface-container-high/95 ring-1 ring-critical/60 shadow-[0_0_10px_rgba(239,68,68,0.35)] backdrop-blur-md">
        <span className="w-2.5 h-2.5 rounded-full bg-critical animate-pulse" />
        <div className="flex flex-col">
          <span className="type-code-stats text-critical uppercase">
            Kayıt · {formatClock(watcherState.gameTime)}
          </span>
          <span className="type-title-sm">{champion}</span>
        </div>
        <button
          onClick={() => stopRecording().catch((err) => console.error("Kayıt durdurulamadı:", err))}
          className="ml-2 flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-critical hover:bg-critical/80 text-white type-body-sm font-semibold transition-colors cursor-pointer"
          title="Kaydı sonlandır ve kaydet"
        >
          <Square size={10} fill="currentColor" />
          Durdur
        </button>
      </div>
    </div>
  );
}
