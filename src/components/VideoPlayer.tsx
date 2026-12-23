import { RefObject, useCallback, useEffect, useState } from "react";
import { AlertTriangle, Maximize, Pause, Play } from "lucide-react";
import { useTrimmerStore } from "../store";
import { isTauri, toAssetUrl } from "../services/tauri";

// ─── Video Player Component ──────────────────────────────────────────────────

interface VideoPlayerProps {
  videoRef: RefObject<HTMLVideoElement | null>;
  videoPath: string;
  onTimeUpdate: () => void;
  onLoadedMetadata: () => void;
  onPlay: () => void;
  onPause: () => void;
  isPlaying: boolean;
  togglePlayPause: () => void;
  /** Ayrı ses izleri ayrıca çalınırken videonun kendi sesi kapatılır. */
  forceMuted?: boolean;
}

export default function VideoPlayer({
  videoRef,
  videoPath,
  onTimeUpdate,
  onLoadedMetadata,
  onPlay,
  onPause,
  isPlaying,
  togglePlayPause,
  forceMuted = false,
}: VideoPlayerProps) {
  const volume = useTrimmerStore((s) => s.volume);
  const muted = useTrimmerStore((s) => s.muted);
  const [src, setSrc] = useState<string | null>(null);
  const [isReady, setIsReady] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // WebView yerel dosya yolunu doğrudan açamaz; asset URL'ine çevrilir.
  useEffect(() => {
    let cancelled = false;
    setSrc(null);
    setIsReady(false);
    setError(null);

    if (!isTauri()) {
      setError("Video önizlemesi yalnızca masaüstü uygulamasında çalışır.");
      return;
    }
    if (!videoPath) {
      setError("Bu kaydın video dosyası yok.");
      return;
    }

    toAssetUrl(videoPath).then((url) => {
      if (!cancelled) setSrc(url);
    });
    return () => {
      cancelled = true;
    };
  }, [videoPath]);

  // Ses ayarı (araç çubuğundaki kontrol) videoya uygulanır; yeni video
  // açıldığında da aynı seviyede başlar.
  useEffect(() => {
    const video = videoRef.current;
    if (video) {
      video.volume = volume;
      video.muted = muted || forceMuted;
    }
  }, [videoRef, volume, muted, forceMuted, src]);

  const handleFullscreen = useCallback(() => {
    const video = videoRef.current;
    if (video) {
      if (document.fullscreenElement) {
        document.exitFullscreen();
      } else {
        video.requestFullscreen();
      }
    }
  }, [videoRef]);

  return (
    <div className="relative w-full h-full rounded-xl overflow-hidden bg-black ring-1 ring-surface-variant/40 group">
      {src && (
        <video
          ref={videoRef}
          src={src}
          onTimeUpdate={onTimeUpdate}
          onLoadedMetadata={(e) => {
            e.currentTarget.volume = volume;
            e.currentTarget.muted = muted || forceMuted;
            setIsReady(true);
            onLoadedMetadata();
          }}
          onError={() =>
            setError("Video açılamadı. Dosya taşınmış, silinmiş veya kayıt yarım kalmış olabilir.")
          }
          onPlay={onPlay}
          onPause={onPause}
          onClick={togglePlayPause}
          className="w-full h-full object-contain cursor-pointer"
          preload="metadata"
        />
      )}

      {error ? (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center">
          <AlertTriangle size={36} className="text-amber" />
          <p className="type-body-md text-on-surface-variant max-w-md">{error}</p>
          {videoPath && (
            <code className="type-code-stats text-outline max-w-full truncate select-text">
              {videoPath}
            </code>
          )}
        </div>
      ) : (
        !isReady && (
          <div className="absolute inset-0 flex items-center justify-center pointer-events-none">
            <p className="type-body-md text-on-surface-variant">Video yükleniyor...</p>
          </div>
        )
      )}

      {isReady && !error && (
        <>
          {/* Overlay Controls */}
          <div className="absolute bottom-0 left-0 right-0 p-3 bg-gradient-to-t from-black/80 to-transparent opacity-0 group-hover:opacity-100 focus-within:opacity-100 transition-opacity duration-200">
            <div className="flex items-center justify-between">
              <button
                onClick={togglePlayPause}
                aria-label={isPlaying ? "Duraklat" : "Oynat"}
                className="btn btn-ghost btn-icon text-white hover:bg-white/20"
              >
                {isPlaying ? <Pause size={16} /> : <Play size={16} className="ml-0.5" />}
              </button>
              <button
                onClick={handleFullscreen}
                aria-label="Tam ekran"
                className="btn btn-ghost btn-icon text-white hover:bg-white/20"
              >
                <Maximize size={16} />
              </button>
            </div>
          </div>

        </>
      )}
    </div>
  );
}
