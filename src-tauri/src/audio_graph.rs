//! Kayıttaki ses izleri: FFmpeg filtre grafiği, izlerin MP4'teki adları ve
//! klip için hangi izin kullanılacağı.
//!
//! İz 1 her zaman karışımdır (masaüstü sesi + mikrofon): başka oynatıcılar ve
//! paylaşılan videolar yalnızca ilk sesi çalar. Ardından mikrofon ve ses çalan
//! her uygulama (oyun, Discord, Spotify...) tek başına gelir; oynatıcıda ve
//! klipte bunlar ayrı ayrı açılıp kapatılır. Uygulama izleri kayıt sırasında
//! ayrı dosyalara yazılır ve remux'ta eklenir (bkz. `app_tracks`).

/// Ana kayıttaki ses girişinin rolü.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Tüm masaüstü sesi (çıkış aygıtının loopback'i)
    Desktop,
    Mic,
}

pub const MIX: &str = "mix";
pub const MIC: &str = "mic";

/// MP4'teki bir ses izi. `key`: "mix", "mic", "game", "discord", "app:<exe>".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub key: String,
    pub title: String,
}

/// İz MP4'te `handler_name=playish:<key>|<görünen ad>` olarak saklanır (MP4
/// ses izlerinde ayrı bir "title" alanı tutmaz).
pub fn handler_for(key: &str, title: &str) -> String {
    format!("playish:{}|{}", key, title)
}

pub fn title_for(key: &str) -> &'static str {
    match key {
        MIX => "Karışık",
        MIC => "Mikrofon",
        _ => "",
    }
}

pub struct AudioGraph {
    /// `-filter_complex` değeri
    pub filter: String,
    /// Çıkış etiketleri ve iz anahtarları, MP4'teki ses izi sırasıyla.
    pub outputs: Vec<(String, &'static str)>,
}

/// Ham PCM girişinin başına eklenen zaman damgası/örnekleme zinciri.
///
/// Ham PCM'in kendi zaman damgası yoktur; `n`. örnek `ts_ref + n/sr` olarak
/// damgalanır (FFmpeg -itsoffset'i ham PCM'e uygulamaz). Damgalar duvar saati
/// (epoch) olduğundan çok büyüktür: `aresample` async modunda damgayı giriş ve
/// çıkış hızlarının çarpımıyla ölçekler ve 48 kHz'in üstündeki girişte (ör. 192
/// kHz mikrofon) bu 64 bit'e sığmayıp taşar; ses ilerlemez, FFmpeg de videoyu
/// sesi bekletmek için durdurur ve kayıt ilk karede donar. Bu yüzden 48 kHz
/// olmayan giriş damgalanmadan önce 48 kHz'e çevrilir.
pub fn input_chain(sample_rate: u32, ts_ref: f64) -> String {
    let chain = format!("asetpts=(N/SR+{:.6})/TB,aresample=48000:async=1", ts_ref);
    if sample_rate == 48_000 {
        chain
    } else {
        format!("aresample=48000,{}", chain)
    }
}

/// `inputs[i]`, FFmpeg'in `i`. girişidir: rolü, başına eklenen zaman
/// damgası/örnekleme zinciri (bkz. `input_chain`) ve girişe özel filtre
/// (mikrofonun gürültü bastırması gibi). `separate`: mikrofon da ayrı ize yazılsın.
pub fn build(inputs: &[(Role, &str, Option<&str>)], separate: bool) -> Option<AudioGraph> {
    let has = |r: Role| inputs.iter().any(|(role, _, _)| *role == r);
    // Mikrofonun ayrı izi yalnızca karışımda başka bir ses de varsa anlamlıdır.
    let mic_stem = separate && has(Role::Mic) && has(Role::Desktop);

    let mut parts = Vec::new();
    let mut mix_inputs = Vec::new();
    for (idx, (role, resample, extra)) in inputs.iter().enumerate() {
        let chain = match extra {
            Some(f) => format!("{},{}", resample, f),
            None => resample.to_string(),
        };
        match role {
            Role::Desktop => {
                parts.push(format!("[{}:a]{}[desk]", idx, chain));
                mix_inputs.push("[desk]");
            }
            Role::Mic if mic_stem => {
                parts.push(format!("[{}:a]{},asplit=2[micmix][mic]", idx, chain));
                mix_inputs.push("[micmix]");
            }
            Role::Mic => {
                parts.push(format!("[{}:a]{}[micmix]", idx, chain));
                mix_inputs.push("[micmix]");
            }
        }
    }

    match mix_inputs.len() {
        0 => return None,
        1 => parts.push(format!("{}anull[aout]", mix_inputs[0])),
        n => parts.push(format!(
            "{}amix=inputs={}:duration=first:dropout_transition=0[aout]",
            mix_inputs.join(""),
            n
        )),
    }
    let mut outputs = vec![("[aout]".to_string(), MIX)];
    if mic_stem {
        outputs.push(("[mic]".to_string(), MIC));
    }

    Some(AudioGraph {
        filter: parts.join(";"),
        outputs,
    })
}

/// Karışımda her ses 1/N ile ölçeklenir (FFmpeg amix varsayılanı); ayrı
/// izlerden yapılan karışım da aynı seviyede duyulsun diye aynı katsayı
/// uygulanır. Mikrofon izi varsa karışımda masaüstü + mikrofon (N=2) vardır.
pub fn stem_gain(tracks: &[Option<Track>]) -> f64 {
    if tracks.iter().flatten().any(|t| t.key == MIC) {
        0.5
    } else {
        1.0
    }
}

/// Karışım dışındaki izlerin sıra numaraları (0:a:N).
pub fn stem_indices(tracks: &[Option<Track>]) -> Vec<u32> {
    tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.as_ref().map(|t| t.key != MIX).unwrap_or(false))
        .map(|(i, _)| i as u32)
        .collect()
}

/// Klibe girecek bir ses izi ve seviyesi (1.0 = kayıttaki gibi).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub struct ClipTrack {
    /// Videodaki ses izi sırası (0:a:N)
    pub index: u32,
    pub volume: f64,
}

/// Klibin ses argümanları. `selected`: klibe girecek ses izleri ve seviyeleri.
/// `None` ya da tüm ayrı izler kayıttaki seviyesinde seçiliyse karışım olduğu
/// gibi kullanılır; sessize alınmış (0) izler klibe girmez.
pub fn clip_audio_args(tracks: &[Option<Track>], selected: Option<&[ClipTrack]>) -> Vec<String> {
    let stems = stem_indices(tracks);
    let mix = || vec!["-map".to_string(), "0:a:0?".to_string()];

    let Some(selected) = selected else {
        return mix();
    };
    let mut chosen: Vec<ClipTrack> = Vec::new();
    for t in selected {
        if stems.contains(&t.index)
            && t.volume > 0.001
            && !chosen.iter().any(|c| c.index == t.index)
        {
            chosen.push(ClipTrack {
                index: t.index,
                volume: t.volume.min(4.0),
            });
        }
    }
    chosen.sort_by_key(|t| t.index);
    let unchanged =
        chosen.len() == stems.len() && chosen.iter().all(|t| (t.volume - 1.0).abs() < 0.001);
    if stems.is_empty() || unchanged {
        return mix();
    }
    if chosen.is_empty() {
        return vec!["-an".to_string()];
    }

    let gain = stem_gain(tracks);
    let filter = if let [only] = chosen.as_slice() {
        format!(
            "[0:a:{}]volume={}[ca]",
            only.index,
            round(gain * only.volume)
        )
    } else {
        let mut parts: Vec<String> = chosen
            .iter()
            .enumerate()
            .map(|(n, t)| format!("[0:a:{}]volume={}[s{}]", t.index, round(t.volume), n))
            .collect();
        let inputs: String = (0..chosen.len()).map(|n| format!("[s{}]", n)).collect();
        parts.push(format!(
            "{}amix=inputs={}:normalize=0:dropout_transition=0,volume={}[ca]",
            inputs,
            chosen.len(),
            gain
        ));
        parts.join(";")
    };
    vec![
        "-filter_complex".to_string(),
        filter,
        "-map".to_string(),
        "[ca]".to_string(),
    ]
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `ffmpeg -i` çıktısından ses izlerini sırayla okur. Bizim yazmadığımız
/// (eski kayıtlar, klipler) izler `None` döner.
pub fn parse_tracks(ffmpeg_stderr: &str) -> Vec<Option<Track>> {
    let mut tracks: Vec<Option<Track>> = Vec::new();
    let mut titles: Vec<Option<String>> = Vec::new();
    let mut in_audio = false;
    for line in ffmpeg_stderr.lines() {
        let line = line.trim();
        if line.starts_with("Stream #") {
            in_audio = line.contains(": Audio:");
            if in_audio {
                tracks.push(None);
                titles.push(None);
            }
            continue;
        }
        if !in_audio {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim() {
            "handler_name" => {
                if let (Some(last), Some(rest)) =
                    (tracks.last_mut(), value.strip_prefix("playish:"))
                {
                    let (key, title) = rest.split_once('|').unwrap_or((rest, ""));
                    *last = Some(Track {
                        key: key.to_string(),
                        title: title.to_string(),
                    });
                    if let Some(t) = titles.last_mut() {
                        if !title.is_empty() {
                            *t = Some(title.to_string());
                        }
                    }
                }
            }
            "title" => {
                if let Some(last) = titles.last_mut() {
                    *last = Some(value.to_string());
                }
            }
            _ => {}
        }
    }
    tracks
        .into_iter()
        .zip(titles)
        .map(|(track, title)| {
            track.map(|mut t| {
                t.title = title
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| title_for(&t.key).to_string());
                t
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &str = "aresample=48000";

    fn t(key: &str, title: &str) -> Option<Track> {
        Some(Track {
            key: key.into(),
            title: title.into(),
        })
    }

    #[test]
    fn single_input_is_just_the_mix() {
        let g = build(&[(Role::Desktop, R, None)], true).unwrap();
        assert_eq!(g.outputs.len(), 1);
        assert_eq!(g.filter, "[0:a]aresample=48000[desk];[desk]anull[aout]");
    }

    #[test]
    fn desktop_and_mic_get_mix_plus_mic_track() {
        let g = build(
            &[(Role::Desktop, R, None), (Role::Mic, R, Some("afftdn"))],
            true,
        )
        .unwrap();
        let keys: Vec<_> = g.outputs.iter().map(|o| o.1).collect();
        assert_eq!(keys, vec![MIX, MIC]);
        assert!(g
            .filter
            .contains("[1:a]aresample=48000,afftdn,asplit=2[micmix][mic]"));
        assert!(g.filter.contains("[desk][micmix]amix=inputs=2"));
    }

    #[test]
    fn non_48k_input_is_resampled_before_timestamping() {
        assert_eq!(
            input_chain(48_000, 1.5),
            "asetpts=(N/SR+1.500000)/TB,aresample=48000:async=1"
        );
        assert_eq!(
            input_chain(192_000, 1.5),
            "aresample=48000,asetpts=(N/SR+1.500000)/TB,aresample=48000:async=1"
        );
    }

    #[test]
    fn separate_off_gives_only_the_mix() {
        let g = build(&[(Role::Desktop, R, None), (Role::Mic, R, None)], false).unwrap();
        assert_eq!(g.outputs.len(), 1);
    }

    #[test]
    fn clip_audio_selection() {
        let all = vec![
            t(MIX, "Karışık"),
            t(MIC, "Mikrofon"),
            t("game", "Oyun"),
            t("discord", "Discord"),
        ];
        let ct = |index: u32, volume: f64| ClipTrack { index, volume };
        // Hiçbir şey değişmedi: kayıttaki karışım aynen
        assert_eq!(clip_audio_args(&all, None), vec!["-map", "0:a:0?"]);
        assert_eq!(
            clip_audio_args(&all, Some(&[ct(3, 1.0), ct(1, 1.0), ct(2, 1.0)])),
            vec!["-map", "0:a:0?"]
        );
        // Hepsi kapalı / sıfır: sessiz
        assert_eq!(clip_audio_args(&all, Some(&[])), vec!["-an"]);
        assert_eq!(clip_audio_args(&all, Some(&[ct(1, 0.0)])), vec!["-an"]);
        // Discord kapalı: oyun + mikrofon, karışımdakiyle aynı seviyede
        assert_eq!(
            clip_audio_args(&all, Some(&[ct(1, 1.0), ct(2, 1.0)])),
            vec![
                "-filter_complex",
                "[0:a:1]volume=1[s0];[0:a:2]volume=1[s1];[s0][s1]amix=inputs=2:normalize=0:dropout_transition=0,volume=0.5[ca]",
                "-map",
                "[ca]"
            ]
        );
        // Discord %30: hepsi var ama Discord kısık
        assert!(
            clip_audio_args(&all, Some(&[ct(1, 1.0), ct(2, 1.0), ct(3, 0.3)]))[1]
                .contains("[0:a:3]volume=0.3[s2]")
        );
        // Tek iz: seviye ve katsayı birlikte
        assert_eq!(
            clip_audio_args(&all, Some(&[ct(2, 0.5)]))[1],
            "[0:a:2]volume=0.25[ca]".to_string()
        );
        // Mikrofon yoksa karışım yalnızca masaüstü sesidir: katsayı 1
        let no_mic = vec![
            t(MIX, "Karışık"),
            t("game", "Oyun"),
            t("app:spotify", "Spotify"),
        ];
        assert_eq!(
            clip_audio_args(&no_mic, Some(&[ct(1, 1.0)]))[1],
            "[0:a:1]volume=1[ca]".to_string()
        );
        // Eski kayıt (tek iz, ad yok)
        assert_eq!(clip_audio_args(&[None], Some(&[])), vec!["-map", "0:a:0?"]);
    }

    #[test]
    fn parses_tracks_from_ffmpeg_output() {
        let out = "Input #0, mov,mp4, from 'x.mp4':
  Stream #0:0[0x1](und): Video: h264 (High), yuv420p, 1920x1080
      Metadata:
        handler_name    : VideoHandler
  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz, stereo, fltp (default)
      Metadata:
        handler_name    : playish:mix|Karışık
  Stream #0:2[0x3](und): Audio: aac (LC), 48000 Hz, stereo, fltp
      Metadata:
        handler_name    : playish:app:spotify|Spotify
  Stream #0:3[0x4](und): Audio: aac (LC), 48000 Hz, stereo, fltp
      Metadata:
        handler_name    : SoundHandler";
        assert_eq!(
            parse_tracks(out),
            vec![t(MIX, "Karışık"), t("app:spotify", "Spotify"), None]
        );
    }
}
