const fs=require('node:fs'),vm=require('node:vm'),assert=require('node:assert/strict'),crypto=require('node:crypto')
const ts=require('typescript')
function loadHelpers(file,globals={}){
 const exports={}
 const code=ts.transpileModule(fs.readFileSync(file,'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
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
    resume:async()=>{dl.paused=false;log.push('resume')},cancel:async()=>{log.push('cancel');if(fail==='noCancel')throw Error();dl.state='interrupted'}}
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
Promise.all([...['chrome','chromium','firefox'].map(run),completionActions()]).then(results=>{
 fs.mkdirSync('target',{recursive:true})
 fs.writeFileSync('target/browser-tests.txt',results.join('\n'))
}).catch(error=>{fs.writeFileSync('target/browser-error.txt',error.stack);console.error(error);process.exitCode=1}).finally(()=>clearTimeout(watchdog))
