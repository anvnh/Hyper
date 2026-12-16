use super::*;
use anyhow::{ensure, Context};

#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Notifications {
    pub dialog: bool,
    pub completed: bool,
    pub failed: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            dialog: true,
            completed: false,
            failed: true,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub notifications: Notifications,
    #[serde(default = "default_timeout")]
    pub confirmation_timeout: u64,
    #[serde(default)]
    pub progress: windows::Preferences,
    pub connections: usize,
    #[serde(default = "origin_default")]
    pub origin: usize,
    pub maximum: usize,
    pub concurrent: usize,
    pub retries: usize,
    pub backoff: u64,
    pub connect: u64,
    pub read: u64,
}

fn origin_default() -> usize {
    32
}
fn default_timeout() -> u64 {
    60
}

fn values(s: &App, db: &Connection) -> R<Value> {
    let mut data = json!(Settings::load(db)?);
    data["directory"] = json!(management::default_folder(db)?
        .as_ref()
        .unwrap_or(&s.folder));
    data["categories"] = json!(category::folders(db)?);
    data["rate"] = json!(db.query_row("SELECT rate FROM prefs", [], |row| row.get::<_, u64>(0))?);
    Ok(data)
}

fn defaults(s: &App) -> Value {
    let mut data = json!(Settings::default());
    data["directory"] = json!(s.folder);
    data["categories"] = json!({});
    data["rate"] = json!(0);
    data
}

pub fn snapshot(s: &App, win: &tauri::WebviewWindow) -> R<Value> {
    let db = s.db.lock().unwrap();
    let current = values(s, &db)?;
    let revision = s.config.lock().unwrap().2;
    Ok(json!({
        "revision": revision, "current": current, "defaults": defaults(s), "rules": category::RULES,
        "registration": *s.native_status.lock().unwrap(),
        "version": win.app_handle().package_info().version.to_string(),
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
    }))
}

pub fn apply(s: &Shared, changes: Value) -> R<Value> {
    apply_revision(s, changes).map(|(next, _)| next)
}

pub fn apply_snapshot(s: &Shared, changes: Value) -> R<Value> {
    let (current, revision) = apply_revision(s, changes)?;
    Ok(json!({"current": current, "revision": revision}))
}

fn apply_revision(s: &Shared, changes: Value) -> R<(Value, u64)> {
    let patch = changes.as_object().context("Invalid settings")?;
    let rate = patch
        .get("rate")
        .map(|v| {
            v.as_u64()
                .filter(|n| *n <= 10_000_000)
                .context("rate: Enter 0–10000000 KiB/s")
        })
        .transpose()?;
    let folder = patch
        .get("directory")
        .map(|v| management::directory_path(v.as_str().context("Expected a folder")?))
        .transpose()
        .context("directory")?;
    let categories = patch
        .get("categories")
        .map(category::validate)
        .transpose()?;
    let mut db = s.db.lock().unwrap();
    let tx = db.transaction()?;
    // Merge only edited fields while holding the same lock as the completion checkbox.
    let mut next = values(s, &tx)?;
    for (key, value) in patch {
        ensure!(next.get(key).is_some(), "Unknown setting");
        if matches!(key.as_str(), "notifications" | "progress") {
            for (name, item) in value.as_object().context("Invalid preference group")? {
                ensure!(next[key].get(name).is_some(), "Unknown preference");
                next[key][name] = item.clone();
            }
        } else if key != "categories" {
            next[key] = value.clone();
        }
    }
    let cfg = serde_json::from_value::<Settings>(next.clone())?.validate()?;
    let (previous, client, _) = s.config.lock().unwrap().clone();
    let client = if (cfg.connect, cfg.read) == (previous.connect, previous.read) {
        client
    } else {
        cfg.client()?
    };
    cfg.save(&tx)?;
    if let Some(paths) = &categories {
        category::save(&tx, paths.clone())?;
        next["categories"] = json!(category::folders(&tx)?);
    }
    if let Some(path) = &folder {
        tx.execute(
            "INSERT OR REPLACE INTO destination(id,path) VALUES(1,?)",
            [path.to_string_lossy().as_ref()],
        )?;
        next["directory"] = json!(path);
    }
    if let Some(n) = rate {
        tx.execute("UPDATE prefs SET rate=?", [n])?;
    }
    // Create folders only after validation and SQL writes succeed; an OS failure on a later folder or commit cannot roll back folders already created.
    if let Some(path) = &folder {
        management::ensure_directory(path).context("directory")?;
    }
    if let Some(paths) = &categories {
        category::ensure(paths)?;
    }
    tx.commit()?;
    let revision = {
        let mut config = s.config.lock().unwrap();
        let revision = config.2 + 1;
        *config = (cfg, client, revision);
        revision
    };
    if let Some(n) = rate {
        s.rate.set(n);
    }
    drop(db);
    if cfg.origin > previous.origin {
        for origin in s.origins.lock().unwrap().values() {
            origin.wake.notify_waiters();
        }
    }
    if cfg.theme != previous.theme || cfg.notifications.dialog != previous.notifications.dialog {
        appearance::changed(s);
    }
    if cfg.progress.always_on_top != previous.progress.always_on_top {
        s.windows.pin(cfg.progress.always_on_top);
    }
    if rate.is_some() || patch.contains_key("directory") {
        if let Some(events) = s.events.lock().unwrap().clone() {
            let _ = events.send(json!({"refresh":true}));
        }
    }
    s.wake.notify_one();
    Ok((next, revision))
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Default::default(),
            notifications: Default::default(),
            confirmation_timeout: default_timeout(),
            progress: Default::default(),
            connections: 8,
            origin: origin_default(),
            maximum: 32,
            concurrent: 3,
            retries: 5,
            backoff: 1,
            connect: 15,
            read: 30,
        }
    }
}

impl Settings {
    pub fn validate(self) -> R<Self> {
        anyhow::ensure!(
            matches!(self.confirmation_timeout, 0 | 30 | 60 | 120 | 300),
            "Invalid confirmation timeout"
        );
        anyhow::ensure!(
            (1..=32).contains(&self.origin)
                && (1..=32).contains(&self.maximum)
                && (1..=self.maximum).contains(&self.connections),
            "Connections must be within the selected maximum (1–32)"
        );
        anyhow::ensure!(
            (1..=32).contains(&self.concurrent)
                && self.retries <= 5
                && (1..=60).contains(&self.backoff)
                && (1..=3600).contains(&self.connect)
                && (1..=3600).contains(&self.read),
            "Settings are outside their allowed ranges"
        );
        Ok(self)
    }

    pub fn load(db: &Connection) -> R<Self> {
        use rusqlite::OptionalExtension;
        let data: Option<String> = db
            .query_row("SELECT data FROM engine WHERE id=1", [], |r| r.get(0))
            .optional()?;
        match data {
            Some(s) => serde_json::from_str::<Self>(&s)?.validate(),
            None => Ok(Self::default()),
        }
    }

    pub fn save(self, db: &Connection) -> R<()> {
        self.validate()?;
        db.execute(
            "INSERT OR REPLACE INTO engine(id,data) VALUES(1,?)",
            [serde_json::to_string(&self)?],
        )?;
        Ok(())
    }

    pub fn delay(self, attempt: usize) -> u64 {
        self.backoff << attempt
    }

    pub fn client(self) -> R<reqwest::Client> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(self.connect))
            .read_timeout(Duration::from_secs(self.read));
        Ok(builder.build()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_merge_and_defaults_preserve_queued_destinations() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("profile.sqlite");
        let s = App::new(database(file.clone())?, tmp.path().into(), 0, None)?;
        let original = defaults(&s);
        assert_eq!(values(&s, &s.db.lock().unwrap())?, original);
        let music = tmp.path().join("Music 資料");
        let dir = tmp.path().join("Other downloads");
        let edited = json!({
            "directory":dir, "categories":{"Music":music}, "rate":321, "theme":"dark",
            "notifications":{"completed":true, "failed":false, "dialog":true},
            "progress":{"show":false, "alwaysOnTop":true, "closeOnComplete":false, "rememberBounds":false},
            "connections":4, "maximum":12, "origin":16, "concurrent":5,
            "retries":2, "backoff":3, "connect":25, "read":45, "confirmation_timeout":0
        });
        assert_eq!(apply(&s, edited.clone())?, edited);
        assert_eq!(values(&s, &database(file.clone())?)?, edited);
        assert_eq!(s.rate.get(), 321);
        let add = || ipc::handle(&s, "add", json!({"url":"https://example.invalid/song.mp3"}));
        add()?;
        progress::set_limit(&s, 1, 42)?;
        appearance::set_dialog(&s, false)?;
        ipc::handle(&s, "rate", json!(123))?;
        let next = apply(
            &s,
            json!({"notifications":{"failed":true},"categories":{"Programs":dir}}),
        )?;
        assert_eq!(
            next["notifications"],
            json!({"completed":true,"failed":true,"dialog":false})
        );
        assert_eq!(next["rate"], 123);
        assert_eq!(next["progress"], edited["progress"]);
        assert_eq!(next["categories"], json!({"Programs":dir,"Music":music}));
        apply(&s, json!({"categories":{"Music":""}}))?;
        add()?;
        let mut reset = original.clone();
        reset["categories"] = json!({"Programs":""});
        assert_eq!(apply(&s, reset)?, original);
        let db = database(file)?;
        assert_eq!(values(&s, &db)?, original);
        assert_eq!(read(&db, 1)?.directory, Some(music));
        assert_eq!(read(&db, 2)?.directory, Some(dir));
        assert_eq!(progress::limit(&db, 1)?, 42);
        Ok(())
    }

    #[test]
    fn invalid_and_failed_saves_leave_runtime_and_database_unchanged() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let s = App::new(
            database(tmp.path().join("profile.sqlite"))?,
            tmp.path().into(),
            0,
            None,
        )?;
        for invalid in [
            json!({"rate":-1}),
            json!({"rate":10_000_001}),
            json!({"rate":0.5}),
            json!({"maximum":7}),
            json!({"connections":0}),
            json!({"origin":33}),
            json!({"concurrent":0}),
            json!({"retries":6}),
            json!({"backoff":61}),
            json!({"connect":0}),
            json!({"read":3601}),
            json!({"confirmation_timeout":90}),
            json!({"directory":"relative"}),
            json!({"categories":{"Music":"relative"}}),
            json!({"notifications":{"dialog":1}}),
            json!({"progress":{"unknown":true}}),
        ] {
            assert!(apply(&s, invalid).is_err());
        }
        s.db.lock().unwrap().execute_batch(
            "CREATE TRIGGER fail_rate BEFORE UPDATE ON prefs BEGIN SELECT RAISE(ABORT,'failed'); END;"
        )?;
        let patch = json!({"rate":42, "theme":"dark", "directory":tmp.path().join("new"),
            "categories":{"Music":tmp.path()}});
        assert!(apply(&s, patch.clone()).is_err());
        assert_eq!(values(&s, &s.db.lock().unwrap())?, defaults(&s));
        assert_eq!(s.config.lock().unwrap().0, Settings::default());
        assert_eq!(s.rate.get(), 0);
        s.db.lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_rate")?;
        assert_eq!(apply(&s, patch)?["rate"], 42);
        Ok(())
    }

    #[test]
    fn invalid_settings_do_not_create_directories() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let s = App::new(
            database(tmp.path().join("profile.sqlite"))?,
            tmp.path().into(),
            0,
            None,
        )?;
        let missing_dir = tmp.path().join("should_not_exist");
        let missing_cat = tmp.path().join("cat_should_not_exist");
        let existing_file = tmp.path().join("existing_file");
        std::fs::write(&existing_file, b"file")?;

        for invalid in [
            json!({"maximum": 7, "directory": missing_dir}),
            json!({"rate": 10_000_001, "directory": missing_dir}),
            json!({"unknown_setting": true, "directory": missing_dir}),
            json!({"notifications": {"unknown": true}, "directory": missing_dir}),
            json!({"notifications": {"dialog": 1}, "directory": missing_dir}),
            json!({"directory": missing_dir, "categories": {"Music": missing_cat, "Unknown": tmp.path().join("other")}}),
            json!({"directory": missing_dir, "categories": {"Music": missing_cat, "Video": "relative"}}),
            json!({"directory": missing_dir, "categories": {"Music": existing_file}}),
            json!({"directory": existing_file.join("child"), "categories": {"Music": missing_cat}}),
        ] {
            assert!(
                apply(&s, invalid.clone()).is_err(),
                "expected failure for {invalid}"
            );
            assert!(
                !missing_dir.exists(),
                "directory created for invalid {invalid}"
            );
            assert!(
                !missing_cat.exists(),
                "category created for invalid {invalid}"
            );
        }
        assert_eq!(values(&s, &s.db.lock().unwrap())?, defaults(&s));
        assert_eq!(s.config.lock().unwrap().0, Settings::default());

        s.db.lock().unwrap().execute_batch(
            "CREATE TRIGGER fail_tx BEFORE UPDATE ON prefs BEGIN SELECT RAISE(ABORT,'failed'); END;",
        )?;
        assert!(apply(&s, json!({"rate": 99, "directory": missing_dir})).is_err());
        assert!(!missing_dir.exists());
        assert_eq!(values(&s, &s.db.lock().unwrap())?, defaults(&s));
        assert_eq!(s.rate.get(), 0);
        s.db.lock().unwrap().execute_batch("DROP TRIGGER fail_tx")?;

        let applied = apply_snapshot(
            &s,
            json!({"rate": 99, "directory": missing_dir, "categories": {"Music": missing_cat}}),
        )?;
        assert!(missing_dir.is_dir());
        assert!(missing_cat.is_dir());
        assert_eq!(applied["revision"], 2);
        assert_eq!(applied["current"]["rate"], 99);
        assert_eq!(applied["current"]["directory"], json!(missing_dir));
        assert_eq!(
            applied["current"]["categories"]["Music"],
            json!(missing_cat)
        );
        assert_eq!(s.config.lock().unwrap().2, 2);
        assert!(apply_snapshot(&s, json!({"rate": -1})).is_err());
        assert_eq!(s.config.lock().unwrap().2, 2);
        Ok(())
    }
}
