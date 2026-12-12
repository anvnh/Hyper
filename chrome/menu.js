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
async function forget(t) {
  await api.storage.session.remove(key(t))
  await api.alarms.clear(key(t))
}
async function release(t) {
  const p=await readPending(t)
  if(!p)return
  if(p.phase==='accepted'){
    // If cancellation already succeeded the durable Review entry owns the link.
    if(p.id!=null && (await current(p.id))?.state==='interrupted'){
      await forget(t)
      return
    }
    await native({op:'abort',token:t})
  }
  if(p.id!=null)await resume(p.id)
  await forget(t)
}
async function offer(item,automatic) {
  if(!link(item.url)||item.incognito)return
  if(automatic && pendingIds.has(item.id))return
  if(automatic)pendingIds.add(item.id)
  const token=crypto.randomUUID().replaceAll('-','')
  let saved=false
  try {
    if(automatic) {
      if(Object.values(await api.storage.session.get(null)).some(p=>p.id===item.id))return
      const p=await rules()
      if(!allowed(item,p))return
      if(p.bypass) {await api.storage.local.set({bypass:false});return}
    }
    const bridge=await status()
    if((!bridge.ok || bridge.version!==1) && automatic)return
    if(automatic) {
      const fresh=await current(item.id)
      if(!fresh || !allowed(fresh,await rules()))return
      item=fresh
    }
    const pending={id:automatic?item.id:null,url:item.url,referrer:item.referrer||'',
      name:basename(item),size:item.totalBytes>0?item.totalBytes:null,folder:bridge.folder,
      running:!!bridge.running,connected:!!bridge.ok,phase:'offered'}
    await savePending(token,pending)
    saved=true
    await api.alarms.create(key(token),{when:Date.now()+120000})
    if(automatic)await api.downloads.pause(item.id)
    const win=await api.windows.create({url:api.runtime.getURL('confirm.html#'+token),type:'popup',width:510,height:670})
    if(await readPending(token))await savePending(token,{...pending,windowId:win.id})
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
    if(options.ref && ref?.origin===u.origin)meta.referer=ref.origin+ref.pathname
    if(options.authorized && options.cookie && u.protocol==='https:'){
      meta.cookie=options.cookie
      meta.authorized=true
    }
    if(choice==='now'&&!p.running)return {error:'Open Hyper first, or choose Download later.'}
    if(p.id!=null) {
      const d=await current(p.id)
      if(!d?.paused||d.state!=='in_progress'||d.url!==p.url){await forget(t);return {error:'The browser download changed. No handoff made.'}}
    }
    const request={op:'prepare',url:p.url,token:t,name:options.name||'',size:p.size,meta}
    let result=await native(request)
    if(!result.ok && !result.duplicate)result=await native(request)
    if(result.ok && result.existing && result.accepted===true && result.token===t){
      if(p.id!=null){
        const d=await current(p.id)
        if(d?.paused && d.url===p.url && d.state==='in_progress')await api.downloads.cancel(p.id)
      }
      await forget(t)
      return {ok:true,note:'Hyper already has this download. No second copy was added.'}
    }
    if(!result.ok || result.accepted!==true || result.token!==t){
      await release(t)
      await native({op:'abort',token:t})
      return {error:result.duplicate?'Already in Hyper. The browser kept this download.':'Hyper did not accept the request. The browser kept control.'}
    }
    await savePending(t,{...p,phase:'accepted'})
    if(p.id!=null){
      const d=await current(p.id)
      if(!d?.paused || d.state!=='in_progress'||d.url!==p.url){
        await native({op:'abort',token:t});await forget(t);return {error:'Download changed. Kept in browser.'}
      }
      await api.downloads.cancel(p.id)
    }
    const commit={op:'commit',token:t,later:choice==='later'}
    let ack=await native(commit)
    if(!ack.ok)ack=await native(commit)
    await forget(t)
    if(!ack.ok)return {error:'Saved in Hyper. Open Hyper to check the Review queue.'}
    return {ok:true,note:!ack.running?'Saved. Open Hyper to continue.':''}
  } catch {
    try {await release(t)} catch {}
    return {error:'Handoff interrupted. Check the browser and Hyper before retrying.'}
  } finally {handling.delete(t)}
}
api.runtime.onInstalled.addListener(()=>{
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
  if(a.name.startsWith('handoff-')&&!handling.has(a.name.slice(8)))await release(a.name.slice(8))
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
        running:p.running,secure:u.protocol==='https:',ref:link(p.referrer)?.origin===u.origin}
    }
    if(m.op==='choose')return choose(m.token,m.choice,m.options)
    return {}
  }
  task().then(reply,()=>reply({error:'Connection failed.'}))
  return true
})
