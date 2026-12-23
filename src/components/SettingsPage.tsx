import { useEffect, useState, type ReactNode } from "react";
import {
  getAudioDevices,
  getAudioSettings,
  getAvailableEncoders,
  getRecordingMode,
  getRecordingsDir,
  getVideoSettings,
  openInExplorer,
  setAudioSettings,
  setRecordingMode,
  setVideoSettings,
} from "../services/tauri";
import {
  DEFAULT_VIDEO_SETTINGS,
  type AudioDevicesInfo,
  type AudioSettings,
  type EncoderInfo,
  type NoiseSuppression,
  type RecordingMode,
  type VideoSettings,
} from "../types";
import { FolderOpen, Headphones, Mic, MonitorPlay, RefreshCw, Video } from "lucide-react";
import { useTrimmerStore } from "../store";
import MicTest from "./MicTest";
import { NOISE_OPTIONS } from "../noise";
import { getAppVersion } from "../services/tauri";

// ─── Kalite Ön Ayarları ─────────────────────────────────────────────────────

type QualityPreset = Pick<
  VideoSettings,
  "fps" | "quality" | "max_bitrate_mbps" | "encoder_preset"
>;

const QUALITY_PRESETS: { label: string; hint: string; values: QualityPreset }[] = [
  {
    label: "Düşük",
    hint: "Küçük dosya",
    values: { fps: 30, quality: 27, max_bitrate_mbps: 8, encoder_preset: "speed" },
  },
  {
    label: "Orta",
    hint: "Dengeli",
    values: { fps: 60, quality: 23, max_bitrate_mbps: 16, encoder_preset: "balanced" },
  },
  {
    label: "Yüksek",
    hint: "Önerilen",
    // Kalite 16'ya göre yarı boyut; görüntü farkı ölçülemeyecek kadar küçük (VMAF 98,0 → 97,5).
    values: { fps: 60, quality: 21, max_bitrate_mbps: 30, encoder_preset: "balanced" },
  },
  {
    label: "Çok Yüksek",
    hint: "En net görüntü",
    // Kalite 16, 19'a göre ~%55 daha büyük dosya üretip görüntüyü fark edilir ölçüde iyileştirmiyordu.
    values: { fps: 60, quality: 19, max_bitrate_mbps: 40, encoder_preset: "quality" },
  },
];

const ENCODER_KEYS: Record<string, VideoSettings["encoder"]> = {
  Nvenc: "nvenc",
  Amf: "amf",
  Qsv: "qsv",
  Software: "software",
};

const ENCODER_LABELS: Record<VideoSettings["encoder"], string> = {
  auto: "Otomatik (önerilen)",
  nvenc: "NVIDIA NVENC",
  amf: "AMD AMF",
  qsv: "Intel Quick Sync",
  software: "İşlemci (x264)",
};

function matchesPreset(video: VideoSettings, preset: QualityPreset): boolean {
  return (Object.keys(preset) as (keyof QualityPreset)[]).every((k) => video[k] === preset[k]);
}

// ─── Settings Page ───────────────────────────────────────────────────────────

export default function SettingsPage() {
  const [devices, setDevices] = useState<AudioDevicesInfo | null>(null);
  const [audio, setAudio] = useState<AudioSettings | null>(null);
  const [video, setVideo] = useState<VideoSettings>(DEFAULT_VIDEO_SETTINGS);
  const [encoders, setEncoders] = useState<EncoderInfo[]>([]);
  const [recordingsDir, setRecordingsDir] = useState<string | null>(null);
  const [recordingMode, setRecordingModeState] = useState<RecordingMode | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const requestUpdateCheck = useTrimmerStore((s) => s.requestUpdateCheck);

  useEffect(() => {
    getAudioDevices().then(setDevices);
    getAudioSettings().then(setAudio);
    getVideoSettings().then(setVideo);
    getAvailableEncoders().then(setEncoders);
    getRecordingsDir().then(setRecordingsDir);
    getRecordingMode().then(setRecordingModeState);
    getAppVersion().then(setAppVersion);
  }, []);

  // Her değişiklik anında kaydedilir; bir sonraki kayıtta geçerli olur.
  const updateAudio = (patch: Partial<AudioSettings>) => {
    if (!audio) return;
    const next = { ...audio, ...patch };
    setAudio(next);
    setAudioSettings(next);
  };

  const updateVideo = (patch: Partial<VideoSettings>) => {
    const next = { ...video, ...patch };
    setVideo(next);
    setVideoSettings(next);
  };

  const cpuPath = video.resolution !== "native" || video.encoder === "software";
  // Bit hızı tavanına göre üst sınır (video + ses).
  const maxGbPerHalfHour =
    ((video.max_bitrate_mbps * 1000 + video.audio_bitrate_kbps) * 1800) / 8 / 1e6;

  return (
    <div className="h-full overflow-y-auto p-5">
      <div className="flex flex-col w-full max-w-4xl gap-5">
        <div className="flex items-baseline gap-2 bg-surface-container-low px-5 py-3 rounded-xl">
          <h1 className="type-headline-lg tracking-tight">Ayarlar</h1>
          <span className="type-body-sm text-on-surface-variant">
            Değişiklikler otomatik kaydedilir ve bir sonraki kayıtta geçerli olur.
          </span>
        </div>

        {/* ─── Ses ────────────────────────────────────────────────────────── */}
        <Section icon={<Headphones size={18} />} title="Ses">
          {audio && devices ? (
            <>
              <Row
                label="Oyun sesini kaydet"
                hint="Seçili kulaklık/hoparlörden çıkan tüm sesler kayda eklenir."
              >
                <Switch
                  checked={audio.record_desktop}
                  onChange={(v) => updateAudio({ record_desktop: v })}
                  label="Oyun sesini kaydet"
                />
              </Row>
              <Row label="Kulaklık / hoparlör" hint="Sesi kaydedilecek çıkış aygıtı.">
                <select
                  className="field-select"
                  disabled={!audio.record_desktop}
                  value={audio.selected_output ?? ""}
                  onChange={(e) => updateAudio({ selected_output: e.target.value || null })}
                >
                  <option value="">Windows varsayılanı ({devices.default_output})</option>
                  {withSelected(devices.output_devices, audio.selected_output).map((name) => (
                    <option key={name} value={name}>
                      {name}
                    </option>
                  ))}
                </select>
              </Row>
              <Row label="Oyun sesi seviyesi">
                <Slider
                  value={Math.round(audio.desktop_volume * 100)}
                  min={0}
                  max={200}
                  step={5}
                  unit="%"
                  disabled={!audio.record_desktop}
                  onChange={(v) => updateAudio({ desktop_volume: v / 100 })}
                />
              </Row>

              <Row
                label="Sesleri ayrı kaydet"
                hint="Mikrofonu ve kayıt sırasında ses çalan her uygulamayı (oyun, Discord, Spotify, tarayıcı...) ayrı izlere de yazar; izlerken ve klip keserken istediğinizi kapatabilirsiniz."
              >
                <Switch
                  checked={audio.separate_tracks}
                  onChange={(v) => updateAudio({ separate_tracks: v })}
                  label="Sesleri ayrı kaydet"
                />
              </Row>

              <Divider />

              <Row label="Mikrofonu kaydet" hint="Sesiniz oyun sesiyle birlikte kayda karıştırılır.">
                <Switch
                  checked={audio.record_microphone}
                  onChange={(v) => updateAudio({ record_microphone: v })}
                  label="Mikrofonu kaydet"
                />
              </Row>
              <Row label="Mikrofon" hint="Kullanılacak giriş aygıtı.">
                <div className="flex items-center gap-2">
                  <Mic size={16} className="text-on-surface-variant flex-shrink-0" />
                  <select
                    className="field-select"
                    disabled={!audio.record_microphone}
                    value={audio.selected_microphone ?? ""}
                    onChange={(e) => updateAudio({ selected_microphone: e.target.value || null })}
                  >
                    <option value="">Windows varsayılanı</option>
                    {withSelected(devices.input_devices, audio.selected_microphone).map((name) => (
                      <option key={name} value={name}>
                        {name}
                      </option>
                    ))}
                  </select>
                </div>
              </Row>
              <Row label="Mikrofon seviyesi">
                <Slider
                  value={Math.round(audio.mic_volume * 100)}
                  min={0}
                  max={200}
                  step={5}
                  unit="%"
                  disabled={!audio.record_microphone}
                  onChange={(v) => updateAudio({ mic_volume: v / 100 })}
                />
              </Row>
              <Row
                label="Gürültü bastırma"
                hint="Mikrofondaki arka plan seslerini siler; oyun sesine dokunmaz. Seçenekler hafiften güçlüye sıralı."
              >
                <select
                  className="field-select"
                  disabled={!audio.record_microphone}
                  value={audio.noise_suppression}
                  onChange={(e) =>
                    updateAudio({ noise_suppression: e.target.value as NoiseSuppression })
                  }
                >
                  {NOISE_OPTIONS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
                <p className="type-body-sm text-on-surface-variant mt-1.5">
                  {NOISE_OPTIONS.find((o) => o.value === audio.noise_suppression)?.description}
                </p>
              </Row>
              <Row
                label="Mikrofon testi"
                hint="5 saniye konuşun, sonra seçili gürültü bastırma ayarıyla nasıl duyulduğunuzu dinleyin."
                stacked
              >
                <MicTest
                  device={audio.selected_microphone}
                  volume={audio.mic_volume}
                  noiseSuppression={audio.noise_suppression}
                  disabled={!audio.record_microphone}
                />
              </Row>

              <Divider />

              <Row label="Ses bit hızı">
                <select
                  className="field-select"
                  value={video.audio_bitrate_kbps}
                  onChange={(e) => updateVideo({ audio_bitrate_kbps: Number(e.target.value) })}
                >
                  {[128, 192, 256, 320].map((kbps) => (
                    <option key={kbps} value={kbps}>
                      {kbps} kbps
                    </option>
                  ))}
                </select>
              </Row>
            </>
          ) : (
            <p className="type-body-md text-on-surface-variant">Ses aygıtları yükleniyor...</p>
          )}
        </Section>

        {/* ─── Video Kalitesi ─────────────────────────────────────────────── */}
        <Section icon={<Video size={18} />} title="Video Kalitesi">
          <Row label="Kalite ön ayarı" hint="Aşağıdaki ayarları tek tıkla doldurur." stacked>
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
              {QUALITY_PRESETS.map((preset) => {
                const active = matchesPreset(video, preset.values);
                return (
                  <button
                    key={preset.label}
                    onClick={() => updateVideo(preset.values)}
                    aria-pressed={active}
                    className={`flex flex-col items-start px-3 py-2 rounded-lg ring-1 transition-colors cursor-pointer ${
                      active
                        ? "bg-primary-container/20 ring-primary-container text-on-surface"
                        : "bg-surface-container-lowest ring-surface-variant/40 text-on-surface-variant hover:text-on-surface hover:ring-surface-variant"
                    }`}
                  >
                    <span className="type-title-sm">{preset.label}</span>
                    <span className="type-body-sm text-on-surface-variant">{preset.hint}</span>
                  </button>
                );
              })}
            </div>
          </Row>

          <Divider />

          <Row
            label="Çözünürlük"
            hint="Ekran çözünürlüğü dışındaki seçenekler görüntüyü işlemcide ölçekler."
          >
            <select
              className="field-select"
              value={video.resolution}
              onChange={(e) =>
                updateVideo({ resolution: e.target.value as VideoSettings["resolution"] })
              }
            >
              <option value="native">Ekran çözünürlüğü (önerilen)</option>
              <option value="1440p">1440p</option>
              <option value="1080p">1080p</option>
              <option value="720p">720p</option>
            </select>
          </Row>

          <Row label="Kare hızı">
            <Segmented
              value={video.fps}
              options={[
                [30, "30 FPS"],
                [60, "60 FPS"],
              ]}
              onChange={(fps) => updateVideo({ fps })}
            />
          </Row>

          <Row label="Kodlayıcı" hint="Otomatik: ekran kartı kodlayıcısı varsa onu kullanır.">
            <select
              className="field-select"
              value={video.encoder}
              onChange={(e) => updateVideo({ encoder: e.target.value as VideoSettings["encoder"] })}
            >
              <option value="auto">{ENCODER_LABELS.auto}</option>
              {encoders.map((enc) => {
                const key = ENCODER_KEYS[enc.encoder_type];
                return key ? (
                  <option key={key} value={key}>
                    {ENCODER_LABELS[key]}
                  </option>
                ) : null;
              })}
            </select>
          </Row>

          <Row
            label="Kodlama önceliği"
            hint="Kalite: aynı dosya boyutunda daha net görüntü, daha fazla ekran kartı yükü."
          >
            <Segmented
              value={video.encoder_preset}
              options={[
                ["speed", "Hız"],
                ["balanced", "Denge"],
                ["quality", "Kalite"],
              ]}
              onChange={(encoder_preset) => updateVideo({ encoder_preset })}
            />
          </Row>

          <Row
            label="Görüntü kalitesi"
            hint="Sabit kalite seviyesi (CQ). Düşük değer daha net görüntü ve daha büyük dosya demektir."
          >
            <Slider
              value={video.quality}
              min={14}
              max={32}
              step={1}
              unit=""
              prefix="CQ "
              onChange={(quality) => updateVideo({ quality })}
            />
          </Row>

          <Row label="En yüksek bit hızı" hint="Hareketli sahnelerde dosya boyutunu sınırlar.">
            <Slider
              value={video.max_bitrate_mbps}
              min={4}
              max={80}
              step={2}
              unit=" Mbps"
              onChange={(max_bitrate_mbps) => updateVideo({ max_bitrate_mbps })}
            />
          </Row>

          <Row label="Fare imlecini kaydet">
            <Switch
              checked={video.capture_cursor}
              onChange={(capture_cursor) => updateVideo({ capture_cursor })}
              label="Fare imlecini kaydet"
            />
          </Row>

          <div className="flex flex-col gap-1 bg-surface-container-lowest rounded-lg px-3 py-2 type-body-sm text-on-surface-variant">
            <span>
              30 dakikalık bir maç en fazla{" "}
              <span className="type-code-timecode text-on-surface">
                ≈ {maxGbPerHalfHour.toFixed(1)} GB
              </span>{" "}
              yer kaplar; çoğu maç bunun altında kalır.
            </span>
            {cpuPath && (
              <span className="text-amber">
                Bu seçimle kareler işlemciye indirilir; oyun içi FPS üzerindeki etkisi daha
                yüksektir.
              </span>
            )}
          </div>
        </Section>

        {/* ─── Kayıt ──────────────────────────────────────────────────────── */}
        <Section icon={<MonitorPlay size={18} />} title="Kayıt">
          {recordingsDir && (
            <Row label="Kayıt klasörü" stacked>
              <div className="flex items-center gap-2">
                <code className="flex-1 min-w-0 truncate type-code-stats text-on-surface-variant bg-surface-container-lowest px-3 py-2 rounded-lg select-text">
                  {recordingsDir}
                </code>
                <button
                  onClick={() => openInExplorer(recordingsDir)}
                  className="flex items-center gap-1.5 bg-surface-container-high hover:bg-surface-container-highest text-on-surface px-3 py-2 rounded-lg type-body-sm font-medium transition-colors cursor-pointer"
                >
                  <FolderOpen size={14} />
                  Klasörü Aç
                </button>
              </div>
            </Row>
          )}
          {recordingMode && (
            <Row
              label="Yalnızca kill anlarını sakla"
              hint="Maç yine baştan sona kaydedilir; bitince yalnızca kill'lerinin ~10 sn öncesi ile ~5 sn sonrası tutulur, gerisi silinir. Kill olmayan maçta video saklanmaz."
            >
              <Switch
                checked={recordingMode === "KillsOnly"}
                onChange={(on) => {
                  const mode: RecordingMode = on ? "KillsOnly" : "FullGameAndHighlights";
                  setRecordingModeState(mode);
                  setRecordingMode(mode);
                }}
                label="Yalnızca kill anlarını sakla"
              />
            </Row>
          )}
        </Section>

        {/* ─── Uygulama ───────────────────────────────────────────────────── */}
        <Section icon={<RefreshCw size={18} />} title="Uygulama">
          <Row
            label="Sürüm"
            hint="Yeni sürümler uygulama açılışında otomatik denetlenir."
          >
            <div className="flex items-center justify-end gap-3">
              <span className="type-code-timecode text-on-surface">
                {appVersion ? `v${appVersion}` : "—"}
              </span>
              <button
                onClick={requestUpdateCheck}
                className="flex items-center gap-1.5 bg-surface-container-high hover:bg-surface-container-highest text-on-surface px-3 py-2 rounded-lg type-body-sm font-medium transition-colors cursor-pointer"
              >
                <RefreshCw size={14} />
                Güncellemeleri Denetle
              </button>
            </div>
          </Row>
        </Section>
      </div>
    </div>
  );
}

/** Kayıtlı aygıt artık takılı değilse de listede görünsün. */
function withSelected(list: string[], selected: string | null): string[] {
  return selected && !list.includes(selected) ? [selected, ...list] : list;
}

// ─── Form Parçaları ─────────────────────────────────────────────────────────

function Section({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-4 bg-surface-container-low rounded-xl p-5">
      <div className="flex items-center gap-2 text-primary">
        {icon}
        <h2 className="type-headline-md text-on-surface">{title}</h2>
      </div>
      {children}
    </section>
  );
}

function Row({
  label,
  hint,
  stacked,
  children,
}: {
  label: string;
  hint?: string;
  stacked?: boolean;
  children: ReactNode;
}) {
  return (
    <div
      className={
        stacked ? "flex flex-col gap-2" : "grid grid-cols-1 sm:grid-cols-[minmax(0,1fr)_minmax(0,320px)] items-center gap-x-6 gap-y-2"
      }
    >
      <div className="min-w-0">
        <div className="type-title-sm">{label}</div>
        {hint && <p className="type-body-sm text-on-surface-variant mt-0.5">{hint}</p>}
      </div>
      <div className={stacked ? "" : "sm:justify-self-end w-full flex justify-end"}>
        <div className="w-full">{children}</div>
      </div>
    </div>
  );
}

function Divider() {
  return <div className="h-px bg-surface-variant/40" />;
}

function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
}) {
  return (
    <div className="flex justify-end">
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={() => onChange(!checked)}
        className="switch"
      />
    </div>
  );
}

function Slider({
  value,
  min,
  max,
  step,
  unit,
  prefix = "",
  disabled,
  onChange,
}: {
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  prefix?: string;
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  return (
    <div className={`flex items-center gap-3 ${disabled ? "opacity-50" : ""}`}>
      <input
        type="range"
        className="field-range"
        min={min}
        max={max}
        step={step}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(Number(e.target.value))}
      />
      <span className="type-code-timecode text-on-surface w-20 text-right whitespace-nowrap">
        {prefix}
        {value}
        {unit}
      </span>
    </div>
  );
}

function Segmented<T extends string | number>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: readonly (readonly [T, string])[];
  onChange: (value: T) => void;
}) {
  return (
    <div className="flex items-center bg-surface-container-lowest p-1 rounded-lg gap-0.5 ring-1 ring-surface-variant/40">
      {options.map(([optionValue, label]) => (
        <button
          key={String(optionValue)}
          onClick={() => onChange(optionValue)}
          aria-pressed={value === optionValue}
          className={`flex-1 px-3 py-1.5 rounded type-body-sm font-medium transition-colors cursor-pointer ${
            value === optionValue
              ? "bg-surface-container-high text-on-surface"
              : "text-on-surface-variant hover:text-on-surface"
          }`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}
