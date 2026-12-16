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
    let (a, b) = request
        .lines()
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
    let state = App::new(db, root.join("Hyper"), 0, None)?;
    state.config.lock().unwrap().1 = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?;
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
    let w = state.active.lock().unwrap()[&first.id].upgrade().unwrap();
    ensure!(w.meter.speed() > 0.0);
    ensure!(w.meter.written.load(Relaxed) == BLOCK);
    drop(w);
    ensure!(!new.join(&first.name).exists());
    state.update(first.id, "Paused")?;
    wait_for(&state, |j| {
        j.status == "Paused" && state.active.lock().unwrap().is_empty()
    })
    .await?;
    seen.store(0, Relaxed);
    gate.store(2 * BLOCK, Relaxed);
    state.update(first.id, "Queued")?;
    wait_for(&state, |j| j.done == 2 * BLOCK).await?;
    ensure!(
        seen.load(Relaxed) & 3 == 2,
        "resume re-requested saved data"
    );
    worker.abort();
    let _ = worker.await;
    state
        .db
        .lock()
        .unwrap()
        .execute("UPDATE prefs SET rate=512", [])?;
    drop(state);
    // Recreate the legacy on-disk layout before reopening the same database.
    sleep(Duration::from_millis(50)).await;
    let legacy = old.join(format!(".brook-{}.part", first.id));
    std::fs::rename(first.partial(&new), &legacy)?;
    seen.store(0, Relaxed);
    gate.store(SIZE, Relaxed);
    let restored = open(folder.path())?;
    let rate: i64 = restored
        .db
        .lock()
        .unwrap()
        .query_row("SELECT rate FROM prefs", [], |row| row.get(0))?;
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
    use anyhow::Context;
    async fn stage<T>(name: &'static str, test: impl std::future::Future<Output = R<T>>) -> R<T> {
        test.await.context(name)
    }
    timeout(Duration::from_secs(28),async {
        let (message,policy,limits,integrity,checkpoint)=tokio::try_join!(
            stage("transfer", scenario()), stage("policy", policy_check()), stage("limits", limit_check()),
            stage("integrity", integrity_check()), stage("checkpoints", checkpoint_check())
        )?;
        #[cfg(all(debug_assertions, not(test)))]
        let crash = process_restart().await.context("process_restart")?;
        #[cfg(any(not(debug_assertions), test))]
        let crash = "subprocess check runs in debug desktop capture";
        let times = benchmark().await.context("benchmark")?;
        let bridge_report = browser_check().await.context("browser_check")?;
        let management = management_check().await.context("management_check")?;
        Ok(format!("8 MiB loopback ms {times:?}; {message}; {policy}; {limits}; {integrity}; {checkpoint}; {crash}; {management}; {bridge_report}"))
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn segmented_restart() {
    exercise().await.unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn batch_transfers() -> R<()> {
    let root = tempfile::tempdir()?;
    let s = open(root.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let site = format!("http://{}", listener.local_addr()?);
    ipc::handle(&s, "settings", json!({"concurrent":2,"origin":1,"rate":1}))?;
    let submit = |start: &str, at: u64, ids: &[usize]| -> R<()> {
        let entries: Vec<_> = ids
            .iter()
            .map(|&line| {
                json!({
                    "line":line, "url":format!("{site}/same?file={line}"),
                    "name":(line == 6).then_some("custom")
                })
            })
            .collect();
        let review = ipc::handle(&s, "previewBatch", json!(entries))?;
        let result = ipc::handle(
            &s,
            "addBatch",
            json!({
                "entries":entries, "ticket":review["ticket"], "start":start, "at":at, "queue":"Main"
            }),
        )?;
        ensure!(result["count"] == entries.len());
        Ok(())
    };
    submit("later", 0, &[1, 2])?;
    let worker = tokio::spawn(run(s.clone()));
    ensure!(timeout(Duration::from_millis(150), listener.accept())
        .await
        .is_err());
    ensure!(std::fs::read_dir(&s.folder)?.next().is_none());
    ipc::handle(&s, "resume", json!(1))?;
    let (first, request) = timeout(Duration::from_secs(4), receive(&listener)).await??;
    ensure!(request.starts_with("get /same?file=1 "));
    submit("now", 0, &[3, 4, 5, 6])?;
    status(&s, 3, "Downloading").await?;
    ensure!(s.active.lock().unwrap().len() == 2);
    ensure!(read(&s.db.lock().unwrap(), 4)?.status == "Queued");
    ensure!(timeout(Duration::from_millis(150), listener.accept())
        .await
        .is_err());
    ipc::handle(&s, "pause", json!(3))?;
    status(&s, 3, "Paused").await?;
    status(&s, 4, "Downloading").await?;
    ipc::handle(&s, "cancel", json!(5))?;
    ensure!(read(&s.db.lock().unwrap(), 5)?.status == "Cancelled");
    ensure!(read(&s.db.lock().unwrap(), 1)?.status == "Downloading");
    let original = s.folder.join("server.txt");
    std::fs::write(&original, b"keep")?;
    async fn respond(mut stream: TcpStream) -> R<()> {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=server.txt\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n").await?;
        stream.write_all(&[42; 1024]).await?;
        Ok(())
    }
    let start = tokio::time::Instant::now();
    respond(first).await?;
    for id in [4, 6] {
        let (next, request) = timeout(Duration::from_secs(5), receive(&listener)).await??;
        ensure!(request.starts_with(&format!("get /same?file={id} ")));
        respond(next).await?;
    }
    let mut names = Vec::new();
    for id in [1, 4, 6] {
        let job = status(&s, id, "Complete").await?;
        ensure!(job.digest == digest(&[42; 1024]));
        ensure!(std::fs::read(job.destination(&s.folder)?)? == [42; 1024]);
        names.push(job.name);
    }
    ensure!(start.elapsed() >= Duration::from_millis(1700));
    names.sort();
    assert_eq!(names, ["custom", "server (1).txt", "server (2).txt"]);
    ensure!(std::fs::read(original)? == b"keep");
    ensure!(read(&s.db.lock().unwrap(), 2)?.status == "Paused");
    ipc::handle(&s, "rate", json!(0))?;
    let due = now() + 2;
    submit("schedule", due, &[7])?;
    let (stream, request) = timeout(Duration::from_secs(5), receive(&listener)).await??;
    ensure!(now() >= due && request.starts_with("get /same?file=7 "));
    respond(stream).await?;
    status(&s, 7, "Complete").await?;
    worker.abort();
    let _ = worker.await;
    Ok(())
}

async fn receive(listener: &TcpListener) -> R<(TcpStream, String)> {
    let (mut socket, _) = listener.accept().await?;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        ensure!(request.len() < 8192);
        request.push(socket.read_u8().await?);
    }
    Ok((socket, String::from_utf8(request)?.to_ascii_lowercase()))
}

#[cfg(test)]
#[tokio::test]
async fn live_origin_limit() -> R<()> {
    timeout(Duration::from_secs(5), async {
        let root = tempfile::tempdir()?;
        let s = open(root.path())?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let job = prepare_job(&url, "")?;
        let w = s.start(&job, s.config.lock().unwrap().1.clone());
        let set = |origin| settings::apply(&s, json!({"origin":origin}));
        set(1)?;
        async fn headers(server: &TcpListener) -> R<TcpStream> {
            let (mut socket, _) = receive(server).await?;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n")
                .await?;
            Ok(socket)
        }
        let get = || network::get(&w, &url, None, "");
        let (first, socket) = tokio::try_join!(get(), headers(&listener))?;
        let mut second = std::pin::pin!(get());
        // Poll through the budget check before changing settings.
        tokio::select! {
            biased;
            _ = &mut second => panic!("second request finished early"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(w.live.connections.load(Relaxed), 1);
        set(2)?;
        let (second, other) = tokio::try_join!(second, headers(&listener))?;
        assert_eq!(w.live.connections.load(Relaxed), 2);
        set(1)?;
        let mut third = std::pin::pin!(get());
        drop((first, socket));
        tokio::select! {
            biased;
            _ = &mut third => panic!("decreased limit ignored"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(w.live.connections.load(Relaxed), 1);
        for limit in [2, 1, 3, 1, 2] {
            set(limit)?;
        }
        let _third = tokio::try_join!(third, headers(&listener))?;
        drop((second, other));
        Ok(())
    })
    .await?
}

async fn policy_check() -> R<String> {
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let state = open(root)?;
    let cfg = state.config.lock().unwrap().0;
    ensure!(
        (
            cfg.connections,
            cfg.maximum,
            cfg.concurrent,
            cfg.retries,
            cfg.connect,
            cfg.read
        ) == (8, 32, 3, 5, 15, 30)
    );
    ensure!((0..cfg.retries).map(|i| cfg.delay(i)).collect::<Vec<_>>() == [1, 2, 4, 8, 16]);
    ensure!(Settings { maximum: 33, ..cfg }.validate().is_err());
    let custom = Settings {
        connections: 32,
        read: 1,
        ..cfg
    };
    custom.save(&state.db.lock().unwrap())?;
    ensure!(Settings::load(&state.db.lock().unwrap())? == custom);
    cfg.save(&state.db.lock().unwrap())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    for name in ["a", "b", "c", "bad"] {
        enqueue(
            &mut state.db.lock().unwrap(),
            &format!("{url}/{name}"),
            0,
            "Main",
            false,
        )?;
    }
    let worker = tokio::spawn(run(state.clone()));
    let mut held = vec![];
    for _ in 0..3 {
        let (socket, request) = receive(&listener).await?;
        ensure!(request.contains("range: bytes=0-0") && !request.starts_with("get /bad "));
        held.push(socket);
    }
    ensure!(timeout(Duration::from_millis(120), listener.accept())
        .await
        .is_err());
    const FULL: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
    for mut socket in held {
        socket.write_all(FULL).await?;
    }
    let (mut socket, req) = receive(&listener).await?;
    ensure!(req.starts_with("get /bad ") && req.contains("range:"));
    socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-1/5\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let (mut socket, req) = receive(&listener).await?;
    ensure!(!req.contains("range:"));
    socket.write_all(FULL).await?;
    loop {
        let list = jobs(&state.db.lock().unwrap())?;
        if list.iter().all(|j| j.status == "Complete") {
            for j in list {
                ensure!(std::fs::read(state.folder.join(j.name))? == b"hello");
            }
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    enqueue(
        &mut state.db.lock().unwrap(),
        &format!("{url}/busy"),
        0,
        "Main",
        false,
    )?;
    let (mut socket, _) = receive(&listener).await?;
    let start = tokio::time::Instant::now();
    socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
    let (mut socket, req) = receive(&listener).await?;
    ensure!(start.elapsed() >= Duration::from_secs(2) && req.contains("bytes=0-0"));
    socket.write_all(b"HTTP/1.1 206 Partial Content\r\nETag: \"stable\"\r\nContent-Range: bytes 0-0/8388608\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let mut pending = Vec::new();
    for _ in 0..4 {
        let (socket, req) = receive(&listener).await?;
        ensure!(req.contains("range: bytes="));
        pending.push(socket);
    }
    ensure!(timeout(Duration::from_millis(150), listener.accept())
        .await
        .is_err());
    worker.abort();
    let _ = worker.await;
    Ok("settings persisted, delays 1/2/4/8/16, three concurrent jobs, 200 and invalid 206 fallback, 429 delayed retry at least 2s and reduced to four connections".into())
}

async fn limit_check() -> R<String> {
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/limit", listener.local_addr()?);
    let cfg = Settings {
        connections: 32,
        read: 1,
        retries: 2,
        ..Settings::default()
    };
    {
        let db = database(root.join("test.sqlite"))?;
        cfg.save(&db)?;
    }
    let state = App::new(
        database(root.join("test.sqlite"))?,
        root.join("Hyper"),
        0,
        None,
    )?;
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let worker = tokio::spawn(run(state.clone()));
    let (mut probe, _) = receive(&listener).await?;
    probe.write_all(b"HTTP/1.1 206 Partial Content\r\nETag: \"stable\"\r\nContent-Range: bytes 0-0/67108864\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let mut sockets = vec![];
    for _ in 0..32 {
        let (socket, request) = receive(&listener).await?;
        ensure!(request.contains("range: bytes="));
        sockets.push(socket);
    }
    ensure!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());
    let (mut first, req) = timeout(Duration::from_secs(4), receive(&listener)).await??;
    ensure!(req.contains("bytes=0-0"));
    let start = tokio::time::Instant::now();
    const BUSY: &[u8] =
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    first.write_all(BUSY).await?;
    let (mut second, _) = receive(&listener).await?;
    ensure!(start.elapsed() >= Duration::from_secs(2));
    second.write_all(BUSY).await?;
    let failed = wait_for(&state, |j| j.status.starts_with("Failed")).await?;
    ensure!(!state.folder.join(failed.name).exists());
    worker.abort();
    let _ = worker.await;
    Ok("32 simultaneous ranges, configured 1s stalled read timeout, retry budget of two exhausted with no published file".into())
}

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
#[tokio::test]
async fn stalled_tls_connection_times_out() -> R<()> {
    let root = tempfile::tempdir()?;
    let s = open(root.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("https://{}/file", listener.local_addr()?);
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(1))
        .build()?;
    let w = s.start(&prepare_job(&url, "")?, client);
    timeout(Duration::from_secs(5), async {
        let request = network::get(&w, &url, None, "");
        let (result, socket) = tokio::join!(request, listener.accept());
        let _held = socket?;
        let error = result.err().expect("TLS handshake stalled");
        ensure!(error
            .downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_timeout));
        ensure!(network::retryable(&error) && w.live.connections.load(Relaxed) == 0);
        Ok(())
    })
    .await?
}

#[cfg(test)]
#[tokio::test]
async fn resume_rejects_stale_or_missing_bytes() -> R<()> {
    timeout(Duration::from_secs(10), async {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/file", listener.local_addr()?);
        for case in ["tag", "resource", "missing", "weak"] {
            let root = tempfile::tempdir()?;
            let s = open(root.path())?;
            std::fs::create_dir(&s.folder)?;
            {
                let mut db = s.db.lock().unwrap();
                enqueue(&mut db, &url, 0, "Main", false)?;
                let mut job = read(&db, 1)?;
                job.status = "Downloading".into();
                job.size = 5;
                job.done = 2;
                job.tag = if case == "tag" { "\"old\"" } else { "\"v\"" }.into();
                job.resource = if case == "resource" { format!("{url}/old") } else { url.clone() };
                if case != "missing" {
                    std::fs::write(job.partial(&s.folder), b"xx...")?;
                }
                save(&db, &job)?;
                db.execute("INSERT INTO segments(job,start,end,prefix_len,prefix_digest) VALUES(1,0,5,2,?)", [digest(b"xx")])?;
            }
            drop(s);
            let s = open(root.path())?;
            let task = tokio::spawn(run(s.clone()));
            let (mut probe, _) = receive(&listener).await?;
            let tag = if case == "weak" { "W/\"v\"" } else { "\"v\"" };
            probe.write_all(format!("HTTP/1.1 206 Partial Content\r\nETag: {tag}\r\nContent-Range: bytes 0-0/5\r\nContent-Length: 1\r\nConnection: close\r\n\r\nh").as_bytes()).await?;
            let (mut body, req) = receive(&listener).await?;
            if case == "weak" {
                ensure!(!req.contains("range:"));
                body.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").await?;
            } else {
                ensure!(req.contains("range: bytes=0-4\r\n"), "stale prefix reused for {case}");
                body.write_all(b"HTTP/1.1 206 Partial Content\r\nETag: \"v\"\r\nContent-Range: bytes 0-4/5\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").await?;
            }
            let job = status(&s, 1, "Complete").await?;
            ensure!(job.digest == digest(b"hello"));
            task.abort();
            let _ = task.await;
        }
        Ok(())
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn recovery_checks_publication_and_finishes_cleanup() -> R<()> {
    let root = tempfile::tempdir()?;
    let s = open(root.path())?;
    std::fs::create_dir(&s.folder)?;
    {
        let mut db = s.db.lock().unwrap();
        for state in ["Finalizing", "Cancelling", "Removing"] {
            enqueue(
                &mut db,
                &format!("http://127.0.0.1/{state}"),
                0,
                "Main",
                false,
            )?;
            let mut job = read(&db, db.last_insert_rowid())?;
            job.status = state.into();
            job.size = 5;
            job.done = 5;
            job.digest = digest(b"hello");
            std::fs::write(job.partial(&s.folder), b"wrong")?;
            save(&db, &job)?;
        }
    }
    drop(s);
    let s = open(root.path())?;
    let task = tokio::spawn(run(s.clone()));
    let job = status(&s, 1, "Failed").await?;
    ensure!(job.status.contains("SHA-256"));
    ensure!(!job.destination(&s.folder)?.exists());
    ensure!(std::fs::read(job.partial(&s.folder))? == b"wrong");
    ensure!(std::fs::read_dir(&s.folder)?.count() == 1);
    let list = jobs(&s.db.lock().unwrap())?;
    ensure!(list.len() == 2 && list[1].status == "Cancelled");
    // Even verified bytes must stay staged if Finalizing cannot be persisted.
    let part = job.partial(&s.folder);
    std::fs::write(&part, b"hello")?;
    s.db.lock().unwrap().execute_batch(
        "CREATE TEMP TRIGGER fail_publish BEFORE UPDATE ON jobs WHEN NEW.state='Finalizing'
         BEGIN SELECT RAISE(ABORT,'publication blocked'); END;",
    )?;
    ipc::handle(&s, "retry", json!(1))?;
    ensure!(status(&s, 1, "Failed")
        .await?
        .status
        .contains("publication blocked"));
    ensure!(std::fs::read(part)? == b"hello" && !job.destination(&s.folder)?.exists());
    s.db.lock()
        .unwrap()
        .execute_batch("DROP TRIGGER fail_publish")?;
    ipc::handle(&s, "retry", json!(1))?;
    status(&s, 1, "Complete").await?;
    task.abort();
    let _ = task.await;
    Ok(())
}

async fn integrity_check() -> R<String> {
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let state = open(root)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/sample", listener.local_addr()?);
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let existing = state.folder.join("sample");
    std::fs::write(&existing, b"keep me")?;
    let worker = tokio::spawn(run(state.clone()));
    let (mut probe, _) = receive(&listener).await?;
    probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/5\r\nETag: \"one\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\na").await?;
    let (mut changed, req) = receive(&listener).await?;
    ensure!(req.contains("if-range: \"one\""));
    changed.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4/5\r\nETag: \"two\"\r\nContent-Length: 5\r\nConnection: close\r\n\r\nwrong").await?;
    let (mut full, req) = receive(&listener).await?;
    ensure!(!req.contains("range:"));
    const FULL: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
    full.write_all(FULL).await?;
    let job = wait_for(&state, |j| j.status == "Complete").await?;
    ensure!(std::fs::read(existing)? == b"keep me");
    ensure!(job.digest == digest(b"hello"));
    ensure!(digest(&std::fs::read(state.folder.join(&job.name))?) == job.digest);

    // Absence of a strong validator forces one fresh, full response.
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let (mut probe, _) = receive(&listener).await?;
    probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/5\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").await?;
    let (mut full, req) = receive(&listener).await?;
    ensure!(!req.contains("range:"));
    full.write_all(FULL).await?;
    loop {
        if read(&state.db.lock().unwrap(), 2)?.status == "Complete" {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    ensure!(digest(&std::fs::read(state.folder.join("sample (2)"))?) == digest(b"hello"));
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let (mut socket, _) = receive(&listener).await?;
    socket
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await?;
    loop {
        if read(&state.db.lock().unwrap(), 3)?
            .status
            .starts_with("Failed")
        {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    ensure!(!state.folder.join("sample (3)").exists());
    state.config.lock().unwrap().0.retries = 0;
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let (mut truncated, _) = receive(&listener).await?;
    truncated
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort")
        .await?;
    truncated.shutdown().await?;
    drop(truncated);
    loop {
        if read(&state.db.lock().unwrap(), 4)?
            .status
            .starts_with("Failed")
        {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    ensure!(!state.folder.join("sample (3)").exists());
    worker.abort();
    let _ = worker.await;
    // Reopen the journal at both sides of the atomic rename.
    for renamed in [false, true] {
        let mut pending = job.clone();
        pending.status = "Finalizing".into();
        let dest = state.folder.join(&pending.name);
        if !renamed {
            publish::move_new(&dest, &pending.partial(&state.folder))?;
        }
        save(&state.db.lock().unwrap(), &pending)?;
        let restarted = open(root)?;
        let task = tokio::spawn(run(restarted.clone()));
        let finished = wait_for(&restarted, |j| j.status == "Complete").await?;
        ensure!(finished.name == pending.name && digest(&std::fs::read(dest)?) == digest(b"hello"));
        task.abort();
        let _ = task.await;
    }
    Ok("changed/missing validators, collision, permanent 404, truncated body rejected, SHA-256, pre/post rename recovery passed".into())
}

async fn checkpoint_check() -> R<String> {
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let state = open(root)?;
    state.config.lock().unwrap().0.origin = 2;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/parts", listener.local_addr()?);
    enqueue(&mut state.db.lock().unwrap(), &url, 0, "Main", false)?;
    let task = tokio::spawn(run(state.clone()));
    const PROBE: &[u8] = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/3145728\r\nETag: \"v\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx";
    let (mut probe, _) = receive(&listener).await?;
    probe.write_all(PROBE).await?;
    let mut held = vec![];
    for _ in 0..2 {
        held.push(receive(&listener).await?);
    }
    ensure!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());
    for _ in 0..20 {
        state.update(1, "Paused")?;
        state.update(1, "Queued")?;
    }
    state.update(1, "Paused")?;
    wait_for(&state, |j| {
        j.status == "Paused" && state.active.lock().unwrap().is_empty()
    })
    .await?;
    drop(held);
    task.abort();
    let _ = task.await;
    // Discard requests already queued by cancelled attempts before reopening.
    while let Ok(Ok(_)) = timeout(Duration::from_millis(50), listener.accept()).await {}
    // Simulate a crash after the last two segments committed, then damage the middle one.
    let mut job = read(&state.db.lock().unwrap(), 1)?;
    job.status = "Downloading".into();
    job.done = 2 * BLOCK;
    let mut bytes = vec![0; 3 * BLOCK as usize];
    bytes[2 * BLOCK as usize..].fill(3);
    std::fs::write(job.partial(&state.folder), &bytes)?;
    {
        let db = state.db.lock().unwrap();
        save(&db, &job)?;
        for n in 1..=2u64 {
            let hash = digest(&vec![n as u8 + 1; BLOCK as usize]);
            ensure!(
                db.execute(
                    "UPDATE segments SET digest=? WHERE job=1 AND start=?",
                    rusqlite::params![hash, n * BLOCK]
                )? == 1
            );
        }
    }
    drop(state);
    let restored = open(root)?;
    let task = tokio::spawn(run(restored.clone()));
    let (mut probe, _) = receive(&listener).await?;
    probe.write_all(PROBE).await?;
    let mut offsets = vec![];
    for _ in 0..2 {
        let (mut socket, req) = receive(&listener).await?;
        let start: u64 = req
            .split("range: bytes=")
            .nth(1)
            .unwrap()
            .split('-')
            .next()
            .unwrap()
            .parse()?;
        ensure!(
            start == 0 || start == BLOCK,
            "valid out-of-order segment downloaded again"
        );
        offsets.push(start);
        let end = start + BLOCK - 1;
        let header = format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/3145728\r\nETag: \"v\"\r\nContent-Length: {BLOCK}\r\nConnection: close\r\n\r\n");
        socket.write_all(header.as_bytes()).await?;
        let block = vec![(start / BLOCK + 1) as u8; BLOCK as usize];
        socket.write_all(&block).await?;
        bytes[start as usize..=end as usize].copy_from_slice(&block);
    }
    offsets.sort();
    ensure!(offsets == [0, BLOCK]);
    let done = wait_for(&restored, |j| j.status == "Complete").await?;
    ensure!(digest(&std::fs::read(restored.folder.join(done.name))?) == digest(&bytes));
    task.abort();
    Ok("20 rapid pause/resumes, origin ceiling, out-of-order reuse and damaged segment repair with SHA-256 passed".into())
}

// This helper runs only in a separate debug executable, with a fresh SQLite
// database and a loopback fixture. It deliberately skips all Rust destructors.
#[cfg(debug_assertions)]
pub fn crash_child(args: &[String]) -> R<()> {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .canonicalize()?;
    let root = PathBuf::from(&args[2]).canonicalize()?;
    ensure!(root.parent() == Some(base.as_path()));
    ensure!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("hyper-crash-"));
    let port = args[3].parse::<u16>()?;
    std::fs::create_dir(root.join("Hyper"))?;
    std::fs::File::create_new(root.join("test.sqlite"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let app = open(&root)?;
        let url = format!("http://127.0.0.1:{port}/interrupted.bin");
        enqueue(&mut app.db.lock().unwrap(), &url, 0, "Main", false)?;
        let _runner = tokio::spawn(run(app.clone()));
        timeout(Duration::from_secs(5), wait_for(&app, |j| j.done == BLOCK)).await??;
        std::process::exit(73)
    })
}

#[cfg(all(debug_assertions, not(test)))]
async fn process_restart() -> R<&'static str> {
    let folder = tempfile::Builder::new()
        .prefix("hyper-crash-")
        .tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let gate = Arc::new(AtomicU64::new(BLOCK));
    let seen = Arc::new(AtomicU64::new(0));
    let (limit, requests) = (gate.clone(), seen.clone());
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, limit.clone(), requests.clone()));
        }
    });
    let status = tokio::process::Command::new(std::env::current_exe()?)
        .arg("--test-interrupted-transfer")
        .arg(folder.path())
        .arg(port.to_string())
        .kill_on_drop(true)
        .status()
        .await?;
    ensure!(
        status.code() == Some(73),
        "Child did not reach its checkpoint: {status}"
    );
    let state = open(folder.path())?;
    ensure!(read(&state.db.lock().unwrap(), 1)?.done == BLOCK);
    gate.store(SIZE, Relaxed);
    let runner = tokio::spawn(run(state.clone()));
    let job = wait_for(&state, |j| j.status == "Complete").await?;
    runner.abort();
    server.abort();
    let expected: Vec<_> = (1..=8u8).flat_map(|n| vec![n; BLOCK as usize]).collect();
    ensure!(digest(&std::fs::read(state.folder.join(job.name))?) == digest(&expected));
    Ok("abrupt child process exit after 1 MiB, SQLite reopen and 8 MiB SHA-256 passed")
}

async fn benchmark() -> R<Vec<u128>> {
    let temp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    std::fs::create_dir(temp.path().join("Hyper"))?;
    let state = open(temp.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(
                socket,
                Arc::new(AtomicU64::new(SIZE)),
                Arc::new(AtomicU64::new(0)),
            ));
        }
    });
    let expected: Vec<_> = (1..=8u8).flat_map(|n| vec![n; BLOCK as usize]).collect();
    let expected = digest(&expected);
    let mut times = Vec::new();
    for id in 1..=5 {
        let mut job = {
            let mut db = state.db.lock().unwrap();
            enqueue(
                &mut db,
                &format!("http://{addr}/bench{id}"),
                0,
                "Main",
                false,
            )?;
            read(&db, id)?
        };
        job.status = "Downloading".into();
        save(&state.db.lock().unwrap(), &job)?;
        let client = state.config.lock().unwrap().1.clone();
        let worker = state.start(&job, client);
        let start = std::time::Instant::now();
        engine::transfer(worker, job, 8).await?;
        times.push(start.elapsed().as_millis());
        let done = read(&state.db.lock().unwrap(), id)?;
        ensure!(done.digest == expected && done.status == "Complete");
        ensure!(digest(&std::fs::read(state.folder.join(done.name))?) == expected);
    }
    server.abort();
    Ok(times)
}

async fn status(s: &Shared, id: i64, prefix: &str) -> R<Job> {
    timeout(Duration::from_secs(4), async {
        loop {
            let job = read(&s.db.lock().unwrap(), id)?;
            if job.status.starts_with(prefix) {
                return Ok(job);
            }
            sleep(Duration::from_millis(15)).await;
        }
    })
    .await?
}

async fn management_check() -> R<&'static str> {
    use ipc::handle;
    use management::External;
    let tmp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = tmp.path();
    let state = open(root)?;
    let default = root.join("資料");
    let custom = root.join("ส่วนตัว");
    let mut options = json!(Settings::default());
    options["directory"] = json!(default);
    handle(&state, "settings", options)?;
    ensure!(management::default_folder(&open(root)?.db.lock().unwrap())? == Some(default.clone()));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let link = format!("http://{address}/%E2%9C%93.txt");
    let add = json!({"url":link});
    handle(&state, "add", add.clone())?;
    ensure!(read(&state.db.lock().unwrap(), 1)?.name == "✓.txt");
    ensure!(handle(&state, "add", json!({"url":link,"name":"../other"})).is_err());
    ensure!(
        management::disposition("attachment; filename=\"résumé; 1.pdf\"").as_deref()
            == Some("résumé; 1.pdf")
    );
    ensure!(management::disposition("attachment; filename*=UTF-8''..%2Fescape").is_none());
    let user_name = "รายงาน ✓.txt";
    handle(
        &state,
        "add",
        json!({"url":link,"name":user_name,"directory":custom}),
    )?;
    let ids = json!([1, 2]);
    handle(&state, "pause", ids.clone())?;
    ensure!(jobs(&state.db.lock().unwrap())?
        .iter()
        .all(|j| j.status == "Paused"));
    handle(&state, "resume", ids)?;
    ensure!(jobs(&state.db.lock().unwrap())?
        .iter()
        .all(|j| j.status == "Queued"));
    let old = default.join("文書.txt");
    std::fs::write(&old, b"original")?;
    let runner = tokio::spawn(run(state.clone()));
    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=old.txt; filename*=UTF-8''%E6%96%87%E6%9B%B8.txt\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
    for _ in 0..2 {
        let (mut stream, _) = receive(&listener).await?;
        stream.write_all(OK).await?;
    }
    let first = status(&state, 1, "Complete").await?;
    let second = status(&state, 2, "Complete").await?;
    ensure!(first.name == "文書 (1).txt" && second.name == user_name);
    let first_path = default.join(&first.name);
    let second_path = custom.join(user_name);
    ensure!(std::fs::read(&old)? == b"original");
    ensure!(std::fs::read(&first_path)? == b"hello" && std::fs::read(&second_path)? == b"hello");
    // Assert the exact OS requests without launching external apps or changing the clipboard.
    ensure!(management::external(&state, 1, "open")? == External::Open(first_path.clone()));
    let moved = default.join("moved.txt");
    std::fs::rename(&first_path, &moved)?;
    ensure!(management::external(&state, 1, "open").is_err());
    ensure!(management::external(&state, 1, "folder")? == External::Open(default.clone()));
    std::fs::rename(&moved, &first_path)?;
    ensure!(management::external(&state, 2, "folder")? == External::Open(custom.clone()));
    ensure!(management::external(&state, 1, "copy")? == External::Copy(link.clone()));
    ensure!(handle(&state, "delete", json!({"id":1,"confirmed":false})).is_err());
    ensure!(first_path.exists());
    handle(&state, "delete", json!({"id":1,"confirmed":true}))?;
    ensure!(!first_path.exists() && management::external(&state, 1, "open").is_err());
    handle(&state, "remove", json!([1, 2]))?;
    ensure!(jobs(&state.db.lock().unwrap())?.is_empty() && second_path.exists());

    handle(&state, "add", add.clone())?;
    let (mut failed, _) = receive(&listener).await?;
    failed
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await?;
    status(&state, 3, "Failed").await?;
    handle(&state, "retry", json!(3))?;
    let (mut retry, _) = receive(&listener).await?;
    retry.write_all(OK).await?;
    status(&state, 3, "Complete").await?;

    handle(&state, "add", add.clone())?;
    let (mut slow, _) = receive(&listener).await?;
    slow.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n")
        .await?;
    slow.write_all(&vec![7; 300_000]).await?;
    let active = status(&state, 4, "Downloading").await?;
    let part = active.partial(&state.folder);
    while !part.exists() || part.metadata()?.len() == 0 {
        sleep(Duration::from_millis(15)).await;
    }
    handle(&state, "add", json!({"url":link,"at":now()+500}))?;
    handle(&state, "cancel", json!([4, 5]))?;
    status(&state, 4, "Cancelled").await?;
    status(&state, 5, "Cancelled").await?;
    ensure!(!part.exists());
    let count: i64 = state.db.lock().unwrap().query_row(
        "SELECT count(*) FROM segments WHERE job=4",
        [],
        |r| r.get(0),
    )?;
    ensure!(count == 0);
    handle(&state, "remove", json!([4, 5]))?;
    ensure!(jobs(&state.db.lock().unwrap())?.len() == 1);
    runner.abort();
    let _ = runner.await;
    Ok("Unicode names, overrides, folder persistence, collisions, delete confirmation, retry, bulk pause/resume/cancel/remove and partial cleanup passed; open/folder/copy targets checked without OS side effects")
}

#[cfg(not(test))]
async fn pipe_check() -> R<()> {
    use std::process::Stdio;
    let root = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let ticket = "c".repeat(32);
    for (args, message) in [
        (vec![registration::chrome_origin()?], json!({"op":"ping"})),
        (
            vec!["dev.hyper.json".into(), "brook@local.download".into()],
            json!({"op":"ping"}),
        ),
        (
            vec![registration::chrome_origin()?],
            json!({"op":"prepare","token":ticket,"url":"https://example.invalid/file","name":"file","size":10,"meta":{}}),
        ),
        (
            vec![registration::chrome_origin()?],
            json!({"op":"commit","token":ticket,"later":true}),
        ),
    ] {
        let mut process = tokio::process::Command::new(std::env::current_exe()?)
            .args(args)
            .env(
                if cfg!(windows) {
                    "LOCALAPPDATA"
                } else {
                    "HOME"
                },
                root.path(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = process.stdin.take().unwrap();
        let data = serde_json::to_vec(&message)?;
        input.write_all(&(data.len() as u32).to_ne_bytes()).await?;
        input.write_all(&data).await?;
        drop(input);
        let result = timeout(Duration::from_secs(4), process.wait_with_output()).await??;
        ensure!(
            result.status.success() && result.stdout.len() > 4,
            "Missing native pipe response"
        );
        let n = u32::from_ne_bytes(result.stdout[..4].try_into()?) as usize;
        ensure!(n == result.stdout.len() - 4);
        let response: Value = serde_json::from_slice(&result.stdout[4..])?;
        ensure!(response["ok"] == true);
        if message["op"] == "prepare" {
            ensure!(response["accepted"] == true && response["token"] == ticket);
        } else {
            ensure!(response["running"] == false);
        }
    }
    let db = database(root.path().join(".brook/history.sqlite"))?;
    ensure!(jobs(&db)?.len() == 1 && read(&db, 1)?.status == "Paused");
    Ok(())
}

async fn browser_check() -> R<&'static str> {
    registration::verify()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let site = format!(
        "http://{}/test?download=1&version=42",
        listener.local_addr()?
    );
    ensure!(
        bridge::verify("https://example.invalid/test?token=secret", 5, "\"v1\"")
            .await
            .is_err()
    );
    for (tag, expected) in [("v1", true), ("v2", false)] {
        let url = site.clone();
        let check = tokio::spawn(async move { bridge::verify(&url, 5, "\"v1\"").await });
        let (mut socket, req) = timeout(Duration::from_secs(6), receive(&listener)).await??;
        ensure!(
            req.contains("/test?download=1&version=42")
                && req.contains("range: bytes=0-0")
                && req.contains("if-match:")
        );
        socket.write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/5\r\nETag: \"{tag}\"\r\nContent-Length: 1\r\n\r\na").as_bytes()).await?;
        ensure!(check.await?.is_ok() == expected);
    }
    #[cfg(not(test))]
    pipe_check().await?;
    let folder = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let root = folder.path();
    std::fs::create_dir(root.join("Hyper"))?;
    let state = open(root)?;
    let ticket = "ticket=isolated-test-only";
    let request = json!({
        "op":"prepare","token":"a".repeat(32),"url":"https://download.invalid/a?signature=private",
        "name":"test.bin","size":5,"meta":{"cookie":ticket,"authorized":true,
          "referer":"https://download.invalid/origin?secret=hidden"}
    });
    {
        let mut db = state.db.lock().unwrap();
        let submit = |db: &mut Connection, msg: &Value| {
            bridge::request(db, msg.to_string().as_bytes(), false)
        };
        ensure!(submit(&mut db, &request)?["accepted"] == true);
        ensure!(submit(&mut db, &request)?["accepted"] == true);
        let mut duplicate = request.clone();
        duplicate["token"] = json!("b".repeat(32));
        ensure!(submit(&mut db, &duplicate)?["duplicate"] == true && jobs(&db)?.len() == 1);
        for meta in [
            json!({"authorization":"x"}),
            json!({"cookie":ticket}),
            json!({"language":"abc\r\nX-test: test"}),
            json!({"referer":"https://other.invalid/"}),
        ] {
            duplicate["meta"] = meta;
            ensure!(submit(&mut db, &duplicate).is_err());
        }
        let row: String = db.query_row("SELECT data FROM jobs WHERE id=1", [], |r| r.get(0))?;
        ensure!(
            !row.contains(ticket)
                && !row.contains("signature")
                && !row.contains("download.invalid")
        );
        let saved = read(&db, 1)?;
        ensure!(
            saved.status == "Review"
                && saved.meta.cookie == ticket
                && !saved.meta.referer.contains('?')
        );
        ensure!(bridge::frame(&mut db, &65537u32.to_ne_bytes()[..], Vec::new(), false).is_err());
        let later = json!({"op":"commit","token":"a".repeat(32),"later":true});
        submit(&mut db, &later)?;
        ensure!(read(&db, 1)?.status == "Paused");
    }
    let view = ipc::handle(&state, "list", Value::Null)?.to_string();
    ensure!(!view.contains(ticket) && !view.contains("signature="));
    // A synthetic cookie on a loopback worker tests actual header transport without browser credentials.
    let first = TcpListener::bind("127.0.0.1:0").await?;
    let other = TcpListener::bind("127.0.0.1:0").await?;
    let local = format!("http://{}/authorized", first.local_addr()?);
    let final_url = format!("http://{}/safe", other.local_addr()?);
    let mut fake = read(&state.db.lock().unwrap(), 1)?;
    fake.url = local.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let w = state.start(&fake, client);
    let transport = tokio::spawn(async move {
        let (r, _) = network::get(&w, &local, None, "").await?;
        anyhow::ensure!(r.bytes().await?.as_ref() == b"hello");
        Ok::<_, anyhow::Error>(())
    });
    let (mut from, headers) = receive(&first).await?;
    ensure!(
        headers.contains(ticket) && headers.contains("referer: https://download.invalid/origin")
    );
    from.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {final_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let (mut to, headers) = receive(&other).await?;
    ensure!(!headers.contains("cookie:") && !headers.contains("referer:"));
    to.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nhello")
        .await?;
    transport.await??;
    state.active.lock().unwrap().remove(&1);
    let mut expired = read(&state.db.lock().unwrap(), 1)?;
    expired.status = "Failed · HTTP 403".into();
    expired.resource = expired.url.clone();
    expired.tag = "\"old\"".into();
    expired.done = 5;
    std::fs::write(expired.partial(&state.folder), b"wrong")?;
    {
        let db = state.db.lock().unwrap();
        save(&db, &expired)?;
        db.execute(
            "INSERT INTO segments(job,start,end,digest) VALUES(1,0,5,?)",
            [digest(b"wrong")],
        )?;
    }
    let new_url = format!("{final_url}?signature=new");
    ipc::handle(
        &state,
        "refresh",
        json!({"id":1,"url":new_url,"meta":{"accept":"application/octet-stream"}}),
    )?;
    let refreshed = read(&state.db.lock().unwrap(), 1)?;
    ensure!(refreshed.original == expired.url && refreshed.meta.cookie.is_empty());
    ipc::handle(&state, "resume", json!(1))?;
    let runner = tokio::spawn(run(state.clone()));
    let (mut probe, request) = receive(&other).await?;
    ensure!(request.contains("signature=new") && !request.contains("cookie:"));
    probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/5\r\nETag: \"old\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\nh").await?;
    let (mut segment, request) = receive(&other).await?;
    ensure!(request.contains("range: bytes=0-4"));
    segment.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4/5\r\nETag: \"old\"\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").await?;
    let done = status(&state, 1, "Complete").await?;
    ensure!(done.digest == digest(b"hello"));
    #[cfg(windows)]
    {
        let mut zone = done.destination(&state.folder)?.into_os_string();
        zone.push(":Zone.Identifier");
        ensure!(std::fs::read_to_string(zone)?.contains("ZoneId=3"));
    }
    runner.abort();
    Ok("native manifests, duplicate/invalid requests, encryption, synthetic authorization, redirect isolation and expired link replacement passed")
}

// Debug-only desktop test. Use the real embedded pages, two independent host
// connections and an isolated profile. No browser registration or user history.
#[cfg(debug_assertions)]
pub async fn confirmation_windows(desktop: &tauri::AppHandle, s: &Shared) -> R<()> {
    const LAYOUT: &str = r#"
      const root = document.querySelector('.transfer-window');
      const body = root.querySelector(':scope > div'), footer = root.querySelector('footer');
      const w = root.clientWidth, h = root.clientHeight;
      for (const [width,height,scale] of [[w,h,1],[500,410,1.25],[440,360,1.5],[760,760,1]]) {
        root.style.cssText = 'width:'+width+'px;height:'+height+'px;zoom:'+scale;
        if ([root,body,footer].some(el=>el.scrollWidth>el.clientWidth+1)
            || footer.scrollHeight>footer.clientHeight+1
            || footer.getBoundingClientRect().bottom>root.getBoundingClientRect().bottom+1
            || (height>=600 && width>=580 && body.scrollHeight>body.clientHeight+1))
          throw Error('Window overflow');
      }
      root.removeAttribute('style');
    "#;
    timeout(Duration::from_secs(45), async {
        let path = PathBuf::from(s.db.lock().unwrap().path().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let site = format!("http://{}",listener.local_addr()?);
        let host = |message: Value| {
            let path = path.clone();
            tokio::task::spawn_blocking(move || {
                bridge::request(&mut database(path)?, message.to_string().as_bytes(), true)
            })
        };
        let mut replies = Vec::new();
        let query = format!("?{}", format!("file={}&", "a".repeat(150)).repeat(8).trim_end_matches('&'));
        let mut cfg = json!(Settings::default());
        cfg["directory"] = json!(s.folder.join("nested-folder-".repeat(3)));
        cfg["categories"] = json!({"Music":s.folder.join("Music")});
        cfg["theme"] = json!("dark");
        cfg["notifications"]["failed"] = json!(false);
        ipc::handle(s,"settings",cfg)?;
        for n in 1..=2 {
            let name = format!("window-{n}-{}.txt","long".repeat(18));
            replies.push(host(json!({"op":"prompt","token":n.to_string().repeat(32),
                "offer":{"site":site,"url":format!("{site}/window-{n}.txt{query}"),"name":name,"intercepted":false}})));
        }
        // A HEAD request is issued by each webview only after preview IPC.
        for _ in 0..2 {
            let (mut stream, request) = receive(&listener).await?;
            ensure!(request.starts_with("head /window-"));
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n").await?;
        }
        let (first, second) = {
            let db = s.db.lock().unwrap();
            let id = |n: u32| db.query_row("SELECT id FROM confirmations WHERE token=?",
                [n.to_string().repeat(32)], |r| r.get::<_,i64>(0));
            (id(1)?, id(2)?)
        };
        let window = |id| desktop.get_webview_window(&format!("confirm-{id}"));
        window(first).ok_or_else(|| anyhow::anyhow!("First window missing"))?.close()?;
        ensure!(replies.remove(0).await??["ok"] == false);
        let win = window(second).ok_or_else(|| anyhow::anyhow!("Second window missing"))?;
        win.eval(format!("(()=>{{{LAYOUT} if(document.documentElement.dataset.theme==='dark') document.querySelector('button[type=submit]').click()}})()"))?;
        let answer = replies.remove(0).await??;
        ensure!(answer["choice"] == "now");
        let accepted = host(json!({"op":"prepare","token":answer["token"],"confirmed":true,
            "url":format!("{site}/window-2.txt{query}"),"name":"window-2.txt","meta":{}})).await??;
        ensure!(accepted["accepted"] == true);
        host(json!({"op":"commit","token":answer["token"],"later":false})).await??;
        let (mut stream, _) = receive(&listener).await?;
        stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n").await?;
        while desktop.get_webview_window("progress-1").is_none() {
            sleep(Duration::from_millis(50)).await;
        }
        let progress = desktop.get_webview_window("progress-1").unwrap();
        // Signal successful layout checks through the isolated job's own limit.
        progress.eval(format!(r#"(()=>{{const timer=setInterval(()=>{{
            if (document.documentElement.dataset.theme !== 'dark' ||
                !document.querySelector('.indeterminate') || !document.querySelector('svg[role=img]')) return;
            clearInterval(timer);
            {LAYOUT}
            window.__TAURI_INTERNALS__.invoke('action',{{op:'limit',arg:{{id:1,kib:512}}}});
        }},100)}})()"#))?;
        while progress::limit(&s.db.lock().unwrap(),1)? != 512 {
            sleep(Duration::from_millis(50)).await;
        }
        let settings = || desktop.get_webview_window("settings");
        ipc::handle(s, "openSettings", Value::Null)?;
        let prefs = settings().unwrap();
        prefs.minimize()?;
        ipc::handle(s, "openSettings", Value::Null)?;
        ensure!(prefs == settings().unwrap());
        prefs.set_size(tauri::LogicalSize::new(640.,440.))?;
        prefs.eval(r#"(async()=>{
            const wait=()=>new Promise(r=>setTimeout(r,50));
            const button=name=>[...document.querySelectorAll('button')].find(b=>b.textContent===name);
            while(!button('Apply') || document.documentElement.dataset.theme!=='dark') await wait();
            if(!button('Apply').disabled)return;
            try { await window.__TAURI_INTERNALS__.invoke('action',{op:'list',arg:{}}); return } catch {}
            for(const b of document.querySelectorAll('nav button')){
                b.click(); await wait();
                const main=document.querySelector('main'),footer=document.querySelector('footer');
                if(main.scrollWidth>main.clientWidth+1 || footer.getBoundingClientRect().bottom>innerHeight+1)return;
            }
            button('Restore defaults').click(); await wait();
            if(!document.querySelector('dialog[open]'))return;
            button('Go back').click(); await wait();
            button('Connection').click(); await wait();
            const maximum=()=>document.querySelector('[data-setting=maximum] input');
            maximum().stepDown(25); maximum().dispatchEvent(new Event('input',{bubbles:true})); await wait();
            button('General').click(); await wait();
            button('Apply').click(); await wait();
            if(!document.querySelector('main [role=alert]'))return;
            maximum().stepUp(25); maximum().dispatchEvent(new Event('input',{bubbles:true})); await wait();
            button('Progress Windows').click(); await wait();
            const boxes=document.querySelectorAll('input[type=checkbox]');
            boxes[3].click(); await wait();
            button('Apply').click();
            while(!button('Apply').disabled || button('Cancel').disabled) await wait();
            boxes[2].click(); await wait();
            window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'})); await wait();
            if(!document.querySelector('dialog[open]'))return;
            button('Go back').click(); await wait();
            window.dispatchEvent(new Event('settings-close')); await wait();
            if(!document.querySelector('dialog[open]'))return;
            button('Go back').click(); await wait();
            button('Cancel').click();
        })()"#)?;
        while settings().is_some() {
            sleep(Duration::from_millis(50)).await;
        }
        let saved = s.config.lock().unwrap().0.progress;
        ensure!(!saved.remember_bounds && saved.close_on_complete);
        ensure!(desktop.get_webview_window("progress-1").is_some());
        ensure!(read(&s.db.lock().unwrap(),1)?.status == "Downloading");
        // Reopen before the completion checkbox changes in another window.
        ipc::handle(s, "openSettings", Value::Null)?;
        settings().unwrap().eval(r#"(async()=>{
            const wait=()=>new Promise(r=>setTimeout(r,50));
            const button=name=>[...document.querySelectorAll('button')].find(b=>b.textContent===name);
            while(!button('Progress Windows'))await wait();
            button('Progress Windows').click(); await wait();
            const progress=document.querySelectorAll('input[type=checkbox]');
            if(progress[3].checked || !progress[2].checked)return;
            progress[3].click(); await wait();
            button('Notifications').click(); await wait();
            const boxes=document.querySelectorAll('input[type=checkbox]');
            while(boxes[0].checked)await wait();
            button('Appearance').click(); await wait();
            document.querySelector('input[value=light]').click(); await wait();
            button('OK').click();
        })()"#)?;
        stream.write_all(b"0\r\n\r\n").await?;
        let job = status(s, 1, "Complete").await?;
        ensure!(job.category == "Documents" && std::fs::read(job.destination(&s.folder)?)? == b"hello");
        while desktop.get_webview_window("complete-1").is_none()
            || desktop.get_webview_window("progress-1").is_some()
            || window(first).is_some() || window(second).is_some() {
            sleep(Duration::from_millis(50)).await;
        }
        let complete = desktop.get_webview_window("complete-1").unwrap();
        ipc::handle(s, "progress", json!(1))?;
        let progress = desktop.get_webview_window("progress-1").unwrap();
        // Change the theme with all three windows open. Require an acknowledgement
        // from the rendered page in each window using only its permitted actions.
        complete.eval(format!(r#"(()=>{{const timer=setInterval(()=>{{
            if (document.documentElement.dataset.theme !== 'dark' ||
                !document.body.innerText.includes('SHA-256 verified') ||
                !document.body.innerText.includes('Plain Text')) return;
            clearInterval(timer);
            {LAYOUT}
            document.querySelector('input[type=checkbox]').click();
        }},100)}})()"#))?;
        while s.config.lock().unwrap().0.notifications.dialog || settings().is_some() {
            sleep(Duration::from_millis(50)).await;
        }
        let mut next = s.config.lock().unwrap().0;
        ensure!(next.theme == settings::Theme::Light && next.progress.remember_bounds);
        for (window, command) in [
            (desktop.get_webview_window("main").unwrap(), "window.__TAURI_INTERNALS__.invoke('action',{op:'rate',arg:13})"),
            (progress.clone(), "window.__TAURI_INTERNALS__.invoke('action',{op:'limit',arg:{id:1,kib:256}})"),
            (complete, "document.querySelector('footer button').click()"),
        ] {
            window.eval(format!(r#"(()=>{{const timer=setInterval(()=>{{
                if (document.documentElement.dataset.theme !== 'light' ||
                    getComputedStyle(document.body).backgroundColor !== 'rgb(247, 249, 250)') return;
                clearInterval(timer);
                {command}
            }},100)}})()"#))?;
        }
        while desktop.get_webview_window("complete-1").is_some() || s.rate.get() != 13
            || progress::limit(&s.db.lock().unwrap(), 1)? != 256 {
            sleep(Duration::from_millis(50)).await;
        }
        ensure!(read(&s.db.lock().unwrap(),1)?.status == "Complete");
        ensure!(!Settings::load(&s.db.lock().unwrap())?.notifications.dialog);

        // Finish two live transfers together. Automatic progress cleanup must
        // leave both completion windows and their records independent.
        next.progress.close_on_complete = false;
        next.notifications.dialog = true;
        next.theme = settings::Theme::System;
        ipc::handle(s, "settings", json!(next))?;
        ipc::handle(s, "rate", json!(0))?;
        let main=desktop.get_webview_window("main").unwrap();
        main.eval(r#"(async()=>{
            const wait=()=>new Promise(r=>setTimeout(r,30));
            const dialog=()=>document.querySelector('dialog[open]');
            const button=text=>[...(dialog()||document).querySelectorAll('button')].find(b=>b.textContent===text);
            const click=async text=>{
                while(!button(text)||button(text).disabled)await wait();
                button(text).click(); await wait();
            };
            await click('Batch downloads');
            const enter=async value=>{
                const input=dialog().querySelector('textarea');
                Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,value);
                input.dispatchEvent(new Event('input',{bubbles:true})); await wait();
            };
            await enter(Array.from({length:500},(_,i)=>'SITE/'+i+'.zip').join('\n'));
            await click('Review downloads');
            await click('Configure');
            while(!button('Add 500 downloads'))await wait();
            if(dialog().querySelectorAll('ul li').length!==500)return;
            await click('Cancel');
            await click('Batch downloads');
            if(dialog().querySelector('textarea').value)return;
            await enter('SITE/2.txt?sig=private\nbad\nSITE/2.txt?sig=private\nSITE/3.txt');
            if(!dialog().innerText.includes('1 invalid · 1 duplicate'))return;
            await click('Remove invalid');
            await click('Review downloads');
            await click('Deselect all');
            if(!button('Configure').disabled || dialog().innerText.includes('sig=private'))return;
            await click('Select all');
            await click('Edit links');
            await click('Review downloads');
            await click('Configure');
            while(!button('Add 2 downloads'))await wait();
            if(dialog().scrollWidth>dialog().clientWidth+1)return;
            const submit=button('Add 2 downloads');
            submit.click(); submit.click();
        })()"#.replace("SITE",&site))?;
        let (mut a, req_a) = receive(&listener).await?;
        let (mut b, req_b) = receive(&listener).await?;
        ensure!(req_a.starts_with("get ") && req_b.starts_with("get "));
        ensure!(jobs(&s.db.lock().unwrap())?.len()==3);
        let present = |label: &str| desktop.get_webview_window(label).is_some();
        while !present("progress-2") || !present("progress-3") {
            sleep(Duration::from_millis(50)).await;
        }
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        tokio::try_join!(a.write_all(response), b.write_all(response))?;
        while !present("complete-2") || !present("complete-3")
            || present("progress-2") || present("progress-3") {
            sleep(Duration::from_millis(50)).await;
        }
        ensure!(!present("complete-1"));
        ensure!(present("progress-1"));
        progress.close()?;
        for id in [2, 3] {
            let win = desktop.get_webview_window(&format!("complete-{id}")).unwrap();
            win.eval(r#"(()=>{const timer=setInterval(()=>{
                const system=matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light';
                if(document.documentElement.dataset.theme!==system ||
                    !document.body.innerText.includes('SHA-256 verified')) return;
                clearInterval(timer);
                window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}));
            },100)})()"#)?;
        }
        while present("complete-2") || present("complete-3") {
            sleep(Duration::from_millis(50)).await;
        }
        ensure!(jobs(&s.db.lock().unwrap())?.iter().all(completion::verified));
        for id in [4,5] {
            ipc::handle(s,"add",json!({"url":format!("{site}/pending-{id}"),"at":now()+3600}))?;
        }
        desktop.get_webview_window("main").unwrap().eval(r#"(()=>{
            const timer=setInterval(async()=>{
                const rows=document.querySelectorAll('input[aria-label^="Select pending-"]');
                if(rows.length!==2)return;
                clearInterval(timer);
                const click=async text=>{
                    const root=document.querySelector('dialog[open]') || document.querySelector('[title="Clear selection"]').parentElement;
                    [...root.querySelectorAll('button')].find(b=>b.textContent===text).click();
                    await new Promise(requestAnimationFrame);
                };
                rows.forEach(row=>row.click());
                await new Promise(requestAnimationFrame);
                await click('Remove');
                if(document.querySelectorAll('dialog[open] li').length!==2)return;
                await click('Go back');
                await click('Cancel');
                if(document.querySelectorAll('dialog[open] li').length!==2)return;
                await click('Cancel downloads');
            },100);
        })()"#)?;
        for id in [4,5] {
            status(s,id,"Cancelled").await?;
        }
        Ok(())
    }).await?
}

#[cfg(test)]
#[test]
fn simultaneous_host_connections_reopen_the_same_profile() -> R<()> {
    let dir = tempfile::tempdir()?;
    let desktop = open(dir.path())?;
    let path = dir.path().join("test.sqlite");
    let barrier = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        let handles = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    for _ in 0..8 {
                        let db = database(path.clone())?;
                        ensure!(Settings::load(&db)? == Settings::default());
                    }
                    Ok::<_, anyhow::Error>(())
                })
            })
            .collect::<Vec<_>>();
        for thread in handles {
            thread.join().unwrap()?;
        }
        Ok::<_, anyhow::Error>(())
    })?;
    ensure!(jobs(&desktop.db.lock().unwrap())?.is_empty());
    Ok(())
}

#[cfg(test)]
#[test]
fn deletion_requires_saved_hash_and_unchanged_contents() -> R<()> {
    let dir = tempfile::tempdir()?;
    let s = open(dir.path())?;
    std::fs::create_dir(&s.folder)?;
    enqueue(
        &mut s.db.lock().unwrap(),
        "https://example.invalid/file",
        0,
        "Main",
        false,
    )?;
    let mut job = read(&s.db.lock().unwrap(), 1)?;
    job.status = "Complete".into();
    job.size = 5;
    job.done = 5;
    let path = job.destination(&s.folder)?;
    std::fs::write(&path, b"other")?;
    for hash in [String::new(), digest(b"hello")] {
        job.digest = hash;
        save(&s.db.lock().unwrap(), &job)?;
        ensure!(management::delete(&s, 1, true).is_err());
        ensure!(std::fs::read(&path)? == b"other");
        ensure!(read(&s.db.lock().unwrap(), 1)?.status == "Complete");
    }
    std::fs::write(&path, b"hello")?;
    management::delete(&s, 1, true)?;
    ensure!(!path.try_exists()? && read(&s.db.lock().unwrap(), 1)?.status == "Deleted");
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn changing_global_speed_wakes_active_downloads() -> R<()> {
    let dir = tempfile::tempdir()?;
    let s = open(dir.path())?;
    let w = s.start(&Job::default(), reqwest::Client::new());
    ipc::handle(&s, "rate", json!(1))?;
    network::pace(&w, 32768).await;
    let wait = network::pace(&w, 32768);
    tokio::pin!(wait);
    ensure!(timeout(Duration::from_millis(20), &mut wait).await.is_err());
    ipc::handle(&s, "rate", json!(0))?;
    timeout(Duration::from_secs(1), wait).await?;
    Ok(())
}

#[cfg(test)]
#[test]
fn terminal_events_require_a_new_joined_publication() -> R<()> {
    use completion::Event;
    let dir = tempfile::tempdir()?;
    let s = open(dir.path())?;
    std::fs::create_dir(&s.folder)?;
    let claim = || -> R<(Job, Arc<Worker>)> {
        let mut db = s.db.lock().unwrap();
        enqueue(&mut db, "https://example.invalid/file", 0, "Main", false)?;
        let mut job = read(&db, db.last_insert_rowid())?;
        job.status = "Downloading".into();
        job.done = 5;
        job.size = 5;
        save(&db, &job)?;
        let client = s.config.lock().unwrap().1.clone();
        Ok((job.clone(), s.start(&job, client)))
    };
    let (mut a, first) = claim()?;
    let (mut b, second) = claim()?;
    for (job, worker) in [(&mut a, first), (&mut b, second)] {
        let part = job.partial(&s.folder);
        std::fs::write(&part, b"hello")?;
        job.digest = publish::file_digest(&part, 5)?;
        publish::finish(&worker, job, &part)?;
    }
    for job in [b, a] {
        let id = job.id;
        ensure!(management::joined(&s, id, Ok(()))? == Some(Event::Completed(id, job.name)));
        ensure!(management::joined(&s, id, Ok(()))?.is_none());
    }
    let (mut corrupt, worker) = claim()?;
    let part = corrupt.partial(&s.folder);
    std::fs::write(&part, b"hello")?;
    corrupt.digest = "0".repeat(64);
    let outcome = publish::finish(&worker, &mut corrupt, &part);
    ensure!(outcome.is_err());
    let id = corrupt.id;
    ensure!(management::joined(&s, id, outcome)? == Some(Event::Failed(id, corrupt.name)));
    ensure!(read(&s.db.lock().unwrap(), id)?
        .status
        .starts_with("Failed"));
    let (cancel, _worker) = claim()?;
    management::stop(&s, cancel.id, false)?;
    ensure!(management::joined(&s, cancel.id, Err(engine::Stopped.into()))?.is_none());
    ensure!(read(&s.db.lock().unwrap(), cancel.id)?.status == "Cancelled");
    let restarted = open(dir.path())?;
    ensure!(management::joined(&restarted, 1, Ok(()))?.is_none());
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn confirmation_handoff() -> R<()> {
    timeout(Duration::from_secs(12), async {
        let tmp = tempfile::tempdir()?;
        let s = open(tmp.path())?;
        let path = tmp.path().join("test.sqlite");
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let site = format!("http://{}",listener.local_addr()?);
        let url = format!("{site}/example.zip");
        let token = "d".repeat(32);
        let request = json!({"op":"prompt","token":token,"offer":{
            "site":site,"url":url,"size":5,"etag":"\"v\"","name":"example.zip","intercepted":true
        }});
        let mut host = database(path.clone())?;
        let submit = |db: &mut Connection, msg: &Value| bridge::request(db,msg.to_string().as_bytes(),true);
        ensure!(bridge::request(&mut host, request.to_string().as_bytes(),false)?["ok"] == false);
        let mut bad = request.clone();
        bad["offer"]["etag"] = json!("W/\"v\"");
        ensure!(submit(&mut host,&bad).is_err());
        let prompt = tokio::task::spawn_blocking(move || submit(&mut host,&request));
        let id = loop {
            let row = s.db.lock().unwrap().query_row("SELECT id,data FROM confirmations", [],
                |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)));
            if let Ok((id,data)) = row {
                ensure!(data.starts_with("h1:") && !data.contains("example.zip"));
                break id;
            }
            sleep(Duration::from_millis(10)).await;
        };
        let preview = confirmation::preview(&s,id)?;
        ensure!(preview["url"]==url && preview["size"]==5 && !preview.to_string().contains(&token));
        ensure!(jobs(&s.db.lock().unwrap())?.is_empty());
        let state = s.clone();
        let metadata = tokio::spawn(async move {confirmation::metadata(&state,id).await});
        const RESPONSE: &[u8] = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/5\r\nContent-Type: application/zip\r\nETag: \"v\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\nh";
        let (mut socket, headers) = receive(&listener).await?;
        ensure!(headers.contains("range: bytes=0-0") && headers.contains("if-match: \"v\""));
        socket.write_all(RESPONSE).await?;
        let info = metadata.await??;
        ensure!(info["mime"]=="application/zip" && info["resumable"]==true);
        let folder = tmp.path().join("selected");
        confirmation::decide(&s,id,json!({"choice":"later","queue":"Research","category":"General",
            "name":"renamed.zip","directory":folder}))?;
        let reply = prompt.await??;
        ensure!(reply == json!({"ok":true,"choice":"later","token":token}));
        ensure!(jobs(&s.db.lock().unwrap())?.is_empty());
        let prepare = json!({"op":"prepare","confirmed":true,"token":token,"url":url,
            "name":"example.zip","size":5,"etag":"\"v\"","meta":{}});
        let prepare = tokio::task::spawn_blocking(move || submit(&mut database(path)?,&prepare));
        // A preview never substitutes for the resource check at acceptance.
        let (mut socket, headers) = receive(&listener).await?;
        ensure!(headers.contains("if-match: \"v\""));
        socket.write_all(RESPONSE).await?;
        ensure!(prepare.await??["accepted"]==true);
        let mut db = s.db.lock().unwrap();
        let job = read(&db,1)?;
        ensure!(job.status=="Review" && job.category=="General" && job.queue=="Research"
             && job.name=="renamed.zip" && job.directory==Some(folder));
        // Even a mismatched retry must respect the decision made in Hyper.
        let commit = json!({"op":"commit","token":token,"later":false});
        submit(&mut db,&commit)?;
        submit(&mut db,&commit)?;
        ensure!(read(&db,1)?.status=="Paused" && jobs(&db)?.len()==1);
        Ok(())
    }).await?
}

#[cfg(test)]
#[test]
fn migrate_segment_checkpoints() -> R<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("old.sqlite");
    let old = Connection::open(&path)?;
    old.execute_batch(
        "CREATE TABLE jobs(id INTEGER PRIMARY KEY AUTOINCREMENT,data TEXT);
         CREATE TABLE segments(job INTEGER NOT NULL,start INTEGER NOT NULL,end INTEGER NOT NULL,
             digest TEXT,PRIMARY KEY(job,start));
         INSERT INTO segments VALUES(1,0,3,'saved'),(1,3,6,NULL);",
    )?;
    let legacy = json!({
        "id":1, "url":"https://example.invalid/old", "name":"old", "status":"Paused",
        "at":0, "queue":"Main", "size":6, "done":3, "tag":"\"v\"",
        "resource":"https://example.invalid/old"
    });
    old.execute("INSERT INTO jobs(data) VALUES(?)", [legacy.to_string()])?;
    drop(old);
    for _ in 0..2 {
        let db = database(path.clone())?;
        let job = read(&db, 1)?;
        ensure!(job.done == 3 && job.status == "Paused" && !job.restart_required);
        let rows: u64 = db.query_row(
            "SELECT count(*) FROM segments WHERE job=1 AND prefix_len=0 AND prefix_digest IS NULL
             AND ((start=0 AND digest='saved') OR (start=3 AND digest IS NULL))",
            [],
            |r| r.get(0),
        )?;
        ensure!(rows == 2);
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn failed_pause_checkpoint_is_not_reported_as_paused() -> R<()> {
    timeout(Duration::from_secs(8), async {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
        std::fs::create_dir(dir.path().join("Hyper"))?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/test", listener.local_addr()?);
        let s = open(dir.path())?;
        enqueue(&mut s.db.lock().unwrap(), &url, 0, "Main", false)?;
        let task = tokio::spawn(run(s.clone()));
        let (mut probe, _) = receive(&listener).await?;
        probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/10\r\nETag: \"v\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\na").await?;
        let (mut stream, _) = receive(&listener).await?;
        stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/10\r\nETag: \"v\"\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc").await?;
        while history::page(&s, json!({}))?["jobs"][0]["done"] != 3 {
            sleep(Duration::from_millis(10)).await;
        }
        s.db.lock().unwrap().execute_batch(
            "CREATE TRIGGER fail_checkpoint BEFORE UPDATE ON jobs
             WHEN OLD.state='Pausing' AND NEW.state='Pausing'
             BEGIN SELECT RAISE(ABORT,'checkpoint test'); END;",
        )?;
        ipc::handle(&s, "pause", json!(1))?;
        let job = status(&s, 1, "Failed").await?;
        ensure!(job.status.contains("checkpoint test") && job.done == 0);
        let frame = progress::Feed::default().sample(&s, 1, 0)?.unwrap();
        ensure!(frame["segments"] == json!([[0, 10, false]]));
        task.abort();
        Ok(())
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn partial_ranges_survive_pause_and_reopen() -> R<()> {
    timeout(Duration::from_secs(15), async {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
        std::fs::create_dir(dir.path().join("Hyper"))?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/partial", listener.local_addr()?);
        let data: Vec<u8> = (0..2 * BLOCK).map(|i| (i % 251) as u8).collect();
        let mut saved = [0u64; 2];
        // Stop twice with two incomplete ranges. Include both a sub-buffer
        // prefix and a range spanning a flushed batch plus a buffered tail.
        for (pass, lengths) in [[12345, 310003], [67891, 329501], [BLOCK, BLOCK]]
            .into_iter().enumerate()
        {
            let s = open(dir.path())?;
            if pass == 0 {
                enqueue(&mut s.db.lock().unwrap(), &url, 0, "Main", false)?;
            } else {
                let job = read(&s.db.lock().unwrap(), 1)?;
                ensure!(job.status == "Paused" && job.done == saved.iter().sum::<u64>());
                let main = history::page(&s, json!({"tab":3}))?;
                let frame = progress::Feed::default().sample(&s, 1, 0)?.unwrap();
                ensure!(main["jobs"][0]["done"] == job.done && frame["done"] == job.done);
                ensure!(frame["segments"] == json!([[saved[0], BLOCK, false], [saved[1], BLOCK, false]]));
                if pass == 2 {
                    // Only the damaged prefix must be fetched again.
                    let mut file = std::fs::OpenOptions::new().write(true).open(job.partial(&s.folder))?;
                    std::io::Write::write_all(&mut file, &[255])?;
                    saved[0] = 0;
                }
                ipc::handle(&s, "resume", json!(1))?;
            }
            let scheduler = tokio::spawn(run(s.clone()));
            let (mut probe, request) = receive(&listener).await?;
            ensure!(request.contains("range: bytes=0-0\r\n"));
            probe.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/2097152\r\nETag: \"v\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\n\0").await?;
            let mut held = Vec::new();
            let mut seen = [false; 2];
            for _ in 0..2 {
                let (mut stream, request) = receive(&listener).await?;
                ensure!(request.contains("if-range: \"v\"\r\n"));
                let index = (0..2).find(|&i| {
                    let base = i as u64 * BLOCK;
                    request.contains(&format!("range: bytes={}-{}\r\n", base + saved[i], base + BLOCK - 1))
                }).ok_or_else(|| anyhow::anyhow!("Incorrect resumed range on pass {pass}"))?;
                ensure!(!seen[index]);
                seen[index] = true;
                let base = index as u64 * BLOCK;
                let start = base + saved[index];
                let end = base + BLOCK - 1;
                let header = format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/2097152\r\nETag: \"v\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", end + 1 - start);
                stream.write_all(header.as_bytes()).await?;
                stream.write_all(&data[start as usize..(base + lengths[index]) as usize]).await?;
                held.push(stream);
            }
            if pass < 2 {
                let total = lengths.iter().sum::<u64>();
                while history::page(&s, json!({}))?["jobs"][0]["done"] != total {
                    sleep(Duration::from_millis(10)).await;
                }
                ipc::handle(&s, "pause", json!(1))?;
                // No await on the single-thread runtime until both views have
                // observed the request and a premature resume has been refused.
                ipc::handle(&s, "resume", json!(1))?;
                ensure!(history::page(&s, json!({"tab":1}))?["jobs"][0]["status"] == "Pausing");
                ensure!(progress::Feed::default().sample(&s, 1, 0)?.unwrap()["status"] == "Pausing");
                let mut job = status(&s, 1, "Paused").await?;
                ensure!(s.active.lock().unwrap().is_empty() && job.done == total);
                let bytes = std::fs::read(job.partial(&s.folder))?;
                let db = s.db.lock().unwrap();
                for i in 0..2 {
                    let base = i as u64 * BLOCK;
                    let (len, hash): (u64, String) = db.query_row(
                        "SELECT prefix_len,prefix_digest FROM segments WHERE job=1 AND start=? AND digest IS NULL",
                        [base], |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    let span = base as usize..(base + len) as usize;
                    ensure!(len == lengths[i] && bytes[span.clone()] == data[span.clone()]);
                    ensure!(hash == digest(&data[span]));
                    saved[i] = len;
                }
                if pass == 1 {
                    // Crash after the checkpoints but before the scheduler joined.
                    job.status = "Pausing".into();
                    save(&db, &job)?;
                }
            } else {
                let job = status(&s, 1, "Complete").await?;
                ensure!(job.digest == digest(&data));
                ensure!(std::fs::read(job.destination(&s.folder)?)? == data);
            }
            scheduler.abort();
            let _ = scheduler.await;
        }
        Ok(())
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn non_resumable_pause_requires_restart() -> R<()> {
    timeout(Duration::from_secs(8), async {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
        std::fs::create_dir(dir.path().join("Hyper"))?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/single", listener.local_addr()?);
        let s = open(dir.path())?;
        enqueue(&mut s.db.lock().unwrap(), &url, 0, "Main", false)?;
        ensure!(history::page(&s, json!({}))?["jobs"][0]["resumable"].is_null());
        let task = tokio::spawn(run(s.clone()));
        let (mut socket, _) = receive(&listener).await?;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n")
            .await?;
        while history::page(&s, json!({}))?["jobs"][0]["done"] != 3 {
            sleep(Duration::from_millis(10)).await;
        }
        ipc::handle(&s, "pause", json!(1))?;
        ensure!(status(&s, 1, "Paused").await?.done == 0);
        task.abort();
        let _ = task.await;
        drop(s);
        let s = open(dir.path())?;
        let frame = progress::Feed::default().sample(&s, 1, 0)?.unwrap();
        ensure!(frame["done"] == 0 && frame["resumable"] == false);
        ensure!(history::page(&s, json!({}))?["jobs"][0]["resumable"] == false);
        ipc::handle(&s, "resume", json!(1))?;
        let task = tokio::spawn(run(s.clone()));
        let (mut socket, req) = receive(&listener).await?;
        ensure!(req.contains("range: bytes=0-0\r\n"));
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello")
            .await?;
        let job = status(&s, 1, "Complete").await?;
        ensure!(std::fs::read(job.destination(&s.folder)?)? == b"hello");
        task.abort();
        Ok(())
    })
    .await?
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_windows() -> R<()> {
    use ipc::handle;
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    std::fs::create_dir(dir.path().join("Hyper"))?;
    let s = open(dir.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let site = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, Arc::new(SIZE.into()), Arc::new(0.into())));
        }
    });
    for name in ["first", "second"] {
        handle(
            &s,
            "add",
            json!({"url":format!("{site}/{name}?ticket=synthetic")}),
        )?;
    }
    for (id, kib) in [(1, 256), (2, 1024)] {
        handle(&s, "limit", json!({"id":id,"kib":kib}))?;
    }
    ensure!(handle(&s, "limit", json!({"id":1,"kib":-1})).is_err());
    let scheduler = tokio::spawn(run(s.clone()));
    let mut feed = progress::Feed::default();
    timeout(Duration::from_secs(8), async {
        loop {
            let frame = feed.sample(&s, 1, 0)?;
            if let Some(f) = frame.filter(|f| f["speed"].as_f64().unwrap_or(0.) > 0.) {
                ensure!(f["url"] == site && !f.to_string().contains("synthetic"));
                ensure!(f["resumable"] == true && f["connections"].as_u64().unwrap() > 0);
                ensure!(f["count"] == 8 && f["limit"] == 256);
                let sum: u64 = f["segments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v[0].as_u64().unwrap())
                    .sum();
                ensure!(sum > 0 && sum < BLOCK);
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let second = progress::Feed::default().sample(&s, 2, 0)?.unwrap();
    ensure!(second["limit"] == 1024 && second["status"] == "Downloading");
    ensure!(s.active.lock().unwrap().len() == 2);
    handle(&s, "pause", json!(1))?;
    let saved = status(&s, 1, "Paused").await?;
    ensure!(saved.done > 0 && saved.done < BLOCK);
    let paused = feed.sample(&s, 1, 0)?.unwrap();
    ensure!(paused["done"] == saved.done);
    ensure!(paused["status"] == "Paused" && paused["connections"] == 0 && paused["speed"] == 0.0);
    ensure!(feed.sample(&s, 1, 0)?.is_none());
    drop(feed);
    handle(&s, "resume", json!(1))?;
    handle(&s, "resume", json!(1))?;
    status(&s, 1, "Downloading").await?;
    ensure!(progress::Feed::default().sample(&s, 1, 0)?.unwrap()["limit"] == 256);
    handle(&s, "cancel", json!(2))?;
    status(&s, 2, "Cancelled").await?;
    handle(&s, "limit", json!({"id":1,"kib":0}))?;
    let complete = status(&s, 1, "Complete").await?;
    ensure!(complete.done == SIZE && complete.size == SIZE);
    let frame = progress::Feed::default().sample(&s, 1, 0)?.unwrap();
    ensure!(frame["status"] == "Complete" && frame["connections"] == 0 && frame["limit"] == 0);
    for op in ["open", "folder"] {
        ensure!(matches!(
            management::external(&s, 1, op)?,
            management::External::Open(_)
        ));
    }
    ensure!(std::fs::read_dir(&s.folder)?.count() == 1);
    scheduler.abort();
    server.abort();
    let _ = scheduler.await;
    let _ = server.await;
    Ok(())
}
