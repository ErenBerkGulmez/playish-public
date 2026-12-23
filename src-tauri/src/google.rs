//! Google hesabıyla giriş ve Google Drive.
//!
//! - **Giriş:** Masaüstü uygulamaları için önerilen yöntem: varsayılan tarayıcıda
//!   Google'ın giriş sayfası açılır, Google tek kullanımlık yerel bir adrese
//!   (http://127.0.0.1:<port>) geri döner; kod PKCE ile jetona çevrilir.
//! - **Saklama:** Yenileme jetonu ve profil, Windows DPAPI ile şifrelenmiş olarak
//!   `%LOCALAPPDATA%\RiftPulse\google.dat`'ta durur (yalnızca bu Windows
//!   kullanıcısı açabilir).
//! - **Drive:** Yalnızca `drive.file` izni: uygulama sadece kendi yüklediği
//!   dosyaları görür. Yükleme yalnızca kullanıcı "Paylaş"a bastığında yapılır;
//!   parçalı (kaldığı yerden devam eden) yükleme, bitince "bağlantıya sahip olan
//!   herkes görüntüleyebilir" bağlantısı.
//! - **İzleme:** Oynatıcı Drive'a kimlikle istek atamadığı için videolar
//!   uygulamanın yerel, tahmin edilemez adresli küçük bir aktarıcısından
//!   (127.0.0.1) akıtılır; ileri/geri sarma (Range) desteklenir.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

const SCOPES: &str = "openid email profile https://www.googleapis.com/auth/drive.file";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
/// Google'ın izin sayfasında Drive kutusu işaretlenmeden giriş yapıldığında.
/// Ön yüz bu mesajın başına bakıp "Drive iznini ver" düğmesini gösterir.
pub const NO_DRIVE: &str = "Drive izni verilmedi. Google'ın izin sayfasında \"Google Drive\" kutusunu işaretleyip tekrar deneyin.";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const DRIVE_FILES: &str = "https://www.googleapis.com/drive/v3/files";
const DRIVE_UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
const FOLDER_NAME: &str = "playish.co";
/// Aktarıcı adresinde herkese açık (Akış) dosyaları işaretleyen ön ek.
const PUBLIC: &str = "pub/";
/// Parçalı yüklemede parça boyutu (256 KiB'nin katı olmalı).
const CHUNK: u64 = 8 * 1024 * 1024;
/// Kullanıcının tarayıcıda girişi bitirmesi için süre.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize, Default)]
struct OAuthConfig {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

/// Derlemeye gömülü OAuth istemcisi (bkz. build.rs); yoksa Google kapalıdır.
fn oauth_config() -> Option<OAuthConfig> {
    serde_json::from_str::<OAuthConfig>(include_str!(concat!(
        env!("OUT_DIR"),
        "/google_oauth.json"
    )))
    .ok()
    .filter(|c| !c.client_id.is_empty())
}

pub fn is_configured() -> bool {
    oauth_config().is_some()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub email: String,
    pub picture: Option<String>,
    /// Drive izni verildi mi (izin sayfasında Drive kutusu ayrı işaretlenir).
    #[serde(default = "granted")]
    pub drive: bool,
}

fn granted() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    /// Paylaşım bağlantısı
    pub link: String,
    pub size: Option<u64>,
    pub created_time: Option<String>,
    pub duration_seconds: Option<f64>,
}

/// Diskte (şifreli) tutulan oturum.
#[derive(Serialize, Deserialize)]
struct Stored {
    refresh_token: String,
    profile: Profile,
}

struct Session {
    stored: Stored,
    access_token: Option<(String, Instant)>,
}

pub struct Google {
    http: reqwest::Client,
    session: Mutex<Option<Session>>,
    folder_id: Mutex<Option<String>>,
    /// Bekleyen girişi iptal etmek için (Google hata gösterip geri dönmezse).
    login_cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// Yerel video aktarıcısı: (port, adres gizli parçası)
    proxy: Mutex<Option<(u16, String)>>,
}

impl Google {
    pub fn new() -> Arc<Self> {
        let session = load_stored().map(|stored| Session {
            stored,
            access_token: None,
        });
        Arc::new(Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_default(),
            session: Mutex::new(session),
            folder_id: Mutex::new(None),
            login_cancel: Mutex::new(None),
            proxy: Mutex::new(None),
        })
    }

    pub async fn profile(&self) -> Option<Profile> {
        self.session
            .lock()
            .await
            .as_ref()
            .map(|s| s.stored.profile.clone())
    }

    /// Tarayıcıda bekleyen girişi bırakır.
    pub async fn cancel_login(&self) {
        if let Some(tx) = self.login_cancel.lock().await.take() {
            let _ = tx.send(());
        }
    }

    pub async fn logout(&self) {
        let refresh = self
            .session
            .lock()
            .await
            .take()
            .map(|s| s.stored.refresh_token);
        let _ = std::fs::remove_file(stored_path());
        *self.folder_id.lock().await = None;
        if let Some(token) = refresh {
            // Google tarafında da izni geri al (başarısız olsa da çıkış yapılmış olur).
            let _ = self
                .http
                .post("https://oauth2.googleapis.com/revoke")
                .form(&[("token", token)])
                .send()
                .await;
        }
    }

    // ─── Giriş ──────────────────────────────────────────────────────────────

    /// Tarayıcıda Google girişini açar (`open`), kullanıcı bitirene kadar bekler.
    pub async fn login(
        &self,
        open: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Profile, String> {
        let cfg = oauth_config().ok_or("Google girişi bu sürümde yapılandırılmamış.")?;

        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let challenge = base64url(&sha256(verifier.as_bytes()));
        let state = uuid::Uuid::new_v4().simple().to_string();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Yerel giriş adresi açılamadı: {}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let redirect = format!("http://127.0.0.1:{}", port);

        let url = reqwest::Url::parse_with_params(
            AUTH_URL,
            &[
                ("client_id", cfg.client_id.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("response_type", "code"),
                ("scope", SCOPES),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
                ("state", state.as_str()),
                ("access_type", "offline"),
                ("include_granted_scopes", "true"),
                ("prompt", "consent select_account"),
            ],
        )
        .map_err(|e| e.to_string())?;
        open(url.as_str())?;

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        // Önceki yarım kalmış giriş varsa o iptal olur.
        *self.login_cancel.lock().await = Some(cancel_tx);
        let waited = tokio::select! {
            r = tokio::time::timeout(LOGIN_TIMEOUT, wait_for_code(&listener, &state)) => {
                r.map_err(|_| "Giriş zaman aşımına uğradı.".to_string())
            }
            _ = cancel_rx => Err("Giriş iptal edildi.".to_string()),
        };
        *self.login_cancel.lock().await = None;
        let code = waited??;

        #[derive(Deserialize)]
        struct TokenResponse {
            access_token: String,
            expires_in: u64,
            refresh_token: Option<String>,
            /// Kullanıcının gerçekten verdiği izinler (boşlukla ayrılmış)
            scope: Option<String>,
        }
        let token: TokenResponse = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("client_id", cfg.client_id.as_str()),
                ("client_secret", cfg.client_secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await
            .map_err(|e| format!("Google'a bağlanılamadı: {}", e))?
            .error_for_status()
            .map_err(|e| format!("Giriş tamamlanamadı: {}", e))?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let refresh_token = token
            .refresh_token
            .ok_or("Google yenileme jetonu vermedi; lütfen tekrar deneyin.")?;

        #[derive(Deserialize)]
        struct UserInfo {
            name: Option<String>,
            email: Option<String>,
            picture: Option<String>,
        }
        let info: UserInfo = self
            .http
            .get(USERINFO_URL)
            .bearer_auth(&token.access_token)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let email = info.email.unwrap_or_default();
        let profile = Profile {
            name: info
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| email.split('@').next().unwrap_or("").to_string()),
            email,
            picture: info.picture,
            drive: token.scope.as_deref().map_or(true, has_drive_scope),
        };

        let stored = Stored {
            refresh_token,
            profile: profile.clone(),
        };
        save_stored(&stored)?;
        *self.session.lock().await = Some(Session {
            stored,
            access_token: Some((
                token.access_token,
                Instant::now() + Duration::from_secs(token.expires_in.saturating_sub(60)),
            )),
        });
        *self.folder_id.lock().await = None;
        Ok(profile)
    }

    /// Geçerli bir erişim jetonu; süresi dolduysa yenilenir.
    async fn access_token(&self) -> Result<String, String> {
        let mut guard = self.session.lock().await;
        let session = guard.as_mut().ok_or("Önce Google hesabıyla giriş yapın.")?;
        if let Some((token, until)) = &session.access_token {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let cfg = oauth_config().ok_or("Google girişi yapılandırılmamış.")?;

        #[derive(Deserialize)]
        struct Refreshed {
            access_token: String,
            expires_in: u64,
        }
        let resp = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("client_id", cfg.client_id.as_str()),
                ("client_secret", cfg.client_secret.as_str()),
                ("refresh_token", session.stored.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|e| format!("Google'a bağlanılamadı: {}", e))?;
        if resp.status().as_u16() == 400 || resp.status().as_u16() == 401 {
            // İzin geri alınmış ya da jeton geçersiz: oturum düşer.
            *guard = None;
            let _ = std::fs::remove_file(stored_path());
            return Err("Google oturumu sona erdi; lütfen tekrar giriş yapın.".into());
        }
        let refreshed: Refreshed = resp
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        session.access_token = Some((
            refreshed.access_token.clone(),
            Instant::now() + Duration::from_secs(refreshed.expires_in.saturating_sub(60)),
        ));
        Ok(refreshed.access_token)
    }

    // ─── Drive ─────────────────────────────────────────────────────────────

    /// Drive'daki "playish.co" klasörü (yoksa oluşturulur). Her Drive işlemi
    /// buradan geçer; Drive izni yoksa oturuma işlenir.
    async fn folder(&self) -> Result<String, String> {
        let drive = self.profile().await.map_or(true, |p| p.drive);
        if !drive {
            return Err(NO_DRIVE.into());
        }
        if let Some(id) = self.folder_id.lock().await.clone() {
            return Ok(id);
        }
        let result = self.find_or_create_folder().await;
        if matches!(&result, Err(e) if e == NO_DRIVE) {
            self.drive_denied().await;
        }
        result
    }

    /// Drive izni olmadığı anlaşıldı: oturuma (ve diske) işlenir.
    async fn drive_denied(&self) {
        if let Some(session) = self.session.lock().await.as_mut() {
            session.stored.profile.drive = false;
            let _ = save_stored(&session.stored);
        }
    }

    async fn find_or_create_folder(&self) -> Result<String, String> {
        let token = self.access_token().await?;

        #[derive(Deserialize)]
        struct List {
            files: Vec<Item>,
        }
        #[derive(Deserialize)]
        struct Item {
            id: String,
        }
        let q = format!(
            "mimeType='application/vnd.google-apps.folder' and name='{}' and trashed=false",
            FOLDER_NAME
        );
        let found: List = self
            .http
            .get(DRIVE_FILES)
            .bearer_auth(&token)
            .query(&[
                ("q", q.as_str()),
                ("fields", "files(id)"),
                ("spaces", "drive"),
            ])
            .send()
            .await
            .map_err(|e| e.to_string())
            .map(|r| checked(r, "Drive'a erişilemedi"))?
            .await?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let id = match found.files.into_iter().next() {
            Some(f) => f.id,
            None => {
                let created: Item = self
                    .http
                    .post(DRIVE_FILES)
                    .bearer_auth(&token)
                    .query(&[("fields", "id")])
                    .json(&serde_json::json!({
                        "name": FOLDER_NAME,
                        "mimeType": "application/vnd.google-apps.folder",
                    }))
                    .send()
                    .await
                    .map_err(|e| e.to_string())
                    .map(|r| checked(r, "Drive klasörü oluşturulamadı"))?
                    .await?
                    .json()
                    .await
                    .map_err(|e| e.to_string())?;
                created.id
            }
        };
        *self.folder_id.lock().await = Some(id.clone());
        Ok(id)
    }

    /// Bir videoyu Drive'a yükler ve herkese açık bağlantı oluşturur.
    /// `progress` 0.0–1.0 ile çağrılır.
    pub async fn upload(&self, path: &str, progress: impl Fn(f64)) -> Result<DriveFile, String> {
        let size = std::fs::metadata(path)
            .map_err(|_| "Video dosyası bulunamadı.".to_string())?
            .len();
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
            .to_string();
        let folder = self.folder().await?;
        let token = self.access_token().await?;
        progress(0.0);

        // 1. Yükleme oturumu
        let init = self
            .http
            .post(DRIVE_UPLOAD)
            .bearer_auth(&token)
            .query(&[("uploadType", "resumable"), ("fields", "id")])
            .header("X-Upload-Content-Type", "video/mp4")
            .header("X-Upload-Content-Length", size.to_string())
            .json(&serde_json::json!({
                "name": name,
                "parents": [folder],
                "mimeType": "video/mp4",
            }))
            .send()
            .await
            .map_err(|e| format!("Drive'a bağlanılamadı: {}", e))
            .map(|r| checked(r, "Yükleme başlatılamadı"))?
            .await?;
        let session_url = init
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or("Drive yükleme adresi vermedi.")?
            .to_string();

        // 2. Parçalar
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|e| e.to_string())?;
        let mut offset: u64 = 0;
        let mut failures = 0;
        let file_id = loop {
            let len = CHUNK.min(size - offset);
            let mut buf = vec![0u8; len as usize];
            use tokio::io::AsyncSeekExt;
            file.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| e.to_string())?;
            file.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
            let range = if size == 0 {
                "bytes */0".to_string()
            } else {
                format!("bytes {}-{}/{}", offset, offset + len - 1, size)
            };
            let token = self.access_token().await?;
            let sent = self
                .http
                .put(&session_url)
                .bearer_auth(&token)
                .header("Content-Range", range)
                .body(buf)
                .send()
                .await;
            let resp = match sent {
                Ok(r) => r,
                Err(e) => {
                    failures += 1;
                    if failures > 5 {
                        return Err(format!("Yükleme kesildi: {}", e));
                    }
                    tokio::time::sleep(Duration::from_secs(2 * failures)).await;
                    offset = self
                        .uploaded_bytes(&session_url, size)
                        .await
                        .unwrap_or(offset);
                    continue;
                }
            };
            match resp.status().as_u16() {
                200 | 201 => {
                    #[derive(Deserialize)]
                    struct Done {
                        id: String,
                    }
                    let done: Done = resp.json().await.map_err(|e| e.to_string())?;
                    break done.id;
                }
                308 => {
                    failures = 0;
                    offset = next_offset(resp.headers()).unwrap_or(offset + len);
                    progress(offset as f64 / size.max(1) as f64);
                }
                code if code >= 500 || code == 429 => {
                    failures += 1;
                    if failures > 5 {
                        return Err(format!("Drive yanıt vermiyor (HTTP {}).", code));
                    }
                    tokio::time::sleep(Duration::from_secs(2 * failures)).await;
                    offset = self
                        .uploaded_bytes(&session_url, size)
                        .await
                        .unwrap_or(offset);
                }
                code => {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(format!("Yükleme başarısız (HTTP {}): {}", code, body));
                }
            }
        };
        progress(1.0);

        // 3. Bağlantıya sahip olan herkes görüntüleyebilir
        let token = self.access_token().await?;
        let _ = self
            .http
            .post(format!("{}/{}/permissions", DRIVE_FILES, file_id))
            .bearer_auth(&token)
            .json(&serde_json::json!({ "role": "reader", "type": "anyone" }))
            .send()
            .await
            .and_then(|r| r.error_for_status());

        let uploaded = DriveFile {
            link: format!("https://drive.google.com/file/d/{}/view", file_id),
            id: file_id,
            name,
            size: Some(size),
            created_time: Some(chrono::Utc::now().to_rfc3339()),
            duration_seconds: None,
        };
        let mut index = load_upload_index();
        index.insert(path.to_string(), uploaded.clone());
        save_upload_index(&index);
        Ok(uploaded)
    }

    /// Uygulamanın yüklediği bir videonun Drive'daki adını değiştirir; ad
    /// uzantısızsa `.mp4` eklenir ki Drive'da da video olarak görünsün.
    pub async fn rename(&self, file_id: &str, name: &str) -> Result<DriveFile, String> {
        if !crate::feed::is_file_id(file_id) {
            return Err("Geçersiz dosya kimliği.".into());
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("Ad boş olamaz.".into());
        }
        let name = if name.to_lowercase().ends_with(".mp4") {
            name.to_string()
        } else {
            format!("{}.mp4", name)
        };
        let token = self.access_token().await?;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Item {
            id: String,
            name: String,
            size: Option<String>,
            created_time: Option<String>,
            video_media_metadata: Option<VideoMeta>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct VideoMeta {
            duration_millis: Option<String>,
        }
        let f: Item = self
            .http
            .patch(format!("{}/{}", DRIVE_FILES, file_id))
            .bearer_auth(&token)
            .query(&[(
                "fields",
                "id,name,size,createdTime,videoMediaMetadata(durationMillis)",
            )])
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .map_err(|e| format!("Drive'a bağlanılamadı: {}", e))
            .map(|r| checked(r, "Ad değiştirilemedi"))?
            .await?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let file = DriveFile {
            link: format!("https://drive.google.com/file/d/{}/view", f.id),
            id: f.id,
            name: f.name,
            size: f.size.and_then(|s| s.parse().ok()),
            created_time: f.created_time,
            duration_seconds: f
                .video_media_metadata
                .and_then(|m| m.duration_millis)
                .and_then(|d| d.parse::<f64>().ok())
                .map(|ms| ms / 1000.0),
        };
        let mut index = load_upload_index();
        for entry in index.values_mut().filter(|e| e.id == file.id) {
            entry.name = file.name.clone();
        }
        save_upload_index(&index);
        Ok(file)
    }

    /// Uygulamanın yüklediği bir videoyu Drive'dan kalıcı olarak siler.
    pub async fn delete(&self, file_id: &str) -> Result<(), String> {
        if !crate::feed::is_file_id(file_id) {
            return Err("Geçersiz dosya kimliği.".into());
        }
        let token = self.access_token().await?;
        let resp = self
            .http
            .delete(format!("{}/{}", DRIVE_FILES, file_id))
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| format!("Drive'a bağlanılamadı: {}", e))?;
        // Zaten yoksa da silinmiş sayılır.
        if resp.status().as_u16() != 404 {
            checked(resp, "Drive'dan silinemedi").await?;
        }
        let mut index = load_upload_index();
        index.retain(|_, f| f.id != file_id);
        save_upload_index(&index);
        Ok(())
    }

    /// Kesilen bir yüklemede Drive'ın şimdiye kadar aldığı bayt sayısı.
    async fn uploaded_bytes(&self, session_url: &str, size: u64) -> Option<u64> {
        let token = self.access_token().await.ok()?;
        let resp = self
            .http
            .put(session_url)
            .bearer_auth(&token)
            .header("Content-Range", format!("bytes */{}", size))
            .header("Content-Length", "0")
            .send()
            .await
            .ok()?;
        if resp.status().as_u16() == 308 {
            Some(next_offset(resp.headers()).unwrap_or(0))
        } else {
            None
        }
    }

    /// Uygulamadan Drive'a yüklenmiş videolar (en yeni önce).
    pub async fn list(&self) -> Result<Vec<DriveFile>, String> {
        let folder = self.folder().await?;
        let token = self.access_token().await?;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Item {
            id: String,
            name: String,
            size: Option<String>,
            created_time: Option<String>,
            video_media_metadata: Option<VideoMeta>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct VideoMeta {
            duration_millis: Option<String>,
        }
        #[derive(Deserialize)]
        struct List {
            files: Vec<Item>,
        }
        let q = format!("'{}' in parents and trashed=false", folder);
        let list: List = self
            .http
            .get(DRIVE_FILES)
            .bearer_auth(&token)
            .query(&[
                ("q", q.as_str()),
                ("orderBy", "createdTime desc"),
                ("pageSize", "200"),
                (
                    "fields",
                    "files(id,name,size,createdTime,videoMediaMetadata(durationMillis))",
                ),
            ])
            .send()
            .await
            .map_err(|e| e.to_string())
            .map(|r| checked(r, "Drive listelenemedi"))?
            .await?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(list
            .files
            .into_iter()
            .map(|f| DriveFile {
                link: format!("https://drive.google.com/file/d/{}/view", f.id),
                id: f.id,
                name: f.name,
                size: f.size.and_then(|s| s.parse().ok()),
                created_time: f.created_time,
                duration_seconds: f
                    .video_media_metadata
                    .and_then(|m| m.duration_millis)
                    .and_then(|d| d.parse::<f64>().ok())
                    .map(|ms| ms / 1000.0),
            })
            .collect())
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Drive'daki bir videonun oynatıcıda açılabilecek yerel adresi.
    pub async fn stream_url(self: &Arc<Self>, file_id: &str) -> Result<String, String> {
        self.proxy_url(file_id).await
    }

    /// Başkasının paylaştığı (herkese açık) videonun yerel adresi: kendi
    /// jetonumuz yerine Akış'ın API anahtarıyla okunur.
    pub async fn public_stream_url(self: &Arc<Self>, file_id: &str) -> Result<String, String> {
        self.proxy_url(&format!("{}{}", PUBLIC, file_id)).await
    }

    async fn proxy_url(self: &Arc<Self>, target: &str) -> Result<String, String> {
        if !crate::feed::is_file_id(target.strip_prefix(PUBLIC).unwrap_or(target)) {
            return Err("Geçersiz dosya kimliği.".into());
        }
        let mut proxy = self.proxy.lock().await;
        if proxy.is_none() {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            let secret = uuid::Uuid::new_v4().simple().to_string();
            let me = Arc::clone(self);
            let prefix = format!("/drive/{}/", secret);
            tauri::async_runtime::spawn(async move {
                while let Ok((conn, _)) = listener.accept().await {
                    let me = Arc::clone(&me);
                    let prefix = prefix.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = me.serve(conn, &prefix).await;
                    });
                }
            });
            *proxy = Some((port, secret));
        }
        let (port, secret) = proxy.as_ref().unwrap();
        Ok(format!(
            "http://127.0.0.1:{}/drive/{}/{}",
            port, secret, target
        ))
    }

    /// Aktarıcı: tarayıcının (Range'li) isteğini kimlikle Drive'a iletir.
    async fn serve(&self, mut conn: tokio::net::TcpStream, prefix: &str) -> Result<(), String> {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 {
            if conn.read(&mut byte).await.map_err(|e| e.to_string())? == 0 {
                return Ok(());
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).to_string();
        let mut lines = head.lines();
        let request = lines.next().unwrap_or("");
        let mut parts = request.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let range = lines
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("range"))
            .map(|(_, v)| v.trim().to_string());

        let target = target.strip_prefix(prefix).unwrap_or("");
        let public = target.strip_prefix(PUBLIC);
        let Some(file_id) = Some(public.unwrap_or(target)).filter(|id| crate::feed::is_file_id(id))
        else {
            let _ = conn
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            return Ok(());
        };

        let mut req = self
            .http
            .get(format!("{}/{}", DRIVE_FILES, file_id))
            .query(&[("alt", "media")]);
        let auth = match public {
            Some(_) => crate::feed::config()
                .map(|c| req.query(&[("key", c.api_key)]))
                .ok_or(()),
            None => self.access_token().await.map(|t| req.bearer_auth(t)).map_err(|_| ()),
        };
        req = match auth {
            Ok(r) => r,
            Err(_) => {
                let _ = conn.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                return Ok(());
            }
        };
        if let Some(r) = &range {
            req = req.header("Range", r);
        }
        let mut resp = req.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        );
        for name in ["content-length", "content-range"] {
            if let Some(v) = resp.headers().get(name).and_then(|v| v.to_str().ok()) {
                out.push_str(&format!("{}: {}\r\n", name, v));
            }
        }
        out.push_str("\r\n");
        conn.write_all(out.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        if method == "HEAD" {
            return Ok(());
        }
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            if conn.write_all(&chunk).await.is_err() {
                break; // oynatıcı başka bir aralığa geçti
            }
        }
        Ok(())
    }
}

/// Başarısız yanıtta Google'ın kendi açıklamasını (ör. "Drive API etkin değil")
/// hata mesajına koyar.
async fn checked(resp: reqwest::Response, what: &str) -> Result<reqwest::Response, String> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let code = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let json = serde_json::from_str::<serde_json::Value>(&body).ok();
    if json.as_ref().is_some_and(|v| is_scope_error(code, v)) {
        return Err(NO_DRIVE.into());
    }
    let message = json
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or(body);
    Err(format!("{} (HTTP {}): {}", what, code, message.trim()))
}

/// Jetonda istenen izin yok (Drive kutusu işaretlenmemiş) mu?
fn is_scope_error(code: u16, body: &serde_json::Value) -> bool {
    if code != 403 {
        return false;
    }
    let error = &body["error"];
    let reason_is = |list: &serde_json::Value, key: &str, want: &str| {
        list.as_array()
            .is_some_and(|items| items.iter().any(|i| i[key].as_str() == Some(want)))
    };
    reason_is(&error["details"], "reason", "ACCESS_TOKEN_SCOPE_INSUFFICIENT")
        || reason_is(&error["errors"], "reason", "insufficientPermissions")
        || error["message"]
            .as_str()
            .is_some_and(|m| m.contains("insufficient authentication scopes"))
}

/// Google'ın verdiği izin listesinde Drive var mı?
fn has_drive_scope(granted: &str) -> bool {
    granted.split_whitespace().any(|s| s == DRIVE_SCOPE)
}

/// Yüklenen dosyaların yerel kaydı: yerel yol → Drive dosyası.
pub fn load_upload_index() -> HashMap<String, DriveFile> {
    std::fs::read_to_string(crate::paths::data_dir().join("drive_uploads.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_upload_index(index: &HashMap<String, DriveFile>) {
    if let Ok(json) = serde_json::to_string_pretty(index) {
        let _ = std::fs::write(crate::paths::data_dir().join("drive_uploads.json"), json);
    }
}

/// 308 yanıtındaki "Range: bytes=0-N" → sıradaki bayt (N+1).
fn next_offset(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let range = headers.get("range")?.to_str().ok()?;
    let end = range.rsplit('-').next()?.trim().parse::<u64>().ok()?;
    Some(end + 1)
}

/// Tarayıcıdan gelen geri dönüş isteğinden yetki kodunu alır.
async fn wait_for_code(listener: &tokio::net::TcpListener, state: &str) -> Result<String, String> {
    loop {
        let (mut conn, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 8192];
        let n = conn.read(&mut buf).await.unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = request.split_whitespace().nth(1).unwrap_or("/").to_string();
        let Ok(url) = reqwest::Url::parse(&format!("http://127.0.0.1{}", target)) else {
            continue;
        };
        let params: HashMap<String, String> = url.query_pairs().into_owned().collect();
        if !params.contains_key("code") && !params.contains_key("error") {
            // ör. /favicon.ico
            let _ = conn
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let ok =
            params.get("state").map(|s| s == state).unwrap_or(false) && params.contains_key("code");
        let (title, text) = if ok {
            (
                "Giriş tamamlandı",
                "playish.co'ya dönebilirsiniz; bu sekmeyi kapatabilirsiniz.",
            )
        } else {
            ("Giriş tamamlanmadı", "playish.co'ya dönüp tekrar deneyin.")
        };
        let html = format!(
            "<!doctype html><html lang=\"tr\"><meta charset=\"utf-8\"><title>playish.co</title>\
             <body style=\"font-family:system-ui;background:#0f131c;color:#dfe2ef;display:grid;place-items:center;height:100vh;margin:0\">\
             <div style=\"text-align:center\"><h2 style=\"margin:0 0 8px\">{}</h2><p style=\"color:#958da1\">{}</p></div></body></html>",
            title, text
        );
        let _ = conn
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                )
                .as_bytes(),
            )
            .await;
        if ok {
            return Ok(params["code"].clone());
        }
        return Err(match params.get("error").map(String::as_str) {
            Some("access_denied") => "Giriş iptal edildi.".to_string(),
            Some(e) => format!("Google girişi başarısız: {}", e),
            None => "Giriş doğrulanamadı.".to_string(),
        });
    }
}

// ─── Yardımcılar ────────────────────────────────────────────────────────────

fn base64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 2);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        let chars = [n >> 18, n >> 12, n >> 6, n].map(|v| T[(v & 63) as usize] as char);
        out.extend(&chars[..chunk.len() + 1]);
    }
    out
}

fn stored_path() -> std::path::PathBuf {
    crate::paths::data_dir().join("google.dat")
}

fn load_stored() -> Option<Stored> {
    let encrypted = std::fs::read(stored_path()).ok()?;
    let plain = win::unprotect(&encrypted)?;
    serde_json::from_slice(&plain).ok()
}

fn save_stored(stored: &Stored) -> Result<(), String> {
    let json = serde_json::to_vec(stored).map_err(|e| e.to_string())?;
    let encrypted = win::protect(&json).ok_or("Oturum şifrelenemedi.")?;
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    std::fs::write(stored_path(), encrypted).map_err(|e| format!("Oturum kaydedilemedi: {}", e))
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    win::sha256(data)
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        BCryptHash, CryptProtectData, CryptUnprotectData, BCRYPT_SHA256_ALG_HANDLE,
        CRYPT_INTEGER_BLOB,
    };

    pub fn sha256(data: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        unsafe {
            let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out);
        }
        out
    }

    fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        unsafe {
            let v = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(blob.pbData as *mut std::ffi::c_void)));
            v
        }
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &input,
                windows::core::w!("playish.co"),
                None,
                None,
                None,
                0,
                &mut output,
            )
            .ok()?;
        }
        Some(take(output))
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut output).ok()?;
        }
        Some(take(output))
    }
}

#[cfg(not(windows))]
mod win {
    pub fn sha256(_data: &[u8]) -> [u8; 32] {
        [0; 32]
    }
    pub fn protect(_data: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unprotect(_data: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_url_safe_sha256() {
        // Beklenen değerler .NET SHA256 + Base64 ile hesaplandı (+ → -, / → _,
        // dolgu yok).
        assert_eq!(
            base64url(&sha256(b"dBjftJeZ4CVP-mJ92K9IqYJbHlXV9-W4ozc4ZsJ4Nnk")),
            "1XBV93Cwi6kQhUCkz9y742lTTkZ4i3QzSKojZDYWkag"
        );
        assert_eq!(
            base64url(&sha256(b"playish-2")),
            "DQSCJ2H_ouu2OysLqLh-ZgQ5TSmr_IiQfsqkWAXoKyg"
        );
    }

    #[test]
    fn dpapi_round_trip() {
        let secret = b"refresh-token-ornek";
        let enc = win::protect(secret).unwrap();
        assert_ne!(enc.as_slice(), secret);
        assert_eq!(win::unprotect(&enc).unwrap(), secret);
    }

    #[test]
    fn resumable_range_header() {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("range", "bytes=0-8388607".parse().unwrap());
        assert_eq!(next_offset(&h), Some(8388608));
    }

    #[test]
    fn missing_drive_permission_is_recognised() {
        // Google'ın gerçek yanıtı (Drive kutusu işaretlenmeden alınan jeton)
        let body = serde_json::json!({"error": {
            "code": 403,
            "message": "Request had insufficient authentication scopes.",
            "errors": [{"message": "Insufficient Permission", "domain": "global", "reason": "insufficientPermissions"}],
            "status": "PERMISSION_DENIED",
            "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "ACCESS_TOKEN_SCOPE_INSUFFICIENT"}]
        }});
        assert!(is_scope_error(403, &body));
        // Drive API kapalıyken gelen 403 izin hatası değildir
        let disabled = serde_json::json!({"error": {
            "code": 403,
            "message": "Google Drive API has not been used in project 1 before or it is disabled.",
            "errors": [{"reason": "accessNotConfigured"}],
            "details": [{"reason": "SERVICE_DISABLED"}]
        }});
        assert!(!is_scope_error(403, &disabled));
        assert!(!is_scope_error(401, &body));

        assert!(has_drive_scope(
            "openid https://www.googleapis.com/auth/drive.file https://www.googleapis.com/auth/userinfo.email"
        ));
        assert!(!has_drive_scope(
            "https://www.googleapis.com/auth/userinfo.profile openid https://www.googleapis.com/auth/userinfo.email"
        ));
        // Eski oturum dosyalarında alan yok: izin var sayılır, ilk hatada düzeltilir
        let old: Profile = serde_json::from_str(r#"{"name":"a","email":"a@b.c","picture":null}"#).unwrap();
        assert!(old.drive);
    }

    #[test]
    fn oauth_client_is_embedded() {
        assert!(
            is_configured(),
            "src-tauri/google_oauth.json derlemeye gömülmeli"
        );
    }

    async fn browser_hit(port: u16, path: &str) -> String {
        let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        c.write_all(format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", path).as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out).await;
        out
    }

    #[tokio::test]
    async fn loopback_returns_the_code_and_ignores_favicon() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = tokio::spawn(async move {
            let favicon = browser_hit(port, "/favicon.ico").await;
            let page = browser_hit(port, "/?state=s123&code=4%2F0Abc&scope=email").await;
            (favicon, page)
        });
        let code = wait_for_code(&listener, "s123").await.unwrap();
        let (favicon, page) = browser.await.unwrap();
        assert_eq!(code, "4/0Abc");
        assert!(favicon.starts_with("HTTP/1.1 404"));
        assert!(page.contains("Giriş tamamlandı"));
    }

    #[tokio::test]
    async fn loopback_rejects_wrong_state_and_cancel() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { browser_hit(port, "/?state=other&code=x").await });
        assert!(wait_for_code(&listener, "s123").await.is_err());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { browser_hit(port, "/?error=access_denied&state=s123").await });
        assert_eq!(
            wait_for_code(&listener, "s123").await.unwrap_err(),
            "Giriş iptal edildi."
        );
    }
}
