#![cfg_attr(windows,windows_subsystem="windows")]
mod engine;
mod settings;
use settings::Settings;
use std::collections::HashMap;
#[cfg(any(test, debug_assertions))]
mod smoke;

fn recover(db: &Connection) -> R<()> {
    for mut job in jobs(db)? {
        if job.status == "Downloading" {
            job.status = "Queued".into();
            save(db, &job)?;
        }
    }
    Ok(())
}
use std::{path::PathBuf,sync::{Arc,Mutex,atomic::{AtomicU64,Ordering::Relaxed}},time::{SystemTime,UNIX_EPOCH,Duration}};
use tauri::{Manager,State};
use serde::{Serialize,Deserialize};
use rusqlite::Connection;
use anyhow::Result as R;
use serde_json::{Value,json};
#[derive(Clone,Serialize,Deserialize,Default)]
struct Job{id:i64,url:String,name:String,status:String,at:u64,queue:String,done:u64,size:u64,tag:String}
// Transfer counters exclude bytes recovered from the saved checkpoint.
struct Meter {
    written: AtomicU64,
    sample: Mutex<(std::time::Instant, u64, f64)>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            written: AtomicU64::new(0),
            sample: Mutex::new((std::time::Instant::now(), 0, 0.0)),
        }
    }
}

impl Meter {
    fn speed(&self) -> f64 {
        let mut sample = self.sample.lock().unwrap();
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(sample.0).as_secs_f64();
        if elapsed >= 0.45 {
            let bytes = self.written.load(Relaxed);
            let rate = bytes.saturating_sub(sample.1) as f64 / elapsed;
            *sample = (now, bytes, rate);
        }
        sample.2
    }
}

struct Worker {
    app: Shared,
    meter: Meter,
    bytes: AtomicU64,
    client: reqwest::Client,
    origin: String,
    single: std::sync::atomic::AtomicBool,
}
impl std::ops::Deref for Worker {
    type Target = App;
    fn deref(&self) -> &App { &self.app }
}
struct App {
    db: Mutex<Connection>, folder:PathBuf, rate:AtomicU64, shot:Option<PathBuf>,
    config: Mutex<(Settings,reqwest::Client)>,
    active: Mutex<HashMap<i64,std::sync::Weak<Worker>>>,
    cooldown: Mutex<HashMap<String,tokio::time::Instant>>,
    clock: Arc<tokio::sync::Mutex<tokio::time::Instant>>,
}
impl App {
    fn new(db:Connection,folder:PathBuf,rate:u64,shot:Option<PathBuf>) -> R<Shared> {
        let cfg = Settings::load(&db)?;
        Ok(Arc::new(Self {
            db:Mutex::new(db),folder,rate:AtomicU64::new(rate),shot,
            config:Mutex::new((cfg,cfg.client()?)),active:Mutex::default(),
            cooldown:Mutex::default(),clock:Arc::new(tokio::sync::Mutex::new(tokio::time::Instant::now()))
        }))
    }

    fn start(self:&Arc<Self>,j:&Job,client:reqwest::Client) -> Arc<Worker> {
        let worker=Arc::new(Worker {
            app:self.clone(),meter:Meter::default(),bytes:AtomicU64::new(j.done),client,
            origin:reqwest::Url::parse(&j.url).unwrap().origin().ascii_serialization(),
            single:false.into()
        });
        self.active.lock().unwrap().insert(j.id,Arc::downgrade(&worker));
        worker
    }
}
type Shared=Arc<App>;
fn now()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()}
fn jobs(db:&Connection)->R<Vec<Job>>{
 let mut q=db.prepare("SELECT data FROM jobs ORDER BY id")?;
 let mut out=vec![];
 for row in q.query_map([],|r|r.get::<_,String>(0))?{out.push(serde_json::from_str(&row?)?)}
 Ok(out)
}
fn save(db:&Connection,j:&Job)->R<()>{
 db.execute("UPDATE jobs SET data=?1 WHERE id=?2",rusqlite::params![serde_json::to_string(j)?,j.id])?;Ok(())
}
fn valid(url:&str)->bool{reqwest::Url::parse(url).is_ok_and(|u|matches!(u.scheme(),"http"|"https")&&u.has_host()&&u.username().is_empty()&&u.password().is_none())}
fn enqueue(db:&mut Connection,url:&str,at:u64,queue:&str,review:bool)->R<()>{
 anyhow::ensure!(valid(url),"Enter an HTTP or HTTPS link");
 let tx=db.transaction()?;
 tx.execute("INSERT INTO jobs(data) VALUES('')",[])?;
 let id=tx.last_insert_rowid();
 let raw=reqwest::Url::parse(url)?;
 let name:String=raw.path_segments().and_then(|mut x|x.next_back()).unwrap_or("").chars().filter(|c|c.is_ascii_alphanumeric()||"._- ".contains(*c)).take(130).collect();
 let name=name.trim_matches([' ','.']);
 let j=Job{id,url:url.into(),name:format!("{}-{}",id,if name.is_empty(){"download"}else{name}),status:if review{"Review"}else{"Queued"}.into(),at,queue:queue.into(),..Default::default()};
 save(&tx,&j)?;tx.commit()?;Ok(())
}
impl App{
 fn checkpoint(&self,j:&Job)->R<()>{
 let db=self.db.lock().unwrap();
 let data:String=db.query_row("SELECT data FROM jobs WHERE id=?",[j.id],|r|r.get(0))?;
 let old:Job=serde_json::from_str(&data)?;
 anyhow::ensure!(old.status=="Downloading"||j.status=="Complete","Stopped");
 save(&db,j)
 }
 fn update(&self,id:i64,status:&str)->R<()>{
 let db=self.db.lock().unwrap();
 for mut j in jobs(&db)?{if j.id==id && j.status!="Complete"{
 if status.starts_with("Failed") && j.status!="Downloading"{continue}
 j.status=status.into();if status=="Queued"{j.at=0}save(&db,&j)?;
 }}
 Ok(())
 }
 fn next(&self)->R<Option<Job>>{
 let db=self.db.lock().unwrap();
 if let Some(mut j)=jobs(&db)?.into_iter().find(|j|j.status=="Queued"&&j.at<=now() && !self.active.lock().unwrap().contains_key(&j.id)){
 j.status="Downloading".into();save(&db,&j)?;return Ok(Some(j))
 }Ok(None)
 }
}
fn current(s:&App,id:i64) -> Option<Job> {
    let db=s.db.lock().unwrap();
    let row:String=db.query_row("SELECT data FROM jobs WHERE id=?",[id],|r|r.get(0)).ok()?;
    serde_json::from_str::<Job>(&row).ok().filter(|j|j.status=="Downloading")
}

async fn download(w:Arc<Worker>,id:i64,cfg:Settings) {
    let work=async {
        for i in 0..=cfg.retries {
            let Some(job)=current(&w,id) else {break};
            let count=(cfg.connections >> i).max(1);
            match engine::transfer(w.clone(),job,count).await {
                Ok(()) => break,
                Err(err) => {
                    if i==cfg.retries {
                        let _=w.update(id,&format!("Failed · {err}"));
                        break
                    }
                    tokio::time::sleep(Duration::from_secs(cfg.delay(i))).await;
                }
            }
        }
    };
    let stop=async {loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if current(&w,id).is_none(){break}
    }};
    tokio::select!{_=work=>{},_=stop=>{}}
    w.active.lock().unwrap().remove(&id);
}

async fn run(s:Shared) {
    let mut tasks=tokio::task::JoinSet::new();
    loop {
        let (cfg,client)=s.config.lock().unwrap().clone();
        while tasks.len()<cfg.concurrent {
            let Ok(Some(job))=s.next() else {break};
            let w=s.start(&job,client.clone());
            tasks.spawn(download(w,job.id,cfg));
        }
        tokio::select! {
            _=tasks.join_next(), if !tasks.is_empty()=>{},
            _=tokio::time::sleep(Duration::from_millis(500))=>{}
        }
    }
}
#[tauri::command]
fn action(s:State<Shared>,op:String,arg:Value)->Result<Value,String>{
 (||->R<Value>{
 match op.as_str(){
 "add"=>enqueue(&mut s.db.lock().unwrap(),arg["url"].as_str().unwrap_or("").trim(),arg["at"].as_u64().unwrap_or(0),arg["queue"].as_str().unwrap_or("Main"),false)?,
 "hold"|"release"=>{
 let db=s.db.lock().unwrap();
 for mut j in jobs(&db)?{if Some(j.queue.as_str())==arg.as_str(){
 if op=="hold"&&matches!(j.status.as_str(),"Queued"|"Downloading"){j.status="Held".into();save(&db,&j)?}
 if op=="release"&&j.status=="Held"{j.status="Queued".into();save(&db,&j)?}
 }}
 },
 "pause"|"resume"=>s.update(arg.as_i64().unwrap_or(0),if op=="pause"{"Paused"}else{"Queued"})?,
 "settings"=>{
 let cfg=serde_json::from_value::<Settings>(arg)?.validate()?;
 let client=cfg.client()?;
 cfg.save(&s.db.lock().unwrap())?;
 *s.config.lock().unwrap()=(cfg,client);
 },
 "rate"=>{let n=arg.as_u64().unwrap_or(0).min(10000000);s.db.lock().unwrap().execute("UPDATE prefs SET rate=?",[n])?;s.rate.store(n,Relaxed)},
 "clip"=>{let x=arboard::Clipboard::new()?.get_text()?;return Ok(json!(if valid(x.trim()){x.trim()}else{""}))},
 "shot"=>{use base64::Engine;if let Some(p)=&s.shot{std::fs::write(p,base64::engine::general_purpose::STANDARD.decode(arg.as_str().unwrap_or(""))?)?;std::process::exit(0)}},
 "list"=>{},
 _=>anyhow::bail!("Unknown action")
 }
 let mut list=jobs(&s.db.lock().unwrap())?;
 let mut speeds = serde_json::Map::new();
 {
 let active=s.active.lock().unwrap();
 for j in &mut list {
     if j.status=="Downloading" {
         if let Some(w)=active.get(&j.id).and_then(|weak|weak.upgrade()){
             j.done=w.bytes.load(Relaxed);
             speeds.insert(j.id.to_string(),json!(w.meter.speed()));
         }
     }
 }
 }
 Ok(json!({"settings":s.config.lock().unwrap().0,"speeds":speeds,"jobs":list,"rate":s.rate.load(Relaxed),"shot":s.shot.is_some(),"folder":s.folder}))
 })().map_err(|e|e.to_string())
}
fn database(path:PathBuf)->R<Connection>{
 let db=Connection::open(path)?;
 db.busy_timeout(Duration::from_secs(5))?;
 db.execute_batch("CREATE TABLE IF NOT EXISTS engine(id INTEGER PRIMARY KEY,data TEXT NOT NULL);CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY AUTOINCREMENT,data TEXT);CREATE TABLE IF NOT EXISTS prefs(rate INTEGER);INSERT INTO prefs SELECT 0 WHERE NOT EXISTS(SELECT 1 FROM prefs);")?;
 Ok(db)
}
fn native(mut db:Connection)->R<()>{
 use std::io::{Read,Write};
 let mut input=std::io::stdin().lock();
 let mut len=[0;4];input.read_exact(&mut len)?;
 let n=u32::from_ne_bytes(len);anyhow::ensure!(n<=65536);
 let mut data=vec![0;n as usize];input.read_exact(&mut data)?;
 let msg:Value=serde_json::from_slice(&data)?;
 enqueue(&mut db,msg["url"].as_str().unwrap_or(""),0,"Browser",true)?;
 let reply=br#"{"ok":true}"#;
 let mut out=std::io::stdout().lock();out.write_all(&(reply.len() as u32).to_ne_bytes())?;out.write_all(reply)?;Ok(())
}
fn main(){
 let args:Vec<_>=std::env::args().collect();
 let shot=args.iter().position(|x|x=="--screenshot").and_then(|i|args.get(i+1)).map(PathBuf::from);
 let dir=PathBuf::from(std::env::var_os(if cfg!(windows){"LOCALAPPDATA"}else{"HOME"}).unwrap()).join(".brook");
 std::fs::create_dir_all(&dir).unwrap();
 let db=database(if shot.is_some(){":memory:".into()}else{dir.join("history.sqlite")}).unwrap();
 if args.iter().any(|x|x.starts_with("chrome-extension://")||x=="brook@local.download"||x.ends_with("dev.brook.json")){native(db).unwrap();return}
 let _guard=if shot.is_none(){
 let f=std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join("running.lock")).unwrap();
 if fs2::FileExt::try_lock_exclusive(&f).is_err(){return}
 Some(f)
 }else{None};
 tauri::Builder::default().invoke_handler(tauri::generate_handler![action]).setup(move|app|{
 let win=app.get_webview_window("main").unwrap();
 win.set_icon(tauri::include_image!("icons/128x128.png"))?;
 let folder=app.path().download_dir()?.join("Hyper");
 let capture=shot.is_some();
 if capture{
 #[cfg(debug_assertions)]
 {
     let report = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/transfer-check.txt");
     let result = tauri::async_runtime::block_on(smoke::exercise());
     std::fs::write(report, format!("embedded={} {result:?}", cfg!(feature="custom-protocol")))?;
 }
 #[cfg(windows)]
 win.set_always_on_bottom(true)?;
 }else{
 std::fs::create_dir_all(&folder)?;
 recover(&db)?;
 }
 let rate=db.query_row("SELECT rate FROM prefs",[],|r|r.get::<_,u64>(0))?;
 let s=App::new(db,folder,rate,shot)?;
 app.manage(s.clone());
 if !capture{
 tauri::async_runtime::spawn(run(s));
 let menu=tauri::menu::MenuBuilder::new(app).text("show","Open Hyper").text("quit","Quit").build()?;
 let icon=tauri::include_image!("icons/32x32.png");
 let tray=tauri::tray::TrayIconBuilder::new().icon(icon).menu(&menu).on_menu_event(|a,e|{if e.id()=="quit"{a.exit(0)}else if let Some(w)=a.get_webview_window("main"){let _=w.show();let _=w.set_focus();}}).build(app);
 if tray.is_ok(){let w=win.clone();win.on_window_event(move|e|if let tauri::WindowEvent::CloseRequested{api,..}=e{api.prevent_close();let _=w.hide();});}
 }
 win.show()?;if !capture{win.set_focus()?}Ok(())
 }).run(tauri::generate_context!()).expect("Hyper startup");
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn queue(){let mut db=database(":memory:".into()).unwrap();assert!(enqueue(&mut db,"file:///x",0,"Main",false).is_err());enqueue(&mut db,"https://example.org/a.zip",42,"Main",false).unwrap();let j=jobs(&db).unwrap().pop().unwrap();assert_eq!((j.name.as_str(),j.at),("1-a.zip",42));}
}
