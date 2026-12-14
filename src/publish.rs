use super::*;
use anyhow::ensure;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

pub fn hash(file: &mut File, start: u64, end: u64, mut whole: Option<&mut Sha256>) -> R<String> {
    file.seek(SeekFrom::Start(start))?;
    let mut local = Sha256::new();
    let mut left = end
        .checked_sub(start)
        .ok_or_else(|| anyhow::anyhow!("Invalid offsets"))?;
    let mut buf = vec![0; 128 * 1024];
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        #[cfg(any(debug_assertions, test))]
        metrics::HASH_READ.fetch_add(n as u64, Relaxed);
        local.update(&buf[..n]);
        if let Some(total) = &mut whole {
            total.update(&buf[..n]);
        }
        left -= n as u64;
    }
    Ok(format!("{:x}", local.finalize()))
}

#[cfg(windows)]
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (src, dst) = (wide(from), wide(to));
    // Both buffers are NUL-terminated and live through the call. WRITE_THROUGH only.
    if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), 8) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
    File::open(to.parent().unwrap())?.sync_all()
}

pub fn file_digest(path: &Path, size: u64) -> R<String> {
    hash(&mut File::open(path)?, 0, size, None)
}

pub fn finish(w: &Worker, job: &mut Job, part: &Path) -> R<()> {
    ensure!(
        !job.digest.is_empty() && job.done == job.size,
        "Incomplete finalization"
    );
    let dest = job.destination(&w.folder)?;
    let present = part.try_exists()?;
    let source = if present { part } else { dest.as_path() };
    let info = std::fs::symlink_metadata(source)?;
    ensure!(
        info.is_file() && info.len() == job.size,
        "Final file length changed"
    );
    let digest = file_digest(source, job.size)?;
    ensure!(digest == job.digest, "Final SHA-256 verification failed");
    job.status = "Finalizing".into();
    w.checkpoint(job)?;
    if present {
        #[cfg(windows)]
        mark_internet(part)?;
        let original = job.name.clone();
        let mut candidate = dest.clone();
        for i in 1.. {
            match move_new(part, &candidate) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    job.name = management::collision(&original, i);
                    candidate = job.destination(&w.folder)?;
                    let db = w.db.lock().unwrap();
                    save(&db, job)?;
                }
                Err(e)
                    if e.kind() == io::ErrorKind::Unsupported
                        || matches!(e.raw_os_error(), Some(38 | 95))
                            && cfg!(target_os = "linux") =>
                {
                    anyhow::bail!("Destination does not support safe file publication. Partial file retained. Choose a filesystem with atomic no-replace rename.")
                }
                Err(e) => {
                    return Err(anyhow::anyhow!(
                        "Could not finalize download. Check destination permissions and retry. {e}"
                    ))
                }
            }
        }
    }
    job.meta = bridge::Metadata::default();
    job.status = "Complete".into();
    let mut db = w.db.lock().unwrap();
    let tx = db.transaction()?;
    ensure!(
        read(&tx, job.id)?.status == "Finalizing",
        "Invalid completion state"
    );
    save(&tx, job)?;
    tx.execute("DELETE FROM segments WHERE job=?", [job.id])?;
    tx.commit()?;
    Ok(())
}

#[cfg(windows)]
pub fn mark_internet(path: &Path) -> R<()> {
    use std::io::Write;
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let mut zone=File::create(stream).map_err(|_|anyhow::anyhow!(
        "Cannot apply the Windows internet safety label. Choose a destination supporting NTFS streams."))?;
    zone.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
    zone.sync_all()?;
    Ok(())
}
