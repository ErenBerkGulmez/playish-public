import { RefObject, useEffect, useRef } from "react";
import { stemLevel, stemsAdjusted, useTrimmerStore } from "../store";
import { prepareAudioStems, toAssetUrl } from "../services/tauri";

// ─── Ayrı Ses İzlerini Oynatma ───────────────────────────────────────────────
// Tarayıcı videosu yalnızca ilk ses izini (karışım) çalar. Bir ses (ör. Discord)
// kapatılınca ya da kısılınca video susturulur ve izler ayrı ses dosyalarından,
// kendi seviyeleriyle videoyla eş zamanlı çalınır. Hiçbir şeye dokunulmamışsa
// video kendi karışımını çalar.

/** Bu kadar kayma atlanarak düzeltilir (saniye); daha azı hız ayarıyla kapatılır. */
const SEEK_DRIFT = 0.25;
/** Bunun altındaki kayma duyulmaz, dokunulmaz. */
const OK_DRIFT = 0.015;

/** Açık kaydın ayrı ses izlerini yükler ve kapatılan varsa senkron oynatır. */
export function useStemPlayback(videoRef: RefObject<HTMLVideoElement | null>) {
  const currentMatch = useTrimmerStore((s) => s.currentMatch);
  const currentClip = useTrimmerStore((s) => s.currentClip);
  const currentDrive = useTrimmerStore((s) => s.currentDrive);
  const stems = useTrimmerStore((s) => s.stems);
  const stemsOff = useTrimmerStore((s) => s.stemsOff);
  const stemVolumes = useTrimmerStore((s) => s.stemVolumes);
  const stemsState = useTrimmerStore((s) => s.stemsState);
  const volume = useTrimmerStore((s) => s.volume);
  const muted = useTrimmerStore((s) => s.muted);
  const audiosRef = useRef<{ kind: string; el: HTMLAudioElement }[]>([]);

  const videoPath = currentClip || currentDrive ? null : currentMatch?.videoPath ?? null;
  const anyOff = stemsAdjusted({ stems, stemsOff, stemVolumes });

  // Kayıt açılınca hangi ayrı izleri olduğu okunur (çıkarmadan).
  useEffect(() => {
    const { setStems } = useTrimmerStore.getState();
    setStems({ stems: [], gain: 1 });
    if (!videoPath) return;
    let cancelled = false;
    prepareAudioStems(videoPath, false)
      .then((s) => !cancelled && setStems(s))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [videoPath]);

  // Bir ses kapatılınca izler ilk kez ayrı dosyalara çıkarılır.
  useEffect(() => {
    if (!videoPath || !anyOff || stemsState !== "idle") return;
    const { setStems, setStemsState } = useTrimmerStore.getState();
    setStemsState("loading");
    prepareAudioStems(videoPath, true)
      .then((s) => {
        setStems(s);
        setStemsState("ready");
      })
      .catch((e) => {
        console.error("Ses izleri hazırlanamadı:", e);
        setStemsState("error");
      });
  }, [videoPath, anyOff, stemsState]);

  const active = stemsState === "ready" && anyOff;
  const enabledKey = stems.stems
    .filter((s) => !stemsOff.includes(s.kind))
    .map((s) => s.path)
    .join("|");

  useEffect(() => {
    const video = videoRef.current;
    if (!active || !video) return;
    let cancelled = false;
    const audios: HTMLAudioElement[] = [];
    const tracked: { kind: string; el: HTMLAudioElement }[] = [];

    // Küçük kaymalar sesi hafifçe hızlandırıp yavaşlatarak kapatılır (atlamak
    // tıkırtı yapar); büyükleri doğrudan videonun konumuna atlanır.
    const sync = (force: boolean) => {
      for (const a of audios) {
        const drift = a.currentTime - video.currentTime;
        if (force || Math.abs(drift) > SEEK_DRIFT) {
          a.currentTime = video.currentTime;
          a.playbackRate = video.playbackRate;
        } else if (Math.abs(drift) > OK_DRIFT) {
          // Tarayıcı hız değişiminde perdeyi korur; ses incelmez/kalınlaşmaz.
          const correction = Math.max(-0.08, Math.min(0.08, drift));
          a.playbackRate = video.playbackRate * (1 - correction);
        } else {
          a.playbackRate = video.playbackRate;
        }
      }
    };
    const onPlay = () => {
      sync(true);
      audios.forEach((a) => a.play().catch(() => {}));
    };
    const onPause = () => audios.forEach((a) => a.pause());
    const onSeeked = () => sync(true);
    const onRate = () => audios.forEach((a) => (a.playbackRate = video.playbackRate));
    // Video takılırsa (yükleniyor) sesler de bekler.
    const onWaiting = () => audios.forEach((a) => a.pause());
    const onPlaying = () => onPlay();

    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("seeked", onSeeked);
    video.addEventListener("ratechange", onRate);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("playing", onPlaying);
    const timer = window.setInterval(() => {
      if (!video.paused) sync(false);
    }, 200);

    (async () => {
      for (const s of stems.stems.filter((s) => !stemsOff.includes(s.kind))) {
        const url = await toAssetUrl(s.path);
        if (cancelled) return;
        if (!url) continue;
        const a = new Audio(url);
        a.preload = "auto";
        audios.push(a);
        tracked.push({ kind: s.kind, el: a });
      }
      audiosRef.current = tracked;
      const state = useTrimmerStore.getState();
      tracked.forEach(({ kind, el }) => {
        el.volume = Math.min(1, state.volume * stems.gain * stemLevel(state, kind));
        el.muted = state.muted;
        el.playbackRate = video.playbackRate;
      });
      sync(true);
      if (!video.paused) audios.forEach((a) => a.play().catch(() => {}));
    })();

    return () => {
      cancelled = true;
      window.clearInterval(timer);
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("seeked", onSeeked);
      video.removeEventListener("ratechange", onRate);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("playing", onPlaying);
      audios.forEach((a) => {
        a.pause();
        a.removeAttribute("src");
        a.load();
      });
      audiosRef.current = [];
    };
    // enabledKey: açık izler değişince yeniden kurulur.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, enabledKey, stems.gain, videoRef]);

  useEffect(() => {
    for (const { kind, el } of audiosRef.current) {
      el.volume = Math.min(1, volume * stems.gain * stemLevel({ stemsOff, stemVolumes }, kind));
      el.muted = muted;
    }
  }, [volume, muted, stems.gain, stemsOff, stemVolumes]);

  return { active };
}
