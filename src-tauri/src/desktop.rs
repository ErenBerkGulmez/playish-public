//! Masaüstü davranışları: tepsi (tray) menüsü, her yerde çalışan F8, kayıt
//! sırasında pencereyi tepsiye indirme ve oyunun üstünde beliren bildirim.
//!
//! Bildirim, oyunun sürecine dokunmayan ayrı, küçük bir penceredir (`toast.html`):
//! şeffaf, her zaman üstte, tıklamaları geçirir ve odağı hiç almaz (oyuncu
//! oyundan atılmaz). LoL "Kenarlıksız"/"Pencere" modunda oyunun üstünde görünür;
//! "Tam ekran" (exclusive) modunda Windows başka pencere göstermediği için
//! Windows bildirimi kullanılır.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::models::WatcherStatus;

const MAIN: &str = "main";
const TOAST: &str = "toast";
/// Bildirim penceresinin boyutu (mantıksal piksel) ve ekran kenarına uzaklığı.
const TOAST_SIZE: (f64, f64) = (380.0, 100.0);
const TOAST_MARGIN: f64 = 20.0;
const TOAST_DURATION: Duration = Duration::from_millis(4200);
/// Kayıt bittikten sonra bu kadar süre yeniden başlamazsa "bitti" sayılır
/// (maç içinde kopan kayıt yeniden başlatıldığında pencere öne fırlamasın).
const END_DEBOUNCE: Duration = Duration::from_millis(2500);

/// Tepsi menüsündeki başlat/durdur öğesi (metni duruma göre değişir).
struct TrayToggle(MenuItem<tauri::Wry>);

/// Son gösterilen bildirimin numarası; eski bildirimin zamanlayıcısı yenisini gizlemesin.
static TOAST_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, serde::Serialize)]
struct ToastPayload {
    /// "started" | "finished" | "error"
    kind: &'static str,
    title: String,
    body: String,
}

pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    build_tray(app)?;
    if let Err(e) = create_toast_window(app.handle()) {
        eprintln!("[playish] Bildirim penceresi oluşturulamadı: {}", e);
    }
    spawn_state_monitor(app.handle().clone());
    Ok(())
}

// ─── Tepsi ──────────────────────────────────────────────────────────────────

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "playish.co'yu aç", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Kaydı başlat (F8)", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Çıkış", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &toggle,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("playish.co")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "toggle" => toggle_recording(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    app.manage(TrayToggle(toggle));
    Ok(())
}

fn set_tray_recording(app: &AppHandle, recording: bool) {
    if let Some(toggle) = app.try_state::<TrayToggle>() {
        let _ = toggle.0.set_text(if recording {
            "Kaydı durdur (F8)"
        } else {
            "Kaydı başlat (F8)"
        });
    }
}

/// F8 ve tepsi menüsü: kayıt sürüyorsa durdurur, yoksa elle başlatır.
pub fn toggle_recording(app: &AppHandle) {
    let watcher = app.state::<crate::AppState>().watcher.clone();
    tauri::async_runtime::spawn(async move {
        let status = watcher.state.lock().await.status.clone();
        match status {
            WatcherStatus::Recording => {
                let _ = watcher.stop_recording_now().await;
            }
            WatcherStatus::Finalizing => {}
            _ => {
                let _ = watcher.start_recording_now().await;
            }
        }
    });
}

// ─── Ana pencere ────────────────────────────────────────────────────────────

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Ana pencereyi tepsiye indirir; görünür durdaysa `true`.
fn hide_main(app: &AppHandle) -> bool {
    match app.get_webview_window(MAIN) {
        Some(w) if w.is_visible().unwrap_or(false) => w.hide().is_ok(),
        _ => false,
    }
}

// ─── Kayıt durumunu izleme ──────────────────────────────────────────────────

/// Kayıt başlayınca pencereyi tepsiye indirir ve "Kayıt başladı" bildirimi
/// gösterir; kayıt bitince bildirim gösterip pencereyi geri getirir.
fn spawn_state_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let watcher = app.state::<crate::AppState>().watcher.clone();
        let mut recording = false;
        let mut ended_at: Option<Instant> = None;
        let mut hid_main = false;

        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let (status, champion) = {
                let state = watcher.state.lock().await;
                (
                    state.status.clone(),
                    state
                        .active_player
                        .as_ref()
                        .map(|p| p.champion_name.clone()),
                )
            };
            let busy = matches!(status, WatcherStatus::Recording | WatcherStatus::Finalizing);

            if busy {
                ended_at = None;
                if !recording && status == WatcherStatus::Recording {
                    recording = true;
                    set_tray_recording(&app, true);
                    hid_main = hide_main(&app);
                    let body = match champion.filter(|c| !c.is_empty() && c != "TestKaydi") {
                        Some(c) => format!("{} · durdurmak için F8", c),
                        None => "Durdurmak için F8".to_string(),
                    };
                    show_toast(&app, "started", "Kayıt başladı", &body);
                }
                continue;
            }

            if recording {
                let since = *ended_at.get_or_insert_with(Instant::now);
                if since.elapsed() < END_DEBOUNCE {
                    continue;
                }
                recording = false;
                ended_at = None;
                set_tray_recording(&app, false);
                match &status {
                    WatcherStatus::Error(msg) => {
                        show_toast(&app, "error", "Kayıt durdu", msg);
                    }
                    _ => {
                        let note = watcher.finish_note.lock().await.take();
                        let body = note.as_deref().unwrap_or("Kütüphaneye eklendi");
                        show_toast(&app, "finished", "Kayıt tamamlandı", body);
                    }
                }
                if hid_main || matches!(status, WatcherStatus::Error(_)) {
                    show_main(&app);
                }
                hid_main = false;
            }
        }
    });
}

// ─── Oyun içi bildirim ──────────────────────────────────────────────────────

fn create_toast_window(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, TOAST, WebviewUrl::App("toast.html".into()))
        .title("playish.co bildirim")
        .inner_size(TOAST_SIZE.0, TOAST_SIZE.1)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focusable(false)
        .resizable(false)
        .visible(false)
        .build()?;
    let _ = window.set_ignore_cursor_events(true);
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        win::make_overlay(hwnd.0 as isize);
    }
    Ok(())
}

/// Oyunun üstünde, ekranın sağ üstünde birkaç saniyelik bildirim.
pub fn show_toast(app: &AppHandle, kind: &'static str, title: &str, body: &str) {
    #[cfg(windows)]
    if win::exclusive_fullscreen() {
        win::windows_toast(title, body);
        return;
    }
    let Some(window) = app.get_webview_window(TOAST) else {
        #[cfg(windows)]
        win::windows_toast(title, body);
        return;
    };

    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let pos = monitor.position();
        let size = monitor.size();
        let x = pos.x + size.width as i32 - ((TOAST_SIZE.0 + TOAST_MARGIN) * scale) as i32;
        let y = pos.y + (TOAST_MARGIN * scale) as i32;
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }

    let _ = app.emit_to(
        TOAST,
        "toast",
        ToastPayload {
            kind,
            title: title.to_string(),
            body: body.to_string(),
        },
    );
    #[cfg(windows)]
    match window.hwnd() {
        Ok(hwnd) => win::show_no_activate(hwnd.0 as isize),
        Err(_) => {
            let _ = window.show();
        }
    }
    #[cfg(not(windows))]
    let _ = window.show();

    let generation = TOAST_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TOAST_DURATION).await;
        if TOAST_GENERATION.load(Ordering::SeqCst) == generation {
            if let Some(w) = app.get_webview_window(TOAST) {
                // Pencere Tauri'ye haber vermeden (odak almadan) gösterildiği
                // için Tauri onu hâlâ gizli sanar ve hide() hiçbir şey yapmaz;
                // gizleme de doğrudan Windows'la yapılır.
                #[cfg(windows)]
                match w.hwnd() {
                    Ok(hwnd) => win::hide(hwnd.0 as isize),
                    Err(_) => {
                        let _ = w.hide();
                    }
                }
                #[cfg(not(windows))]
                let _ = w.hide();
            }
        }
    });
}

#[cfg(windows)]
mod win {
    use std::os::windows::process::CommandExt;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    fn hwnd(raw: isize) -> HWND {
        HWND(raw as *mut std::ffi::c_void)
    }

    /// Odak almayan, görev çubuğunda/Alt+Tab'da görünmeyen, en üstte duran
    /// pencere. Tıklamaları geçirmeyi `set_ignore_cursor_events` ayarlar.
    pub fn make_overlay(raw: isize) {
        unsafe {
            let h = hwnd(raw);
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let extra = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, style | extra);
        }
    }

    /// Pencereyi odağı çalmadan, en üstte gösterir.
    pub fn show_no_activate(raw: isize) {
        unsafe {
            let h = hwnd(raw);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn hide(raw: isize) {
        unsafe {
            let _ = ShowWindow(hwnd(raw), SW_HIDE);
        }
    }

    /// Exclusive tam ekran bir D3D uygulaması (oyun) çalışıyor mu? Bu durumda
    /// Windows başka pencereleri onun üstünde göstermez.
    pub fn exclusive_fullscreen() -> bool {
        unsafe {
            SHQueryUserNotificationState()
                .map(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
                .unwrap_or(false)
        }
    }

    /// Yedek: Windows bildirimi (sağ alt).
    pub fn windows_toast(title: &str, body: &str) {
        let escape = |s: &str| s.replace('\'', "''");
        let script = format!(
            r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
$template = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$textNodes = $template.GetElementsByTagName("text")
$textNodes.Item(0).AppendChild($template.CreateTextNode('{}')) | Out-Null
$textNodes.Item(1).AppendChild($template.CreateTextNode('{}')) | Out-Null
$toast = [Windows.UI.Notifications.ToastNotification]::new($template)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier("playish.co").Show($toast)"#,
            escape(&format!("playish.co — {}", title)),
            escape(body)
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(0x08000000)
            .spawn();
    }
}
