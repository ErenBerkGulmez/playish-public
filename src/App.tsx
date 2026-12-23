import { useCallback, useEffect, useRef, useState } from "react";
import { useTrimmerStore, type AppView } from "./store";
import MatchLibrary from "./components/MatchLibrary";
import ClipsPage from "./components/ClipsPage";
import SettingsPage from "./components/SettingsPage";
import TimelineStudio from "./components/TimelineStudio";
import RecordingAlert from "./components/RecordingAlert";
import UpdateDialog from "./components/UpdateDialog";
import DrivePage from "./components/DrivePage";
import FeedPage from "./components/FeedPage";
import GoogleAccount from "./components/GoogleAccount";
import WindowControls from "./components/WindowControls";
import FfmpegSetup from "./components/FfmpegSetup";
import {
  getStorageInfo,
  getWatcherStatus,
  startRecording,
  stopRecording,
} from "./services/tauri";
import { formatBytes, formatClock } from "./format";
import type { StorageInfo, WatcherState } from "./types";
import logoUrl from "./assets/logo.png";
import {
  Clapperboard,
  Cloud,
  Gamepad2,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Settings,
  Users,
} from "lucide-react";

const NAV_ITEMS: { view: AppView; label: string; icon: typeof Gamepad2 }[] = [
  { view: "library", label: "Maçlar", icon: Gamepad2 },
  { view: "clips", label: "Klipler", icon: Clapperboard },
  { view: "drive", label: "Drive", icon: Cloud },
  { view: "feed", label: "Akış", icon: Users },
  { view: "settings", label: "Ayarlar", icon: Settings },
];

function isBusy(state: WatcherState | null): boolean {
  return state?.status === "Recording" || state?.status === "Finalizing";
}

function App() {
  const {
    currentView,
    previousView,
    setCurrentView,
    searchQuery,
    setSearchQuery,
    watcherState,
    setWatcherState,
    bumpLibraryVersion,
    libraryVersion,
  } = useTrimmerStore();
  const [collapsed, setCollapsed] = useState(false);
  const [storage, setStorage] = useState<StorageInfo | null>(null);
  const wasBusy = useRef(false);

  // ─── Game Watcher durumu (tek noktadan yoklanır) ───────────────────────
  useEffect(() => {
    const poll = async () => {
      const state = await getWatcherStatus();
      setWatcherState(state);

      // Kayıt bittiğinde listeleri yenile.
      const busy = isBusy(state);
      if (wasBusy.current && !busy) {
        bumpLibraryVersion();
      }
      wasBusy.current = busy;
    };

    poll();
    const interval = setInterval(poll, 1000);
    return () => clearInterval(interval);
  }, [setWatcherState, bumpLibraryVersion]);

  useEffect(() => {
    getStorageInfo().then(setStorage);
  }, [libraryVersion]);

  // ─── Kaydı başlat / durdur (durum düğmesi). F8 her yerde çalışan genel bir
  // kısayoldur ve Rust tarafında ele alınır (desktop.rs).
  const isRecording = watcherState?.status === "Recording";
  const toggleRecording = useCallback(async () => {
    try {
      if (isRecording) {
        await stopRecording();
      } else {
        await startRecording();
      }
    } catch (err) {
      console.error("Kayıt başlatma/durdurma hatası:", err);
    }
  }, [isRecording]);


  const activeNav = currentView === "studio" ? previousView : currentView;
  // Google yapılandırılmamış sürümlerde eski baş harf rozeti kalır.
  const googleConfigured = useTrimmerStore((s) => s.google?.configured ?? true);
  const usedPercent =
    storage && storage.total_bytes > 0
      ? Math.min(
          100,
          ((storage.total_bytes - storage.free_bytes) / storage.total_bytes) * 100
        )
      : 0;

  return (
    <div className="flex flex-col h-screen bg-surface text-on-surface">
      {/* ─── Header ───────────────────────────────────────────────────────── */}
      {/* Windows başlık çubuğu yok: pencere bu çubuktan sürüklenir (boş alanlar ve logo). */}
      <header
        data-tauri-drag-region
        className="relative z-40 flex-shrink-0 h-16 flex items-center justify-between pl-5 pr-3 bg-surface-container-lowest/90 backdrop-blur-xl shadow-[0_1px_8px_rgba(0,0,0,0.25)] select-none"
      >
        <div data-tauri-drag-region className="flex items-center gap-3">
          <Logo />
          <span data-tauri-drag-region className="type-headline-md tracking-tight">
            playish.co
          </span>
        </div>

        <div data-tauri-drag-region className="flex-1 max-w-md mx-8">
          <div className="relative flex items-center">
            <Search
              size={16}
              className="absolute left-3 text-on-surface-variant pointer-events-none"
            />
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => {
                setSearchQuery(e.target.value);
                if (currentView !== "library" && currentView !== "clips") {
                  setCurrentView("library");
                }
              }}
              placeholder="Maç veya şampiyon ara..."
              className="w-full bg-surface-container-low pl-10 pr-4 py-1.5 rounded-lg type-body-sm text-on-surface placeholder:text-on-surface-variant focus:outline-none focus:ring-1 focus:ring-primary"
            />
          </div>
        </div>

        <div data-tauri-drag-region className="flex items-center gap-5">
          <StatusPill state={watcherState} onToggle={toggleRecording} />
          {googleConfigured ? (
            <GoogleAccount />
          ) : (
            <Avatar name={watcherState?.activePlayer?.summonerName} />
          )}
          <WindowControls />
        </div>
      </header>

      <FfmpegSetup />

      <div className="flex flex-1 min-h-0">
        {/* ─── Sidebar ────────────────────────────────────────────────────── */}
        <aside
          className={`flex-shrink-0 flex flex-col justify-between p-3 bg-surface-container-lowest transition-[width] duration-200 ${
            collapsed ? "w-16" : "w-60"
          }`}
        >
          <nav className="flex flex-col gap-1">
            <div
              className={`flex items-center pb-1 mb-1 ${
                collapsed ? "justify-center" : "justify-between px-2"
              }`}
            >
              {!collapsed && (
                <span className="type-code-stats uppercase tracking-wider text-on-surface-variant">
                  Menü
                </span>
              )}
              <button
                onClick={() => setCollapsed((c) => !c)}
                className="p-1.5 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors flex items-center justify-center cursor-pointer"
                title="Kenar Çubuğunu Daralt/Genişlet"
                aria-label="Kenar çubuğunu daralt veya genişlet"
              >
                {collapsed ? <PanelLeftOpen size={18} /> : <PanelLeftClose size={18} />}
              </button>
            </div>

            {NAV_ITEMS.map(({ view, label, icon: Icon }) => {
              const active = activeNav === view;
              return (
                <button
                  key={view}
                  onClick={() => setCurrentView(view)}
                  title={collapsed ? label : undefined}
                  aria-current={active ? "page" : undefined}
                  className={`flex items-center gap-3 py-2.5 rounded-lg transition-all cursor-pointer ${
                    collapsed ? "justify-center px-0" : "px-3"
                  } ${
                    active
                      ? "bg-primary-container text-on-primary-container"
                      : "text-on-surface-variant hover:bg-surface-container-high hover:text-on-surface"
                  }`}
                >
                  <Icon size={20} strokeWidth={1.75} />
                  {!collapsed && <span className="type-title-sm">{label}</span>}
                </button>
              );
            })}
          </nav>

          {!collapsed && storage && (
            <div className="bg-surface-container-low p-3 rounded-lg flex flex-col gap-1">
              <div
                className="flex items-center justify-between text-on-surface-variant type-code-stats"
                title={`Kayıtlar ${formatBytes(storage.used_bytes)} yer kaplıyor`}
              >
                <span>DEPOLAMA</span>
                <span>
                  {formatBytes(storage.total_bytes - storage.free_bytes)} /{" "}
                  {formatBytes(storage.total_bytes)}
                </span>
              </div>
              <div className="w-full h-1.5 bg-surface-container rounded-full overflow-hidden">
                <div
                  className="bg-primary-container h-full"
                  style={{ width: `${usedPercent}%` }}
                />
              </div>
              <span className="type-code-stats text-outline">
                Kayıtlar: {formatBytes(storage.used_bytes)}
              </span>
            </div>
          )}
        </aside>

        {/* ─── Main Content ───────────────────────────────────────────────── */}
        <main className="flex-1 min-w-0 overflow-hidden bg-surface">
          {currentView === "library" && <MatchLibrary />}
          {currentView === "clips" && <ClipsPage />}
          {currentView === "drive" && <DrivePage />}
          {currentView === "feed" && <FeedPage />}
          {currentView === "settings" && <SettingsPage />}
          {currentView === "studio" && <TimelineStudio />}
        </main>
      </div>

      <RecordingAlert />
      <UpdateDialog />
    </div>
  );
}

// ─── Header Parçaları ───────────────────────────────────────────────────────

function Logo() {
  return (
    <img
      src={logoUrl}
      alt=""
      draggable={false}
      className="h-10 w-10 object-contain"
    />
  );
}

function StatusPill({
  state,
  onToggle,
}: {
  state: WatcherState | null;
  onToggle: () => void;
}) {
  const status = state?.status;
  let dot = "bg-tertiary animate-pulse";
  let label = "Hazır";
  let hint = "F8 Kayıt";

  if (status === "Recording") {
    dot = "bg-critical animate-pulse";
    label = `Kayıt ${formatClock(state?.gameTime ?? 0)}`;
    hint = "F8 Durdur";
  } else if (status === "Finalizing") {
    dot = "bg-amber animate-pulse";
    label = "Kayıt bitti · dosya hazırlanıyor";
    hint = "";
  } else if (typeof status === "object" && status && "Error" in status) {
    dot = "bg-critical";
    label = "Hata";
  }

  return (
    <button
      onClick={onToggle}
      disabled={status === "Finalizing"}
      title={
        status === "Recording"
          ? "Kaydı durdur (F8)"
          : "Manuel kayıt başlat (F8). Maçlar otomatik kaydedilir."
      }
      className="flex items-center gap-2 bg-surface-container-low hover:bg-surface-container px-3 py-1 rounded-full transition-colors cursor-pointer disabled:cursor-default"
    >
      <span className={`w-2 h-2 rounded-full ${dot}`} />
      <span className="type-code-stats text-on-surface-variant">{label}</span>
      {hint && (
        <span className="type-code-stats text-secondary bg-surface-container px-1.5 py-0.5 rounded">
          ({hint})
        </span>
      )}
    </button>
  );
}

function Avatar({ name }: { name?: string }) {
  const initial = name?.trim().charAt(0).toUpperCase() || "R";
  return (
    <div
      className="w-8 h-8 rounded-full ring-1 ring-surface-variant bg-surface-container-high flex items-center justify-center type-title-sm text-primary"
      title={name || "playish.co"}
    >
      {initial}
    </div>
  );
}

export default App;
