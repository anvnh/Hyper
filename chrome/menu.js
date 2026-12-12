chrome.runtime.onInstalled.addListener(()=>chrome.contextMenus.create({id:"brook",title:"Send link to Hyper",contexts:["link"],targetUrlPatterns:["http://*/*","https://*/*"]}))
chrome.contextMenus.onClicked.addListener(info=>{
 if(info.menuItemId==="brook")chrome.runtime.sendNativeMessage("dev.brook",{url:info.linkUrl},response=>{
 const err=chrome.runtime.lastError
 if(err||!response?.ok) console.error(err?.message||"Hyper unavailable")
 })
})
