use super::*;
use anyhow::{ensure, Context};
use std::collections::{BTreeMap, HashSet};

// Only the main window can review a batch. Keep its folder snapshot until commit.
pub struct Review {
    ticket: String,
    folder: PathBuf,
    categories: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    line: usize,
    url: String,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Start {
    Now,
    Later,
    Schedule,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    ticket: String,
    entries: Vec<Entry>,
    directory: Option<String>,
    queue: String,
    start: Start,
    at: u64,
}

pub fn check_size(bytes: usize) -> R<()> {
    ensure!(bytes <= 1024 * 1024, "Enter at most 1 MiB of links");
    Ok(())
}

fn prepare(entries: Vec<Entry>) -> R<Vec<Job>> {
    ensure!(
        (1..=500).contains(&entries.len()),
        "Select 1 to 500 downloads"
    );
    check_size(entries.iter().map(|e| e.url.len()).sum::<usize>() + entries.len() - 1)?;
    let mut seen = HashSet::new();
    let mut jobs = Vec::with_capacity(entries.len());
    for entry in &entries {
        let line = entry.line;
        let url = entry.url.trim();
        let authority = url
            .split_once("://")
            .filter(|(scheme, _)| {
                scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
            })
            .and_then(|(_, rest)| rest.split(['/', '?', '#']).next());
        ensure!(
            authority.is_some_and(|host| !host.is_empty() && !host.contains('@'))
                && !url.contains('\\')
                && !url.chars().any(char::is_control),
            "Line {line} requires an HTTP or HTTPS link without credentials or control characters"
        );
        ensure!(seen.insert(url), "Line {line} repeats an earlier link");
        if let Some(name) = &entry.name {
            ensure!(
                !name.trim().is_empty() && name.len() <= 245 && !name.chars().any(char::is_control),
                "Line {line} needs a valid file name of at most 245 bytes"
            );
        }
        let job = prepare_job(url, entry.name.as_deref().unwrap_or(""))
            .with_context(|| format!("Line {line}"))?;
        jobs.push(job);
    }
    Ok(jobs)
}

pub fn preview(s: &App, arg: Value) -> R<Value> {
    let entries = serde_json::from_value(arg).map_err(|_| anyhow::anyhow!("Invalid link list"))?;
    let jobs = prepare(entries)?;
    let mut current = s.batch.lock().unwrap();
    let db = s.db.lock().unwrap();
    let review = Review {
        ticket: db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?,
        folder: management::default_folder(&db)?.unwrap_or_else(|| s.folder.clone()),
        categories: category::folders(&db)?,
    };
    let result = json!({
        "ticket": review.ticket, "folder": review.folder,
        "categories": review.categories, "rules": category::RULES,
        "names": jobs.into_iter().map(|job| job.name).collect::<Vec<_>>()
    });
    *current = Some(review);
    Ok(result)
}

pub fn add(s: &App, arg: Value) -> R<usize> {
    let request: Submission =
        serde_json::from_value(arg).map_err(|_| anyhow::anyhow!("Invalid batch options"))?;
    ensure!(
        request
            .directory
            .as_ref()
            .is_none_or(|path| path.len() <= 131072 && !path.contains('\0')),
        "Invalid destination folder"
    );
    let queue = management::queue(&request.queue)?;
    let at = request.at;
    let scheduled = matches!(request.start, Start::Schedule);
    ensure!(
        if scheduled {
            at > now() && at <= 253_402_300_799
        } else {
            at == 0
        },
        "Choose a future date and time"
    );
    let mut jobs = prepare(request.entries)?;
    let mut current = s.batch.lock().unwrap();
    let review = current
        .as_ref()
        .filter(|r| r.ticket == request.ticket)
        .context(
            "This review expired or was already submitted. Check history before adding again.",
        )?;
    let common = request
        .directory
        .as_deref()
        .map(str::trim)
        .map(PathBuf::from);
    let mut folders = HashSet::new();
    for job in &mut jobs {
        let folder = common
            .as_ref()
            .or_else(|| review.categories.get(&job.category))
            .unwrap_or(&review.folder);
        folders.insert(folder);
        job.directory = Some(folder.clone());
        job.queue = queue.into();
        job.status = if matches!(request.start, Start::Later) {
            "Paused"
        } else {
            "Queued"
        }
        .into();
        job.at = at;
    }
    for folder in &folders {
        management::directory_path(folder.to_str().context("Invalid destination folder")?)?;
    }
    for folder in folders {
        management::ensure_directory(folder)?;
    }

    let count = jobs.len();
    let mut db = s.db.lock().unwrap();
    let tx = db.transaction()?;
    for job in jobs {
        insert_job(&tx, job)?;
    }
    ensure!(!scheduled || at > now(), "Choose a future date and time");
    tx.commit()?;
    *current = None;
    s.wake.notify_one();
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_names_and_schedule_survive_reopen() -> R<()> {
        let root = tempfile::tempdir()?;
        let db = root.path().join("history.sqlite");
        let folder = root.path().join("Default");
        let docs = root.path().join("My 資料");
        let shared = root.path().join("Shared folder");
        let s = App::new(database(db.clone())?, folder.clone(), 0, None)?;
        settings::apply(&s, json!({"categories":{"Documents":docs}}))?;
        let entries = json!([
            {"line":1,"url":" https://example.invalid/%C3%A9.pdf?sig=secret "},
            {"line":3,"url":"https://example.invalid/%C3%A9.pdf?sig=other","name":"音楽.mp3"},
            {"line":4,"url":"https://example.invalid/"}
        ]);
        let review = preview(&s, entries.clone())?;
        assert_eq!(review["names"], json!(["é.pdf", "音楽.mp3", "download"]));
        assert!(!folder.exists());
        let at = now() + 3600;
        let mut request = json!({"ticket":review["ticket"],"entries":entries,"start":"schedule","at":at,"queue":" Q "});
        settings::apply(
            &s,
            json!({"directory":root.path().join("New"), "categories":{"Documents":""}}),
        )?;
        assert_eq!(add(&s, request.clone())?, 3);
        assert!(add(&s, request.clone()).is_err());
        request["entries"] = json!([entries[0]]);
        request["ticket"] = preview(&s, request["entries"].clone())?["ticket"].clone();
        request["start"] = json!("later");
        request["at"] = json!(0);
        request["directory"] = json!(shared);
        assert_eq!(add(&s, request)?, 1);
        drop(s);
        let db = database(db)?;
        recover(&db)?;
        let list = jobs(&db)?;
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].directory.as_ref(), Some(&docs));
        assert!(list[0].url.ends_with("?sig=secret"));
        assert_eq!(list[1].directory.as_ref(), Some(&folder));
        assert_eq!(list[1].category, "Music");
        assert!(list[1].custom_name && !list[0].custom_name);
        assert_eq!(list[2].directory.as_ref(), Some(&folder));
        assert_eq!(list[3].directory.as_ref(), Some(&shared));
        assert_eq!(list[3].category, "Documents");
        assert_eq!(list[3].status, "Paused");
        assert!(list
            .iter()
            .all(|j| j.queue == "Q" && !j.partial(&folder).exists()));
        assert!(list[..3].iter().all(|j| j.at == at && j.status == "Queued"));
        assert_eq!(
            list.iter()
                .map(|j| &j.partial_key)
                .collect::<HashSet<_>>()
                .len(),
            4
        );
        let n: i64 = db.query_row(
            "SELECT count(*) FROM jobs WHERE data LIKE 'h1:%' AND data NOT LIKE '%secret%' AND rev=1",
            [], |r| r.get(0),
        )?;
        assert_eq!(n, 4);
        Ok(())
    }

    #[tokio::test]
    async fn invalid_and_failed_writes_leave_no_batch_or_wake() -> R<()> {
        let root = tempfile::tempdir()?;
        let s = App::new(database(":memory:".into())?, root.path().into(), 0, None)?;
        enqueue(
            &mut s.db.lock().unwrap(),
            "https://example.invalid/previous",
            0,
            "Main",
            true,
        )?;
        let entries: Vec<_> = (1..=500)
            .map(|line| json!({"line":line,"url":format!("https://example.invalid/{line}")}))
            .collect();
        let mut too_many = entries.clone();
        too_many.push(json!({"line":501,"url":"https://example.invalid/501"}));
        assert!(preview(&s, json!(too_many)).is_err());
        let expired = preview(&s, json!([entries[0]]))?["ticket"].clone();
        let ticket = preview(&s, json!(entries))?["ticket"].clone();
        let unavailable = root.path().join("occupied");
        std::fs::write(&unavailable, b"keep")?;
        let folder = root.path().join("new");
        let request = json!({"entries":entries,"ticket":ticket,"start":"now","at":0,"queue":"Main","directory":folder});
        for bad in [
            json!({"ticket":expired}),
            json!({"directory":unavailable}),
            json!({"entries":[]}),
            json!({"queue":" "}),
            json!({"queue":"a".repeat(129)}),
            json!({"directory":"relative"}),
            json!({"start":"schedule","at":now()}),
            json!({"start":"later","at":123}),
            json!({"start":"invalid"}),
        ] {
            let mut draft = request.clone();
            draft
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(add(&s, draft).is_err());
        }
        for url in [
            "",
            "bad",
            "ftp://example.invalid",
            "https://",
            "https:///foo",
            "https://user:p@example.invalid",
            "http://example.invalid/a\tb",
            "https://example.invalid/1",
            &format!("https://example.invalid/{}", "a".repeat(1 << 20)),
        ] {
            let mut draft = request.clone();
            draft["entries"][2]["url"] = json!(url);
            assert!(add(&s, draft).is_err());
        }
        for name in [
            "../file",
            "a\\b",
            "CON.txt",
            "lpt1",
            "COM¹.txt",
            "..",
            " ",
            &"a".repeat(246),
        ] {
            let mut draft = request.clone();
            draft["entries"][2]["name"] = json!(name);
            assert!(add(&s, draft).is_err());
        }
        assert!(!folder.exists());
        assert_eq!(std::fs::read(unavailable)?, b"keep");
        for id in [2, 6] {
            s.db.lock().unwrap().execute_batch(&format!(
                "CREATE TEMP TRIGGER fail BEFORE UPDATE ON jobs WHEN NEW.id={id}
                 BEGIN SELECT RAISE(ABORT,'test write failure'); END;"
            ))?;
            let reply = ipc::handle(&s, "addBatch", request.clone())?;
            assert!(reply["error"]
                .as_str()
                .unwrap()
                .contains("test write failure"));
            let db = s.db.lock().unwrap();
            db.execute_batch("DROP TRIGGER fail")?;
            assert_eq!(jobs(&db)?.len(), 1);
            assert_eq!(read(&db, 1)?.name, "previous");
        }
        // A deferred foreign key lets all writes succeed and fails only at commit.
        s.db.lock().unwrap().execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE missing(id INTEGER PRIMARY KEY);
             CREATE TABLE deferred_check(id REFERENCES missing(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER fail_commit AFTER INSERT ON jobs
             BEGIN INSERT INTO deferred_check VALUES(NEW.id); END;",
        )?;
        let err = add(&s, request.clone()).unwrap_err();
        assert!(err.to_string().contains("FOREIGN KEY constraint failed"));
        {
            let db = s.db.lock().unwrap();
            assert!(db.is_autocommit());
            assert_eq!(jobs(&db)?.len(), 1);
            db.execute_batch("DROP TRIGGER fail_commit")?;
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(10), s.wake.notified())
                .await
                .is_err()
        );
        assert!(folder.is_dir());
        assert_eq!(add(&s, request.clone())?, 500);
        tokio::time::timeout(Duration::from_secs(1), s.wake.notified()).await?;
        assert!(add(&s, request).is_err());
        assert_eq!(jobs(&s.db.lock().unwrap())?.len(), 501);
        Ok(())
    }
}
