//! Each webview subscribes once, before its first visible render.
use super::*;
use settings::Theme;
use tauri::{ipc::Channel, webview::Color, WebviewWindow};

impl Theme {
    pub fn native(self) -> Option<tauri::Theme> {
        match self {
            Self::System => None,
            Self::Light => Some(tauri::Theme::Light),
            Self::Dark => Some(tauri::Theme::Dark),
        }
    }
}

pub fn background(theme: Theme, win: Option<&WebviewWindow>) -> Color {
    // Match --app while the webview loads its stylesheet.
    match theme.native().or_else(|| win.and_then(|w| w.theme().ok())) {
        Some(tauri::Theme::Dark) => Color(17, 25, 32, 255),
        _ => Color(247, 249, 250, 255),
    }
}

pub fn prepare(win: &WebviewWindow, s: &App) {
    let theme = s.config.lock().unwrap().0.theme;
    let _ = win.set_theme(theme.native());
    let _ = win.set_background_color(Some(background(theme, Some(win))));
}

#[derive(Default)]
pub struct Subscribers(Mutex<HashMap<String, Channel<Value>>>);

fn snapshot(s: &App) -> Value {
    let (cfg, _, revision) = &*s.config.lock().unwrap();
    json!({"theme": cfg.theme, "dialog": cfg.notifications.dialog, "revision": revision})
}

impl Subscribers {
    pub fn register(&self, s: &App, label: &str, events: Channel<Value>) -> tauri::Result<()> {
        let mut listeners = self.0.lock().unwrap();
        events.send(snapshot(s))?;
        listeners.insert(label.to_owned(), events);
        Ok(())
    }

    pub fn remove(&self, label: &str) {
        self.0.lock().unwrap().remove(label);
    }

    pub fn broadcast(&self, s: &App) {
        let mut listeners = self.0.lock().unwrap();
        let next = snapshot(s);
        listeners.retain(|_, listener| listener.send(next.clone()).is_ok());
    }
}

pub fn changed(s: &Shared) {
    if !s.config.lock().unwrap().0.notifications.dialog {
        completion::clear_pending(s);
    }
    s.appearance.broadcast(s);
    if let Some(app) = s.windows.handle.get() {
        for win in app.webview_windows().values() {
            prepare(win, s);
        }
    }
}

// Change just this flag, even if another window has edited other settings.
pub fn set_dialog(s: &Shared, enabled: bool) -> R<()> {
    {
        let db = s.db.lock().unwrap();
        let mut current = s.config.lock().unwrap();
        let mut next = current.0;
        next.notifications.dialog = enabled;
        next.save(&db)?;
        current.0 = next;
        current.2 += 1;
    }
    changed(s);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::ipc::InvokeResponseBody;

    #[test]
    fn old_settings_and_live_windows() -> R<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("old.sqlite");
        let db = database(file.clone())?;
        let legacy = json!({
            "connections": 3, "maximum": 9, "concurrent": 2, "retries": 1,
            "connect": 11, "read": 27, "backoff": 4, "confirmation_timeout": 120,
            "progress": {"closeOnComplete":true, "show":false}
        });
        db.execute("INSERT INTO engine VALUES(1,?)", [legacy.to_string()])?;
        let s = App::new(db, dir.path().into(), 0, None)?;
        let mut cfg = s.config.lock().unwrap().0;
        assert_eq!(cfg.theme, Theme::System);
        assert!(
            cfg.notifications.dialog && cfg.notifications.failed && !cfg.notifications.completed
        );
        assert!(cfg.progress.close_on_complete && !cfg.progress.show);
        assert_eq!(cfg.connections, 3);
        let subscribers =
            ["main", "confirm-1", "progress-2", "complete-3", "settings"].map(|label| {
                let (tx, rx) = std::sync::mpsc::channel();
                s.appearance
                    .register(
                        &s,
                        label,
                        Channel::new(move |body| {
                            let InvokeResponseBody::Json(data) = body else {
                                panic!()
                            };
                            tx.send(serde_json::from_str::<Value>(&data).unwrap())
                                .unwrap();
                            Ok(())
                        }),
                    )
                    .unwrap();
                assert_eq!(
                    rx.try_recv().unwrap(),
                    json!({"theme":"system","dialog":true,"revision":1})
                );
                rx
            });
        cfg.notifications.completed = true;
        cfg.notifications.failed = false;
        let mut revision = 1u64;
        for theme in [Theme::Dark, Theme::Light, Theme::System] {
            cfg.theme = theme;
            revision += 1;
            ipc::handle(&s, "settings", json!(cfg))?;
            for rx in &subscribers {
                assert_eq!(
                    rx.try_recv()?,
                    json!({"theme":theme,"dialog":true,"revision":revision})
                );
                assert!(rx.try_recv().is_err());
            }
            assert_eq!(Settings::load(&database(file.clone())?)?, cfg);
        }
        s.appearance.remove("progress-2");
        s.appearance.remove("settings");
        set_dialog(&s, false)?;
        assert!(subscribers[2].try_recv().is_err());
        assert!(subscribers[4].try_recv().is_err());
        assert_eq!(
            subscribers[0].try_recv()?,
            json!({"theme":"system","dialog":false,"revision":revision + 1})
        );
        drop(s);
        cfg.notifications.dialog = false;
        assert_eq!(Settings::load(&database(file)?)?, cfg);
        Ok(())
    }
}
