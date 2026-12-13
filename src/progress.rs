//! Display-only, per-download snapshots. No URLs beyond the source origin.
use super::*;
use rusqlite::OptionalExtension;
use std::time::Instant;

const PAGE: usize = 48;

#[derive(Default)]
pub(super) struct Live {
    pub connections: Arc<AtomicU64>,
    // Only uncommitted streams need counters. Completed pieces live in SQLite.
    streams: Mutex<HashMap<u64, Arc<AtomicU64>>>,
}

impl Live {
    pub fn stream(&self, start: u64) -> Arc<AtomicU64> {
        let counter = Arc::new(AtomicU64::new(0));
        self.streams.lock().unwrap().insert(start, counter.clone());
        counter
    }

    pub fn committed(&self, start: u64) {
        self.streams.lock().unwrap().remove(&start);
    }

    pub fn reset(&self) {
        self.streams.lock().unwrap().clear();
    }
}

pub(super) fn limit(db: &Connection, id: i64) -> R<u64> {
    Ok(db
        .query_row("SELECT kib FROM transfer_options WHERE job=?", [id], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(0))
}

pub(super) fn set_limit(s: &Shared, id: i64, kib: u64) -> R<()> {
    anyhow::ensure!(
        kib <= 10_000_000,
        "Choose a limit from 0 to 10,000,000 KiB/s"
    );
    let db = s.db.lock().unwrap();
    let n = db.execute(
        "INSERT INTO transfer_options(job,kib) SELECT id,?2 FROM jobs WHERE id=?1
         ON CONFLICT(job) DO UPDATE SET kib=excluded.kib",
        rusqlite::params![id, kib],
    )?;
    anyhow::ensure!(n == 1, "Download no longer available");
    if let Some(w) = s.active.lock().unwrap().get(&id).and_then(|w| w.upgrade()) {
        w.limit.set(kib);
    }
    drop(db);
    s.windows.invalidate(id);
    s.wake.notify_one();
    Ok(())
}

#[derive(Default)]
pub(super) struct Feed {
    key: Option<(i64, u64, usize)>,
    base: Value,
    parts: Vec<(u64, u64, bool)>,
    plan: Option<(i64, usize)>,
    last: Option<Instant>,
}

impl Feed {
    pub fn idle(&self) -> bool {
        self.key.is_some() && self.base["status"] != "Downloading"
    }

    // A new revision invalidates only this job. Limit the map even for
    // multi-terabyte files. Never decrypt unrelated history or send digests.
    fn refresh(&mut self, db: &Connection, s: &Shared, id: i64, page: usize, rate: u64) -> R<()> {
        let job = read(db, id)?;
        let mut row = history::display(s, &job);
        // Plan replacement and state transitions bump changes_ui. Individual
        // checkpoints only change the row revision, so avoid repeated counts.
        let epoch: i64 = db.query_row("SELECT epoch FROM changes_ui", [], |r| r.get(0))?;
        let count = match self.plan {
            Some((saved, count)) if epoch == saved => count,
            _ => {
                let count =
                    db.query_row("SELECT count(*) FROM segments WHERE job=?", [id], |r| {
                        r.get(0)
                    })?;
                self.plan = Some((epoch, count));
                count
            }
        };
        let pages = count.div_ceil(PAGE);
        let page = page.min(pages.saturating_sub(1));
        let mut q = db.prepare_cached(
            "SELECT start,end-start,digest IS NOT NULL FROM segments
            WHERE job=?1 ORDER BY start LIMIT ?2 OFFSET ?3",
        )?;
        self.parts = q
            .query_map(rusqlite::params![id, PAGE, page * PAGE], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        row["limit"] = json!(rate);
        row["page"] = json!(page);
        row["pages"] = json!(pages);
        row["count"] = json!(count);
        row["resumable"] = if count > 0 && !job.tag.is_empty() && !job.resource.is_empty() {
            json!(true)
        } else if job.size > 0
            && matches!(job.status.as_str(), "Downloading" | "Paused" | "Held")
            && job.expected.is_none()
        {
            json!(false)
        } else {
            Value::Null
        };
        self.base = row;
        Ok(())
    }

    pub fn sample(&mut self, s: &Shared, id: i64, page: usize) -> R<Option<Value>> {
        let db = s.reader.as_ref().unwrap_or(&s.db).lock().unwrap();
        let tx = db.unchecked_transaction()?;
        let key = tx
            .query_row(
                "SELECT rev,coalesce(o.kib,0) FROM jobs j
             LEFT JOIN transfer_options o ON j.id=o.job WHERE j.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, page)),
            )
            .optional()?;
        let Some(key) = key else {
            return Ok(Some(Value::Null));
        };
        let changed = self.key != Some(key);
        if changed {
            self.refresh(&tx, s, id, page, key.1)?;
            self.key = Some(key);
        }
        drop(tx);
        drop(db);
        let running = self.base["status"] == "Downloading";
        if !changed
            && (!running
                || self
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(450)))
        {
            return Ok(None);
        }
        self.last = Some(Instant::now());
        let mut frame = self.base.clone();
        let worker = if running {
            s.active.lock().unwrap().get(&id).and_then(|w| w.upgrade())
        } else {
            None
        };
        frame["speed"] = json!(worker.as_ref().map_or(0.0, |w| w.meter.speed()));
        frame["connections"] = json!(worker
            .as_ref()
            .map_or(0, |w| w.live.connections.load(Relaxed)));
        if let Some(w) = &worker {
            frame["done"] = json!(w.bytes.load(Relaxed));
            if w.single.load(Relaxed) {
                frame["resumable"] = json!(false);
            }
        }
        let streams = worker.as_ref().map(|w| w.live.streams.lock().unwrap());
        let mut pieces = Vec::with_capacity(self.parts.len());
        for &(start, size, saved) in &self.parts {
            let current = streams.as_ref().and_then(|m| m.get(&start));
            let done = if saved {
                size
            } else {
                current.map_or(0, |n| n.load(Relaxed).min(size))
            };
            pieces.push(json!([done, size, saved]));
        }
        if pieces.is_empty() && streams.as_ref().is_some_and(|m| m.contains_key(&0)) {
            pieces.push(json!([frame["done"], frame["size"], false]));
            frame["count"] = json!(1);
        }
        frame["segments"] = Value::Array(pieces);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paged_pieces_and_persistent_preferences() -> R<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("window.sqlite");
        let mut db = database(file.clone())?;
        let mut old = json!(Settings::default());
        old.as_object_mut().unwrap().remove("progress");
        db.execute("INSERT INTO engine VALUES(1,?)", [old.to_string()])?;
        let mut settings = Settings::load(&db)?;
        assert!(settings.progress.show && settings.progress.remember_bounds);
        settings.progress.show = false;
        settings.progress.always_on_top = true;
        settings.progress.close_on_complete = true;
        settings.save(&db)?;
        enqueue(&mut db, "https://example.invalid/file", 0, "Main", false)?;
        let mut job = read(&db, 1)?;
        job.status = "Paused".into();
        job.tag = "\"version\"".into();
        job.resource = job.url.clone();
        job.size = (PAGE + 1) as u64;
        save(&db, &job)?;
        for i in 0..=PAGE {
            db.execute("INSERT INTO segments VALUES(1,?,?+1,NULL)", [i, i])?;
        }
        let state = App::new(db, dir.path().into(), 0, None)?;
        set_limit(&state, 1, 384)?;
        drop(state);
        let s = App::new(database(file)?, dir.path().into(), 0, None)?;
        assert_eq!(s.config.lock().unwrap().0, settings);
        let mut feed = Feed::default();
        let first = feed.sample(&s, 1, 0)?.unwrap();
        assert_eq!(first["limit"], 384);
        assert_eq!(first["segments"].as_array().unwrap().len(), PAGE);
        let last = feed.sample(&s, 1, 1)?.unwrap();
        assert_eq!(last["segments"].as_array().unwrap().len(), 1);
        assert_eq!(last["page"], 1);
        management::stop(&s, 1, true)?;
        assert!(feed.sample(&s, 1, 1)?.unwrap().is_null());
        assert_eq!(limit(&s.db.lock().unwrap(), 1)?, 0);
        Ok(())
    }
}
