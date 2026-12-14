//! Session-only feedback for terminal worker transitions. No history replay.
use super::*;
use anyhow::ensure;
use std::collections::VecDeque;
use tauri::{WebviewWindow, WindowEvent};

#[derive(Debug, PartialEq)]
pub enum Event {
    Completed(i64, String),
    Failed(i64, String),
}

pub fn verified(job: &Job) -> bool {
    job.status == "Complete"
        && job.done == job.size
        && job.digest.len() == 64
        && job.digest.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn dispatch(s: &Shared, event: Event, elapsed: Option<Duration>) {
    let Some(app) = s.windows.handle.get() else {
        return;
    };
    let prefs = s.config.lock().unwrap().0.notifications;
    let (id, name, success, notify) = match event {
        Event::Completed(id, name) => (id, name, true, prefs.completed),
        Event::Failed(id, name) => (id, name, false, prefs.failed),
    };
    if notify {
        notifications::send(app.clone(), id, name, success);
    }
    if success && prefs.dialog {
        s.completions.lock().unwrap().enqueue(id, elapsed);
        pump(s);
    } else if success {
        finished(s, id, false);
    }
}

fn finished(s: &App, id: i64, shown: bool) {
    let auto_close = s.config.lock().unwrap().0.progress.close_on_complete;
    s.windows.completed(id, shown, auto_close);
}

pub fn clear_pending(s: &App) {
    let pending = s.completions.lock().unwrap().take_pending();
    for (id, _) in pending {
        finished(s, id, false);
    }
}

type Entry = (i64, Option<Duration>);

#[derive(Default)]
pub struct Queue {
    pending: VecDeque<Entry>,
    visible: [Option<Entry>; 3],
}

impl Queue {
    fn enqueue(&mut self, id: i64, elapsed: Option<Duration>) {
        if !self
            .visible
            .iter()
            .flatten()
            .chain(&self.pending)
            .any(|v| v.0 == id)
        {
            self.pending.push_back((id, elapsed));
        }
    }

    fn take_pending(&mut self) -> VecDeque<Entry> {
        std::mem::take(&mut self.pending)
    }

    fn reserve(&mut self) -> Option<(usize, i64)> {
        let index = self.visible.iter().position(Option::is_none)?;
        let item = self.pending.pop_front()?;
        self.visible[index] = Some(item);
        Some((index, item.0))
    }

    fn release(&mut self, slot: usize, id: i64) {
        if self.visible[slot].is_some_and(|entry| entry.0 == id) {
            self.visible[slot] = None;
        }
    }
}

fn pump(s: &Shared) {
    loop {
        let Some((slot, id)) = s.completions.lock().unwrap().reserve() else {
            break;
        };
        let state = s.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if open(&state, slot, id).is_err() {
                finished(&state, id, false);
                state.completions.lock().unwrap().release(slot, id);
                pump(&state);
            }
        });
    }
}

fn open(s: &Shared, slot: usize, id: i64) -> R<()> {
    let app = s.windows.handle.get().unwrap();
    ensure!(s.config.lock().unwrap().0.notifications.dialog);
    let job = read(&s.db.lock().unwrap(), id)?;
    ensure!(verified(&job));
    let win = windows::builder(
        app,
        s,
        &format!("complete-{id}"),
        "frontend/completion.html",
    )
    .title("Download complete — Hyper")
    .visible(false)
    .focused(false)
    .inner_size(500., 404.)
    .min_inner_size(410., 310.)
    .prevent_overflow()
    .center()
    .build()?;
    let state = s.clone();
    win.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            state.completions.lock().unwrap().release(slot, id);
            pump(&state);
        }
    });
    let _ = win.set_icon(tauri::include_image!("icons/128x128.png"));
    if let Ok(mut pos) = win.outer_position() {
        pos.x += 28 * slot as i32;
        pos.y += 28 * slot as i32;
        let _ = win.set_position(pos);
    }
    appearance::prepare(&win, s);
    let enabled = s.config.lock().unwrap().0.notifications.dialog;
    let shown = enabled && win.show().is_ok();
    finished(s, id, shown);
    if !shown {
        win.destroy()?;
    }
    Ok(())
}

pub fn window_id(label: &str) -> Option<i64> {
    label.strip_prefix("complete-")?.parse().ok()
}

#[cfg(windows)]
fn select_file(path: &std::path::Path) -> R<()> {
    use ::windows::{
        core::HSTRING,
        Win32::{
            System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems},
        },
    };
    let path = HSTRING::from(path.as_os_str());
    // A full item ID with no child list selects the file in its parent.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let item = ILCreateFromPathW(&path);
        if item.is_null() {
            CoUninitialize();
            anyhow::bail!("Cannot select file");
        }
        let result = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        CoUninitialize();
        result?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn select_file(path: &std::path::Path) -> R<()> {
    let uri = reqwest::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Invalid path"))?;
    zbus::blocking::Connection::session()?.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowItems",
        &(vec![uri.as_str()], ""),
    )?;
    Ok(())
}

pub fn action(s: &Shared, win: &WebviewWindow, id: i64, op: &str, arg: Value) -> R<Value> {
    let elapsed = s
        .completions
        .lock()
        .unwrap()
        .visible
        .iter()
        .flatten()
        .find(|entry| entry.0 == id)
        .ok_or_else(|| anyhow::anyhow!("Window closed"))?
        .1;
    match op {
        "completion" => {
            let job = read(&s.db.lock().unwrap(), id)
                .map_err(|_| anyhow::anyhow!("Download no longer available"))?;
            ensure!(verified(&job), "Download no longer available");
            return Ok(json!({
                "name": job.name, "directory": job.folder(&s.folder), "size": job.size,
                "available": management::completed_file(s, &job).is_ok(),
                "seconds": elapsed.map(|d| d.as_secs_f64()),
            }));
        }
        "showDialog" => appearance::set_dialog(s, serde_json::from_value(arg)?)?,
        "folder" => {
            if let Ok(management::External::Open(path)) = management::external(s, id, "open") {
                if select_file(&path).is_ok() {
                    return Ok(Value::Null);
                }
            }
            return ipc::handle(s, "folder", json!(id));
        }
        "open" => return ipc::handle(s, op, json!(id)),
        "close" => win.close()?,
        _ => anyhow::bail!("Unavailable in this window"),
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_completions_are_unique_and_bounded() {
        let mut q = Queue::default();
        for id in 1..=6 {
            q.enqueue(id, None);
            q.enqueue(id, None);
        }
        for id in 1..=3 {
            assert_eq!(q.reserve(), Some((id as usize - 1, id)));
            q.enqueue(id, None);
        }
        assert_eq!(q.reserve(), None);
        assert_eq!(q.pending.len(), 3);
        q.release(1, 2);
        assert_eq!(q.reserve(), Some((1, 4)));
        q.release(1, 2);
        assert_eq!(q.reserve(), None);
        assert_eq!(q.take_pending(), [(5, None), (6, None)]);
        q.release(1, 4);
        assert_eq!(q.reserve(), None);
    }

    #[test]
    fn only_verified_publications_qualify() {
        let mut job = Job {
            digest: "a".repeat(64),
            size: 1,
            done: 1,
            ..Default::default()
        };
        for state in [
            "Downloading",
            "Finalizing",
            "Cancelled",
            "Failed",
            "Deleted",
            "Paused",
        ] {
            job.status = state.into();
            assert!(!verified(&job));
        }
        job.status = "Complete".into();
        assert!(verified(&job));
        job.done = 0;
        assert!(!verified(&job));
        job.done = 1;
        job.digest.clear();
        assert!(!verified(&job));
    }
}
