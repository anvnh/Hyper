use super::*;
use anyhow::{bail, ensure};
use network::{get, Permit, Transient};
use reqwest::{header::*, Response};
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path};
use tokio::{
    io::{AsyncSeekExt, AsyncWriteExt},
    task::JoinSet,
    time::Instant,
};

#[derive(Debug)]
pub(super) struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stopped")
    }
}
impl std::error::Error for Stopped {}

#[derive(Clone, Default)]
struct Segment {
    start: u64,
    end: u64,
    digest: Option<String>,
    prefix_len: u64,
    prefix_digest: Option<String>,
    // Rebuilt from the verified file bytes, never deserialized from disk.
    hasher: Option<Box<Sha256>>,
}

impl Segment {
    // The caller has flushed and synced the file through pos.
    fn commit(&mut self, w: &Worker, id: i64, pos: u64, digest: &str) -> R<()> {
        let length = pos - self.start;
        if length != self.prefix_len {
            checkpoint_range(
                &mut w.db.lock().unwrap(),
                id,
                self.start,
                self.end,
                self.prefix_len,
                length,
                digest,
            )?;
            self.prefix_len = length;
        }
        Ok(())
    }
}

fn segment(left: u64) -> u64 {
    (left / 8).clamp(1 << 20, 16 << 20).min(left)
}

pub(super) fn strong(r: &Response) -> Option<&str> {
    let value = r.headers().get(ETAG)?.to_str().ok()?;
    let body = value.strip_prefix('"')?.strip_suffix('"')?;
    (r.headers().get_all(ETAG).iter().count() == 1
        && body.bytes().all(|b| b == 33 || (35..=126).contains(&b)))
    .then_some(value)
}

pub(super) fn check(r: &Response, start: u64, end: u64, size: u64) -> bool {
    let expected = format!("bytes {start}-{}/{size}", end - 1);
    r.status() == 206
        && end <= size
        && start < end
        && r.headers().get_all(CONTENT_RANGE).iter().count() == 1
        && r.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) == Some(&expected)
        && r.content_length().is_none_or(|n| n == end - start)
}

fn space(path: &Path, needed: u64) -> R<()> {
    let folder = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing destination"))?;
    let free = fs2::available_space(folder)
        .map_err(|_| anyhow::anyhow!("Cannot check available storage on this destination"))?;
    ensure!(
        free >= needed,
        "Insufficient disk space. Need {needed} bytes, {free} available"
    );
    Ok(())
}

fn active(db: &Connection, id: i64) -> R<bool> {
    Ok(db.query_row(
        "SELECT state='Downloading' FROM jobs WHERE id=?",
        [id],
        |row| row.get(0),
    )?)
}

// Bound the in-memory plan per transfer, including restored checkpoints.
const MAX_SEGMENTS: usize = 65_536;

fn plan(w: &Worker, j: &mut Job, path: &Path, width: usize, reuse: bool) -> R<Vec<Segment>> {
    let mut parts = vec![];
    if reuse && std::fs::metadata(path)?.len() == j.size {
        let db = w.db.lock().unwrap();
        let mut query = db.prepare(
            "SELECT start,end,digest,prefix_len,prefix_digest FROM segments WHERE job=? ORDER BY start",
        )?;
        for row in query.query_map([j.id], |row| {
            Ok(Segment {
                start: row.get(0)?,
                end: row.get(1)?,
                digest: row.get(2)?,
                prefix_len: row.get(3)?,
                prefix_digest: row.get(4)?,
                hasher: None,
            })
        })? {
            ensure!(
                parts.len() < MAX_SEGMENTS,
                "Too many saved download segments"
            );
            parts.push(row?);
        }
    }
    let mut cursor = 0;
    let consistent = parts.iter().all(|part| {
        let ok = part.start == cursor && part.start < part.end && part.end <= j.size;
        cursor = part.end;
        ok
    }) && cursor == j.size;
    j.done = 0;
    if !consistent {
        parts.clear();
        space(path, j.size)?;
        let mut start = 0;
        while start < j.size {
            ensure!(
                parts.len() < MAX_SEGMENTS,
                "File requires too many download segments"
            );
            ensure!(!w.cancel.is_cancelled(), Stopped);
            let left = j.size - start;
            let end = start + segment(left).min(left.div_ceil(width as u64).max(1 << 20));
            parts.push(Segment {
                start,
                end,
                ..Default::default()
            });
            start = end;
        }
    } else {
        let mut file = File::open(path)?;
        for part in &mut parts {
            ensure!(!w.cancel.is_cancelled(), Stopped);
            if let Some(expected) = &part.digest {
                part.prefix_len = 0;
                part.prefix_digest = None;
                let actual = publish::hash(&mut file, part.start, part.end, None)?;
                if expected == &actual {
                    j.done += part.end - part.start;
                } else {
                    part.digest = None;
                }
            } else {
                if part.prefix_len > 0 && part.prefix_len < part.end - part.start {
                    let mut hash = Sha256::new();
                    let actual = publish::hash(
                        &mut file,
                        part.start,
                        part.start + part.prefix_len,
                        Some(&mut hash),
                    )?;
                    if part.prefix_digest.as_ref() == Some(&actual) {
                        part.hasher = Some(Box::new(hash));
                        j.done += part.prefix_len;
                        continue;
                    }
                }
                part.prefix_len = 0;
                part.prefix_digest = None;
            }
        }
        // A pre-sized partial may contain sparse holes. Credit only verified ranges.
        space(path, j.size.saturating_sub(j.done))?;
    }
    {
        let mut db = w.db.lock().unwrap();
        let tx = db.transaction()?;
        ensure!(active(&tx, j.id)? && !w.cancel.is_cancelled(), Stopped);
        tx.execute("DELETE FROM segments WHERE job=?", [j.id])?;
        let mut insert = tx.prepare(
            "INSERT INTO segments(job,start,end,digest,prefix_len,prefix_digest) VALUES(?,?,?,?,?,?)",
        )?;
        for p in &parts {
            insert.execute(rusqlite::params![
                j.id,
                p.start,
                p.end,
                p.digest,
                p.prefix_len,
                p.prefix_digest
            ])?;
        }
        drop(insert);
        save(&tx, j)?;
        // Publish the resolved name and size once, not on every segment.
        tx.execute("UPDATE changes_ui SET epoch=epoch+1", [])?;
        tx.commit()?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .set_len(j.size)?;
    w.bytes.store(j.done, Relaxed);
    Ok(parts)
}

async fn flush(file: &mut tokio::fs::File, buffer: &mut Vec<u8>) -> R<()> {
    file.write_all(buffer).await?;
    #[cfg(any(debug_assertions, test))]
    metrics::WRITTEN.fetch_add(buffer.len() as u64, Relaxed);
    file.flush().await?;
    buffer.clear();
    Ok(())
}

async fn stream(
    w: &Worker,
    cancel: &CancellationToken,
    mut r: Response,
    permit: Permit,
    path: &Path,
    end: Option<u64>,
    mut range: Option<(i64, &mut Segment)>,
) -> R<(u64, String)> {
    let (start, prefix, mut hash) = match &mut range {
        Some((_, p)) => (
            p.start,
            p.prefix_len,
            p.hasher.take().map(|h| *h).unwrap_or_default(),
        ),
        None => (0, 0, Sha256::new()),
    };
    let mut pos = start + prefix;
    let mut file = tokio::fs::OpenOptions::new().write(true).open(path).await?;
    file.seek(std::io::SeekFrom::Start(pos)).await?;
    const BATCH: usize = 256 * 1024;
    let mut buffer = Vec::with_capacity(BATCH);
    let received = w.live.stream(start, prefix);
    let mut synced = Instant::now();
    let needs_eof = range.is_some() && r.content_length().is_none();
    let mut last_byte = None;

    // Only interrupt network and throttle waits. Always join queued writes,
    // including the last short buffer, before recording a reusable prefix.
    let stopped = 'body: loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled(), if end != Some(pos) || last_byte.is_some() => break true,
            data = r.chunk() => data.map_err(reqwest::Error::without_url)?,
        };
        let Some(chunk) = chunk else { break false };
        for data in chunk.chunks(32768) {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break 'body true,
                _ = network::pace(w, data.len()) => {}
            }
            pos = pos
                .checked_add(data.len() as u64)
                .ok_or_else(|| anyhow::anyhow!("Length overflow"))?;
            ensure!(end.is_none_or(|limit| pos <= limit), "Oversized response");
            buffer.extend_from_slice(data);
            // Without a Content-Length, the server still owes us a clean EOF.
            // Keep the last byte out of the checkpoint until we receive it.
            if needs_eof && end == Some(pos) {
                last_byte = data.last().copied();
                hash.update(&data[..data.len() - 1]);
            } else {
                hash.update(data);
            }
            w.meter.written.fetch_add(data.len() as u64, Relaxed);
            w.bytes.fetch_add(data.len() as u64, Relaxed);
            received.store(pos - start, Relaxed);

            if buffer.len() >= BATCH {
                if end.is_none() {
                    space(path, buffer.len() as u64)?;
                }
                flush(&mut file, &mut buffer).await?;
                if let Some((id, p)) = &mut range {
                    if pos < p.end
                        && (pos - start - p.prefix_len >= 4 << 20
                            || synced.elapsed() >= Duration::from_secs(5))
                    {
                        file.sync_all().await?;
                        let digest = format!("{:x}", hash.clone().finalize());
                        p.commit(w, *id, pos, &digest)?;
                        synced = Instant::now();
                    }
                }
            }
        }
    };
    if !stopped && end.is_some_and(|limit| pos != limit) {
        return Err(Transient("Incomplete body".into()).into());
    }
    if end.is_none() {
        space(path, buffer.len() as u64)?;
    }
    flush(&mut file, &mut buffer).await?;
    file.sync_all().await?;
    if let Some(byte) = last_byte {
        if stopped {
            pos -= 1;
        } else {
            hash.update([byte]);
        }
    }
    let digest = format!("{:x}", hash.finalize());
    if let Some((id, p)) = range {
        p.commit(w, id, pos, &digest)?;
    }
    ensure!(!stopped, Stopped);
    permit.success();
    Ok((pos, digest))
}

async fn fetch(
    w: Arc<Worker>,
    cancel: CancellationToken,
    job: Arc<Job>,
    path: PathBuf,
    mut part: Segment,
) -> R<Segment> {
    let start = part.start + part.prefix_len;
    let (r, permit) = tokio::select! {
        _ = cancel.cancelled() => bail!(Stopped),
        res = get(&w, &job.resource, Some((start, part.end-1)), &job.tag) => res?,
    };
    if !check(&r, start, part.end, job.size)
        || strong(&r) != Some(job.tag.as_str())
        || r.url().as_str() != job.resource
    {
        w.single.store(true, Relaxed);
        bail!("Range or resource version changed");
    }
    let (_, digest) = stream(
        &w,
        &cancel,
        r,
        permit,
        &path,
        Some(part.end),
        Some((job.id, &mut part)),
    )
    .await?;
    part.digest = Some(digest);
    Ok(part)
}

async fn ranges(w: &Arc<Worker>, j: &mut Job, path: &Path, width: usize, reuse: bool) -> R<String> {
    let (worker, mut job, file) = (w.clone(), j.clone(), path.to_owned());
    let (mut parts, done) = tokio::task::spawn_blocking(move || -> R<_> {
        let plan = plan(&worker, &mut job, &file, width, reuse)?;
        Ok((plan, job.done))
    })
    .await??;
    j.done = done;
    let remote = Arc::new(j.clone());
    let token = w.cancel.child_token();
    let mut pending = JoinSet::new();
    let mut index = 0;
    let mut failure = None;
    loop {
        while index < parts.len() && pending.len() < width && !token.is_cancelled() {
            if parts[index].digest.is_none() {
                pending.spawn(fetch(
                    w.clone(),
                    token.clone(),
                    remote.clone(),
                    path.into(),
                    parts[index].clone(),
                ));
            }
            index += 1;
        }
        let Some(result) = pending.join_next().await else {
            break;
        };
        match result.map_err(anyhow::Error::from).and_then(|x| x) {
            Ok(part) => {
                w.live.committed(part.start);
                let idx = parts
                    .binary_search_by_key(&part.start, |p| p.start)
                    .unwrap();
                parts[idx] = part;
            }
            Err(e) => {
                token.cancel();
                if !e.is::<Stopped>() && failure.is_none() {
                    failure = Some(e);
                }
            }
        }
    }
    if let Some(e) = failure {
        return Err(e);
    }
    ensure!(!token.is_cancelled(), Stopped);
    j.done = read(&w.db.lock().unwrap(), j.id)?.done;
    ensure!(j.done == j.size, "Incomplete transfer");
    let file = path.to_owned();
    let token = token.clone();
    tokio::task::spawn_blocking(move || -> R<String> {
        let mut file = File::open(file)?;
        let mut total = Sha256::new();
        for p in parts {
            ensure!(!token.is_cancelled(), Stopped);
            let hash = publish::hash(&mut file, p.start, p.end, Some(&mut total))?;
            ensure!(Some(hash) == p.digest, "Segment checksum mismatch");
        }
        Ok(format!("{:x}", total.finalize()))
    })
    .await?
}

pub async fn transfer(w: Arc<Worker>, mut j: Job, width: usize) -> R<()> {
    let folder = j.folder(&w.folder).to_owned();
    ensure!(folder.is_dir(), "Download folder is missing or unavailable");
    let path = j.partial(&w.folder);
    if !j.digest.is_empty() && !path.try_exists()? && !j.destination(&w.folder)?.try_exists()? {
        // Neither side of the durable move remains. A fresh transfer is required.
        j.digest.clear();
        j.done = 0;
        w.checkpoint(&j)?;
    }
    if j.digest.is_empty() {
        if j.done > 0 && !path.try_exists()? && folder == w.folder && folder.ends_with("Hyper") {
            let old = w
                .folder
                .with_file_name("Brook")
                .join(format!(".brook-{}.part", j.id));
            if old.try_exists()? {
                publish::move_new(&old, &path)?;
            }
        }
        if path.try_exists()? {
            ensure!(
                std::fs::symlink_metadata(&path)?.is_file(),
                "Invalid partial file"
            );
            // Earlier versions could leave the destination linked to the partial
            // after a crash. Never write through that alias.
            let dest = j.destination(&w.folder)?;
            if dest.try_exists()? && same_file::is_same_file(&path, &dest)? {
                std::fs::remove_file(&path)?;
                File::create_new(&path)?;
            }
        } else {
            File::create_new(&path)?;
        }
        #[cfg(windows)]
        publish::mark_internet(&path)?;
        loop {
            w.live.reset();
            let probe = !w.single.load(Relaxed);
            let (mut r, permit) = tokio::select! {
                _ = w.cancel.cancelled() => bail!(Stopped),
                res = get(&w, &j.url, probe.then_some((0, 0)), "") => res?,
            };
            if !j.custom_name && r.status().is_success() {
                if let Some(name) = r
                    .headers()
                    .get(CONTENT_DISPOSITION)
                    .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
                    .and_then(management::disposition)
                {
                    j.name = name;
                }
            }
            let total = r
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|h| h.to_str().ok())
                .and_then(|h| h.rsplit('/').next()?.parse::<u64>().ok())
                .unwrap_or(0);
            if let Some(expected) = j.expected.as_deref() {
                ensure!(
                    strong(&r) == Some(expected)
                        && r.url().as_str() == reqwest::Url::parse(&j.url)?.as_str()
                        && ((probe && check(&r, 0, 1, j.size))
                            || (r.status() == 200 && r.content_length() == Some(j.size))),
                    "The browser resource changed. Refresh the link before retrying."
                );
            }
            if probe && check(&r, 0, 1, total) && strong(&r).is_some() {
                ensure!(
                    total <= i64::MAX as u64,
                    "File exceeds supported offset range"
                );
                let tag = strong(&r).unwrap().to_owned();
                let resource = r.url().to_string();
                let mut received = 0;
                loop {
                    let chunk = tokio::select! {
                        _ = w.cancel.cancelled() => bail!(Stopped),
                        data = r.chunk() => data.map_err(reqwest::Error::without_url)?,
                    };
                    let Some(chunk) = chunk else { break };
                    received += chunk.len();
                    ensure!(received <= 1, "Oversized range probe");
                }
                ensure!(received == 1, "Empty range probe");
                drop(permit);
                let reuse = j.resource == resource && j.tag == tag && j.size == total;
                j.resource = resource;
                j.tag = tag;
                j.size = total;
                j.restart_required = false;
                match ranges(&w, &mut j, &path, width, reuse).await {
                    Ok(hash) => j.digest = hash,
                    Err(_) if w.single.load(Relaxed) && !w.cancel.is_cancelled() => continue,
                    Err(e) => return Err(e),
                }
            } else {
                w.single.store(true, Relaxed);
                if probe && (r.status() != 200 || r.headers().contains_key(CONTENT_RANGE)) {
                    continue;
                }
                ensure!(
                    r.status() == 200 && !r.headers().contains_key(CONTENT_RANGE),
                    "Expected a full response"
                );
                let length = r.content_length();
                ensure!(
                    length.is_some()
                        || r.version() >= reqwest::Version::HTTP_2
                        || r.headers()
                            .get(TRANSFER_ENCODING)
                            .is_some_and(|v| v == "chunked"),
                    "Cannot validate a close-delimited response"
                );
                j.tag.clear();
                j.resource.clear();
                j.done = 0;
                j.size = length.unwrap_or_default();
                j.restart_required = true;
                {
                    let mut db = w.db.lock().unwrap();
                    let tx = db.transaction()?;
                    ensure!(active(&tx, j.id)?, Stopped);
                    save(&tx, &j)?;
                    tx.execute("DELETE FROM segments WHERE job=?", [j.id])?;
                    tx.execute("UPDATE changes_ui SET epoch=epoch+1", [])?;
                    tx.commit()?;
                }
                File::create(&path)?;
                if let Some(n) = length {
                    space(&path, n)?;
                }
                w.bytes.store(0, Relaxed);
                let (n, hash) = stream(&w, &w.cancel, r, permit, &path, length, None).await?;
                j.done = n;
                j.size = n;
                j.digest = hash;
            }
            break;
        }
    }
    tokio::task::spawn_blocking(move || publish::finish(&w, &mut j, &path)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff() {
        assert_eq!(network::retry_seconds("120"), 120);
        assert_eq!(network::retry_seconds("bad"), 0);
        assert!(network::retry_seconds("Fri, 01 Jan 2100 00:00:00 GMT") > 0);
    }

    #[test]
    fn oversized_plan_is_rejected_before_allocation() -> R<()> {
        let dir = tempfile::tempdir()?;
        let s = App::new(database(":memory:".into())?, dir.path().into(), 0, None)?;
        let mut j = Job {
            size: i64::MAX as u64,
            ..Default::default()
        };
        let w = s.start(&j, reqwest::Client::new());
        let result = plan(&w, &mut j, &dir.path().join("part"), 8, false);
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("Insufficient disk space"));
        Ok(())
    }

    #[test]
    fn bounds() {
        assert_eq!(segment(81), 81);
        assert_eq!(segment(4 << 20), 1 << 20);
        assert_eq!(segment(1 << 32), 16 << 20);
    }
}
