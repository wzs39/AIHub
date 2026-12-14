#![windows_subsystem = "windows"]
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
fn base(k: &str) -> PathBuf {
    PathBuf::from(env::var_os(k).expect("Windows profile"))
}
fn cli() -> PathBuf {
    base("APPDATA").join("npm/node_modules/@openai/codex/bin/codex.js")
}
fn node() -> PathBuf {
    let p = base("ProgramFiles").join("nodejs/node.exe");
    if p.is_file() {
        p
    } else {
        PathBuf::from("C:/Program Files/nodejs/node.exe")
    }
}
fn ide() -> PathBuf {
    base("LOCALAPPDATA").join("Programs/antigravity/Antigravity.exe")
}
fn profile(n: u32) -> Result<PathBuf, String> {
    if n > 9999 {
        return Err("无效环境".into());
    }
    Ok(if n == 0 {
        base("USERPROFILE").join(".codex")
    } else {
        base("LOCALAPPDATA").join(format!("AIHubLite/profiles/{}", n))
    })
}
fn latest(p: &Path, depth: u8) -> Option<PathBuf> {
    let mut files = fs::read_dir(p)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            if depth > 0 {
                f.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .chars()
                    .all(|c| c.is_ascii_digit())
            } else {
                f.extension().is_some_and(|s| s == "jsonl")
            }
        })
        .collect::<Vec<_>>();
    if depth == 0 {
        return files
            .into_iter()
            .max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok());
    }
    files.sort();
    files.iter().rev().find_map(|f| latest(f, depth - 1))
}
fn rounds(path: &Path) -> Option<Vec<Value>> {
    let mut f = fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(8388608))).ok()?;
    let mut data = Vec::new();
    f.take(8388608).read_to_end(&mut data).ok()?;
    let mut result = vec![];
    let mut done = String::new();
    for l in data.split(|b| *b == 10).rev() {
        let Ok(s) = std::str::from_utf8(l) else {
            continue;
        };
        if !(s.contains("task_complete") || s.contains("token_usage_record")) {
            continue;
        }
        let Ok(x) = serde_json::from_str::<Value>(s) else {
            continue;
        };
        let d = &x["payload"];
        if x["type"] == "event_msg" && d["type"] == "task_complete" {
            done = d["turn_id"].as_str().unwrap_or("").into();
        }
        if !done.is_empty() && x["type"] == "token_usage_record" && d["turn_id"] == done {
            let u = &d["turn_token_usage"];
            if let (Some(i), Some(o)) = (u["input_tokens"].as_u64(), u["output_tokens"].as_u64()) {
                result.push(json!([
                    i,
                    o,
                    u["cached_input_tokens"].as_u64(),
                    x["timestamp"]
                ]));
            }
            done.clear();
            if result.len() == 5 {
                break;
            }
        }
    }
    Some(result)
}
#[tauri::command]
async fn status(n: u32) -> Result<Value, String> {
    let p = profile(n)?;
    let r = latest(&p.join("sessions"), 3)
        .and_then(|f| rounds(&f))
        .unwrap_or_default();
    Ok(
        json!({"cli":cli().is_file()&&node().is_file(),"ide":ide().is_file(),"rows":r,"exists":p.exists()}),
    )
}
fn launch(kind: &str, n: u32) -> Result<Command, String> {
    let mut c = match kind {
        "ide" => Command::new(ide()),
        "cli" | "login" | "status" => {
            let mut cmd = Command::new(node());
            cmd.arg(cli())
                .env("CODEX_HOME", profile(n)?)
                .creation_flags(0x10);
            if kind != "cli" {
                cmd.arg("login");
                if kind == "status" {
                    cmd.arg("status");
                }
            }
            cmd
        }
        _ => return Err("未知操作".into()),
    };
    c.current_dir(base("USERPROFILE").join("Documents"));
    Ok(c)
}
#[tauri::command]
async fn open_tool(window: tauri::WebviewWindow, kind: String, n: u32) -> Result<String, String> {
    check_gate()?;
    if kind == "ag_slots" {
        return tauri::async_runtime::spawn_blocking(|| {
            let out = docker()
                .creation_flags(0x08000000)
                .args([
                    "volume",
                    "ls",
                    "--filter",
                    "name=aihub-agy-home-",
                    "--format",
                    "{{.Name}}",
                ])
                .output()
                .map_err(|_| "Docker 不可用".to_string())?;
            if !out.status.success() {
                return Err("无法读取 Docker 环境".to_string());
            }
            let names = String::from_utf8_lossy(&out.stdout);
            let slots: Vec<u32> = (1..=8)
                .filter(|n| names.lines().any(|v| v == format!("aihub-agy-home-{n}")))
                .collect();
            Ok(json!(slots).to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if kind == "ag_usage" {
        return tauri::async_runtime::spawn_blocking(move || slot_usage(&window, n))
            .await
            .map_err(|e| e.to_string())?;
    }
    if kind.starts_with("ag_") {
        return tauri::async_runtime::spawn_blocking(move || ag_task(window, &kind, n))
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut cmd = launch(&kind, n)?;
    if kind != "ide" {
        fs::create_dir_all(profile(n)?).map_err(|e| e.to_string())?;
    }
    if kind == "status" {
        let res = cmd
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;
        let notice = format!(
            "{} {}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        )
        .to_lowercase();
        if [
            "suspicious activity",
            "unusual login",
            "verify your identity",
            "security verification",
            "mfa_required",
            "captcha",
            "异常登录",
            "安全验证",
            "账号已锁定",
        ]
        .iter()
        .any(|s| notice.contains(s))
        {
            pause_now(&window, "Codex", "安全提醒")?;
        }
        check_gate()?;
        return Ok(if res.status.success() {
            "CLI 报告已登录"
        } else {
            "未确认登录，请在 CLI 内检查"
        }
        .into());
    }
    cmd.spawn().map_err(|e| e.to_string())?;
    Ok("已发出启动请求".into())
}
#[tauri::command]
fn ready(summary: String) -> bool {
    if env::args().any(|a| a == "--check" || a == "--check-quotas") {
        let _ = fs::write(env::temp_dir().join("AIHubLite-check.txt"), &summary);
    }
    false
}
fn pause_file() -> PathBuf {
    base("LOCALAPPDATA").join("AIHubLite/security-pause.json")
}
fn pause_state() -> Result<Value, String> {
    match fs::read(pause_file()) {
        Ok(bytes) => {
            let state: Value = serde_json::from_slice(&bytes)
                .unwrap_or(json!({"reason":"暂停记录异常","source":"本机"}));
            if state["source"] == "Antigravity" && state["reason"] == "身份不符" {
                let backup = pause_file().with_file_name("previous-identity-alert.json");
                if !backup.exists() {
                    fs::write(backup, bytes).map_err(|_| "无法备份旧版身份提示")?;
                }
                return Ok(Value::Null);
            }
            if state["reason"].as_str().is_none() {
                return Ok(json!({"reason":"暂停记录异常","source":"本机"}));
            }
            Ok(state)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(_) => Err("无法读取安全状态，已阻止账号操作".into()),
    }
}
fn check_gate() -> Result<(), String> {
    if pause_state()?.is_null() {
        Ok(())
    } else {
        Err("账号安全中心已暂停全部账号操作".into())
    }
}
fn pause_now(window: &tauri::WebviewWindow, source: &str, reason: &str) -> Result<Value, String> {
    let path = pause_file();
    let reason = match reason {
        "安全验证" | "异常登录" | "账号受限" | "身份不符" | "手动暂停" => {
            reason
        }
        _ => "安全提醒",
    };
    let state = json!({"source":source,"reason":reason,"at":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()});
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    if pause_state()?.is_null() {
        fs::write(path, state.to_string()).map_err(|_| "暂停状态保存失败，请关闭工作台")?;
    }
    let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
    pause_state()
}
#[tauri::command]
fn safety(window: tauri::WebviewWindow, action: String) -> Result<Value, String> {
    match action.as_str() {
        "pause" => pause_now(&window, "工作台", "手动暂停"),
        "resume" => {
            match fs::remove_file(pause_file()) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("未能解除暂停".into()),
            }
            pause_state()
        }
        _ => pause_state(),
    }
}

#[tauri::command]
fn binding_request() -> Option<String> {
    if !env::args().any(|a| a == "--bind-default" || a == "--verify-binding") {
        return None;
    }
    env::var("AIHUB_BIND_EMAIL").ok().map(|email| {
        if env::args().any(|a| a == "--bind-default") {
            format!("save:{}", email)
        } else {
            format!("verify:{}", email)
        }
    })
}
use std::sync::atomic::{AtomicBool, Ordering};
static LOGIN: AtomicBool = AtomicBool::new(false);
fn stop_path() -> PathBuf {
    base("LOCALAPPDATA")
        .join("AIHubLite")
        .join(format!("stop-login-{}", std::process::id()))
}
struct LoginGuard;
impl Drop for LoginGuard {
    fn drop(&mut self) {
        LOGIN.store(false, Ordering::SeqCst);
    }
}
#[tauri::command]
fn cancel_login() -> Result<(), String> {
    if LOGIN.load(Ordering::SeqCst) {
        fs::write(stop_path(), b"cancel").map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[tauri::command]
fn sync_requested() -> bool {
    env::args().any(|a| a == "--sync-local")
}
#[tauri::command]
fn sync_result(total: u32, matched: u32, missing: u32, cycles: Vec<Vec<(String, bool)>>) {
    if sync_requested() {
        let _ = fs::write(
            env::temp_dir().join("AIHub-sync-check.json"),
            json!({"total":total,"matched":matched,"missing":missing,"cycles":cycles}).to_string(),
        );
    }
}
#[tauri::command]
fn terminal_check(result: Vec<String>) {
    if env::args().any(|a| a == "--check-terminal") {
        let _ = fs::write(
            env::temp_dir().join("AIHub-terminal27.json"),
            json!(result).to_string(),
        );
    }
}
// ---- Antigravity 地区补丁：手动接入 CBQZOVO/Antigravity-Patcher ----
// 脚本内嵌进 exe，运行时释放到 AIHubLite/tools，避免额外文件依赖。
fn patcher_script() -> Result<PathBuf, String> {
    let p = base("LOCALAPPDATA").join("AIHubLite/tools/ag_patcher.ps1");
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let embedded = include_str!("../tools/ag_patcher.ps1");
    let stale = fs::read_to_string(&p).map(|s| s != embedded).unwrap_or(true);
    if stale {
        fs::write(&p, embedded).map_err(|e| e.to_string())?;
    }
    Ok(p)
}
fn patcher_run(args: &[&str], auto_yes: bool) -> Result<String, String> {
    let script = patcher_script()?;
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .args(args)
        .creation_flags(0x08000000);
    if auto_yes {
        c.env("AG_YES", "1");
    }
    let out = c.output().map_err(|e| e.to_string())?;
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}
fn patcher_path(line: &str) -> String {
    if let Some(rest) = line.split(" — ").nth(1) {
        return rest.trim().into();
    }
    if let Some(rest) = line.rsplit(": ").next() {
        if rest.chars().all(|c| !c.is_whitespace()) {
            return rest.trim().into();
        }
    }
    String::new()
}
fn patcher_num(line: &str, key: &str) -> u64 {
    line.split(key)
        .nth(1)
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}
fn patcher_state() -> Result<Value, String> {
    let text = patcher_run(&["status"], false)?;
    let mut targets = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        let state = if t.contains("已打补丁") {
            Some("patched")
        } else if t.contains("未打补丁") {
            Some("unpatched")
        } else if t.contains("未找到特征") {
            Some("missing")
        } else if t.contains("存在旧第三方") {
            Some("stacked")
        } else if t.contains("无法读取") {
            Some("unreadable")
        } else {
            None
        };
        if let Some(s) = state {
            targets.push(json!({"state": s, "path": patcher_path(t)}));
        } else if t.contains("ineligible:") {
            if let Some(last) = targets.last_mut() {
                last["ineligible"] = json!(patcher_num(t, "ineligible:"));
                last["inexigible"] = json!(patcher_num(t, "inexigible:"));
            }
        }
    }
    let patched = targets.iter().filter(|t| t["state"] == "patched").count();
    let unpatched = targets.iter().filter(|t| t["state"] == "unpatched").count();
    let broken = targets.iter().filter(|t| t["state"] == "missing" || t["state"] == "stacked" || t["state"] == "unreadable").count();
    let overall = if targets.is_empty() {
        "none"
    } else if patched > 0 && unpatched == 0 && broken == 0 {
        "patched"
    } else if patched == 0 && broken == 0 {
        "unpatched"
    } else {
        "mixed"
    };
    Ok(json!({"targets": targets, "patched": patched, "unpatched": unpatched,
              "broken": broken, "overall": overall, "raw": text}))
}
#[cfg(test)]
mod patcher_tests {
    use super::*;
    #[test]
    fn parses_status() {
        let sample = "[i] 正在扫描 Antigravity 安装…\n[!] 未打补丁 — ~/a/language_server.exe\n      ineligible: 30, inexigible: 0\n[OK] 已打补丁 — ~/b/agy.exe\n";
        let mut targets = Vec::new();
        for line in sample.lines() {
            let t = line.trim();
            let state = if t.contains("已打补丁") { Some("patched") }
                else if t.contains("未打补丁") { Some("unpatched") }
                else if t.contains("未找到特征") { Some("missing") }
                else { None };
            if let Some(s) = state { targets.push(json!({"state": s, "path": patcher_path(t)})); }
            else if t.contains("ineligible:") {
                if let Some(last) = targets.last_mut() {
                    last["ineligible"] = json!(patcher_num(t, "ineligible:"));
                    last["inexigible"] = json!(patcher_num(t, "inexigible:"));
                }
            }
        }
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0]["state"], "unpatched");
        assert_eq!(targets[0]["ineligible"], 30);
        assert_eq!(targets[1]["state"], "patched");
    }
    #[test]
    fn embedded_script() {
        assert!(include_str!("../tools/ag_patcher.ps1").contains("ineligible"));
    }
}

#[tauri::command]
async fn patcher_status() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(patcher_state)
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn patcher_apply(mode: String) -> Result<Value, String> {
    if mode != "patch" && mode != "unpatch" && mode != "watch" {
        return Err("参数错误".into());
    }
    let m = mode.clone();
    tauri::async_runtime::spawn_blocking(move || patcher_run(&[&m], true))
        .await
        .map_err(|e| e.to_string())??;
    tauri::async_runtime::spawn_blocking(patcher_state)
        .await
        .map_err(|e| e.to_string())?
}

// ---- 按账号（Docker 环境卷）独立的 Antigravity CLI 地区补丁 ----
fn slot_patch_script() -> Result<PathBuf, String> {
    let p = base("LOCALAPPDATA").join("AIHubLite/tools/ag_patch_slot.sh");
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let embedded = include_str!("../tools/ag_patch_slot.sh");
    let stale = fs::read_to_string(&p).map(|s| s != embedded).unwrap_or(true);
    if stale {
        fs::write(&p, embedded).map_err(|e| e.to_string())?;
    }
    Ok(p)
}
fn slot_patch_run(n: u32, mode: &str) -> Result<Value, String> {
    if !(1..=8).contains(&n) {
        return Err("请选择 1–8 号环境".into());
    }
    if !matches!(mode, "status" | "patch" | "unpatch") {
        return Err("参数错误".into());
    }
    let host_script = slot_patch_script()?;
    let mut c = docker();
    c.creation_flags(0x08000000)
        .args([
            "run",
            "--rm",
            "--pull=never",
            "--user",
            "coach",
            "--volume",
        ])
        .arg(format!("aihub-agy-home-{n}:/home/coach"))
        .args(["--volume"])
        .arg(format!("{}:/patch.sh:ro", host_script.display()))
        .args(["--entrypoint", "sh", IMAGE, "-c"])
        .arg(format!(
            "cp /patch.sh /tmp/patch.sh && chmod u+w /tmp/patch.sh && sh /tmp/patch.sh {mode}"
        ));
    let out = c.output().map_err(|e| format!("Docker 不可用: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let mut state = "error";
    let mut a = 0u64;
    let mut b = 0u64;
    let mut path = String::new();
    for line in text.lines() {
        let line = line.trim();
        for field in line.split_whitespace() {
            if let Some(v) = field.strip_prefix("STATE=") { state = v; }
            else if let Some(v) = field.strip_prefix("A=") { a = v.parse().unwrap_or(0); }
            else if let Some(v) = field.strip_prefix("B=") { b = v.parse().unwrap_or(0); }
            else if let Some(v) = field.strip_prefix("PATH=") { path = v.to_string(); }
        }
    }
    if !out.status.success() && state == "error" {
        // 脚本自身报告 error 时保留状态；其他失败包装为 error
    }
    Ok(json!({"n": n, "state": state, "a": a, "b": b, "path": path,
              "ok": out.status.success(), "raw": text}))
}
fn slot_patch_all() -> Result<Value, String> {
    let out = docker()
        .creation_flags(0x08000000)
        .args(["volume", "ls", "--filter", "name=aihub-agy-home-", "--format", "{{.Name}}"])
        .output()
        .map_err(|e| format!("Docker 不可用: {e}"))?;
    if !out.status.success() {
        return Err("无法读取 Docker 环境".into());
    }
    let names = String::from_utf8_lossy(&out.stdout);
    let slots: Vec<u32> = (1..=8)
        .filter(|n| names.lines().any(|v| v == format!("aihub-agy-home-{n}")))
        .collect();
    let mut rows = Vec::new();
    for n in slots {
        rows.push(slot_patch_run(n, "status")?);
    }
    Ok(json!({"targets": rows}))
}
#[tauri::command]
async fn slot_patch_status() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(slot_patch_all)
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn slot_patch_apply(n: u32, mode: String) -> Result<Value, String> {
    let m = mode.clone();
    tauri::async_runtime::spawn_blocking(move || slot_patch_run(n, &m))
        .await
        .map_err(|e| e.to_string())?
}

mod desktop;
mod workspace;
fn main() {
    if !desktop::primary_instance() {
        return;
    }
    tauri::Builder::default()
        .setup(desktop::setup)
        .on_window_event(|_, event| {
            if matches!(
                event,
                tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
            ) {
                desktop::cleanup();
                let _ = cancel_login();
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            terminal_check,
            sync_requested,
            sync_result,
            workspace::workspaces,
            workspace::pick_workspace,
            workspace::save_workspace,
            desktop::diagnose,
            desktop::fullscreen,
            desktop::pane_start,
            desktop::pane_io,
            desktop::resources,
            desktop::view_mode,
            open_tool,
            ready,
            accounts,
            safety,
            cancel_login,
            binding_request,
            patcher_status,
            patcher_apply,
            slot_patch_status,
            slot_patch_apply
        ])
        .run(tauri::generate_context!())
        .expect("AIHub");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separation() {
        assert!(node().is_file() && cli().is_file() && ide().is_file());
        assert!(Command::new(node())
            .arg(cli())
            .arg("--version")
            .output()
            .unwrap()
            .status
            .success());
        assert_ne!(profile(0), profile(1));
        assert!(profile(10000).is_err());
        assert!(launch("other", 0).is_err());
        assert!(launch("ide", 1).unwrap().get_envs().next().is_none());
        assert!(launch("cli", 1)
            .unwrap()
            .get_envs()
            .any(|(k, _)| k == "CODEX_HOME"));
    }
    #[test]
    fn usage() {
        let f = latest(&profile(0).unwrap().join("sessions"), 3).unwrap();
        let v = rounds(&f).unwrap();
        assert!(!v.is_empty() && v.len() <= 5);
    }
}
#[tauri::command]
async fn accounts(
    window: tauri::WebviewWindow,
    mode: String,
    n: u32,
    target: String,
    edge: Option<String>,
) -> Result<Value, String> {
    if !matches!(
        mode.as_str(),
        "codex"
            | "codex_identity"
            | "current"
            | "change"
            | "terminal"
            | "quota"
            | "profiles"
            | "chat"
            | "gemini_app"
            | "chat_usage"
            | "chat_login"
            | "chat_live"
            | "holds"
            | "release"
    ) || target.len() > 254
        || target.contains(['\n', '\r'])
    {
        return Err("参数错误".into());
    }
    if mode != "profiles" {
        check_gate()?;
    }
    let login = matches!(mode.as_str(), "change" | "terminal");
    let _guard = if login {
        if LOGIN.swap(true, Ordering::SeqCst) {
            return Ok(json!({"error":"busy"}));
        }
        let token = LoginGuard;
        let path = stop_path();
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        if path.exists() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Some(token)
    } else {
        None
    };
    let mut c = Command::new(base("LOCALAPPDATA").join("Programs/Python/Python313/python.exe"));
    c.env("AIHUB_OWNER", std::process::id().to_string());
    c.args(["-I", "-c", include_str!("../accounts.py"), &mode])
        .creation_flags(0x08000000);
    if mode == "codex" || mode == "codex_identity" {
        let p = profile(n)?;
        if !p.is_dir() {
            return Err("请先登录该环境".into());
        }
        c.env("AIHUB_EXPECTED", &target)
            .env("CODEX_HOME", p)
            .arg(node())
            .arg(cli());
    } else {
        c.env("AIHUB_EDGE", edge.unwrap_or_default());
        c.arg(base("LOCALAPPDATA").join("AIHubLite/tools/agy.exe"))
            .arg(&target);
    }
    let out = tauri::async_runtime::spawn_blocking(move || c.output())
        .await
        .map_err(|e| e.to_string())?;
    if login && stop_path().exists() {
        return Ok(json!({"error":"cancelled"}));
    }
    if mode == "change" {
        let _ = window.unminimize();
        let _ = window.show();
        if window.set_focus().is_err() || !window.is_focused().unwrap_or(false) {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
    let out = out.map_err(|e| e.to_string())?;
    let data: Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "查询失败，请检查官方 CLI")?;
    if mode == "profiles" {
        return Ok(data);
    }
    let provider = if mode.starts_with("chat") {
        "ChatGPT"
    } else if mode == "codex" || mode == "codex_identity" {
        "Codex"
    } else {
        "Antigravity"
    };
    if let Some(reason) = data["pause"].as_str() {
        pause_now(&window, provider, reason)?;
    }
    check_gate()?;
    if mode == "terminal"
        && !target.trim().is_empty()
        && data["email"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(target.trim()))
    {
        let agy = base("LOCALAPPDATA").join("AIHubLite/tools/agy.exe");
        Command::new(agy)
            .current_dir(base("USERPROFILE").join("Documents"))
            .creation_flags(0x10)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(json!({"opened":true,"email":data["email"]}));
    }
    Ok(data)
}
const IMAGE: &str = "aihub-agy:017";
fn docker() -> Command {
    let mut c =
        Command::new(base("LOCALAPPDATA").join("Programs/DockerDesktop/resources/bin/docker.exe"));
    c.env_remove("DOCKER_CONTEXT")
        .env_remove("DOCKER_HOST")
        .args(["--host", "npipe:////./pipe/dockerDesktopLinuxEngine"]);
    c
}
fn isolated(n: u32, kind: &str) -> Result<Command, String> {
    if !(1..=8).contains(&n) {
        return Err("请选择 1–8 号环境".into());
    }
    let mut cmd = docker();
    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "--init",
        "-it",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--name",
    ])
    .arg(format!("aihub-agy-{n}"))
    .arg("--volume")
    .arg(format!("aihub-agy-home-{n}:/home/coach"))
    // 卷内 ~/.local/bin/agy 是该账号被补丁的那份；镜像自带的 /usr/local/bin/agy
    // 在默认 PATH 里排在前面，不把卷路径提前的话入口会执行未打补丁的镜像副本。
    .args(["-e", "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"]);
    if kind == "ag_run" {
        cmd.args(["--label", "local.aihub.terminal=yes"]);
        workspace::attach(&mut cmd, &workspace::workspaces()?[n.to_string()])?;
    }
    cmd.arg(IMAGE);
    match kind {
        "ag_sign" => {
            cmd.args(["login", "--no-browser"]);
        }
        "ag_run" => (),
        _ => return Err("未知操作".into()),
    }
    Ok(cmd)
}
fn ag_task(window: tauri::WebviewWindow, kind: &str, n: u32) -> Result<String, String> {
    use std::io::Write;
    use std::process::Stdio;
    check_gate()?;
    if kind == "ag_notice" && (1..=8).contains(&n) {
        let script = format!(
            r#"Add-Type -AssemblyName System.Windows.Forms
$i=New-Object System.Windows.Forms.NotifyIcon
$i.Icon=[System.Drawing.SystemIcons]::Information
$i.Visible=$true
$i.ShowBalloonTip(5000,'AIHub','Antigravity 环境 {n} 额度已回升',[System.Windows.Forms.ToolTipIcon]::Info)
Start-Sleep 6
$i.Dispose()"#
        );
        Command::new(base("SystemRoot").join("System32/WindowsPowerShell/v1.0/powershell.exe"))
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok("已通知".into());
    }
    if matches!(kind, "ag_stop" | "ag_idle" | "ag_normal") && (1..=8).contains(&n) {
        let out = docker()
            .creation_flags(0x08000000)
            .args([
                "ps",
                "--no-trunc",
                "--filter",
                &format!("name=^/aihub-agy-{n}$"),
                "--filter",
                "label=local.aihub.terminal=yes",
                "--filter",
                &format!("volume=aihub-agy-home-{n}"),
                "--filter",
                &format!("ancestor={IMAGE}"),
                "--format",
                "{{.ID}}",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        let id = String::from_utf8_lossy(&out.stdout);
        let id = id.trim();
        if !out.status.success() || id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("未找到本版启动的终端".into());
        }
        if kind != "ag_stop" {
            let cpu = if kind == "ag_idle" { "50000" } else { "-1" };
            if !docker()
                .creation_flags(0x08000000)
                .args(["update", "--cpu-quota", cpu, id])
                .status()
                .map_err(|e| e.to_string())?
                .success()
            {
                return Err("调整失败，请检查 Docker".into());
            }
            return Ok(if kind == "ag_idle" {
                "已限至 0.5 核"
            } else {
                "已解除 CPU 上限"
            }
            .into());
        }
        if !docker()
            .creation_flags(0x08000000)
            .args(["stop", "-t", "10", id])
            .status()
            .map_err(|e| e.to_string())?
            .success()
        {
            return Err("未能停止终端".into());
        }
        return Ok("已停止，环境数据保留".into());
    }
    let probe = docker()
        .creation_flags(0x08000000)
        .args(["version", "--format", "{{.Server.Os}}"])
        .output()
        .map_err(|_| "找不到本机 Docker Desktop")?;
    if !probe.status.success() || String::from_utf8_lossy(&probe.stdout).trim() != "linux" {
        return Err("请先启用 Windows 虚拟机平台并启动 Docker Desktop Linux 引擎".into());
    }
    if kind == "ag_build" {
        let mut child = docker()
            .creation_flags(0x08000000)
            .args(["build", "-t", IMAGE, "-"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let sent = child
            .stdin
            .take()
            .unwrap()
            .write_all(include_bytes!("../Dockerfile"));
        if !child.wait().map_err(|e| e.to_string())?.success() || sent.is_err() {
            return Err("构建失败，请按 README 手动构建查看日志".into());
        }
        return Ok("已准备好 Linux CLI".into());
    }
    let mut cmd = isolated(n, kind)?;
    if !docker()
        .creation_flags(0x08000000)
        .args(["image", "inspect", IMAGE])
        .output()
        .map_err(|e| e.to_string())?
        .status
        .success()
    {
        return Err("请先准备镜像".into());
    }
    if docker()
        .creation_flags(0x08000000)
        .args(["container", "inspect", &format!("aihub-agy-{n}")])
        .output()
        .map_err(|e| e.to_string())?
        .status
        .success()
    {
        return Err("该环境已打开，请先关闭原终端".into());
    }
    check_gate()?;
    let mut child = cmd
        .creation_flags(0x10)
        .spawn()
        .map_err(|e| e.to_string())?;
    let login = kind == "ag_sign";
    std::thread::spawn(move || {
        use tauri::Emitter;
        let ok = child.wait().map(|r| r.success()).unwrap_or(false);
        let _ = window.emit("slot-ended", json!({"n":n,"login":login,"ok":ok}));
    });
    Ok(format!("已请求打开独立终端 {n}，请在终端核对身份"))
}
#[test]
fn ag_isolation() {
    let args = |n, k| {
        isolated(n, k)
            .unwrap()
            .get_args()
            .map(|x| x.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    for n in 1..=8 {
        let a = args(n, "ag_run");
        assert!(a.contains(&format!("aihub-agy-home-{n}:/home/coach")));
        assert!(a.contains(&format!("aihub-agy-{n}")));
        assert_eq!(a.last().unwrap(), IMAGE);
        assert!(args(n, "ag_sign").ends_with(&["login".to_string(), "--no-browser".to_string()]));
    }
    assert!(isolated(0, "ag_run").is_err());
    assert!(isolated(1, "ag_unknown").is_err());
}
fn slot_usage(window: &tauri::WebviewWindow, n: u32) -> Result<String, String> {
    if !(1..=8).contains(&n) {
        return Err("环境编号错误".into());
    }
    check_gate()?;
    let holds = base("LOCALAPPDATA").join("AIHubLite/identity-holds");
    if holds.exists()
        && fs::read_dir(holds)
            .map_err(|_| "无法核实暂停状态")?
            .next()
            .is_some()
    {
        return Err("请先在安全中心核实暂停记录".into());
    }
    let name = format!("aihub-agy-{n}");
    let volume = format!("aihub-agy-home-{n}");
    let inspect = |args: &[&str]| {
        docker()
            .creation_flags(0x08000000)
            .args(args)
            .output()
            .map_err(|_| "Docker 不可用")
    };
    if !inspect(&["volume", "inspect", &volume])?.status.success() {
        return Err("请检查 Docker 和环境登录状态".into());
    }
    let running = inspect(&[
        "container",
        "inspect",
        "--format",
        "{{.State.Running}} {{.Config.Image}} {{range .Mounts}}{{.Name}}{{end}}",
        &name,
    ])?;
    let mut cmd = docker();
    let query = "timeout 8 agy login --status 2>&1 && timeout 30 agy usage --json";
    // 与 isolated() 一致：优先用卷内那份 agy，否则查询会打到镜像自带的未补丁副本。
    let path_env = "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
    if running.status.success() {
        if String::from_utf8_lossy(&running.stdout).trim() != format!("true {IMAGE} {volume}") {
            return Err("环境未就绪".into());
        }
        cmd.args(["exec", "-e", path_env, &name, "sh", "-c", query]);
    } else {
        cmd.args([
            "run",
            "--rm",
            "--pull=never",
            "--init",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--name",
            &name,
            "--volume",
            &format!("{volume}:/home/coach"),
            "-e",
            path_env,
            "--entrypoint",
            "sh",
            IMAGE,
            "-c",
            query,
        ]);
    }
    check_gate()?;
    let out = cmd
        .creation_flags(0x08000000)
        .output()
        .map_err(|_| "查询失败")?;
    let msg = format!(
        "{} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    )
    .to_lowercase();
    if [
        "captcha",
        "verify your identity",
        "unusual login",
        "security verification",
        "suspicious activity",
        "mfa_required",
        "安全验证",
        "异常登录",
    ]
    .iter()
    .any(|k| msg.contains(k))
    {
        pause_now(window, "Antigravity", "安全验证")?;
        return Err("安全验证，已暂停".into());
    }
    if !out.status.success() && msg.contains("not signed in") {
        return Err("未登录".into());
    }
    if !out.status.success() {
        return Err("额度查询失败，请检查登录和网络".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (status, raw) = text.split_once('\n').ok_or("未确认身份")?;
    let mail = status
        .strip_prefix("Signed in as ")
        .and_then(|v| v.split_whitespace().next())
        .filter(|v| v.contains('@'))
        .ok_or("未确认身份")?;
    let data: Value = serde_json::from_str(raw).map_err(|_| "额度格式未知")?;
    data["response"]
        .as_str()
        .map(|rows| json!({"mail":mail,"rows":rows}).to_string())
        .ok_or("额度不可用".into())
}
