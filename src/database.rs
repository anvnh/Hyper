use super::*;

pub(super) fn recover(db: &Connection) -> R<()> {
    for mut job in jobs(db)? {
        if matches!(job.status.as_str(), "Downloading" | "Finalizing") {
            job.status = "Queued".into();
            save(db, &job)?;
        }
    }
    Ok(())
}

pub(super) fn jobs(db: &Connection) -> R<Vec<Job>> {
    let mut q = db.prepare("SELECT data FROM jobs ORDER BY id")?;
    let mut out = vec![];
    for row in q.query_map([], |r| r.get::<_, String>(0))? {
        out.push(serde_json::from_str(&row?)?);
    }
    Ok(out)
}

pub(super) fn save(db: &Connection, j: &Job) -> R<()> {
    let n = db.execute(
        "UPDATE jobs SET data=?1 WHERE id=?2",
        rusqlite::params![serde_json::to_string(j)?, j.id],
    )?;
    anyhow::ensure!(n == 1, "Missing download record");
    Ok(())
}

pub(super) fn valid(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

pub(super) fn enqueue(
    db: &mut Connection,
    url: &str,
    at: u64,
    queue: &str,
    review: bool,
) -> R<()> {
    anyhow::ensure!(valid(url), "Enter an HTTP or HTTPS link");
    let tx = db.transaction()?;
    tx.execute("INSERT INTO jobs(data) VALUES('')", [])?;
    let id = tx.last_insert_rowid();
    let raw = reqwest::Url::parse(url)?;
    let name: String = raw.path_segments()
        .and_then(|mut x| x.next_back())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._- ".contains(*c))
        .take(130)
        .collect();
    let name = name.trim_matches([' ', '.']);
    let job = Job {
        id,
        url: url.into(),
        name: format!("{}-{}", id, if name.is_empty() { "download" } else { name }),
        status: if review { "Review" } else { "Queued" }.into(),
        at,
        queue: queue.into(),
        ..Default::default()
    };
    save(&tx, &job)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn database(path: PathBuf) -> R<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS segments(
             job INTEGER NOT NULL, start INTEGER NOT NULL, end INTEGER NOT NULL,
             digest TEXT, PRIMARY KEY(job,start)
         );
         CREATE TABLE IF NOT EXISTS engine(id INTEGER PRIMARY KEY,data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY AUTOINCREMENT,data TEXT);
         CREATE TABLE IF NOT EXISTS prefs(rate INTEGER);
         INSERT INTO prefs SELECT 0 WHERE NOT EXISTS(SELECT 1 FROM prefs);",
    )?;
    Ok(db)
}

pub(super) fn read(db: &Connection, id: i64) -> R<Job> {
    let data: String = db.query_row("SELECT data FROM jobs WHERE id=?", [id], |row| row.get(0))?;
    Ok(serde_json::from_str(&data)?)
}

impl App {
    pub(super) fn update(&self, id: i64, target: &str) -> R<()> {
        let db = self.db.lock().unwrap();
        let mut job = read(&db, id)?;
        let allowed = match target {
            "Queued" => matches!(job.status.as_str(), "Review" | "Paused" | "Held")
                || job.status.starts_with("Failed"),
            "Paused" | "Held" => matches!(job.status.as_str(), "Downloading" | "Queued"),
            "Release" => job.status == "Held",
            _ => target.starts_with("Failed")
                && matches!(job.status.as_str(), "Downloading" | "Finalizing"),
        };
        if !allowed {
            return Ok(());
        }
        if target == "Queued" {
            job.at = 0;
        }
        job.status = if target == "Release" { "Queued" } else { target }.into();
        save(&db, &job)?;
        if matches!(target, "Paused" | "Held") {
            if let Some(w) = self.active.lock().unwrap().get(&id).and_then(|w| w.upgrade()) {
                w.cancel.cancel();
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn checkpoint(&self, job: &Job) -> R<()> {
        let db = self.db.lock().unwrap();
        let current = read(&db, job.id)?;
        let expected = if job.status == "Complete" { "Finalizing" } else { "Downloading" };
        anyhow::ensure!(current.status == expected, "Job no longer active");
        save(&db, job)
    }
}
