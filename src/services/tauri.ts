import type { MatchRecord, WatcherState } from "../types";

export interface SystemInfo {
  ffmpeg_available: boolean;
  ffmpeg_path: string | null;
  hardware_encoder: string;
  encoder_description: string;
}

/**
 * Uygulamanın Tauri masaüstü runtime'ı içinde çalışıp çalışmadığını belirler.
 */
export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * Silme gibi geri alınamaz işlemlerden önce sorar. Tauri'de `window.confirm`
 * diyalog eklentisince asenkron hâle getirilir (her zaman bir Promise döner,
 * yani `!confirm(...)` hiç durdurmaz) ve çağırdığı komut eklentide yok; bu
 * yüzden onay eklentinin `confirm` işleviyle alınır.
 */
export async function askConfirm(message: string, okLabel = "Sil"): Promise<boolean> {
  if (!isTauri()) return window.confirm(message);
  const { confirm } = await import("@tauri-apps/plugin-dialog");
  return confirm(message, {
    title: "playish.co",
    kind: "warning",
    okLabel,
    cancelLabel: "Vazgeç",
  });
}

/**
 * Sistemdeki FFmpeg ve GPU donanım hızlandırma bilgisini sorgular.
 */
export async function getSystemInfo(): Promise<SystemInfo | null> {
  if (!isTauri()) {
    return {
      ffmpeg_available: true,
      ffmpeg_path: "Demo Browser Mode",
      hardware_encoder: "h264_nvenc",
      encoder_description: "NVIDIA NVENC (Donanım Hızlandırmalı - Simülasyon)",
    };
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<SystemInfo>("get_system_info");
  } catch (err) {
    console.warn("get_system_info çağrısı başarısız:", err);
    return null;
  }
}

/**
 * Kayıt dizinindeki tüm maçları çeker.
 */
export async function getRecordedMatches(): Promise<MatchRecord[]> {
  if (!isTauri()) {
    return [];
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const dir = await invoke<string>("get_recordings_dir");
    return await invoke<MatchRecord[]>("get_recorded_matches", {
      recordingsDir: dir,
    });
  } catch (err) {
    console.warn("get_recorded_matches çağrısı başarısız:", err);
    return [];
  }
}

/**
 * Belirtilen zaman aralığını kayıpsız (stream-copy) dışa aktarır.
 */
export async function trimVideoRange(
  sourcePath: string,
  startTime: number,
  endTime: number
): Promise<string | null> {
  if (!isTauri()) {
    // Tarayıcı simülasyonu
    await new Promise((r) => setTimeout(r, 600));
    return `clip_${Date.now()}.mp4`;
  }

  try {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const { invoke } = await import("@tauri-apps/api/core");

    const defaultFilename = `riftpulse_clip_${Math.floor(startTime)}s_${Math.floor(endTime)}s.mp4`;

    const outputPath = await save({
      title: "Kırpılan Klibi Kaydet",
      defaultPath: defaultFilename,
      filters: [{ name: "MP4 Video", extensions: ["mp4"] }],
    });

    if (!outputPath) {
      return null; // Kullanıcı iptal etti
    }

    await invoke<string>("trim_video_range", {
      sourcePath,
      startTime,
      endTime,
      outputPath,
    });

    return outputPath;
  } catch (err) {
    console.error("trim_video_range hatası:", err);
    throw err;
  }
}

/**
 * Watcher durumunu sorgular.
 */
export async function getWatcherStatus(): Promise<WatcherState | null> {
  if (!isTauri()) {
    return null;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<WatcherState>("get_watcher_status");
  } catch (err) {
    console.warn("get_watcher_status çağrısı başarısız:", err);
    return null;
  }
}

/**
 * Dosyayı veya klasörü Windows Dosya Gezgini'nde açar.
 */
export async function openInExplorer(path: string): Promise<void> {
  if (!isTauri()) {
    console.log("Explorer simülasyonu:", path);
    return;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("open_in_explorer", { path });
  } catch (err) {
    console.error("open_in_explorer hatası:", err);
  }
}

/**
 * Maç kaydını diskten siler.
 */
export async function deleteMatch(matchId: string): Promise<boolean> {
  if (!isTauri()) {
    return true;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("delete_match", { matchId });
    return true;
  } catch (err) {
    console.error("delete_match hatası:", err);
    return false;
  }
}

/**
 * Sistemdeki ses aygıtlarını listeler (varsayılan kulaklık ve mikrofonlar).
 */
export async function getAudioDevices(): Promise<import("../types").AudioDevicesInfo> {
  if (!isTauri()) {
    return {
      default_output: "Kulaklık (Realtek(R) Audio)",
      output_devices: ["Kulaklık (Realtek(R) Audio)", "Hoparlör (NVIDIA High Definition Audio)"],
      input_devices: [
        "Mikrofon (Realtek(R) Audio)",
        "Microphone (NVIDIA Broadcast)",
        "Microphone (DroidCam Audio)",
      ],
    };
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").AudioDevicesInfo>("get_audio_devices");
  } catch (err) {
    console.error("get_audio_devices hatası:", err);
    return {
      default_output: "Varsayılan Kulaklık",
      output_devices: [],
      input_devices: [],
    };
  }
}

/**
 * Ses kayıt ayarlarını çeker.
 */
export async function getAudioSettings(): Promise<import("../types").AudioSettings> {
  if (!isTauri()) {
    return {
      record_desktop: true,
      record_microphone: true,
      selected_microphone: null,
      selected_output: null,
      desktop_volume: 1.0,
      mic_volume: 1.0,
      noise_suppression: "RnnoiseNatural",
      separate_tracks: true,
    };
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").AudioSettings>("get_audio_settings");
  } catch (err) {
    console.error("get_audio_settings hatası:", err);
    return {
      record_desktop: true,
      record_microphone: true,
      selected_microphone: null,
      selected_output: null,
      desktop_volume: 1.0,
      mic_volume: 1.0,
      noise_suppression: "RnnoiseNatural",
      separate_tracks: true,
    };
  }
}

/**
 * Ses kayıt ayarlarını günceller.
 */
export async function setAudioSettings(
  settings: import("../types").AudioSettings
): Promise<void> {
  if (!isTauri()) {
    console.log("Ses ayarları güncellendi (simülasyon):", settings);
    return;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("set_audio_settings", { settings });
  } catch (err) {
    console.error("set_audio_settings hatası:", err);
  }
}

/**
 * Mevcut kayıt modunu sorgular.
 */
export async function getRecordingMode(): Promise<import("../types").RecordingMode> {
  if (!isTauri()) {
    return "FullGameAndHighlights";
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").RecordingMode>("get_recording_mode");
  } catch (err) {
    console.error("get_recording_mode hatası:", err);
    return "FullGameAndHighlights";
  }
}

/**
 * Kayıt modunu ayarlar.
 */
export async function setRecordingMode(
  mode: import("../types").RecordingMode
): Promise<void> {
  if (!isTauri()) {
    console.log("Kayıt modu ayarlandı (simülasyon):", mode);
    return;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("set_recording_mode", { mode });
  } catch (err) {
    console.error("set_recording_mode hatası:", err);
  }
}

/**
 * Desteklenen tüm donanım kodlayıcılarını sorgular.
 */
export async function getAvailableEncoders(): Promise<import("../types").EncoderInfo[]> {
  if (!isTauri()) {
    return [
      {
        encoder_type: "Nvenc",
        codec_name: "h264_nvenc",
        vendor_name: "NVIDIA",
        description: "NVIDIA NVENC Hardware Acceleration",
        is_hardware: true,
      },
    ];
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").EncoderInfo[]>("get_available_encoders");
  } catch (err) {
    console.error("get_available_encoders hatası:", err);
    return [];
  }
}

/**
 * Belirli bir maç için highlight kliplerini oluşturur.
 */
export async function generateMatchHighlights(
  matchId: string
): Promise<import("../types").HighlightClip[]> {
  if (!isTauri()) {
    return [];
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").HighlightClip[]>("generate_match_highlights", {
      matchId,
    });
  } catch (err) {
    console.error("generate_match_highlights hatası:", err);
    return [];
  }
}

/**
 * Test amaçlı manuel kayıt başlatır.
 */
export async function startRecording(): Promise<void> {
  if (!isTauri()) {
    console.log("startRecording simülasyonu çağrıldı");
    return;
  }
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("start_recording");
}

/**
 * Devam eden kaydı hemen durdurur ve temizce MP4'ü kapatır.
 */
export async function stopRecording(): Promise<void> {
  if (!isTauri()) {
    console.log("stopRecording simülasyonu çağrıldı");
    return;
  }
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("stop_recording");
}

/**
 * Video kayıt kalitesi ayarlarını çeker.
 */
export async function getVideoSettings(): Promise<import("../types").VideoSettings> {
  const { DEFAULT_VIDEO_SETTINGS } = await import("../types");
  if (!isTauri()) {
    return { ...DEFAULT_VIDEO_SETTINGS };
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").VideoSettings>("get_video_settings");
  } catch (err) {
    console.error("get_video_settings hatası:", err);
    return { ...DEFAULT_VIDEO_SETTINGS };
  }
}

/**
 * Video kayıt kalitesi ayarlarını günceller; bir sonraki kayıtta geçerli olur.
 */
export async function setVideoSettings(
  settings: import("../types").VideoSettings
): Promise<void> {
  if (!isTauri()) {
    return;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("set_video_settings", { settings });
  } catch (err) {
    console.error("set_video_settings hatası:", err);
  }
}

/**
 * Kayıtların saklandığı klasörün yolunu döndürür.
 */
export async function getRecordingsDir(): Promise<string | null> {
  if (!isTauri()) {
    return null;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<string>("get_recordings_dir");
  } catch (err) {
    console.error("get_recordings_dir hatası:", err);
    return null;
  }
}

/**
 * Kayıtların kapladığı alanı ve disk kapasitesini sorgular.
 */
export async function getStorageInfo(): Promise<import("../types").StorageInfo | null> {
  if (!isTauri()) {
    return null;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").StorageInfo>("get_storage_info");
  } catch (err) {
    console.error("get_storage_info hatası:", err);
    return null;
  }
}

/**
 * Yerel bir dosya yolunu WebView'in yükleyebileceği asset URL'ine çevirir.
 * WebView dosya yollarını doğrudan açamaz.
 */
export async function toAssetUrl(path: string): Promise<string | null> {
  // Drive videoları uygulamanın yerel aktarıcısından gelir (zaten bir URL).
  if (/^https?:\/\//.test(path)) return path;
  if (!isTauri() || !path) {
    return null;
  }

  const { convertFileSrc } = await import("@tauri-apps/api/core");
  return convertFileSrc(path.replace(/\//g, "\\"));
}

/**
 * Videodan küçük resim üretir ve gösterilebilir URL'ini döndürür.
 */
export async function getVideoThumbnail(
  videoPath: string,
  seekSeconds: number
): Promise<string | null> {
  if (!isTauri() || !videoPath) {
    return null;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const path = await invoke<string>("get_video_thumbnail", {
      videoPath,
      seekSeconds,
    });
    return await toAssetUrl(path);
  } catch {
    return null;
  }
}

// ─── Klipler ────────────────────────────────────────────────────────────────

/**
 * Bir videodan seçilen aralığı keserek bağımsız bir klip dosyası üretir.
 * Kaynak video değiştirilmez. Hata durumunda mesajla birlikte reddeder.
 */
export async function createClip(
  sourcePath: string,
  sourceName: string,
  startTime: number,
  endTime: number,
  name: string | null,
  onProgress?: (progress: number) => void,
  /** Klibe girecek ses izleri ve seviyeleri; null = kayıttaki karışım olduğu gibi */
  audioTracks: { index: number; volume: number }[] | null = null
): Promise<import("../types").Clip> {
  if (!isTauri()) {
    throw new Error("Klip oluşturma yalnızca masaüstü uygulamasında çalışır.");
  }

  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<{ progress: number }>("clip-progress", (e) =>
    onProgress?.(e.payload.progress)
  );

  try {
    return await invoke<import("../types").Clip>("create_clip", {
      sourcePath,
      sourceName,
      startTime,
      endTime,
      name,
      audioTracks,
    });
  } finally {
    unlisten();
  }
}

/**
 * Kullanıcının oluşturduğu klipleri listeler.
 */
export async function getClips(): Promise<import("../types").Clip[]> {
  if (!isTauri()) {
    return [];
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<import("../types").Clip[]>("get_clips");
  } catch (err) {
    console.error("get_clips hatası:", err);
    return [];
  }
}

export async function renameClip(clipId: string, name: string): Promise<boolean> {
  if (!isTauri()) {
    return true;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("rename_clip", { clipId, name });
    return true;
  } catch (err) {
    console.error("rename_clip hatası:", err);
    return false;
  }
}

/**
 * Klip dosyasını siler. Kaynak kayda dokunmaz.
 */
export async function deleteClip(clipId: string): Promise<boolean> {
  if (!isTauri()) {
    return true;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("delete_clip", { clipId });
    return true;
  } catch (err) {
    console.error("delete_clip hatası:", err);
    return false;
  }
}

/**
 * Kurulu uygulamanın sürüm numarası.
 */
export async function getAppVersion(): Promise<string | null> {
  if (!isTauri()) {
    return null;
  }

  try {
    const { getVersion } = await import("@tauri-apps/api/app");
    return await getVersion();
  } catch {
    return null;
  }
}

/**
 * Güncelleme akışının bir adımını updater.log dosyasına yazar.
 */
export async function logUpdateEvent(message: string): Promise<void> {
  if (!isTauri()) {
    return;
  }

  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("log_update_event", { message });
  } catch {
    // Günlük yazılamaması güncellemeyi engellememeli.
  }
}

// ─── Mikrofon Testi ─────────────────────────────────────────────────────────

/**
 * Mikrofondan birkaç saniye kaydeder; kayıt sırasında `onLevel` (0–1) ile
 * seviyeyi bildirir. Filtresiz ve filtreli kaydın oynatılabilir adreslerini döndürür.
 */
export async function testMicrophone(
  device: string | null,
  volume: number,
  noiseSuppression: import("../types").NoiseSuppression,
  seconds: number,
  onLevel?: (level: number) => void
): Promise<{ rawUrl: string; filteredUrl: string }> {
  if (!isTauri()) {
    throw new Error("Mikrofon testi yalnızca masaüstü uygulamasında çalışır.");
  }

  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<{ level: number }>("mic-level", (e) =>
    onLevel?.(e.payload.level)
  );

  try {
    const result = await invoke<import("../types").MicTestResult>("test_microphone", {
      device,
      volume,
      noiseSuppression,
      seconds,
    });
    const [rawUrl, filteredUrl] = await Promise.all([
      toAssetUrl(result.raw_path),
      toAssetUrl(result.filtered_path),
    ]);
    if (!rawUrl || !filteredUrl) throw new Error("Test kaydı açılamadı.");
    return { rawUrl, filteredUrl };
  } finally {
    unlisten();
  }
}

// ─── Ayrı Ses İzleri ────────────────────────────────────────────────────────

/**
 * Kaydın ayrı ses izlerini (oyun / Discord / mikrofon) listeler. `extract`
 * ise oynatıcının çalabileceği ayrı dosyalara da çıkarır (büyük kayıtlarda
 * birkaç saniye sürebilir). Eski kayıtlarda liste boştur.
 */
export async function prepareAudioStems(
  videoPath: string,
  extract: boolean
): Promise<import("../types").AudioStems> {
  if (!isTauri()) {
    return { stems: [], gain: 1 };
  }
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").AudioStems>("prepare_audio_stems", {
    videoPath,
    extract,
  });
}

// ─── FFmpeg ─────────────────────────────────────────────────────────────────

export async function ffmpegStatus(): Promise<import("../types").FfmpegStatus> {
  if (!isTauri()) return { state: "ready" };
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").FfmpegStatus>("ffmpeg_status");
}

/** İndirme başarısız olduysa yeniden dener (sonuç "ffmpeg-status" olayıyla gelir). */
export async function ffmpegRetry(): Promise<void> {
  if (!isTauri()) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("ffmpeg_retry");
}

// ─── Google Hesabı ve Drive ─────────────────────────────────────────────────

/** Arka uçtaki `google::NO_DRIVE` ile aynı: girişte Drive kutusu işaretlenmemiş. */
export const NO_DRIVE_MESSAGE =
  'Drive izni verilmedi. Google\'ın izin sayfasında "Google Drive" kutusunu işaretleyip tekrar deneyin.';

export function isNoDrive(error: unknown): boolean {
  return String(error).startsWith("Drive izni verilmedi");
}

export async function googleStatus(): Promise<import("../types").GoogleStatus> {
  if (!isTauri()) return { configured: false, profile: null };
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").GoogleStatus>("google_status");
}

/** Tarayıcıda Google girişini açar; kullanıcı bitirince profili döndürür. */
export async function googleLogin(): Promise<import("../types").GoogleProfile> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").GoogleProfile>("google_login");
}

/** Tarayıcıda bekleyen Google girişini iptal eder. */
export async function googleCancelLogin(): Promise<void> {
  if (!isTauri()) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("google_cancel_login");
}

export async function googleLogout(): Promise<void> {
  if (!isTauri()) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("google_logout");
}

/** Videoyu Drive'a yükler (yalnızca kullanıcı "Paylaş"a bastığında çağrılır). */
export async function driveUpload(
  path: string,
  onProgress?: (progress: number) => void
): Promise<import("../types").DriveFile> {
  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<{ path: string; progress: number }>(
    "drive-upload-progress",
    (e) => e.payload.path === path && onProgress?.(e.payload.progress)
  );
  try {
    return await invoke<import("../types").DriveFile>("drive_upload", { path });
  } finally {
    unlisten();
  }
}

/** Daha önce Drive'a yüklenmiş yerel videolar: yerel yol → Drive dosyası. */
export async function driveUploads(): Promise<Record<string, import("../types").DriveFile>> {
  if (!isTauri()) return {};
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<Record<string, import("../types").DriveFile>>("drive_uploads");
}

export async function driveList(): Promise<import("../types").DriveFile[]> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").DriveFile[]>("drive_list");
}

export async function driveStreamUrl(fileId: string): Promise<string> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<string>("drive_stream_url", { fileId });
}

/** Videoyu Drive'dan kalıcı olarak siler; Akış'tan da düşer. */
export async function driveDelete(fileId: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("drive_delete", { fileId });
}

/** Drive'daki videonun adını değiştirir; güncel dosyayı döndürür. */
export async function driveRename(
  fileId: string,
  name: string
): Promise<import("../types").DriveFile> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<import("../types").DriveFile>("drive_rename", { fileId, name });
}

/** Drive'daki videonun küçük resmi (FFmpeg ile Drive'dan alınan bir kare). */
export async function getDriveThumbnail(
  fileId: string,
  seekSeconds: number,
  isPublic = false
): Promise<string | null> {
  if (!isTauri()) return null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const path = await invoke<string>("get_drive_thumbnail", {
      fileId,
      seekSeconds,
      public: isPublic,
    });
    return await toAssetUrl(path);
  } catch {
    return null;
  }
}

/** Daha önce Drive'a yüklenmiş bir videoyu Akış'a ekler. */
export async function feedPublish(file: import("../types").DriveFile): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("feed_publish", { file });
  removedFromFeed.delete(file.id);
}

// Yayınlanan tablo birkaç dakika gecikmeli güncellenir; bu oturumda Akış'tan
// kaldırılanlar o arada listeye geri dönmesin.
const removedFromFeed = new Set<string>();

/** Kendi videosunu Akış'tan kaldırır; video Drive'da kalır. */
export async function feedRemove(fileId: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("feed_remove", { fileId });
  removedFromFeed.add(fileId);
}

/** Herkesin paylaştığı videolar (en yeni önce). */
export async function feedList(): Promise<import("../types").FeedItem[]> {
  if (!isTauri()) return [];
  const { invoke } = await import("@tauri-apps/api/core");
  const items = await invoke<import("../types").FeedItem[]>("feed_list");
  return items.filter((item) => !removedFromFeed.has(item.id));
}

/** Başkasının paylaştığı videonun oynatıcıda açılabilecek yerel adresi. */
export async function feedStreamUrl(fileId: string): Promise<string> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<string>("feed_stream_url", { fileId });
}
