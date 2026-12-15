from playwright.sync_api import sync_playwright
from pathlib import Path
import mimetypes
with sync_playwright() as pw:
 b=pw.chromium.launch(executable_path=str(next((Path.home()/'AppData/Local/ms-playwright').glob('chromium-*/chrome-win64/chrome.exe'),pw.chromium.executable_path)))
 p=b.new_page(viewport={'width':970,'height':805})
 p.on('pageerror',lambda e: print(e))
 def route(r):
    path=Path('ui')/r.request.url.split('/')[-1]
    if path.is_file():r.fulfill(body=path.read_bytes(),content_type='text/javascript' if path.suffix=='.js' else mimetypes.guess_type(path)[0])
    else:r.abort()
 p.route('**/*',route)
 p.set_default_timeout(3000)

 p.add_init_script('''window.calls=[];window.__TAURI__={core:{Channel:class {},invoke:async(k,a={})=>{
 if(k==='status')return {cli:true,ide:true,rows:[]}
 if(k==='safety'||k==='binding_request')return null
 if(a.mode==='holds')return {items:[]}
 if(a.mode==='profiles')return {profiles:['Default']}
 if(a.kind==='ag_slots')return '[1,2]'
 if(a.kind==='ag_usage'){
  if(a.n===1)await new Promise(r=>window.finish=r)
  throw '查询失败'
 }
 if(k==='pane_start'){
  calls.push([a.n,a.stock])
  a.output.onmessage(Array.from(new TextEncoder().encode('docker startup error')))
  a.output.onmessage(null)
 }
 if(a.kind==='ag_run'){calls.push(a.n);throw 'Docker 连接失败'}
 return false
 }}}''')
 p.goto('https://localhost/index.html')
 p.click('[data-view=a]')
 p.click('#scanSlots')
 p.wait_for_function("document.querySelectorAll('#slotRows .accountCard').length===2")
 assert p.evaluate('!window.finish')
 p.click('#refreshUsage')
 p.wait_for_function('!!window.finish')
 btn=p.locator('#slotRows').get_by_text('内嵌',exact=True)
 assert btn.first.is_disabled() and btn.last.is_enabled()
 p.evaluate('finish()')
 btn.first.click()
 p.wait_for_selector('#stockRetry',state='visible')
 p.wait_for_function("document.querySelector('#panes23').textContent.includes('docker startup error')")
 p.click('#stockRetry')
 p.wait_for_function('calls.length===2')
 assert p.evaluate('calls')==[[1,False],[1,True]]
 p.click('#end23')
 p.click('#back23')
 p.locator('#slotRows').get_by_text('打开终端',exact=True).first.click()
 assert '连接失败' in p.inner_text('#slotInfo')
 print('PASS partial refresh, missing email, exit log, stock retry, Docker failure')
