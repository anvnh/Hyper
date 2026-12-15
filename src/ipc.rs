use super::*;

pub(super) fn copy_text(text: String) -> R<()> {
    static CLIP: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    let mut clip = CLIP.lock().unwrap();
    if clip.is_none() {
        *clip = Some(arboard::Clipboard::new()?);
    }
    clip.as_mut().unwrap().set_text(text)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn choose_directory() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .pick_folder()
        .await
        .map(|p| p.path().to_owned())
}

#[tauri::command]
pub(crate) fn subscribe_appearance(
    window: tauri::WebviewWindow,
    s: State<'_, Shared>,
    events: tauri::ipc::Channel<Value>,
) -> Result<(), String> {
    s.appearance
        .register(&s, window.label(), events)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn action(
    window: tauri::WebviewWindow,
    s: State<'_, Shared>,
    op: String,
    arg: Value,
) -> Result<Value, String> {
    if window.label() == "settings" {
        let state = s.inner().clone();
        return tauri::async_runtime::spawn_blocking(move || match op.as_str() {
            "preferences" => settings::snapshot(&state, &window),
            "settings" => settings::apply_snapshot(&state, arg),
            "repository" => {
                open::that_detached("https://github.com/anvnh/Hyper")?;
                Ok(Value::Null)
            }
            "close" => {
                window.destroy()?;
                Ok(Value::Null)
            }
            _ => anyhow::bail!("Unavailable in this window"),
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"));
    }
    if let Some(id) = completion::window_id(window.label()) {
        let state = s.inner().clone();
        return tauri::async_runtime::spawn_blocking(move || {
            completion::action(&state, &window, id, &op, arg)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string());
    }
    if let Some(id) = confirmation::window_id(window.label()) {
        let state = s.inner().clone();
        if op == "metadata" {
            return confirmation::metadata(&state, id)
                .await
                .map_err(|e| e.to_string());
        }
        return tauri::async_runtime::spawn_blocking(move || match op.as_str() {
            "preview" => confirmation::preview(&state, id),
            "copyUrl" => confirmation::copy_url(&state, id).map(|_| Value::Null),
            "decide" => confirmation::decide(&state, id, arg).map(|_| Value::Null),
            _ => anyhow::bail!("Unavailable in this window"),
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string());
    }
    if window.label() != "main" {
        let id = windows::job_id(&window).ok_or("Unknown progress window")?;
        let allowed = match op.as_str() {
            "pause" | "resume" | "retry" | "cancel" | "folder" | "open" => arg.as_i64() == Some(id),
            "limit" | "segmentPage" => arg["id"].as_i64() == Some(id),
            _ => false,
        };
        if !allowed {
            return Err("Unavailable in this window".into());
        }
    }
    let state = s.inner().clone();
    tauri::async_runtime::spawn_blocking(move || handle(&state, &op, arg))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn ids(arg: &Value) -> R<Vec<i64>> {
    if let Some(id) = arg.as_i64() {
        return Ok(vec![id]);
    }
    Ok(serde_json::from_value(arg.clone())?)
}

pub(super) fn handle(s: &Shared, op: &str, arg: Value) -> R<Value> {
    match op {
        "progress" => windows::open(
            s,
            arg.as_i64()
                .ok_or_else(|| anyhow::anyhow!("Missing download"))?,
            false,
        )?,
        "limit" => progress::set_limit(
            s,
            arg["id"].as_i64().unwrap_or_default(),
            arg["kib"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("Enter a whole number of KiB/s"))?,
        )?,
        "segmentPage" => {
            s.windows.page(
                arg["id"].as_i64().unwrap_or_default(),
                arg["page"].as_u64().unwrap_or_default() as usize,
            );
            s.wake.notify_one();
        }
        "refresh" => bridge::refresh(s, arg)?,
        "previewBatch" => return batch::preview(s, arg),
        // Only a delivered reply can confirm rejection or commit.
        "addBatch" => {
            return Ok(match batch::add(s, arg) {
                Ok(count) => json!({"count": count}),
                Err(error) => json!({"error": format!("{error:#}")}),
            })
        }
        "pasteBatch" => {
            let text = arboard::Clipboard::new()?.get_text()?;
            batch::check_size(text.len())?;
            return Ok(json!(text));
        }
        "add" => {
            let path = arg["directory"].as_str().unwrap_or("").trim();
            let directory = if path.is_empty() {
                None
            } else {
                Some(management::directory(path)?)
            };
            enqueue_to(
                &mut s.db.lock().unwrap(),
                arg["url"].as_str().unwrap_or("").trim(),
                arg["at"].as_u64().unwrap_or(0),
                arg["queue"].as_str().unwrap_or("Main"),
                false,
                arg["name"].as_str().unwrap_or(""),
                directory,
            )?;
            s.wake.notify_one();
        }
        "hold" | "release" => {
            let snapshot = selected(
                &s.db.lock().unwrap(),
                "WHERE state IN ('Held','Queued','Downloading','Pausing')",
            )?;
            for job in snapshot {
                if Some(job.queue.as_str()) == arg.as_str() {
                    s.update(job.id, if op == "hold" { "Held" } else { "Release" })?;
                }
            }
        }
        "pause" | "resume" | "retry" | "cancel" | "remove" => {
            for id in ids(&arg)? {
                match op {
                    "cancel" | "remove" => management::stop(s, id, op == "remove")?,
                    "pause" => s.update(id, "Paused")?,
                    "retry" => {
                        anyhow::ensure!(
                            read(&s.db.lock().unwrap(), id)?
                                .status
                                .starts_with("Failed"),
                            "Only failed downloads can be retried"
                        );
                        s.update(id, "Queued")?;
                    }
                    _ => s.update(id, "Queued")?,
                }
            }
        }
        "delete" => management::delete(
            s,
            arg["id"].as_i64().unwrap_or_default(),
            arg["confirmed"] == true,
        )?,
        "open" | "folder" | "copy" => {
            let effect = management::external(s, arg.as_i64().unwrap_or_default(), op)?;
            match effect {
                management::External::Open(path) => open::that_detached(path)?,
                management::External::Copy(url) => {
                    copy_text(url)?;
                }
            }
        }
        "openSettings" => s.windows.settings(s)?,
        "settings" => return settings::apply(s, arg),
        "rate" => {
            let n = arg.as_u64().unwrap_or(0).min(10_000_000);
            let db = s.db.lock().unwrap();
            db.execute("UPDATE prefs SET rate=?", [n])?;
            s.config.lock().unwrap().2 += 1;
            s.rate.set(n);
        }
        "clip" => {
            let text = arboard::Clipboard::new()?.get_text()?;
            return Ok(json!(if valid(text.trim()) { text.trim() } else { "" }));
        }
        "shot" => {
            use base64::Engine;
            if let Some(path) = &s.shot {
                let bytes =
                    base64::engine::general_purpose::STANDARD.decode(arg.as_str().unwrap_or(""))?;
                std::fs::write(path, bytes)?;
                std::process::exit(0)
            }
        }
        "list" => return history::page(s, arg),
        _ => anyhow::bail!("Unknown action"),
    }
    Ok(Value::Null)
}

#[tauri::command]
pub(crate) fn subscribe_progress(
    window: tauri::WebviewWindow,
    s: State<'_, Shared>,
    events: tauri::ipc::Channel<Value>,
) -> Result<(), String> {
    let id = windows::job_id(&window).ok_or("Unknown progress window")?;
    s.windows.subscribe(id, events).map_err(|e| e.to_string())?;
    s.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) fn subscribe(
    window: tauri::WebviewWindow,
    s: State<'_, Shared>,
    events: tauri::ipc::Channel<Value>,
) {
    if window.label() != "main" {
        return;
    }
    *s.events.lock().unwrap() = Some(events);
    s.wake.notify_one();
}
