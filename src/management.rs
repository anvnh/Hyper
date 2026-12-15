use super::*;
use anyhow::{ensure, Context};
use rusqlite::OptionalExtension;
use std::{fs, path::Path};

pub fn default_folder(db: &Connection) -> R<Option<PathBuf>> {
    let path: Option<String> = db
        .query_row("SELECT path FROM destination WHERE id=1", [], |r| r.get(0))
        .optional()?;
    Ok(path.map(PathBuf::from))
}

pub fn directory_path(input: &str) -> R<PathBuf> {
    let path = PathBuf::from(input.trim());
    ensure!(path.is_absolute(), "Choose an absolute destination folder");
    let mut probe = Some(path.as_path());
    while let Some(cur) = probe {
        match fs::metadata(cur) {
            Ok(meta) => {
                ensure!(
                    meta.is_dir(),
                    if cur == path {
                        "The destination must be a folder"
                    } else {
                        "Cannot create the download folder"
                    }
                );
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => probe = cur.parent(),
            Err(e) => return Err(e).context("Cannot create the download folder"),
        }
    }
    Ok(path)
}

pub fn ensure_directory(path: &Path) -> R<()> {
    fs::create_dir_all(path).context("Cannot create the download folder")?;
    ensure!(path.is_dir(), "The destination must be a folder");
    Ok(())
}

pub fn directory(input: &str) -> R<PathBuf> {
    let path = directory_path(input)?;
    ensure_directory(&path)?;
    Ok(path)
}

pub fn queue(raw: &str) -> R<&str> {
    let name = raw.trim();
    ensure!(
        (1..=128).contains(&name.len()) && !name.chars().any(char::is_control),
        "Enter a queue name of up to 128 bytes"
    );
    Ok(name)
}

pub fn filename(raw: &str) -> R<String> {
    let name = raw.trim().trim_end_matches([' ', '.']);
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.chars().count() == 4
        && stem.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'));
    ensure!(
        !name.is_empty()
            && !reserved
            && !name.to_ascii_lowercase().starts_with(".hyper-")
            && !name.to_ascii_lowercase().starts_with(".brook-")
            && !name.chars().any(|c| c.is_control()
                || r#"<>:"/\|?*"#.contains(c)
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        "Choose a valid file name without folders or reserved characters"
    );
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
    if quoted {
        return None;
    }
    fields.push(current);
    let mut fallback = None;
    for field in fields.into_iter().skip(1) {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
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
                } else {
                    None
                };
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
        (Some(stem), Some(ext)) => {
            format!("{} ({n}).{}", stem.to_string_lossy(), ext.to_string_lossy())
        }
        _ => format!("{name} ({n})"),
    }
}

impl Job {
    pub fn folder<'a>(&'a self, default: &'a Path) -> &'a Path {
        self.directory.as_deref().unwrap_or(default)
    }

    pub fn partial(&self, default: &Path) -> PathBuf {
        let key = if self.partial_key.len() == 32
            && self.partial_key.bytes().all(|b| b.is_ascii_hexdigit())
        {
            self.partial_key.clone()
        } else {
            self.id.to_string()
        };
        self.folder(default).join(format!(".hyper-{key}.part"))
    }

    pub fn destination(&self, default: &Path) -> R<PathBuf> {
        let folder = self.folder(default);
        ensure!(
            Path::new(&self.name).file_name() == Some(self.name.as_ref()),
            "Invalid file name"
        );
        Ok(folder.join(&self.name))
    }
}

fn cleanup(db: &Connection, root: &Path, mut job: Job) -> R<()> {
    if !matches!(job.status.as_str(), "Cancelling" | "Removing") {
        return Ok(());
    }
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
    for job in selected(db, "WHERE state IN ('Cancelling','Removing')")? {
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

pub fn joined(s: &App, id: i64, outcome: R<()>) -> R<Option<completion::Event>> {
    let db = s.db.lock().unwrap();
    // Consume this claim once. No scan of old jobs can generate a desktop event.
    if s.active.lock().unwrap().remove(&id).is_none() {
        return Ok(None);
    }
    if let Some(job) = db
        .query_row("SELECT data FROM jobs WHERE id=?", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        let mut job = vault::decode(&db, &job)?;
        if outcome.is_ok() && completion::verified(&job) {
            return Ok(Some(completion::Event::Completed(id, job.name)));
        }
        if matches!(
            job.status.as_str(),
            "Downloading" | "Pausing" | "Finalizing"
        ) {
            if let Err(e) = outcome {
                job.status = format!("Failed · {e:#}");
                save(&db, &job)?;
                return Ok(Some(completion::Event::Failed(id, job.name)));
            }
        }
        if job.status == "Pausing" {
            finish_pause(&db, &mut job)?;
        } else {
            finish_cleanup(&db, &s.folder, job)?;
        }
    }
    Ok(None)
}

pub fn stop(s: &App, id: i64, remove: bool) -> R<()> {
    let db = s.db.lock().unwrap();
    let mut job = read(&db, id)?;
    ensure!(
        job.status != "Finalizing",
        "Wait for the file to finish saving"
    );
    if matches!(job.status.as_str(), "Complete" | "Deleted" | "Cancelled") {
        if remove {
            db.execute("DELETE FROM jobs WHERE id=?", [id])?;
        }
        return Ok(());
    }
    if job.status != "Removing" {
        job.status = if remove { "Removing" } else { "Cancelling" }.into();
        save(&db, &job)?;
    }
    let active = s.active.lock().unwrap();
    if let Some(entry) = active.get(&id) {
        if let Some(worker) = entry.upgrade() {
            worker.cancel.cancel();
        }
        return Ok(());
    }
    drop(active);
    finish_cleanup(&db, &s.folder, job)
}

#[cfg(windows)]
fn remove_verified(file: &fs::File, _: &Path, _: &fs::Metadata) -> R<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // The exclusive handle and disposition buffer stay valid through this call.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn remove_verified(_file: &fs::File, path: &Path, verified: &fs::Metadata) -> R<()> {
    use rustix::fs::{openat, renameat_with, unlinkat, AtFlags, Mode, OFlags, RenameFlags, CWD};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // Linux unlink takes a name. Isolate it first and never auto-clean a replacement.
    let dir = tempfile::Builder::new()
        .prefix(".hyper-delete-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(path.parent().unwrap())?
        .keep();
    let name = path.file_name().unwrap();
    let result = (|| -> R<()> {
        let parent = fs::File::open(&dir)?;
        renameat_with(CWD, path, &parent, name, RenameFlags::NOREPLACE)?;
        let checked = (|| -> R<()> {
            let fd = openat(
                &parent,
                name,
                OFlags::PATH | OFlags::NOFOLLOW,
                Mode::empty(),
            )?;
            let current = fs::File::from(fd).metadata()?;
            ensure!(
                current.is_file()
                    && current.dev() == verified.dev()
                    && current.ino() == verified.ino()
                    && current.len() == verified.len()
                    && current.modified()? == verified.modified()?,
                "The file changed during deletion"
            );
            unlinkat(&parent, name, AtFlags::empty())?;
            Ok(())
        })();
        if checked.is_err() {
            renameat_with(&parent, name, CWD, path, RenameFlags::NOREPLACE)
                .with_context(|| format!("File preserved at {}", dir.join(name).display()))?;
        }
        checked
    })();
    let _ = fs::remove_dir(dir);
    result
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn replacement_after_hash_is_restored() -> R<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("download");
    fs::write(&path, b"first")?;
    let file = fs::File::open(&path)?;
    let verified = file.metadata()?;
    fs::rename(&path, dir.path().join("original"))?;
    fs::write(&path, b"other")?;
    ensure!(remove_verified(&file, &path, &verified).is_err());
    ensure!(fs::read(&path)? == b"other");
    Ok(())
}

pub fn delete(s: &App, id: i64, confirmed: bool) -> R<()> {
    ensure!(confirmed, "Confirm file deletion first");
    let mut job = read(&s.db.lock().unwrap(), id)?;
    ensure!(
        job.status == "Complete",
        "Only completed files can be deleted"
    );
    ensure!(
        !job.digest.is_empty(),
        "No saved checksum. Check the file and delete it manually."
    );
    let path = completed_file(s, &job)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::{
            Foundation::GENERIC_READ,
            Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT},
        };
        options
            .access_mode(GENERIC_READ | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    let mut file = options.open(&path)?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.len() == job.size,
        "The saved file has changed"
    );
    let actual = publish::hash(&mut file, 0, job.size, None)?;
    ensure!(
        actual == job.digest,
        "The file has changed since download. It was not deleted."
    );
    let db = s.db.lock().unwrap();
    ensure!(
        read(&db, id)?.status == "Complete",
        "Download is no longer available"
    );
    remove_verified(&file, &path, &info)?;
    drop(file);
    job.status = "Deleted".into();
    save(&db, &job)
}

#[derive(Debug, PartialEq)]
pub enum External {
    Open(PathBuf),
    Copy(String),
}

pub fn external(s: &App, id: i64, op: &str) -> R<External> {
    let job = read(&s.db.lock().unwrap(), id).context("Download no longer available")?;
    match op {
        "copy" => Ok(External::Copy(job.url)),
        "folder" => {
            let dir = job.folder(&s.folder);
            ensure!(dir.is_dir(), "Destination folder is unavailable");
            Ok(External::Open(dir.into()))
        }
        "open" => completed_file(s, &job).map(External::Open),
        _ => anyhow::bail!("Unknown action"),
    }
}

pub fn completed_file(s: &App, job: &Job) -> R<PathBuf> {
    ensure!(
        job.status == "Complete",
        "Only completed files can be opened"
    );
    let file = job.destination(&s.folder)?;
    let info = fs::symlink_metadata(&file)
        .context("File unavailable. It may have been moved or deleted.")?;
    ensure!(
        info.is_file() && info.len() == job.size,
        "The saved file has changed"
    );
    Ok(file)
}
