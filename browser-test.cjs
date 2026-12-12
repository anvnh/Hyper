const fs=require('node:fs'),vm=require('node:vm'),assert=require('node:assert/strict'),crypto=require('node:crypto')
async function run(label){
 const dir=label==="chromium"?"chrome":label
 const manifest=JSON.parse(fs.readFileSync(dir+'/manifest.json','utf8'))
 if(dir==='chrome')assert.ok(manifest.key.length>300)
 assert.ok(!manifest.permissions.includes('cookies'))
 const event=()=>({addListener(fn){this.fire=fn}})
 const prefs={enabled:true,sites:'ignore.test',include:'zip',exclude:'exe',bypass:false}
 const memory={},log=[]
 let fail='',token='',dl
 const api={
  webRequest:{onHeadersReceived:event()},
  runtime:{onStartup:event(),onInstalled:event(),onMessage:event(),getURL:x=>'extension://local/'+x,sendNativeMessage:async (host,m)=>{
    assert.equal(host,'dev.hyper');log.push(m.op)
    if(fail===m.op)throw Error('offline')
    if(fail==='duplicate'&&m.op==='prepare')return {ok:true,accepted:true,existing:true,token:m.token}
    return {ok:true,verified:true,version:1,running:true,accepted:m.op==='prepare',token:m.token}
  }},
  action:{setBadgeText:async()=>{}},
  storage:{local:{get:async()=>prefs,set:async v=>Object.assign(prefs,v),remove:async k=>delete prefs[k]},
    session:{get:async()=>memory,set:async v=>Object.assign(memory,v),remove:async k=>delete memory[k]}},
  windows:{create:async opt=>{token=opt.url.split('#')[1];assert.ok(!opt.url.includes('secret'));return {id:6}},onRemoved:event()},
  alarms:{onAlarm:event(),create:async()=>{},clear:async()=>{}},contextMenus:{onClicked:event()},
  downloads:{onCreated:event(),search:async()=>[dl],pause:async()=>{dl.paused=true;log.push('pause')},
    resume:async()=>{dl.paused=false;log.push('resume')},cancel:async()=>{dl.state='interrupted';log.push('cancel')}}
 }
 const env={URL,crypto,clearTimeout,setTimeout,navigator:{language:'en'},[dir==='chrome'?'chrome':'browser']:api}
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
 fresh();await api.downloads.onCreated.fire(dl);dl.totalBytes=49;await env.chooseTest(token,'now',{})
 assert.deepEqual(log,['ping','probe','pause','resume'])
 fresh();env.reset();await api.downloads.onCreated.fire(dl);assert.equal(log.length,0)
 fresh();prefs.bypass=true;await api.downloads.onCreated.fire(dl);assert.equal(log.length,0);assert.equal(prefs.bypass,false)
 for(fail of ['ping','probe','prepare','commit','duplicate','']){
   fresh();await api.downloads.onCreated.fire(dl)
   if(fail==='ping'){assert.deepEqual(log,['ping']);continue}
   if(fail==='probe'){assert.deepEqual(log,['ping','probe']);continue}
   assert.equal(dl.paused,true)
   await env.chooseTest(token,'now',{})
   if(fail==='prepare'){assert.ok(log.includes('resume')&&!log.includes('cancel'));continue}
   assert.ok(log.indexOf('prepare')<log.indexOf('cancel')&&log.includes('cancel'))
   if(fail==='duplicate')assert.ok(!log.includes('commit'))
   else assert.ok(log.indexOf('commit')>log.indexOf('cancel'))
   assert.ok(!log.includes('resume'))
   if(fail==='commit'){fail='';log.length=0;await api.runtime.onStartup.fire();assert.deepEqual(log,['commit'])}
 }
 fresh();await api.downloads.onCreated.fire(dl);await env.chooseTest(token,'cancel',{})
 assert.deepEqual(log,['ping','probe','pause','resume'])
 fresh();await api.downloads.onCreated.fire(dl);await api.windows.onRemoved.fire(6)
 assert.deepEqual(log,['ping','probe','pause','resume'])
 fresh();await api.downloads.onCreated.fire(dl)
 for(const k of Object.keys(memory))delete memory[k]
 await api.runtime.onStartup.fire()
 assert.equal(dl.paused,false)
 return label+' simulated API checks passed'
}
Promise.all(['chrome','chromium','firefox'].map(run)).then(results=>{
 fs.mkdirSync('target',{recursive:true})
 fs.writeFileSync('target/browser-tests.txt',results.join('\n'))
}).catch(error=>{fs.writeFileSync('target/browser-error.txt',error.stack);console.error(error);process.exitCode=1})
