import { useEffect, useState } from "react";
import { getDriveThumbnail, getVideoThumbnail } from "../services/tauri";

// Küçük resimler FFmpeg ile üretilir; aynı anda tek bir üretim çalışsın diye
// istekler sıraya alınır ve sonuçlar oturum boyunca önbellekte tutulur.
const cache = new Map<string, string | null>();
let queue: Promise<unknown> = Promise.resolve();

function loadThumbnail(
  key: string,
  seekSeconds: number,
  driveFileId?: string,
  publicDrive = false
): Promise<string | null> {
  if (cache.has(key)) {
    return Promise.resolve(cache.get(key) ?? null);
  }
  const task = queue.then(async () => {
    if (cache.has(key)) return cache.get(key) ?? null;
    const url = driveFileId
      ? await getDriveThumbnail(driveFileId, seekSeconds, publicDrive)
      : await getVideoThumbnail(key, seekSeconds);
    cache.set(key, url);
    return url;
  });
  queue = task.catch(() => null);
  return task;
}

interface ThumbnailProps {
  /** Yerel video (Drive videosu için boş bırakılır) */
  videoPath?: string;
  /** Drive'daki video: kare Drive'dan alınır */
  driveFileId?: string;
  /** Drive videosu başkasınınsa (Akış): kare herkese açık adresten alınır */
  publicDrive?: boolean;
  /** Karenin alınacağı an (saniye) */
  seekSeconds: number;
  /** Küçük resim yokken gösterilecek harf */
  fallbackLabel: string;
  alt: string;
  /** Küçük kutularda (maç şeridi) daha küçük yedek harf */
  small?: boolean;
}

export default function Thumbnail({
  videoPath,
  driveFileId,
  publicDrive,
  seekSeconds,
  fallbackLabel,
  alt,
  small,
}: ThumbnailProps) {
  const key = driveFileId ? `drive:${driveFileId}` : videoPath ?? "";
  const [url, setUrl] = useState<string | null>(cache.get(key) ?? null);

  useEffect(() => {
    let cancelled = false;
    setUrl(cache.get(key) ?? null);
    if (key) {
      loadThumbnail(key, seekSeconds, driveFileId, publicDrive).then((u) => {
        if (!cancelled) setUrl(u);
      });
    }
    return () => {
      cancelled = true;
    };
  }, [key, seekSeconds, driveFileId, publicDrive]);

  if (url) {
    return (
      <img
        src={url}
        alt={alt}
        draggable={false}
        className="w-full h-full object-cover group-hover:scale-105 transition-transform duration-300"
      />
    );
  }

  return (
    <div
      className="w-full h-full flex items-center justify-center bg-[radial-gradient(120%_120%_at_30%_20%,#262a34_0%,#0a0e17_70%)]"
      aria-label={alt}
    >
      <span
        className={`font-headline font-bold text-primary-container/50 ${small ? "text-xl" : "text-5xl"}`}
      >
        {fallbackLabel.charAt(0).toUpperCase()}
      </span>
    </div>
  );
}
