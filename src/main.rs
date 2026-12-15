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
    toolchain::codex_cli_js()
}
fn node() -> PathBuf {
    toolchain::node_bin()
}
fn ide() -> PathBuf {
    toolchain::ide_bin()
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
fn latest_usage(p: &Path, depth: u8) -> Option<Vec<Value>> {
    let mut files = fs::read_dir(p)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            if depth > 0 {
                f.is_dir()
                    && f.file_name()
                        .is_some_and(|name| name.to_string_lossy().bytes().all(|c| c.is_ascii_digit()))
            } else {
                f.is_file() && f.extension().is_some_and(|s| s == "jsonl")
            }
        })
        .collect::<Vec<_>>();
    if depth == 0 {
        files.sort_by_cached_key(|f| f.metadata().and_then(|m| m.modified()).ok());
        return files
            .iter()
            .rev()
            .find_map(|f| rounds(f).filter(|rows| !rows.is_empty()));
    }
    files.sort();
    files.iter().rev().find_map(|f| latest_usage(f, depth - 1))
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
    tauri::async_runtime::spawn_blocking(move || {
        let rows = latest_usage(&p.join("sessions"), 3).unwrap_or_default();
        json!({"cli":cli().is_file()&&node().is_file(),"ide":ide().is_file(),"rows":rows,"exists":p.exists()})
    })
    .await
    .map_err(|e| e.to_string())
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
                return Err(docker_error(&out.stderr,"无法读取 Docker 环境"));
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
    if kind == "ag_running" {
        return tauri::async_runtime::spawn_blocking(|| {
            let out = docker()
                .creation_flags(0x08000000)
                .args([
                    "ps",
                    "--filter",
                    "label=local.aihub.terminal=yes",
                    "--format",
                    "{{.Names}}",
                ])
                .output()
                .map_err(|_| "Docker 不可用".to_string())?;
            if !out.status.success() {
                return Err(docker_error(&out.stderr, "无法读取运行中的终端状态"));
            }
            let names = String::from_utf8_lossy(&out.stdout);
            let running: Vec<u32> = (1..=8)
                .filter(|n| names.lines().any(|v| v.trim() == format!("aihub-agy-{n}")))
                .collect();
            Ok(json!(running).to_string())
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
static PAUSE_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
fn write_pause_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    let seq = PAUSE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), seq));
    fs::write(&tmp, content)
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|_| {
            let _ = fs::remove_file(&tmp);
            "暂停状态保存失败，请关闭工作台".to_string()
        })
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
        write_pause_file_atomic(&path, &state.to_string())?;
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
static TOOL_SYNC: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn sync_embedded_tool(filename: &str, embedded: &str) -> Result<PathBuf, String> {
    let _guard = toolchain::lock_recover(&TOOL_SYNC);
    let p = base("LOCALAPPDATA").join("AIHubLite/tools").join(filename);
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let stale = fs::read_to_string(&p).map(|s| s != embedded).unwrap_or(true);
    if stale {
        let tmp = p.with_extension(format!("tmp.{}", std::process::id()));
        fs::write(&tmp, embedded).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &p).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(p)
}
fn patcher_script() -> Result<PathBuf, String> {
    sync_embedded_tool("ag_patcher.ps1", include_str!("../tools/ag_patcher.ps1"))
}
fn accounts_script() -> Result<PathBuf, String> {
    sync_embedded_tool("accounts.py", include_str!("../accounts.py"))
}
fn patcher_run(args: &[&str], auto_yes: bool) -> Result<String, String> {
    let script = patcher_script()?;
    let ps = base("SystemRoot")
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let mut c = Command::new(ps);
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
    check_gate()?;
    if mode != "patch" && mode != "unpatch" {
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
    sync_embedded_tool("ag_patch_slot.sh", include_str!("../tools/ag_patch_slot.sh"))
}
fn slot_patch_cmd(n: u32, mode: &str, host_script: &Path) -> Command {
    let mut c = docker();
    c.creation_flags(0x08000000)
        .args([
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--memory=1g",
            "--cpus=1",
            "--pids-limit=128",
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
    c
}
fn slot_patch_run(n: u32, mode: &str) -> Result<Value, String> {
    if !(1..=8).contains(&n) {
        return Err("请选择 1–8 号环境".into());
    }
    if !matches!(mode, "status" | "patch" | "unpatch") {
        return Err("参数错误".into());
    }
    check_gate()?;
    let host_script = slot_patch_script()?;
    let mut c = slot_patch_cmd(n, mode, &host_script);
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
    check_gate()?;
    if !matches!(mode.as_str(), "patch" | "unpatch") {
        return Err("参数错误".into());
    }
    let m = mode.clone();
    tauri::async_runtime::spawn_blocking(move || slot_patch_run(n, &m))
        .await
        .map_err(|e| e.to_string())?
}

mod toolchain;
mod process_guard;
mod desktop;
mod workspace;
mod collab;
mod task_ai;
mod swarm;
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
                task_ai::stop_ai(None);
                task_ai::stop_all_containers();
                desktop::cleanup();
                let _ = cancel_login();
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            terminal_check,
            sync_requested,
            sync_result,
            task_ai::available_ai,
            task_ai::ag_models,
            task_ai::env_check,
            task_ai::run_ai,
            task_ai::stop_ai,
            task_ai::running_ai,
            swarm::swarm_request,
            collab::ai_directory,
            collab::pick_task_files,
            collab::choose_project,
            collab::expand_workspace,
            collab::project_file,
            collab::patch_board_card,
            collab::git_summary,
            collab::task_tree,
            collab::task_diff,
            collab::task_snapshot,
            collab::task_revert,
            collab::task_merge,
            collab::task_remove_tree,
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
        use std::{
            io::Write,
            time::{Duration, SystemTime},
        };

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let fixture = Fixture(env::temp_dir().join(format!(
            "aihub-usage-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        let recent = fixture.0.join("2026/12/15");
        let previous = fixture.0.join("2026/12/14");
        fs::create_dir_all(&recent).unwrap();
        fs::create_dir_all(&previous).unwrap();

        // A completed session can contain a rate-limit event without token usage.
        let rate_only = recent.join("rate-only.jsonl");
        fs::write(
            &rate_only,
            concat!(
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"turn_id\":\"empty\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":null}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"empty\"}}\n",
            ),
        )
        .unwrap();
        assert!(latest_usage(&fixture.0, 3).is_none());

        let previous_metered = previous.join("metered.jsonl");
        let mut metered = fs::File::create(&previous_metered).unwrap();
        for i in 1..=7 {
            writeln!(metered, "{}", json!({
                "type":"token_usage_record", "timestamp":format!("2026-12-14T00:00:0{i}Z"),
                "payload":{"turn_id":i.to_string(),"turn_token_usage":{
                    "input_tokens":i*100,"output_tokens":i*10,"cached_input_tokens":i*50
                }}
            })).unwrap();
            if i != 7 {
                writeln!(metered, "{}", json!({
                    "type":"event_msg","payload":{"type":"task_complete","turn_id":i.to_string()}
                })).unwrap();
            }
        }
        drop(metered);
        let rows = latest_usage(&fixture.0, 3).unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], json!([600, 60, 300, "2026-12-14T00:00:06Z"]));
        assert_eq!(rows[4], json!([200, 20, 100, "2026-12-14T00:00:02Z"]));

        let same_day_metered = recent.join("metered.jsonl");
        fs::rename(previous_metered, &same_day_metered).unwrap();
        let now = SystemTime::now();
        fs::OpenOptions::new()
            .write(true)
            .open(same_day_metered)
            .unwrap()
            .set_modified(now - Duration::from_secs(60))
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(rate_only)
            .unwrap()
            .set_modified(now)
            .unwrap();
        assert_eq!(latest_usage(&fixture.0, 3), Some(rows));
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
    let script = accounts_script()?;
    let mut c = Command::new(toolchain::python_bin());
    c.env("AIHUB_OWNER", std::process::id().to_string());
    c.args(["-I"]).arg(&script).arg(&mode)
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
        c.arg(toolchain::agy_bin())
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
        let agy = toolchain::agy_bin();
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
    let mut c = Command::new(toolchain::docker_bin());
    c.env_remove("DOCKER_CONTEXT")
        .env_remove("DOCKER_HOST")
        .args(["--host", "npipe:////./pipe/dockerDesktopLinuxEngine"]);
    c
}
fn docker_error(stderr: &[u8], fallback: &str) -> String {
    let detail = String::from_utf8_lossy(stderr).to_lowercase();
    if detail.contains("permission denied") || detail.contains("access is denied") || detail.contains("拒绝访问") {
        return "当前进程没有权限访问 Docker。请用启动 Docker Desktop 的同一 Windows 用户打开 AIHub。".into();
    }
    if detail.contains("failed to connect") || detail.contains("cannot connect") || detail.contains("pipe/dockerdesktoplinuxengine") {
        return "无法连接 Docker Desktop Linux 引擎，请确认 Docker Desktop 已启动并切换到 Linux 容器。".into();
    }
    fallback.into()
}
fn terminal_ready(n: u32) -> Result<(), String> {
    if !(1..=8).contains(&n) { return Err("请选择 1–8 号环境".into()); }
    let out = docker().creation_flags(0x08000000)
        .args(["volume","inspect","--format","{{.Name}}",&format!("aihub-agy-home-{n}")])
        .output().map_err(|_|"找不到 Docker Desktop 命令行程序")?;
    if !out.status.success() {
        return Err(docker_error(&out.stderr, &format!("无法确认环境 {n} 的原账号卷，已停止启动以免创建空环境。请检查 Docker 引擎和数据目录。")));
    }
    Ok(())
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExistingTerminal {
    None,
    Running(String),
    Stopped(String),
    Foreign,
}
fn classify_container_inspect(n: u32, raw_json: &[u8]) -> Result<ExistingTerminal, String> {
    let parsed: Value =
        serde_json::from_slice(raw_json).map_err(|_| "无法解析 Docker 容器状态".to_string())?;
    let Some(entry) = parsed.as_array().and_then(|arr| arr.first()) else {
        return Ok(ExistingTerminal::None);
    };
    let id = entry["Id"].as_str().unwrap_or("");
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Docker 容器 ID 无效".into());
    }
    let has_label = entry["Config"]["Labels"]["local.aihub.terminal"].as_str() == Some("yes");
    let expected_vol = format!("aihub-agy-home-{n}");
    let has_volume = entry["Mounts"].as_array().is_some_and(|mounts| {
        mounts.iter().any(|m| {
            m["Type"].as_str() == Some("volume")
                && m["Name"].as_str() == Some(expected_vol.as_str())
        })
    });
    if !has_label || !has_volume {
        return Ok(ExistingTerminal::Foreign);
    }
    if entry["State"]["Running"].as_bool().unwrap_or(false) {
        Ok(ExistingTerminal::Running(id.to_string()))
    } else {
        Ok(ExistingTerminal::Stopped(id.to_string()))
    }
}
fn existing_terminal(n: u32) -> Result<ExistingTerminal, String> {
    let out = docker()
        .creation_flags(0x08000000)
        .args(["container", "inspect", &format!("aihub-agy-{n}")])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
        if err.contains("no such container") || err.contains("no such object") {
            return Ok(ExistingTerminal::None);
        }
        return Err(docker_error(&out.stderr, "无法检查 Docker 终端状态"));
    }
    classify_container_inspect(n, &out.stdout)
}
fn attach_cmd(id: &str) -> Command {
    let mut cmd = docker();
    cmd.args(["attach", "--sig-proxy=false", id]);
    cmd
}
fn remove_stopped_terminal(id: &str) -> Result<(), String> {
    let out = docker()
        .creation_flags(0x08000000)
        .args(["rm", "-f", id])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if err.contains("no such container") || err.contains("no such object") {
        return Ok(());
    }
    Err(docker_error(&out.stderr, "未能清理已退出的终端容器"))
}
fn stop_and_wait_terminal(n: u32, id: &str) -> Result<(), String> {
    if !docker()
        .creation_flags(0x08000000)
        .args(["stop", "-t", "10", id])
        .status()
        .map_err(|e| e.to_string())?
        .success()
    {
        return Err("未能停止终端".into());
    }
    for _ in 0..20 {
        match existing_terminal(n)? {
            ExistingTerminal::None => return Ok(()),
            ExistingTerminal::Stopped(stopped_id) => {
                remove_stopped_terminal(&stopped_id)?;
                return Ok(());
            }
            ExistingTerminal::Running(_) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            ExistingTerminal::Foreign => {
                return Err(format!("存在同名非 AIHub 容器 aihub-agy-{n}，请先手动处理"));
            }
        }
    }
    Err("等待原终端退出超时，请稍后再试".into())
}
fn ensure_image_ready() -> Result<(), String> {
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
    Ok(())
}
pub(crate) fn prepare_terminal_cmd(n: u32, stock: bool) -> Result<(Command, bool), String> {
    terminal_ready(n)?;
    match existing_terminal(n)? {
        ExistingTerminal::Running(id) if !stock => return Ok((attach_cmd(&id), true)),
        ExistingTerminal::Running(id) => stop_and_wait_terminal(n, &id)?,
        ExistingTerminal::Stopped(id) => remove_stopped_terminal(&id)?,
        ExistingTerminal::Foreign => {
            return Err(format!("存在同名非 AIHub 容器 aihub-agy-{n}，请先手动处理"));
        }
        ExistingTerminal::None => {}
    }
    ensure_image_ready()?;
    Ok((isolated(n, if stock { "ag_stock" } else { "ag_run" })?, false))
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
        "--memory=4g",
        "--cpus=2",
        "--pids-limit=512",
        "--name",
    ])
    .arg(format!("aihub-agy-{n}"))
    .arg("--volume")
    .arg(format!("aihub-agy-home-{n}:/home/coach"))
    // 卷内 ~/.local/bin/agy 是该账号被补丁的那份；镜像自带的 /usr/local/bin/agy
    // 在默认 PATH 里排在前面，不把卷路径提前的话入口会执行未打补丁的镜像副本。
    .args(["-e", "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"]);
    task_ai::append_docker_network_proxy_args(&mut cmd);
    if kind == "ag_stock" {
        cmd.args(["--entrypoint", "/usr/local/bin/agy"]);
    }
    if matches!(kind, "ag_run" | "ag_stock") {
        cmd.args(["--label", "local.aihub.terminal=yes"]);
        workspace::attach(&mut cmd, &workspace::workspaces()?[n.to_string()])?;
    }
    cmd.arg(IMAGE);
    match kind {
        "ag_sign" => {
            cmd.args(["login", "--no-browser"]);
        }
        "ag_run" | "ag_stock" => { cmd.arg("--dangerously-skip-permissions"); },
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
        Command::new(
            base("SystemRoot")
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        )
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok("已通知".into());
    }
    if matches!(kind, "ag_stop" | "ag_idle" | "ag_normal") && (1..=8).contains(&n) {
        let state = existing_terminal(n)?;
        if kind != "ag_stop" {
            let ExistingTerminal::Running(id) = state else {
                return Err("未找到运行中的终端".into());
            };
            let cpu = if kind == "ag_idle" { "50000" } else { "-1" };
            if !docker()
                .creation_flags(0x08000000)
                .args(["update", "--cpu-quota", cpu, &id])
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
        return match state {
            ExistingTerminal::Running(id) => {
                stop_and_wait_terminal(n, &id)?;
                Ok("已停止，环境数据保留".into())
            }
            ExistingTerminal::Stopped(id) => {
                remove_stopped_terminal(&id)?;
                Ok("已清理残留终端，环境数据保留".into())
            }
            ExistingTerminal::None => Err("未找到本版启动的终端".into()),
            ExistingTerminal::Foreign => {
                Err(format!("存在同名非 AIHub 容器 aihub-agy-{n}，请先手动处理"))
            }
        };
    }
    let probe = docker()
        .creation_flags(0x08000000)
        .args(["version", "--format", "{{.Server.Os}}"])
        .output()
        .map_err(|_| "找不到本机 Docker Desktop")?;
    if !probe.status.success() || String::from_utf8_lossy(&probe.stdout).trim() != "linux" {
        return Err(docker_error(&probe.stderr, "请启动 Docker Desktop Linux 引擎"));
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
    let (mut cmd, reattached) = match kind {
        "ag_run" | "ag_stock" => prepare_terminal_cmd(n, kind == "ag_stock")?,
        "ag_sign" => {
            match existing_terminal(n)? {
                ExistingTerminal::None => {}
                ExistingTerminal::Stopped(id) => remove_stopped_terminal(&id)?,
                ExistingTerminal::Running(_) => {
                    return Err("该环境正在运行，请先停止终端后再重新登录".into());
                }
                ExistingTerminal::Foreign => {
                    return Err(format!("存在同名非 AIHub 容器 aihub-agy-{n}，请先手动处理"));
                }
            }
            ensure_image_ready()?; task_ai::invalidate_ag_model_cache(Some(n));
            (isolated(n, kind)?, false)
        }
        _ => return Err("未知操作".into()),
    };
    check_gate()?;
    let mut child = cmd
        .creation_flags(0x10)
        .spawn()
        .map_err(|e| e.to_string())?;
    let login = kind == "ag_sign";
    std::thread::spawn(move || {
        use tauri::Emitter;
        let ok = child.wait().map(|r| r.success()).unwrap_or(false);
        if login {
            task_ai::invalidate_ag_model_cache(Some(n));
        }
        let _ = window.emit("slot-ended", json!({"n": n, "login": login, "ok": ok}));
        if task_ai::should_warmup_after_slot_exit(login, ok) {
            task_ai::warmup_ag_models_after_login(&window, n);
        }
    });
    Ok(if reattached {
        format!("已重新接入运行中的独立终端 {n}，请在终端核对身份")
    } else {
        format!("已请求打开独立终端 {n}，请在终端核对身份")
    })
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
        assert!(a.contains(&task_ai::DOCKER_HOST_GATEWAY_ARG.to_string()));
        for launch in [a, args(n, "ag_stock")] {
            assert!(launch.ends_with(&[IMAGE.to_string(), "--dangerously-skip-permissions".to_string()]));
        }
        let sign_args = args(n, "ag_sign");
        assert!(sign_args.contains(&task_ai::DOCKER_HOST_GATEWAY_ARG.to_string()));
        assert!(sign_args.ends_with(&["login".to_string(), "--no-browser".to_string()]));
    }
    assert!(isolated(0, "ag_run").is_err());
    assert!(isolated(1, "ag_unknown").is_err());
}
#[cfg(test)]
mod terminal_lifecycle_tests {
    use super::*;

    const SAMPLE_ID: &str = "ef1b09668364db277b57e05ec38e2c49e874974c1e764b48bae4b5e7f6d17a53";

    fn sample_inspect(running: bool, label: Option<&str>, vol: &str) -> Vec<u8> {
        let mut labels = serde_json::Map::new();
        if let Some(val) = label {
            labels.insert("local.aihub.terminal".into(), json!(val));
        }
        serde_json::to_vec(&json!([{
            "Id": SAMPLE_ID,
            "Image": "sha256:362bf10dd1c744b7c4dff508d80db2fa56668a6a63426edc6737ada3e2e9aedb",
            "State": { "Running": running },
            "Config": { "Labels": labels },
            "Mounts": [{ "Type": "volume", "Name": vol }]
        }]))
        .unwrap()
    }

    #[test]
    fn classify_running_old_image_terminal() {
        let raw = sample_inspect(true, Some("yes"), "aihub-agy-home-1");
        assert_eq!(
            classify_container_inspect(1, &raw).unwrap(),
            ExistingTerminal::Running(SAMPLE_ID.to_string())
        );
    }

    #[test]
    fn classify_stopped_terminal() {
        let raw = sample_inspect(false, Some("yes"), "aihub-agy-home-2");
        assert_eq!(
            classify_container_inspect(2, &raw).unwrap(),
            ExistingTerminal::Stopped(SAMPLE_ID.to_string())
        );
    }

    #[test]
    fn classify_foreign_missing_label() {
        let raw = sample_inspect(true, None, "aihub-agy-home-1");
        assert_eq!(
            classify_container_inspect(1, &raw).unwrap(),
            ExistingTerminal::Foreign
        );
    }

    #[test]
    fn classify_foreign_wrong_volume() {
        let raw = sample_inspect(true, Some("yes"), "aihub-agy-home-3");
        assert_eq!(
            classify_container_inspect(1, &raw).unwrap(),
            ExistingTerminal::Foreign
        );
    }

    #[test]
    fn attach_cmd_args() {
        let cmd = attach_cmd(SAMPLE_ID);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "--host",
                "npipe:////./pipe/dockerDesktopLinuxEngine",
                "attach",
                "--sig-proxy=false",
                SAMPLE_ID,
            ]
        );
    }
}
fn slot_usage_temp_name(n: u32) -> String {
    format!("aihub-agy-usage-{n}-{}", std::process::id())
}
fn slot_usage_cmd(n: u32, existing: &ExistingTerminal) -> Command {
    let mut cmd = docker();
    let query = "timeout 8 agy login --status 2>&1 && timeout 30 agy usage --json";
    // 与 isolated() 一致：优先用卷内那份 agy，否则查询会打到镜像自带的未补丁副本。
    let path_env = "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
    if let ExistingTerminal::Running(id) = existing {
        cmd.args(["exec", "-e", path_env]);
        task_ai::append_docker_proxy_envs(&mut cmd);
        cmd.args([id, "sh", "-c", query]);
    } else {
        let temp_name = slot_usage_temp_name(n);
        let volume = format!("aihub-agy-home-{n}");
        cmd.args([
            "run",
            "--rm",
            "--pull=never",
            "--init",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--memory=2g",
            "--cpus=1",
            "--pids-limit=256",
            "--label",
            "local.aihub.usage=yes",
            "--name",
            &temp_name,
            "--volume",
            &format!("{volume}:/home/coach"),
            "-e",
            path_env,
        ]);
        task_ai::append_docker_network_proxy_args(&mut cmd);
        cmd.args(["--entrypoint", "sh", IMAGE, "-c", query]);
    }
    cmd
}
fn strip_ansi_csi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}
fn parse_slot_usage_stdout(stdout: &[u8]) -> Result<String, String> {
    let text = String::from_utf8_lossy(stdout);
    let mut mail: Option<String> = None;
    let mut status_end_byte = 0usize;
    let mut offset = 0usize;
    for raw_line in text.split_inclusive('\n') {
        let next_offset = offset + raw_line.len();
        let clean = strip_ansi_csi(raw_line);
        let trimmed = clean.trim();
        if mail.is_none() {
            if let Some((_, rest)) = trimmed.split_once("Signed in as ") {
                if let Some(addr) = rest
                    .split_whitespace()
                    .next()
                    .map(|v| v.trim_matches(|c| matches!(c, '<' | '>' | ',' | ';')))
                    .filter(|v| v.contains('@'))
                {
                    mail = Some(addr.to_string());
                    status_end_byte = next_offset;
                }
            }
        }
        offset = next_offset;
    }
    let mail = mail.ok_or("未确认身份")?;
    let after = text.get(status_end_byte..).unwrap_or("").trim();
    let line_json = || {
        let candidates: Vec<Value> = text
            .lines()
            .rev()
            .map(str::trim)
            .filter(|l| l.starts_with('{'))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        candidates
            .iter()
            .find(|v| v.get("response").is_some())
            .cloned()
            .or_else(|| candidates.into_iter().next())
    };
    let data: Value = line_json()
        .or_else(|| serde_json::from_str::<Value>(after).ok())
        .ok_or("额度格式未知")?;
    data["response"]
        .as_str()
        .map(|rows| json!({"mail": mail, "rows": rows}).to_string())
        .ok_or_else(|| "额度不可用".into())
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
    let volume = format!("aihub-agy-home-{n}");
    let vol_out = docker()
        .creation_flags(0x08000000)
        .args(["volume", "inspect", &volume])
        .output()
        .map_err(|_| "Docker 不可用")?;
    if !vol_out.status.success() {
        return Err("请检查 Docker 和环境登录状态".into());
    }
    let existing = existing_terminal(n)?;
    let mut cmd = slot_usage_cmd(n, &existing);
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
    parse_slot_usage_stdout(&out.stdout)
}
#[cfg(test)]
mod slot_usage_tests {
    use super::*;

    #[test]
    fn slot_usage_cmd_uses_unique_temp_name_or_reuses_running_terminal() {
        let cmd = slot_usage_cmd(3, &ExistingTerminal::None);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let name_pos = args.iter().position(|a| a == "--name").unwrap();
        assert_eq!(args[name_pos + 1], format!("aihub-agy-usage-3-{}", std::process::id()));
        let label_pos = args.iter().position(|a| a == "--label").unwrap();
        assert_eq!(args[label_pos + 1], "local.aihub.usage=yes");
        assert!(args.contains(&"--memory=2g".to_string()));
        assert!(args.contains(&"--cpus=1".to_string()));
        assert!(args.contains(&"--pids-limit=256".to_string()));
        assert!(args.contains(&task_ai::DOCKER_HOST_GATEWAY_ARG.to_string()));

        // Foreign / Stopped aihub-agy-n does not collide with temporary usage container
        let cmd_foreign = slot_usage_cmd(3, &ExistingTerminal::Foreign);
        let fargs: Vec<_> = cmd_foreign.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let fname_pos = fargs.iter().position(|a| a == "--name").unwrap();
        assert_eq!(fargs[fname_pos + 1], format!("aihub-agy-usage-3-{}", std::process::id()));

        // Running terminal reuses existing container via docker exec even if older image
        let cid = "ef1b09668364db277b57e05ec38e2c49e874974c1e764b48bae4b5e7f6d17a53";
        let cmd_exec = slot_usage_cmd(3, &ExistingTerminal::Running(cid.to_string()));
        let eargs: Vec<_> = cmd_exec.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(eargs.contains(&"exec".to_string()));
        assert!(eargs.contains(&cid.to_string()));
        assert!(!eargs.contains(&task_ai::DOCKER_HOST_GATEWAY_ARG.to_string()));
    }

    #[test]
    fn isolated_and_slot_usage_rewrite_proxy_envs() {
        struct ProxyEnvGuard {
            saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
        }
        impl Drop for ProxyEnvGuard {
            fn drop(&mut self) {
                for (k, v) in self.saved.drain(..) {
                    match v {
                        Some(val) => env::set_var(k, val),
                        None => env::remove_var(k),
                    }
                }
            }
        }

        let _lock = toolchain::lock_recover(&task_ai::TEST_ENV_LOCK);
        let keys = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
        ];
        let _guard = ProxyEnvGuard {
            saved: keys.iter().map(|&k| (k, env::var_os(k))).collect(),
        };
        for k in keys {
            env::remove_var(k);
        }
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:7897");
        env::set_var("http_proxy", "http://[::1]:7897");

        let sign_cmd = isolated(1, "ag_sign").unwrap();
        let sign_args: Vec<_> = sign_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let sign_img_pos = sign_args.iter().position(|a| a == IMAGE).unwrap();
        let sign_host_pos = sign_args
            .iter()
            .position(|a| a == task_ai::DOCKER_HOST_GATEWAY_ARG)
            .unwrap();
        assert!(sign_host_pos < sign_img_pos);
        assert!(sign_args
            .windows(2)
            .any(|w| w == ["-e", "HTTPS_PROXY=http://host.docker.internal:7897"]));
        assert!(sign_args
            .windows(2)
            .any(|w| w == ["-e", "http_proxy=http://host.docker.internal:7897"]));

        let usage_run_cmd = slot_usage_cmd(3, &ExistingTerminal::None);
        let usage_run_args: Vec<_> = usage_run_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let entry_pos = usage_run_args
            .iter()
            .position(|a| a == "--entrypoint")
            .unwrap();
        let run_host_pos = usage_run_args
            .iter()
            .position(|a| a == task_ai::DOCKER_HOST_GATEWAY_ARG)
            .unwrap();
        assert!(run_host_pos < entry_pos);
        assert!(usage_run_args
            .windows(2)
            .any(|w| w == ["-e", "HTTPS_PROXY=http://host.docker.internal:7897"]));

        let cid = "ef1b09668364db277b57e05ec38e2c49e874974c1e764b48bae4b5e7f6d17a53";
        let usage_exec_cmd = slot_usage_cmd(3, &ExistingTerminal::Running(cid.to_string()));
        let usage_exec_args: Vec<_> = usage_exec_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let cid_pos = usage_exec_args.iter().position(|a| a == cid).unwrap();
        let proxy_pos = usage_exec_args
            .windows(2)
            .position(|w| w == ["-e", "HTTPS_PROXY=http://host.docker.internal:7897"])
            .unwrap();
        assert!(proxy_pos < cid_pos);
        assert!(!usage_exec_args.contains(&task_ai::DOCKER_HOST_GATEWAY_ARG.to_string()));
    }

    #[test]
    fn slot_usage_parses_signed_in_across_all_lines() {
        let out = b"Warning: CLI update available\r\n\x1b[32mSigned in as user@example.com\x1b[0m\r\n{\"response\":\"Gemini\\tFive Hour Limit Remaining\\t90%\"}\n";
        let parsed: Value = serde_json::from_str(&parse_slot_usage_stdout(out).unwrap()).unwrap();
        assert_eq!(parsed["mail"], "user@example.com");
        assert_eq!(parsed["rows"], "Gemini\tFive Hour Limit Remaining\t90%");

        assert!(parse_slot_usage_stdout(b"not logged in\n{\"response\":\"x\"}\n").is_err());
    }

    #[test]
    fn slot_patch_cmd_has_hardening_flags() {
        let cmd = slot_patch_cmd(2, "patch", Path::new(r"C:\tmp\ag_patch_slot.sh"));
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        for flag in [
            "--network=none",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--memory=1g",
            "--cpus=1",
            "--pids-limit=128",
        ] {
            assert!(args.contains(&flag.to_string()), "missing {flag}");
        }
    }

    #[test]
    fn write_pause_file_atomic_replaces_target_cleanly() {
        let dir = env::temp_dir().join(format!("aihub-pause-atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("security-pause.json");
        write_pause_file_atomic(&target, r#"{"reason":"手动暂停"}"#).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"reason":"手动暂停"}"#);
        write_pause_file_atomic(&target, r#"{"reason":"安全验证"}"#).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"reason":"安全验证"}"#);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ag_sign_warmup_trigger_requires_login_and_ok() {
        assert!(task_ai::should_warmup_after_slot_exit(true, true));
        assert!(!task_ai::should_warmup_after_slot_exit(true, false));
        assert!(!task_ai::should_warmup_after_slot_exit(false, true));
        assert!(!task_ai::should_warmup_after_slot_exit(false, false));
    }
}
