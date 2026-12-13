use super::*;

pub(super) fn recover(db: &Connection) -> R<()> {
    for mut job in selected(db, "WHERE state IN ('Downloading','Finalizing')")? {
        if matches!(job.status.as_str(), "Downloading" | "Finalizing") {
            job.status = "Queued".into();
            save(db, &job)?;
        }
    }
    Ok(())
}

#[cfg(any(debug_assertions,test))]
pub(super) fn jobs(db: &Connection) -> R<Vec<Job>> {
    selected(db, "")
}

pub(super) fn selected(db: &Connection, condition: &str) -> R<Vec<Job>> {
    let mut q = db.prepare_cached(&format!("SELECT data FROM jobs {condition} ORDER BY id"))?;
    let mut out = vec![];
    for row in q.query_map([], |r| r.get::<_, String>(0))? {
        out.push(vault::decode(db, &row?)?);
    }
    Ok(out)
}

pub(super) fn save(db: &Connection, j: &Job) -> R<()> {
    let n = db.execute(
        "UPDATE jobs SET data=?1,state=?3,due=?4,rev=rev+1 WHERE id=?2",
        rusqlite::params![vault::encode(db,j)?, j.id, if j.status.starts_with("Failed") {"Failed"} else {&j.status}, j.at],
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
    enqueue_to(db, url, at, queue, review, "", None)
}

pub(super) fn enqueue_to(
    db: &mut Connection, url: &str, at: u64, queue: &str, review: bool,
    rename: &str, directory: Option<PathBuf>,
) -> R<()> {
    let tx = db.transaction()?;
    insert(&tx, url, at, queue, review, rename, directory)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn insert(tx: &Connection, url:&str, at:u64, queue:&str, review:bool, rename:&str, directory:Option<PathBuf>) -> R<i64> {
    anyhow::ensure!(valid(url), "Enter an HTTP or HTTPS link");
    tx.execute("INSERT INTO jobs(data) VALUES('')", [])?;
    let id = tx.last_insert_rowid();
    let raw = reqwest::Url::parse(url)?;
    let directory = directory.or(management::default_folder(&tx)?);
    let custom_name = !rename.trim().is_empty();
    let name = if custom_name {
        management::filename(rename)?
    } else {
        let tail = raw.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
        management::filename(&percent_encoding::percent_decode_str(tail).decode_utf8_lossy())
            .unwrap_or_else(|_| "download".into())
    };
    let partial_key = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
    let job = Job {
        id,
        url: url.into(),
        name, directory, custom_name, partial_key,
        status: if review { "Review" } else { "Queued" }.into(),
        at,
        queue: queue.into(),
        ..Default::default()
    };
    save(tx, &job)?;
    Ok(id)
}

pub(super) fn database(path: PathBuf) -> R<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA synchronous=FULL;
         PRAGMA secure_delete=ON;
         CREATE TABLE IF NOT EXISTS browser_info(key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE IF NOT EXISTS handoffs(token TEXT PRIMARY KEY, job INTEGER UNIQUE, created INTEGER);
         CREATE TABLE IF NOT EXISTS segments(
             job INTEGER NOT NULL, start INTEGER NOT NULL, end INTEGER NOT NULL,
             digest TEXT, PRIMARY KEY(job,start)
         );
         CREATE TABLE IF NOT EXISTS destination(id INTEGER PRIMARY KEY, path TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS engine(id INTEGER PRIMARY KEY,data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY AUTOINCREMENT,data TEXT);
         CREATE TRIGGER IF NOT EXISTS remove_handoff AFTER DELETE ON jobs
             BEGIN DELETE FROM handoffs WHERE job=OLD.id; END;
         CREATE TABLE IF NOT EXISTS prefs(rate INTEGER);
         INSERT INTO prefs SELECT 0 WHERE NOT EXISTS(SELECT 1 FROM prefs);",
    )?;
    let tx = db.unchecked_transaction()?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('jobs') WHERE name='state')", [], |r| r.get::<_,bool>(0))? {
        tx.execute_batch("ALTER TABLE jobs ADD COLUMN state TEXT;
                          ALTER TABLE jobs ADD COLUMN due INTEGER;
                          ALTER TABLE jobs ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;")?;
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS transfer_options(
            job INTEGER PRIMARY KEY, kib INTEGER NOT NULL DEFAULT 0, bounds TEXT);
        CREATE TRIGGER IF NOT EXISTS remove_transfer_options AFTER DELETE ON jobs
            BEGIN DELETE FROM transfer_options WHERE job=OLD.id; END;
        CREATE INDEX IF NOT EXISTS job_schedule ON jobs(state,due);
        CREATE TABLE IF NOT EXISTS changes_ui(id INTEGER PRIMARY KEY,epoch INTEGER);
        INSERT OR IGNORE INTO changes_ui VALUES(1,0);
        CREATE TRIGGER IF NOT EXISTS job_change AFTER UPDATE ON jobs
        WHEN OLD.state IS NOT NEW.state OR OLD.due IS NOT NEW.due
        BEGIN UPDATE changes_ui SET epoch=epoch+1; END;
        CREATE TRIGGER IF NOT EXISTS job_remove AFTER DELETE ON jobs
        BEGIN UPDATE changes_ui SET epoch=epoch+1; END;")?;
    for job in selected(&tx,"WHERE state IS NULL")? {
        save(&tx,&job)?;
    }
    tx.commit()?;
    Ok(db)
}

pub(super) fn read(db: &Connection, id: i64) -> R<Job> {
    let data: String = db.query_row("SELECT data FROM jobs WHERE id=?", [id], |row| row.get(0))?;
    vault::decode(db,&data)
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
        let current: String = db.query_row("SELECT state FROM jobs WHERE id=?", [job.id], |r| r.get(0))?;
        let expected = if job.status == "Complete" { "Finalizing" } else { "Downloading" };
        anyhow::ensure!(current == expected, "Job no longer active");
        save(&db, job)
    }
}
