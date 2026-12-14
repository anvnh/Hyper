//! Native progress windows own only a subscription, never a worker.
use super::*;
use rusqlite::OptionalExtension;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize},
    OnceLock,
};
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub show: bool,
    pub always_on_top: bool,
    pub close_on_complete: bool,
    pub remember_bounds: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            show: true,
            always_on_top: false,
            close_on_complete: false,
            remember_bounds: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Bounds {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
}

fn save_bounds(win: &WebviewWindow, s: &Shared, id: i64) -> R<()> {
    if !s.config.lock().unwrap().0.progress.remember_bounds
        || win.is_minimized()?
        || win.is_maximized()?
    {
        return Ok(());
    }
    let pos = win.outer_position()?;
    let size = win.inner_size()?.to_logical::<f64>(win.scale_factor()?);
    let bounds = serde_json::to_string(&Bounds {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
    })?;
    s.db.lock().unwrap().execute(
        "INSERT INTO transfer_options(job,bounds) SELECT id,?2 FROM jobs WHERE id=?1
         ON CONFLICT(job) DO UPDATE SET bounds=excluded.bounds",
        rusqlite::params![id, bounds],
    )?;
    Ok(())
}

pub(super) fn save_all(app: &AppHandle) {
    let s = app.state::<Shared>();
    for win in app.webview_windows().values() {
        if let Some(id) = job_id(win) {
            let _ = save_bounds(win, &s, id);
        }
    }
}

fn label(id: i64) -> String {
    format!("progress-{id}")
}
pub(super) fn job_id(win: &WebviewWindow) -> Option<i64> {
    win.label().strip_prefix("progress-")?.parse().ok()
}

struct Subscription {
    channel: tauri::ipc::Channel<Value>,
    page: AtomicUsize,
    dirty: AtomicBool,
    feed: Mutex<progress::Feed>,
    title: Mutex<String>,
}

#[derive(Default)]
struct Slot {
    subscription: Option<Arc<Subscription>>,
    // Manually reopening a completed file must not immediately close it.
    close_eligible: bool,
}

#[derive(Default)]
pub(super) struct Windows {
    pub(super) handle: OnceLock<AppHandle>,
    slots: Mutex<HashMap<i64, Slot>>,
}

impl Windows {
    pub fn attach(&self, handle: AppHandle) {
        let _ = self.handle.set(handle);
    }

    pub fn subscribe(&self, id: i64, events: tauri::ipc::Channel<Value>) -> R<()> {
        let mut slots = self.slots.lock().unwrap();
        let slot = slots
            .get_mut(&id)
            .ok_or_else(|| anyhow::anyhow!("Window closed"))?;
        slot.subscription = Some(Arc::new(Subscription {
            channel: events,
            page: 0.into(),
            dirty: true.into(),
            feed: Mutex::default(),
            title: Mutex::default(),
        }));
        Ok(())
    }

    pub fn subscribed(&self) -> bool {
        !self.slots.lock().unwrap().is_empty()
    }

    pub fn invalidate(&self, id: i64) {
        let slots = self.slots.lock().unwrap();
        if let Some(sub) = slots.get(&id).and_then(|v| v.subscription.as_ref()) {
            sub.dirty.store(true, Relaxed);
        }
    }

    pub fn page(&self, id: i64, page: usize) {
        let slots = self.slots.lock().unwrap();
        if let Some(sub) = slots.get(&id).and_then(|v| v.subscription.as_ref()) {
            sub.page.store(page, Relaxed);
            sub.dirty.store(true, Relaxed);
        }
    }

    pub fn pin(&self, pin: bool) {
        if let Some(app) = self.handle.get() {
            for win in app
                .webview_windows()
                .values()
                .filter(|w| job_id(w).is_some())
            {
                let _ = win.set_always_on_top(pin);
            }
        }
    }

    pub fn notify(&self, s: &Shared, refresh: bool) {
        let Some(app) = self.handle.get() else { return };
        let subscriptions: Vec<_> = self
            .slots
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(&id, v)| Some((id, v.close_eligible, v.subscription.clone()?)))
            .collect();
        for (id, close, sub) in subscriptions {
            let dirty = sub.dirty.swap(false, Relaxed);
            let result = {
                let mut feed = sub.feed.lock().unwrap();
                if !refresh && !dirty && feed.idle() {
                    continue;
                }
                feed.sample(s, id, sub.page.load(Relaxed))
            };
            let frame = match result {
                Ok(Some(frame)) => frame,
                Ok(None) => continue,
                Err(_) => {
                    sub.dirty.store(true, Relaxed);
                    continue;
                }
            };
            let Some(win) = app.get_webview_window(&label(id)) else {
                continue;
            };
            if frame.is_null()
                || (close
                    && frame["status"] == "Complete"
                    && s.config.lock().unwrap().0.progress.close_on_complete)
            {
                let _ = win.close();
                continue;
            }
            let title = title(&frame);
            let mut previous = sub.title.lock().unwrap();
            if *previous != title && win.set_title(&title).is_ok() {
                *previous = title;
            }
            drop(previous);
            if sub.channel.send(frame).is_err() {
                let mut slots = self.slots.lock().unwrap();
                if let Some(slot) = slots.get_mut(&id) {
                    if slot
                        .subscription
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &sub))
                    {
                        slot.subscription = None;
                    }
                }
            }
        }
    }
}

#[test]
fn title_progress() {
    for (done, size, state, expected) in [
        (76u64, 10000u64, "Downloading", "0.76%"),
        (1 << 40, 1 << 41, "Downloading", "50.00%"),
        (5, 5, "Finalizing", "99.99%"),
        (2, 0, "Downloading", "Downloading"),
        (5, 5, "Complete", "100%"),
    ] {
        assert!(title(&json!({"done":done,"size":size,"status":state})).starts_with(expected));
    }
}

fn title(frame: &Value) -> String {
    let name = frame["name"].as_str().unwrap_or("Download");
    let status = frame["status"].as_str().unwrap_or_default();
    let size = frame["size"].as_u64().unwrap_or_default();
    let done = frame["done"].as_u64().unwrap_or_default();
    let prefix = if status == "Complete" {
        "100%".into()
    } else if size > 0 {
        let units =
            ((u128::from(done) * 10000 + u128::from(size) / 2) / u128::from(size)).min(9999);
        format!("{}.{:02}%", units / 100, units % 100)
    } else {
        status.split(' ').next().unwrap_or_default().to_owned()
    };
    format!("{prefix} · {name} — Hyper")
}

pub(super) fn started(s: &Shared, id: i64) {
    if s.windows.handle.get().is_none() {
        return;
    }
    let state = s.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if open(&state, id, true).is_err() {
            eprintln!("Unable to open download progress window");
        }
    });
}

// Both the scheduler and the list call this off the UI thread. Reserve the
// label before building, but release the mutex before any Tauri calls.
pub(super) fn open(s: &Shared, id: i64, automatic: bool) -> R<()> {
    let desk = &s.windows;
    let app = desk
        .handle
        .get()
        .ok_or_else(|| anyhow::anyhow!("Desktop unavailable"))?;
    let name = label(id);
    if let Some(win) = app.get_webview_window(&name) {
        if !automatic {
            win.unminimize()?;
            win.show()?;
            win.set_focus()?;
        }
        return Ok(());
    }
    let prefs = s.config.lock().unwrap().0.progress;
    let (complete, bounds) = {
        let db = s.db.lock().unwrap();
        let complete: bool =
            db.query_row("SELECT state='Complete' FROM jobs WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        let bounds = if prefs.remember_bounds {
            db.query_row(
                "SELECT bounds FROM transfer_options WHERE job=? AND bounds IS NOT NULL",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| serde_json::from_str::<Bounds>(&v).ok())
        } else {
            None
        };
        (complete, bounds)
    };
    if automatic && complete && prefs.close_on_complete {
        return Ok(());
    }
    let offset = {
        let mut slots = desk.slots.lock().unwrap();
        if slots.contains_key(&id) {
            return Ok(());
        }
        let offset = slots.len() % 7;
        slots.insert(
            id,
            Slot {
                subscription: None,
                close_eligible: !complete,
            },
        );
        offset
    };
    let (width, height) = bounds
        .as_ref()
        .map_or((580., 660.), |b| (b.width, b.height));
    let result = builder(app, s, &name, "frontend/progress.html")
        .title("Download progress — Hyper")
        .visible(false)
        .focused(!automatic)
        .inner_size(width, height)
        .min_inner_size(440., 360.)
        .prevent_overflow()
        .center()
        .always_on_top(prefs.always_on_top)
        .build();
    let win = match result {
        Ok(win) => win,
        Err(e) => {
            desk.slots.lock().unwrap().remove(&id);
            return Err(e.into());
        }
    };
    let handle = app.clone();
    win.on_window_event(move |event| {
        let state = handle.state::<Shared>();
        match event {
            WindowEvent::CloseRequested { .. } => {
                if let Some(win) = handle.get_webview_window(&label(id)) {
                    let _ = save_bounds(&win, &state, id);
                }
            }
            WindowEvent::Destroyed => {
                state.windows.slots.lock().unwrap().remove(&id);
            }
            _ => {}
        }
    });
    let _ = win.set_icon(tauri::include_image!("icons/128x128.png"));
    if let (Ok(position), Ok(size), Ok(monitors)) = (
        win.outer_position(),
        win.outer_size(),
        win.available_monitors(),
    ) {
        let shift = offset as i32 * 26;
        let (x, y) = bounds.map_or((position.x + shift, position.y + shift), |b| (b.x, b.y));
        if let Some(area) = monitors.iter().map(|m| m.work_area()).find(|a| {
            x >= a.position.x
                && y >= a.position.y
                && x < a.position.x + a.size.width as i32
                && y < a.position.y + a.size.height as i32
        }) {
            let x = x.min(area.position.x + area.size.width.saturating_sub(size.width) as i32);
            let y = y.min(area.position.y + area.size.height.saturating_sub(size.height) as i32);
            let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
    appearance::prepare(&win, s);
    win.show()?;
    if !automatic {
        win.set_focus()?;
    }
    Ok(())
}

pub(super) fn builder<'a>(
    app: &'a AppHandle,
    s: &Shared,
    label: &str,
    page: &str,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()));
    // Sharing WebView2 arguments allows renderer reuse for all Hyper pages.
    #[cfg(windows)]
    let builder = match app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .and_then(|w| w.additional_browser_args.as_deref())
    {
        Some(args) => builder.additional_browser_args(args),
        None => builder,
    };
    let theme = s.config.lock().unwrap().0.theme;
    builder
        .theme(theme.native())
        .background_color(appearance::background(
            theme,
            app.get_webview_window("main").as_ref(),
        ))
}
