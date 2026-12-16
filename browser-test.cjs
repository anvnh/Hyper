const fs=require('node:fs'),vm=require('node:vm'),assert=require('node:assert/strict'),crypto=require('node:crypto')
const ts=require('typescript')
function loadHelpers(file,globals={},transform=x=>x){
 const exports={}
 const code=ts.transpileModule(transform(fs.readFileSync(file,'utf8')),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022,jsx:ts.JsxEmit.React}}).outputText
 vm.runInNewContext(code,{exports,...globals})
 return exports
}
const {changes,validate}=loadHelpers('preferences.ts')
const options={directory:'C:\\My files',categories:{Music:'C:\\Music'},notifications:{dialog:true,failed:false},
 rate:0,connections:8,maximum:32,origin:32,concurrent:3,retries:5,backoff:1,connect:15,read:30,confirmation_timeout:60}
assert.equal(Object.keys(validate(options,'windows')).length,0)
assert.equal(JSON.stringify(changes(options,{...options,categories:{Music:options.categories.Music,Programs:''}})),'{}')
assert.equal(JSON.stringify(changes(options,{...options,categories:{},notifications:{dialog:true,failed:true}})),
 '{"categories":{"Music":""},"notifications":{"failed":true}}')
for(const [key,value] of Object.entries({directory:'relative',connections:9,rate:NaN,origin:0,
 concurrent:1.5,retries:6,backoff:-1,connect:3601,read:0,confirmation_timeout:90}))
 assert.ok(validate({...options,maximum:8,[key]:value},'windows')[key])
assert.ok(validate({...options,categories:{Music:'relative'}},'linux')['categories.Music'])
async function completionActions(){
 const calls=[],errors=[]
 let escape,fail=true
 const modules={
  react:{useCallback:f=>f,useRef:current=>({current}),useEffect:f=>f(),
   useState:value=>[value,next=>{if(typeof next==='string'&&next)errors.push(next)}]},
  './appearance':{useShowDialog:()=>true},
  './api':{action:async(op,arg)=>{
   if(op==='completion')return {}
   calls.push([op,arg])
   if(fail&&op==='open')throw 'File unavailable'
  }}
 }
 const {useCompletion}=loadHelpers('hooks.ts',{require:name=>modules[name],
  window:{addEventListener:(name,f)=>{if(name==='keydown')escape=f}}})
 const {run}=useCompletion()
 await run('showDialog',false)
 await run('open')
 assert.deepEqual(errors,['File unavailable'])
 assert.deepEqual(calls,[['showDialog',false],['open',undefined]])
 fail=false
 for(const op of ['open','folder']){
  calls.length=0
  const retry=op==='open'?run:useCompletion().run
  await Promise.all([retry(op),retry(op)])
  await retry(op)
  assert.deepEqual(calls,[[op,undefined],['close',undefined]])
 }
 calls.length=0
 useCompletion()
 escape({key:'Escape'})
 assert.deepEqual(calls,[['close',undefined]])
 return 'Completion dialog actions passed'
}
function mountHook(createHook){
 const slots=[],cleanups=new Map()
 let cursor=0,effects=[],rendering=false,queued=false,latest
 const depsEqual=(a,b)=>a&&b&&a.length===b.length&&a.every((v,i)=>Object.is(v,b[i]))
 const react={
  useState(init){
   const i=cursor++
   if(!(i in slots))slots[i]=typeof init==='function'?init():init
   return [slots[i],next=>{
    const val=typeof next==='function'?next(slots[i]):next
    if(!Object.is(val,slots[i])){slots[i]=val;rerender()}
   }]
  },
  useRef(init){const i=cursor++;if(!(i in slots))slots[i]={current:init};return slots[i]},
  useCallback(fn,deps){
   const i=cursor++
   if(!slots[i]||!depsEqual(slots[i].deps,deps))slots[i]={fn,deps}
   return slots[i].fn
  },
  useEffect(fn,deps){
   const i=cursor++,prev=slots[i]
   if(!prev||!deps||!depsEqual(prev.deps,deps)){slots[i]={deps};effects.push([i,fn])}
  },
  useSyncExternalStore(sub,get){
   const i=cursor++
   if(!slots[i]){
    slots[i]={val:get()}
    effects.push([i,()=>sub(()=>{
     const next=get()
     if(!Object.is(next,slots[i].val)){slots[i].val=next;rerender()}
    })])
   }
   return get()
  }
 }
 function rerender(){
  if(rendering){queued=true;return}
  do{
   queued=false;rendering=true;cursor=0;effects=[]
   latest=createHook()
   rendering=false
   const pending=effects;effects=[]
   for(const [i,fn] of pending){
    cleanups.get(i)?.()
    const cleanup=fn()
    if(typeof cleanup==='function')cleanups.set(i,cleanup)
    else cleanups.delete(i)
   }
  }while(queued)
 }
 return {react,mount:()=>{rerender();return ()=>latest},rerender,unmount:()=>{for(const fn of cleanups.values())fn()}}
}
async function batchDownloads(){
 const batch=loadHelpers('batch.ts',{URL,TextEncoder})
 const a='https://example.invalid/資料%20a.pdf?sig=first&x=1'
 const b=a.replace('first','other'),c='http://example.invalid/no-extension'
 const raw='  '+a+' \r\n\n'+b+'\n'+a+'\n'+c
 const parsed=batch.parseLinks(raw)
 assert.equal(parsed.duplicates,1)
 assert.equal(JSON.stringify(parsed.links.map(l=>[l.line,l.url])),JSON.stringify([[1,a],[3,b],[5,c]]))
 assert.ok(!parsed.links[0].origin.includes('sig'))
 const bad=batch.parseLinks('\nnope\nftp://x\nhttps://\nhttps://user:pass@host\nhttp://a/b\tc\nhttps:///file\nnope')
 assert.equal(bad.invalid,7)
 assert.equal(bad.issues[0].line,2)
 assert.ok(!JSON.stringify(bad.issues).includes('pass@host'))
 for(const n of [1,10,100,500,501]){
  const result=batch.parseLinks(Array.from({length:n},(_,i)=>c+'?i='+i).join('\n'))
  assert.equal(!!result.error,n>500)
  if(n<=500)assert.equal(result.links.length,n)
 }
 assert.equal(batch.oversized('é'.repeat(524288)),false)
 assert.ok(batch.parseLinks('é'.repeat(524289)).error)
 assert.equal(batch.parseLinks(c+'?x='+'b'.repeat(65536)).links.length,1)
 assert.equal(batch.batchTime('2000-01-01T12:00'),0)
 assert.equal(batch.batchTime('2037-02-30T12:00'),0)
 assert.equal(batch.batchTime('2099-02-28T12:00'),new Date(2099,1,28,12).getTime()/1000)
 let hook,reply,submissions=[],added=0
 const h=mountHook(()=>hook(count=>{added+=count}))
 const action=async(op,arg)=>{
  if(op==='pasteBatch')return 'é'.repeat(524289)
  if(op==='previewBatch'){
   if(arg.some(e=>e.name==='CON'))throw 'Invalid file name'
   return {names:arg.map(e=>e.name||'a.pdf'),ticket:'once',categories:{},rules:[],folder:'/default'}
  }
  assert.equal(op,'addBatch')
  submissions.push(arg)
  return new Promise((resolve,reject)=>{reply={resolve,reject}})
 }
 hook=loadHelpers('hooks.ts',{require:name=>({react:h.react,'./batch':batch,'./api':{action}})[name]}).useBatch
 const get=h.mount()
 await get().next()
 assert.equal(get().step,1)
 get().edit(raw+'\nunsupported')
 await get().next(true)
 assert.match(get().error,/1 MiB/)
 assert.equal(get().input.text,raw+'\nunsupported')
 await get().next()
 assert.equal(get().step,2)
 get().removeInvalid()
 get().selectAll(false)
 assert.equal(get().selected.length,0)
 await get().next()
 assert.equal(get().step,2)
 get().selectAll(true)
 get().update(b,{selected:false})
 get().update(c,{name:'CON'})
 get().remove(a)
 assert.equal(get().input.duplicates,0)
 assert.equal(get().selected.length,1)
 get().back()
 get().edit(c+'\n'+b)
 await get().next()
 assert.equal(get().selected[0].name,'CON')
 assert.equal(get().selected[0].url,c)
 await get().next()
 assert.equal(get().step,2)
 assert.match(get().error,/file name/)
 get().update(c,{name:'custom'})
 get().update(b,{name:'temporary'})
 get().update(b,{name:''})
 get().update(b,{selected:true})
 await get().next()
 get().setCommon(true)
 get().setQueue('Files')
 get().setStart('later')
 let pick
 const picker=mountHook(()=>Directory({value:get().directory,change:get().setDirectory,placeholder:''}))
 const react={...require('react'),...picker.react}
 const {Directory}=loadHelpers('dialogs.tsx',{require:name=>({
  react:{...react,default:react},'./api':{chooseDirectory:()=>new Promise(r=>{pick=r})},
  './button':{Button:'button'},'lucide-react':{Folder:'span'}
 })[name]})
 const controls=picker.mount()
 const fields=()=>controls().props.children[0].props.children
 const delayed=fields()[1].props.onClick()
 get().setQueue('Updated')
 pick('/new path')
 await delayed
 assert.equal(get().directory,'/new path')
 const stale=fields()[1].props.onClick()
 fields()[0].props.onChange({target:{value:'/edited'}})
 pick('/stale')
 await stale
 assert.equal(get().directory,'/edited')
 picker.unmount()
 const submit=get().next
 const saving=submit()
 await submit()
 assert.equal(submissions.length,1)
 assert.equal(submissions[0].entries[1].name,undefined)
 assert.equal(submissions[0].entries[0].name,'custom')
 assert.equal(submissions[0].queue,'Updated')
 reply.resolve({error:'Write failed'})
 await saving
 assert.equal(get().error,'Write failed')
 assert.equal(get().directory,'/edited')
 assert.equal(get().selected.length,2)
 const retry=get().next()
 reply.reject(Error('transport'))
 await retry
 await get().next()
 assert.equal(get().uncertain,true)
 assert.equal(submissions.length,2)
 assert.equal(added,0)
 h.unmount()
 const reopened=mountHook(()=>freshHook(()=>{}))
 const freshHook=loadHelpers('hooks.ts',{require:name=>({react:reopened.react,'./batch':batch,'./api':{action}})[name]}).useBatch
 const fresh=reopened.mount()
 assert.equal(fresh().step,1)
 assert.equal(fresh().input.text,'')
 assert.equal(fresh().uncertain,false)
 reopened.unmount()
 return 'Batch parsing, selection, folder picker, validation and submission checks passed'
}
async function settingsSync(){
 const flush=()=>new Promise(r=>setTimeout(r,0))
 class FakeEvent{constructor(type){this.type=type}}
 class FakeKeyboardEvent extends FakeEvent{constructor(type,init={}){super(type);this.key=init.key??''}}
 const basePrefs=(override={})=>({
  directory:'C:\\Downloads',categories:{Music:'C:\\Music'},rate:0,theme:'system',
  notifications:{dialog:true,completed:false,failed:true},
  progress:{show:true,alwaysOnTop:false,closeOnComplete:true,rememberBounds:true},
  connections:8,origin:32,maximum:32,concurrent:3,retries:5,backoff:1,connect:15,read:30,
  confirmation_timeout:60,...override
 })
 const makeSnapshot=(current,revision=1,defaults=basePrefs())=>({
  revision,current,defaults,rules:[['Music','mp3'],['Video','mp4']],registration:'OK',version:'0.1.0',os:'windows',arch:'x86_64'
 })
 function setup(){
  const listeners=new Map(),calls=[]
  let channel=null
  const doc={documentElement:{dataset:{}}}
  const win={
   addEventListener(t,fn){if(!listeners.has(t))listeners.set(t,new Set());listeners.get(t).add(fn)},
   removeEventListener(t,fn){listeners.get(t)?.delete(fn)},
   dispatchEvent(e){for(const fn of [...(listeners.get(e.type)??[])])fn(e)}
  }
  const pending=new Map()
  let nextSeq=1,rev=0
  const defer=(op,arg)=>new Promise((resolve,reject)=>{pending.set(nextSeq++,{op,arg,resolve,reject})})
  const handlers={preferences:null,settings:null}
  let harness,useSettings
  const tauriCore={
   Channel:class{constructor(){channel=this}},
   invoke:async(cmd,arg)=>{
    if(cmd==='subscribe_appearance')return
    throw Error('Unexpected invoke '+cmd)
   }
  }
  const prefsMod=loadHelpers('preferences.ts')
  harness=mountHook(()=>useSettings())
  const modules={
   react:harness.react,
   './preferences':prefsMod,
   './api':{
    action:async(op,arg)=>{
     calls.push([op,arg])
     if(op==='close')return null
     if(handlers[op])return handlers[op](arg)
     return defer(op,arg)
    },
    capture:async()=>{},subscribe:async()=>{},subscribeProgress:async()=>{}
   }
  }
  modules['./appearance']=loadHelpers('appearance.ts',{
   require:name=>name==='react'?harness.react:name==='@tauri-apps/api/core'?tauriCore:modules[name],
   matchMedia:()=>({matches:false,addEventListener:()=>{}}),
   document:doc
  })
  useSettings=loadHelpers('hooks.ts',{
   require:name=>modules[name],
   window:win,Event:FakeEvent,KeyboardEvent:FakeKeyboardEvent
  }).useSettings
  const get=harness.mount()
  return {
   get,calls,pending,handlers,win,FakeEvent,FakeKeyboardEvent,
   emitDialog:(dialog,revision)=>{
    rev=revision??(rev+1)
    channel.onmessage({theme:'system',dialog,revision:rev})
   },
   resolveNext:(op,val)=>{
    const entry=[...pending.entries()].find(([,v])=>v.op===op)
    assert.ok(entry,'Expected pending '+op)
    pending.delete(entry[0])
    entry[1].resolve(val)
   },
   rejectNext:(op,err)=>{
    const entry=[...pending.entries()].find(([,v])=>v.op===op)
    assert.ok(entry,'Expected pending '+op)
    pending.delete(entry[0])
    entry[1].reject(err)
   },
   unmount:()=>harness.unmount()
  }
 }

 // 1. Older IPC response arriving after a newer appearance event.
 {
  const ctx=setup()
  ctx.emitDialog(true,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:true,completed:false,failed:true}}),1))
  await flush()
  ctx.get().edit(d=>({...d,rate:500}))
  const saving=ctx.get().save(false,()=>{})
  await flush()
  ctx.emitDialog(false,3)
  ctx.resolveNext('settings',{current:basePrefs({rate:500,notifications:{dialog:true,completed:false,failed:true}}),revision:2})
  await saving
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  assert.equal(ctx.get().data.current.rate,500)
  assert.equal(ctx.get().draft.rate,500)
  assert.equal(ctx.get().dirty,false)
  ctx.unmount()
 }

 // 2. External notification event arriving after an Apply response.
 {
  const ctx=setup()
  ctx.emitDialog(true,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs(),1))
  await flush()
  ctx.get().edit(d=>({...d,rate:250}))
  const saving=ctx.get().save(false,()=>{})
  await flush()
  ctx.resolveNext('settings',{current:basePrefs({rate:250}),revision:2})
  await saving
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,true)
  ctx.emitDialog(false,3)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  assert.equal(ctx.get().dirty,false)
  ctx.unmount()
 }

 // 3. Initialization with reordered events and snapshots (all arrival orders).
 {
  // Newer event (rev 2) arrives before older snapshot (rev 1).
  const ctx=setup()
  ctx.emitDialog(false,2)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:true,completed:false,failed:true}}),1))
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  ctx.unmount()
 }
 {
  // Snapshot (rev 1, dialog: false) resolves before initial subscription event (rev 1) arrives.
  const ctx=setup()
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:false,completed:false,failed:true}}),1))
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  ctx.emitDialog(false,1)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  ctx.unmount()
 }
 {
  // Older event (rev 1, dialog: false) arrives before newer snapshot (rev 2, dialog: true).
  const ctx=setup()
  ctx.emitDialog(false,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:true,completed:false,failed:true}}),2))
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,true)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  ctx.unmount()
 }
 {
  // Snapshot is in flight (rev 1, dialog: false) while subscription delivers rev 2 (dialog: true, same as initial placeholder).
  const ctx=setup()
  ctx.emitDialog(true,2)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:false,completed:false,failed:true}}),1))
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,true)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  ctx.unmount()
 }

 // 4. External changes to untouched fields, 5. preserving dirty fields, 6. multiple rapid external changes.
 {
  const ctx=setup()
  ctx.emitDialog(true,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs(),1))
  await flush()
  ctx.get().edit(d=>({...d,rate:300}))
  ctx.emitDialog(false,2)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  assert.equal(ctx.get().draft.rate,300)
  assert.equal(ctx.get().dirty,true)
  ctx.handlers.settings=async patch=>{
   assert.equal(JSON.stringify(patch),JSON.stringify({rate:300}))
   return {current:basePrefs({rate:300,notifications:{dialog:false,completed:false,failed:true}}),revision:3}
  }
  await ctx.get().save(false,()=>{})
  await flush()
  assert.equal(ctx.get().data.current.rate,300)
  assert.equal(ctx.get().dirty,false)

  // Multiple rapid external notification changes on untouched field (including an ignored stale rev).
  for(const [next,r] of [[true,4],[false,5],[true,6],[false,5],[true,7]]){
   ctx.emitDialog(next,r)
  }
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,true)
  assert.equal(ctx.get().draft.notifications.dialog,true)

  // Dirty dialog edit becomes clean when external change matches local draft.
  ctx.get().edit(d=>({...d,notifications:{...d.notifications,dialog:false}}))
  await flush()
  assert.equal(ctx.get().dirty,true)
  ctx.emitDialog(false,8)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  assert.equal(ctx.get().dirty,false)
  ctx.unmount()
 }
 {
  const ctx=setup()
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:false,completed:false,failed:true}}),1))
  await flush()
  ctx.get().edit(d=>({...d,notifications:{...d.notifications,dialog:true},rate:450}))
  ctx.emitDialog(false,1)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  assert.equal(ctx.get().draft.rate,450)
  assert.equal(ctx.get().dirty,true)
  ctx.unmount()
 }
 {
  // Unrelated draft edit made while Apply is in flight is preserved alongside external dialog change.
  const ctx=setup()
  ctx.emitDialog(true,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs(),1))
  await flush()
  ctx.get().edit(d=>({...d,rate:600}))
  const saving=ctx.get().save(false,()=>{})
  await flush()
  ctx.get().edit(d=>({...d,concurrent:6}))
  ctx.emitDialog(false,3)
  ctx.resolveNext('settings',{current:basePrefs({rate:600,notifications:{dialog:true,completed:false,failed:true}}),revision:2})
  await saving
  await flush()
  assert.equal(ctx.get().data.current.rate,600)
  assert.equal(ctx.get().data.current.concurrent,3)
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.rate,600)
  assert.equal(ctx.get().draft.concurrent,6)
  assert.equal(ctx.get().draft.notifications.dialog,false)
  assert.equal(ctx.get().dirty,true)
  ctx.unmount()
 }

 // 7. Save failure and retry, Apply and Cancel semantics.
 {
  const ctx=setup()
  ctx.emitDialog(true,1)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs(),1))
  await flush()
  ctx.get().edit(d=>({...d,rate:700,directory:'C:\\Bad'}))
  const failing=ctx.get().save(false,()=>{})
  await flush()
  ctx.rejectNext('settings','directory: Cannot create the download folder')
  await failing
  await flush()
  assert.equal(ctx.get().draft.rate,700)
  assert.equal(ctx.get().draft.directory,'C:\\Bad')
  assert.equal(ctx.get().data.current.rate,0)
  assert.equal(ctx.get().errors.directory,'Cannot create the download folder')
  assert.equal(ctx.get().dirty,true)

  ctx.get().edit(d=>({...d,directory:'C:\\Downloads'}))
  const succeeding=ctx.get().save(false,()=>{})
  await flush()
  ctx.resolveNext('settings',{current:basePrefs({rate:700}),revision:2})
  await succeeding
  await flush()
  assert.equal(ctx.get().data.current.rate,700)
  assert.equal(ctx.get().dirty,false)

  // Escape directly after successful Apply closes without discard prompt.
  ctx.win.dispatchEvent(new ctx.FakeKeyboardEvent('keydown',{key:'Escape'}))
  await flush()
  assert.equal(ctx.get().prompt,undefined)
  assert.deepEqual(ctx.calls.at(-1),['close',undefined])

  // Edit after successful Apply, then Cancel discards only unapplied edit.
  ctx.get().edit(d=>({...d,concurrent:9}))
  assert.equal(ctx.get().dirty,true)
  ctx.win.dispatchEvent(new ctx.FakeEvent('settings-close'))
  await flush()
  assert.equal(ctx.get().prompt,'discard')
  const settingsCallsBefore=ctx.calls.filter(([op])=>op==='settings').length
  await ctx.get().close()
  assert.equal(ctx.calls.filter(([op])=>op==='settings').length,settingsCallsBefore)
  assert.equal(ctx.get().data.current.rate,700)
  ctx.unmount()
 }

 // 8. Restore defaults remains a draft operation and interacts cleanly with external preference changes.
 {
  const ctx=setup()
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({rate:500,notifications:{dialog:false,completed:false,failed:true}}),1))
  await flush()
  const settingsCallsBefore=ctx.calls.filter(([op])=>op==='settings').length
  ctx.get().edit(ctx.get().data.defaults)
  await flush()
  assert.equal(ctx.calls.filter(([op])=>op==='settings').length,settingsCallsBefore)
  assert.equal(ctx.get().data.current.rate,500)
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.rate,0)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  assert.equal(ctx.get().dirty,true)
  // Delayed initial subscription event (rev 1, false) does not wipe out Restore defaults' draft (true).
  ctx.emitDialog(false,1)
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,false)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  assert.equal(ctx.get().dirty,true)
  ctx.unmount()
 }

 // 9. Delayed folder picker & category picker via real settings.tsx + dialogs.tsx.
 {
  const realReact=require('react')
  const listeners=new Map(),calls=[]
  let channel=null,rendered=null,pickResolve=null
  const doc={documentElement:{dataset:{}},querySelector:()=>null,getElementById:()=>({})}
  const win={
   addEventListener(t,fn){if(!listeners.has(t))listeners.set(t,new Set());listeners.get(t).add(fn)},
   removeEventListener(t,fn){listeners.get(t)?.delete(fn)},
   dispatchEvent(e){for(const fn of [...(listeners.get(e.type)??[])])fn(e)}
  }
  const pending=new Map()
  let nextSeq=1
  const defer=(op,arg)=>new Promise((resolve,reject)=>{pending.set(nextSeq++,{op,arg,resolve,reject})})
  let SettingsWindow
  const harness=mountHook(()=>{rendered=SettingsWindow();return rendered})
  const reactMod={...realReact,...harness.react}
  const apiMod={
   action:async(op,arg)=>{calls.push([op,arg]);if(op==='close')return null;return defer(op,arg)},
   chooseDirectory:()=>new Promise(r=>{pickResolve=r}),
   capture:async()=>{},subscribe:async()=>{},subscribeProgress:async()=>{}
  }
  const prefsMod=loadHelpers('preferences.ts')
  const appearanceMod=loadHelpers('appearance.ts',{
   require:name=>name==='react'?reactMod:name==='@tauri-apps/api/core'?{
    Channel:class{constructor(){channel=this}},
    invoke:async()=>undefined
   }:null,
   matchMedia:()=>({matches:false,addEventListener:()=>{}}),
   document:doc
  })
  const hooksMod=loadHelpers('hooks.ts',{
   require:name=>name==='react'?reactMod:name==='./api'?apiMod:name==='./appearance'?appearanceMod:prefsMod,
   window:win,Event:FakeEvent,KeyboardEvent:FakeKeyboardEvent
  })
  const Icon=()=>null
  const iconsProxy=new Proxy({},{get:()=>Icon})
  const dialogsMod=loadHelpers('dialogs.tsx',{
   require:name=>name==='react'?{...realReact,default:realReact,useRef:current=>({current}),useState:v=>[v,()=>{}],useEffect:()=>{}}:name==='lucide-react'?iconsProxy:name==='./api'?apiMod:name==='./button'?{Button:p=>realReact.createElement('button',p)}:null
  })
  loadHelpers('settings.tsx',{
   require:name=>({
    react:{...reactMod,default:reactMod},
    'react-dom/client':{createRoot:()=>({render:fn=>{SettingsWindow=fn.type}})},
    'lucide-react':iconsProxy,
    './api':apiMod,
    './button':{Button:p=>realReact.createElement('button',p)},
    './dialogs':dialogsMod,
    './hooks':hooksMod,
    './preferences':prefsMod,
    './icons/ATTRIBUTION.txt?raw':'Attribution',
    './style.css':{}
   })[name],
   URL:class{constructor(){this.href='hyper.svg'}},
   requestAnimationFrame:fn=>fn(),
   document:doc,window:win,Event:FakeEvent,KeyboardEvent:FakeKeyboardEvent
  },src=>src.replace('import.meta.url','"file:///settings.tsx"'))

  const find=(node,pred)=>{
   if(!node||typeof node!=='object')return null
   if(Array.isArray(node)){for(const item of node){const m=find(item,pred);if(m)return m}return null}
   if(pred(node))return node
   return node.props?find(node.props.children,pred):null
  }
  const textOf=node=>typeof node==='string'||typeof node==='number'?String(node):Array.isArray(node)?node.map(textOf).join(''):node?.props?.children?textOf(node.props.children):''
  const clickButton=name=>find(rendered,el=>typeof el.type==='function'||el.type==='button'?textOf(el)===name&&el.props?.onClick:false).props.onClick()

  harness.mount()
  channel.onmessage({theme:'system',dialog:true,revision:1})
  const initEntry=[...pending.entries()].find(([,v])=>v.op==='preferences')
  pending.delete(initEntry[0])
  initEntry[1].resolve({...makeSnapshot(basePrefs(),1)})
  await flush()

  // 9a. Delayed folder picker returning after an external notification change (only directory in patch).
  clickButton('Downloads')
  const dirEl=find(rendered,el=>el.type===dialogsMod.Directory&&el.props?.label==='Default download folder')
  const pick1=find(dialogsMod.Directory(dirEl.props),el=>el.props?.title==='Choose folder').props.onClick()
  channel.onmessage({theme:'system',dialog:false,revision:2})
  await flush()
  pickResolve('C:\\New')
  await pick1
  await flush()
  calls.length=0
  clickButton('Apply')
  await flush()
  const onlyDir=calls.find(([op])=>op==='settings')
  assert.equal(JSON.stringify(onlyDir[1]),JSON.stringify({directory:'C:\\New'}))
  const save1=[...pending.entries()].find(([,v])=>v.op==='settings')
  pending.delete(save1[0])
  save1[1].resolve({current:basePrefs({directory:'C:\\New',notifications:{dialog:false,completed:false,failed:true}}),revision:3})
  await flush()

  // 9b. Delayed folder picker returning after unrelated local speed-limit edit (both preserved).
  const dirEl2=find(rendered,el=>el.type===dialogsMod.Directory&&el.props?.label==='Default download folder')
  const pick2=find(dialogsMod.Directory(dirEl2.props),el=>el.props?.title==='Choose folder').props.onClick()
  find(rendered,el=>el.type==='input'&&el.props?.['aria-label']==='Global speed limit').props.onChange({target:{valueAsNumber:500}})
  await flush()
  pickResolve('C:\\Newer')
  await pick2
  await flush()
  calls.length=0
  clickButton('Apply')
  await flush()
  const dirAndRate=calls.find(([op])=>op==='settings')
  assert.equal(JSON.stringify(dirAndRate[1]),JSON.stringify({directory:'C:\\Newer',rate:500}))
  const save2=[...pending.entries()].find(([,v])=>v.op==='settings')
  pending.delete(save2[0])
  save2[1].resolve({current:basePrefs({directory:'C:\\Newer',rate:500,notifications:{dialog:false,completed:false,failed:true}}),revision:4})
  await flush()

  // 9c. Delayed category folder picker returning after an external change & sibling category edit.
  clickButton('Categories')
  const musicDir=find(rendered,el=>el.type===dialogsMod.Directory&&el.props?.label==='Music folder')
  const musicPick=find(dialogsMod.Directory(musicDir.props),el=>el.props?.title==='Choose folder').props.onClick()
  channel.onmessage({theme:'system',dialog:true,revision:5})
  await flush()
  find(rendered,el=>el.type===dialogsMod.Directory&&el.props?.label==='Video folder').props.change('D:\\Video')
  await flush()
  pickResolve('D:\\Music')
  await musicPick
  await flush()
  calls.length=0
  clickButton('Apply')
  await flush()
  const catCall=calls.find(([op])=>op==='settings')
  assert.equal(JSON.stringify(catCall[1]),JSON.stringify({categories:{Music:'D:\\Music',Video:'D:\\Video'}}))
  const catSave=[...pending.entries()].find(([,v])=>v.op==='settings')
  pending.delete(catSave[0])
  catSave[1].resolve({current:basePrefs({directory:'C:\\Newer',rate:500,categories:{Music:'D:\\Music',Video:'D:\\Video'}}),revision:6})
  await flush()
  harness.unmount()
 }

 // 10. Older appearance event arriving during Apply before newer authoritative settings response.
 {
  const ctx=setup()
  ctx.emitDialog(false,2)
  ctx.resolveNext('preferences',makeSnapshot(basePrefs({notifications:{dialog:false,completed:false,failed:true}}),2))
  await flush()
  ctx.get().edit(d=>({...d,notifications:{...d.notifications,dialog:true},rate:900}))
  const saving=ctx.get().save(false,()=>{})
  await flush()
  // Older appearance event (rev 2, dialog: false) arrives before newer Apply response (rev 3, dialog: true).
  ctx.emitDialog(false,2)
  ctx.resolveNext('settings',{current:basePrefs({rate:900,notifications:{dialog:true,completed:false,failed:true}}),revision:3})
  await saving
  await flush()
  assert.equal(ctx.get().data.current.notifications.dialog,true)
  assert.equal(ctx.get().draft.notifications.dialog,true)
  assert.equal(ctx.get().data.current.rate,900)
  ctx.unmount()
 }

 return 'Settings synchronization and conflict checks passed'
}
const {percentDone,percentText,needsConfirmation}=loadHelpers('utils.ts')
const complete={status:'Complete'},partial={status:'Paused'}
assert.ok(needsConfirmation('delete',[complete]))
assert.ok(needsConfirmation('cancel',[partial]))
assert.ok(needsConfirmation('remove',[complete,partial]))
assert.ok(!needsConfirmation('remove',[complete]))
assert.ok(!needsConfirmation('resume',[partial]))
for(const [done,size,status,text] of [
 [76,10000,'Downloading','0.76%'],[1,3,'Paused','33.33%'],[2**40,2**41,'Downloading','50.00%'],
 [0,0,'Downloading','—'],[999999,1000000,'Downloading','99.99%'],[10,10,'Finalizing','99.99%'],
 [10,10,'Failed','99.99%'],[0,0,'Complete','100%']
])assert.equal(percentText(percentDone({done,size,status})),text)
const {fileType}=loadHelpers('fileType.ts')
for(const [ext,expected] of Object.entries({iso:'ISO Disk Image',zip:'ZIP Archive','7z':'7-Zip Archive',exe:'Windows Executable',msi:'Windows Installer',pdf:'PDF Document',mp4:'MP4 Video',mp3:'MP3 Audio'}))
 assert.equal(fileType(ext,'application/octet-stream'),expected)
assert.equal(fileType('exe','application/pdf'),'PDF Document')
assert.equal(fileType('unknown','application/x-unknown'),'Unknown')
async function run(label){
 const dir=label==="chromium"?"chrome":label
 const manifest=JSON.parse(fs.readFileSync(dir+'/manifest.json','utf8'))
 if(dir==='chrome')assert.ok(manifest.key.length>300)
 assert.ok(!manifest.permissions.includes('cookies'))
 const event=()=>({addListener(fn,filter,options){this.fire=fn;this.options=options}})
 const prefs={enabled:true,sites:'ignore.test',include:'zip',exclude:'exe',bypass:false}
 const memory={},log=[]
 let checked='',promptToken=''
 let fail='',token='',dl
 const api={
  webRequest:{onCompleted:event(),onErrorOccurred:event(),onBeforeRedirect:event(),onHeadersReceived:event()},
  runtime:{onStartup:event(),onInstalled:event(),onMessage:event(),getURL:x=>'extension://local/'+x,sendNativeMessage:async (host,m)=>{
    assert.equal(host,'dev.hyper');log.push(m.op)
    if(m.op==='probe'||m.op==='prepare')checked=m.url
    if(fail==='later' && m.op==='commit')assert.equal(m.later,true)
    if(fail==='later' && m.op==='prompt')assert.equal(m.offer.name,'Linux Image.iso')
    if(fail===m.op)throw Error('offline')
    if(m.op==='prompt'){
      assert.equal(m.split,true)
      if(fail==='deadline')return {ok:true,token:m.token,pending:true,expires:Date.now()-1}
      if(fail==='split')return {ok:true,token:m.token,pending:true,expires:Date.now()+30000}
      assert.ok(!m.offer.site.includes('?'))
      assert.match(m.token,/^[a-f0-9]{32}$/)
      promptToken=m.token
      assert.ok(m.offer.url.startsWith('http'))
      assert.equal(m.offer.intercepted,!!m.offer.etag)
      if(fail==='stale')return {ok:true,choice:'cancel',token:'wrong'}
      if(fail==='offline')return {ok:false,running:false}
      if(fail==='closed')return {ok:false}
      if(fail==='change')dl.totalBytes=49
      if(fail==='replaced')dl={...dl,startTime:'different'}
      if(fail==='badReply')return {ok:false,choice:'cancel'}
      if(['replaced','noPause','noCancel'].includes(fail))return {ok:true,choice:'cancel',token:m.token}
      return {ok:true,choice:['cancel','later','browser'].includes(fail)?fail:'now',token:m.token}
    }
    if(m.op==='wait')return {ok:true,token:m.token,choice:'browser'}
    if(m.op==='prepare'){
      assert.equal(m.confirmed,!m.automatic)
      if(m.confirmed)assert.equal(m.token,promptToken)
      assert.ok(!('directory' in m))
    }
    if(fail==='mismatch'&&m.op==='prepare')return {ok:true,accepted:true,token:'wrong'}
    if(fail==='duplicate'&&m.op==='prepare')return {ok:true,accepted:true,existing:true,token:m.token}
    return {ok:true,verified:true,version:1,running:true,accepted:m.op==='prepare',token:m.token}
  }},
  action:{setBadgeText:async()=>{}},
  storage:{local:{get:async()=>prefs,set:async v=>Object.assign(prefs,v),remove:async k=>delete prefs[k]},
    session:{get:async()=>memory,set:async v=>Object.assign(memory,v),remove:async k=>delete memory[k]}},
  windows:{create:async opt=>{token=opt.url.split('#')[1];assert.ok(!opt.url.includes('secret'));return {id:6}},onRemoved:event()},
  alarms:{onAlarm:event(),create:async()=>{},clear:async()=>{}},contextMenus:{onClicked:event()},
  downloads:{onCreated:event(),onDeterminingFilename:event(),search:async()=>[dl],pause:async()=>{log.push('pause');if(fail==='noPause')throw Error();dl.paused=true},
    resume:async()=>{dl.paused=false;log.push('resume')},cancel:async()=>{
     log.push('cancel')
     if(fail==='noCancel'||fail==='rejectCancel')throw Error()
     dl.state='interrupted'
     if(fail==='lostCancel')throw Error()
    }}
 }
 const env={URL,crypto,clearTimeout,setTimeout:(fn,n)=>n===15000?setTimeout(fn,n).unref():setTimeout(fn,n),navigator:{language:'en'},[dir==='chrome'?'chrome':'browser']:api}
 vm.runInNewContext(fs.readFileSync(dir+'/menu.js','utf8')+'\nglobalThis.chooseTest=choose;globalThis.reset=()=>candidates.clear()',env)
 for(const file of ['options','confirm'])new vm.Script(fs.readFileSync(dir+'/'+file+'.js','utf8'))
 const fresh=()=>{env.reset();log.length=0;token='';dl={id:17,url:'https://a.test/i.zip',totalBytes:50,startTime:'2026-01-01',filename:'i.zip',state:'in_progress'};observe()}
 const observe=(patch={})=>{
   api.webRequest.onHeadersReceived.fire({url:dl.url,tabId:3,statusCode:200,method:'GET',
     responseHeaders:[{name:'Content-Length',value:'50'},{name:'ETag',value:'"a"'}],...patch})
 }
 for(const item of [{incognito:true},{url:'blob:xyz'},{filename:'a.exe'},{referrer:'https://sub.ignore.test/'},{state:'complete'},{url:'https://a.test/i.zip?secret=1'}]){
   fresh();await api.downloads.onCreated.fire({...dl,...item});assert.equal(log.length,0)
 }
 for(const patch of [{method:'POST'},{statusCode:302},{responseHeaders:[{name:'Vary',value:'Cookie'}]}]){
   fresh();env.reset();observe(patch);await api.downloads.onCreated.fire(dl);assert.equal(log.length,0)
 }
 fresh();observe({method:'POST'});await api.downloads.onCreated.fire(dl);assert.equal(log.length,0)
 fresh();env.reset();await api.downloads.onCreated.fire(dl);assert.equal(log.length,0)
 fresh();prefs.bypass=true;await api.downloads.onCreated.fire(dl);assert.equal(log.length,0);assert.equal(prefs.bypass,false)
 for(fail of ['prompt','badReply','browser','closed','offline','stale','change','cancel','noPause','noCancel','replaced','prepare','commit','duplicate','']){
   fresh();await api.downloads.onCreated.fire(dl)
   assert.deepEqual(log.slice(0,2),['prompt','pause'])
   if(['cancel','noPause','noCancel','replaced'].includes(fail)){
     await api.runtime.onStartup.fire()
     assert.deepEqual(log,fail==='replaced'?['prompt','pause']:['prompt','pause','cancel'])
     assert.ok(!Object.keys(prefs).some(k=>k.startsWith('handoff-')))
     continue
   }
   if(['prompt','badReply','browser','closed','offline','stale','change','prepare'].includes(fail)){
     if(['browser','closed','offline','stale'].includes(fail))assert.deepEqual(log,['prompt','pause','resume'])
     assert.ok(log.includes('resume')&&!log.includes('cancel'));continue
   }
   assert.ok(log.indexOf('prepare')<log.indexOf('cancel')&&log.includes('cancel'))
   if(fail==='duplicate')assert.ok(!log.includes('commit'))
   else assert.ok(log.indexOf('commit')>log.indexOf('cancel'))
   assert.ok(!log.includes('resume'))
   if(fail==='commit'){fail='';log.length=0;await api.runtime.onStartup.fire();assert.deepEqual(log,['commit'])}
 }
 for(fail of ['rejectCancel','lostCancel']){
   fresh()
   await api.downloads.onCreated.fire(dl)
   await api.runtime.onStartup.fire()
   const expected=['prompt','pause','prepare','cancel']
   if(fail==='rejectCancel')expected.push('abort','resume')
   assert.deepEqual(log,expected)
 }
 for(fail of ['deadline','split']){
   fresh()
   await api.downloads.onCreated.fire(dl)
   assert.deepEqual(log,fail==='deadline'?['prompt','pause','resume']:['prompt','pause','wait','resume'])
 }
 fail='cancel'
 fresh();dl.totalBytes=-1
 await api.downloads.onCreated.fire(dl)
 assert.deepEqual(log,['prompt','pause','cancel'])
 fresh()
 await api.contextMenus.onClicked.fire({menuItemId:'hyper',linkUrl:dl.url},{})
 assert.deepEqual(log,['prompt'])
 fail='offline'
 fresh()
 await api.contextMenus.onClicked.fire({menuItemId:'hyper',linkUrl:dl.url},{})
 assert.deepEqual(log,['prompt','ping'])
 assert.ok(token)
 await api.windows.onRemoved.fire(6)
 fail=''
 fresh();prefs.automatic=true;await api.downloads.onCreated.fire(dl)
 assert.deepEqual(log,['pause','prepare','cancel','commit'])
 prefs.automatic=false
 fresh();dl.paused=true;prefs['handoff-'+'a'.repeat(32)]={id:17,start:dl.startTime,phase:'offered'}
 await api.runtime.onStartup.fire()
 assert.equal(dl.paused,false)
 // A redirected ISO may be identified by either end of the chain.
 prefs.include='iso'
 const original='https://download.example.test/Fedora.iso',mirror='https://mirror.test/Fedora.iso'
 for(const mode of ['original','final','both','post','excluded']){
   fresh();env.reset()
   dl={...dl,url:mode==='final'?mirror:original,filename:'Fedora.iso',totalBytes:3400000000}
   if(mode==='both')dl.finalUrl=mirror
   const url=mode==='excluded'?'https://ignore.test/Fedora.iso':mirror
   api.webRequest.onBeforeRedirect.fire({url:original,redirectUrl:url,method:mode==='post'?'POST':'GET',requestId:'r'})
   observe({url,requestId:'r',responseHeaders:[{name:'Content-Length',value:'3400000000'},{name:'ETag',value:'"image"'}]})
   await api.downloads.onCreated.fire({...dl,totalBytes:-1})
   if(mode==='excluded'||mode==='post'){assert.equal(log.length,0);continue}
   assert.equal(checked,mirror)
   assert.equal(dl.paused,true)
   assert.deepEqual(log,['prompt','pause','prepare','cancel','commit'])
 }
 assert.equal(manifest.permissions.includes('webRequestBlocking'),dir==='firefox')
 if(dir==='firefox'){
   for(fail of ['cancel','prepare','']){
     fresh();env.reset()
     const url=mirror+'?download=1&version=42'
     const answer=await api.webRequest.onHeadersReceived.fire({url,type:'main_frame',tabId:4,requestId:'f',method:'GET',statusCode:200,
       responseHeaders:[{name:'Content-Disposition',value:'attachment; filename="Fedora.iso"'},{name:'Content-Length',value:'3400000000'},{name:'ETag',value:'"iso"'}]})
     if(fail==='cancel'){
       assert.equal(answer.cancel,true)
       await api.webRequest.onErrorOccurred.fire({requestId:'f',error:'NS_ERROR_ABORT'})
       assert.deepEqual(log,['prompt'])
       continue
     }
     if(fail){assert.ok(!answer.cancel&&!log.includes('commit'));continue}
     assert.equal(answer.cancel,true)
     assert.equal(checked,url)
     assert.deepEqual(log,['prompt','prepare'])
     await api.webRequest.onErrorOccurred.fire({requestId:'f',error:'NS_BINDING_ABORTED'})
     assert.deepEqual(log,['prompt','prepare','commit'])
   }
 }
 const binary={url:mirror,requestId:'binary',type:'main_frame',tabId:9,method:'GET',statusCode:200,
   responseHeaders:[{name:'Content-Type',value:'application/octet-stream'},
     {name:'Content-Length',value:'50'},{name:'ETag',value:'"image"'}]}
 const navigation=(patch={})=>api.webRequest.onHeadersReceived.fire({...binary,...patch})
 const start=()=>{
   fresh();env.reset()
   dl={...dl,url:mirror,filename:'Fedora.iso'}
 }
 const headers=api.webRequest.onHeadersReceived
 assert.equal(headers.options.includes('blocking'),dir==='firefox')
 if(dir==='firefox'){
   for(const patch of [{type:'other'},{type:'sub_frame'},{tabId:-1},{incognito:true},{fromCache:true},
     {method:'POST'},{statusCode:206},{originUrl:'https://ignore.test/page'},{url:mirror+'?token=bad'},
     ...['Content-Disposition:inline','Content-Disposition:attachment; filename="../fake.iso"',
         'Content-Encoding:gzip','Set-Cookie:','Cache-Control:private','Content-Range:bytes 0-49/100',
         'Content-Length:50','Vary:Authorization'].map(s=>{
       const [name,value]=s.split(':')
       return {responseHeaders:[...binary.responseHeaders,{name,value}]}
     }),
     ...[['ETag','W/"image"'],['Content-Length','5e1'],['Content-Type','text/html'],
         ['Content-Type','application/pdf']].map(([k,v])=>({responseHeaders:binary.responseHeaders.map(
       h=>h.name===k?{name:k,value:v}:h)}))]){
     start()
     assert.ok(!(await navigation(patch))?.cancel)
     assert.deepEqual(log,[])
   }
   for(fail of ['cancel','prompt','badReply','browser','closed','offline','stale','prepare','mismatch','duplicate','']){
     start()
     const first=navigation()
     const repeated=navigation()
     assert.equal(log.length,0)
     const answer=await first
     assert.equal((await repeated).cancel,answer.cancel)
     assert.equal(!!answer.cancel,!fail||fail==='duplicate'||fail==='cancel')
     if(['browser','closed','offline','stale'].includes(fail))assert.deepEqual(log,['prompt'])
     if(fail==='cancel')assert.deepEqual(log,['prompt'])
     const before=[...log]
     assert.equal(log.filter(x=>x==='prompt').length,1)
     await api.downloads.onCreated.fire(dl)
     assert.deepEqual(log,before)
     await api.webRequest.onErrorOccurred.fire({requestId:'binary',error:'NS_ERROR_ABORT'})
     if(!fail)assert.deepEqual(log,['prompt','prepare','commit'])
     else assert.deepEqual(log,before)
   }
   start()
   fail=''
   prefs.automatic=true
   assert.ok((await navigation()).cancel)
   await api.webRequest.onErrorOccurred.fire({requestId:'binary',error:'NS_BINDING_ABORTED'})
   assert.deepEqual(log,['prepare','commit'])
   prefs.automatic=false
   for(const mode of ['post','excluded','later']){
     start()
     api.webRequest.onBeforeRedirect.fire({requestId:'binary',method:mode==='post'?'POST':'GET',
       url:mode==='excluded'?'https://ignore.test/file.iso':original,redirectUrl:mirror})
     fail=mode
     const answer=await navigation({responseHeaders:[...binary.responseHeaders,
       {name:'Content-Disposition',value:"attachment; filename*=UTF-8''Linux%20Image.iso"}]})
     if(mode==='later'){
       assert.equal(answer.cancel,true)
       assert.equal(checked,mirror)
       await api.webRequest.onErrorOccurred.fire({requestId:'binary',error:'NS_ERROR_ABORT'})
       assert.deepEqual(log,['prompt','prepare','commit'])
     }else{
       assert.ok(!answer?.cancel)
       await api.downloads.onCreated.fire({...dl,url:original})
       assert.deepEqual(log,[])
     }
   }
   fail=''
   start()
   prefs.bypass=true
   assert.ok(!(await navigation()).cancel)
   await api.downloads.onCreated.fire(dl)
   assert.deepEqual(log,[])
   assert.equal(prefs.bypass,false)
   start()
   const conflict=navigation()
   await navigation({requestId:'conflict'})
   assert.ok(!(await conflict).cancel)
   assert.deepEqual(log,[])
   for(const end of ['completed','unexpected','abandoned']){
     start()
     const response=navigation({url:'http://mirror.test/Fedora.iso'})
     const error={requestId:'binary',error:'NS_ERROR_NET_TIMEOUT'}
     if(end==='abandoned'){
       await api.webRequest.onErrorOccurred.fire(error)
       assert.ok(!(await response).cancel)
       assert.deepEqual(log,[])
       continue
     }
     assert.ok((await response).cancel)
     if(end==='completed')await api.webRequest.onCompleted.fire(error)
     else await api.webRequest.onErrorOccurred.fire(error)
     assert.deepEqual(log,end==='completed'?['prompt','prepare','abort']:['prompt','prepare'])
   }
   start()
   dl.state='interrupted';dl.paused=true;dl.canResume=true
   prefs['handoff-'+'c'.repeat(32)]={id:dl.id,start:dl.startTime,phase:'offered'}
   await api.runtime.onStartup.fire()
   assert.deepEqual(log,['resume'])
 }else{
   const gate=api.downloads.onDeterminingFilename.fire
   for(fail of ['cancel','browser','closed','stale','prepare','']){
     start()
     navigation()
     const created=api.downloads.onCreated.fire(dl)
     const released=new Promise(resolve=>{
       assert.equal(gate(dl,()=>{log.push('suggest');resolve()}),true)
     })
     assert.deepEqual(log,[])
     await created
     await released
     assert.equal(log.filter(x=>x==='prompt').length,1)
     assert.equal(log.at(-1),'suggest')
     if(fail==='cancel')assert.deepEqual(log,['prompt','pause','cancel','suggest'])
     else assert.ok(log.includes(fail?'resume':'commit'))
     assert.equal(log.filter(x=>x==='suggest').length,1)
   }
   start()
   gate(dl,()=>log.push('plain'))
   assert.deepEqual(log,['plain'])
   start()
   navigation()
   const first=new Promise(resolve=>gate(dl,resolve))
   await api.downloads.onCreated.fire(dl)
   await first
   assert.deepEqual(log,['prompt','pause','prepare','cancel','commit'])
 }
 const firstKey='handoff-'+'a'.repeat(32), secondKey='handoff-'+'b'.repeat(32)
 api.storage.local.get=async()=>prefs
 for(const k of Object.keys(prefs))if(k.startsWith('handoff-'))delete prefs[k]
 prefs[firstKey]={id:1,start:'x',phase:'offered'}
 prefs[secondKey]={id:2,start:'x',phase:'offered'}
 const resumed=[], alarms=[]
 api.alarms.create=async name=>alarms.push(name)
 api.downloads.search=async()=>[{startTime:'x',state:'in_progress',paused:true}]
 api.downloads.resume=async id=>{
   if(id===1&&!alarms.length)throw Error('Temporary resume failure')
   resumed.push(id)
 }
 await api.runtime.onStartup.fire()
 assert.deepEqual(resumed,[2])
 assert.deepEqual(alarms,[firstKey])
 assert.ok(prefs[firstKey]&&!prefs[secondKey])
 await api.alarms.onAlarm.fire({name:firstKey})
 assert.deepEqual(resumed,[2,1])
 assert.ok(!prefs[firstKey])
 return label+' simulated API checks passed including interception timing, fallback and verified redirects'
}
// An unresolved suggest callback must fail the test even if the event loop is otherwise idle.
const watchdog=setTimeout(()=>{throw Error('Browser handoff timed out')},10000)
Promise.all([...['chrome','chromium','firefox'].map(run),completionActions(),settingsSync(),batchDownloads()]).then(results=>{
 fs.mkdirSync('target',{recursive:true})
 fs.writeFileSync('target/browser-tests.txt',results.join('\n'))
}).catch(error=>{fs.writeFileSync('target/browser-error.txt',error.stack);console.error(error);process.exitCode=1}).finally(()=>clearTimeout(watchdog))
