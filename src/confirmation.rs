//! Native Messaging starts a new, headless process for each frame. The
//! desktop owns the windows. Only encrypted offers cross the process boundary.
//! An answer is never a job or permission to cancel a browser download.
use super::*;
use anyhow::{ensure, Context};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::{
    collections::{BTreeSet, HashSet},
    time::Instant,
};
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const UNLIMITED: u64 = i64::MAX as u64;

fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn deadline(timeout: u64, intercepted: bool, time: u64) -> u64 {
    match (timeout, intercepted) {
        (0, false) => UNLIMITED,
        (0, true) => time + 60_000,
        _ => time + timeout * 1000,
    }
}
const MAX_PENDING: usize = 32;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub url: String,
    pub site: String,
    pub name: String,
    pub size: Option<u64>,
    pub etag: Option<String>,
    pub intercepted: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Now,
    Later,
    Browser,
    Cancel,
    Dismiss,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    choice: Choice,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub directory: PathBuf,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub queue: String,
}

impl Answer {
    pub fn later(&self) -> bool {
        self.choice == Choice::Later
    }

    fn accepted(&self) -> bool {
        matches!(self.choice, Choice::Now | Choice::Later)
    }
}

fn begin(db: &mut Connection, token: &str, offer: &Offer) -> R<i64> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM confirmations WHERE expires<=?", [millis()])?;
    {
        let mut q = tx.prepare("SELECT data FROM confirmations")?;
        for (i, data) in q.query_map([], |r| r.get::<_, String>(0))?.enumerate() {
            let other: Offer = vault::unseal(&tx, &data?)?;
            ensure!(
                i + 1 < MAX_PENDING && other.url != offer.url,
                "Offer already pending or busy"
            );
        }
    }
    ensure!(!tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM handoffs WHERE token=?)",
        [token],
        |r| r.get::<_, bool>(0)
    )?);
    tx.execute(
        "INSERT INTO confirmations(token,data,expires) VALUES(?,?,?)",
        params![
            token,
            vault::encode(&tx, offer)?,
            deadline(
                Settings::load(&tx)?.confirmation_timeout,
                offer.intercepted,
                millis()
            )
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

// Called only on the native host's dedicated process thread. No open
// transaction or desktop mutex while waiting for a person to respond.
pub fn prompt(db: &mut Connection, token: &str, offer: Offer, split: bool) -> R<Value> {
    let id = begin(db, token, &offer)?;
    if split {
        let (_, expires) = pending(db, id)?;
        return Ok(
            json!({"ok":true,"token":token,"pending":true,"expires":(expires != UNLIMITED).then_some(expires)}),
        );
    }
    wait(db, token, false)
}

pub fn wait(db: &Connection, token: &str, split: bool) -> R<Value> {
    let id: i64 = db.query_row("SELECT id FROM confirmations WHERE token=?", [token], |r| {
        r.get(0)
    })?;
    let start = Instant::now();
    loop {
        let row = db
            .query_row(
                "SELECT answer FROM confirmations WHERE id=? AND expires>?",
                params![id, millis()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?;
        match row {
            Some(Some(data)) => {
                let answer: Answer = vault::unseal(db, &data)?;
                if !answer.accepted() {
                    db.execute("DELETE FROM confirmations WHERE id=?", [id])?;
                }
                return Ok(json!({"ok":true,"token":token,"choice":answer.choice}));
            }
            Some(None) => {
                if split && start.elapsed().as_secs() >= 5 {
                    return Ok(json!({"ok":true,"token":token,"pending":true}));
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            _ => {
                db.execute("DELETE FROM confirmations WHERE id=?", [id])?;
                return Ok(json!({"ok":false}));
            }
        }
    }
}

pub fn approval(
    tx: &Connection,
    token: &str,
    url: &str,
    size: Option<u64>,
    etag: Option<&str>,
) -> R<Answer> {
    let (data, result): (String, String) = tx.query_row(
        "SELECT data,answer FROM confirmations WHERE token=? AND expires>?",
        params![token, millis()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let offer: Offer = vault::unseal(tx, &data)?;
    let answer: Answer = vault::unseal(tx, &result)?;
    ensure!(
        answer.accepted()
            && offer.url == url
            && offer.size == size
            && offer.etag.as_deref() == etag,
        "Confirmation no longer matches"
    );
    tx.execute("DELETE FROM confirmations WHERE token=?", [token])?;
    Ok(answer)
}

fn pending(db: &Connection, id: i64) -> R<(Offer, u64)> {
    let (data, expires): (String, u64) = db
        .query_row(
            "SELECT data,expires FROM confirmations WHERE id=? AND answer IS NULL AND expires>?",
            params![id, millis()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("This offer has expired")?;
    Ok((vault::unseal(db, &data)?, expires))
}

pub fn copy_url(s: &Shared, id: i64) -> R<()> {
    let (offer, _) = pending(&s.db.lock().unwrap(), id)?;
    ipc::copy_text(offer.url)
}

pub fn preview(s: &Shared, id: i64) -> R<Value> {
    let db = s.db.lock().unwrap();
    let (offer, expires) = pending(&db, id)?;
    let mut visible_url = reqwest::Url::parse(&offer.url)?;
    let redacted = !bridge::public_query(&visible_url) || visible_url.fragment().is_some();
    if redacted {
        visible_url.set_query(None);
        visible_url.set_fragment(None);
    }
    let visible_url = visible_url.as_str();
    let mut queues = BTreeSet::from(["Browser".to_owned(), "Main".to_owned()]);
    let mut query = db.prepare(
        "SELECT data FROM jobs WHERE state NOT IN ('Complete','Deleted','Cancelled') ORDER BY id DESC LIMIT 128")?;
    for row in query.query_map([], |row| row.get::<_, String>(0))? {
        queues.insert(vault::decode(&db, &row?)?.queue);
    }
    Ok(json!({
        "url":visible_url, "redacted":redacted, "site":offer.site, "name":offer.name, "size":offer.size,
        "intercepted":offer.intercepted, "expires":(expires != UNLIMITED).then_some(expires),
        "folder":management::default_folder(&db)?.unwrap_or_else(||s.folder.clone()),
        "categories":category::folders(&db)?, "rules":category::RULES, "queues":queues,
    }))
}

pub async fn metadata(s: &Shared, id: i64) -> R<Value> {
    let (offer, _) = pending(&s.db.lock().unwrap(), id)?;
    let info = bridge::inspect(&offer).await.unwrap_or(Value::Null);
    pending(&s.db.lock().unwrap(), id)?;
    Ok(info)
}

pub fn decide(s: &Shared, id: i64, value: Value) -> R<()> {
    let mut answer: Answer = serde_json::from_value(value)?;
    if answer.choice == Choice::Dismiss {
        dismiss(s, id);
        return Ok(());
    }
    let (offer, _) = pending(&s.db.lock().unwrap(), id)?;
    ensure!(
        offer.intercepted || answer.choice != Choice::Browser,
        "No browser download"
    );
    if answer.accepted() {
        answer.name = management::filename(&answer.name)?;
        answer.queue = answer.queue.trim().to_owned();
        ensure!(
            (1..=128).contains(&answer.queue.len()) && !answer.queue.chars().any(char::is_control),
            "Enter a queue name of up to 128 bytes"
        );
        ensure!(category::known(&answer.category), "Choose a category");
        answer.directory =
            management::directory(answer.directory.to_str().context("Invalid folder")?)?;
    }
    let db = s.db.lock().unwrap();
    let n = db.execute(
        "UPDATE confirmations SET answer=?,expires=? WHERE id=? AND answer IS NULL AND expires>?",
        params![
            vault::encode(&db, &answer)?,
            millis() + 20_000,
            id,
            millis()
        ],
    )?;
    ensure!(n == 1, "This offer has expired");
    Ok(())
}

fn dismiss(s: &Shared, id: i64) {
    let _ = s.db.lock().unwrap().execute(
        "DELETE FROM confirmations WHERE id=? AND answer IS NULL",
        [id],
    );
}

pub fn shutdown(db: &Connection) -> R<()> {
    db.execute("DELETE FROM confirmations", [])?;
    Ok(())
}

pub fn window_id(label: &str) -> Option<i64> {
    label.strip_prefix("confirm-")?.parse().ok()
}

fn open(app: &AppHandle, s: &Shared, id: i64, offset: usize) -> R<()> {
    pending(&s.db.lock().unwrap(), id)?;
    let builder = WebviewWindowBuilder::new(
        app,
        format!("confirm-{id}"),
        WebviewUrl::App("frontend/confirmation.html".into()),
    );
    #[cfg(windows)]
    let builder = match app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .and_then(|w| w.additional_browser_args.as_deref())
    {
        Some(args) => builder.additional_browser_args(args),
        None => builder,
    };
    let win = builder
        .title("Download file — Hyper")
        .visible(false)
        .inner_size(620., 600.)
        .min_inner_size(490., 400.)
        .prevent_overflow()
        .center()
        .build()?;
    let state = s.clone();
    win.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
        ) {
            dismiss(&state, id);
        }
    });
    let _ = win.set_icon(tauri::include_image!("icons/128x128.png"));
    if let Ok(mut position) = win.outer_position() {
        let shift = (offset % 6) as i32 * 24;
        position.x += shift;
        position.y += shift;
        let _ = win.set_position(position);
    }
    let live = pending(&s.db.lock().unwrap(), id).is_ok();
    if !live || win.show().is_err() {
        let _ = win.destroy();
        anyhow::bail!("Confirmation unavailable");
    }
    let _ = win.set_focus();
    Ok(())
}

fn waiting(s: &Shared) -> R<HashSet<i64>> {
    let db = s.db.lock().unwrap();
    let mut q = db.prepare_cached("SELECT id,expires,answer IS NULL FROM confirmations")?;
    let mut rows = q.query([])?;
    let mut ids = HashSet::new();
    let mut expired = false;
    let time = millis();
    while let Some(row) = rows.next()? {
        if row.get::<_, u64>(1)? <= time {
            expired = true;
        } else if row.get::<_, bool>(2)? {
            ids.insert(row.get(0)?);
        }
    }
    drop(rows);
    if expired {
        db.execute("DELETE FROM confirmations WHERE expires<=?", [time])?;
    }
    Ok(ids)
}

// Only the bounded native inbox is checked here. No history scans or UI polling.
pub async fn watch(app: AppHandle, s: Shared) {
    let mut open_ids = HashSet::new();
    loop {
        if let Ok(ids) = waiting(&s) {
            for id in open_ids.difference(&ids) {
                if let Some(win) = app.get_webview_window(&format!("confirm-{id}")) {
                    let _ = win.destroy();
                }
            }
            for (i, &id) in ids.difference(&open_ids).enumerate() {
                let (handle, state, offset) = (app.clone(), s.clone(), open_ids.len() + i);
                tauri::async_runtime::spawn_blocking(move || {
                    if open(&handle, &state, id, offset).is_err() {
                        dismiss(&state, id);
                    }
                });
            }
            open_ids = ids;
        }
        tokio::time::sleep(Duration::from_millis(90)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(name: &str) -> Offer {
        Offer {
            url: format!("https://example.invalid/{name}?ticket=secret"),
            site: "https://example.invalid".into(),
            name: name.into(),
            size: None,
            etag: None,
            intercepted: false,
        }
    }

    #[test]
    fn deadlines_and_private_links() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.sqlite");
        for timeout in [30, 60, 120, 300, 0] {
            let cfg = Settings {
                confirmation_timeout: timeout,
                ..Settings::default()
            };
            cfg.save(&database(path.clone())?)?;
            let mut db = database(path.clone())?;
            assert_eq!(Settings::load(&db)?.confirmation_timeout, timeout);
            let token = "e".repeat(32);
            let first = prompt(&mut db, &token, offer("image.iso"), true)?;
            let s = App::new(db, dir.path().into(), 0, None)?;
            let id = *waiting(&s)?.iter().next().unwrap();
            let frame = preview(&s, id)?;
            assert_eq!(first["expires"], frame["expires"]);
            assert_eq!(frame["expires"].is_null(), timeout == 0);
            assert!(!frame.to_string().contains("secret"));
            assert_eq!(
                deadline(timeout, true, 0),
                if timeout == 0 { 60000 } else { timeout * 1000 }
            );
            let db = s.db.lock().unwrap();
            db.execute("UPDATE confirmations SET expires=0", [])?;
            assert_eq!(wait(&db, &token, true)?["ok"], false);
            assert!(jobs(&db)?.is_empty());
        }
        Ok(())
    }

    #[test]
    fn independent_windows_expire_dismiss_and_shutdown() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let s = App::new(database(":memory:".into())?, tmp.path().into(), 0, None)?;
        let add = |token: &str, file: &str| begin(&mut s.db.lock().unwrap(), token, &offer(file));
        let a = add(&"a".repeat(32), "one.zip")?;
        let b = add(&"b".repeat(32), "two.mp4")?;
        ensure!(add(&"c".repeat(32), "one.zip").is_err());
        ensure!(add(&"b".repeat(32), "another.pdf").is_err());
        ensure!(waiting(&s)? == HashSet::from([a, b]));
        ensure!(preview(&s, a)?["name"] == "one.zip" && preview(&s, b)?["size"].is_null());
        ensure!(decide(&s, a, json!({"choice":"browser"})).is_err());
        ensure!(decide(&s, a, json!({"choice":"now","name":"../file"})).is_err());
        dismiss(&s, a);
        ensure!(preview(&s, a).is_err() && waiting(&s)? == HashSet::from([b]));
        s.db.lock()
            .unwrap()
            .execute("UPDATE confirmations SET expires=0", [])?;
        ensure!(decide(&s, b, json!({"choice":"cancel"})).is_err());
        ensure!(waiting(&s)?.is_empty());
        let c = add(&"c".repeat(32), "next.bin")?;
        decide(&s, c, json!({"choice":"cancel"}))?;
        dismiss(&s, c);
        ensure!(decide(&s, c, json!({"choice":"later"})).is_err());
        let d = add(&"d".repeat(32), "final.bin")?;
        shutdown(&s.db.lock().unwrap())?;
        ensure!(preview(&s, d).is_err() && jobs(&s.db.lock().unwrap())?.is_empty());
        Ok(())
    }

    #[test]
    fn categories_route_and_preserve_explicit_destinations() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("test.sqlite");
        let s = App::new(database(path.clone())?, tmp.path().into(), 0, None)?;
        let docs = tmp.path().join("docs");
        let mut cfg = json!(Settings::default());
        let disks = tmp.path().join("disks");
        cfg["categories"] = json!({"Documents":docs,"Disk Images":disks});
        ipc::handle(&s, "settings", cfg)?;
        drop(s);
        let db = database(path)?;
        for (file, expected) in [
            ("x", "General"),
            ("x.msi", "Programs"),
            ("a.tar.gz", "Compressed"),
            ("x.ISO", "Disk Images"),
            ("x.img", "Disk Images"),
            ("x.dmg", "Disk Images"),
            ("x.vhd", "Disk Images"),
            ("x.vhdx", "Disk Images"),
            ("x.vmdk", "Disk Images"),
            ("x.PDF", "Documents"),
            ("x.MP3", "Music"),
            ("x.webm", "Video"),
            ("x.jpg", "Images"),
        ] {
            let id = insert(
                &db,
                "https://example.invalid/a",
                0,
                "Browser",
                true,
                file,
                None,
            )?;
            let job = read(&db, id)?;
            ensure!(job.category == expected);
            if expected == "Disk Images" {
                ensure!(job.directory.as_ref() == Some(&disks));
            }
            if expected == "Documents" {
                ensure!(job.directory.as_ref() == Some(&docs));
            }
        }
        let id = insert(
            &db,
            "https://example.invalid/a",
            0,
            "Browser",
            true,
            "x.pdf",
            Some(tmp.path().into()),
        )?;
        ensure!(read(&db, id)?.directory.as_deref() == Some(tmp.path()));
        Ok(())
    }
}
