import type { NoiseSuppression } from "./types";

/** Mikrofon gürültü bastırma seçenekleri, hafiften güçlüye. */
export const NOISE_OPTIONS: { value: NoiseSuppression; label: string; description: string }[] = [
  {
    value: "Off",
    label: "Kapalı",
    description: "Filtre yok; mikrofon olduğu gibi kaydedilir.",
  },
  {
    value: "Light",
    label: "Hafif",
    description: "Fan ve uğultu gibi sabit sesleri hafifçe azaltır. Sesi en az değiştirir.",
  },
  {
    value: "ClassicStrong",
    label: "Klasik güçlü",
    description:
      "Sabit gürültüyü sert biçimde siler, susunca sesi kapatır. Klavyede metalik kalıntı bırakabilir.",
  },
  {
    value: "RnnoiseNatural",
    label: "RNNoise doğal (önerilen)",
    description:
      "Yapay zekâ gürültü silme; orijinal sesin bir kısmını korur, böylece ses doğal kalır.",
  },
  {
    value: "Rnnoise",
    label: "RNNoise",
    description: "Yapay zekâ gürültü silme tam güçte; klavye ve arkadan konuşmayı da temizler.",
  },
  {
    value: "RnnoiseGate",
    label: "RNNoise + yumuşak kapı",
    description: "RNNoise'a ek olarak konuşmadığınız anlarda kalan kırıntıları yavaşça kısar.",
  },
  {
    value: "Maximum",
    label: "Maksimum",
    description:
      "RNNoise iki kez uygulanır ve susunca ses kısılır. En temiz arka plan, ama ses biraz daha işlenmiş duyulabilir.",
  },
];

export function noiseLabel(value: NoiseSuppression): string {
  return NOISE_OPTIONS.find((o) => o.value === value)?.label ?? value;
}
