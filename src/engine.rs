use super::*;
use reqwest::{Response,header::*};
use tokio::{fs::OpenOptions,io::{AsyncWriteExt,AsyncSeekExt},task::JoinSet,time::{sleep,Instant}};
use anyhow::{Result as R,ensure};
use std::time::Duration;

fn segment(left:u64)->u64{(left/8).clamp(1<<20,16<<20).min(left)}
fn check(r:&Response,start:u64,end:u64,size:u64)->bool{
 r.status()==206 && r.headers().get(CONTENT_RANGE).and_then(|v|v.to_str().ok())==Some(format!("bytes {}-{}/{}",start,end-1,size).as_str())
}
fn retry_seconds(value:&str)->u64{
 value.parse::<u32>().map(u64::from).unwrap_or_else(|_|{
 httpdate::parse_http_date(value).ok().and_then(|date|date.duration_since(SystemTime::now()).ok())
 .map(|delay|delay.as_secs()+1).unwrap_or(0)
 })
}
async fn send(w:&Worker,request:reqwest::RequestBuilder)->R<Response>{
 loop {
     let until={
         let mut limits=w.cooldown.lock().unwrap();
         limits.retain(|_,end| *end>Instant::now());
         limits.get(&w.origin).copied()
     };
     if let Some(end)=until {tokio::time::sleep_until(end).await} else {break}
 }
 let r=request.send().await?;
 if !r.status().is_success(){
     let delay=r.headers().get(RETRY_AFTER).and_then(|v|v.to_str().ok()).map(retry_seconds).unwrap_or(0);
     if delay>0 || matches!(r.status().as_u16(),429|503){
         let end=Instant::now()+Duration::from_secs(delay.max(1));
         w.cooldown.lock().unwrap().entry(w.origin.clone())
            .and_modify(|prior|*prior=(*prior).max(end)).or_insert(end);
     }
 }
 Ok(r)
}
fn response(r:Response)->R<Response>{
 if !r.status().is_success(){
 let delay=r.headers().get(RETRY_AFTER).and_then(|v|v.to_str().ok()).map(retry_seconds).unwrap_or(0);
 anyhow::bail!("HTTP {} wait {}",r.status(),delay)
 }
 ensure!(!r.headers().contains_key(CONTENT_ENCODING)||r.headers()[CONTENT_ENCODING]=="identity","Unexpected encoding");
 Ok(r)
}
type Clock=Arc<tokio::sync::Mutex<Instant>>;
async fn stream(mut r:Response,p:PathBuf,start:u64,end:Option<u64>,s:Arc<Worker>,clock:Clock)->R<()>{
 let mut file=OpenOptions::new().write(true).open(p).await?;
 file.seek(std::io::SeekFrom::Start(start)).await?;
 let mut pos=start;
 while let Some(chunk)=r.chunk().await?{
 for data in chunk.chunks(32768){
 let rate=s.rate.load(Relaxed);
 if rate>0{
 let mut t=clock.lock().await;
 let now=Instant::now();
 let next=(*t).max(now);
 *t=next+Duration::from_secs_f64(data.len() as f64/(rate as f64*1024.));
 drop(t);
 tokio::time::sleep_until(next).await;
 }
 pos+=data.len() as u64;
 ensure!(end.map_or(true,|e|pos<=e),"Oversized response");
 file.write_all(data).await?;
 s.meter.written.fetch_add(data.len() as u64,Relaxed);
 s.bytes.fetch_add(data.len() as u64,Relaxed);
 }}
 ensure!(end.map_or(true,|e|pos==e),"Incomplete response");
 file.flush().await?;
 file.sync_data().await?;
 Ok(())
}
pub async fn transfer(s:Arc<Worker>,mut j:Job,n:usize)->R<()>{
 let client=&s.client;
 let path=s.folder.join(format!(".hyper-{}.part",j.id));
 // Move a previous installation's unfinished file only when resuming its job.
 if j.done > 0 && !path.exists() && s.folder.ends_with("Hyper") {
     let old=s.folder.with_file_name("Brook").join(format!(".brook-{}.part",j.id));
     if old.try_exists()? { std::fs::rename(old, &path)?; }
 }
 let dest=s.folder.join(&j.name);
 let clock=s.clock.clone();
 let get=||client.get(&j.url).header(ACCEPT_ENCODING,"identity");
 let single=s.single.load(Relaxed);
 let initial=send(&s,if single{get()}else{get().header(RANGE,"bytes=0-0")}).await?;
 let probe=if !single && matches!(initial.status().as_u16(),400|416|501) && !initial.headers().contains_key(RETRY_AFTER){drop(initial);response(send(&s,get()).await?)?}else{response(initial)?};
 let tag=probe.headers().get(ETAG).and_then(|x|x.to_str().ok()).filter(|x|x.starts_with('"')).unwrap_or("").to_owned();
 let size=probe.headers().get(CONTENT_RANGE).and_then(|x|x.to_str().ok()).and_then(|x|x.rsplit('/').next()?.parse::<u64>().ok()).unwrap_or(0);
 let ranged=!single && size>0 && check(&probe,0,1,size);
 let file=OpenOptions::new().create(true).truncate(false).write(true).open(&path).await?;
 if !ranged{
 s.single.store(true,Relaxed);
 let full=if probe.status()==200{probe}else{drop(probe);response(send(&s,get()).await?)?};
 ensure!(full.status()==200 && !full.headers().contains_key(CONTENT_RANGE),"Expected full response");
 j.done=0;j.size=full.content_length().unwrap_or(0);j.tag.clear();
 s.checkpoint(&j)?;
 file.set_len(0).await?;
 drop(file);
 s.bytes.store(0,Relaxed);
 let length=full.content_length();
 stream(full,path.clone(),0,length,s.clone(),clock).await?;
 j.done=s.bytes.load(Relaxed);j.size=j.done;
 }else{
 drop(probe);
 if tag.is_empty()||j.tag!=tag||j.size!=size||file.metadata().await?.len()!=size{
 // Invalidate the old prefix before changing the partial file.
 j.done=0;j.tag=tag;j.size=size;s.checkpoint(&j)?;
 file.set_len(size).await?;
 }
 drop(file);
 s.bytes.store(j.done,Relaxed);
 if j.done<size{
 let mut set=JoinSet::new();
 let mut finished=std::collections::BTreeMap::new();
 let mut a=j.done;
 let workers=n.clamp(1,32);
 while a<size || !set.is_empty(){
 while set.len()<workers && a<size{
 let len=segment(size-a).min((size-a).div_ceil(workers as u64).max(1<<20));
 let b=a+len.min(size-a);
 let mut request=get().header(RANGE,format!("bytes={}-{}",a,b-1));
 if !j.tag.is_empty(){request=request.header(IF_RANGE,&j.tag);}
 let (p,state,c)=(path.clone(),s.clone(),clock.clone());
 let start=a;let expected=j.tag.clone();
 set.spawn(async move{
 let r=send(&state,request).await?;
 if matches!(r.status().as_u16(),200|400|416|501) ||
     (r.status()==206 && (!check(&r,start,b,size) ||
       (!expected.is_empty() && r.headers().get(ETAG).is_some_and(|v|v.to_str().ok()!=Some(expected.as_str()))))) {
     state.single.store(true,Relaxed);
     anyhow::bail!("Range changed or unavailable");
 }
 let r=response(r)?;
 stream(r,p,start,Some(b),state,c).await?;
 Ok::<_,anyhow::Error>((start,b))
 });
 a=b;
 }
 if let Some(res)=set.join_next().await{
 let (start,end)=match res? {
     Ok(pair)=>pair,
     Err(e)=>{
         set.shutdown().await;
         if s.single.load(Relaxed) {
             return Box::pin(transfer(s.clone(),j,1)).await;
         }
         return Err(e)
     }
 };
 finished.insert(start,end);
 let old=j.done;
 while let Some(end)=finished.remove(&j.done){j.done=end;}
 if old!=j.done{s.checkpoint(&j)?;}
 }
 }
 }
 }
 std::fs::hard_link(&path,&dest)?;
 j.status="Complete".into();s.checkpoint(&j)?;
 let _=std::fs::remove_file(path);
 Ok(())
}
#[cfg(test)]
mod tests{
 use super::*;
 #[tokio::test]
 async fn local_stream(){
 use tokio::io::AsyncReadExt;
 let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
 let addr=listener.local_addr().unwrap();
 tokio::spawn(async move{
 let(mut conn,_)=listener.accept().await.unwrap();
 let mut buf=[0;2048];conn.read(&mut buf).await.unwrap();
 conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").await.unwrap();
 });
 let folder=std::env::temp_dir().join(format!("brook-test-{}-{}",std::process::id(),now()));
 std::fs::create_dir(&folder).unwrap();
 let mut db=database(":memory:".into()).unwrap();
 enqueue(&mut db,&format!("http://{addr}/test"),0,"Main",false).unwrap();
 let state=App::new(db,folder.clone(),0,None).unwrap();
 let j=state.next().unwrap().unwrap();
 let path=folder.join(&j.name);
 transfer(state.start(&j,reqwest::Client::builder().no_proxy().build().unwrap()),j,4).await.unwrap();
 assert_eq!(std::fs::read(&path).unwrap(),b"hello");
 assert_eq!(jobs(&state.db.lock().unwrap()).unwrap()[0].status,"Complete");
 std::fs::remove_file(path).unwrap();std::fs::remove_dir(folder).unwrap();
 }
 #[test]fn backoff(){assert_eq!(retry_seconds("120"),120);assert_eq!(retry_seconds("bad"),0);assert!(retry_seconds("Fri, 01 Jan 2100 00:00:00 GMT")>0);}
 #[test]fn bounds(){assert_eq!(segment(81),81);assert_eq!(segment(4<<20),1<<20);assert_eq!(segment(1<<32),16<<20);}
}
