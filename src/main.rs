#![cfg_attr(windows, windows_subsystem = "windows")]
mod appearance;
mod batch;
mod bridge;
mod category;
mod completion;
mod confirmation;
mod database;
mod engine;
mod history;
mod ipc;
mod management;
mod network;
mod notifications;
mod progress;
mod publish;
mod registration;
mod scheduler;
mod vault;
mod windows;
use database::*;

use scheduler::run;
use tokio_util::sync::CancellationToken;
mod settings;
use settings::Settings;
use std::collections::HashMap;
#[cfg(any(debug_assertions, test))]
mod metrics;
#[cfg(any(test, debug_assertions))]
mod smoke;

use anyhow::Result as R;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{Manager, State};
#[derive(Clone, Serialize, Deserialize, Default)]
struct Job {
    id: i64,
    url: String,
    #[serde(default)]
    expected: Option<String>,
    #[serde(default)]
    original: String,
    #[serde(default)]
    meta: bridge::Metadata,
    name: String,
    #[serde(default)]
    directory: Option<PathBuf>,
    #[serde(default)]
    custom_name: bool,
    #[serde(default)]
    partial_key: String,
    status: String,
    #[serde(default)]
    pause_target: PauseTarget,
    #[serde(default)]
    restart_required: bool,
    at: u64,
    queue: String,
    #[serde(default)]
    category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handoff_later: Option<bool>,
    done: u64,
    size: u64,
    tag: String,
    #[serde(default)]
    resource: String,
    #[serde(default)]
    digest: String,
}
// Transfer counters exclude bytes recovered from the saved checkpoint.
struct Meter {
    written: AtomicU64,
    sample: Mutex<(std::time::Instant, u64, f64)>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            written: AtomicU64::new(0),
            sample: Mutex::new((std::time::Instant::now(), 0, 0.0)),
        }
    }
}

impl Meter {
    fn speed(&self) -> f64 {
        let mut sample = self.sample.lock().unwrap();
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(sample.0).as_secs_f64();
        if elapsed >= 0.45 {
            let bytes = self.written.load(Relaxed);
            let rate = bytes.saturating_sub(sample.1) as f64 / elapsed;
            *sample = (now, bytes, rate);
        }
        sample.2
    }
}

struct Worker {
    app: Shared,
    url: String,
    metadata: bridge::Metadata,
    meter: Meter,
    live: progress::Live,
    limit: network::Limiter,
    bytes: AtomicU64,
    client: reqwest::Client,
    cancel: CancellationToken,
    single: std::sync::atomic::AtomicBool,
}
impl std::ops::Deref for Worker {
    type Target = App;
    fn deref(&self) -> &App {
        &self.app
    }
}
struct App {
    db: Mutex<Connection>,
    batch: Mutex<Option<batch::Review>>,
    folder: PathBuf,
    rate: network::Limiter,
    windows: windows::Windows,
    completions: Mutex<completion::Queue>,
    appearance: appearance::Subscribers,
    shot: Option<PathBuf>,
    reader: Option<Mutex<Connection>>,
    cache: Mutex<history::Cache>,
    events: Mutex<Option<tauri::ipc::Channel<Value>>>,
    native_status: Mutex<String>,
    config: Mutex<(Settings, reqwest::Client, u64)>,
    active: Mutex<HashMap<i64, std::sync::Weak<Worker>>>,
    origins: Mutex<HashMap<String, Arc<network::Origin>>>,
    wake: tokio::sync::Notify,
}
impl App {
    fn new(db: Connection, folder: PathBuf, rate: u64, shot: Option<PathBuf>) -> R<Shared> {
        let cfg = Settings::load(&db)?;
        management::recover_cleanup(&db, &folder)?;
        // A separate snapshot keeps a history search from holding the writer mutex.
        // Fall back to the original connection for memory databases and non-WAL volumes.
        let reader = db.path().filter(|p| !p.is_empty()).and_then(|path| {
            let mode: String = db
                .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
                .ok()?;
            if !mode.eq_ignore_ascii_case("wal") {
                return None;
            }
            let conn =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .ok()?;
            conn.busy_timeout(Duration::from_secs(5)).ok()?;
            Some(Mutex::new(conn))
        });
        Ok(Arc::new(Self {
            reader,
            windows: windows::Windows::default(),
            completions: Mutex::default(),
            appearance: Default::default(),
            db: Mutex::new(db),
            batch: Mutex::default(),
            folder,
            rate: network::Limiter::new(rate),
            shot,
            events: Mutex::default(),
            cache: Mutex::default(),
            native_status: Mutex::new("Registration not checked".into()),
            config: Mutex::new((cfg, cfg.client()?, 1)),
            active: Mutex::default(),
            origins: Mutex::default(),
            wake: Default::default(),
        }))
    }

    fn start(self: &Arc<Self>, j: &Job, client: reqwest::Client) -> Arc<Worker> {
        let worker = Arc::new(Worker {
            url: j.url.clone(),
            metadata: j.meta.clone(),
            app: self.clone(),
            meter: Meter::default(),
            bytes: AtomicU64::new(j.done),
            client,
            cancel: CancellationToken::new(),
            live: progress::Live::default(),
            limit: network::Limiter::new(0),
            single: false.into(),
        });
        self.active
            .lock()
            .unwrap()
            .insert(j.id, Arc::downgrade(&worker));
        worker
    }
}
type Shared = Arc<App>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn main() {
    #[cfg(debug_assertions)]
    let startup = std::time::Instant::now();
    let args: Vec<_> = std::env::args().collect();
    #[cfg(debug_assertions)]
    if args.get(1).map(String::as_str) == Some("--test-interrupted-transfer") {
        smoke::crash_child(&args).expect("Isolated restart fixture");
        return;
    }
    let shot = args
        .iter()
        .position(|x| x == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    // Exercise real windows without registering a test binary or touching user history.
    let isolated = cfg!(debug_assertions)
        && args.get(1).is_some_and(|v| {
            matches!(
                v.as_str(),
                "--test-progress-windows" | "--test-confirmation-windows"
            )
        });
    let fixture = isolated
        .then(|| tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap());
    let test_folder = fixture.as_ref().map(|d| d.path().join("downloads"));
    let dir = fixture
        .as_ref()
        .map(|d| d.path().to_owned())
        .unwrap_or_else(|| {
            PathBuf::from(
                std::env::var_os(if cfg!(windows) {
                    "LOCALAPPDATA"
                } else {
                    "HOME"
                })
                .unwrap(),
            )
            .join(".brook")
        });
    std::fs::create_dir_all(&dir).unwrap();
    let db = database(if shot.is_some() {
        ":memory:".into()
    } else {
        dir.join("history.sqlite")
    })
    .unwrap();
    if registration::caller(&args) {
        let running = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("running.lock"))
            .is_ok_and(|f| {
                fs2::FileExt::try_lock_exclusive(&f).is_err_and(|e| {
                    e.kind() == std::io::ErrorKind::WouldBlock || e.raw_os_error() == Some(33)
                })
            });
        let _ = bridge::frame(
            &mut { db },
            std::io::stdin().lock(),
            std::io::stdout().lock(),
            running,
        );
        return;
    }
    if args.len() > 1
        && shot.is_none()
        && (args[1].starts_with("chrome-extension:") || args[1].ends_with(".json"))
    {
        return;
    }
    let _guard = if shot.is_none() {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("running.lock"))
            .unwrap();
        if fs2::FileExt::try_lock_exclusive(&f).is_err() {
            return;
        }
        Some(f)
    } else {
        None
    };
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            ipc::subscribe,
            ipc::subscribe_progress,
            ipc::subscribe_appearance,
            ipc::action,
            ipc::choose_directory
        ])
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Some(s) = window.try_state::<Shared>() {
                    s.appearance.remove(window.label());
                }
            }
        })
        .setup(move |app| {
            let win = app.get_webview_window("main").unwrap();
            win.set_icon(tauri::include_image!("icons/128x128.png"))?;
            let folder = test_folder.unwrap_or(app.path().download_dir()?.join("Hyper"));
            let capture = shot.is_some();
            if capture {
                #[cfg(debug_assertions)]
                {
                    if args.iter().any(|a| a == "--benchmark") {
                        tauri::async_runtime::block_on(metrics::sample(
                            startup.elapsed().as_millis(),
                        ))?;
                    }
                    metrics::check_history()?;
                    let report = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("target/transfer-check.txt");
                    let result = tauri::async_runtime::block_on(smoke::exercise());
                    std::fs::write(
                        report,
                        format!("embedded={} {result:?}", cfg!(feature = "custom-protocol")),
                    )?;
                    result?;
                }
                #[cfg(windows)]
                win.set_always_on_bottom(true)?;
            } else {
                std::fs::create_dir_all(&folder)?;
                recover(&db)?;
            }
            let rate = db.query_row("SELECT rate FROM prefs", [], |r| r.get::<_, u64>(0))?;
            let s = App::new(db, folder, rate, shot)?;
            app.manage(s.clone());
            appearance::prepare(&win, &s);
            if !capture {
                s.db.lock().unwrap().execute(
                    "INSERT OR REPLACE INTO browser_info VALUES('folder',?)",
                    [s.folder.to_string_lossy().as_ref()],
                )?;
                if !isolated {
                    *s.native_status.lock().unwrap() = registration::install(&dir.join("hosts"))
                        .unwrap_or_else(|_| "Registration unavailable".into());
                }
                s.windows.attach(app.handle().clone());
                tauri::async_runtime::spawn(confirmation::watch(app.handle().clone(), s.clone()));
                #[cfg(debug_assertions)]
                if args
                    .get(1)
                    .is_some_and(|v| v == "--test-confirmation-windows")
                {
                    let desktop = app.handle().clone();
                    let state = s.clone();
                    tauri::async_runtime::spawn(async move {
                        let result = smoke::confirmation_windows(&desktop, &state).await;
                        desktop.exit(if result.is_ok() { 0 } else { 1 });
                    });
                }
                tauri::async_runtime::spawn(run(s));
                if !isolated {
                    let menu = tauri::menu::MenuBuilder::new(app)
                        .text("show", "Open Hyper")
                        .text("quit", "Quit")
                        .build()?;
                    let icon = tauri::include_image!("icons/32x32.png");
                    let tray = tauri::tray::TrayIconBuilder::new()
                        .icon(icon)
                        .menu(&menu)
                        .on_menu_event(|a, e| {
                            if e.id() == "quit" {
                                windows::save_all(a);
                                a.exit(0)
                            } else if let Some(w) = a.get_webview_window("main") {
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        })
                        .build(app);
                    if tray.is_ok() {
                        let w = win.clone();
                        win.on_window_event(move |e| {
                            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                                api.prevent_close();
                                let _ = w.hide();
                            }
                        });
                    }
                }
            }
            win.show()?;
            if !capture {
                win.set_focus()?
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Hyper startup")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(s) = app.try_state::<Shared>() {
                    let _ = confirmation::shutdown(&s.db.lock().unwrap());
                }
            }
        });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue() {
        let mut db = database(":memory:".into()).unwrap();
        assert!(enqueue(&mut db, "file:///x", 0, "Main", false).is_err());
        enqueue(&mut db, "https://example.org/a.zip", 42, "Main", false).unwrap();
        let j = jobs(&db).unwrap().pop().unwrap();
        assert_eq!((j.name.as_str(), j.at), ("a.zip", 42));
    }
}
