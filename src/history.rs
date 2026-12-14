use super::*;

const PAGE: usize = 50;
#[derive(Default)]
pub(super) struct Cache {
    rows: HashMap<i64, (i64, Value)>,
    labels: std::collections::BTreeMap<i64, (i64, String, String)>,
}

impl Cache {
    // Keep searchable text only in process memory. The full row cache stays small.
    fn label(&mut self, db: &Connection, id: i64, rev: i64) -> R<&(i64, String, String)> {
        if self.labels.get(&id).map(|v| v.0) != Some(rev) {
            let job = read(db, id)?;
            let queue = job.queue;
            let label = format!("{} {queue}", job.name).to_lowercase();
            // Evict the oldest id so a full sequential scan keeps recent labels warm.
            if self.labels.len() >= 65_536 && !self.labels.contains_key(&id) {
                self.labels.pop_first();
            }
            self.labels.insert(id, (rev, label, queue));
        }
        Ok(&self.labels[&id])
    }

    fn get(&mut self, db: &Connection, s: &App, id: i64, rev: i64) -> R<&Value> {
        if self.rows.get(&id).map(|v| v.0) != Some(rev) {
            let j = read(db, id)?;
            if self.rows.len() >= 512 {
                self.rows.clear();
            }
            let row = display(s, &j);
            self.rows.insert(id, (rev, row));
        }
        Ok(&self.rows[&id].1)
    }
}

pub(super) fn display(s: &App, j: &Job) -> Value {
    let site = reqwest::Url::parse(&j.url)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    let resumable = if !j.digest.is_empty() || matches!(j.status.as_str(), "Cancelled" | "Deleted")
    {
        None
    } else if j.restart_required {
        Some(false)
    } else if !j.tag.is_empty() && !j.resource.is_empty() {
        Some(true)
    } else {
        None
    };
    json!({
        "id": j.id, "url": site, "name": j.name, "queue": j.queue,
        "status": j.status, "at": j.at, "done": j.done, "size": j.size,
        "directory": j.directory.as_ref().unwrap_or(&s.folder), "resumable": resumable
    })
}

fn category(state: &str, due: u64, time: u64) -> usize {
    match state {
        "Downloading" | "Pausing" | "Finalizing" => 1,
        "Queued" if due > time => 2,
        "Paused" | "Held" => 3,
        "Complete" => 4,
        "Failed" => 5,
        "Queued" => 6,
        _ => 7,
    }
}

pub(super) fn page(s: &Shared, arg: Value) -> R<Value> {
    let time = now();
    let query = arg["query"].as_str().unwrap_or("").to_lowercase();
    let tab = arg["tab"].as_u64().unwrap_or(0).min(6) as usize;
    let mut page = arg["page"].as_u64().unwrap_or(0) as usize;
    let mut counts = [0usize; 8];
    let mut queues = std::collections::BTreeSet::new();
    let mut list = Vec::new();
    let folder;
    let categories;
    let total;
    {
        let mut cache = s.cache.lock().unwrap();
        let db = s.reader.as_ref().unwrap_or(&s.db).lock().unwrap();
        let tx = db.unchecked_transaction()?;
        folder = management::default_folder(&tx)?.unwrap_or_else(|| s.folder.clone());
        categories = category::folders(&tx)?;
        let mut q =
            tx.prepare_cached("SELECT state,due>?1,count(*) FROM jobs GROUP BY state,due>?1")?;
        let mut rows = q.query([time])?;
        while let Some(row) = rows.next()? {
            let n: usize = row.get(2)?;
            counts[0] += n;
            counts[category(&row.get::<_, String>(0)?, row.get::<_, u64>(1)?, 0)] += n;
        }
        let mut q = tx.prepare_cached("SELECT id,rev FROM jobs WHERE state NOT IN ('Complete','Deleted','Cancelled','Cancelling','Removing','Finalizing')")?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            queues.insert(cache.label(&tx, row.get(0)?, row.get(1)?)?.2.clone());
        }
        let filter = [
            "1",
            "state IN ('Downloading','Pausing','Finalizing')",
            "state='Queued' AND due>?1",
            "state IN ('Paused','Held')",
            "state='Complete'",
            "state='Failed'",
            "state='Queued' AND due<=?1",
        ][tab];
        let sql = format!("SELECT id,rev FROM jobs WHERE ?1 IS NOT NULL AND {filter} ORDER BY id");
        if query.is_empty() {
            total = counts[tab];
            page = page.min(total.saturating_sub(1) / PAGE);
            let mut q = tx.prepare_cached(&format!("{sql} LIMIT ?2 OFFSET ?3"))?;
            let mut rows = q.query([time, PAGE as u64, (page * PAGE) as u64])?;
            while let Some(row) = rows.next()? {
                list.push(cache.get(&tx, s, row.get(0)?, row.get(1)?)?.clone());
            }
        } else {
            let mut q = tx.prepare_cached(&sql)?;
            let mut rows = q.query([time])?;
            let mut hits = vec![];
            while let Some(row) = rows.next()? {
                let (id, rev) = (row.get(0)?, row.get(1)?);
                if cache.label(&tx, id, rev)?.1.contains(&query) {
                    hits.push((id, rev));
                }
            }
            total = hits.len();
            page = page.min(total.saturating_sub(1) / PAGE);
            for (id, rev) in hits.into_iter().skip(page * PAGE).take(PAGE) {
                list.push(cache.get(&tx, s, id, rev)?.clone());
            }
        }
    }
    let telemetry = progress(s);
    for j in &mut list {
        let id = j["id"].to_string();
        if j["status"] == "Downloading" && !telemetry["bytes"][&id].is_null() {
            j["done"] = telemetry["bytes"][&id].clone();
        }
    }
    let mut settings = json!(s.config.lock().unwrap().0);
    settings["categories"] = json!(categories);
    Ok(json!({
        "page":page,"pages":total.div_ceil(PAGE),"total":total,"counts":counts,"queues":queues,
        "nativeStatus": s.native_status.lock().unwrap().clone(),
        "settings": settings,
        "speeds": telemetry["speeds"], "jobs": list, "rate": s.rate.get(),
        "shot": s.shot.is_some(), "folder": folder
    }))
}

fn progress(s: &Shared) -> Value {
    let mut speeds = serde_json::Map::new();
    let mut bytes = serde_json::Map::new();
    for (id, weak) in s.active.lock().unwrap().iter() {
        if let Some(w) = weak.upgrade() {
            speeds.insert(id.to_string(), json!(w.meter.speed()));
            bytes.insert(id.to_string(), json!(w.bytes.load(Relaxed)));
        }
    }
    json!({"speeds":speeds,"bytes":bytes})
}

#[derive(Default)]
pub(super) struct Watch {
    epoch: i64,
    due: Option<u64>,
    previous: Value,
}

impl Watch {
    pub fn notify(&mut self, s: &Shared) -> R<()> {
        let channel = s.events.lock().unwrap().clone();
        if channel.is_none() && !s.windows.subscribed() {
            return Ok(());
        }
        let time = now();
        let (epoch,due) = s.db.lock().unwrap().query_row(
            "SELECT epoch,(SELECT min(due) FROM jobs WHERE state='Queued' AND due>?) FROM changes_ui",
            [time], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,Option<u64>>(1)?)))?;
        s.windows.notify(s, epoch != self.epoch);
        let Some(channel) = channel else {
            return Ok(());
        };
        if epoch != self.epoch || self.due != due {
            channel.send(json!({"refresh":true}))?;
            self.epoch = epoch;
            self.due = due;
        }
        let next = progress(s);
        if self.previous != next {
            channel.send(next.clone())?;
            self.previous = next;
        }
        Ok(())
    }
}
