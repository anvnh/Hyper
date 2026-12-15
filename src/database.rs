use super::*;

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub(super) enum PauseTarget {
    #[default]
    Paused,
    Held,
    Released,
}

// Called only after joining the transfer, or on startup with the desktop lock.
pub(super) fn finish_pause(db: &Connection, job: &mut Job) -> R<()> {
    job.status = match std::mem::take(&mut job.pause_target) {
        PauseTarget::Paused => "Paused",
        PauseTarget::Held => "Held",
        PauseTarget::Released => "Queued",
    }
    .into();
    save(db, job)
}

pub(super) fn recover(db: &Connection) -> R<()> {
    // A previous desktop session cannot answer pending browser requests.
    confirmation::shutdown(db)?;
    for mut job in selected(db, "WHERE state IN ('Downloading','Pausing','Finalizing')")? {
        if job.status == "Pausing" {
            finish_pause(db, &mut job)?;
        } else if matches!(job.status.as_str(), "Downloading" | "Finalizing") {
            job.status = "Queued".into();
            save(db, &job)?;
        }
    }
    Ok(())
}

#[cfg(any(debug_assertions, test))]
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
    let n = db
        .prepare_cached("UPDATE jobs SET data=?1,state=?3,due=?4,rev=rev+1 WHERE id=?2")?
        .execute(rusqlite::params![
            vault::encode(db, j)?,
            j.id,
            if j.status.starts_with("Failed") {
                "Failed"
            } else {
                &j.status
            },
            j.at
        ])?;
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

#[cfg(any(test, debug_assertions))]
pub(super) fn enqueue(db: &mut Connection, url: &str, at: u64, queue: &str, review: bool) -> R<()> {
    enqueue_to(db, url, at, queue, review, "", None)
}

pub(super) fn enqueue_to(
    db: &mut Connection,
    url: &str,
    at: u64,
    queue: &str,
    review: bool,
    rename: &str,
    directory: Option<PathBuf>,
) -> R<()> {
    let tx = db.transaction()?;
    insert(&tx, url, at, queue, review, rename, directory)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn insert(
    tx: &Connection,
    url: &str,
    at: u64,
    queue: &str,
    review: bool,
    rename: &str,
    directory: Option<PathBuf>,
) -> R<i64> {
    let mut job = prepare_job(url, rename)?;
    job.directory = match directory {
        Some(path) => Some(path),
        None => category::folders(tx)?
            .remove(&job.category)
            .or(management::default_folder(tx)?),
    };
    job.status = if review { "Review" } else { "Queued" }.into();
    job.at = at;
    job.queue = queue.into();
    insert_job(tx, job)
}

pub(super) fn prepare_job(url: &str, rename: &str) -> R<Job> {
    anyhow::ensure!(valid(url), "Enter an HTTP or HTTPS link");
    let raw = reqwest::Url::parse(url)?;
    let custom_name = !rename.trim().is_empty();
    let name = if custom_name {
        management::filename(rename)?
    } else {
        let tail = raw
            .path_segments()
            .and_then(|mut s| s.next_back())
            .unwrap_or("");
        management::filename(&percent_encoding::percent_decode_str(tail).decode_utf8_lossy())
            .unwrap_or_else(|_| "download".into())
    };
    Ok(Job {
        url: url.into(),
        category: category::detect(&name).into(),
        name,
        custom_name,
        ..Default::default()
    })
}

pub(super) fn insert_job(tx: &Connection, mut job: Job) -> R<i64> {
    tx.prepare_cached("INSERT INTO jobs(data) VALUES('')")?
        .execute([])?;
    job.id = tx.last_insert_rowid();
    job.partial_key = tx
        .prepare_cached("SELECT lower(hex(randomblob(16)))")?
        .query_row([], |row| row.get(0))?;
    save(tx, &job)?;
    Ok(job.id)
}

pub(super) fn database(path: PathBuf) -> R<Connection> {
    let mut db = Connection::open(path)?;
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
    // Simultaneous native hosts must wait for the previous migration before
    // reading the schema. A deferred WAL snapshot cannot always upgrade to a writer.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS confirmations(
            id INTEGER PRIMARY KEY AUTOINCREMENT, token TEXT NOT NULL UNIQUE,
            data TEXT NOT NULL, answer TEXT, expires INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS category_folders(
            category TEXT PRIMARY KEY, path TEXT NOT NULL);",
    )?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('segments') WHERE name='prefix_len')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute_batch(
            "ALTER TABLE segments ADD COLUMN prefix_len INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE segments ADD COLUMN prefix_digest TEXT;",
        )?;
    }
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('jobs') WHERE name='state')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute_batch(
            "ALTER TABLE jobs ADD COLUMN state TEXT;
                          ALTER TABLE jobs ADD COLUMN due INTEGER;
                          ALTER TABLE jobs ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS transfer_options(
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
        BEGIN UPDATE changes_ui SET epoch=epoch+1; END;",
    )?;
    for job in selected(&tx, "WHERE state IS NULL")? {
        save(&tx, &job)?;
    }
    tx.commit()?;
    Ok(db)
}

pub(super) fn read(db: &Connection, id: i64) -> R<Job> {
    let data: String = db.query_row("SELECT data FROM jobs WHERE id=?", [id], |row| row.get(0))?;
    vault::decode(db, &data)
}

// Only the owner of this range can advance it. Read the latest job inside
// the transaction so sibling checkpoints and a pending pause are preserved.
pub(super) fn checkpoint_range(
    db: &mut Connection,
    id: i64,
    start: u64,
    end: u64,
    previous: u64,
    length: u64,
    digest: &str,
) -> R<()> {
    let tx = db.transaction()?;
    let mut job = read(&tx, id)?;
    anyhow::ensure!(
        matches!(job.status.as_str(), "Downloading" | "Pausing"),
        engine::Stopped
    );
    anyhow::ensure!(
        start < end && end <= job.size && previous < length && length <= end - start,
        "Invalid checkpoint offset"
    );
    let complete = length == end - start;
    let changed = tx.execute(
        "UPDATE segments SET digest=?, prefix_len=?, prefix_digest=?
         WHERE job=? AND start=? AND end=? AND digest IS NULL AND prefix_len=?",
        rusqlite::params![
            complete.then_some(digest),
            if complete { 0 } else { length },
            (!complete).then_some(digest),
            id,
            start,
            end,
            previous,
        ],
    )?;
    anyhow::ensure!(changed == 1, "Checkpoint conflict");
    job.done += length - previous;
    anyhow::ensure!(job.done <= job.size, "Invalid checkpoint total");
    save(&tx, &job)?;
    tx.commit()?;
    Ok(())
}

impl App {
    pub(super) fn update(&self, id: i64, target: &str) -> R<()> {
        let db = self.db.lock().unwrap();
        let mut job = read(&db, id)?;
        if job.status == "Pausing" && job.pause_target != PauseTarget::Paused {
            match target {
                "Release" => job.pause_target = PauseTarget::Released,
                "Held" => job.pause_target = PauseTarget::Held,
                _ => return Ok(()),
            }
            return save(&db, &job);
        }
        let allowed = match target {
            "Queued" => {
                matches!(job.status.as_str(), "Review" | "Paused" | "Held")
                    || job.status.starts_with("Failed")
            }
            "Paused" | "Held" => matches!(job.status.as_str(), "Downloading" | "Queued"),
            "Release" => job.status == "Held",
            _ => false,
        };
        if !allowed {
            return Ok(());
        }
        if target == "Queued" {
            job.at = 0;
        }
        let stopping = job.status == "Downloading" && matches!(target, "Paused" | "Held");
        job.status = if stopping {
            job.pause_target = if target == "Held" {
                PauseTarget::Held
            } else {
                PauseTarget::Paused
            };
            "Pausing"
        } else if target == "Release" {
            "Queued"
        } else {
            target
        }
        .into();
        save(&db, &job)?;
        if stopping {
            if let Some(w) = self
                .active
                .lock()
                .unwrap()
                .get(&id)
                .and_then(|w| w.upgrade())
            {
                w.cancel.cancel();
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn checkpoint(&self, job: &Job) -> R<()> {
        let db = self.db.lock().unwrap();
        let current: String =
            db.query_row("SELECT state FROM jobs WHERE id=?", [job.id], |r| r.get(0))?;
        if current == "Pausing" {
            anyhow::bail!(engine::Stopped);
        }
        let expected = if job.status == "Complete" {
            "Finalizing"
        } else {
            "Downloading"
        };
        anyhow::ensure!(current == expected, "Job no longer active");
        save(&db, job)
    }
}
