//! Akış: herkesin Drive'a paylaştığı videolar tek listede.
//!
//! Veritabanı yok. Uygulamalar `drive.file` izniyle birbirlerinin Drive'ını
//! göremez; ama paylaşılan her video zaten "bağlantıya sahip olan herkes
//! görüntüleyebilir". Eksik olan yalnızca ortak bir liste:
//!
//! - **Ekleme:** Yükleme bitince dosya kimliği bir Google Formu'na gönderilir
//!   (`formResponse`, giriş gerekmez).
//! - **Okuma:** Formun yanıt tablosu "Web'de yayınla" ile CSV olarak açılır;
//!   uygulama o CSV'yi okur.
//! - **İzleme:** Başkasının dosyasına kendi jetonumuzla erişemeyiz; video
//!   Drive API'den API anahtarıyla (herkese açık dosya) akıtılır.
//! - **Kaldırma:** Formdan satır silinemez. Sahibi videoyu Akış'tan
//!   kaldırınca aynı dosya için adı [`REMOVED`] olan yeni bir satır gönderilir;
//!   en son satır geçerli olduğundan video Akış'ta görünmez ama Drive'da kalır.
//!   Ayrıca listelerken her dosya Drive'da hâlâ var mı diye API anahtarıyla
//!   bakılır: Drive'dan silinen (ya da çöpe atılan) video da görünmez.
//!
//! Ayarlar `src-tauri/google_oauth.json`'daki `feed` nesnesindedir (git'te
//! değil). Formdaki soruların sırası: dosya kimliği, ad, paylaşan, zaman.

use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Clone, Default)]
pub struct FeedConfig {
    /// https://docs.google.com/forms/d/e/<id>/formResponse
    #[serde(default)]
    pub form_url: String,
    /// Formdaki soruların `entry.<sayı>` adları
    #[serde(default)]
    pub id_entry: String,
    #[serde(default)]
    pub name_entry: String,
    #[serde(default)]
    pub uploader_entry: String,
    #[serde(default)]
    pub time_entry: String,
    /// Yanıt tablosunun CSV olarak yayınlanmış adresi
    #[serde(default)]
    pub csv_url: String,
    /// Herkese açık Drive dosyalarını okumak için API anahtarı
    #[serde(default)]
    pub api_key: String,
}

#[derive(Deserialize, Default)]
struct Root {
    #[serde(default)]
    feed: Option<FeedConfig>,
}

/// Derlemeye gömülü Akış ayarları (bkz. build.rs); eksikse Akış kapalıdır.
pub fn config() -> Option<FeedConfig> {
    serde_json::from_str::<Root>(include_str!(concat!(
        env!("OUT_DIR"),
        "/google_oauth.json"
    )))
    .ok()
    .and_then(|r| r.feed)
    .filter(|c| {
        [&c.form_url, &c.id_entry, &c.csv_url, &c.api_key]
            .iter()
            .all(|v| !v.is_empty())
    })
}

pub fn is_configured() -> bool {
    config().is_some()
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedItem {
    pub id: String,
    pub name: String,
    pub link: String,
    /// Paylaşanın Google adı
    pub uploader: String,
    pub created_time: Option<String>,
    pub size: Option<u64>,
    pub duration_seconds: Option<f64>,
}

/// Kaldırılan videonun satırındaki ad: bu satır en son satırsa video gizlenir.
pub const REMOVED: &str = "__akistan_kaldirildi__";

/// Yüklenen videoyu Akış'a ekler.
pub async fn publish(
    http: &reqwest::Client,
    file: &crate::google::DriveFile,
    uploader: &str,
) -> Result<(), String> {
    let time = file
        .created_time
        .clone()
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    send(http, &file.id, &file.name, uploader, &time).await
}

/// Videoyu Akış'tan kaldırır; Drive'daki dosyaya dokunmaz.
pub async fn unpublish(http: &reqwest::Client, file_id: &str, uploader: &str) -> Result<(), String> {
    if !is_file_id(file_id) {
        return Err("Geçersiz dosya kimliği.".into());
    }
    // Kaldırma satırı adından tanınır; ad sorusu yoksa kaldırılamaz.
    if config().map_or(true, |c| c.name_entry.is_empty()) {
        return Err("Akış'tan kaldırılamadı: formda ad sorusu yok.".into());
    }
    let time = chrono::Utc::now().to_rfc3339();
    send(http, file_id, REMOVED, uploader, &time).await
}

async fn send(
    http: &reqwest::Client,
    id: &str,
    name: &str,
    uploader: &str,
    time: &str,
) -> Result<(), String> {
    let config = config().ok_or("Akış bu sürümde kullanılamıyor.")?;
    let mut fields = vec![(config.id_entry.as_str(), id)];
    for (entry, value) in [
        (&config.name_entry, name),
        (&config.uploader_entry, uploader),
        (&config.time_entry, time),
    ] {
        if !entry.is_empty() {
            fields.push((entry.as_str(), value));
        }
    }
    http.post(&config.form_url)
        .form(&fields)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Akış güncellenemedi: {}", e))?;
    Ok(())
}

/// Akıştaki videolar (en yeni önce).
pub async fn list(http: &reqwest::Client) -> Result<Vec<FeedItem>, String> {
    let config = config().ok_or("Akış bu sürümde kullanılamıyor.")?;
    let csv = http
        .get(&config.csv_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Akış yüklenemedi: {}", e))?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    // Drive'da hâlâ duranlar; aynı istekle boyut ve süre de gelir.
    let limit = Arc::new(tokio::sync::Semaphore::new(16));
    let mut checks = tokio::task::JoinSet::new();
    for (index, item) in parse(&csv).into_iter().enumerate() {
        let http = http.clone();
        let key = config.api_key.clone();
        let limit = Arc::clone(&limit);
        checks.spawn(async move {
            let _permit = limit.acquire().await;
            let state = check(&http, &key, &item.id).await;
            (index, item, state)
        });
    }
    let mut items = Vec::new();
    while let Some(Ok((index, mut item, state))) = checks.join_next().await {
        match state {
            Presence::Gone => continue,
            Presence::Present { size, duration_seconds } => {
                item.size = size;
                item.duration_seconds = duration_seconds;
            }
            Presence::Unknown => {}
        }
        items.push((index, item));
    }
    items.sort_by_key(|(index, _)| *index);
    Ok(items.into_iter().map(|(_, item)| item).collect())
}

enum Presence {
    Present {
        size: Option<u64>,
        duration_seconds: Option<f64>,
    },
    /// Silinmiş, çöpte ya da artık herkese açık değil
    Gone,
    /// Bakılamadı (ağ hatası, kota): gizlemek yerine gösterilir
    Unknown,
}

async fn check(http: &reqwest::Client, key: &str, id: &str) -> Presence {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        #[serde(default)]
        trashed: bool,
        size: Option<String>,
        video_media_metadata: Option<VideoMeta>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct VideoMeta {
        duration_millis: Option<String>,
    }
    let resp = match http
        .get(format!("https://www.googleapis.com/drive/v3/files/{}", id))
        .query(&[
            ("key", key),
            ("fields", "trashed,size,videoMediaMetadata(durationMillis)"),
        ])
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return Presence::Unknown,
    };
    match resp.status().as_u16() {
        200 => match resp.json::<Meta>().await {
            Ok(meta) if meta.trashed => Presence::Gone,
            Ok(meta) => Presence::Present {
                size: meta.size.and_then(|s| s.parse().ok()),
                duration_seconds: meta
                    .video_media_metadata
                    .and_then(|m| m.duration_millis)
                    .and_then(|d| d.parse::<f64>().ok())
                    .map(|ms| ms / 1000.0),
            },
            Err(_) => Presence::Unknown,
        },
        404 => Presence::Gone,
        _ => Presence::Unknown,
    }
}

/// Yanıt tablosu: zaman damgası, dosya kimliği, ad, paylaşan, zaman. Aynı
/// dosya birden çok kez eklendiyse en son satır geçerlidir; o satır bir
/// kaldırma satırıysa video listede yer almaz.
fn parse(csv: &str) -> Vec<FeedItem> {
    let mut seen = HashSet::new();
    let mut items: Vec<FeedItem> = parse_csv(csv)
        .into_iter()
        .skip(1) // başlık satırı
        .rev()
        .filter_map(|row| {
            let cell = |i: usize| row.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
            let id = cell(1);
            if !is_file_id(&id) || !seen.insert(id.clone()) {
                return None;
            }
            let name = cell(2);
            if name == REMOVED {
                return None;
            }
            let time = cell(4);
            Some(FeedItem {
                link: format!("https://drive.google.com/file/d/{}/view", id),
                name: if name.is_empty() { "video.mp4".into() } else { name },
                uploader: cell(3),
                created_time: chrono::DateTime::parse_from_rfc3339(&time)
                    .ok()
                    .map(|_| time),
                size: None,
                duration_seconds: None,
                id,
            })
        })
        .collect();
    // RFC 3339 (UTC) metin olarak sıralanabilir; zamanı olmayanlar sona.
    items.sort_by(|a, b| b.created_time.cmp(&a.created_time));
    items
}

/// Drive dosya kimliği: harf, rakam, `-` ve `_`.
pub fn is_file_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Tırnaklı alanları ve alan içi satır sonlarını destekleyen küçük CSV okuyucu.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_published_responses() {
        let csv = "Zaman damgası,Dosya,Ad,Paylaşan,Zaman\r\n\
            19.10.2026 20:13:29,abc_1,\"Pentakill, Jinx.mp4\",Eren,2026-10-19T20:13:00+00:00\r\n\
            19.10.2026 21:00:00,def-2,clip.mp4,\"Ali \"\"A\"\"\",2026-10-19T21:00:00+00:00\r\n\
            19.10.2026 21:01:00,abc_1,dup.mp4,Eren,2026-10-19T21:01:00+00:00\r\n\
            19.10.2026 21:02:00,../bad,x.mp4,Eve,2026-10-19T21:02:00+00:00\n";
        let items = parse(csv);
        assert_eq!(items.len(), 2);
        // abc_1 iki kez eklendi: en son satır (dup.mp4, 21:01) geçerli ve en yeni.
        assert_eq!(items[0].id, "abc_1");
        assert_eq!(items[0].name, "dup.mp4");
        assert_eq!(items[0].link, "https://drive.google.com/file/d/abc_1/view");
        assert_eq!(items[1].id, "def-2");
        assert_eq!(items[1].uploader, "Ali \"A\"");
    }

    #[test]
    fn removed_rows_hide_until_added_again() {
        let csv = format!(
            "a,b,c,d,e\n\
             t,gone,a.mp4,X,2026-10-19T20:00:00+00:00\n\
             t,back,b.mp4,Y,2026-10-19T20:00:00+00:00\n\
             t,gone,{r},X,2026-10-19T21:00:00+00:00\n\
             t,back,{r},Y,2026-10-19T21:00:00+00:00\n\
             t,back,b2.mp4,Y,2026-10-19T22:00:00+00:00\n",
            r = REMOVED
        );
        let items = parse(&csv);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "back");
        assert_eq!(items[0].name, "b2.mp4");
    }

    #[test]
    fn missing_time_sorts_last() {
        let csv = "a,b,c,d,e\nt,old,a.mp4,X,\nt,new,b.mp4,Y,2026-10-19T21:00:00+00:00\n";
        let items = parse(csv);
        assert_eq!(items[0].id, "new");
        assert_eq!(items[1].created_time, None);
    }
}
