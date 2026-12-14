/* Native Messaging only. No content scripts, page access, or cookie-store permission. */
const api = globalThis.browser || chrome
const host = 'dev.hyper'
const defaults = {enabled:false, automatic:false, sites:'', exclude:'', include:'', bypass:false}
const rules = () => api.storage.local.get(defaults)
const key = t => 'handoff-'+t
const readPending = async t => (await api.storage.session.get(key(t)))[key(t)]
const savePending = (t,item) => api.storage.session.set({[key(t)]:item})
const pendingIds = new Set()
const words = v => v.toLowerCase().split(/[\s,]+/).filter(Boolean)
function link(raw) {
  try {
    const u = new URL(raw)
    return /^https?:$/.test(u.protocol) && !u.username && !u.password && raw.length<=16384 ? u : null
  } catch { return null }
}
function basename(item) {
  const name = item.filename?.split(/[\\/]/).pop()
  if (name) return name
  try {return decodeURIComponent(link(item.url).pathname.split('/').pop())} catch {return ''}
}
function blocked(item,p) {
  if(!p.enabled)return 'Automatic interception disabled.'
  if(item.incognito || item.byExtensionId)return 'Private or extension-created download.'
  if(item.state!=='in_progress'||item.paused)return 'Download already paused or finished.'
  if(!link(item.url))return 'Unsupported link type.'
  if(item.danger && !['safe','accepted'].includes(item.danger))return 'Browser safety classification blocked handoff.'
  if(item.finalUrl&&!link(item.finalUrl))return 'Unsupported final link.'
  const sites = words(p.sites).map(x=>x.replace(/^\*\./,'').replace(/^\./,''))
  for(const raw of [item.url,item.finalUrl,item.referrer]) {
    const u=link(raw)
    if(u && sites.some(x=>u.hostname===x || u.hostname.endsWith('.'+x)))return 'Excluded website.'
  }
  const name=basename(item).toLowerCase()
  const matches = ext => name.endsWith('.'+ext.replace(/^\./,''))
  if(words(p.exclude).some(matches))return 'Excluded file extension.'
  if(words(p.include).length && !words(p.include).some(matches))return 'File extension outside the allowed list.'
  return ''
}
const allowed=(item,p)=>!blocked(item,p)
async function native(message, timeout=8000) {
  let timer
  try {
    const response=await Promise.race([
      api.runtime.sendNativeMessage(host,message),
      new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Unavailable')),timeout)})
    ])
    return response || {ok:false}
  } catch {return {ok:false}} finally {clearTimeout(timer)}
}
async function status() {
  const result=await native({op:'ping'})
  await api.action.setBadgeText({text:!result.ok?'!':result.running?'':'OFF'})
  return result
}
async function current(id) {
  return (await api.downloads.search({id}))[0]
}
function paused(item){
  return item?.paused && (item.state==='in_progress'||(item.state==='interrupted'&&item.canResume))
}
async function resume({id,start}) {
  if(id==null)return
  const item=await current(id)
  if(paused(item)&&item.startTime===start)await api.downloads.resume(id)
}
// Only a reason is retained. Never persist request URLs or headers for diagnostics.
const decision=reason=>api.storage.session.set({lastDecision:reason}).catch(()=>{})
const routes=new Map()
function publicLink(url){
  const u=link(url)
  if(!u || u.hash)return false
  for(const [key,value] of u.searchParams) {
    if(!/^(download|file|filename|version|v|arch|os|lang|mirror|format|id|release)$/i.test(key)||
       !/^[\p{L}\p{N}._ /-]{0,180}$/u.test(value))return false
  }
  return true
}
function redirect(d){
  if(d.incognito)return
  const chain=routes.get(d.requestId)
  if(routes.size>=128)routes.delete(routes.keys().next().value)
  const safe=(!chain || (chain.safe && chain.next===d.url)) &&
    d.method==='GET' && publicLink(d.url) && publicLink(d.redirectUrl) &&
    link(d.redirectUrl).protocol==='https:' && (chain?.urls.length||0)<8
  routes.set(d.requestId,{safe,next:safe?d.redirectUrl:null,time:Date.now(),
    urls:safe?[...(chain?.urls||[]),d.url]:[]})
}
api.webRequest.onBeforeRedirect.addListener(redirect,{urls:['https://*/*','http://*/*']})
// DownloadItem alone doesn't establish a method. Only match one recent,
// direct response. Never inspect request headers, request bodies or cookies.
const candidates=new Map()
// Only take over navigations with a clear download signal. A file suffix
// alone is insufficient (e.g. inline PDFs, media, or a login page).
function responseName(d,field) {
  if(d.type!=='main_frame'||!Number.isInteger(d.tabId)||d.tabId<0||!d.requestId)return ''
  if([d.originUrl,d.documentUrl,d.initiator].some(u=>u&&!link(u)))return ''
  const cd=field('content-disposition').trim()
  const mime=field('content-type').split(';')[0].trim().toLowerCase()
  const attachment=/^attachment\s*(;|$)/i.test(cd)
  if(!attachment && (cd || !/^application\/(octet-stream|zip|gzip|x-(iso9660-image|7z-compressed|xz|tar|gzip|bzip2|rar-compressed)|vnd\.rar)$/.test(mime)))return ''
  let name=basename(d)
  if(attachment){
    const parts=cd.split(';').slice(1)
    const names=new Map()
    for(const part of parts){
      const match=/^\s*(filename\*?)\s*=\s*(?:"([^"]+)"|([^"\s;,]+))\s*$/i.exec(part)
      if(!match)return ''
      const key=match[1].toLowerCase()
      if(names.has(key))return ''
      names.set(key,match[2]||match[3])
    }
    if(names.has('filename*')){
      const encoded=/^UTF-8'[a-z-]*'(.+)$/i.exec(names.get('filename*'))
      if(!encoded)return ''
      try{name=decodeURIComponent(encoded[1])}catch{return ''}
    }else if(names.has('filename'))name=names.get('filename')
  }
  if(!name || name!==name.trim() || name.length>255 ||
     /[\\/:*?"<>|\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(name))return ''
  if(/\.(iso|img|zip|7z|rar|gz|bz2|xz|zst|tar|tgz|bin)$/i.test(name))return name
  return attachment && /\.(pdf|mp4|mkv|webm|mp3|flac|wav|ogg|csv|txt|epub)$/i.test(name)?name:''
}
function observed(d) {
  const time=Date.now()
  for (const [key,record] of candidates) if(time-record.time>12000)candidates.delete(key)
  for(const [key,r] of routes)if(time-r.time>60000)routes.delete(key)
  if(d.incognito || !publicLink(d.url) || (d.statusCode>=300 && d.statusCode<400))return
  const chain=routes.get(d.requestId)
  routes.delete(d.requestId)
  const urls=[...(chain?.urls||[]),d.url]

  const previous=urls.some(url=>candidates.has(url))
  const headers=d.responseHeaders||[]
  const field=k=>headers.filter(h=>h.name.toLowerCase()===k).map(h=>h.value||'').join(',')
  const length=field('content-length'), size=Number(length), etag=field('etag')
  const has=k=>headers.some(h=>h.name.toLowerCase()===k)
  const duplicate=k=>headers.filter(h=>h.name.toLowerCase()===k).length>1
  const reason=previous ? 'Multiple requests matched this URL.' :
    chain && (!chain.safe || chain.next!==d.url) ? 'Unverified redirect chain.' :
    d.method!=='GET' ? 'Request was not a GET.' :
    d.statusCode!==200 ? 'Response was not HTTP 200.' :
    d.fromCache ? 'Cached response.' :
    duplicate('content-type') || duplicate('content-disposition') ? 'Ambiguous response headers.' :
    !/^"[\x21\x23-\x7e]{1,256}"$/.test(etag) ? 'Missing or weak ETag.' :
    !/^\d+$/.test(length)||!Number.isSafeInteger(size)||size<=0 ? 'Missing or invalid Content-Length.' :
    field('content-encoding') && field('content-encoding')!=='identity' ? 'Encoded response.' :
    has('content-range') || has('transfer-encoding') ? 'Partial or ambiguous response.' :
    has('set-cookie') || has('www-authenticate') || /cookie|authorization|\*/i.test(field('vary')) ||
      /private|no-store/i.test(field('cache-control')) ? 'Private or session-dependent response.' :
    /html|json|xml/i.test(field('content-type')) ? 'Document response.' : ''
  const name=reason?'':responseName(d,field)
  const record={time,reason,etag,size,urls,url:d.url,name}
  for(const url of urls)candidates.set(url,record)
  while(candidates.size>128)candidates.delete(candidates.keys().next().value)
  return record
}
// Consume the evidence before the first await. Releasing a blocked response
// lets that same request proceed, without replay or a second DownloadItem offer.
const early=new Map()
function headers(d){
  const existing=early.get(d.requestId)
  if(existing && existing.record.url===d.url)return existing.answer
  const r=observed(d)
  if(!r)return
  // A second request for either end of a redirect is ambiguous. Neither
  // request can supply DownloadItem evidence for the other.
  for(const entry of early.values()){
    if(!entry.record.urls.some(url=>r.urls.includes(url)))continue
    entry.record.conflict=true
    for(const url of r.urls)candidates.delete(url)
    return
  }
  if(!r.name)return
  for(const url of r.urls)candidates.delete(url)
  if(early.size>=32 || existing)return
  const entry={record:r}
  early.set(d.requestId,entry)
  entry.answer=hold(d,r,entry).catch(()=>({})).then(answer=>{
    if(!entry.pending)early.delete(d.requestId)
    else setTimeout(()=>{if(early.get(d.requestId)===entry)early.delete(d.requestId)},15000)
    return answer
  })
  return entry.answer
}
async function hold(d,r,entry){
  const prefs=await rules()
  const sources=[...r.urls,d.originUrl,d.documentUrl].filter(Boolean)
  const eligible=p=>early.get(d.requestId)===entry && !r.conflict &&
    sources.every(url=>allowed({url,filename:r.name,state:'in_progress'},p))
  if(!eligible(prefs))return {}
  if(prefs.bypass){await api.storage.local.set({bypass:false});return {}}
  const automatic=prefs.automatic===true
  const token=crypto.randomUUID().replaceAll('-','')
  const choice=await ask(token,{url:r.url,name:r.name,size:r.size,automatic,verified:{etag:r.etag},
    referrer:d.originUrl||d.documentUrl,browserUrl:r.urls[0]})
  if(!eligible(prefs))return {}
  if(choice==='cancel'){
    await decision('Download cancelled.')
    return {cancel:true}
  }
  if(choice==='browser'||choice==='unavailable'){
    await decision('Kept in Firefox.')
    return {}
  }
  const latest=await rules()
  if(!eligible(latest) || (automatic&&!latest.automatic))return {}
  const result=await native({op:'prepare',token,url:r.url,name:r.name,size:r.size,etag:r.etag,
    automatic,confirmed:!automatic,meta:{accept:'*/*',language:navigator.language}})
  if(result.ok!==true || result.accepted!==true || result.token!==token || !eligible(latest)){
    if(!result.error)await native({op:'abort',token})
    await decision('Firefox kept the file. Hyper could not verify or accept it.')
    return {}
  }
  if(!result.existing)entry.pending={token,later:choice==='later'}
  return {cancel:true}
}
async function finishEarly(d,aborted){
  const pending=early.get(d.requestId)?.pending
  early.delete(d.requestId)
  if(!pending)return
  if(!aborted){
    await native({op:'abort',token:pending.token})
    return
  }
  if(!['NS_ERROR_ABORT','NS_BINDING_ABORTED'].includes(d.error)){
    await decision('Unexpected Firefox error. Check Review before retrying.')
    return
  }
  const msg={op:'commit',...pending}
  let ack=await native(msg)
  if(!ack.ok)ack=await native(msg)
  await decision(ack.ok?'Accepted by Hyper.':'Saved for review in Hyper.')
}
const requests={urls:['https://*/*','http://*/*'],types:['main_frame','sub_frame','other']}
api.webRequest.onErrorOccurred.addListener(d=>finishEarly(d,true),requests)
api.webRequest.onCompleted.addListener(d=>finishEarly(d,false),requests)
api.webRequest.onHeadersReceived.addListener(headers,requests,['blocking','responseHeaders'])
function proof(item) {
  const r=candidates.get(item.url)
  if(!r)return {reason:'No matching public response. Check site access and link type.'}
  for(const url of r.urls)if(candidates.get(url)===r)candidates.delete(url)
  if(Date.now()-r.time>12000)return {reason:'Response evidence expired.'}
  if(item.finalUrl && item.finalUrl!==r.url)return {reason:'Final URL differs from observed response.'}
  return r
}
async function ask(token,p){
  if(p.automatic)return 'now'
  const site=(link(p.referrer)||link(p.browserUrl)||link(p.url)).origin
  const offer={url:p.url,site,name:p.name||'',size:p.size,etag:p.verified?.etag,intercepted:!!p.verified}
  let reply=await native({op:'prompt',token,offer,split:true})
  if(reply.ok===true && reply.pending===true && reply.token===token){
    const deadline=reply.expires
    if(deadline===null ? offer.intercepted : !Number.isSafeInteger(deadline)||deadline>Date.now()+300000)return 'unavailable'
    if(p.id!=null)await api.alarms.create(key(token),{when:deadline+30000})
    while(reply.ok===true && reply.pending===true && reply.token===token){
      const left=deadline===null?8000:deadline-Date.now()
      if(left<=0)return 'unavailable'
      reply=await native({op:'wait',token},Math.min(left,8000))
    }
    if(deadline!==null && Date.now()>=deadline)return 'unavailable'
  }
  if(!offer.intercepted && reply.ok===false && reply.running===false)return 'offline'
  if(reply.ok!==true || reply.token!==token || !['now','later','cancel','browser'].includes(reply.choice))return 'unavailable'
  return reply.choice
}
function sameDownload(d,p){
  return d?.url===p.browserUrl && d.startTime===p.start &&
    (!d.finalUrl || d.finalUrl===p.url) && d.totalBytes===p.size
}
async function remember(t,p){
  // Persist only the download identity, never its URL, name or headers.
  if(p.id!=null)await api.storage.local.set({[key(t)]:{
    id:p.id,start:p.start,phase:p.phase,later:!!p.later
  }})
  await savePending(t,p)
}
async function recoverOne(t) {
  if(handling.has(t))return
  try {
    await recoverEntry(t)
  } catch {
    try {await api.alarms.create(key(t),{when:Date.now()+60000})}
    catch {await decision('Recovery pending. Check browser downloads.')}
  }
}
async function recoverEntry(t) {
  const entry=(await api.storage.local.get(key(t)))[key(t)]
  if(!entry){await forget(t);return}
  const item=await current(entry.id)
  if(entry.phase!=='cancelled'&&(!item||item.startTime!==entry.start)){await forget(t);return}
  if(entry.phase==='cancelled'){
    const r=await native({op:'commit',token:t,later:entry.later})
    if(!r.ok)throw Error('Commit pending')
  } else if(paused(item)||item.state==='in_progress'||item.state==='complete'){
    if(entry.phase==='accepted'||entry.phase==='preparing')await native({op:'abort',token:t})
    if(paused(item))await resume(entry)
  }
  // If an accepted download was interrupted before cancel was acknowledged,
  // leave the durable Review record for the user.
  await forget(t)
}
async function recoverAll(){
  const all=await api.storage.local.get(null)
  for(const k of Object.keys(all))if(/^handoff-[a-f0-9]{32}$/.test(k))await recoverOne(k.slice(8))
}
api.runtime.onStartup.addListener(recoverAll)

async function forget(t) {
  await api.storage.local.remove(key(t))
  await api.storage.session.remove(key(t))
  await api.alarms.clear(key(t))
}
async function release(t) {
  const p=await readPending(t)
  if(!p)return
  if(p.phase==='cancelled'){await recoverOne(t);return}
  if(p.phase==='accepted'||p.phase==='preparing'){
    // If cancellation already succeeded the durable Review entry owns the link.
    const item=p.id==null?null:await current(p.id)
    if(p.id!=null && !paused(item) && item?.state!=='in_progress'){
      await forget(t)
      return
    }
    await native({op:'abort',token:t})
  }
  await resume(p)
  await forget(t)
}
// A user cancellation ends this offer. It is never a handoff or a reason
// for recovery to resume the browser download.
async function cancelOffer(t,p){
  try {
    await forget(t)
    if(p.id!=null){
      const item=await current(p.id)
      if(!item || item.startTime!==p.start || item.url!==p.browserUrl ||
         (item.finalUrl && item.finalUrl!==p.url) || (item.totalBytes>0 && item.totalBytes!==p.size) ||
         (item.state!=='in_progress' && !item.paused)){
        return decision('Browser download changed or finished before cancellation.')
      }
      await api.downloads.cancel(p.id)
    }
    await decision('Download cancelled.')
  } catch {
    await decision('Could not confirm cancellation. Check the browser download.')
  }
}
async function offer(item,intercept,advanced=false) {
  if(!link(item.url)||item.incognito)return
  if(intercept && pendingIds.has(item.id))return
  if(intercept)pendingIds.add(item.id)
  const token=crypto.randomUUID().replaceAll('-','')
  let saved=false
  try {
    const p={start:item.startTime,id:intercept?item.id:null,browserUrl:item.url,url:item.url,
      referrer:item.referrer||'',name:basename(item),size:item.totalBytes>0?item.totalBytes:null,
      phase:'offered',running:true,automatic:false}
    if(intercept){
      const [prefs,session]=await Promise.all([rules(),api.storage.session.get(null)])
      if(Object.values(session).some(v=>v?.id===item.id))return
      const record=proof(item)
      const reason=blocked(item,prefs)
      if(reason||!item.startTime)return decision(reason||'Missing start time.')
      if(record.reason)return decision(record.reason)
      if(record.urls.some(url=>!allowed({...item,finalUrl:url},prefs)))return decision('Excluded site.')
      if(p.size && p.size!==record.size)return decision('Download length changed.')
      if(prefs.bypass){await api.storage.local.set({bypass:false});return decision('Bypassed.')}
      p.url=record.url
      p.size=record.size
      p.verified={etag:record.etag}
      p.automatic=prefs.automatic===true
    }
    p.confirmed=!advanced&&!p.automatic
    if(advanced){
      const info=await status()
      Object.assign(p,{folder:info.folder,connected:!!info.ok,running:!!info.running})
    }
    await remember(token,p)
    saved=true
    if(intercept||advanced)await api.alarms.create(key(token),{when:Date.now()+120000})
    if(advanced){
      const win=await api.windows.create({url:api.runtime.getURL('confirm.html#'+token),type:'popup',width:510,height:670})
      await savePending(token,{...p,windowId:win.id})
      return
    }
    // The dialog and the browser pause begin together, before any network probe.
    const [choice,pauseFailed]=await Promise.all([
      ask(token,p),intercept && api.downloads.pause(item.id).then(()=>false,()=>true)
    ])
    if(choice==='cancel'){
      await cancelOffer(token,p)
      return
    }
    if(choice==='offline'&&!intercept){
      // A manual context-menu link has no browser download to resume.
      await release(token)
      return offer(item,false,true)
    }
    if(choice==='browser'||choice==='unavailable'||pauseFailed){
      await release(token)
      return decision(choice==='browser'?'Kept in browser.':pauseFailed?'Could not pause the browser download.':'Hyper unavailable or window closed.')
    }
    if(intercept){
      let fresh=await current(item.id)
      for(const delay of [80,160,320,640,1000]){
        if(!fresh || fresh.totalBytes>0)break
        await new Promise(resolve=>setTimeout(resolve,delay))
        fresh=await current(item.id)
      }
      const latest=await rules()
      if(!paused(fresh) || !sameDownload(fresh,p) || (p.automatic&&!latest.automatic) ||
         !allowed({...fresh,filename:fresh.filename||p.name,state:'in_progress',paused:false,finalUrl:p.url},latest)){
        await release(token)
        return decision('Browser file, size or eligibility changed.')
      }
    }
    const result=await choose(token,choice,{name:p.name})
    await decision(result.error||'Accepted by Hyper.')
  } catch {
    if(saved)await release(token)
    await decision('Handoff interrupted. Check the browser and Hyper.')
  } finally {if(intercept)pendingIds.delete(item.id)}
}
const handling=new Set()
async function choose(t,choice,options={}) {
  if(handling.has(t))return {error:'Already processing.'}
  handling.add(t)
  try {
    const p=await readPending(t)
    if(!p)return {error:'This offer has expired.'}
    if(choice==='cancel'){await cancelOffer(t,p);return {ok:true}}
    if(!['now','later'].includes(choice))return {error:'Unknown action.'}
    const u=link(p.url), ref=link(p.referrer)
    const meta={accept:'*/*',language:navigator.language}
    if(p.id==null && options.ref && ref?.origin===u.origin)meta.referer=ref.origin+ref.pathname
    if(p.id==null && options.authorized && options.cookie && u.protocol==='https:'){
      meta.cookie=options.cookie
      meta.authorized=true
    }
    if(choice==='now'&&!p.running)return {error:'Open Hyper first, or choose Download later.'}
    if(p.id!=null) {
      const d=await current(p.id)
      if(!paused(d)||!sameDownload(d,p)){await release(t);return {error:'The browser download changed. No handoff made.'}}
    }
    await remember(t,{...p,phase:'preparing'})
    const request={op:'prepare',url:p.url,token:t,name:options.name||'',size:p.size,meta,etag:p.verified?.etag,
      automatic:!!p.automatic,confirmed:!!p.confirmed}
    const result=await native(request)
    if(result.ok===true && result.existing===true && result.accepted===true && result.token===t){
      if(p.id!=null){
        const d=await current(p.id)
        if(paused(d) && sameDownload(d,p))await api.downloads.cancel(p.id)
      }
      await forget(t)
      return {ok:true,note:'Hyper already has this download. No second copy was added.'}
    }
    if(result.ok!==true || result.accepted!==true || result.token!==t){
      await release(t)
      return {error:result.duplicate?'Already in Hyper. The browser kept this download.':'Hyper did not accept the request. The browser kept control.'}
    }
    await remember(t,{...p,phase:'accepted',later:choice==='later'})
    if(p.id!=null){
      const d=await current(p.id)
      if(!paused(d)||!sameDownload(d,p)){
        await release(t);return {error:'Download changed. Kept in browser.'}
      }
      await api.downloads.cancel(p.id)
      await remember(t,{...p,phase:'cancelled',later:choice==='later'})
    }
    const commit={op:'commit',token:t,later:choice==='later'}
    let ack=await native(commit)
    if(!ack.ok)ack=await native(commit)
    if(ack.ok||p.id==null)await forget(t)
    if(!ack.ok && p.id!=null)await api.alarms.create(key(t),{when:Date.now()+60000})
    if(!ack.ok)return {error:'Saved in Hyper. Open Hyper to check the Review queue.'}
    return {ok:true,note:!ack.running?'Saved. Open Hyper to continue.':''}
  } catch {
    try {await release(t)} catch {}
    return {error:'Handoff interrupted. Check the browser and Hyper before retrying.'}
  } finally {handling.delete(t)}
}
api.runtime.onInstalled.addListener(()=>{
  void recoverAll()
  api.contextMenus.removeAll().then(()=>api.contextMenus.create({
    id:'hyper',title:'Send link to Hyper',contexts:['link'],targetUrlPatterns:['http://*/*','https://*/*']
  })).then(()=>api.contextMenus.create({id:'advanced',title:'Hyper · Advanced link options',contexts:['link'],targetUrlPatterns:['http://*/*','https://*/*']}))
})
api.contextMenus.onClicked.addListener((info,tab)=>{
  if(['hyper','advanced'].includes(info.menuItemId)&&!tab?.incognito)return offer({url:info.linkUrl,referrer:info.pageUrl},false,info.menuItemId==='advanced')
})
api.downloads.onCreated.addListener(item=>offer(item,true))
api.windows.onRemoved.addListener(async id=>{
  const all=await api.storage.session.get(null)
  for(const [k,p] of Object.entries(all)){
    if(k.startsWith('handoff-')&&p.windowId===id&&!handling.has(k.slice(8)))await release(k.slice(8))
  }
})
api.alarms.onAlarm.addListener(async a=>{
  if(a.name.startsWith('handoff-')&&!handling.has(a.name.slice(8)))await recoverOne(a.name.slice(8))
})
api.runtime.onMessage.addListener((m,sender,reply)=>{
  if(sender.id!==api.runtime.id||!sender.url?.startsWith(api.runtime.getURL('')))return false
  const task=async()=>{
    if(m.op==='status')return status()
    if(!/^[a-f0-9]{32}$/.test(m.token))return {}
    if(m.op==='preview'){
      const p=await readPending(m.token)
      if(!p)return {}
      const u=link(p.url)
      return {site:u.origin,name:p.name,size:p.size,folder:p.folder,connected:p.connected,
        running:p.running,secure:p.id==null&&u.protocol==='https:',ref:p.id==null&&link(p.referrer)?.origin===u.origin}
    }
    if(m.op==='choose')return choose(m.token,m.choice,m.options)
    return {}
  }
  task().then(reply,()=>reply({error:'Connection failed.'}))
  return true
})
