/* Native Messaging only. No content scripts, page access, or cookie-store permission. */
const api = globalThis.browser || chrome
const host = 'dev.hyper'
const defaults = {enabled:false, sites:'', exclude:'', include:'', bypass:false}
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
function allowed(item,p) {
  if(!p.enabled || item.incognito || item.byExtensionId || item.state!=='in_progress'||item.paused||!link(item.url))return false
  if(item.danger && !['safe','accepted'].includes(item.danger))return false
  if(item.finalUrl&&!link(item.finalUrl))return false
  const sites = words(p.sites).map(x=>x.replace(/^\*\./,'').replace(/^\./,''))
  for(const raw of [item.url,item.finalUrl,item.referrer]) {
    const u=link(raw)
    if(u && sites.some(x=>u.hostname===x || u.hostname.endsWith('.'+x)))return false
  }
  const name=basename(item).toLowerCase()
  const matches = ext => name.endsWith('.'+ext.replace(/^\./,''))
  if(words(p.exclude).some(matches))return false
  return !words(p.include).length || words(p.include).some(matches)
}
async function native(message) {
  let timer
  try {
    const response=await Promise.race([
      api.runtime.sendNativeMessage(host,message),
      new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Unavailable')),8000)})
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
async function resume(id) {
  if(id==null)return
  const item=await current(id)
  if(item?.paused && item.state==='in_progress')await api.downloads.resume(id)
}
// DownloadItem alone doesn't establish a method. Only match one recent,
// direct response. Never inspect request headers, request bodies or cookies.
const candidates=new Map()
function observed(d) {
  const time=Date.now()
  for (const [key,record] of candidates) if(time-record.time>12000)candidates.delete(key)
  if(d.incognito || d.tabId<0 || !link(d.url) || /[?#]/.test(d.url))return
  if(candidates.size>=128)candidates.delete(candidates.keys().next().value)
  const previous=candidates.get(d.url)
  const headers=d.responseHeaders||[]
  const field=k=>headers.filter(h=>h.name.toLowerCase()===k).map(h=>h.value||'').join(',')
  const size=Number(field('content-length')), etag=field('etag')
  const ok=!previous && d.method==='GET' && d.statusCode===200 && !d.fromCache &&
    /^"[\x21\x23-\x7e]{1,256}"$/.test(etag) &&
    Number.isSafeInteger(size)&&size>0 &&
    !field('content-encoding') && !field('www-authenticate') &&
    !/cookie|authorization|\*/i.test(field('vary')) &&
    !/private|no-store/i.test(field('cache-control')) &&
    !/html|json|xml/i.test(field('content-type'))
  candidates.set(d.url,{time,ok,etag,size})
}
api.webRequest.onHeadersReceived.addListener(observed,
  {urls:['https://*/*','http://*/*'],types:['main_frame','sub_frame','other']},['responseHeaders'])
function proof(item) {
  const record=candidates.get(item.url)
  candidates.delete(item.url)
  if(!record?.ok || Date.now()-record.time>12000 ||
     (item.finalUrl && item.finalUrl!==item.url) || item.totalBytes!==record.size)return null
  return {etag:record.etag,size:record.size}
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
  const entry=(await api.storage.local.get(key(t)))[key(t)]
  if(!entry){await forget(t);return}
  const item=await current(entry.id)
  if(entry.phase!=='cancelled'&&(!item||item.startTime!==entry.start)){await forget(t);return}
  if(entry.phase==='cancelled'){
    const r=await native({op:'commit',token:t,later:entry.later})
    if(!r.ok){await api.alarms.create(key(t),{when:Date.now()+60000});return}
  } else if(item.state==='in_progress'||item.state==='complete'){
    if(entry.phase==='accepted'||entry.phase==='preparing')await native({op:'abort',token:t})
    if(item.paused && item.state==='in_progress')await resume(entry.id)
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
    if(p.id!=null && (await current(p.id))?.state!=='in_progress'){
      await forget(t)
      return
    }
    await native({op:'abort',token:t})
  }
  if(p.id!=null && (await current(p.id))?.startTime===p.start)await resume(p.id)
  await forget(t)
}
async function offer(item,automatic) {
  if(!link(item.url)||item.incognito)return
  if(automatic && pendingIds.has(item.id))return
  if(automatic)pendingIds.add(item.id)
  const token=crypto.randomUUID().replaceAll('-','')
  let saved=false,verified=null
  try {
    if(automatic) {
      if(Object.values(await api.storage.session.get(null)).some(p=>p.id===item.id))return
      const p=await rules()
      if(!allowed(item,p)||!item.startTime)return
      verified=proof(item)
      if(!verified)return
      if(p.bypass) {await api.storage.local.set({bypass:false});return}
    }
    const bridge=await status()
    if((!bridge.ok || bridge.version!==1) && automatic)return
    if(automatic) {
      const check=await native({op:'probe',url:item.url,...verified})
      if(!check.ok || !check.verified)return
      const fresh=await current(item.id)
      if(!fresh || fresh.url!==item.url||fresh.startTime!==item.startTime||(fresh.finalUrl && fresh.finalUrl!==item.url)||fresh.totalBytes!==verified.size|| !allowed(fresh,await rules()))return
      item=fresh
    }
    const pending={start:item.startTime,verified,id:automatic?item.id:null,url:item.url,referrer:item.referrer||'',
      name:basename(item),size:item.totalBytes>0?item.totalBytes:null,folder:bridge.folder,
      running:!!bridge.running,connected:!!bridge.ok,phase:'offered'}
    await remember(token,pending)
    saved=true
    await api.alarms.create(key(token),{when:Date.now()+120000})
    if(automatic)await api.downloads.pause(item.id)
    const win=await api.windows.create({url:api.runtime.getURL('confirm.html#'+token),type:'popup',width:510,height:670})
    const latest=await readPending(token)
    if(latest && latest.phase==='offered')await savePending(token,{...latest,windowId:win.id})
  } catch {
    if(saved)await release(token)
  } finally {pendingIds.delete(item.id)}
}
const handling=new Set()
async function choose(t,choice,options={}) {
  if(handling.has(t))return {error:'Already processing.'}
  handling.add(t)
  try {
    const p=await readPending(t)
    if(!p)return {error:'This offer has expired.'}
    if(choice==='cancel'){await release(t);return {ok:true}}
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
      if(!d?.paused||d.state!=='in_progress'||d.url!==p.url||(d.finalUrl && d.finalUrl!==p.url)||d.startTime!==p.start||d.totalBytes!==p.size){await release(t);return {error:'The browser download changed. No handoff made.'}}
    }
    await remember(t,{...p,phase:'preparing'})
    const request={op:'prepare',url:p.url,token:t,name:options.name||'',size:p.size,meta,etag:p.verified?.etag}
    let result=await native(request)
    if(!result.ok && !result.duplicate && !result.error)result=await native(request)
    if(result.ok && result.existing && result.accepted===true && result.token===t){
      if(p.id!=null){
        const d=await current(p.id)
        if(d?.paused && d.url===p.url && (!d.finalUrl||d.finalUrl===p.url) && d.startTime===p.start && d.totalBytes===p.size && d.state==='in_progress')await api.downloads.cancel(p.id)
      }
      await forget(t)
      return {ok:true,note:'Hyper already has this download. No second copy was added.'}
    }
    if(!result.ok || result.accepted!==true || result.token!==t){
      await release(t)
      await native({op:'abort',token:t})
      return {error:result.duplicate?'Already in Hyper. The browser kept this download.':'Hyper did not accept the request. The browser kept control.'}
    }
    await remember(t,{...p,phase:'accepted',later:choice==='later'})
    if(p.id!=null){
      const d=await current(p.id)
      if(!d?.paused || d.state!=='in_progress'||d.url!==p.url||(d.finalUrl && d.finalUrl!==p.url)||d.startTime!==p.start||d.totalBytes!==p.size){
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
  }))
})
api.contextMenus.onClicked.addListener((info,tab)=>{
  if(info.menuItemId==='hyper'&&!tab?.incognito)void offer({url:info.linkUrl,referrer:info.pageUrl},false)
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
