use super::*;

#[tauri::command]
pub(crate) fn action(s: State<Shared>, op: String, arg: Value) -> Result<Value, String> {
    handle(&s, &op, arg).map_err(|e| e.to_string())
}

fn handle(s: &Shared, op: &str, arg: Value) -> R<Value> {
    match op {
        "add" => {
            enqueue(
                &mut s.db.lock().unwrap(),
                arg["url"].as_str().unwrap_or("").trim(),
                arg["at"].as_u64().unwrap_or(0),
                arg["queue"].as_str().unwrap_or("Main"),
                false,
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
        "pause" | "resume" => {
            let id = arg.as_i64().ok_or_else(|| anyhow::anyhow!("Missing download ID"))?;
            s.update(id, if op == "pause" { "Paused" } else { "Queued" })?;
        }
        "settings" => {
            let cfg = serde_json::from_value::<Settings>(arg)?.validate()?;
            let client = cfg.client()?;
            cfg.save(&s.db.lock().unwrap())?;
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
    let mut list = jobs(&s.db.lock().unwrap())?;
    let mut speeds = serde_json::Map::new();
    {
        let active = s.active.lock().unwrap();
        for job in &mut list {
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
        "folder": s.folder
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
