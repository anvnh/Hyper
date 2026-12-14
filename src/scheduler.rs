use super::*;
use tokio::task::JoinSet;

// The database lock serializes claims with pause and queue operations.
// A registry entry remains until the scheduler has joined its task.
struct Claim {
    id: i64,
    worker: Arc<Worker>,
    started: Option<std::time::Instant>,
}

fn claim(s: &Shared, client: reqwest::Client) -> R<Option<Claim>> {
    let db = s.db.lock().unwrap();
    let mut q = db.prepare_cached(
        "SELECT id FROM jobs WHERE state='Queued' AND due<=? ORDER BY id LIMIT 64",
    )?;
    let ids = q
        .query_map([now()], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for id in ids {
        let mut job = read(&db, id)?;
        if job.status != "Queued"
            || job.at > now()
            || s.active.lock().unwrap().contains_key(&job.id)
        {
            continue;
        }
        let limit = progress::limit(&db, id)?;
        job.status = "Downloading".into();
        save(&db, &job)?;
        let worker = s.start(&job, client);
        worker.limit.set(limit);
        // A recovered checkpoint or pending publication has no reliable start time.
        let started = (job.done == 0 && job.digest.is_empty() && job.resource.is_empty())
            .then(std::time::Instant::now);
        return Ok(Some(Claim {
            id: job.id,
            worker,
            started,
        }));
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
            Err(e) if w.cancel.is_cancelled() && e.is::<engine::Stopped>() => return Ok(()),
            Err(e) if w.cancel.is_cancelled() => return Err(e),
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
    let mut watch = history::Watch::default();
    let mut tasks = JoinSet::new();
    let mut ids = HashMap::new();
    loop {
        let (cfg, client, _) = s.config.lock().unwrap().clone();
        while tasks.len() < cfg.concurrent {
            match claim(&s, client.clone()) {
                Ok(Some(Claim {
                    id,
                    worker,
                    started,
                })) => {
                    let task = tasks.spawn(async move {
                        let result = download(worker, id, cfg).await;
                        (result, started.map(|t| t.elapsed()))
                    });
                    ids.insert(task.id(), id);
                    if cfg.progress.show {
                        windows::started(&s, id);
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    eprintln!("Queue read failed: {e}");
                    break;
                }
            }
        }
        if watch.notify(&s).is_err() {
            eprintln!("History notification unavailable");
        }
        tokio::select! {
            result = tasks.join_next_with_id(), if !tasks.is_empty() => {
                let (task, (outcome, elapsed)) = match result.unwrap() {
                    Ok(pair) => pair,
                    Err(e) => (e.id(), (Err(e.into()), None)),
                };
                if let Some(id) = ids.remove(&task) {
                    match management::joined(&s, id, outcome) {
                        Ok(Some(event)) => completion::dispatch(&s, event, elapsed),
                        Ok(None) => {}
                        Err(e) => eprintln!("Job cleanup failed for {id}: {e}"),
                    }
                }
            }
            _ = s.wake.notified() => {}
            // Timed jobs and native messaging can enqueue outside this process.
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
    }
}
