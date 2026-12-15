import {formatSessionUsageTokensShort as short} from './usage.js'
const $=id=>document.getElementById(id), fmt=x=>short(x,'zh')
const invoke=window.__TAURI__.core.invoke
let paused=true,stopEpoch=0
function showSafety(record,alert=false){
 paused=!!record
 if(paused)stopEpoch++
 $('guard').classList.toggle('halt',paused)
 $('guardTitle').textContent=paused?'已暂停全部账号操作':'保护已开启'
 $('guardInfo').textContent=paused?[record.source,record.reason,record.at?new Date(record.at*1000).toLocaleString():''].filter(Boolean).join(' · '):'身份不符仅暂停对应账号 · 安全告警全局暂停'
 $('guardAction').textContent=paused?'检查并恢复':'立即暂停'
 $('safetyText').textContent=paused?$('guardInfo').textContent+'。请在官方页面核实身份与安全提示。恢复不会重放操作。':'仅检测工作台可见的返回信息。浏览器中单独出现验证时请立即暂停。'
 $('resumeBox').hidden=!paused
 $('verified').checked=false
 $('resume').disabled=true
 if(paused&&alert){
 for(const modal of document.querySelectorAll('dialog[open]'))if(modal!==$('safetyModal'))modal.close('cancel')
 if(!$('safetyModal').open)$('safetyModal').showModal()
 }
}
async function safety(action='read',alert=false){
 try{const state=await invoke('safety',{action});showSafety(state?.reason?state:null,alert)}
 catch{showSafety({source:'本机',reason:'无法读取或保存保护状态，请关闭工作台检查'},true)}
}
$('guardAction').onclick=()=>paused?showPanel():safety('pause',true)
function showPanel(){if(!$('safetyModal').open)$('safetyModal').showModal()}
$('guardDetails').onclick=showPanel
$('guardClose').onclick=()=>$('safetyModal').close()
$('verified').onchange=()=>{$('resume').disabled=!$('verified').checked}
$('resume').onclick=async()=>{
 if(!$('verified').checked)return
 await safety('resume')
 if(!paused){loadHolds();$('safetyModal').close();$('msg').textContent='已恢复。此前的请求已取消，请按需手动操作。'}
}
const safetyReady=safety('read',true)
async function call(k,a){
 if(k!=='open_tool'&&(k!=='accounts'||a.mode==='profiles'))return invoke(k,a)
 await safetyReady
 if(paused){showPanel();throw Error('账号安全中心已暂停')}
 const epoch=stopEpoch
 try{
 const result=await invoke(k,a)
 if(result?.hold){
 acceptHold(result.hold)
 $('holds').scrollIntoView({block:'center'})
 throw Error('身份不符，仅暂停 '+result.hold.target+'。实际登录 '+result.hold.actual)
 }
 if(result?.error==='pending')throw Error('暂时无法确认 CLI 登录身份，未暂停。请稍后点击「识别当前」。')
 if(epoch!==stopEpoch)throw Error('操作已取消')
 return result
 }catch(err){
 await safety('read',true)
 if(paused)throw Error('账号安全中心已暂停')
 throw err
 }
}

const accountHolds=new Map()
function renderHolds(){
 const panel=$('holds')
 panel.replaceChildren()
 for(const [key,h] of accountHolds){
 const item=document.createElement('article')
 item.className='identityHold'
 const text=document.createElement('div')
 text.textContent=h.provider+' · 仅此账号暂停\n绑定邮箱　'+h.target+'\n实际登录　'+h.actual+'\n'+new Date(h.at*1000).toLocaleString()+' 核对结果 · 其他账号仍可用'
 const release=document.createElement('button')
 release.textContent='核对后解除'
 release.onclick=async()=>{
 if(paused||busy)return
 if(release.textContent==='核对后解除'){release.textContent='确认仅解除此账号';return}
 release.disabled=true
 try{
 const r=await call('accounts',{mode:'release',target:h.target,edge:h.provider,n:0})
 if(r.released){accountHolds.delete(key);renderHolds();$('msg').textContent='已解除该账号暂停，没有自动重试。'}
 }finally{release.disabled=false}}
 item.append(text,release);panel.append(item)
 }
}
function acceptHold(h){
 accountHolds.set(h.provider+'|'+h.target,h)
 renderHolds()
}
async function loadHolds(){
 if(paused)return
 try{
 const r=await invoke('accounts',{mode:'holds',target:'',edge:'',n:0})
 if(Array.isArray(r?.items)){accountHolds.clear();r.items.forEach(acceptHold);renderHolds()}
 }catch{}
}
safetyReady.then(loadHolds)

const names=JSON.parse(localStorage.names||'["默认环境"]'),sel=$('env'),note=s=>$('note').textContent=s
names.forEach((s,i)=>s&&sel.add(new Option(s,i)))
let seq=0
async function refresh(){
 const ticket=++seq
 try{
 const d=await call('status',{n:+sel.value})
 if(ticket!==seq)return
 for(const k of ['cli','ide'])$(k).textContent=d[k]?'已安装':'未找到'
 document.querySelectorAll('[data-op]').forEach(b=>b.disabled=!d[b.dataset.op==='ide'?'ide':'cli'])
 $('state').textContent=d.exists?'已建目录':'待初始化'
 const r=d.rows, max=Math.max(1,...r.map(a=>a[0]+a[1]))
 $('rows').replaceChildren()
 for(const [i,o,c,t] of r){
 const el=document.createElement('div')
 el.className='item'
 const date=new Date(t)
 for(const str of [date.toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'}),'','输入  '+fmt(i),'输出  '+fmt(o),'缓存  '+(i&&c!=null?Math.round(100*c/i)+'%':'—')]){
 const node=document.createElement('span');node.textContent=str
 if(!str){node.className='track';const fill=document.createElement('div');fill.className='fill';fill.style.width=100*(i+o)/max+'%';node.append(fill)}
 el.append(node)}
 $('rows').append(el)}
 if(!r.length)$('rows').textContent='尚无可读取的已完成回合'
 const [i,o,c]=r[0]||[]
 $('coach').textContent='Prompt Coach　·　'+(!r.length?'等待记录':o>=2500?'输出较长，下次可要求只返回改动部分。':i>5000&&c!=null&&c/i<.3?'缓存命中偏低，尝试把固定约束放在开头。':'最近一轮暂无明显优化建议。')
 if(await call('ready',{summary:JSON.stringify({cli:d.cli,ide:d.ide,rows:r.length,overflow:document.documentElement.scrollWidth>innerWidth,guardText:document.getElementById("guardTitle").textContent,bindingSaved:await initialBinding(),cancelButton:!!document.getElementById('stopLogin'),holds:!!document.getElementById("holds"),security:!!document.getElementById("guard"),chat:typeof document.getElementById('addChat').onclick==='function',height:document.body.scrollHeight,profiles:(await call('accounts',{mode:'profiles',target:'',n:0,edge:''})).profiles?.length})})){
 await query('codex','')
 await query('quota','')
 await call('ready',{summary:JSON.stringify({codex:$('cx').querySelectorAll('progress').length,board:$('board').children.length,google:$('gx').querySelectorAll('progress').length,overflow:document.documentElement.scrollWidth>innerWidth})})}
 }catch(e){note(String(e))}}
async function op(kind){
 const n=+sel.value
 note('正在处理…')
 try{const msg=await call('open_tool',{kind,n});if(n===+sel.value){note(msg);await refresh()}}catch(e){note(String(e))}}
function dialog(mode){
 const m=$('modal'),add=mode==='add',login=mode==='login'
 $('name').hidden=!add;$('name').value=''
 $('title').textContent=add?'新建 Codex 环境':login?'在所选环境登录':'Antigravity 手动切换'
 $('desc').textContent=add?'为账号设置名称。确定后将启动官方登录，使用独立 CODEX_HOME。':login?'将调用官方 codex login，可能更新「'+names[sel.value]+'」的登录状态。保留现有账号请先新建环境。':'保存项目，在 Antigravity 账号菜单中退出，然后通过 Google 登录选择账号。共享登录可能影响其他窗口。'
 m.returnValue=''
 m.onclose=()=>{
 if(m.returnValue!=='ok')return
 if(login)return op('login')
 if(!add)return
 const name=$('name').value.trim()
 if(!name||names.includes(name))return note('请使用非空且不重复的环境名称。')
 names.push(name);localStorage.names=JSON.stringify(names);sel.add(new Option(name,names.length-1));sel.selectedIndex=names.length-1;sel.onchange();board();op('login')}
 m.showModal()}
sel.onchange=()=>{$('cx').textContent='已切换环境 · 请查询剩余核对账号';localStorage.lastEnv=sel.value;note('当前环境 · '+names[sel.value]);refresh()}
$('add').onclick=()=>dialog('add')
sel.value=names[+localStorage.lastEnv]?localStorage.lastEnv:'0'
$('refresh').onclick=()=>{note('已请求刷新本地记录');refresh()}
document.querySelectorAll('[data-op]').forEach(b=>b.onclick=()=>b.dataset.op==='login'?dialog('login'):op(b.dataset.op))
refresh()

const links=JSON.parse(localStorage.edge04||'{}')
const gs=$('google'), emails=JSON.parse(localStorage.googleEmails||'[]')
function options(email){
 gs.replaceChildren(new Option('当前登录账号',''))
 emails.forEach(e=>gs.add(new Option(e,e)))
 gs.value=email||''
}
options(localStorage.knownGoogle||'')
function remember(e){
 if(!emails.includes(e)){emails.push(e);localStorage.googleEmails=JSON.stringify(emails)}
 localStorage.knownGoogle=e;options(e);board()
}
const msg=t=>$('msg').textContent=t
function bindingLabel(){
 const t=gs.value
 $('gx').textContent=t?t+' · '+(links[t]?'已绑定 Edge '+links[t]:'默认浏览器')+' · 登录状态待核对':'请选择目标邮箱'
}
gs.onchange=()=>{localStorage.knownGoogle=gs.value;bindingLabel()}
bindingLabel()
function saveBinding(target,profile){
 if(profile)links[target]=profile
 else delete links[target]
 localStorage.edge04=JSON.stringify(links)
 remember(target);bindingLabel()
}
async function initialBinding(){
 const request=await invoke('binding_request',{}).catch(()=>null)
 if(typeof request!=='string')return
 const [action,raw]=request.split(':')
 const t=raw.trim().toLowerCase()
 if(!/^[a-z0-9._+-]+@[a-z0-9.-]+\.[a-z]+$/i.test(t))return
 const profiles=await invoke('accounts',{mode:'profiles',n:0,target:'',edge:''})
 if(action==='save'&&profiles.profiles?.includes('Default'))saveBinding(t,'Default')
 const stored=JSON.parse(localStorage.googleEmails||'[]').includes(t)&&JSON.parse(localStorage.edge04||'{}')[t]==='Default'
 if(stored){
 const state=await call('accounts',{mode:'current',target:'',edge:'',n:0}).catch(()=>null)
 if(state&&gs.value===t)$('gx').textContent=t+' · Edge Default · '+(state.email===t?'当前已登录':state.email?'当前 CLI 为 '+state.email:'CLI 未登录，请点击「切换登录」')
 }
 return stored
}
let busy=false
async function query(mode,target=gs.value,boundProfile=links[target]||''){
 if(busy)return
 busy=true
 target=target.trim().toLowerCase()
 const box=$(mode==='codex'?'cx':'gx')
 const locked=[...document.querySelectorAll('main button,main select')].filter(e=>!e.disabled&&!e.closest('#guard,#safetyModal'))
 locked.forEach(e=>e.disabled=true)
 box.textContent=mode==='terminal'?'正在核对登录状态，若打开 Google 页面，请确认授权。':mode==='change'?'请在 Google 授权页完成登录…':'正在读取官方账号信息…'
 msg('等待官方客户端响应，请勿重复操作。')
 try{
 const ask=(m,t)=>call('accounts',{mode:m,n:+sel.value,target:t,edge:(m==='change'||m==='terminal')?boundProfile:''})
 if(mode==='quota'&&!target){
 const now=await ask('current','')
 if(!now.email)throw Error('没有识别到 Google 登录，请添加账号。')
 target=now.email;remember(target)}
 const login=['terminal','change'].includes(mode)
 if(login){$('stopLogin').hidden=false;$('stopLogin').disabled=false}
 let r=await ask(mode,target)
 if(login)$('stopLogin').hidden=true
 if(r.error==='busy')throw Error('已有登录正在进行，未重复打开。')
 if(r.error==='cancelled')throw Error('授权已取消或超时，未重试。')
 if(mode==='terminal'){
 if(r.opened){box.textContent='终端已启动 · '+r.email;msg('已核对登录身份。');return}
 if(r.error==='different')throw Error('当前 CLI 登录为 '+r.current+'。请先手动切换登录，未退出当前账号。')
 if(r.error==='cancelled')throw Error('未完成 Google 授权，未打开终端。')
 }
 if(r.error==='edge')throw Error('Edge 未能启动或不是默认浏览器，未退出账号。')
 if(r.error==='profile')throw Error('绑定配置不存在，未退出账号，请重新绑定 Edge。')
 if(mode==='change'&&r.email&&r.email!==target)throw Error('实际登录 '+r.email+' 与目标不符，未刷新额度。')
 if(mode==='change'&&r.email&&r.email===target){
 remember(r.email)
 box.textContent='登录已核对，正在更新额度…'
 r=await ask('quota',target)
 if(r.error==='unavailable')throw Error('已登录，额度更新失败，请手动查询。')
 }
 if(r.error==='signed_out')throw Error('邮箱绑定已保留，官方 CLI 未登录。请点击「切换登录」。')
 if(r.error==='unavailable')throw Error('操作未完成，请检查网络及官方登录状态。没有自动重试。')
 if(!r.email)throw Error(mode==='codex'?'未识别 ChatGPT 登录，API Key 模式可能没有订阅额度。':'未识别到已登录 Google 账号。')
 if(mode!=='codex'&&target&&target!==r.email)throw Error('当前登录为 '+r.email+'，与目标不符。请核对后手动切换。')
 if(mode!=='codex')remember(r.email)
 box.textContent=r.email+' · '+new Date().toLocaleTimeString()
 if(mode==='current'){msg('已识别 CLI 登录邮箱，未更改账号或解除任何暂停。');return}
 if(!r.rows?.length)throw Error('官方未返回可显示的订阅额度。')
 snapshots[mode==='codex'?'c'+sel.value:'g'+r.email]={email:r.email,at:Date.now(),rows:r.rows}
 localStorage.snapshots03=JSON.stringify(snapshots)
 board();chatRender()
 for(const [model,windowName,pct,reset] of r.rows){
 const row=document.createElement('div');row.className='meter'
 const bar=document.createElement('progress');bar.max=100;bar.value=pct
 const label=document.createElement('span'),value=document.createElement('b'),date=document.createElement('small')
 label.textContent=model.replace(' Models','').replace('Claude and GPT models','Claude / GPT')+' · '+windowName
 value.textContent=pct+'%'
 date.textContent=reset?new Date(reset).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'}):'重置时间未知'
 row.append(label,value,date,bar);box.append(row)}
 msg(mode==='change'?'已核对 Google 登录并刷新额度。':'百分比为剩余额度 · 右侧为本地重置时间 · 重新查询可更新数据')
 }catch(e){box.textContent=String(e);msg('请核对官方 CLI 身份。没有自动重试。')}
 finally{$('stopLogin').hidden=true;busy=false;locked.forEach(e=>e.disabled=false)}
}
$('cq').onclick=()=>query('codex','')
$('sync').onclick=()=>query('current','')
$('gq').onclick=()=>query('quota')
async function googleDialog(add,bind=false){
 if(busy)return
 const m=$('modal'),field=$('name'),edge=$('edge'),selected=gs.value
 if(!add&&!selected)return msg('请先识别当前账号，或添加目标邮箱。')
 busy=true
 let profiles=[]
 try{profiles=(await call('accounts',{mode:'profiles',target:'',n:0,edge:''})).profiles||[]}
 catch{}finally{busy=false}
 if(m.open)return
 edge.replaceChildren(new Option(bind?'解除绑定':'自动回到 AIHub · 默认浏览器',''))
 profiles.forEach(p=>edge.add(new Option('Edge · '+p,p)))
 const saved=links[selected]
 if(!add&&saved&&!profiles.includes(saved))edge.add(new Option('不可用 · '+saved,saved))
 edge.value=add&&profiles.length===1?profiles[0]:add?'':saved||''
 $('edgebox').hidden=false
 $('saveOnly').hidden=!add;$('dialogOK').textContent=add?'保存并登录':'确定'
 $('title').textContent=add?'添加 Google 账号':(bind?'绑定浏览器 · ':'切换至 ')+selected
 $('desc').textContent=bind?'保存后会先打开绑定的 Edge 窗口，再由官方 CLI 发起登录。':'先打开所选窗口，授权页最终由 Edge 分配，请核对 Google 邮箱。换号会退出当前 CLI，取消后可能需要重新登录。确认后自动返回并刷新。'
 if(!profiles.length)$('desc').textContent+=' 未检测到可用 Edge 配置。'
 field.hidden=!add;field.value='';field.placeholder='Google 账号邮箱'
 m.returnValue=''
 m.onclose=()=>{
 $('edgebox').hidden=true
 $('saveOnly').hidden=true;$('dialogOK').textContent='确定'
 field.placeholder='环境名称，如个人、工作'
 if(m.returnValue!=='ok'&&!(add&&m.returnValue==='save'))return
 const target=add?field.value.trim().toLowerCase():selected
 if(!/^[a-z0-9._+-]+@[a-z0-9.-]+\.[a-z]+$/i.test(target))return msg('请输入完整有效的邮箱。')
 if(edge.value&&!profiles.includes(edge.value))return msg('所选配置已不可用，请重新绑定。')
 if(add||bind||edge.value)saveBinding(target,edge.value)
 if(bind||m.returnValue==='save')return msg('已保存绑定 · '+(links[target]||'系统默认浏览器')+'。未发起登录。')
 query('change',target,edge.value)}
 m.showModal()
}
$('bind').onclick=()=>googleDialog(false,true)
$('ga').onclick=()=>googleDialog(true)
$('change').onclick=()=>googleDialog(false)
document.querySelector('[data-op=login]').addEventListener('click',()=>{$('cx').textContent='登录完成后请重新查询。'})
const snapshots=JSON.parse(localStorage.snapshots03||'{}')
const stamp=t=>new Date(t).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'})
function board(){
 const host=$('board')
 host.replaceChildren()
 function entry(key,title,google,index){
 const record=snapshots[key],line=document.createElement('div')
 line.className='acct'
 const id=document.createElement('div'),detail=document.createElement('small')
 id.textContent=title
 detail.textContent=record?((google?'':record.email+' · ')+stamp(record.at)+' 快照'):'尚未查询'
 if(google&&links[title])detail.textContent+=" · Edge "+links[title]
 id.append(document.createElement('br'),detail)
 const values=document.createElement('div')
 if(record)for(const [model,win,pct,reset] of record.rows){
 const span=document.createElement('span')
 const expired=reset&&new Date(reset).getTime()<=Date.now()
 span.textContent=model.replace(' Models','').replace('Claude and GPT models','Claude/GPT')+' '+win+' '+(expired?'待更新':pct+'%')
 span.title=reset?'重置时间 '+stamp(reset):'重置时间未知'
 if(expired)span.className='stale'
 values.append(span)}
 const btn=document.createElement('button')
 btn.textContent=google?'切换登录':'选中环境'
 btn.onclick=()=>{if(busy)return;if(google){gs.value=title;gs.onchange();googleDialog(false)}else{sel.value=index;sel.onchange();window.scrollTo(0,0)}}
 line.append(id,values,btn);host.append(line)}
 names.forEach((s,i)=>s&&entry('c'+i,'Codex · '+s,false,i))
 emails.forEach(e=>entry('g'+e,e,true))
}
board()
function startTerminal(){
 if(busy||document.querySelector('dialog[open]'))return
 if(paused)return showPanel()
 if(!gs.value){msg('请先选择或添加一个 Antigravity 邮箱。');gs.focus();return}
 query('terminal',gs.value)
}
$('agyTerm').onclick=startTerminal
$('stopLogin').onclick=async()=>{
 $('stopLogin').disabled=true
 try{await invoke('cancel_login',{});msg('正在取消本次授权…')}
 catch{$('stopLogin').disabled=false;msg('取消失败，请关闭工作台。')}
}
window.addEventListener('pagehide',()=>{if(!$('stopLogin').hidden)invoke('cancel_login',{}).catch(()=>{})})
document.addEventListener('keydown',e=>{
 if(e.ctrlKey&&e.altKey&&!e.metaKey&&!e.shiftKey&&e.code==='KeyT'&&!e.isComposing&&!e.repeat){
 e.preventDefault();startTerminal()
 }
})
document.addEventListener('visibilitychange',()=>{if(!document.hidden)board()})
$('currentQuota').onclick=()=>query('quota','')
const cliCards=new Map()
let syncing=false
let autoCx=localStorage.autoCx!=='off',cxTimer,cxLoading=false
const cxDue=new Map(),cxErrors=new Map()
function pauseCx(n){
 cxDue.delete(n)
 localStorage['cxStopped.'+n]='1'
 cxErrors.set(n,'更新失败 · 已停止自动查询')
}
function restoreCx(){
 for(const [n,label] of names.entries()){
  const snap=snapshots['c'+n]
  if(!label||!snap?.email||!Array.isArray(snap.rows))continue
  const mail=snap.email.toLowerCase()
  const item=cliCards.get(mail)||{mail,slots:[],cached:true}
  if(!item.slots.length){
   if(localStorage['cxStopped.'+n])pauseCx(n)
   else planCx(n,snap.rows)
  }
  item.slots.push({n,label});cliCards.set(mail,item)
 }
}
function scheduleCx(){
 clearTimeout(cxTimer)
 $('autoCx').textContent='自动刷新 · '+(autoCx?'开':'关')
 const next=Math.min(...cxDue.values())
 if(autoCx&&!paused&&!cxLoading&&Number.isFinite(next))
  cxTimer=setTimeout(()=>refreshCx('due'),Math.min(2147483000,Math.max(0,next-Date.now())))
}
function planCx(n,rows){
 cxDue.delete(n)
 const next=Math.min(...rows.map(r=>Number(r[3])).filter(t=>t>Date.now()))
 if(Number.isFinite(next))cxDue.set(n,next+5000)
}
async function refreshCx(mode='all',only=-1){
 if(paused||cxLoading||(!autoCx&&mode!=='manual'))return
 if(busy||syncing||quotaLoading){
  if(mode==='manual')chatMsg('请等待当前操作完成')
  else{clearTimeout(cxTimer);cxTimer=setTimeout(()=>refreshCx(mode),10000)}
  return
 }
 cxLoading=true
 const epoch=stopEpoch
 try{
  for(const local of cliCards.values()){
   const n=local.slots[0].n
   if(paused||epoch!==stopEpoch||(!autoCx&&mode!=='manual'))break
   if(only>=0&&n!==only)continue
   if(mode==='due'&&!(cxDue.get(n)<=Date.now()))continue
   cxDue.delete(n)
   cxErrors.set(n,'查询中…');chatRender()
   try{
    const r=await call('accounts',{mode:'codex',n,target:local.mail,edge:''})
    if(r.email?.toLowerCase()!==local.mail||!r.rows?.length)throw Error()
    snapshots['c'+n]={email:local.mail,at:Date.now(),rows:r.rows}
    localStorage.snapshots03=JSON.stringify(snapshots)
    planCx(n,r.rows);cxErrors.delete(n);local.cached=false;localStorage.removeItem('cxStopped.'+n)
   }catch{pauseCx(n)}
  }
 }finally{cxLoading=false;board();chatRender();scheduleCx()}
}
$('autoCx').onclick=()=>{
 autoCx=!autoCx;localStorage.autoCx=autoCx?'on':'off';scheduleCx()
 
}
scheduleCx()
function confirmRemoval(label,remove){
 const d=$('removeBlank')
 $('removeName').textContent=label
 d.returnValue=''
 d.onclose=()=>{if(d.returnValue==='yes')remove()}
 d.showModal()
}
$('removeCx').onclick=()=>{
 const n=+sel.value
 if(!n)return note('默认环境不能删除。')
 confirmRemoval(names[n],async()=>{
  if(paused||syncing||busy||cxLoading)return note('请先等待当前操作完成或检查安全暂停。')
  if(chats.some(a=>a.link===String(n)))return note('请先解除网页账号关联。')
  try{
   const r=await call('accounts',{mode:'codex_identity',n,target:'',edge:''})
   if(r.empty!==true||r.email)return note('已登录或无法确认环境为空，未删除。')
   names[n]=null;localStorage.names=JSON.stringify(names)
   delete snapshots['c'+n];localStorage.snapshots03=JSON.stringify(snapshots)
   cxDue.delete(n);cxErrors.delete(n)
   sel.querySelector('option[value="'+n+'"]')?.remove()
   sel.value='0';sel.onchange();board();syncLocal()
   note('已移除空环境，磁盘文件已保留。')
  }catch{note('无法确认环境为空，未删除。')}
 })
}

async function syncLocal(){
 if(syncing||paused||cxLoading)return
 syncing=true
 $('syncCodex').disabled=true
 const epoch=stopEpoch
 const matched=new Map()
 let missing=0
 try{
  for(const [n,label] of names.entries()){
   if(!label)continue
   if(paused||epoch!==stopEpoch)return
   try{
    const r=await call('accounts',{mode:'codex_identity',n,target:'',edge:''})
    const mail=r.email?.trim().toLowerCase()
    if(!mail){missing++;continue}
    const entry=matched.get(mail)||{mail,slots:[]}
    entry.slots.push({n,label});matched.set(mail,entry)
   }catch{missing++}
  }
  if(paused||epoch!==stopEpoch)return
  cxDue.clear();cxErrors.clear();cliCards.clear()
  matched.forEach((v,k)=>cliCards.set(k,v))
  chatRender()
  chatMsg('本机已识别 '+matched.size+' 个 Codex 账号'+(missing?' · '+missing+' 个环境未确认':'')+'。网页登录需单独核实。')

 }finally{syncing=false;$('syncCodex').disabled=false}
 if(autoCx)await refreshCx()
 const cycles=[...matched.values()].map(({slots})=>{
  const n=slots[0].n
  return cxErrors.has(n)?[]:(snapshots['c'+n]?.rows||[]).map(r=>[r[1],r[3]>Date.now()])
 })
 await invoke('sync_result',{total:names.filter(Boolean).length,matched:matched.size,missing,cycles})
}
$('syncCodex').onclick=syncLocal

const chats=JSON.parse(localStorage.chat07||'[]')
const chatMsg=s=>$('chatStatus').textContent=localStorage.slotPrivate==='1'?s.replace(/[^\s]+@[^\s]+/g,'***'):s
const dedicated=p=>p.startsWith('hub-')
const profileLabel=p=>dedicated(p)?'专用 Edge · '+p.slice(4,10):'Edge · '+p
const chatName=a=>a.mail||('待核对 · '+a.profile.slice(4,10))
const chatShare=(a,r)=>a.link!==''&&r?.email?.toLowerCase()===a.mail&&Array.isArray(r.rows)&&r.rows.length
let editing=null
function chatRender(id=localStorage.chatChosen){
 const list=$('chatlist');list.replaceChildren()
 const masked=localStorage.slotPrivate==='1'
 const entries=[...chats]
 for(const local of cliCards.values()){
  if(!chats.some(a=>a.mail?.toLowerCase()===local.mail)){
   const n=local.slots[0].n
   entries.push({mail:local.mail,id:'cli-'+n,link:String(n),localOnly:true})
  }
 }
 $('chatCount').textContent=entries.length+' 个账号'
 $('refreshAll').disabled=!chats.length
 function add(parent,tag,value,cls,fn){
  const node=document.createElement(tag)
  node.textContent=value
  if(cls)node.className=cls
  if(fn)node.onclick=fn
  parent.append(node)
  return node
 }
 for(const [i,a] of entries.entries()){
  const local=cliCards.get(a.mail?.toLowerCase())
  const card=add(list,'div','','accountCard')
  window.organize(card,'h'+a.id,masked?'':a.mail)
  const head=add(card,'div','','accountHead')
  const num=String(i+1).padStart(2,'0')
  add(head,'b',num,'slotNumber')
  const title=add(head,'div','','accountTitle')
  add(title,'strong',masked?'账号 '+num:chatName(a))
  add(title,'div',[local?'Codex · '+local.slots.map(x=>x.label).join(' / '):'',a.localOnly?'':profileLabel(a.profile)].filter(Boolean).join(' · '),'slotStatus')
  const web=snapshots['h'+a.id],linked=snapshots['c'+a.link]
  const valid=web?.rows?.length&&a.mail&&web.email?.toLowerCase()===a.mail.toLowerCase()
  const src=chatShare(a,linked)&&(!valid||linked.at>web.at)?linked:valid?web:null
  add(head,'span',a.localOnly?(local.cached?'本地缓存':'CLI 已识别'):!a.mail?'待核对':src?'额度快照':'已绑定',src?'verified':'pending')
  const nLocal=local?.slots[0].n
  const codex=local?snapshots['c'+nLocal]:null
  const sources=[]
  if(codex?.email?.toLowerCase()===local?.mail&&codex?.rows?.length)sources.push(codex)
  if(src&&!sources.includes(src))sources.push(src)
  if(local&&cxErrors.has(nLocal))add(card,'small',cxErrors.get(nLocal),'slotStatus')
  for(const src of sources){
   add(card,'div',(src===web?'官网剩余':src===codex?'Codex 剩余快照':'Codex 共享剩余')+' · '+stamp(src.at),'modelName')
   const lines=src===codex?['5 小时','每周'].map(key=>src.rows.find(r=>r[1]===key)||['Codex',key,null,0]):src.rows
   for(const [model,period,pct,t] of lines){
    const at=t?new Date(t).getTime():0, stale=at&&at<=Date.now()
    const line=add(card,'div','','balanceLine')
    const label=add(line,'span',period||model)
    label.title=[model,period].join(' · ')
    const bar=add(line,'div','','balanceBar')
    const value=Math.min(100,Math.max(0,parseFloat(pct)||0))
    add(bar,'div','').style.width=(stale?0:value)+'%'
    if(!stale&&value<20)line.classList.add('low')
    add(line,'b',stale||pct==null?'—':pct+'%')
    const date=add(line,'time',pct==null?'官方未提供':at?countdown(at):'重置未知')
    if(at){date.title=stamp(at);date.dataset.at=at}
   }
  }
  if(!sources.length){
   add(card,'p',a.localOnly?'尚无当前账号的 Codex 额度快照。':!a.mail?'完成登录后，请填写邮箱。':a.link!==''&&linked?'关联邮箱不符，未显示额度':a.value&&!masked?'手记 · '+a.value:'尚无额度快照，请查询或查看官网。','slotStatus')
  }
  const actions=add(card,'div','','slotButtons')
  if(a.localOnly){
   const n=local.slots[0].n
   add(actions,'button','绑定网页','',async()=>{
    if(busy||paused)return
    await chatForm()
    if($('chatModal').open)$('chatMail').value=a.mail
   })
   add(actions,'button','刷新额度','',()=>refreshCx('manual',n))
   add(actions,'button','打开终端','primary',async()=>{
    if(busy||paused)return
    try{chatMsg(await call('open_tool',{kind:'cli',n}))}catch(e){chatMsg(String(e))}
   })
   continue
  }
  if(!a.mail)add(actions,'button','删除空账号','',()=>confirmRemoval(profileLabel(a.profile),()=>{
   const i=chats.indexOf(a)
   if(i<0||a.mail||busy)return
   chats.splice(i,1);delete snapshots['h'+a.id];localStorage.snapshots03=JSON.stringify(snapshots)
   persist(chats[0]?.id);chatMsg('已移除空账号，浏览器数据保留。')
  }))
  if(local)add(actions,'button','刷新 CLI','',()=>refreshCx('manual',nLocal))
  add(actions,'button',a.mail?'管理':'填写邮箱','',()=>chatForm(a))
  add(actions,'button','官网用量','',()=>openChat(a,true))
  if(a.mail)add(actions,'button',a.link!==''?'查共享':'刷新','',()=>a.link!==''?sharedQuota(a):liveQuota(a))
  add(actions,'button','打开 ↗','primary',()=>openChat(a))
 }
}
function persist(id){localStorage.chat07=JSON.stringify(chats);localStorage.chatChosen=id||'';chatRender(id)}
async function openChat(a,usage=false,login=false){
 if(!a||busy)return
 busy=true
 try{
 const r=await call('accounts',{mode:login?'chat_login':usage?'chat_usage':'chat',n:0,target:'',edge:a.profile})
 if(!r.opened)throw Error('无法启动绑定的 Edge，请在管理中核对配置。')
 localStorage.chatChosen=a.id
 if(login){chatMsg('请在 Edge 完成登录。登录状态由浏览器保存，返回后可点「填写邮箱」标记账号。');return}
 chatMsg('已请求打开 '+profileLabel(a.profile)+'，请在网页核对账号 '+(a.mail||'')+(usage?'。若未直达，请点头像 → 设置 → 用量。':'。'))
 }catch(e){chatMsg(String(e))}finally{busy=false}
}
async function sharedQuota(a){
 if(busy)return
 busy=true;chatMsg('正在核对 Codex 邮箱和共享额度…')
 try{
 const r=await call('accounts',{mode:'codex',n:+a.link,target:a.mail,edge:''})
 if(!chatShare(a,r)){
 delete snapshots['c'+a.link];localStorage.snapshots03=JSON.stringify(snapshots)
 throw Error('未获得同邮箱的可用额度，请核对 Codex 登录并查看官网。')}
 snapshots['c'+a.link]={email:r.email,rows:r.rows,at:Date.now()}
 localStorage.snapshots03=JSON.stringify(snapshots);chatMsg(a.localOnly?'已更新 Codex 额度':'已更新共享额度 · 来源为关联 Codex 环境')
 }catch(e){chatMsg(String(e))}finally{busy=false;board();chatRender()}
}
async function liveQuota(a){
 if(busy||!a)return
 busy=true;chatMsg('正在从官网用量页读取实时额度…')
 try{
 const r=await call('accounts',{mode:'chat_live',n:0,target:a.mail||'',edge:a.profile})
 if(r.error==='no-usage'||!r.rows?.length)throw Error('用量页尚未返回额度，请先在 Edge 完成登录并打开过官网用量页。')
 if(a.mail&&r.email&&r.email.toLowerCase()!==a.mail.toLowerCase())throw Error('官网登录 '+r.email+' 与标记 '+a.mail+' 不符，未保存。')
 if(r.email&&!a.mail){a.mail=r.email.toLowerCase();persist(a.id)}
 snapshots['h'+a.id]={email:r.email||a.mail,rows:r.rows,at:Date.now()}
 localStorage.snapshots03=JSON.stringify(snapshots)
 chatMsg('官网实时额度已更新'+(r.email?' · '+r.email:'')+' · '+new Date().toLocaleTimeString())
 }catch(e){chatMsg(String(e))}finally{busy=false;chatRender();board()}
}
async function chatForm(a){
 if(busy)return
 editing=a||null
 const p=$('chatProfile'),l=$('chatLink')
 busy=true
 let profiles=[]
 try{profiles=(await call('accounts',{mode:'profiles',target:'',n:0,edge:''})).profiles||[]}
 catch{}finally{busy=false}
 $('chatTitle').textContent=a?'管理 ChatGPT 账号':'绑定已有 Edge 配置'
 $('chatMail').value=a?.mail||''
 p.replaceChildren()
 if(a&&dedicated(a.profile))p.add(new Option(profileLabel(a.profile),a.profile))
 for(const profile of profiles){
 const opt=new Option(profileLabel(profile),profile)
 opt.disabled=chats.some(c=>c!==a&&c.profile===profile)
 if(opt.disabled)opt.text+='（已绑定）'
 p.add(opt)}
 if(a)p.add(new Option('新建专用 Edge 配置','new'))
 if(!a&&![...p.options].some(o=>!o.disabled))return chatMsg('没有未绑定的 Edge 配置。使用「添加账号」创建专用配置。')
 p.value=a&&[...p.options].some(o=>o.value===a.profile)?a.profile:[...p.options].find(o=>!o.disabled).value
 l.replaceChildren(new Option('不关联 · 官网查看',''))
 names.forEach((s,i)=>s&&l.add(new Option(s,i)))
 l.value=a?.link??''
 $('chatCheck').checked=!!l.value
 l.onchange=()=>{$('chatCheck').checked=false;show()}
 function show(){$('chatAgree').hidden=!l.value;$('chatManual').hidden=!!l.value}
 show()
 $('chatValue').value=a?.value||''
 $('chatError').textContent=''
 $('forgetChat').hidden=!a
 $('forgetChat').textContent='移除绑定'
 $('saveChat').textContent=a?'保存':'保存并打开'
 $('chatModal').showModal()
}
$('chatForm').onsubmit=e=>{
 e.preventDefault()
 const mail=$('chatMail').value.trim().toLowerCase(),link=$('chatLink').value
 let profile=$('chatProfile').value
 const err=s=>$('chatError').textContent=s
 if(chats.some(a=>a!==editing&&(a.mail===mail||a.profile===profile)))return err('邮箱或配置已绑定，请更换。')
 if(link!==''&&!$('chatCheck').checked)return err('请先确认账号和工作区共用额度。')
 const uid=()=>crypto.randomUUID().replaceAll('-','')
 if(profile==='new')profile='hub-'+uid()
 const value=link!==''?'':$('chatValue').value.trim()
 const changed=editing&&editing.profile!==profile
 const a={id:editing?.id||uid(),mail,profile,link,value,at:value===editing?.value?editing.at:Date.now()}
 if(editing)chats[chats.indexOf(editing)]=a
 else chats.push(a)
 persist(a.id);$('chatModal').close()
 if(!editing||changed)openChat(a,false,dedicated(a.profile))
 else chatMsg('已更新绑定，请在 Edge 核对网页身份。')
}
$('forgetChat').onclick=()=>{
 if(!editing)return
 if($('forgetChat').textContent==='移除绑定'){$('forgetChat').textContent='确认移除';$('chatError').textContent='只移除工作台记录，不退出登录或删除 Edge 数据。';return}
 chats.splice(chats.indexOf(editing),1);persist(chats[0]?.id);$('chatModal').close();chatMsg('已移除绑定，浏览器登录未改变。')
}
$('cancelChat').onclick=()=>$('chatModal').close()
$('bindChat').onclick=()=>chatForm()
$('addChat').onclick=async()=>{
 if(paused)return showPanel()
 if(busy)return
 const pending=chats.find(a=>!a.mail)
 if(pending){
 chatMsg('已有待核对的配置。请先填写邮箱或在管理中移除该绑定，避免重复创建。')
 return
 }
 const id=crypto.randomUUID().replaceAll('-','')
 const a={id,mail:'',profile:'hub-'+id,link:'',value:'',at:Date.now()}
 chats.push(a)
 try{persist(id)}catch(e){chats.pop();chatMsg('无法保存配置，未发起登录。');return}
 await openChat(a,false,true)
}
$('refreshAll').onclick=async()=>{
 if(busy||!chats.length)return
 const batchEpoch=stopEpoch;busy=true;chatMsg('正在依次读取 '+chats.length+' 个账号的实时额度…')
 const fail=[]
 for(const a of chats){
 if(paused||batchEpoch!==stopEpoch)break
 try{
 const r=await call('accounts',{mode:'chat_live',n:0,target:a.mail||'',edge:a.profile})
 if(r.error==='no-usage'||!r.rows?.length){fail.push(chatName(a));continue}
 if(a.mail&&r.email&&r.email.toLowerCase()!==a.mail.toLowerCase()){fail.push(chatName(a));continue}
 if(r.email&&!a.mail)a.mail=r.email.toLowerCase()
 snapshots['h'+a.id]={email:r.email||a.mail,rows:r.rows,at:Date.now()}
 }catch(e){fail.push(chatName(a))}
 }
 localStorage.chat07=JSON.stringify(chats);localStorage.snapshots03=JSON.stringify(snapshots)
 busy=false;chatRender();board()
 if(paused||batchEpoch!==stopEpoch)return chatMsg('安全暂停，已停止后续查询。')
 chatMsg(fail.length?('已更新 '+(chats.length-fail.length)+' 个 · 未返回额度：'+fail.join('、')):('已更新全部 '+chats.length+' 个账号的实时额度'))
}
chatRender()


 
const parallel=$('parallel'), choices=$('choices'), launchMany=$('launchMany')
$('dismiss').onclick=()=>parallel.close()
$('multi').onclick=()=>{
 if(paused)return showPanel()
 if(busy)return note('请等待当前操作完成。')
 choices.replaceChildren()
 const jobs=new Map()
 function add(key,label,run){
  if(jobs.has(key))return
  const row=document.createElement('label'), box=document.createElement('input')
  box.type='checkbox'
  row.append(box,label)
  choices.append(row)
  jobs.set(key,{box,run})
 }
 names.forEach((name,n)=>name&&add('cli:'+n,'Codex CLI · '+name,async()=>{
  if(await call('open_tool',{kind:'status',n})!=='CLI 报告已登录')return false
  await call('open_tool',{kind:'cli',n})
  return true
 }))
 for(const {mail,profile} of chats){
  if(!mail||!profile)continue
  add('edge:'+profile.toLowerCase(),'ChatGPT · '+mail+' / '+profileLabel(profile),async()=>{
   const r=await call('accounts',{mode:'chat',target:'',n:0,edge:profile})
   if(!r.opened)throw Error('请检查 Edge 配置')
   return true
  })
 }
 const selected=()=>Array.from(jobs.values()).filter(j=>j.box.checked)
 choices.onchange=()=>{
  const count=selected().length
  launchMany.disabled=!count
  launchMany.textContent=count?'打开所选 · '+count:'打开所选'
 }
 choices.onchange()
 launchMany.onclick=async()=>{
  if(busy||paused)return
  const queue=selected(),epoch=stopEpoch
  busy=true
  parallel.close()
  let opened=0,skipped=0
  try{
   for(const job of queue){
    if(paused||epoch!==stopEpoch)throw Error('已取消')
    note('正在打开工作区 · '+(opened+skipped+1)+' / '+queue.length)
    if(await job.run())opened++
    else skipped++
   }
   note('已请求打开 '+opened+' 个环境'+(skipped?' · 跳过 '+skipped+' 个未确认登录的 Codex 环境':''))
  }catch(e){note('多开已停止 · '+String(e))}
  finally{busy=false}
 }
 parallel.showModal()
}

for(let i=1;i<=8;i++)$('slot').add(new Option('环境 '+i,i))
for(const kind of ['ag_build','ag_sign','ag_run']){
 $(kind).onclick=async()=>{
  if(busy||paused||(quotaLoading&&kind!=='ag_run')||(kind==='ag_run'&&ensureSlot(Number($('slot').value)).checking)){$('agResult').textContent='请等待当前操作完成或检查安全暂停';return}
  busy=true
  $('agResult').textContent=kind==='ag_build'?'正在准备，请稍候…':'正在检查…'
  try{
   const n=Number($('slot').value)
   $('agResult').textContent=await call('open_tool',{kind,n})
   if(kind==='ag_run'){ensureSlot(n).running=true;paintQuota()}
   if(kind==='ag_sign'){
    localStorage.removeItem('agSnapshot.'+n)
    localStorage.removeItem('aihub.ag.models.v1.agy:'+n)
    const s=ensureSlot(n)
    Object.assign(s,{mail:null,signing:true,warming:false,status:'等待官方授权',due:0,rows:[]})
    paintQuota()
   }
  }catch(e){$('agResult').textContent=String(e)}
  finally{busy=false}
 }
}

const pref=localStorage
let hiddenMail=pref.slotPrivate==='1',alerts=pref.slotAlerts!=='0'
function countdown(t){
 const m=Math.ceil((t-Date.now())/60000)
 if(m<=0)return '到期待确认'
 return (m>=1440?Math.floor(m/1440)+'天 ':'')+(m>=60?Math.floor(m%1440/60)+'时':'')+m%60+'分后重置'
}
setInterval(()=>{if(!document.hidden)document.querySelectorAll('time[data-at]').forEach(x=>{
 const at=+x.dataset.at
 if(!Number.isFinite(at))return
 x.textContent=countdown(at)
 if(at<=Date.now()&&x.closest('#chatlist,#gemGrid,#slotRows')){
  const prev=x.previousElementSibling
  if(prev)prev.textContent='—'
  const fill=x.closest('.balanceLine')?.querySelector('.balanceBar div')
  if(fill)fill.style.width='0%'
 }
})},60000)
function checkRecovery(s,rows){
 const recovered=s.lastMail===s.mail&&rows.some(([model,period,pct])=>
  s.rows.some(([m,p,old,t])=>m===model&&p===period&&t&&t<=Date.now()&&parseFloat(pct)>parseFloat(old)))
 s.lastMail=s.mail
 if(recovered&&alerts){
  $('recovered').textContent='环境 '+s.n+' · 额度已回升  '+new Date().toLocaleTimeString()
  call('open_tool',{kind:'ag_notice',n:s.n}).catch(()=>{})
 }
}
function editSlot(s,stop=false){
 const dlg=$('slotEdit')
 $('editTitle').textContent=stop?'停止环境 '+s.n+' 的终端？未保存的工作可能丢失。':'环境 '+s.n+' · 备注'
 $('alias').hidden=stop
 $('alias').value=pref['alias.'+s.n]||''
 $('saveSlot').textContent=stop?'停止终端':'保存'
 dlg.returnValue=''
 dlg.onclose=async()=>{
  if(dlg.returnValue!=='ok')return
  if(!stop)pref['alias.'+s.n]=$('alias').value.trim()
  else try{note(await call('open_tool',{kind:'ag_stop',n:s.n}));s.running=false}catch(e){note(String(e))}
  paintQuota()
 }
 dlg.showModal()
}
$('privacy').onclick=()=>{hiddenMail=!hiddenMail;pref.slotPrivate=hiddenMail?'1':'0';chatMsg('');chatRender();renderGem();paintQuota()}
$('alerts').onclick=()=>{alerts=!alerts;pref.slotAlerts=alerts?'1':'0';paintQuota()}
window.__TAURI__.event?.listen?.('slot-ended',({payload:{n,login,ok}})=>{
 const s=ensureSlot(n)
 if(!login){
  s.running=false
  if(!ok)$('slotInfo').textContent='环境 '+n+' 的外部终端已异常退出。点击「内嵌」可查看启动错误。'
  paintQuota();return
 }
 s.signing=false
 if(ok)localStorage.removeItem('aihub.ag.models.v1.agy:'+n)
 s.warming=Boolean(ok&&!paused)
 $('agResult').textContent=ok?(paused?'授权结束，安全中心已暂停':'授权结束，正在核实身份并预热模型'):'授权已退出，不会自动重试'
 s.status=ok?'正在核实身份':'授权已退出'
 paintQuota()
 if(ok&&!paused){
  if(quotaLoading||busy){s.due=Date.now()+1000;paintQuota()}
  else readQuota(true,n)
 }
})
window.__TAURI__.event?.listen?.('ag-models-warmed',({payload})=>{
 if(!payload)return
 const n=Number(payload.n)||0
 if(n)ensureSlot(n).warming=false
 if(paused||!n)return
 const curText=$('agResult').textContent
 const matchesSelected=Number($('slot').value)===n||curText.includes('预热模型')||curText.includes('核实身份')
 if(!matchesSelected)return
 if(payload.ok){
  $('agResult').textContent='环境 '+n+' 登录完成 · 已预热 '+(payload.count||0)+' 个可用模型'
 }else if(payload.error&&curText.includes('预热模型')){
  $('agResult').textContent='授权结束，模型预热未完成：'+String(payload.error)
 }
})

const quotaSlots=[]
let slotPatchState={},slotPatchBusy=false
function ensureSlot(n){
 let slot=quotaSlots.find(s=>s.n===n)
 if(!slot){
  slot={n,rows:[],status:'尚未查询',due:0}
  quotaSlots.push(slot)
  quotaSlots.sort((a,b)=>a.n-b.n)
 }
 return slot
}
async function discoverSlots(){
 if(paused)return
 try{
  const ids=JSON.parse(await call('open_tool',{kind:'ag_slots',n:0}))
  for(const n of ids)ensureSlot(n)
  try{
   const activeRaw=await call('open_tool',{kind:'ag_running',n:0})
   const active=typeof activeRaw==='string'?JSON.parse(activeRaw):activeRaw
   if(Array.isArray(active)){
    const runningSet=new Set(active)
    for(const s of quotaSlots)s.running=runningSet.has(s.n)
   }
  }catch{}
  $('slotInfo').textContent=ids.length?'已找到 '+ids.length+' 个 Docker 环境，登录状态请在终端内核对。':'当前 Docker 引擎中未发现已有账号卷，请检查 Docker 的数据目录。'
 }catch(e){$('slotInfo').textContent=String(e)}
 paintQuota()
}
let quotaAuto=localStorage.agAuto!=='off',quotaTimer,quotaLoading=false
function paintQuota(){
 clearTimeout(quotaTimer)
 $('autoUsage').textContent='到点刷新 · '+(quotaAuto?'开':'关')
 $('refreshUsage').disabled=quotaLoading
 $('totals').textContent=quotaSlots.length+' 个环境　'+quotaSlots.filter(x=>x.mail).length+' 已记录　'+quotaSlots.filter(x=>x.rows.some(r=>parseFloat(r[2])<20)).length+' 低额度'
 $('privacy').textContent=hiddenMail?'显示邮箱':'隐藏邮箱'
 $('alerts').textContent='恢复通知 · '+(alerts?'开':'关')
 $('slotRows').replaceChildren()
 for(const s of quotaSlots){
  renderAccount(s)
 }
 const next=Math.min(...quotaSlots.map(s=>s.due||Infinity))
 if(quotaAuto&&!quotaLoading&&!paused&&isFinite(next))
  quotaTimer=setTimeout(()=>readQuota(false),Math.min(2147483000,Math.max(0,next-Date.now())))
}
async function readQuota(manual,only=0){
 if(quotaLoading||paused||(!manual&&!quotaAuto))return
 if(busy||cxLoading){if(manual)note('请等待当前操作完成');else quotaTimer=setTimeout(()=>readQuota(false),15000);return}
 quotaLoading=true
 const epoch=stopEpoch
 try{
  for(const s of quotaSlots){
   if(paused||epoch!==stopEpoch||(!manual&&!quotaAuto))break
   if(s.signing||s.launching||(only&&only!==s.n))continue
   if(!manual&&(!s.due||s.due>Date.now()))continue
   s.checking=true;s.status='查询中';s.due=0;s.backup=s.mail;paintQuota()
   try{
    const result=await call('open_tool',{kind:'ag_usage',n:s.n})
    const data=result.startsWith('{')?JSON.parse(result):{rows:result}
    s.mail=data.mail
    const raw=data.rows
    const rows=[]
    for(const row of raw.split(/\r?\n/)){
     const [model,windowName,pct,iso]=row.split('\t')
     if(!windowName?.includes('Remaining')||!/^\d+(\.\d+)?%$/.test(pct))continue
     rows.push([model,windowName.replace('Five Hour Limit Remaining','5 小时').replace('Weekly Limit Remaining','每周'),pct,Date.parse(iso)||0])
    }
    if(!rows.length)throw Error('没有额度数据')
    checkRecovery(s,rows)
    s.rows=rows
    const next=Math.min(...rows.map(r=>r[3]).filter(t=>t>Date.now()))
    s.due=isFinite(next)?next+5000:0
    s.cached=false;s.stopped=false;s.at=Date.now();s.status='剩余 · '+stamp(s.at)+' 更新'
   }catch(e){
    s.cached=true;s.stopped=true;s.mail=s.backup
    if(String(e)==='未登录'){s.mail=null;s.rows=[];s.at=0;s.status='未登录 · 请在多开中手动登录'}
    else s.status=(s.at?'缓存 · '+stamp(s.at)+' · ':'')+String(e)+' · 已停止自动查询'
   }
   s.checking=false
   saveSlotCache(s)
  }
 }finally{quotaLoading=false;paintQuota()}
}
$('scanSlots').onclick=async()=>{
 if(paused)return showPanel()
 $('scanSlots').disabled=true
 $('slotInfo').textContent='正在查找已有 Docker 环境…'
 try{await discoverSlots()}finally{$('scanSlots').disabled=false}
}
$('refreshUsage').onclick=async()=>{await discoverSlots();await readQuota(true)}
$('autoUsage').onclick=()=>{
 quotaAuto=!quotaAuto;localStorage.agAuto=quotaAuto?'on':'off';paintQuota()
 
}
paintQuota()
function saveSlotCache(s){
 localStorage['agSnapshot.'+s.n]=JSON.stringify({mail:s.mail,rows:s.rows,at:s.at,stopped:s.stopped,status:s.status})
}
function restoreAg(){
 for(let n=1;n<=8;n++){
  const raw=localStorage['agSnapshot.'+n]
  if(!raw)continue
  try{
   const data=JSON.parse(raw)
   const s=ensureSlot(n)
   Object.assign(s,data,{cached:true,lastMail:data.mail})
   if(data.at)s.status='缓存 · '+stamp(data.at)+(data.stopped?' · 刷新已停':'')
   const next=Math.min(...s.rows.map(r=>r[3]).filter(t=>t>Date.now()))
   if(!data.stopped&&isFinite(next))s.due=next+5000
  }catch{}
 }
 $('slotInfo').textContent=quotaSlots.length?'':'点击「查找环境」读取已有 Docker 环境，无需刷新额度。'
}

function renderAccount(s){
 function el(parent,tag,text,cls){
  const node=document.createElement(tag)
  node.textContent=text
  if(cls)node.className=cls
  parent.append(node)
  return node
 }
 const card=el($('slotRows'),'div','','accountCard')
 window.organize(card,'a'+s.n,hiddenMail?'':s.mail)
 const head=el(card,'div','','accountHead')
 el(head,'b','0'+s.n,'slotNumber')
 const title=el(head,'div','','accountTitle')
 const label=pref['alias.'+s.n]
 const address=s.mail&&!hiddenMail?s.mail:'环境 '+s.n
 el(title,'strong',label||address)
 if(label&&!hiddenMail&&s.mail)el(title,'div',address,'slotStatus')
 el(title,'div',s.status,'slotStatus')
 el(head,'span',s.status==='查询中'?'查询中':s.mail?(s.cached?'本地缓存':'● 已登录'):s.status.startsWith('未登录')?'未登录':'待确认',s.mail?'verified':'pending')
 const groups=new Map()
 for(const row of s.rows){
  if(!groups.has(row[0]))groups.set(row[0],[])
  groups.get(row[0]).push(row)
 }
 for(const [model,items] of groups){
  el(card,'div',model.replace(' Models','').replace('Claude and GPT models','Claude / GPT'),'modelName')
  for(const [,period,pct,t] of items.sort((a,b)=>a[1].localeCompare(b[1],'zh'))){
   const line=el(card,'div','','balanceLine')
   el(line,'span',period)
   const value=parseFloat(pct)
   const bar=el(line,'div','','balanceBar')
   el(bar,'div','','').style.width=Math.min(100,value)+'%'
   if(value<20)line.classList.add('low')
   el(line,'b',t&&t<=Date.now()?'—':pct)
   if(t&&t<=Date.now())bar.firstChild.style.width='0%'
   const date=el(line,'time',!t?'重置未知':t<=Date.now()?'到期待确认':new Date(t).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'})+' 重置')
   if(t){date.title=new Date(t).toLocaleString();date.dataset.at=t;date.textContent=countdown(t)}
  }
 }
 const actions=el(card,'div','','slotButtons')
 el(actions,'button','备注').onclick=()=>editSlot(s)
 const folder=el(actions,'button','','pathButton30')
 folder.dataset.slot=s.n
 folder.onclick=()=>openFolder30(s.n)
 labelFolder30(folder)
 const refresh=el(actions,'button','刷新')
 refresh.disabled=s.signing||quotaLoading||s.status==='查询中'
 refresh.onclick=()=>readQuota(true,s.n)
 const inside=el(actions,'button','内嵌')
 const blocked=!!(s.checking||s.signing||s.launching)
 inside.disabled=blocked||!!s.running
 inside.onclick=async()=>{
  if(paused)return showPanel()
  if(busy)return note('请等待当前操作完成')
  try{await window.openPane(s.n)}catch(e){$('slotInfo').textContent=String(e)}
 }
 const open=el(actions,'button',s.running?'停止终端':'打开终端','primary')
 open.disabled=blocked
 open.onclick=async()=>{
  if(paused)return showPanel()
  if(busy)return note('请等待当前操作完成')
  if(s.running)return editSlot(s,true)
  busy=true;s.launching=true;open.disabled=true
  try{
   $('slotInfo').textContent='正在检查环境 '+s.n
   const message=await call('open_tool',{kind:'ag_run',n:s.n})
   $('slotInfo').textContent=message;note(message);s.running=true
  }catch(e){$('slotInfo').textContent=String(e);note(String(e))}
  finally{busy=false;s.launching=false;paintQuota()}
 }
 slotPatchBar(card,s.n)
}
$('optionsBtn').onclick=()=>$('quotaPreferences').showModal()
const gems=JSON.parse(localStorage.gemini23||'[]')
function storeGem(){
 localStorage.gemini23=JSON.stringify(gems)
 $('gemDlg').close()
 renderGem()
}
async function gemEdit(a){
 if(paused||busy)return
 const sel=$('gemProfile')
 try{
  const {profiles}=await call('accounts',{mode:'profiles',target:'',edge:'',n:0})
  sel.replaceChildren()
  if(!a)sel.add(new Option("新建独立 Edge 窗口（推荐）","new"))
  for(const name of profiles)if(!gems.some(x=>x!==a&&x.profile===name))sel.add(new Option(name,name))
  if(a&&!profiles.includes(a.profile))sel.add(new Option(gemLabel(a),a.profile))
  if(!sel.options.length)throw Error('没有未绑定的 Edge 配置')
 }catch(e){$('gemMsg').textContent=String(e);return}
 if(a)sel.value=a.profile
 sel.disabled=!!a
 $('gemName').value=a?.name||''
 for(const i of [0,1]){
  $('gp'+i).value=a?.rows[i].pct??''
  $('gt'+i).value=a?.rows[i].time||''
 }
 $('gemRemove').hidden=!a
 $('gemRemove').onclick=()=>{
  if(confirm('仅移除此工作台绑定和手记，保留 Edge 配置？')){gems.splice(gems.indexOf(a),1);storeGem()}
 }
 $('gemForm').onsubmit=e=>{
  e.preventDefault()
  const name=$('gemName').value.trim()
  if(!name)return
  const rows=[0,1].map(i=>({pct:$('gp'+i).value,time:$('gt'+i).value}))
  const item=a||{profile:sel.value==='new'?'gem-'+crypto.randomUUID().replaceAll('-',''):sel.value}
  if(!a)gems.push(item)
  if(JSON.stringify(item.rows)!==JSON.stringify(rows))item.at=Date.now()
  Object.assign(item,{rows,name})
  storeGem()
  if(!a){window.showNewGem(item.profile);launchGems([item])}
 }
 $('gemForm').querySelector('.primary').textContent=a?'保存':'保存并打开'
 $('gemDlg').showModal()
}
$('gemCancel').onclick=()=>$('gemDlg').close()
$('gemAdd').onclick=()=>gemEdit(null)
function renderGem(){
 const grid=$('gemGrid');grid.replaceChildren()
 function add(parent,tag,cls,text=''){
  const node=document.createElement(tag);node.className=cls;node.textContent=text;parent.append(node);return node
 }
 gems.forEach((a,i)=>{
  const card=add(grid,'div','accountCard')
  window.organize(card,'g'+a.profile,hiddenMail?'':a.name)
  const head=add(card,'div','accountHead')
  add(head,'b','slotNumber',String(i+1).padStart(2,'0'))
  const title=add(head,'div','accountTitle')
  add(title,'strong','',hiddenMail?'Gemini '+(i+1):a.name)
  add(title,'div','slotStatus',gemLabel(a))
  add(head,'span','pending','手动记录')
  for(const [j,row] of a.rows.entries()){
   const line=add(card,'div','balanceLine')
   const t=Date.parse(row.time),valid=row.pct!==''&&(!t||t>Date.now())
   add(line,'span','',j?'每周':'5 小时')
   add(add(line,'div','balanceBar'),'div','').style.width=(valid?row.pct:0)+'%'
   add(line,'b','',valid?row.pct+'%':'—')
   const time=add(line,'time','',t?countdown(t):'重置未知')
   if(t){time.dataset.at=t;time.title=stamp(t)}
  }
  const actions=add(card,'div','slotButtons')
  add(actions,'button','','记录额度').onclick=()=>gemEdit(a)
  add(actions,'span','',a.rows.some(r=>r.pct!=='')?stamp(a.at):'待记录')
  add(actions,'button','primary','打开 Gemini').onclick=()=>launchGems([a])
 })
}
function gemLabel(a){return a.profile.startsWith('gem-')?'独立 Edge · '+a.profile.slice(4,10):'Edge · '+a.profile}
async function launchGems(items){
 if(busy||paused||!items.length)return
 busy=true
 const epoch=stopEpoch
 let count=0
 try{
  for(const item of items){
   if(paused||epoch!==stopEpoch)break
   const r=await call('accounts',{mode:'gemini_app',edge:item.profile,target:'',n:0})
   if(!r.opened)throw Error('请核实 Edge 配置')
   count++
  }
  $('gemMsg').textContent='已请求打开 '+count+' 个 Gemini 窗口，请在官网核实身份。'
 }catch(e){$('gemMsg').textContent='已请求 '+count+' 个，已停止后续操作 · '+String(e)}
 finally{busy=false}
}
function batchGem(){
 const box=$('choices24')
 box.replaceChildren()
 if(!gems.length)return gemEdit(null)
 gems.forEach((g,i)=>{
  const label=document.createElement('label'),check=document.createElement('input')
  check.type='checkbox'
  label.append(check,(hiddenMail?'账号 '+(i+1):g.name)+' · '+gemLabel(g))
  box.append(label)
 })
 $('open24').disabled=true
 box.onchange=()=>$('open24').disabled=!box.querySelector(':checked')
 $('open24').onclick=()=>{
  const selected=gems.filter((_,i)=>box.children[i].firstChild.checked)
  $('batch24').close()
  launchGems(selected)
 }
 $('batch24').showModal()
}
$('cancel24').onclick=()=>$('batch24').close()
$('gemBatch').onclick=batchGem
$('gemPref').onclick=()=>$('privacy').click()
const oldMulti=$('multi').onclick
$('multi').onclick=()=>{if($('platform23').value==='g')batchGem();else oldMulti()}
renderGem()

safetyReady.then(()=>{
 restoreCx();restoreAg();chatRender();paintQuota();scheduleCx()
 chatMsg('启动仅显示本地快照。点「同步本机」核实账号并更新额度。')
})

let folderState30={},ready30=false
const folderDlg30=$('folder30')
function labelFolder30(button){
 const info=folderState30[button.dataset.slot]
 button.disabled=!ready30
 button.textContent=info?(info.writable?'读写':'只读')+' · '+(hiddenMail?'目录':info.path.split('\\').pop()):'选目录'
 button.title=info&&!hiddenMail?info.path+' → /workspace':'工作目录'
}
function updateLabels30(){
 document.querySelectorAll('.pathButton30').forEach(labelFolder30)
}
async function loadFolders30(){
 try{
  folderState30=await invoke('workspaces',{})||{}
  ready30=true
  updateLabels30()
 }catch(e){$('slotInfo').textContent=String(e)}
}
$('folders30').onclick=()=>openFolder30(0)
async function openFolder30(n){
 if(!ready30)await loadFolders30()
 if(!ready30)return
 const old=folderState30[n]
 let path=old?.path||null,detach=false
 const box=$('targets30'),write=$('write30'),save=$('save30')
 box.replaceChildren()
 $('error30').textContent=''
 write.checked=!!old?.writable
 for(let i=1;i<=8;i++){
  const label=document.createElement('label'),check=document.createElement('input')
  check.type='checkbox';check.value=String(i);check.checked=i===n
  const info=folderState30[i]
  const detail=document.createElement('small')
  detail.textContent=info?(info.writable?'读写':'只读')+' · '+(hiddenMail?'已选择':info.path.split('\\').pop()):'容器内部'
  if(info&&!hiddenMail)label.title=info.path
  label.append(check,'环境 '+i,detail)
  box.append(label)
 }
 const targets=()=>Array.from(box.querySelectorAll(':checked'),c=>Number(c.value))
 function draw(){
  $('path30').textContent=detach?'恢复容器内部目录 /home/coach/project':path||'未选择项目目录'
  write.disabled=!path
  $('risk30').textContent=detach?'只解除映射，不删除任何文件。':write.checked?'容器可直接修改和删除项目文件。多环境请避免同时编辑同一文件。':'默认只读。请选择不含私密资料的项目子目录。'
  save.disabled=(!path&&!detach)||!targets().length
  save.textContent=(detach?'确认解除':'保存')+' · '+targets().length
 }
 write.onchange=box.onchange=draw
 $('clear30').onclick=()=>{path=null;detach=true;write.checked=false;draw()}
 $('browse30').onclick=async()=>{
  $('browse30').disabled=true;save.disabled=true
  try{
   const chosen=await invoke('pick_workspace',{})
   if(chosen){path=chosen;detach=false;write.checked=false;$('error30').textContent=''}
  }catch(e){$('error30').textContent=String(e)}
  finally{$('browse30').disabled=false;draw()}
 }
 $('cancel30').onclick=()=>folderDlg30.close()
 save.onclick=async()=>{
  const slots=targets()
  if(!slots.length||(!path&&!detach))return
  save.disabled=true
  try{
   folderState30=await invoke('save_workspace',{slots,path,writable:write.checked})
   updateLabels30();folderDlg30.close()
   $('slotInfo').textContent='环境 '+slots.join('、')+' 的工作目录已更新，下次启动终端生效。'
  }catch(e){$('error30').textContent=String(e);draw()}
 }
 draw();folderDlg30.showModal()
}
loadFolders30()

// ---- Antigravity 地区补丁：手动开关（CBQZOVO/Antigravity-Patcher）----
let pBusy=false
const pLabel=s=>({patched:'已开启',unpatched:'未开启',mixed:'部分开启',none:'未安装',broken:'需重装 IDE'}[s]||'未知')
const pClass=s=>s==='patched'?'on':(s==='unpatched'||s==='none')?'off':'mixed'
function renderPatcher(d,log=false){
  const data=d&&typeof d==='object'?d:{}
  $('pstate').textContent=pLabel(data.overall)
  $('pstate').className='end tag '+pClass(data.overall)
  $('pEnable').disabled=data.overall==='patched'||data.broken>0
  $('pDisable').disabled=data.overall==='unpatched'||data.broken>0
  const host=$('ptargets');host.replaceChildren()
  for(const t of data.targets||[]){
    const row=document.createElement('div')
    const mark=t.state==='patched'?'✓':(t.state==='unpatched'?'○':'!')
    row.textContent=mark+' '+pLabel(t.state)+' · '+t.path+(t.ineligible!=null?'（特征 '+t.ineligible+'/'+t.inexigible+'）':'')
    host.append(row)
  }
  if(!(data.targets||[]).length)host.textContent='未找到 Antigravity 安装。请先安装 Antigravity CLI 或 IDE。'
  if(log)$('plog').textContent=data.raw||''
}
async function patcherStatus(log=false){
  if(pBusy)return
  pBusy=true
  try{
    const d=await invoke('patcher_status')
    renderPatcher(d,log)
  }catch(e){$('pstate').textContent='读取失败';$('pstate').className='end tag mixed';$('ptargets').textContent=String(e)}
  finally{pBusy=false}
}
async function patcherApply(mode){
  if(pBusy)return
  pBusy=true
  $('pEnable').disabled=true;$('pDisable').disabled=true
  $('ptargets').textContent=mode==='patch'?'正在打补丁…':'正在还原补丁…'
  $('plog').textContent=''
  try{
    const d=await invoke('patcher_apply',{mode})
    renderPatcher(d,true)
  }catch(e){
    $('pstate').textContent='操作失败';$('pstate').className='end tag mixed'
    $('ptargets').textContent=String(e)
    $('pEnable').disabled=false;$('pDisable').disabled=false
  }
  finally{pBusy=false}
}
$('pEnable').onclick=()=>patcherApply('patch')
$('pDisable').onclick=()=>patcherApply('unpatch')
$('pRefresh').onclick=()=>patcherStatus(true)
patcherStatus()

// ---- 每个环境（账号）独立的 Antigravity CLI 地区补丁开关 ----
// 账号 = Docker 卷 aihub-agy-home-{n} 里的 ~/.local/bin/agy，各账号互不影响。
// slotPatchState / slotPatchBusy 已在 paintQuota() 之前声明并初始化
function slotPatchLabel(s){return {patched:'已开启',unpatched:'未开启',mixed:'部分开启',none:'未安装',error:'异常'}[s]||'读取中'}
async function loadSlotPatch(){
  try{
    const d=await invoke('slot_patch_status')
    slotPatchState={}
    for(const t of d.targets||[])slotPatchState[t.n]=t
    paintQuota()
  }catch(e){/* 环境未就绪时静默，卡片显示读取中 */}
}
async function slotPatchToggle(n,mode){
  if(slotPatchBusy)return
  slotPatchBusy=true
  note(mode==='patch'?('正在为环境 '+n+' 开启补丁…'):('正在为环境 '+n+' 关闭补丁…'))
  try{
    const d=await invoke('slot_patch_apply',{n,mode})
    slotPatchState[n]=d
    note('环境 '+n+' 补丁'+(d.state==='patched'?'已开启':d.state==='unpatched'?'已关闭':slotPatchLabel(d.state))+'（特征 '+d.a+'/'+d.b+'）')
  }catch(e){note(String(e))}
  finally{slotPatchBusy=false;paintQuota()}
}
// 补丁开关挂在 Antigravity 账号卡片上（渲染函数 renderAccount → #slotRows），
// 环境号 s.n 就是 aihub-agy-home-{n} 卷；Codex/ChatGPT 卡片不带此控件。
function slotPatchBar(card,n){
  const s=slotPatchState?.[n]
  const bar=document.createElement('div')
  bar.className='slotPatchRow'
  const tag=document.createElement('span')
  tag.className='patchTag '+(s?.state==='patched'?'on':(s?.state==='unpatched'||!s)?'off':'mixed')
  tag.textContent='地区补丁 · '+slotPatchLabel(s?.state)
  const on=document.createElement('button')
  on.textContent='开启';on.disabled=slotPatchBusy||s?.state==='patched'
  on.onclick=()=>slotPatchToggle(n,'patch')
  const off=document.createElement('button')
  off.textContent='关闭';off.disabled=slotPatchBusy||s?.state==='unpatched'
  off.onclick=()=>slotPatchToggle(n,'unpatch')
  bar.append(tag,on,off);card.append(bar)
}
loadSlotPatch()
