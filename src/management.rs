use super::*;
use anyhow::{ensure, Context};
use rusqlite::OptionalExtension;
use std::{fs, path::Path};

pub fn default_folder(db: &Connection) -> R<Option<PathBuf>> {
    let path: Option<String> = db.query_row("SELECT path FROM destination WHERE id=1", [], |r| r.get(0)).optional()?;
    Ok(path.map(PathBuf::from))
}

pub fn directory(input: &str) -> R<PathBuf> {
    let path = PathBuf::from(input.trim());
    ensure!(path.is_absolute(), "Choose an absolute destination folder");
    fs::create_dir_all(&path).context("Cannot create the download folder")?;
    ensure!(path.is_dir(), "The destination must be a folder");
    Ok(path)
}

pub fn filename(raw: &str) -> R<String> {
    let name = raw.trim().trim_end_matches([' ', '.']);
    let stem = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit();
    ensure!(!name.is_empty() && !reserved && !name.to_ascii_lowercase().starts_with(".hyper-")
        && !name.to_ascii_lowercase().starts_with(".brook-")
        && !name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c)
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        "Choose a valid file name without folders or reserved characters");
    ensure!(name.len() <= 245, "Choose a shorter file name");
    Ok(name.into())
}

pub fn disposition(header: &str) -> Option<String> {
    let mut fields = Vec::new();
    let (mut quoted, mut escape) = (false, false);
    let mut current = String::new();
    for ch in header.chars() {
        if escape {
            current.push(ch);
            escape = false;
        } else if ch == '\\' && quoted {
            escape = true;
        } else if ch == '"' {
            quoted = !quoted;
        } else if ch == ';' && !quoted {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if quoted { return None; }
    fields.push(current);
    let mut fallback = None;
    for field in fields.into_iter().skip(1) {
        let Some((key, value)) = field.split_once('=') else { continue };
        let value = value.trim();
        if key.trim().eq_ignore_ascii_case("filename*") {
            let mut parts = value.splitn(3, '\'');
            let charset = parts.next().unwrap_or("");
            let _ = parts.next();
            if let Some(encoded) = parts.next() {
                let bytes = percent_encoding::percent_decode_str(encoded);
                let decoded = if charset.eq_ignore_ascii_case("utf-8") {
                    bytes.decode_utf8().ok().map(|s| s.into_owned())
                } else if charset.eq_ignore_ascii_case("iso-8859-1") {
                    Some(bytes.map(char::from).collect())
                } else { None };
                if let Some(name) = decoded.and_then(|n| filename(&n).ok()) {
                    return Some(name);
                }
            }
        } else if key.trim().eq_ignore_ascii_case("filename") {
            fallback = filename(value).ok();
        }
    }
    fallback
}

pub fn collision(name: &str, n: u32) -> String {
    let path = Path::new(name);
    match (path.file_stem(), path.extension()) {
        (Some(stem), Some(ext)) => format!("{} ({n}).{}", stem.to_string_lossy(), ext.to_string_lossy()),
        _ => format!("{name} ({n})"),
    }
}

impl Job {
    pub fn folder<'a>(&'a self, default: &'a Path) -> &'a Path {
        self.directory.as_deref().unwrap_or(default)
    }

    pub fn partial(&self, default: &Path) -> PathBuf {
        let key = if self.partial_key.len() == 32 && self.partial_key.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.partial_key.clone()
        } else {
            self.id.to_string()
        };
        self.folder(default).join(format!(".hyper-{key}.part"))
    }

    pub fn destination(&self, default: &Path) -> R<PathBuf> {
        let folder = self.folder(default);
        ensure!(Path::new(&self.name).file_name() == Some(self.name.as_ref()), "Invalid file name");
        Ok(folder.join(&self.name))
    }
}

fn cleanup(db: &Connection, root: &Path, mut job: Job) -> R<()> {
    if !matches!(job.status.as_str(), "Cancelling" | "Removing") { return Ok(()); }
    let tx = db.unchecked_transaction()?;
    let partial = job.partial(root);
    if !job.partial_key.is_empty() || job.done > 0 || job.size > 0 {
        match fs::remove_file(&partial) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("Could not remove the partial file"),
        }
    }
    tx.execute("DELETE FROM segments WHERE job=?", [job.id])?;
    if job.status == "Removing" {
        tx.execute("DELETE FROM jobs WHERE id=?", [job.id])?;
    } else {
        job.done = 0;
        job.digest.clear();
        job.status = "Cancelled".into();
        job.meta = bridge::Metadata::default();
        save(&tx, &job)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn recover_cleanup(db: &Connection, root: &Path) -> R<()> {
    for job in selected(db,"WHERE state IN ('Cancelling','Removing')")? {
        if matches!(job.status.as_str(), "Cancelling" | "Removing") {
            finish_cleanup(db, root, job)?;
        }
    }
    Ok(())
}

fn finish_cleanup(db: &Connection, root: &Path, mut job: Job) -> R<()> {
    if let Err(e) = cleanup(db, root, job.clone()) {
        job.status = format!("Failed · {e:#}");
        save(db, &job)?;
    }
    Ok(())
}

pub fn joined(s: &App, id: i64, outcome: R<()>) -> R<()> {
    let db = s.db.lock().unwrap();
    s.active.lock().unwrap().remove(&id);
    if let Some(job) = db
        .query_row("SELECT data FROM jobs WHERE id=?", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        let mut job = vault::decode(&db, &job)?;
        if matches!(
            job.status.as_str(),
            "Downloading" | "Pausing" | "Finalizing"
        ) {
            if let Err(e) = outcome {
                job.status = format!("Failed · {e:#}");
                return save(&db, &job);
            }
        }
        if job.status == "Pausing" {
            finish_pause(&db, &mut job)?;
        } else {
            finish_cleanup(&db, &s.folder, job)?;
        }
    }
    Ok(())
}

pub fn stop(s: &App, id: i64, remove: bool) -> R<()> {
    let db = s.db.lock().unwrap();
    let mut job = read(&db, id)?;
    ensure!(job.status != "Finalizing", "Wait for the file to finish saving");
    if matches!(job.status.as_str(), "Complete" | "Deleted" | "Cancelled") {
        if remove { db.execute("DELETE FROM jobs WHERE id=?", [id])?; }
        return Ok(());
    }
    if job.status != "Removing" {
        job.status = if remove { "Removing" } else { "Cancelling" }.into();
        save(&db, &job)?;
    }
    let active = s.active.lock().unwrap();
    if let Some(entry) = active.get(&id) {
        if let Some(worker) = entry.upgrade() { worker.cancel.cancel(); }
        return Ok(());
    }
    drop(active);
    finish_cleanup(&db, &s.folder, job)
}

pub fn delete(s: &App, id: i64, confirmed: bool) -> R<()> {
    ensure!(confirmed, "Confirm file deletion first");
    let mut job = read(&s.db.lock().unwrap(), id)?;
    ensure!(job.status == "Complete", "Only completed files can be deleted");
    let path = job.destination(&s.folder)?;
    let info = fs::symlink_metadata(&path)?;
    ensure!(info.is_file() && info.len() == job.size, "The saved file has changed");
    if !job.digest.is_empty() {
        let actual = publish::file_digest(&path, job.size)?;
        ensure!(actual == job.digest, "The file has changed since download. It was not deleted.");
    }
    let db = s.db.lock().unwrap();
    ensure!(read(&db, id)?.status == "Complete", "Download is no longer available");
    fs::remove_file(path).context("Could not delete the downloaded file")?;
    job.status = "Deleted".into();
    save(&db, &job)
}

#[derive(Debug, PartialEq)]
pub enum External {
    Open(PathBuf),
    Copy(String),
}

pub fn external(s: &App, id: i64, op: &str) -> R<External> {
    let job = read(&s.db.lock().unwrap(), id)?;
    match op {
        "copy" => Ok(External::Copy(job.url)),
        "folder" => {
            let dir = job.folder(&s.folder);
            ensure!(dir.is_dir(), "Destination folder is unavailable");
            Ok(External::Open(dir.into()))
        }
        "open" => {
            ensure!(job.status == "Complete", "Only completed files can be opened");
            let file = job.destination(&s.folder)?;
            ensure!(fs::symlink_metadata(&file)?.is_file(), "File is no longer available");
            Ok(External::Open(file))
        }
        _ => anyhow::bail!("Unknown action"),
    }
}
