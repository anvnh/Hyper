//! Loopback fixtures. The disk counters track payload bytes, separately from OS process I/O.
use super::*;
use anyhow::ensure;
use sha2::{Digest, Sha256};
use std::time::Instant;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub static HASH_READ: AtomicU64 = AtomicU64::new(0);
pub static WRITTEN: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
fn counters() -> R<(u64, u64, u64, usize)> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{ProcessStatus::*, Threading::*},
    };
    // GetCurrentProcess returns a pseudo-handle. Each output structure is fully initialized on success.
    unsafe {
        let process = GetCurrentProcess();
        let (mut start, mut exit, mut user, mut kernel): (FILETIME, FILETIME, FILETIME, FILETIME) =
            std::mem::zeroed();
        let mut io: IO_COUNTERS = std::mem::zeroed();
        let mut mem: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        ensure!(GetProcessTimes(process, &mut start, &mut exit, &mut kernel, &mut user) != 0);
        ensure!(GetProcessIoCounters(process, &mut io) != 0);
        ensure!(
            K32GetProcessMemoryInfo(
                process,
                &mut mem,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32
            ) != 0
        );
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) + u64::from(t.dwLowDateTime);
        Ok((
            (ticks(user) + ticks(kernel)) / 10000,
            io.ReadTransferCount,
            io.WriteTransferCount,
            mem.WorkingSetSize,
        ))
    }
}

#[cfg(target_os = "linux")]
fn counters() -> R<(u64, u64, u64, usize)> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let io = std::fs::read_to_string("/proc/self/io")?;
    let clock = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    let field = |data: &str, key: &str| -> R<u64> {
        Ok(data
            .lines()
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_whitespace().nth(1))
            .ok_or_else(|| anyhow::anyhow!("Missing process counter"))?
            .parse()?)
    };
    Ok((
        (clock.tv_sec * 1000 + clock.tv_nsec / 1000000) as u64,
        field(&io, "rchar:")?,
        field(&io, "wchar:")?,
        field(&status, "VmRSS:")? as usize * 1024,
    ))
}

async fn serve(mut socket: TcpStream, size: u64) -> R<()> {
    let mut header = vec![];
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(header.len() < 8192);
        header.push(socket.read_u8().await?);
    }
    let request = String::from_utf8(header)?.to_lowercase();
    let (a, b) = request
        .lines()
        .find_map(|line| line.strip_prefix("range: bytes="))
        .and_then(|r| r.split_once('-'))
        .ok_or_else(|| anyhow::anyhow!("Missing range"))?;
    let (a, b) = (a.parse::<u64>()?, b.parse::<u64>()?);
    ensure!(b >= a && b < size);
    let mut left = b - a + 1;
    socket.write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{size}\r\nETag: \"fixed\"\r\nContent-Length: {left}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    static DATA: [u8; 65536] = [31; 65536];
    while left > 0 {
        let count = left.min(65536);
        socket.write_all(&DATA[..count as usize]).await?;
        left -= count;
    }
    Ok(())
}

#[cfg(debug_assertions)]
fn history(count: usize) -> R<Value> {
    let db = database(":memory:".into())?;
    let tx = db.unchecked_transaction()?;
    for n in 0..count {
        let id = insert(
            &tx,
            &format!("https://example.invalid/file{n}"),
            0,
            "Main",
            true,
            "",
            None,
        )?;
        let mut j = read(&tx, id)?;
        j.status = "Complete".into();
        save(&tx, &j)?;
    }
    tx.commit()?;
    let t = Instant::now();
    recover(&db)?;
    let s = App::new(db, "test".into(), 0, None)?;
    let init = t.elapsed().as_micros();
    let mut reads = vec![];
    let mut bytes = 0;
    for _ in 0..5 {
        let t = Instant::now();
        let page = ipc::handle(&s, "list", Value::Null)?;
        bytes = page.to_string().len();
        reads.push(t.elapsed().as_micros());
    }
    let mut searches = vec![];
    for query in ["file9", "file99", "file999"] {
        let t = Instant::now();
        let page = ipc::handle(&s, "list", json!({"query":query}))?;
        searches.push(t.elapsed().as_micros());
        ensure!(
            page["total"]
                == (0..count)
                    .filter(|n| format!("file{n}").contains(query))
                    .count()
        );
    }
    Ok(json!({"rows":count,"init_us":init,"read_us":reads,"payload":bytes,"search_us":searches}))
}

#[cfg(all(test, debug_assertions))]
#[test]
#[ignore = "large encrypted history benchmark"]
fn history_search() -> R<()> {
    for count in [10_000, 50_000] {
        println!("{}", history(count)?);
    }
    Ok(())
}

async fn measure(size: u64, widths: &[usize]) -> R<Vec<Value>> {
    let tmp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let state = App::new(
        database(tmp.path().join("bench.db"))?,
        tmp.path().into(),
        0,
        None,
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, size));
        }
    });
    let mut expected = Sha256::new();
    static DATA: [u8; 65536] = [31; 65536];
    for offset in (0..size).step_by(65536) {
        expected.update(&DATA[..(size - offset).min(65536) as usize]);
    }
    let expected = format!("{:x}", expected.finalize());
    let mut results = vec![];
    for &width in widths {
        let mut j = {
            let db = state.db.lock().unwrap();
            let id = insert(
                &db,
                &format!("http://{addr}/size{size}"),
                0,
                "Main",
                true,
                "",
                None,
            )?;
            read(&db, id)?
        };
        j.status = "Downloading".into();
        save(&state.db.lock().unwrap(), &j)?;
        let id = j.id;
        let worker = state.start(&j, reqwest::Client::builder().no_proxy().build()?);
        let before = counters()?;
        HASH_READ.store(0, Relaxed);
        WRITTEN.store(0, Relaxed);
        let start = Instant::now();
        engine::transfer(worker, j, width).await?;
        let elapsed = start.elapsed().as_secs_f64();
        let after = counters()?;
        let job = read(&state.db.lock().unwrap(), id)?;
        ensure!(job.status == "Complete" && job.digest == expected);
        results.push(json!({"bytes":size,"connections":width,"wall_ms":(elapsed*1000.0) as u64,
            "MB_s":(size as f64/elapsed/10000.0).round()/100.0,"cpu_ms":after.0-before.0,
            "rss_before":before.3,"rss_after":after.3,"read":after.1-before.1,"write":after.2-before.2,
            "payload_read":HASH_READ.load(Relaxed),"payload_write":WRITTEN.load(Relaxed)}));
        std::fs::remove_file(job.destination(&state.folder)?)?;
    }
    server.abort();
    Ok(results)
}

#[cfg(debug_assertions)]
pub async fn sample(startup: u128) -> R<()> {
    let report = json!({"startup_ms":startup,"history":history(1000)?,"transfers":measure(100_000_000,&[8]).await?});
    std::fs::write(
        concat!(env!("CARGO_MANIFEST_DIR"), "/target/sample.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(())
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes 20 GB to a temporary directory; run explicitly in release mode"]
async fn release_matrix() -> R<()> {
    ensure!(!cfg!(debug_assertions), "Use cargo test --release");
    let mut rows = vec![];
    for size in [100_000_000, 1_000_000_000, 3_000_000_000] {
        rows.extend(measure(size, &[1, 4, 8, 16, 32]).await?);
        std::fs::write(
            "target/release-matrix.json",
            serde_json::to_vec_pretty(&rows)?,
        )?;
    }
    Ok(())
}

#[cfg(debug_assertions)]
pub fn check_history() -> R<()> {
    // Exercise the actual file-backed migration with a legacy JSON record.
    let tmp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let path = tmp.path().join("old.sqlite");
    let old = Connection::open(&path)?;
    old.execute_batch("CREATE TABLE jobs(id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT)")?;
    let first = Job {
        id: 1,
        name: "Old".into(),
        status: "Complete".into(),
        url: "https://example.invalid/private?token=secret".into(),
        ..Job::default()
    };
    old.execute(
        "INSERT INTO jobs(data) VALUES(?)",
        [serde_json::to_string(&first)?],
    )?;
    drop(old);
    let db = database(path)?;
    let tx = db.unchecked_transaction()?;
    for n in 0..55 {
        insert(
            &tx,
            "https://example.invalid/a",
            0,
            "Demo",
            true,
            &format!("item{n}"),
            None,
        )?;
    }
    tx.commit()?;
    let s = App::new(db, tmp.path().into(), 0, None)?;
    let a = history::page(&s, Value::Null)?;
    ensure!(a["total"] == 56 && a["jobs"].as_array().unwrap().len() == 50);
    ensure!(a["queues"][0] == "Demo" && !a.to_string().contains("secret"));
    let b = history::page(&s, json!({"page":1}))?;
    ensure!(b["jobs"][0]["id"] == 51 && b["jobs"].as_array().unwrap().len() == 6);
    let c = history::page(&s, json!({"query":"ITEM53"}))?;
    ensure!(c["total"] == 1 && c["jobs"][0]["name"] == "item53");
    s.update(2, "Queued")?;
    let d = history::page(&s, json!({"tab":6}))?;
    ensure!(d["total"] == 1 && d["jobs"][0]["status"] == "Queued");
    Ok(())
}

#[cfg(all(test, debug_assertions))]
#[test]
fn pages_and_migration() -> R<()> {
    check_history()
}
