const api=globalThis.browser||chrome
const el=id=>document.getElementById(id)
const fields=['enabled','automatic','bypass','sites','include','exclude']
async function check(){
 const {lastDecision}=await api.storage.session.get('lastDecision')
 el('decision').textContent=lastDecision?'Last download · '+lastDecision:''
 const r=await api.runtime.sendMessage({op:'status'}).catch(()=>({}))
 el('status').textContent=!r.ok?'Not connected · open Hyper to register the host':r.running?'Connected · Hyper is running':'Host installed · Hyper is closed'
 el('status').classList.toggle('warning',!r.ok)
}
api.storage.local.get(fields).then(settings=>{
 for(const k of fields){const e=el(k);if(e.type==='checkbox')e.checked=!!settings[k];else e.value=settings[k]||''}
})
el('check').onclick=check
el('save').onclick=async()=>{
 const values={}
 for(const k of fields){const e=el(k);values[k]=e.type==='checkbox'?e.checked:e.value.trim()}
 const grant={origins:['https://*/*','http://*/*']}
 if(values.enabled && !await api.permissions.request(grant)){
   el('notice').textContent='Site access is needed for automatic checks. Manual links still work.'
   el('enabled').checked=false
   values.enabled=false
   await api.storage.local.set(values)
   return
 }
 if(!values.enabled)await api.permissions.remove(grant)
 await api.storage.local.set(values)
 el('notice').textContent='Rules saved'
}
check()
