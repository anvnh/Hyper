use super::*;
use tokio::task::JoinSet;

// The database lock serializes claims with pause and queue operations.
// A registry entry remains until the scheduler has joined its task.
fn claim(s: &Shared, client: reqwest::Client) -> R<Option<(i64, Arc<Worker>)>> {
    let db = s.db.lock().unwrap();
    for mut job in jobs(&db)? {
        if job.status != "Queued" || job.at > now()
            || s.active.lock().unwrap().contains_key(&job.id)
        {
            continue;
        }
        job.status = "Downloading".into();
        save(&db, &job)?;
        return Ok(Some((job.id, s.start(&job, client))));
    }
    Ok(None)
}

async fn download(w: Arc<Worker>, id: i64, cfg: Settings) -> R<()> {
    for attempt in 0..=cfg.retries {
        let job = read(&w.db.lock().unwrap(), id)?;
        if job.status != "Downloading" || w.cancel.is_cancelled() {
            return Ok(());
        }
        let width = (cfg.connections >> attempt).max(1);
        match engine::transfer(w.clone(), job, width).await {
            Ok(()) => return Ok(()),
            Err(_) if w.cancel.is_cancelled() => return Ok(()),
            Err(e) if attempt == cfg.retries || !network::retryable(&e) => return Err(e),
            Err(_) => {
                tokio::select! {
                    _ = w.cancel.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_secs(cfg.delay(attempt))) => {}
                }
            }
        }
    }
    Ok(())
}

pub(super) async fn run(s: Shared) {
    let mut tasks = JoinSet::new();
    let mut ids = HashMap::new();
    loop {
        let (cfg, client) = s.config.lock().unwrap().clone();
        while tasks.len() < cfg.concurrent {
            match claim(&s, client.clone()) {
                Ok(Some((id, worker))) => {
                    let task = tasks.spawn(download(worker, id, cfg));
                    ids.insert(task.id(), id);
                }
                Ok(None) => break,
                Err(e) => {
                    eprintln!("Queue read failed: {e}");
                    break;
                }
            }
        }
        tokio::select! {
            result = tasks.join_next_with_id(), if !tasks.is_empty() => {
                let (task, outcome) = match result.unwrap() {
                    Ok(pair) => pair,
                    Err(e) => (e.id(), Err(e.into())),
                };
                if let Some(id) = ids.remove(&task) {
                    if let Err(e) = outcome {
                        if let Err(db_error) = s.update(id, &format!("Failed · {e:#}")) {
                            eprintln!("Could not record failure for {id}: {db_error}");
                        }
                    }
                    if let Err(e) = management::joined(&s, id) {
                        eprintln!("Job cleanup failed for {id}: {e}");
                    }
                }
            }
            _ = s.wake.notified() => {}
            // Timed jobs and native messaging can enqueue outside this process.
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
    }
}
