import re
class SecurityStop(Exception):pass

def check_notice(text):
    if isinstance(text,bytes):text=text.decode('utf8','ignore')
    text=' '.join(text.lower().split())
    rules=[
      ('异常登录',r'异常登录|异地登录|可疑活动|异常活动|可疑登录|异常流量|suspicious (?:activity|login|sign.in)|unusual (?:activity|traffic|login|sign.in)|unrecognized sign.in|unauthorized login'),
      ('安全验证',r'安全验证|人机验证|请验证.{0,6}身份|请输入验证码|两步验证|双重验证|验证您是真人|verify (?:that )?you(?: are|.re) (?:human|a human|not a robot)|verify (?:your identity|it.s you)|security (?:check|verification|challenge)|captcha|challenge_required|mfa_required|verification_required|additional verification required|verify you.re a human|identity verification required|需要安全校验|检测到异常|可疑活动|two.step verification|enter (?:the |a )?(?:verification|security) code'),
      ('账号受限',r'账号.{0,4}(?:停用|锁定|冻结)|account (?:has been |is )?(?:deactivated|suspended|locked)|account_deactivated|too many (?:failed )?(?:login|sign.in) attempts')]
    for reason,pat in rules:
        if re.search(pat,text):raise SecurityStop(reason)

import json,sys,subprocess as sp,threading,re,os,time,urllib.request
import ctypes,msvcrt
from contextlib import contextmanager
class Cancelled(Exception):pass
class InProgress(Exception):pass
_owner=None
_stop=None
@contextmanager
def login_slot(parent,stop,folder):
    global _owner,_stop
    folder.mkdir(parents=True,exist_ok=True)
    lib=ctypes.WinDLL('kernel32',use_last_error=True)
    lib.OpenProcess.restype=ctypes.c_void_p
    h=lib.OpenProcess(0x100000,False,parent)
    if not h:raise Cancelled()
    try:
        with (folder/'google-login.lock').open('a+b') as lock:
            lock.seek(0)
            try:msvcrt.locking(lock.fileno(),msvcrt.LK_NBLCK,1)
            except OSError:raise InProgress()
            _owner=lambda:lib.WaitForSingleObject(ctypes.c_void_p(h),0)==258
            _stop=stop
            ensure_active()
            yield
    finally:
        _owner=None
        _stop=None
        lib.CloseHandle(ctypes.c_void_p(h))
def ensure_active():
    if _owner and (not _owner() or _stop.exists()):raise Cancelled()
def monitored(args,timeout):
    ensure_active()
    proc=sp.Popen(args,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.PIPE,creationflags=sp.CREATE_NO_WINDOW)
    until=time.monotonic()+timeout
    try:
        while True:
            guard_pending()
            if time.monotonic()>=until:raise Cancelled()
            try:
                stdout,stderr=proc.communicate(timeout=.2)
                guard_pending()
                return sp.CompletedProcess(args,proc.returncode,stdout,stderr)
            except sp.TimeoutExpired:pass
    finally:
        if proc.poll() is None:proc.kill()
        proc.wait(timeout=3)
def dispatch(mode,exe,arg):
    profile=os.getenv('AIHUB_EDGE','')
    if mode not in ('change','terminal'):return scoped(mode,exe,arg,profile)
    parent=int(os.environ['AIHUB_OWNER'])
    root=Path(os.environ['LOCALAPPDATA'])/'AIHubLite'
    with login_slot(parent,root/('stop-login-%d'%parent),root):
        return scoped(mode,exe,arg,profile)

def guard_pending():
    ensure_active()
    marker=Path(os.environ['LOCALAPPDATA'])/'AIHubLite/security-pause.json'
    if marker.exists():
        record=json.loads(marker.read_text(encoding="utf-8"))
        if (record.get('source'),record.get('reason'))!=('Antigravity','身份不符'):raise RuntimeError('paused')
def run(*args,timeout=22):
    guard_pending()
    p=monitored(args,timeout) if _owner else sp.run(args,capture_output=True,timeout=timeout,creationflags=sp.CREATE_NO_WINDOW)
    check_notice(p.stdout+b" "+p.stderr)
    return p
from pathlib import Path
import winreg

def edge_info():
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,r'SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\msedge.exe') as key:
        exe=Path(winreg.QueryValueEx(key,'')[0].strip('"'))
    if not exe.is_file() or exe.name.lower()!='msedge.exe':raise ValueError()
    root=Path(os.environ['LOCALAPPDATA'])/'Microsoft/Edge/User Data'
    return str(exe),sorted(p.name for p in root.iterdir() if re.fullmatch(r'Default|Profile [0-9]+',p.name) and (p/'Preferences').is_file())

def prepare_edge(edge,profile):
    key=r'Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice'
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,key) as k:
        if not winreg.QueryValueEx(k,'ProgId')[0].lower().startswith('msedgehtm'):return False
    ensure_active()
    p=sp.Popen([edge,'--profile-directory='+profile,'--new-window','about:blank'],
               stdin=sp.DEVNULL,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
    time.sleep(1.6)
    return p.poll() in (None,0)

def _profile_root(profile):
    if re.fullmatch(r'hub-[0-9a-f]{32}',profile):
        return (Path(os.environ['LOCALAPPDATA'])/'AIHubLite'/'ChatGPT'/profile),profile,True
    return (Path(os.environ['LOCALAPPDATA'])/'Microsoft/Edge/User Data'),profile,False

import hashlib
def identity(reply):
    if reply.returncode:return ''
    text=(reply.stdout+b'\n'+reply.stderr).decode('utf8','replace')
    text=re.sub(r'\x1b\[[0-9;]*m','',text).strip()
    addr=r'[\w.+-]+@[\w.-]+\.[a-zA-Z]+'
    hits={m.lower() for m in re.findall(r'(?im)^\s*(?:signed in as|logged in as|current account:|已登录账号[：:])\s*<?('+addr+')',text)}
    if len(hits)==1:return hits.pop()
    return text.lower() if re.fullmatch(addr,text) else ''

def agy_identity(exe):
    return identity(run(exe,'login','--status',timeout=6))

def confirm_identity(exe,target):
    # Only read status; never repeat OAuth, logout, or usage.
    previous=''
    for delay in (0.4,1.0,2.0):
        time.sleep(delay)
        try:actual=agy_identity(exe)
        except sp.TimeoutExpired:actual=''
        if actual and actual==target:return actual
        if delay==2.0 and previous and previous==actual:return actual
        previous=actual
    return ''

def hold_dir():
    return Path(os.environ['LOCALAPPDATA'])/'AIHubLite'/'identity-holds'
def hold_path(provider,target):
    return hold_dir()/(hashlib.sha256((provider+'|'+target.strip().lower()).encode()).hexdigest()+'.json')
def scoped(mode,exe,target,profile):
    if mode=="codex_identity":return codex(exe,target,True)
    cli_path=target
    if mode=='codex':target=os.getenv('AIHUB_EXPECTED','')
    if mode=='holds':
        return dict(items=[json.loads(p.read_text(encoding="utf-8")) for p in hold_dir().glob('*.json')])
    if mode=='release':
        if profile not in ('Antigravity','ChatGPT','Codex'):raise ValueError()
        hold_path(profile,target).unlink(missing_ok=True)
        return dict(released=True)
    provider='Antigravity' if mode in ('quota','change','terminal') else 'ChatGPT' if mode=='chat_live' else 'Codex' if mode=='codex' else ''
    target=target.strip().lower()
    path=hold_path(provider,target)
    if provider and target and path.exists():
        return dict(hold=json.loads(path.read_text(encoding="utf-8")))
    if mode=='codex':data=codex(exe,cli_path)
    elif mode=='chat_live':data=cdp_quota(profile)
    else:data=google(exe,mode,target,profile)
    actual=(data.get('email') or '').strip().lower()
    if provider and target and actual and actual!=target:
        hold=dict(provider=provider,target=target,actual=actual,at=int(time.time()))
        path.parent.mkdir(parents=True,exist_ok=True)
        tmp=path.with_suffix('.'+str(os.getpid())+'.tmp')
        tmp.write_text(json.dumps(hold),encoding="utf-8")
        tmp.replace(path)
        return dict(hold=hold)
    return data

def google(exe,mode,target,profile=''):
    if mode=='gemini_app':
        edge,profiles=edge_info()
        if re.fullmatch(r'gem-[0-9a-f]{32}',profile):
            folder=Path(os.environ['LOCALAPPDATA'])/'AIHubLite'/'Gemini'/profile
            folder.mkdir(parents=True,exist_ok=True)
            option='--user-data-dir='+str(folder)
        elif profile in profiles:option='--profile-directory='+profile
        else:return dict(error='profile')
        sp.Popen([edge,option,'--no-first-run','--no-default-browser-check','--app=https://gemini.google.com/app'],stdin=sp.DEVNULL,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
        return dict(opened=True)
    if mode in ('chat','chat_usage','chat_login'):
        edge,profiles=edge_info()
        if profile in profiles:
            option='--profile-directory='+profile
        elif re.fullmatch(r'hub-[0-9a-f]{32}',profile):
            root,_,_=_profile_root(profile)
            root.mkdir(parents=True,exist_ok=True)
            option='--user-data-dir='+str(root)
        else:return dict(error='profile')
        url='https://chatgpt.com/' + {'chat_usage':'#settings/Usage','chat_login':'auth/login'}.get(mode,'')
        # 带调试端口打开：登录态与实时额度查询复用同一实例（CDP 只读用量页，不碰凭据）
        proc=sp.Popen([edge,option,'--remote-debugging-port=0','--new-window',url],
                      stdin=sp.DEVNULL,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
        try:
            if proc.wait(timeout=0.45)!=0:return dict(error='edge')
        except sp.TimeoutExpired:pass
        return dict(opened=True)
    if mode=='profiles':return dict(profiles=edge_info()[1])

    target=target.strip().lower()
    if mode=='terminal':
        if not target:return dict(error='target')
        state=run(exe,'login','--status',timeout=10)
        email=identity(state)
        if email:
            if email!=target:return dict(error='different',current=email)
            return dict(email=email)
        if state.returncode!=1 or b'not signed in' not in (state.stdout+b' '+state.stderr).lower():
            return dict(error='pending')
        if profile:
            edge,profiles=edge_info()
            if profile not in profiles:return dict(error='profile')
            if not prepare_edge(edge,profile):return dict(error='edge')
        if run(exe,'login',timeout=180).returncode:return dict(error='cancelled')
        email=confirm_identity(exe,target)
        return dict(email=email) if email else dict(error='pending')
    email=agy_identity(exe)
    if mode=='current':return dict(email=email) if email else dict(error='signed_out',email='')
    if mode=='change':
        if not target:raise ValueError()
        if email!=target:
            if profile:
                edge,profiles=edge_info()
                if profile not in profiles:return dict(error='profile')
                try:
                    if not prepare_edge(edge,profile):return dict(error='edge')
                except OSError:return dict(error='edge')
            if email and run(exe,'logout').returncode:raise ValueError()
            if run(exe,'login',timeout=180).returncode:raise ValueError()
            email=confirm_identity(exe,target)
        return dict(email=email) if email else dict(error='pending')
    if not email:return dict(error='pending')
    if email!=target:
        email=confirm_identity(exe,target)
        if not email:return dict(error='pending')
        if email!=target:return dict(email=email,error='mismatch')
    result=run(exe,'usage','--json')
    if result.returncode:return dict(error='unavailable')
    data=json.loads(result.stdout)
    if agy_identity(exe)!=target:return dict(error='pending')
    rows=[]
    for line in data['response'].splitlines():
        a=line.split('\t')
        if len(a)>=3 and 'Remaining' in a[1] and re.fullmatch(r'\d+(?:\.\d+)?%',a[2]):
            rows.append([a[0],a[1].replace('Five Hour Limit Remaining','5 小时').replace('Weekly Limit Remaining','每周'),float(a[2][:-1]),a[3] if len(a)>3 else ''])
    return dict(email=email,rows=rows)

# ---- 实时额度（CDP）：从已登录的 Edge 配置里读官网用量页，不读取/导出 Cookie 或令牌 ----
CHATGPT_USAGE_URL='https://chatgpt.com/#settings/Usage'
def _http_json(url,timeout=4):
    with urllib.request.urlopen(url,timeout=timeout) as r:
        return json.loads(r.read().decode('utf-8','replace'))

def _validate_cdp_ws_url(ws_url):
    from urllib.parse import urlparse
    parsed=urlparse(ws_url or '')
    if parsed.scheme not in ('ws','wss') or parsed.hostname not in ('127.0.0.1','localhost'):
        raise ValueError('cdp-host')
    return ws_url

def _cdp_connect(ws_url):
    import websocket
    _validate_cdp_ws_url(ws_url)
    return websocket.create_connection(ws_url,timeout=6,suppress_origin=True)

def _ws_cmd(ws,mid,method,params=None,wait=True):
    ws.send(json.dumps(dict(id=mid,method=method,params=params or {})))
    if not wait:return None
    deadline=time.time()+12
    while time.time()<deadline:
        try:msg=json.loads(ws.recv())
        except Exception:continue
        if msg.get('id')==mid:return msg.get('result') or {}
    return None

def _parse_usage_text(text):
    rows=[]
    # 抓形如 "5 小时剩余 70%" / "5-hour limit: 80% used" / "Weekly limit: 40% remaining" 的片段
    for m in re.finditer(r'([^\n]{0,60}?)\s*(\d{1,3})\s*%([^\n]{0,30})',text):
        ctx=m.group(1).strip();pct=int(m.group(2));tail=m.group(3).strip()
        combined=(ctx+' '+tail).strip()
        low=combined.lower()
        if pct>100 or not combined:continue
        if not any(k in low for k in ('limit','usage','remain','used','quota','额度','用量','剩余','已用')):continue
        if 'hour' in low or '小时' in combined or '5h' in low:win='5 小时'
        elif 'week' in low or '周' in combined or '每周' in combined or '本周' in combined:win='每周'
        elif 'day' in low or '天' in combined:win='每天'
        else:win='窗口'
        is_used=('used' in low or '已用' in combined) and not ('remain' in low or '剩余' in combined)
        if is_used:pct=max(0,100-pct)
        rows.append(['ChatGPT',win,pct,''])
    # 去重同窗口取最大（页面常把标题也带百分比）
    seen={}
    for r in rows:
        if r[1] not in seen or r[2]>seen[r[1]][2]:seen[r[1]]=r
    return list(seen.values())

def cdp_quota(profile=''):
    import websocket
    edge,profiles=edge_info()
    root,prof,is_hub=_profile_root(profile)
    if not is_hub and profile not in profiles:
        return dict(error='profile')
    if is_hub:root.mkdir(parents=True,exist_ok=True)
    port_file=root/'DevToolsActivePort'
    # 复用已开启的调试实例；陈旧端口（上次进程已退出）必须清理后重启
    port=None
    if port_file.is_file():
        try:
            cand=int(port_file.read_text(encoding="utf-8").splitlines()[0])
            _http_json('http://127.0.0.1:%d/json/version'%cand,timeout=2)
            port=cand
        except Exception:
            try:port_file.unlink(missing_ok=True)
            except Exception:pass
    proc=None
    if not port:
        try:port_file.unlink(missing_ok=True)
        except Exception:pass
        args=[edge,'--headless=new','--disable-gpu','--no-first-run','--no-default-browser-check',
              '--remote-debugging-port=0','--user-data-dir='+str(root)]
        if not is_hub:args.append('--profile-directory='+prof)
        args.append('about:blank')
        proc=sp.Popen(args,stdin=sp.DEVNULL,stdout=sp.DEVNULL,stderr=sp.DEVNULL,creationflags=sp.CREATE_NO_WINDOW)
        for _ in range(60):
            if port_file.is_file():
                try:
                    lines=port_file.read_text(encoding="utf-8").splitlines()
                    if lines and lines[0].strip().isdigit():port=int(lines[0]);break
                except Exception:pass
            time.sleep(0.25)
    if not port:raise ValueError('cdp-port')
    browser_ws=None
    try:
        ver=_http_json('http://127.0.0.1:%d/json/version'%port)
        browser_ws=_validate_cdp_ws_url(ver['webSocketDebuggerUrl'])
        bw=_cdp_connect(browser_ws)
        tgt=_ws_cmd(bw,1,'Target.createTarget',dict(url=os.getenv('AIHUB_USAGE_URL',CHATGPT_USAGE_URL)))
        _ws_cmd(bw,2,'Target.activateTarget',dict(targetId=tgt['targetId']),wait=False)
        bw.close()
        pages=_http_json('http://127.0.0.1:%d/json'%port)
        page=next((p for p in pages if p.get('id')==tgt['targetId']),None)
        if not page:raise ValueError('cdp-target')
        ws=_cdp_connect(page['webSocketDebuggerUrl'])
        _ws_cmd(ws,1,'Runtime.enable')
        _ws_cmd(ws,2,'Page.enable')
        _ws_cmd(ws,3,'Network.enable')
        # 等待用量页渲染（含 XHR）
        for _ in range(40):
            guard_pending()
            time.sleep(0.5)
            ev=_ws_cmd(ws,10,'Runtime.evaluate',dict(expression='document.body?document.body.innerText:""',returnByValue=True))
            text=(ev or {}).get('result',{}).get('value','') or ''
            check_notice(text)
            rows=_parse_usage_text(text)
            if rows:break
        email=''
        m=re.search(r'[\w.+-]+@[\w.-]+\.[a-zA-Z]{2,}',text)
        if m:email=m.group(0).lower()
        ws.close()
        if not rows:return dict(email=email,rows=[],error='no-usage')
        return dict(email=email,rows=rows)
    finally:
        if proc and proc.poll() is None:
            if browser_ws:
                try:
                    cb=_cdp_connect(browser_ws)
                    _ws_cmd(cb,99,'Browser.close',wait=False)
                    cb.close()
                    proc.wait(timeout=3)
                except Exception:pass
            if proc.poll() is None:
                taskkill=os.path.join(os.environ.get("SystemRoot",r"C:\Windows"),"System32","taskkill.exe")
                sp.run([taskkill,'/T','/F','/PID',str(proc.pid)],
                       capture_output=True,creationflags=sp.CREATE_NO_WINDOW)

def codex(node,cli,identity_only=False):
    p=sp.Popen([node,cli,'app-server'],stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,creationflags=sp.CREATE_NO_WINDOW)
    def end():
        if p.poll() is None:
            sp.run(['C:/Windows/System32/taskkill.exe','/T','/F','/PID',str(p.pid)],
                   capture_output=True,creationflags=sp.CREATE_NO_WINDOW)
    watch=threading.Timer(25,end);watch.start()
    def rpc(i,method,params):
        guard_pending()
        payload=dict(method=method,params=params)
        if i:payload['id']=i
        p.stdin.write(json.dumps(payload).encode()+b'\n');p.stdin.flush()
        if i:
            for l in p.stdout:
                d=json.loads(l)
                if d.get('error'):check_notice(json.dumps(d['error'],ensure_ascii=False))
                if d.get('id')==i:return d.get('result') or {}
            raise ValueError()
    try:
        rpc(1,'initialize',dict(clientInfo=dict(name='aihub',version='0.2.0')))
        rpc(None,'initialized',{})
        reply=rpc(2,'account/read',dict(refreshToken=False))
        account=reply.get('account') or {}
        email=account.get('email','')
        if identity_only:return dict(email=email,rows=[],empty='account' in reply and reply['account'] is None)
        if not email:return dict(email='',rows=[])
        limits=rpc(3,'account/rateLimits/read',{}).get('rateLimits') or {}
        rows=[]
        for key in ('primary','secondary'):
            item=limits.get(key)
            if item and 'usedPercent' in item:
                mins=item.get('windowDurationMins')
                rows.append(['Codex',{300:'5 小时',10080:'每周'}.get(mins,str(mins)+' 分钟' if mins else key),max(0,100-item['usedPercent']),(item.get('resetsAt') or 0)*1000])
        return dict(email=email,rows=rows)
    finally:
        watch.cancel();p.stdin.close()
        try:p.wait(2)
        except sp.TimeoutExpired:end()

def _log_error(mode,exc):
    try:
        local=os.environ.get('LOCALAPPDATA','')
        if not local:return
        log_file=Path(local)/'AIHubLite'/'logs'/'accounts.log'
        log_file.parent.mkdir(parents=True,exist_ok=True)
        detail=re.sub(r'(?i)(cookie|token|bearer|authorization)\s*[:=]\s*\S+',r'\1=<redacted>',' '.join(str(exc).split()))[:240]
        ts=time.strftime('%Y-%m-%dT%H:%M:%S')
        with log_file.open('a',encoding='utf-8') as fh:
            fh.write(f'{ts} mode={mode} {type(exc).__name__}: {detail}\n')
    except Exception:pass

if __name__=='__main__':
    mode=''
    try:
        mode,exe,arg=sys.argv[1:]
        print(json.dumps(dispatch(mode,exe,arg)))
    except Cancelled:print(json.dumps({'error':'cancelled'}))
    except InProgress:print(json.dumps({'error':'busy'}))
    except SecurityStop as e:print(json.dumps({'pause':str(e)}))
    except Exception as e:
        _log_error(mode,e)
        try:check_notice(str(e))
        except SecurityStop as signal:print(json.dumps({'pause':str(signal)}))
        else:print(json.dumps({'error':'unavailable'}))
