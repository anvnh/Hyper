use super::*;
use anyhow::{ensure, Context};
use rusqlite::OptionalExtension;
use std::io::{Read, Write};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metadata {
    pub referer: String,
    pub accept: String,
    pub language: String,
    pub cookie: String,
    pub authorized: bool,
    pub expires: u64,
}

impl Metadata {
    pub fn checked(mut self, url: &str) -> R<Self> {
        ensure!(
            valid(url) && url.len() <= 16384 && !url.chars().any(char::is_control),
            "Invalid download URL"
        );
        let original = reqwest::Url::parse(url)?;
        for v in [&self.accept, &self.language, &self.referer, &self.cookie] {
            ensure!(
                v.len() <= 4096 && v.bytes().all(|c| (32..127).contains(&c)),
                "Invalid request header"
            );
        }
        if !self.referer.is_empty() {
            ensure!(valid(&self.referer), "Invalid referrer");
            let mut from = reqwest::Url::parse(&self.referer)?;
            ensure!(
                from.origin() == original.origin(),
                "Referrer must match the download origin"
            );
            from.set_query(None);
            from.set_fragment(None);
            self.referer = from.to_string();
        }
        self.expires = 0;
        if !self.cookie.is_empty() {
            ensure!(
                self.authorized && original.scheme() == "https",
                "Explicit authorization and HTTPS required"
            );
            let (name, value) = self
                .cookie
                .split_once('=')
                .context("Expected one download cookie")?;
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|v| v.is_ascii_alphanumeric() || b"_-.".contains(&v))
                    && !value.is_empty()
                    && !value.contains([';', ',', ' ', '"', '\\']),
                "Invalid single download cookie"
            );
            self.expires = now() + 3600;
        }
        Ok(self)
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Message {
    Ping {},
    Prompt {
        token: String,
        offer: confirmation::Offer,
        #[serde(default)]
        split: bool,
    },
    Wait {
        token: String,
    },
    Probe {
        url: String,
        size: u64,
        etag: String,
    },
    Prepare {
        token: String,
        url: String,
        name: String,
        size: Option<u64>,
        meta: Metadata,
        etag: Option<String>,
        #[serde(default)]
        automatic: bool,
        #[serde(default)]
        confirmed: bool,
    },
    Commit {
        token: String,
        later: bool,
    },
    Abort {
        token: String,
    },
}

fn token_ok(t: &str) -> bool {
    t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

// Check the same anonymous representation without a redirect or a session.
// Never hold the SQLite write lock over a network round trip.
pub(super) fn public_query(url: &reqwest::Url) -> bool {
    url.query_pairs().all(|(k, v)| {
        matches!(
            k.to_ascii_lowercase().as_str(),
            "download"
                | "file"
                | "filename"
                | "version"
                | "v"
                | "arch"
                | "os"
                | "lang"
                | "mirror"
                | "format"
                | "id"
                | "release"
        ) && v.len() <= 180
            && v.chars()
                .all(|c| c.is_alphanumeric() || "-._ /".contains(c))
    })
}

impl confirmation::Offer {
    fn validate(&self) -> R<()> {
        Metadata::default().checked(&self.url)?;
        ensure!(
            valid(&self.site)
                && self.site.len() <= 2048
                && reqwest::Url::parse(&self.site)?
                    .origin()
                    .ascii_serialization()
                    == self.site
        );
        ensure!(
            self.name.len() <= 512
                && !self.name.chars().any(|c| c.is_control()
                    || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        );
        ensure!(self.size.unwrap_or_default() <= i64::MAX as u64);
        if self.intercepted {
            validate_resource(
                &self.url,
                self.size.context("Missing size")?,
                self.etag.as_deref().context("Missing validator")?,
            )?;
        } else {
            ensure!(self.etag.is_none());
        }
        Ok(())
    }
}

fn validate_resource(url: &str, size: u64, etag: &str) -> R<()> {
    let parsed = reqwest::Url::parse(url)?;
    ensure!(
        valid(url) && url.len() <= 16384 && public_query(&parsed) && parsed.fragment().is_none()
    );
    ensure!(size > 0 && size <= i64::MAX as u64 && (3..=258).contains(&etag.len()));
    ensure!(
        etag.starts_with('"')
            && etag.ends_with('"')
            && etag[1..etag.len() - 1]
                .bytes()
                .all(|b| b == 33 || (35..127).contains(&b))
    );
    Ok(())
}

fn anonymous() -> R<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?)
}

fn details(r: &reqwest::Response, size: Option<u64>, resume: Option<bool>) -> Value {
    use reqwest::header::*;
    let mime = r
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split(';').next())
        .map(str::trim)
        .filter(|s| s.len() <= 128 && s.contains('/'));
    let name = r
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
        .and_then(management::disposition);
    json!({"mime":mime,"name":name,"size":size,"resumable":resume})
}

pub(super) async fn inspect(offer: &confirmation::Offer) -> R<Value> {
    use reqwest::header::*;
    if let (Some(size), Some(tag)) = (offer.size, offer.etag.as_deref()) {
        return verify(&offer.url, size, tag).await;
    }
    // Don't consume a manual link or send credentials to resolve a preview.
    let url = reqwest::Url::parse(&offer.url)?;
    ensure!(public_query(&url) && url.fragment().is_none());
    let r = anonymous()?
        .head(url)
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    ensure!(
        r.status() == 200
            && !r.headers().contains_key(CONTENT_RANGE)
            && r.headers()
                .get(CONTENT_ENCODING)
                .is_none_or(|v| v == "identity")
    );
    let size = r
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .filter(|n| *n <= i64::MAX as u64);
    let resume = r
        .headers()
        .get(ACCEPT_RANGES)
        .filter(|v| *v == "none")
        .map(|_| false);
    Ok(details(&r, size, resume))
}

pub(super) async fn verify(url: &str, size: u64, etag: &str) -> R<Value> {
    use reqwest::header::*;
    validate_resource(url, size, etag)?;
    let mut r = anonymous()?
        .get(url)
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, "bytes=0-0")
        .header(IF_MATCH, etag)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    ensure!(
        engine::strong(&r) == Some(etag)
            && r.headers()
                .get(CONTENT_ENCODING)
                .is_none_or(|v| v == "identity")
    );
    ensure!(!r.headers().contains_key(SET_COOKIE));
    if r.status() == 206 {
        ensure!(engine::check(&r, 0, 1, size));
        ensure!(r.chunk().await?.is_some_and(|b| b.len() == 1) && r.chunk().await?.is_none());
    } else {
        ensure!(
            r.status() == 200
                && r.content_length() == Some(size)
                && !r.headers().contains_key(CONTENT_RANGE)
        );
        ensure!(r.chunk().await?.is_some_and(|b| !b.is_empty()));
    }
    Ok(details(&r, Some(size), Some(r.status() == 206)))
}

pub fn request(db: &mut Connection, raw: &[u8], running: bool) -> R<Value> {
    ensure!(raw.len() <= 65536, "Oversized request");
    let value: Value = serde_json::from_slice(raw)?;
    // Old context menus may add a link for manual review only.
    if let Some(url) = value
        .get("url")
        .and_then(Value::as_str)
        .filter(|_| value.as_object().is_some_and(|m| m.len() == 1))
    {
        Metadata::default().checked(url)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !selected(
            &tx,
            "WHERE state NOT IN ('Complete','Cancelled','Deleted','Failed')",
        )?
        .iter()
        .any(|j| j.url == url && !terminal(j))
        {
            insert(&tx, url, 0, "Browser", true, "", None)?;
        }
        tx.commit()?;
        return Ok(json!({"ok":true}));
    }
    let message: Message = serde_json::from_slice(raw)?;
    if let Message::Wait { token } = message {
        ensure!(running && token_ok(&token));
        return confirmation::wait(db, &token, true);
    }
    if let Message::Prompt {
        token,
        offer,
        split,
    } = message
    {
        ensure!(token_ok(&token), "Invalid confirmation");
        offer.validate()?;
        if !running {
            return Ok(json!({"ok":false,"running":false}));
        }
        return confirmation::prompt(db, &token, offer, split);
    }
    match &message {
        Message::Prepare {
            confirmed: true,
            token,
            automatic,
            meta,
            ..
        } => {
            ensure!(
                running
                    && !automatic
                    && token_ok(token)
                    && meta.cookie.is_empty()
                    && meta.referer.is_empty()
            );
        }
        Message::Prepare {
            automatic: true,
            etag,
            ..
        } => {
            ensure!(
                running && etag.is_some(),
                "Automatic downloads require Hyper"
            );
        }
        _ => {}
    }
    match &message {
        Message::Probe { url, size, etag }
        | Message::Prepare {
            url,
            size: Some(size),
            etag: Some(etag),
            ..
        } => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(verify(url, *size, etag))?;
        }
        Message::Prepare { etag: Some(_), .. } => anyhow::bail!("Missing transfer length"),
        _ => {}
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let answer = match message {
        Message::Prompt { .. } | Message::Wait { .. } => unreachable!(),
        Message::Probe { .. } => json!({"ok":true,"verified":true}),
        Message::Ping {} => {
            let folder = management::default_folder(&tx)?.or_else(|| {
                tx.query_row(
                    "SELECT value FROM browser_info WHERE key='folder'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .map(PathBuf::from)
            });
            json!({"ok":true,"version":1,"running":running,"folder":folder})
        }
        Message::Prepare {
            token,
            url,
            name,
            size,
            meta,
            etag,
            confirmed,
            ..
        } => {
            ensure!(
                token_ok(&token) && size.unwrap_or(0) <= i64::MAX as u64,
                "Invalid request"
            );
            let meta = meta.checked(&url)?;
            if etag.is_some() {
                ensure!(meta.cookie.is_empty() && meta.referer.is_empty());
            }
            let existing = tx
                .query_row("SELECT job FROM handoffs WHERE token=?", [&token], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?;
            let selection = if confirmed && existing.is_none() {
                Some(confirmation::approval(
                    &tx,
                    &token,
                    &url,
                    size,
                    etag.as_deref(),
                )?)
            } else {
                ensure!(
                    !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM confirmations WHERE token=?)",
                        [&token],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "Pending confirmation"
                );
                None
            };
            let active = if existing.is_none() {
                selected(
                    &tx,
                    "WHERE state NOT IN ('Complete','Cancelled','Deleted','Failed')",
                )?
            } else {
                Vec::new()
            };
            if let Some(id) = existing {
                let j = read(&tx, id)?;
                ensure!(
                    j.url == url
                        && j.status == "Review"
                        && j.expected == etag
                        && j.size == size.unwrap_or_default(),
                    "Stale handoff"
                );
                json!({"ok":true,"accepted":true,"token":token})
            } else if active.iter().any(|j| {
                j.url == url
                    && matches!(j.status.as_str(), "Downloading" | "Queued")
                    && j.name == selection.as_ref().map_or(&name, |a| &a.name).as_str()
                    && selection.as_ref().is_none_or(|a| {
                        !a.later()
                            && j.queue == a.queue
                            && j.directory.as_ref() == Some(&a.directory)
                    })
                    && j.expected == etag
                    && (etag.is_none() || Some(j.size) == size)
                    && meta.cookie.is_empty()
                    && j.meta.cookie.is_empty()
            }) {
                json!({"ok":true,"accepted":true,"existing":true,"token":token})
            } else if active
                .iter()
                .any(|j| !terminal(j) && (j.url == url || j.original == url))
            {
                json!({"ok":false,"duplicate":true})
            } else {
                let id = match &selection {
                    Some(a) => insert(
                        &tx,
                        &url,
                        0,
                        &a.queue,
                        true,
                        &a.name,
                        Some(a.directory.clone()),
                    )?,
                    None => insert(&tx, &url, 0, "Browser", true, &name, None)?,
                };
                let mut job = read(&tx, id)?;
                if let Some(a) = selection {
                    job.handoff_later = Some(a.later());
                    job.category = a.category;
                }
                job.expected = etag;
                job.meta = meta;
                job.size = size.unwrap_or_default();
                save(&tx, &job)?;
                tx.execute(
                    "INSERT INTO handoffs VALUES(?,?,?)",
                    rusqlite::params![token, id, now()],
                )?;
                json!({"ok":true,"accepted":true,"token":token})
            }
        }
        Message::Commit { token, later } => {
            ensure!(token_ok(&token), "Invalid handoff");
            let id = tx.query_row("SELECT job FROM handoffs WHERE token=?", [&token], |r| {
                r.get::<_, i64>(0)
            })?;
            let mut job = read(&tx, id)?;
            if job.status == "Review" {
                let later = job.handoff_later.take().unwrap_or(later);
                job.status = if later { "Paused" } else { "Queued" }.into();
                save(&tx, &job)?;
            }
            json!({"ok":true,"running":running})
        }
        Message::Abort { token } => {
            ensure!(token_ok(&token), "Invalid handoff");
            tx.execute("DELETE FROM confirmations WHERE token=?", [&token])?;
            if let Some(id) = tx
                .query_row("SELECT job FROM handoffs WHERE token=?", [&token], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            {
                if read(&tx, id)?.status == "Review" {
                    tx.execute("DELETE FROM jobs WHERE id=?", [id])?;
                }
            }
            json!({"ok":true})
        }
    };
    tx.commit()?;
    Ok(answer)
}

fn terminal(job: &Job) -> bool {
    matches!(job.status.as_str(), "Complete" | "Cancelled" | "Deleted")
        || job.status.starts_with("Failed")
}

pub fn refresh(s: &App, arg: Value) -> R<()> {
    let id = arg["id"].as_i64().context("Missing download")?;
    let url = arg["url"].as_str().context("Missing URL")?.trim();
    let meta = serde_json::from_value::<Metadata>(arg["meta"].clone())?.checked(url)?;
    let db = s.db.lock().unwrap();
    let mut j = read(&db, id)?;
    ensure!(
        (matches!(j.status.as_str(), "Paused" | "Held" | "Review")
            || j.status.starts_with("Failed"))
            && !s.active.lock().unwrap().contains_key(&id)
            && j.digest.is_empty(),
        "Pause the download and wait for it to stop first"
    );
    ensure!(
        !selected(
            &db,
            "WHERE state NOT IN ('Complete','Cancelled','Deleted','Failed')"
        )?
        .iter()
        .any(|other| other.id != id && !terminal(other) && other.url == url),
        "Link already in queue"
    );
    if j.original.is_empty() {
        j.original = j.url.clone();
    }
    j.expected = None;
    j.restart_required = false;
    j.url = url.to_owned();
    j.meta = meta;
    j.status = "Paused".into();
    // engine::transfer rechecks the effective URL, total, strong ETag and saved hashes.
    save(&db, &j)
}

pub fn frame(
    db: &mut Connection,
    mut input: impl Read,
    mut output: impl Write,
    running: bool,
) -> R<()> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_ne_bytes(len);
    ensure!((1..=65536).contains(&n), "Invalid native frame");
    let mut data = vec![0; n as usize];
    input.read_exact(&mut data)?;
    let answer = request(db, &data, running)
        .unwrap_or_else(|_| json!({"ok":false,"error":"Request rejected"}));
    let bytes = serde_json::to_vec(&answer)?;
    output.write_all(&(bytes.len() as u32).to_ne_bytes())?;
    output.write_all(&bytes)?;
    output.flush()?;
    Ok(())
}
