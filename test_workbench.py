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
 p.add_init_script("""window.__TAURI__={core:{Channel:class{},invoke:async(k,a={})=>{
 if(k==='workspaces')return JSON.parse(localStorage.testMounts||'{}')
 if(k==='pick_workspace')return 'D:'+String.fromCharCode(92)+'演示项目'
 if(k==='save_workspace'){
 const data=JSON.parse(localStorage.testMounts||'{}')
 for(const n of a.slots){if(a.path)data[n]={path:a.path,writable:a.writable};else delete data[n]}
 localStorage.testMounts=JSON.stringify(data);return data
 }
 if(k==='status')return {cli:true,ide:true,rows:[]}
 if(k==='safety'||k==='binding_request')return null
 if(a.mode==='holds')return {items:[]}
 if(a.mode==='profiles')return {profiles:[]}
 if(a.kind==='ag_slots')return '[1,2,3,4,5,6,7,8]'
 if(a.kind==='ag_usage')return JSON.stringify({mail:'mock'+a.n+'@example.com',rows:['Gemini Models','Weekly Limit Remaining',(100-a.n*12)+'%',new Date(Date.now()+3600000).toISOString()].join(String.fromCharCode(9))})
 if(k==='diagnose')return 'OK'
 return false
 }}}""")
 p.goto('https://localhost/index.html')
 p.click('#refreshUsage')
 p.wait_for_function("document.querySelectorAll('.health29').length===8")
 p.click('[data-slot="1"]')
 p.click('#browse30')
 assert not p.is_checked('#write30')
 p.check('#targets30 input[value="2"]')
 p.screenshot(path='dist/folders.png')
 p.click('#save30')
 assert '只读' in p.inner_text('[data-slot="2"]')
 p.click('[data-slot="2"]');p.check('#write30');p.click('#save30')
 p.reload()
 p.get_by_text('读写 · 演示项目',exact=True).first.wait_for()
 assert '只读' in p.inner_text('[data-slot="1"]')
 p.click('[data-slot="2"]');p.click('#clear30');p.click('#save30')
 assert p.inner_text('[data-slot="2"]')=='选目录'
 assert '只读' in p.inner_text('[data-slot="1"]')
 print('PASS folder picker, sharing, permissions, restore and detach')
 for w,count in [(750,4),(1200,6),(1600,8)]:
  p.set_viewport_size(dict(width=w,height=805))
  p.wait_for_function("document.querySelectorAll('#slotRows .accountCard:not([hidden])').length==="+str(count))
  assert p.evaluate('document.documentElement.scrollWidth<=innerWidth')
 p.click('#prefs29')
 p.select_option('#sort29','left')
 p.click('#diagnose29')
 assert p.inner_text('#report29')=='OK'
 p.click('#backup29')
 assert 'example.com' not in p.evaluate('localStorage.backup29')
 p.click('#done29')
 assert p.locator('[data-card=a8]').evaluate('e=>e.style.order')=='0'
 p.set_viewport_size(dict(width=970,height=805))
 p.screenshot(path='dist/overview.png')
 for n in [1,2]:p.evaluate('openPane('+str(n)+')')
 p.click('#split29')
 assert p.locator('#panes23>div:visible').count()==2
 p.click('#full29')
 assert p.locator('#console23.full29').count()==1
 p.locator('#console23').dispatch_event('wheel',dict(ctrlKey=True,deltaY=-1))
 assert p.evaluate('localStorage.font29')=='16'
 p.click('#back23')
 print('PASS grid, sorting, diagnostics UI, backup, split screen, zoom')
