use super::*;

#[tauri::command]
pub(crate) async fn choose_directory() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new().pick_folder().await.map(|p| p.path().to_owned())
}

#[tauri::command]
pub(crate) async fn action(s: State<'_, Shared>, op: String, arg: Value) -> Result<Value, String> {
    let state = s.inner().clone();
    tauri::async_runtime::spawn_blocking(move || handle(&state, &op, arg))
        .await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))
}

fn ids(arg: &Value) -> R<Vec<i64>> {
    if let Some(id) = arg.as_i64() { return Ok(vec![id]); }
    Ok(serde_json::from_value(arg.clone())?)
}

pub(super) fn handle(s: &Shared, op: &str, arg: Value) -> R<Value> {
    match op {
        "add" => {
            let path = arg["directory"].as_str().unwrap_or("").trim();
            let directory = if path.is_empty() { None } else { Some(management::directory(path)?) };
            enqueue_to(
                &mut s.db.lock().unwrap(),
                arg["url"].as_str().unwrap_or("").trim(),
                arg["at"].as_u64().unwrap_or(0),
                arg["queue"].as_str().unwrap_or("Main"),
                false, arg["name"].as_str().unwrap_or(""), directory,
            )?;
            s.wake.notify_one();
        }
        "hold" | "release" => {
            let snapshot = jobs(&s.db.lock().unwrap())?;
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
                        anyhow::ensure!(read(&s.db.lock().unwrap(), id)?.status.starts_with("Failed"),
                            "Only failed downloads can be retried");
                        s.update(id, "Queued")?;
                    }
                    _ => s.update(id, "Queued")?,
                }
            }
        }
        "delete" => management::delete(s, arg["id"].as_i64().unwrap_or_default(), arg["confirmed"] == true)?,
        "open" | "folder" | "copy" => {
            let effect = management::external(s, arg.as_i64().unwrap_or_default(), op)?;
            match effect {
                management::External::Open(path) => open::that_detached(path)?,
                management::External::Copy(url) => {
                    static CLIP: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
                    let mut clip = CLIP.lock().unwrap();
                    if clip.is_none() { *clip = Some(arboard::Clipboard::new()?); }
                    clip.as_mut().unwrap().set_text(url)?;
                }
            }
        }
        "settings" => {
            let folder = arg["directory"].as_str().map(management::directory).transpose()?;
            let cfg = serde_json::from_value::<Settings>(arg)?.validate()?;
            let client = cfg.client()?;
            {
                let mut db = s.db.lock().unwrap();
                let tx = db.transaction()?;
                cfg.save(&tx)?;
                if let Some(path) = folder {
                    tx.execute("INSERT OR REPLACE INTO destination(id,path) VALUES(1,?)", [path.to_string_lossy().as_ref()])?;
                }
                tx.commit()?;
            }
            *s.config.lock().unwrap() = (cfg, client);
            s.wake.notify_one();
        }
        "rate" => {
            let n = arg.as_u64().unwrap_or(0).min(10_000_000);
            s.db.lock().unwrap().execute("UPDATE prefs SET rate=?", [n])?;
            s.rate.store(n, Relaxed);
        }
        "clip" => {
            let text = arboard::Clipboard::new()?.get_text()?;
            return Ok(json!(if valid(text.trim()) { text.trim() } else { "" }));
        }
        "shot" => {
            use base64::Engine;
            if let Some(path) = &s.shot {
                let bytes = base64::engine::general_purpose::STANDARD.decode(arg.as_str().unwrap_or(""))?;
                std::fs::write(path, bytes)?;
                std::process::exit(0)
            }
        }
        "list" => {}
        _ => anyhow::bail!("Unknown action"),
    }
    let (mut list, folder) = {
        let db = s.db.lock().unwrap();
        (jobs(&db)?, management::default_folder(&db)?.unwrap_or_else(|| s.folder.clone()))
    };
    let mut speeds = serde_json::Map::new();
    {
        let active = s.active.lock().unwrap();
        for job in &mut list {
            job.directory.get_or_insert_with(|| s.folder.clone());
            if job.status == "Downloading" {
                if let Some(w) = active.get(&job.id).and_then(|weak| weak.upgrade()) {
                    job.done = w.bytes.load(Relaxed);
                    speeds.insert(job.id.to_string(), json!(w.meter.speed()));
                }
            }
        }
    }
    Ok(json!({
        "settings": s.config.lock().unwrap().0,
        "speeds": speeds,
        "jobs": list,
        "rate": s.rate.load(Relaxed),
        "shot": s.shot.is_some(),
        "folder": folder
    }))
}

pub(super) fn native(mut db: Connection) -> R<()> {
    use std::io::{Read, Write};
    let mut input = std::io::stdin().lock();
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_ne_bytes(len);
    anyhow::ensure!(n <= 65536, "Native message too large");
    let mut data = vec![0; n as usize];
    input.read_exact(&mut data)?;
    let msg: Value = serde_json::from_slice(&data)?;
    enqueue(&mut db, msg["url"].as_str().unwrap_or(""), 0, "Browser", true)?;
    let reply = br#"{"ok":true}"#;
    let mut out = std::io::stdout().lock();
    out.write_all(&(reply.len() as u32).to_ne_bytes())?;
    out.write_all(reply)?;
    Ok(())
}
