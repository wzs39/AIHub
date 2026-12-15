(()=>{
const $=id=>document.getElementById(id),api=window.__TAURI__.core,db=localStorage
const meta=JSON.parse(db.cards23||'{}'),filter=$('group23')
function button(parent,label,click){
 const b=document.createElement('button');b.textContent=label;b.onclick=click;parent.append(b);return b
}
function groups(){
 const selected=filter.value
 filter.replaceChildren(new Option('全部分组',''),new Option('仅置顶','*'))
 for(const name of new Set(Object.values(meta).map(v=>v.group).filter(Boolean)))filter.add(new Option(name,'g'+name))
 filter.value=selected
 if(filter.selectedIndex<0)filter.selectedIndex=0
}
const pages={},platformInput=$('platform23')
const keys29=['night','sort29','font29','slotAlerts','slotPrivate','agAuto','autoCx']
const copies=JSON.parse(db.backup29||'[]')
function backup(){
 const values={}
 for(const key of keys29)values[key]=db.getItem(key)
 copies.unshift({time:Date.now(),values})
 copies.splice(7)
 db.backup29=JSON.stringify(copies)
 listCopies()
}
function listCopies(){
 $('copies29').replaceChildren()
 copies.forEach((v,i)=>$('copies29').add(new Option(new Date(v.time).toLocaleString(),i)))
}
if(!copies.length||new Date(copies[0].time).toDateString()!==new Date().toDateString())backup()
listCopies()
$('prefs29').onclick=()=>$('settings29').showModal()
$('done29').onclick=()=>$('settings29').close()
$('backup29').onclick=()=>{backup();$('result29').textContent='已备份'}
$('restore29').onclick=()=>{
 const raw=$('copies29').value,idx=raw===''?-1:Number(raw)
 const item=Number.isInteger(idx)&&idx>=0?copies[idx]:null
 if(!item||!confirm('恢复所选偏好？重启后生效。'))return
 const selectedTime=item.time,selectedValues={...(item.values||{})}
 backup()
 for(const key of keys29){
  const value=selectedValues[key]
  if(value==null)db.removeItem(key)
  else db[key]=value
 }
 const nextIdx=copies.indexOf(item)
 if(nextIdx>=0)$('copies29').value=String(nextIdx)
 else{
  const byTime=copies.findIndex(v=>v.time===selectedTime)
  if(byTime>=0)$('copies29').value=String(byTime)
 }
 $('result29').textContent='已保存，重启 AIHub 后生效'
}
$('diagnose29').onclick=async()=>{
 $('diagnose29').disabled=true
 $('report29').textContent='正在检查本机组件…'
 try{$('report29').textContent=await api.invoke('diagnose')}catch(e){$('report29').textContent=String(e)}
 finally{$('diagnose29').disabled=false}
}
$('sort29').value=db.sort29||'manual'
$('sort29').onchange=()=>{db.sort29=$('sort29').value;pages[platformInput.value]=0;apply()}
for(let i=1;i<=8;i++)$('idle29').add(new Option('环境 '+i,i))
for(const [id,kind] of [['limit29','ag_idle'],['resume29','ag_normal']]){
 $(id).onclick=async()=>{
  try{$('cpu29').textContent=await api.invoke('open_tool',{kind,n:+$('idle29').value})}
  catch(e){$('cpu29').textContent=String(e)}
 }
}
function info(c){
 const values=[...c.querySelectorAll('.balanceLine b')].map(e=>parseFloat(e.textContent)).filter(Number.isFinite)
 const dates=[...c.querySelectorAll('time[data-at]')].map(e=>Number(e.dataset.at))
 const left=Math.min(...values),expired=dates.some(t=>t<=Date.now())
 const status=c.querySelector('.slotStatus')?.textContent||''
 const text=/失败|异常/.test(status)?'查询异常':status.includes('未登录')?'待登录':expired?'待更新':left===0?'额度耗尽':left<20?'低额度':values.length?'有剩余':'待核实'
 let health=c.querySelector('.health29')
 if(!health){health=document.createElement('small');health.className='health29';c.querySelector('.org23').append(health)}
 health.textContent=text
 health.classList.toggle('warn29',text!=='有剩余')
 c.metrics={left,reset:Math.min(...dates.filter(t=>t>Date.now())),health:['查询异常','待登录','额度耗尽','低额度','待更新','待核实','有剩余'].indexOf(text)}
}
function cols(){return innerWidth<=665?1:innerWidth<1180?2:innerWidth<1560?3:4}
function ranked(a,b){
 const ma=meta[a.dataset.card]||{},mb=meta[b.dataset.card]||{}
 const pinDiff=Number(!!mb.pin)-Number(!!ma.pin)
 if(pinDiff)return pinDiff
 const sortKey=db.sort29||'manual'
 if(sortKey!=='manual'){
  const va=a.metrics?.[sortKey],vb=b.metrics?.[sortKey]
  const fa=Number.isFinite(va),fb=Number.isFinite(vb)
  if(fa&&fb){const diff=va-vb;if(diff)return diff}
  else if(fa!==fb)return fa?-1:1
 }
 const oa=Number.isFinite(ma.order)?ma.order:0,ob=Number.isFinite(mb.order)?mb.order:0
 return oa-ob
}

function switchTab(key){
 platformInput.value=key
 db.view24=key
 $('find23').value='';filter.value=''
 document.querySelectorAll('[data-view]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.view===key)))
 $('local24').hidden=key!=='l'
 $('tools23').classList.toggle('local',key==='l')
 $('term23').hidden=$('docker23').hidden=key!=='a'
 $('multi').hidden=key==='g'
 apply();window.scrollTo(0,0)
}
document.querySelectorAll('[data-view]').forEach(b=>b.onclick=()=>switchTab(b.dataset.view))
function apply(){
 const query=$('find23').value.trim().toLowerCase(),platform=$('platform23').value
 for(const c of document.querySelectorAll('[data-card]')){
  const k=c.dataset.card,m=meta[k]
  c.hidden=!!((platform&&platform!==k[0])||(filter.value==='*'?!m.pin:filter.value&&filter.value!=='g'+m.group)||!(c.innerText+' '+c.lookup+' '+c.querySelector('.accountTitle')?.textContent+' '+(m.group||'')).toLowerCase().includes(query))
  info(c)
  c.pin.textContent=m.pin?'★':'☆';c.group.textContent=m.group||'分组'
 }
 $('slotUsage').hidden=!!platform&&platform!=='a'
 $('gemArea').hidden=!!platform&&platform!=='g'
 $('chatArea').hidden=!!platform&&platform!=='h'
 const list=[...document.querySelectorAll('[data-card]:not([hidden])')].sort(ranked)
 list.forEach((c,i)=>c.style.order=i)
 const size=cols()*(innerHeight>=740?2:1)
 const max=Math.max(0,Math.ceil(list.length/size)-1)
 const page=pages[platform]=Math.min(max,Math.max(0,pages[platform]||0))
 list.forEach((c,i)=>c.hidden=Math.floor(i/size)!==page)
 $('pager').hidden=platform==='l'||!max
 $('page24').textContent=(page+1)+' / '+(max+1)+' 页 · '+list.length+' 个账号'
 $('prev24').disabled=!page;$('next24').disabled=page===max
 $('prev24').onclick=()=>{pages[platform]--;apply()}
 $('next24').onclick=()=>{pages[platform]++;apply()}
}
function save(){db.cards23=JSON.stringify(meta);groups();apply()}
groups()
switchTab(['a','g','h','l'].includes(db.view24)?db.view24:'a')
let resizeTimer29,organizeQueued=false
window.addEventListener('resize',()=>{clearTimeout(resizeTimer29);resizeTimer29=setTimeout(apply,80)})
window.showNewGem=profile=>{
 switchTab('g')
 const list=[...document.querySelectorAll('#gemGrid [data-card]')].sort((a,b)=>a.style.order-b.style.order)
 pages.g=Math.floor(list.findIndex(c=>c.dataset.card==='g'+profile)/(cols()*(innerHeight>=740?2:1)))
 apply()
}
for(const id of ['find23','group23','platform23'])$(id).oninput=apply
window.organize=(card,key,lookup)=>{
 const m=meta[key]??={}
 card.dataset.card=key;card.lookup=lookup||'';card.draggable=true
 const strip=document.createElement('div');strip.className='org23';card.append(strip)
 card.pin=button(strip,'☆',()=>{m.pin=!m.pin;save()});card.pin.title='置顶'
 card.group=button(strip,'分组',()=>{
  const d=$('groupDlg');$('groupName').value=m.group||'';d.returnValue=''
  d.onclose=()=>{if(d.returnValue==='save'){m.group=$('groupName').value.trim();save()}}
  d.showModal()
 })
 strip.append(' ⋮⋮')
 card.ondragstart=e=>e.dataTransfer.setData('text/aihub',key)
 card.ondragover=e=>e.preventDefault()
 card.ondrop=e=>{
  e.preventDefault()
  const src=e.dataTransfer.getData('text/aihub')
  if(src===key||src[0]!==key[0]||!meta[src])return
  const list=[...card.parentNode.querySelectorAll('[data-card]')].sort((a,b)=>a.style.order-b.style.order).map(x=>x.dataset.card)
  const pos=list.indexOf(key)
  if(!list.includes(src))return
  list.splice(list.indexOf(src),1);list.splice(pos,0,src);meta[src].pin=m.pin
  list.forEach((v,i)=>meta[v].order=i);save()
 }
 if(!organizeQueued){organizeQueued=true;queueMicrotask(()=>{organizeQueued=false;apply()})}
}
function theme(){document.body.classList.toggle('night',db.night==='1');$('theme23').textContent=db.night==='1'?'浅色':'深色'}
theme()
$('theme23').onclick=()=>{db.night=db.night==='1'?'0':'1';theme()}
function fail(e){$('note').textContent=String(e)}
$('mini23').onclick=async()=>{
 const mini=!document.body.classList.contains('mini')
 try{await api.invoke('view_mode',{mode:mini?'mini':'normal'});document.body.classList.toggle('mini',mini);$('mini23').textContent=mini?'展开':'迷你'}catch(e){fail(e)}
}
$('tray23').onclick=()=>api.invoke('view_mode',{mode:'hide'}).catch(fail)
$('docker23').onclick=()=>{$('resources23').showModal();$('reload23').click()}
$('done23').onclick=()=>$('resources23').close()
$('reload23').onclick=async()=>{
 $('usage23').textContent='正在读取…';$('reload23').disabled=true
 try{$('usage23').textContent=await api.invoke('resources')||'暂无运行中的独立环境'}catch(e){$('usage23').textContent=String(e)}
 finally{$('reload23').disabled=false}
}
const tabs=new Map(),dlg=$('console23')
let current,split=false,peer,full=false
async function fullscreen(on){
 try{await api.invoke('fullscreen',{on});full=on;dlg.classList.toggle('full29',on);$('full29').textContent=on?'退出全屏':'全屏'}catch(e){fail(e)}
}
$('full29').onclick=()=>fullscreen(!full)
dlg.onclose=()=>{if(full)fullscreen(false)}
$('split29').onclick=()=>{split=!split;select(current)}
dlg.addEventListener('wheel',e=>{
 if(!e.ctrlKey)return
 e.preventDefault()
 db.font29=Math.max(10,Math.min(28,Number(db.font29||15)+(e.deltaY<0?1:-1)))
 for(const p of tabs.values()){p.term.options.fontSize=+db.font29;if(!p.div.hidden)p.fit.fit()}
},{passive:false})
function select(n){
 if(split&&current!==n&&tabs.has(current))peer=current
 if(!tabs.has(peer)||peer===n)peer=[...tabs.keys()].find(id=>id!==n)
 if(tabs.size<2)split=false
 $('split29').disabled=tabs.size<2
 $('split29').textContent=split?'合并':'分屏'
 $('panes23').classList.toggle('split29',split)
 current=n
 if(!dlg.open)dlg.showModal()
 for(const [id,p] of tabs){p.div.hidden=id!==n&&(!split||id!==peer);p.div.classList.toggle('active29',id===n);p.btn.classList.toggle('primary',id===n)}
 $('tip23').hidden=tabs.size>0
 $('stockRetry').hidden=!tabs.get(n)?.ended
 $('end23').disabled=!tabs.size
 $('end23').textContent=tabs.get(n)?.ended?'关闭记录':'停止当前'
 const p=tabs.get(n)
 if(p){p.fit.fit();p.term.refresh(0,p.term.rows-1);p.term.focus()}
}
$('term23').onclick=()=>select(current)
$('back23').onclick=()=>dlg.close()
$('end23').onclick=async()=>{
 const n=current
 if(tabs.get(n)?.ended)return tabs.get(n).close()
 if(!n||!confirm('停止环境 '+n+' 的终端？未保存的工作可能丢失。'))return
 try{await api.invoke('open_tool',{kind:'ag_stop',n})}catch(e){tabs.get(n)?.term.writeln(String(e))}
}
$('stockRetry').onclick=()=>{if(tabs.get(current)?.ended)window.openPane(current,true).catch(fail)}
window.openPane=async (n,stock=false)=>{
 if(tabs.get(n)?.ended)tabs.get(n).close()
 if(tabs.has(n))return select(n)
 const div=document.createElement('div');$('panes23').append(div)
 if(!dlg.open)dlg.showModal()
 const term=new Terminal({
  fontFamily:'Consolas, "Cascadia Mono", monospace',fontSize:Number(db.font29||15),lineHeight:1.12,
  minimumContrastRatio:5,scrollback:1500,cursorStyle:'bar',cursorWidth:2,
  theme:{background:'#192321',foreground:'#e6efe8',cursor:'#bcf5cf',selectionBackground:'#47695c',
   brightBlack:'#a5b9b1',green:'#98dcb8',cyan:'#9ddae0',blue:'#a7c7ff'}
 })
 const fit=new FitAddon.FitAddon();term.loadAddon(fit);term.open(div)
 const btn=button($('tab23'),'环境 '+n,()=>select(n))
 const output=new api.Channel()
 tabs.set(n,{term,fit,div,btn,output,close});select(n)
 div.addEventListener('pointerdown',()=>{
  if(current!==n){peer=current;current=n;for(const [id,p] of tabs){p.div.classList.toggle('active29',id===n);p.btn.classList.toggle('primary',id===n)}}
 })
 const observer=new ResizeObserver(()=>{if(dlg.open&&!div.hidden)fit.fit()})
 function close(){
  observer.disconnect();term.dispose();div.remove();btn.remove();tabs.delete(n)
  if(current===n)current=tabs.keys().next().value
  if(dlg.open)select(current)
 }
 output.onmessage=bytes=>{
  if(bytes!==null){term.write(new Uint8Array(bytes));return}
  const pane=tabs.get(n)
  if(!pane)return
  pane.ended=true
  observer.disconnect()
  btn.textContent='环境 '+n+' · 已退出'
  term.options.disableStdin=true
  term.writeln('\r\n[终端已退出，以上为最后输出。返回账号后可重新打开。]')
  if(current===n){$('end23').textContent='关闭记录';$('stockRetry').hidden=false}
 }
 try{
  if(n===0){
   term.write('AIHub terminal test\r\n\x1b[38;2;38;62;54mContrast\x1b[0m',()=>setTimeout(()=>{
    const a=div.querySelectorAll('.xterm-rows span')
    api.invoke('terminal_check',{result:[getComputedStyle(a[0]).fontFamily,getComputedStyle(a[0]).color,getComputedStyle(a[1]).color,String(div.querySelector('.xterm-screen').clientWidth<=div.clientWidth),String(term.cols),String(term.rows)]})
   },450))
   return
  }
  await api.invoke('pane_start',{n,cols:term.cols,rows:term.rows,output,stock})
  if(!tabs.has(n)||tabs.get(n).ended)return
  const io=(data,thisCols=0,rows=0)=>!tabs.get(n)?.ended&&api.invoke('pane_io',{n,data,thisCols,rows}).catch(fail)
  term.onData(data=>io(data));term.onResize(({cols,rows})=>io('',cols,rows));observer.observe(div)
 }catch(e){close();$('tip23').hidden=false;$('tip23').textContent=String(e)}
}
})()
