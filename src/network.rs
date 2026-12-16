use super::*;
use anyhow::{bail, ensure};
use reqwest::{header::*, Response, Url};
use tokio::{sync::Notify, time::Instant};

#[derive(Debug)]
pub struct Transient(pub String);

impl std::fmt::Display for Transient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Transient {}

pub fn retryable(e: &anyhow::Error) -> bool {
    e.is::<Transient>()
        || e.downcast_ref::<reqwest::Error>().is_some_and(|e| {
            e.is_timeout() || e.is_connect() || e.is_body() || e.is_decode() || e.is_request()
        })
}

struct Budget {
    count: usize,
    capacity: usize,
    until: Instant,
    successes: usize,
}

pub struct Origin {
    budget: Mutex<Budget>,
    pub(super) wake: Notify,
}

pub struct Permit(Arc<Origin>, Arc<AtomicU64>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Relaxed);
        self.0.budget.lock().unwrap().count -= 1;
        self.0.wake.notify_waiters();
    }
}

impl Permit {
    fn restrict(&self, seconds: u64, ceiling: usize) {
        let mut b = self.0.budget.lock().unwrap();
        b.capacity = (b.capacity.min(ceiling) / 2).max(1);
        b.successes = 0;
        b.until = b.until.max(Instant::now() + Duration::from_secs(seconds));
    }

    pub fn success(&self) {
        let mut b = self.0.budget.lock().unwrap();
        if b.until <= Instant::now() && b.capacity < 32 {
            b.successes += 1;
            if b.successes >= b.capacity * 2 {
                b.capacity += 1;
                b.successes = 0;
                self.0.wake.notify_waiters();
            }
        }
    }
}

async fn acquire(w: &Worker, url: &Url) -> Permit {
    let origin = w
        .origins
        .lock()
        .unwrap()
        .entry(url.origin().ascii_serialization())
        .or_insert_with(|| {
            Arc::new(Origin {
                budget: Mutex::new(Budget {
                    count: 0,
                    capacity: 32,
                    until: Instant::now(),
                    successes: 0,
                }),
                wake: Notify::new(),
            })
        })
        .clone();
    loop {
        let changed = origin.wake.notified();
        let until = {
            let mut b = origin.budget.lock().unwrap();
            let cap = w.config.lock().unwrap().0.origin;
            if b.until > Instant::now() {
                Some(b.until)
            } else if b.count < b.capacity.min(cap) {
                b.count += 1;
                w.live.connections.fetch_add(1, Relaxed);
                return Permit(origin.clone(), w.live.connections.clone());
            } else {
                None
            }
        };
        if let Some(until) = until {
            tokio::time::sleep_until(until).await;
        } else {
            changed.await;
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn origin_restrictions_survive_settings_changes() -> R<()> {
    let root = tempfile::tempdir()?;
    let s = App::new(database(":memory:".into())?, root.path().into(), 0, None)?;
    let url = Url::parse("http://127.0.0.1:8000")?;
    let w = s.start(
        &prepare_job(url.as_str(), "")?,
        Settings::default().client()?,
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        let held = acquire(&w, &url).await;
        held.restrict(0, 2);
        settings::apply(&s, json!({"origin":1}))?;
        settings::apply(&s, json!({"origin":32}))?;
        let other = acquire(&w, &Url::parse("http://127.0.0.1:8001")?).await;
        tokio::select! {
            biased;
            _ = acquire(&w, &url) => panic!("adaptive ceiling bypassed"),
            _ = std::future::ready(()) => {}
        }
        held.restrict(60, 2);
        drop(held);
        settings::apply(&s, json!({"origin":1}))?;
        settings::apply(&s, json!({"origin":32}))?;
        tokio::select! {
            biased;
            _ = acquire(&w, &url) => panic!("cooldown bypassed"),
            _ = std::future::ready(()) => {}
        }
        drop(other);
        assert_eq!(w.live.connections.load(Relaxed), 0);
        Ok(())
    })
    .await?
}

pub struct Limiter {
    kib: AtomicU64,
    clock: tokio::sync::Mutex<(u64, Instant)>,
    changed: Notify,
}

impl Limiter {
    pub fn new(kib: u64) -> Self {
        Self {
            kib: kib.into(),
            clock: tokio::sync::Mutex::new((kib, Instant::now())),
            changed: Notify::new(),
        }
    }
    pub fn get(&self) -> u64 {
        self.kib.load(Relaxed)
    }
    pub fn set(&self, kib: u64) {
        if self.kib.swap(kib, Relaxed) != kib {
            self.changed.notify_waiters();
        }
    }

    async fn wait(&self, len: usize) {
        if self.kib.load(Relaxed) == 0 {
            return;
        }
        let mut clock = self.clock.lock().await;
        loop {
            let changed = self.changed.notified();
            let rate = self.kib.load(Relaxed);
            if rate != clock.0 {
                *clock = (rate, Instant::now());
            }
            if rate == 0 {
                return;
            }
            if clock.1 > Instant::now() {
                tokio::select! {
                    _ = changed => continue,
                    _ = tokio::time::sleep_until(clock.1) => {}
                }
            }
            clock.1 = clock.1.max(Instant::now())
                + Duration::from_secs_f64(len as f64 / (rate as f64 * 1024.0));
            return;
        }
    }
}

// A slow file must not hold the shared bandwidth slot.
pub async fn pace(w: &Worker, len: usize) {
    w.limit.wait(len).await;
    w.rate.wait(len).await;
}

pub fn retry_seconds(value: &str) -> u64 {
    value.parse::<u32>().map(u64::from).unwrap_or_else(|_| {
        httpdate::parse_http_date(value)
            .ok()
            .and_then(|date| date.duration_since(SystemTime::now()).ok())
            .map(|delay| delay.as_secs() + 1)
            .unwrap_or(0)
    })
}

pub async fn get(
    w: &Worker,
    raw: &str,
    range: Option<(u64, u64)>,
    tag: &str,
) -> R<(Response, Permit)> {
    let mut url = Url::parse(raw)?;
    let mut include_meta = url == Url::parse(&w.url)?;
    for _ in 0..=10 {
        ensure!(valid(url.as_str()), "Invalid redirect");
        let permit = acquire(w, &url).await;
        let mut req = w
            .client
            .get(url.clone())
            .header(ACCEPT_ENCODING, "identity");
        if include_meta {
            let meta = &w.metadata;
            if !meta.referer.is_empty() {
                req = req.header(REFERER, &meta.referer);
            }
            if !meta.accept.is_empty() {
                req = req.header(ACCEPT, &meta.accept);
            }
            if !meta.language.is_empty() {
                req = req.header(ACCEPT_LANGUAGE, &meta.language);
            }
            if !meta.cookie.is_empty() {
                ensure!(
                    meta.authorized && meta.expires > now(),
                    "Download authorization expired. Refresh the link."
                );
                let mut secret = HeaderValue::from_str(&meta.cookie)?;
                secret.set_sensitive(true);
                req = req.header(COOKIE, secret);
            }
        }
        if let Some((start, end)) = range {
            req = req.header(RANGE, format!("bytes={start}-{end}"));
            if !tag.is_empty() {
                req = req.header(IF_RANGE, tag);
            }
        }
        let r = req.send().await.map_err(reqwest::Error::without_url)?;
        let status = r.status().as_u16();
        let delay = r
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(retry_seconds)
            .unwrap_or_default();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let next = url.join(
                r.headers()
                    .get(LOCATION)
                    .ok_or_else(|| anyhow::anyhow!("Missing redirect location"))?
                    .to_str()?,
            )?;
            ensure!(
                url.scheme() != "https" || next.scheme() == "https",
                "Insecure redirect"
            );
            include_meta = false;
            url = next;
            drop(r);
            drop(permit);
            if delay > 0 {
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
            continue;
        }
        if matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504) {
            let ceiling = w.config.lock().unwrap().0.origin;
            permit.restrict(delay.max(1), ceiling);
            return Err(Transient(format!("HTTP {status}")).into());
        }
        if !matches!(status, 200 | 206) && !(range.is_some() && matches!(status, 400 | 416 | 501)) {
            bail!("HTTP {status}");
        }
        ensure!(
            r.headers()
                .get(CONTENT_ENCODING)
                .is_none_or(|v| v == "identity"),
            "Unexpected content encoding"
        );
        return Ok((r, permit));
    }
    bail!("Too many redirects")
}
