from playwright.sync_api import sync_playwright
from pathlib import Path
import mimetypes
with sync_playwright() as pw:
 b=pw.chromium.launch(channel='msedge')
 p=b.new_page(viewport={'width':970,'height':805})
 p.on('pageerror',lambda e: print(e))
 def route(r):
    path=Path('ui')/r.request.url.split('/')[-1]
    if path.is_file():r.fulfill(body=path.read_bytes(),content_type='text/javascript' if path.suffix=='.js' else mimetypes.guess_type(path)[0])
    else:r.abort()
 p.route('**/*',route)
 p.set_default_timeout(3000)
 p.clock.install()
 p.add_init_script("""window.calls=[];window.__TAURI__={core:{invoke:async(k,a={})=>{
 if(k==='status')return {cli:true,ide:true,rows:[]}
 if(k==='safety'||k==='binding_request')return null
 if(a.mode==='holds')return {items:[]}
 if(a.mode==='profiles')return {profiles:['Default']}
 if(k==='open_tool'||k==='accounts')calls.push(a.kind||a.mode)
 if(a.kind==='ag_slots')return '[1,2]'
 if(a.kind==='ag_usage'){
 if(window.fail)throw Error('offline')
 return JSON.stringify({mail:'a'+a.n+'@example.com',rows:['Gemini Models','Weekly Limit Remaining','45%',new Date(Date.now()+a.n*60000).toISOString()].join(String.fromCharCode(9))})
 }
 if(a.mode==='codex_identity')return {email:'test@example.com'}
 if(a.mode==='codex')return {email:a.target,rows:[['Codex','5 小时',80,Date.now()+180000],['Codex','每周',40,Date.now()+604800000]]}
 return false
 }}}""")
 p.goto('https://localhost/index.html')
 assert p.evaluate('calls')==[]
 p.click('#refreshUsage')
 p.click('[data-view=h]')
 p.click('#syncCodex')
 p.wait_for_function('calls.includes("codex")')
 p.reload()
 assert p.evaluate('calls')==[]
 assert '80%' in p.inner_text('#chatlist')
 p.click('[data-view=a]')
 assert '45%' in p.inner_text('#slotRows')
 p.evaluate('window.fail=true')
 p.clock.fast_forward(67000)
 assert p.evaluate('calls')==['ag_usage']
 p.reload()
 assert p.evaluate('calls')==[]
 p.clock.fast_forward(64000)
 assert p.evaluate('calls')==['ag_usage']
 p.clock.fast_forward(60000)
 assert p.evaluate('calls')==['ag_usage','codex']
 print('PASS cold, cached, failed slot, selective timer, codex reset')