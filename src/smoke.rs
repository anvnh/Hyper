//! Isolated loopback check for debug captures and cargo test.
use super::*;
use anyhow::ensure;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

const BLOCK: u64 = 1 << 20;
const SIZE: u64 = 8 * BLOCK;

async fn serve(mut socket: TcpStream, gate: Arc<AtomicU64>, seen: Arc<AtomicU64>) -> R<()> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        ensure!(request.len() < 8192);
        request.push(socket.read_u8().await?);
    }
    let request = String::from_utf8(request)?.to_ascii_lowercase();
    let (a, b) = request.lines()
        .find_map(|line| line.strip_prefix("range: bytes="))
        .and_then(|range| range.split_once('-'))
        .ok_or_else(|| anyhow::anyhow!("missing byte range"))?;
    let (start, end) = (a.parse::<u64>()?, b.parse::<u64>()?);
    ensure!(end < SIZE && start <= end);
    if end != 0 {
        ensure!(request.contains("if-range: \"stable\""));
        seen.fetch_or(1 << (start / BLOCK), Relaxed);
        if start >= gate.load(Relaxed) {
            // Hold this request open until the client cancels it.
            let _ = socket.read_u8().await;
            return Ok(());
        }
    }
    let len = end - start + 1;
    let header = format!("HTTP/1.1 206 Partial Content\r\nETag: \"stable\"\r\nContent-Range: bytes {start}-{end}/{SIZE}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
    socket.write_all(header.as_bytes()).await?;
    let bytes = vec![(start / BLOCK + 1) as u8; len as usize];
    socket.write_all(&bytes).await?;
    Ok(())
}

fn open(root: &std::path::Path) -> R<Shared> {
    let db = database(root.join("test.sqlite"))?;
    recover(&db)?;
    let state=App::new(db,root.join("Hyper"),0,None)?;
    state.config.lock().unwrap().1=reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30)).build()?;
    Ok(state)
}

async fn wait_for(state: &Shared, ready: impl Fn(&Job) -> bool) -> R<Job> {
    loop {
        let job = jobs(&state.db.lock().unwrap())?.remove(0);
        if ready(&job) {
            return Ok(job);
        }
        sleep(Duration::from_millis(25)).await;
    }
}

async fn scenario() -> R<String> {
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/sample.bin", listener.local_addr()?);
    let gate = Arc::new(AtomicU64::new(BLOCK));
    let seen = Arc::new(AtomicU64::new(0));
    let (limit, requests) = (gate.clone(), seen.clone());
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, limit.clone(), requests.clone()));
        }
    });
    let old = folder.path().join("Brook");
    let new = folder.path().join("Hyper");
    std::fs::create_dir(&old)?;
    std::fs::create_dir(&new)?;
    let state = open(folder.path())?;
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let worker = tokio::spawn(run(state.clone()));
    let first = wait_for(&state, |j| j.done == BLOCK && seen.load(Relaxed) == 255).await?;
    sleep(Duration::from_millis(460)).await;
    let w=state.active.lock().unwrap()[&first.id].upgrade().unwrap();
    ensure!(w.meter.speed() > 0.0);
    ensure!(w.meter.written.load(Relaxed) == BLOCK);
    drop(w);
    ensure!(!new.join(&first.name).exists());
    state.update(first.id, "Paused")?;
    wait_for(&state, |j| j.status == "Paused" && state.active.lock().unwrap().is_empty()).await?;
    seen.store(0, Relaxed);
    gate.store(2 * BLOCK, Relaxed);
    state.update(first.id, "Queued")?;
    wait_for(&state, |j| j.done == 2 * BLOCK).await?;
    ensure!(seen.load(Relaxed) & 3 == 2, "resume re-requested saved data");
    worker.abort();
    let _ = worker.await;
    state.db.lock().unwrap().execute("UPDATE prefs SET rate=512", [])?;
    drop(state);
    // Recreate the legacy on-disk layout before reopening the same database.
    sleep(Duration::from_millis(50)).await;
    let legacy = old.join(format!(".brook-{}.part", first.id));
    std::fs::rename(new.join(format!(".hyper-{}.part", first.id)), &legacy)?;
    seen.store(0, Relaxed);
    gate.store(SIZE, Relaxed);
    let restored = open(folder.path())?;
    let rate: i64 = restored.db.lock().unwrap().query_row("SELECT rate FROM prefs", [], |row| row.get(0))?;
    ensure!(rate == 512);
    let restarted = tokio::spawn(run(restored.clone()));
    let last = wait_for(&restored, |j| j.status == "Complete").await?;

    ensure!(last.done == SIZE && last.size == SIZE);
    restarted.abort();
    server.abort();
    ensure!(seen.load(Relaxed) == 252, "restart requested wrong ranges");
    ensure!(!legacy.exists());
    let bytes = std::fs::read(new.join(last.name))?;
    ensure!(bytes.len() == SIZE as usize);
    for (index, block) in bytes.chunks(BLOCK as usize).enumerate() {
        ensure!(block.iter().all(|&b| b == index as u8 + 1), "wrong bytes");
    }
    Ok("Legacy partial and setting recovered, live speed and final size checked, eight ranges, pause at 1 MiB, resume, worker interruption at 2 MiB, database reopen and 8388608 bytes verified".into())
}

pub async fn exercise() -> R<String> {
    timeout(Duration::from_secs(14),async {
        let (message,policy,limits)=tokio::try_join!(scenario(),policy_check(),limit_check())?;
        Ok(format!("{message}; {policy}; {limits}"))
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn segmented_restart() {
    exercise().await.unwrap();
}


async fn receive(listener:&TcpListener) -> R<(TcpStream,String)> {
    let (mut socket,_)=listener.accept().await?;
    let mut request=Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        ensure!(request.len()<8192);
        request.push(socket.read_u8().await?);
    }
    Ok((socket,String::from_utf8(request)?.to_ascii_lowercase()))
}

async fn policy_check() -> R<String> {
    let folder=tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"),"/target"))?;
    let root=folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let state=open(root)?;
    let cfg=state.config.lock().unwrap().0;
    ensure!((cfg.connections,cfg.maximum,cfg.concurrent,cfg.retries,cfg.connect,cfg.read)==(8,32,3,5,15,30));
    ensure!((0..cfg.retries).map(|i|cfg.delay(i)).collect::<Vec<_>>()==[1,2,4,8,16]);
    ensure!(Settings{maximum:33,..cfg}.validate().is_err());
    let custom=Settings{connections:32,read:1,..cfg};
    custom.save(&state.db.lock().unwrap())?;
    ensure!(Settings::load(&state.db.lock().unwrap())?==custom);
    cfg.save(&state.db.lock().unwrap())?;
    let listener=TcpListener::bind("127.0.0.1:0").await?;
    let url=format!("http://{}",listener.local_addr()?);
    for name in ["a","b","c","bad"] {
        enqueue(&mut state.db.lock().unwrap(),&format!("{url}/{name}"),0,"Main",false)?;
    }
    let worker=tokio::spawn(run(state.clone()));
    let mut held=vec![];
    for _ in 0..3 {
        let (socket,request)=receive(&listener).await?;
        ensure!(request.contains("range: bytes=0-0") && !request.starts_with("get /bad "));
        held.push(socket);
    }
    ensure!(timeout(Duration::from_millis(120),listener.accept()).await.is_err());
    const FULL:&[u8]=b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
    for mut socket in held {socket.write_all(FULL).await?;}
    let (mut socket,req)=receive(&listener).await?;
    ensure!(req.starts_with("get /bad ") && req.contains("range:"));
    socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-1/5\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let (mut socket,req)=receive(&listener).await?;
    ensure!(!req.contains("range:"));
    socket.write_all(FULL).await?;
    loop {
        let list=jobs(&state.db.lock().unwrap())?;
        if list.iter().all(|j| j.status=="Complete") {
            for j in list {ensure!(std::fs::read(state.folder.join(j.name))?==b"hello");}
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    enqueue(&mut state.db.lock().unwrap(),&format!("{url}/busy"),0,"Main",false)?;
    let (mut socket,_)=receive(&listener).await?;
    let start=tokio::time::Instant::now();
    socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
    let (mut socket,req)=receive(&listener).await?;
    ensure!(start.elapsed()>=Duration::from_secs(2) && req.contains("bytes=0-0"));
    socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/8388608\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let mut pending=Vec::new();
    for _ in 0..4 {
        let (socket,req)=receive(&listener).await?;
        ensure!(req.contains("range: bytes="));
        pending.push(socket);
    }
    ensure!(timeout(Duration::from_millis(150),listener.accept()).await.is_err());
    worker.abort();
    let _=worker.await;
    Ok("settings persisted, delays 1/2/4/8/16, three concurrent jobs, 200 and invalid 206 fallback, 429 delayed retry at least 2s and reduced to four connections".into())
}


async fn limit_check() -> R<String> {
    let folder=tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"),"/target"))?;
    let root=folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let listener=TcpListener::bind("127.0.0.1:0").await?;
    let url=format!("http://{}/limit",listener.local_addr()?);
    let cfg=Settings{connections:32,read:1,retries:2,..Settings::default()};
    {
        let db=database(root.join("test.sqlite"))?;
        cfg.save(&db)?;
    }
    let state=App::new(database(root.join("test.sqlite"))?,root.join("Hyper"),0,None)?;
    enqueue(&mut state.db.lock().unwrap(),&url,0,"Main",false)?;
    let worker=tokio::spawn(run(state.clone()));
    let (mut probe,_)=receive(&listener).await?;
    probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/67108864\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let mut sockets=vec![];
    for _ in 0..32 {
        let (socket,request)=receive(&listener).await?;
        ensure!(request.contains("range: bytes="));
        sockets.push(socket);
    }
    ensure!(timeout(Duration::from_millis(100),listener.accept()).await.is_err());
    let (mut first,req)=timeout(Duration::from_secs(4),receive(&listener)).await??;
    ensure!(req.contains("bytes=0-0"));
    let start=tokio::time::Instant::now();
    const BUSY:&[u8]=b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    first.write_all(BUSY).await?;
    let (mut second,_)=receive(&listener).await?;
    ensure!(start.elapsed()>=Duration::from_secs(2));
    second.write_all(BUSY).await?;
    let failed=wait_for(&state,|j|j.status.starts_with("Failed")).await?;
    ensure!(!state.folder.join(failed.name).exists());
    worker.abort();
    let _=worker.await;
    Ok("32 simultaneous ranges, configured 1s stalled read timeout, retry budget of two exhausted with no published file".into())
}
