use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, LazyLock, Mutex,
};
use std::time::{Duration, Instant};
use tauri::Emitter;

static RUNNING: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> =
    LazyLock::new(Default::default);
static ACTIVE_TAGS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);
static TAG_SEQ: AtomicU64 = AtomicU64::new(1);

fn codex_bin() -> PathBuf {
    toolchain::codex_bin()
}
fn api(path: &str) -> Command {
    let mut cmd = Command::new(base("SystemRoot").join("System32").join("curl.exe"));
    cmd.args([
        "-q",
        "--noproxy",
        "*",
        "-fsS",
        "--connect-timeout",
        "2",
        "--max-time",
        "600",
    ])
    .arg(format!("http://127.0.0.1:11434/api/{}", path))
    .creation_flags(0x08000000);
    cmd
}
fn models() -> Result<Vec<String>, String> {
    let out = api("tags")
        .args(["--max-time", "3"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("未连接到本机 Ollama，请启动后刷新".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "模型列表格式错误")?;
    Ok(v["models"]
        .as_array()
        .ok_or("无模型列表")?
        .iter()
        .filter_map(|m| m["name"].as_str())
        .filter(|s| !s.to_lowercase().contains("cloud"))
        .map(str::to_owned)
        .collect())
}
#[tauri::command]
pub async fn available_ai() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let list = models();
        let slots = ag_slots();
        json!({
            "agyLocal": agy_bin().is_file(),
            "agySlots": slots.as_ref().ok(),
            "agyError": slots.err(),
            "codex": codex_bin().is_file(),
            "ollama": list.as_ref().ok(),
            "error": list.err()
        })
    })
    .await
    .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn running_ai() -> Vec<String> {
    toolchain::lock_recover(&RUNNING).keys().cloned().collect()
}
pub(crate) fn is_running(id: &str) -> bool {
    toolchain::lock_recover(&RUNNING).contains_key(id)
}
#[tauri::command]
pub fn stop_ai(id: Option<String>) {
    let map = toolchain::lock_recover(&RUNNING);
    if let Some(key) = id {
        if let Some(flag) = map.get(&key) {
            flag.store(true, Ordering::SeqCst);
        }
    } else {
        for flag in map.values() {
            flag.store(true, Ordering::SeqCst);
        }
    }
}
struct TaskGuard {
    key: String,
}
impl Drop for TaskGuard {
    fn drop(&mut self) {
        toolchain::lock_recover(&RUNNING).remove(&self.key);
    }
}
#[derive(Debug)]
struct ExecOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}
#[derive(Debug)]
struct ExecError {
    message: String,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}
fn strip_ansi_sequences(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for nc in chars.by_ref() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' {
                            break;
                        }
                        if nc == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}
fn strip_spinner_prefix(s: &str) -> &str {
    s.trim_start_matches(|c: char| ('\u{2800}'..='\u{28ff}').contains(&c) || c.is_whitespace())
        .trim()
}
fn is_ag_spinner_line(line: &str) -> bool {
    let clean = strip_spinner_prefix(line);
    clean.is_empty() || clean.to_ascii_lowercase().starts_with("fetching available models")
}
fn is_proxy_log_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" | "ftp"
    )
}
pub(crate) fn redact_proxy_credentials(text: &str) -> String {
    if !text.contains("://") || !text.contains('@') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut out_cursor = 0usize;
    let mut search_from = 0usize;

    while let Some(rel) = text[search_from..].find("://") {
        let scheme_end = search_from + rel;
        let mut scheme_start = scheme_end;
        while scheme_start > 0 {
            let b = bytes[scheme_start - 1];
            if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
                scheme_start -= 1;
            } else {
                break;
            }
        }
        let after_scheme = scheme_end + 3;
        let scheme = &text[scheme_start..scheme_end];
        if !scheme.is_empty() && is_proxy_log_scheme(scheme) {
            let mut auth_end = after_scheme;
            for (off, ch) in text[after_scheme..].char_indices() {
                if !ch.is_ascii()
                    || ch.is_ascii_whitespace()
                    || matches!(
                        ch,
                        '/' | '?' | '#' | '"' | '\'' | '<' | '>' | ')' | ',' | ';' | '{' | '}'
                    )
                {
                    break;
                }
                auth_end = after_scheme + off + ch.len_utf8();
            }
            let authority = &text[after_scheme..auth_end];
            if let Some(at_rel) = authority.rfind('@') {
                if at_rel > 0 {
                    out.push_str(&text[out_cursor..after_scheme]);
                    out.push_str("[redacted]");
                    out_cursor = after_scheme + at_rel;
                }
            }
            search_from = auth_end.max(after_scheme);
        } else {
            search_from = after_scheme;
        }
    }
    out.push_str(&text[out_cursor..]);
    out
}
fn extract_agy_short_error(line: &str) -> Option<String> {
    let idx = line.find("AGY_ERROR:")?;
    let rest = line[idx + "AGY_ERROR:".len()..].trim();
    let start = rest.find('{')?;
    let end = rest.rfind('}')?;
    if end < start {
        return None;
    }
    let v = serde_json::from_str::<Value>(&rest[start..=end]).ok()?;
    v["short_error"]
        .as_str()
        .or_else(|| v["error"]["message"].as_str())
        .or_else(|| v["message"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clip_single_line(&redact_proxy_credentials(s), 220))
}
fn stderr_hint(stderr: &[u8]) -> Option<String> {
    let docker_msg = docker_error(stderr, "");
    if !docker_msg.is_empty() {
        return Some(docker_msg);
    }
    let raw = String::from_utf8_lossy(stderr);
    let text = strip_ansi_sequences(&raw);
    for seg in text.split(['\n', '\r']).rev() {
        let trimmed = seg.trim();
        if trimmed.is_empty()
            || trimmed.to_ascii_lowercase().starts_with("warning:")
            || is_ag_spinner_line(trimmed)
        {
            continue;
        }
        if let Some(short) = extract_agy_short_error(trimmed) {
            return Some(short);
        }
        return Some(clip_single_line(&redact_proxy_credentials(trimmed), 220));
    }
    None
}
fn format_exec_error(stderr: &[u8]) -> String {
    let docker_msg = docker_error(stderr, "");
    if !docker_msg.is_empty() {
        return docker_msg;
    }
    match stderr_hint(stderr) {
        Some(snippet) => format!("AI 执行失败：{snippet}"),
        None => "AI 执行失败，请检查 CLI 登录、网络或模型服务".into(),
    }
}
#[cfg(test)]
fn execute<F>(
    cmd: Command,
    input: Vec<u8>,
    cancel_flag: &AtomicBool,
    on_line: F,
) -> Result<ExecOutput, String>
where
    F: FnMut(&str) + Send + 'static,
{
    execute_with_stderr(cmd, input, cancel_flag, on_line, |_| {})
}
fn execute_with_stderr<F, E>(
    cmd: Command,
    input: Vec<u8>,
    cancel_flag: &AtomicBool,
    on_line: F,
    on_err_line: E,
) -> Result<ExecOutput, String>
where
    F: FnMut(&str) + Send + 'static,
    E: FnMut(&str) + Send + 'static,
{
    execute_command_detail(cmd, input, cancel_flag, on_line, on_err_line).map_err(|e| e.message)
}
fn exec_msg_err(msg: impl Into<String>) -> ExecError {
    ExecError {
        message: msg.into(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}
fn execute_command_detail<F, E>(
    cmd: Command,
    input: Vec<u8>,
    cancel_flag: &AtomicBool,
    on_line: F,
    on_err_line: E,
) -> Result<ExecOutput, ExecError>
where
    F: FnMut(&str) + Send + 'static,
    E: FnMut(&str) + Send + 'static,
{
    execute_command_detail_with_timeout(cmd, input, cancel_flag, None, on_line, on_err_line)
}
fn execute_command_detail_with_timeout<F, E>(
    mut cmd: Command,
    input: Vec<u8>,
    cancel_flag: &AtomicBool,
    timeout: Option<Duration>,
    mut on_line: F,
    mut on_err_line: E,
) -> Result<ExecOutput, ExecError>
where
    F: FnMut(&str) + Send + 'static,
    E: FnMut(&str) + Send + 'static,
{
    let mut child = cmd
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| exec_msg_err(e.to_string()))?;
    let job_guard = process_guard::ProcessJobGuard::new();
    if let Some(ref job) = job_guard {
        job.assign_pid(child.id());
    }
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut br = BufReader::new(stdout.take(16_000_001));
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = br.read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&line);
            if buf.len() > 16_000_000 {
                break;
            }
            if let Ok(text) = std::str::from_utf8(&line) {
                on_line(text);
            }
        }
        Ok::<_, std::io::Error>(buf)
    });
    let err_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut line_buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stderr.read(&mut chunk)?;
            if n == 0 {
                if !line_buf.is_empty() {
                    if let Ok(text) = std::str::from_utf8(&line_buf) {
                        on_err_line(text);
                    }
                    line_buf.clear();
                }
                break;
            }
            if bytes.len() < 65_536 {
                let take = n.min(65_536 - bytes.len());
                bytes.extend_from_slice(&chunk[..take]);
            }
            for &b in &chunk[..n] {
                if b == b'\n' || b == b'\r' {
                    if !line_buf.is_empty() {
                        if let Ok(text) = std::str::from_utf8(&line_buf) {
                            on_err_line(text);
                        }
                        line_buf.clear();
                    }
                } else if line_buf.len() < 512 {
                    line_buf.push(b);
                }
            }
        }
        Ok::<_, std::io::Error>(bytes)
    });
    let start = Instant::now();
    let poll_interval = if timeout.is_some_and(|t| t < Duration::from_secs(60)) {
        Duration::from_millis(25)
    } else {
        Duration::from_millis(100)
    };
    loop {
        let stop = cancel_flag.load(Ordering::SeqCst);
        let timed_out = timeout.is_some_and(|limit| start.elapsed() > limit);
        if stop || timed_out {
            drop(job_guard);
            let _ = child.kill();
            let _ = child.wait();
            let bytes = reader.join().ok().and_then(Result::ok).unwrap_or_default();
            let err_bytes = err_reader.join().ok().and_then(Result::ok).unwrap_or_default();
            let _ = writer.join();
            let msg = if stop {
                "已停止，已写入的文件不会回滚".to_string()
            } else {
                let secs = timeout.map_or(0, |t| t.as_secs());
                if secs == 600 {
                    "执行超过 10 分钟，已停止".to_string()
                } else {
                    format!("执行超时（超过 {secs} 秒），已停止")
                }
            };
            return Err(ExecError {
                message: msg,
                stdout: bytes,
                stderr: err_bytes,
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader
                    .join()
                    .map_err(|_| exec_msg_err("读取失败"))?
                    .map_err(|e| exec_msg_err(e.to_string()))?;
                let err_bytes = err_reader
                    .join()
                    .map_err(|_| exec_msg_err("读取失败"))?
                    .map_err(|e| exec_msg_err(e.to_string()))?;
                if bytes.len() > 16_000_000 {
                    let _ = writer.join();
                    return Err(exec_msg_err("输出过大，请缩小任务范围"));
                }
                if !status.success() {
                    let _ = writer.join();
                    return Err(ExecError {
                        message: format_exec_error(&err_bytes),
                        stdout: bytes,
                        stderr: err_bytes,
                    });
                }
                if let Err(err) = writer.join().map_err(|_| exec_msg_err("发送失败"))? {
                    if err.kind() != std::io::ErrorKind::BrokenPipe {
                        return Err(exec_msg_err(err.to_string()));
                    }
                }
                return Ok(ExecOutput {
                    stdout: bytes,
                    stderr: err_bytes,
                });
            }
            Ok(None) => std::thread::sleep(poll_interval),
            Err(e) => {
                drop(job_guard);
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                let _ = err_reader.join();
                let _ = writer.join();
                return Err(exec_msg_err(e.to_string()));
            }
        }
    }
}
fn response(stdout: &[u8], stderr: &[u8], codex: bool) -> Result<String, String> {
    let mut answer = None;
    if codex {
        for line in stdout.split(|b| *b == b'\n') {
            let Ok(event) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if event["type"] == "turn.failed" {
                if let Some(msg) = event["error"]["message"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let snippet: String = redact_proxy_credentials(msg).chars().take(220).collect();
                    return Err(format!("Codex 任务失败：{snippet}"));
                }
                return Err("Codex 任务失败".into());
            }
            if event["type"] == "item.completed" && event["item"]["type"] == "agent_message" {
                answer = event["item"]["text"].as_str().map(str::to_owned)
            }
        }
    } else if let Ok(value) = serde_json::from_slice::<Value>(stdout) {
        if let Some(err) = value["error"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let snippet: String = redact_proxy_credentials(err).chars().take(220).collect();
            return Err(format!("Ollama 错误：{snippet}"));
        }
        answer = value["response"].as_str().map(str::to_owned);
    } else {
        let mut combined = String::new();
        let mut parsed_any = false;
        for line in stdout.split(|b| *b == b'\n') {
            let trimmed = line.trim_ascii();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<Value>(trimmed) else {
                continue;
            };
            parsed_any = true;
            if let Some(err) = value["error"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let snippet: String = redact_proxy_credentials(err).chars().take(220).collect();
                return Err(format!("Ollama 错误：{snippet}"));
            }
            if let Some(chunk) = value["response"].as_str() {
                combined.push_str(chunk);
            }
        }
        if !parsed_any {
            return Err("Ollama 返回格式异常".into());
        }
        answer = Some(combined);
    }
    answer
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| match stderr_hint(stderr) {
            Some(hint) => format!("没有收到 AI 最终答复：{hint}"),
            None => "没有收到 AI 最终答复".into(),
        })
}
fn validate_session_id(id: Option<&str>) -> Result<Option<String>, String> {
    let Some(trimmed) = id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !(4..=128).contains(&trimmed.len())
        || trimmed.starts_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("会话编号无效".into());
    }
    Ok(Some(trimmed.to_string()))
}
fn clip_single_line(s: &str, max_chars: usize) -> String {
    let normalized = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut clipped: String = normalized.chars().take(max_chars).collect();
    if normalized.chars().count() > max_chars {
        clipped.push('…');
    }
    clipped
}
fn extract_tool_detail(su: &Value) -> String {
    for key in [
        "command",
        "CommandLine",
        "path",
        "Path",
        "file_path",
        "target_file",
        "TargetFile",
        "query",
        "Query",
        "url",
    ] {
        if let Some(s) = su[key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            return clip_single_line(&redact_proxy_credentials(s), 180);
        }
    }
    let tool_info = &su["tool_info"];
    let containers = [
        &su["tool_input"],
        &su["arguments"],
        &su["tool_output"],
        &tool_info["parameters"],
        &tool_info["arguments"],
        &tool_info["input"],
        &tool_info["output"],
        tool_info,
    ];
    for val in containers {
        if let Some(s) = val.as_str().map(str::trim).filter(|v| !v.is_empty()) {
            return clip_single_line(&redact_proxy_credentials(s), 180);
        }
        if val.is_object() {
            for inner_key in [
                "command",
                "CommandLine",
                "path",
                "Path",
                "file_path",
                "target_file",
                "TargetFile",
                "SearchPath",
                "directory",
                "dir",
                "query",
                "Query",
                "pattern",
                "Pattern",
                "Prompt",
                "prompt",
                "SubagentName",
                "Name",
                "name",
                "url",
            ] {
                if let Some(s) = val[inner_key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
                    return clip_single_line(&redact_proxy_credentials(s), 180);
                }
            }
            if let Ok(compact) = serde_json::to_string(val) {
                if compact.len() > 2 {
                    return clip_single_line(&redact_proxy_credentials(&compact), 180);
                }
            }
        }
    }
    String::new()
}
fn extract_tool_output_snippet(su: &Value) -> String {
    for val in [&su["tool_info"]["output"], &su["tool_output"], &su["output"]] {
        if let Some(s) = val.as_str().map(str::trim).filter(|v| !v.is_empty()) {
            return clip_single_line(&redact_proxy_credentials(s), 140);
        }
        if val.is_object() {
            for key in ["output", "stdout", "message", "error"] {
                if let Some(s) = val[key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
                    return clip_single_line(&redact_proxy_credentials(s), 140);
                }
            }
        }
    }
    String::new()
}
fn parse_progress_event(
    task_id: &str,
    codex: bool,
    line: &str,
    chars: &mut usize,
    last_emit: &mut Instant,
) -> Option<Value> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    if codex {
        match v["type"].as_str() {
            Some("thread.started") => {
                if let Ok(Some(tid)) = validate_session_id(
                    v["thread_id"]
                        .as_str()
                        .or_else(|| v["session_id"].as_str()),
                ) {
                    return Some(json!({"id": task_id, "phase": "session", "sessionId": tid}));
                }
                return Some(json!({"id": task_id, "phase": "status", "detail": "线程已启动", "log": "[状态] Codex 线程已就绪"}));
            }
            Some("turn.started") => {
                return Some(json!({"id": task_id, "phase": "status", "detail": "AI 开始执行回合", "log": "[状态] 开始新回合"}));
            }
            Some("error") | Some("turn.failed") => {
                let raw = v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .unwrap_or("执行错误");
                let clipped = clip_single_line(&redact_proxy_credentials(raw), 220);
                return Some(json!({
                    "id": task_id,
                    "phase": "error",
                    "detail": clip_single_line(&clipped, 80),
                    "log": format!("[错误] {clipped}")
                }));
            }
            _ => {}
        }
        let item = &v["item"];
        let item_type = item["type"].as_str().unwrap_or("");
        match (v["type"].as_str(), item_type) {
            (Some("item.started"), "command_execution") => {
                let cmd = item["command"]
                    .as_str()
                    .map(|s| clip_single_line(&redact_proxy_credentials(s), 180))
                    .unwrap_or_default();
                let log = if cmd.is_empty() { "$ (运行命令)".to_string() } else { format!("$ {cmd}") };
                return Some(json!({"id": task_id, "phase": "tool", "detail": "执行命令中", "log": log}));
            }
            (Some("item.started"), "mcp_tool_call") | (Some("item.started"), "file_change") | (Some("item.started"), "web_search") => {
                let name = item["tool"].as_str().or_else(|| item["name"].as_str()).unwrap_or(item_type);
                let hint = extract_tool_detail(item);
                let log = if hint.is_empty() { format!("[工具] {name}") } else { format!("[工具] {name}: {hint}") };
                let detail = match item_type {
                    "file_change" => "修改文件".to_string(),
                    "web_search" => "搜索资料".to_string(),
                    _ => format!("调用 {name}"),
                };
                return Some(json!({"id": task_id, "phase": "tool", "detail": detail, "log": log}));
            }
            (Some("item.completed"), "command_execution") => {
                let code = item["exit_code"].as_i64().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                let out_clip = item["aggregated_output"]
                    .as_str()
                    .map(|s| clip_single_line(&redact_proxy_credentials(s), 220))
                    .filter(|s| !s.is_empty());
                let log = match out_clip {
                    Some(text) => format!("[exit {code}] {text}"),
                    None => format!("[exit {code}]"),
                };
                return Some(json!({"id": task_id, "phase": "tool_done", "detail": format!("命令结束 ({code})"), "log": log}));
            }
            (Some("item.completed"), "file_change") => {
                let paths = item["changes"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|c| c["path"].as_str())
                            .take(5)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| extract_tool_detail(item));
                let log = if paths.is_empty() {
                    "[完成] 文件改动已应用".to_string()
                } else {
                    format!("[完成] 改动: {paths}")
                };
                return Some(json!({"id": task_id, "phase": "tool_done", "detail": "文件改动", "log": log}));
            }
            (Some("item.completed"), "reasoning") => {
                if let Some(text) = item["text"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(json!({
                        "id": task_id,
                        "phase": "thinking",
                        "detail": "思考中",
                        "log": format!("[思考] {}", clip_single_line(text, 280))
                    }));
                }
            }
            (Some("item.completed"), "agent_message") => {
                let text = item["text"].as_str().unwrap_or("");
                *chars += text.chars().count();
                return Some(json!({"id": task_id, "phase": "reply", "detail": "已生成答复", "text": text}));
            }
            _ => {}
        }
        return None;
    }

    let is_failed_result =
        v["event"].as_str() == Some("result") && v["result"]["status"] != "SUCCESS";
    if !is_failed_result {
        if let Ok(Some(cid)) = validate_session_id(
            v["conversation_id"]
                .as_str()
                .or_else(|| v["init"]["conversation_id"].as_str())
                .or_else(|| v["result"]["conversation_id"].as_str())
                .or_else(|| v["session_id"].as_str()),
        ) {
            return Some(json!({"id": task_id, "phase": "session", "sessionId": cid}));
        }
    }
    match v["event"].as_str() {
        Some("init") => {
            return Some(json!({"id": task_id, "phase": "status", "detail": "环境已启动", "log": "[状态] 会话已初始化"}));
        }
        Some("result") if v["result"]["status"] != "SUCCESS" => {
            let r = &v["result"];
            let raw = r["error"]["message"]
                .as_str()
                .or_else(|| r["error"].as_str())
                .or_else(|| r["message"].as_str())
                .unwrap_or("执行错误");
            let clipped = clip_single_line(&redact_proxy_credentials(raw), 220);
            return Some(json!({
                "id": task_id,
                "phase": "error",
                "detail": clip_single_line(&clipped, 80),
                "log": format!("[错误] {clipped}")
            }));
        }
        Some("error") => {
            let raw = v["error"]["message"]
                .as_str()
                .or_else(|| v["message"].as_str())
                .unwrap_or("执行错误");
            let clipped = clip_single_line(&redact_proxy_credentials(raw), 220);
            return Some(json!({
                "id": task_id,
                "phase": "error",
                "detail": clip_single_line(&clipped, 80),
                "log": format!("[错误] {clipped}")
            }));
        }
        Some("step_update") => {
            let su = &v["step_update"];
            match su["step_type"].as_str() {
                Some("tool") => {
                    if let Some(name) = su["tool_name"].as_str() {
                        let done = su["state"].as_str() == Some("DONE");
                        let detail_hint = extract_tool_detail(su);
                        let output_hint = if done {
                            extract_tool_output_snippet(su)
                        } else {
                            String::new()
                        };
                        let phase = if done { "tool_done" } else { "tool" };
                        let prefix = if done { "[工具完成]" } else { "[调用工具]" };
                        let log = match (detail_hint.is_empty(), output_hint.is_empty()) {
                            (false, false) if output_hint != detail_hint => {
                                format!("{prefix} {name}: {detail_hint} -> {output_hint}")
                            }
                            (false, _) => format!("{prefix} {name}: {detail_hint}"),
                            (true, false) => format!("{prefix} {name}: {output_hint}"),
                            (true, true) => format!("{prefix} {name}"),
                        };
                        let detail = if done {
                            format!("完成工具 {name}")
                        } else {
                            format!("调用工具 {name}")
                        };
                        return Some(json!({"id": task_id, "phase": phase, "detail": detail, "log": log}));
                    }
                }
                Some("thought") | Some("thinking") | Some("reasoning") => {
                    let delta = su["thinking_delta"]
                        .as_str()
                        .or_else(|| su["text_delta"].as_str())
                        .or_else(|| su["text"].as_str())
                        .unwrap_or("");
                    if !delta.is_empty() {
                        return Some(json!({"id": task_id, "phase": "thinking", "detail": "思考中", "delta": delta}));
                    }
                }
                Some("agent_response") => {
                    let delta = su["text_delta"].as_str().unwrap_or("");
                    if !delta.is_empty() {
                        *chars += delta.chars().count();
                        *last_emit = Instant::now();
                        return Some(json!({
                            "id": task_id,
                            "phase": "reply",
                            "detail": format!("生成答复中（{} 字）", *chars),
                            "delta": delta
                        }));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    None
}
fn parse_ollama_progress(task_id: &str, line: &str, chars: &mut usize) -> Option<Value> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    if let Some(err) = v["error"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let safe_err = redact_proxy_credentials(err);
        return Some(json!({
            "id": task_id,
            "phase": "error",
            "detail": clip_single_line(&safe_err, 80),
            "log": format!("[错误] {}", clip_single_line(&safe_err, 220))
        }));
    }
    if let Some(think) = v["thinking"].as_str().filter(|s| !s.is_empty()) {
        return Some(json!({"id": task_id, "phase": "thinking", "detail": "思考中", "delta": think}));
    }
    if let Some(chunk) = v["response"].as_str().filter(|s| !s.is_empty()) {
        *chars += chunk.chars().count();
        return Some(json!({
            "id": task_id,
            "phase": "reply",
            "detail": format!("生成答复中（{} 字）", *chars),
            "delta": chunk
        }));
    }
    None
}
fn attach_progress_model(mut payload: Value, model: &str) -> Value {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("model".into(), Value::String(model.to_string()));
    }
    payload
}
#[allow(clippy::too_many_arguments)]
fn build_start_progress_event(
    task_id: &str,
    model: &str,
    resolved_model: Option<&str>,
    effort: Option<&str>,
    write: bool,
    path: &str,
    resume: Option<&str>,
    timeout_mins: Option<u32>,
) -> Value {
    let mut parts = vec![model.to_string()];
    if let Some(m) = resolved_model.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("模型 {m}"));
    }
    if let Some(e) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("思考 {e}"));
    }
    parts.push(if write { "允许写入" } else { "只读" }.to_string());
    parts.push(match timeout_mins {
        Some(m) => format!("限 {m}m"),
        None => "不限时".to_string(),
    });
    if let Some(cid) = resume.map(str::trim).filter(|s| !s.is_empty()) {
        let short: String = cid.chars().take(12).collect();
        parts.push(format!("续跑 {short}"));
    }
    let dir_clip = clip_single_line(&redact_proxy_credentials(path), 80);
    if !dir_clip.is_empty() {
        parts.push(dir_clip);
    }
    let summary = parts.join(" · ");
    json!({
        "id": task_id,
        "model": model,
        "phase": "start",
        "detail": if write { "启动写入执行" } else { "启动只读执行" },
        "log": format!("[启动] {summary}")
    })
}
fn emit_start_progress(
    window: &tauri::WebviewWindow,
    task_id: &str,
    model: &str,
    resolved_model: Option<&str>,
    effort: Option<&str>,
    write: bool,
    path: &str,
    resume: Option<&str>,
    timeout_mins: Option<u32>,
) {
    let payload = build_start_progress_event(
        task_id,
        model,
        resolved_model,
        effort,
        write,
        path,
        resume,
        timeout_mins,
    );
    let _ = window.emit("ai-progress", payload);
}
fn is_priority_stderr_line(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    [
        "agy_error",
        "error:",
        "fatal",
        "exception",
        "denied",
        "failed",
        "panic",
        "conflict",
        "not found",
        "timed out",
    ]
    .iter()
    .any(|k| lower.contains(k))
}
fn prepare_stderr_event(
    task_id: &str,
    model: &str,
    line: &str,
    last_emit: &mut Instant,
    now: Instant,
) -> Option<Value> {
    let trimmed = strip_ansi_sequences(line).trim().to_string();
    if trimmed.is_empty()
        || trimmed.to_ascii_lowercase().starts_with("warning:")
        || is_ag_spinner_line(&trimmed)
    {
        return None;
    }
    let priority = is_priority_stderr_line(&trimmed);
    if !priority && now.duration_since(*last_emit) < Duration::from_millis(200) {
        return None;
    }
    *last_emit = now;
    let clipped = clip_single_line(&redact_proxy_credentials(&trimmed), 220);
    Some(json!({
        "id": task_id,
        "model": model,
        "phase": "stderr",
        "detail": clip_single_line(&clipped, 80),
        "log": format!("[stderr] {clipped}")
    }))
}
fn emit_stderr_line(
    window: &tauri::WebviewWindow,
    task_id: &str,
    model: &str,
    line: &str,
    last_emit: &mut Instant,
) {
    if let Some(payload) = prepare_stderr_event(task_id, model, line, last_emit, Instant::now()) {
        let _ = window.emit("ai-progress", payload);
    }
}
fn emit_progress_line(
    window: &tauri::WebviewWindow,
    task_id: &str,
    model: &str,
    codex: bool,
    line: &str,
    chars: &mut usize,
    last_emit: &mut Instant,
) {
    if let Some(payload) = parse_progress_event(task_id, codex, line, chars, last_emit) {
        let _ = window.emit("ai-progress", attach_progress_model(payload, model));
    }
}
fn codex_command(
    path: &str,
    write: bool,
    resume: Option<&str>,
    ephemeral: bool,
) -> Result<Command, String> {
    let mut cmd = Command::new(codex_bin());
    cmd.current_dir(path);
    let sandbox = if write {
        "workspace-write"
    } else {
        "read-only"
    };
    if let Some(sid) = validate_session_id(resume)? {
        cmd.args([
            "exec",
            "--sandbox",
            sandbox,
            "resume",
            "--all",
            "--json",
            "--skip-git-repo-check",
            "--",
            &sid,
            "-",
        ]);
    } else {
        cmd.arg("exec");
        if ephemeral {
            cmd.arg("--ephemeral");
        }
        cmd.args(["--json", "--skip-git-repo-check", "--sandbox", sandbox, "-"]);
    }
    Ok(cmd)
}
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn run_ai(
    window: tauri::WebviewWindow,
    root: String,
    id: String,
    directory: String,
    model: String,
    ag_model: Option<String>,
    ag_effort: Option<String>,
    ag_online: Option<bool>,
    ag_timeout_mins: Option<u32>,
    prompt: String,
    files: Option<Vec<String>>,
    write: bool,
    schema: Option<String>,
    resume: Option<String>,
) -> Result<String, String> {
    check_gate()?;
    if prompt.trim().is_empty() || prompt.len() > 120_000 {
        return Err("提示词为空或超过 120 KB".into());
    }
    let resume_id = validate_session_id(resume.as_deref())?;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut map = toolchain::lock_recover(&RUNNING);
        if map.contains_key(&id) {
            return Err("该任务已有 AI 正在执行".into());
        }
        map.insert(id.clone(), cancel_flag.clone());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _release = TaskGuard { key: id.clone() };
        let path = collab::ai_directory(&root, &id)?;
        if path != directory {
            return Err("工作区已改变，请重新预览".into());
        }
        collab::verify_files(Path::new(&path), files.as_deref().unwrap_or_default())?;
        if model.starts_with("agy:") {
            return ag_run(
                &window,
                &id,
                &model,
                ag_model.as_deref(),
                ag_effort.as_deref(),
                resolve_ag_online(ag_online),
                resolve_ag_timeout_mins(ag_timeout_mins),
                &path,
                write,
                &prompt,
                schema.as_deref(),
                resume_id.as_deref(),
                &cancel_flag,
            );
        }
        let codex = model == "codex";
        let (cmd, input) = if codex {
            let cmd = codex_command(&path, write, resume_id.as_deref(), schema.is_some())?;
            (cmd, prompt.into_bytes())
        } else {
            let name = model.strip_prefix("ollama:").ok_or("未知模型")?;
            if write || !models()?.iter().any(|m| m == name) {
                return Err("请选择本机已安装模型".into());
            }
            let mut cmd = api("generate");
            cmd.args([
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
            (
                cmd,
                json!({"model":name,"prompt":prompt,"stream":true})
                    .to_string()
                    .into_bytes(),
            )
        };
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("已取消".into());
        }
        check_gate()?;
        let win = window.clone();
        let win_err = window.clone();
        let task_id = id.clone();
        let task_id_err = id.clone();
        let model_prog = model.clone();
        let model_err = model.clone();
        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut last_err_emit = Instant::now() - Duration::from_secs(1);
        emit_start_progress(
            &window,
            &id,
            &model,
            None,
            None,
            write,
            &path,
            resume_id.as_deref(),
            None,
        );
        let out = execute_command_detail_with_timeout(
            cmd,
            input,
            &cancel_flag,
            None,
            move |line| {
                if codex {
                    emit_progress_line(&win, &task_id, &model_prog, true, line, &mut chars, &mut last_emit);
                } else if let Some(payload) = parse_ollama_progress(&task_id, line, &mut chars) {
                    let _ = win.emit("ai-progress", attach_progress_model(payload, &model_prog));
                }
            },
            move |err_line| {
                emit_stderr_line(&win_err, &task_id_err, &model_err, err_line, &mut last_err_emit);
            },
        )
        .map_err(|e| e.message)?;
        response(&out.stdout, &out.stderr, codex)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[test]
fn answers() {
    let events = br#"{"type":"item.completed","item":{"type":"command_execution","text":"ignore"}}
{"type":"item.completed","item":{"type":"agent_message","text":"done"}}"#;
    assert_eq!(response(events, b"", true).unwrap(), "done");
    assert_eq!(
        response(br#"{"response":"local"}"#, b"", false).unwrap(),
        "local"
    );
    assert!(response(b"{}", b"", true).is_err());
    let err = response(b"{}", b"model not found", false).unwrap_err();
    assert!(err.contains("model not found"), "got: {err}");
}
#[test]
fn cli_launch_help_only() {
    if !codex_bin().is_file() {
        return;
    }
    let mut cmd = Command::new(codex_bin());
    cmd.args([
        "exec",
        "--ephemeral",
        "--json",
        "--skip-git-repo-check",
        "--sandbox",
        "read-only",
        "--help",
    ]);
    let flag = AtomicBool::new(false);
    let out = execute(cmd, Vec::new(), &flag, |_| {}).unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("--sandbox"));
}
const AG_MODEL_CACHE_TTL: Duration = Duration::from_secs(300);
const PREFERRED_AG_MODELS: &[&str] = &[
    "gemini-pro-orchestrator-neon",
    "gemini-4-neon-medium",
    "gemini-4-neon-high",
    "gemini-4-carbon-medium",
    "gemini-4-hydrogen-medium",
    "gemini-4-hydrogen-high",
    "gemini-pro-orchestrator",
    "gemini-4-hydrogen-low",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct AgModelEntry {
    id: String,
    label: String,
}

#[derive(Clone, Debug)]
struct CachedAgModels {
    entries: Vec<AgModelEntry>,
    fetched_at: Instant,
}

static AG_MODEL_CACHE: LazyLock<Mutex<HashMap<String, CachedAgModels>>> =
    LazyLock::new(Default::default);

pub(crate) fn invalidate_ag_model_cache(slot: Option<u32>) {
    let mut cache = toolchain::lock_recover(&AG_MODEL_CACHE);
    match slot {
        Some(n) => {
            cache.remove(&format!("agy:{n}"));
        }
        None => cache.clear(),
    }
}

fn invalidate_ag_model_slot(slot: &str) {
    toolchain::lock_recover(&AG_MODEL_CACHE).remove(slot);
}

fn cached_ag_models(slot: &str) -> Option<Vec<AgModelEntry>> {
    let mut cache = toolchain::lock_recover(&AG_MODEL_CACHE);
    let entry = cache.get(slot)?;
    if entry.fetched_at.elapsed() <= AG_MODEL_CACHE_TTL && !entry.entries.is_empty() {
        return Some(entry.entries.clone());
    }
    cache.remove(slot);
    None
}

fn store_cached_ag_models(slot: &str, entries: &[AgModelEntry]) {
    if entries.is_empty() {
        return;
    }
    toolchain::lock_recover(&AG_MODEL_CACHE).insert(
        slot.to_string(),
        CachedAgModels {
            entries: entries.to_vec(),
            fetched_at: Instant::now(),
        },
    );
}

fn resolve_ag_online(ag_online: Option<bool>) -> bool {
    ag_online.unwrap_or(true)
}

fn resolve_ag_timeout_mins(raw: Option<u32>) -> Option<u32> {
    raw.filter(|&m| m > 0).map(|m| m.min(60))
}

fn ag_timeout_cli_spec(timeout_mins: Option<u32>) -> String {
    match timeout_mins {
        Some(m) => format!("{m}m"),
        None => "0".to_string(),
    }
}

fn ag_outer_timeout(timeout_mins: Option<u32>) -> Option<Duration> {
    timeout_mins.map(|m| Duration::from_secs(u64::from(m) * 60 + 60))
}

fn validate_ag_effort(effort: Option<&str>) -> Result<Option<String>, String> {
    let Some(value) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !matches!(value, "none" | "low" | "medium" | "high" | "xhigh" | "max") {
        return Err("无效的思考强度".into());
    }
    Ok(Some(value.to_string()))
}

fn is_polluted_ag_model(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed
        .chars()
        .next()
        .is_some_and(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("fetching available models")
        || lower.contains("agy_error")
        || lower.starts_with("error:")
        || lower.starts_with("warning:")
        || lower.starts_with("not signed in")
}

fn sanitize_requested_ag_model(selected: Option<&str>) -> Result<Option<String>, String> {
    let Some(trimmed) = selected.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if is_polluted_ag_model(trimmed) {
        return Ok(None);
    }
    if trimmed.starts_with('-') || trimmed.len() > 200 || trimmed.chars().any(char::is_control) {
        return Err("请填写有效的 Antigravity 模型名".into());
    }
    Ok(Some(trimmed.to_string()))
}

fn is_valid_ag_model_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && !id.ends_with(':')
        && id.len() <= 200
        && !id.chars().any(|c| c.is_whitespace() || c.is_control())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
}

fn split_ag_model_line(line: &str) -> Option<(String, String)> {
    let mut clean = line.trim();
    if let Some(rest) = clean
        .strip_prefix("- ")
        .or_else(|| clean.strip_prefix("* "))
        .or_else(|| clean.strip_prefix("• "))
    {
        clean = rest.trim();
    } else if let Some((num, rest)) = clean.split_once(". ") {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            clean = rest.trim();
        }
    } else if let Some((num, rest)) = clean.split_once(") ") {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            clean = rest.trim();
        }
    }
    clean = strip_spinner_prefix(clean);
    if clean.is_empty() || clean.starts_with('{') || clean.starts_with('[') {
        return None;
    }
    let lower = clean.to_ascii_lowercase();
    if lower.contains("fetching available models")
        || lower.starts_with("warning:")
        || lower.starts_with("error:")
        || lower.starts_with("agy_error")
        || lower.starts_with("usage:")
        || lower.starts_with("available models")
        || lower.starts_with("not signed in")
        || lower.starts_with("not logged in")
        || lower.starts_with("signed in as ")
        || lower.starts_with("---")
        || lower.starts_with("===")
    {
        return None;
    }
    let (id, label) = if let Some((left, right)) = clean.split_once('\t') {
        (left.trim(), right.trim())
    } else if let Some(idx) = clean.find("  ") {
        (clean[..idx].trim(), clean[idx..].trim())
    } else if let Some((left, right)) = clean.split_once(' ') {
        let l = left.trim();
        let r = right.trim();
        if !(l.contains('-') || l.contains('_') || l.contains('/') || l.contains('.')) {
            return None;
        }
        (l, r)
    } else {
        if !(clean.contains('-') || clean.contains('_') || clean.contains('/') || clean.contains('.')) {
            return None;
        }
        (clean, "")
    };
    if !is_valid_ag_model_id(id) {
        return None;
    }
    let id_lower = id.to_ascii_lowercase();
    if matches!(id_lower.as_str(), "id" | "model" | "name" | "error" | "warning") {
        return None;
    }
    Some((id.to_string(), label.to_string()))
}

fn parse_ag_models_output(raw: &str) -> Vec<AgModelEntry> {
    let clean = strip_ansi_sequences(raw);
    let mut out: Vec<AgModelEntry> = Vec::new();
    for line in clean.split(['\n', '\r']) {
        if let Some((id, label)) = split_ag_model_line(line) {
            if !out.iter().any(|e| e.id.eq_ignore_ascii_case(&id)) {
                out.push(AgModelEntry { id, label });
            }
        }
    }
    out
}

fn format_ag_models_output(entries: &[AgModelEntry]) -> String {
    entries
        .iter()
        .map(|e| {
            if e.label.is_empty() {
                e.id.clone()
            } else {
                format!("{}\t{}", e.id, e.label)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(16384)
        .collect()
}

fn resolve_catalog_match(requested: &str, entries: &[AgModelEntry]) -> Option<String> {
    let req = requested.trim();
    if req.is_empty() {
        return None;
    }
    if let Some(hit) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(req)) {
        return Some(hit.id.clone());
    }
    if let Some(hit) = entries
        .iter()
        .find(|e| !e.label.is_empty() && e.label.eq_ignore_ascii_case(req))
    {
        return Some(hit.id.clone());
    }
    if let Some((first, _)) = split_ag_model_line(req) {
        if let Some(hit) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(&first)) {
            return Some(hit.id.clone());
        }
    }
    None
}

fn split_ag_effort_suffix(model_id: &str) -> Option<(&str, &str)> {
    let (base, suffix) = model_id.rsplit_once('-')?;
    if base.is_empty() {
        return None;
    }
    match suffix.to_ascii_lowercase().as_str() {
        "none" | "low" | "medium" | "high" | "xhigh" | "max" => Some((base, suffix)),
        _ => None,
    }
}

fn reconcile_ag_model_and_effort(
    model: Option<&str>,
    effort: Option<&str>,
    catalog: Option<&[AgModelEntry]>,
) -> (Option<String>, Option<String>) {
    let Some(eff) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return (model.map(str::to_string), None);
    };
    let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, Some(eff.to_string()));
    };
    if m.to_ascii_lowercase().contains("orchestrator")
        || m.chars().any(|c| c.is_whitespace() || matches!(c, '(' | ')'))
    {
        return (Some(m.to_string()), None);
    }
    if let Some((base, embedded)) = split_ag_effort_suffix(m) {
        if embedded.eq_ignore_ascii_case(eff) {
            return (Some(m.to_string()), None);
        }
        if let Some(entries) = catalog {
            let candidate = format!("{base}-{}", eff.to_ascii_lowercase());
            if let Some(matched) = resolve_catalog_match(&candidate, entries) {
                return (Some(matched), None);
            }
            if let Some(base_id) = resolve_catalog_match(base, entries) {
                return (Some(base_id), Some(eff.to_string()));
            }
        }
        return (Some(m.to_string()), None);
    }
    (Some(m.to_string()), Some(eff.to_string()))
}

fn pick_preferred_ag_model(entries: &[AgModelEntry], exclude: Option<&str>) -> Option<String> {
    pick_preferred_ag_model_for_effort(entries, exclude, None)
}

fn pick_preferred_ag_model_for_effort(
    entries: &[AgModelEntry],
    exclude: Option<&str>,
    effort: Option<&str>,
) -> Option<String> {
    let eligible: Vec<&AgModelEntry> = entries
        .iter()
        .filter(|e| {
            exclude.map_or(true, |ex| {
                !e.id.eq_ignore_ascii_case(ex)
                    && (e.label.is_empty() || !e.label.eq_ignore_ascii_case(ex))
            })
        })
        .collect();
    if eligible.is_empty() {
        return None;
    }
    if let Some(eff) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        let eff_lower = eff.to_ascii_lowercase();
        for family in [
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
        ] {
            let suffixed = format!("{family}-{eff_lower}");
            if let Some(hit) = eligible.iter().find(|e| e.id.eq_ignore_ascii_case(&suffixed)) {
                return Some(hit.id.clone());
            }
            if let Some(hit) = eligible.iter().find(|e| e.id.eq_ignore_ascii_case(family)) {
                return Some(hit.id.clone());
            }
        }
    }
    for pref in PREFERRED_AG_MODELS {
        if let Some(hit) = eligible.iter().find(|e| e.id.eq_ignore_ascii_case(pref)) {
            return Some(hit.id.clone());
        }
    }
    for needle in ["neon", "orchestrator", "carbon", "hydrogen"] {
        if let Some(hit) = eligible
            .iter()
            .find(|e| e.id.to_ascii_lowercase().contains(needle))
        {
            return Some(hit.id.clone());
        }
    }
    Some(eligible[0].id.clone())
}

fn ag_selection(cmd: &mut Command, selected: Option<&str>, effort: Option<&str>) -> Result<(), String> {
    if let Some(name) = sanitize_requested_ag_model(selected)? {
        cmd.args(["--model", &name]);
    }
    if let Some(value) = validate_ag_effort(effort)? {
        cmd.args(["--effort", &value]);
    }
    Ok(())
}

pub(crate) const DOCKER_HOST_GATEWAY_ARG: &str =
    "--add-host=host.docker.internal:host-gateway";
const PROXY_URL_ENV_KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"];
const NO_PROXY_ENV_KEYS: [&str; 2] = ["NO_PROXY", "no_proxy"];

#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WindowsSystemProxy {
    http_proxy: Option<String>,
    https_proxy: Option<String>,
    no_proxy: Option<String>,
}

const HKEY_CURRENT_USER: isize = -2147483647_i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_DWORD: u32 = 4;
const MAX_REG_PROXY_BYTES: u32 = 16 * 1024;
const WINHTTP_ACCESS_TYPE_NAMED_PROXY: u32 = 3;
const INTERNET_SETTINGS_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

#[repr(C)]
struct WinHttpProxyInfo {
    access_type: u32,
    proxy: *mut u16,
    proxy_bypass: *mut u16,
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hkey: isize,
        sub_key: *const u16,
        options: u32,
        sam_desired: u32,
        phk_result: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: *const u32,
        lp_type: *mut u32,
        lp_data: *mut u8,
        lpcb_data: *mut u32,
    ) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpGetDefaultProxyConfiguration(proxy_info: *mut WinHttpProxyInfo) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

fn find_url_scheme_end(s: &str) -> Option<usize> {
    let idx = s.find("://")?;
    let scheme = &s[..idx];
    let mut bytes = scheme.bytes();
    let first = bytes.next()?;
    if first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        Some(idx)
    } else {
        None
    }
}

fn is_loopback_host(host: &str) -> bool {
    let bare = host.trim().trim_end_matches('.');
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(v4) = bare.parse::<std::net::Ipv4Addr>() {
        return v4.is_loopback() || v4.is_unspecified();
    }
    if let Ok(v6) = bare.parse::<std::net::Ipv6Addr>() {
        return v6.is_loopback()
            || v6.is_unspecified()
            || matches!(v6.segments(), [0, 0, 0, 0, 0, 0xffff, a, _] if (a >> 8) == 127 || a == 0);
    }
    false
}

/// Rewrites loopback proxy hosts (`127.0.0.1`, `localhost`, `[::1]`) to `host.docker.internal`
/// while preserving scheme, credentials, port, and path.
fn rewrite_docker_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let (scheme_prefix, rest) = match find_url_scheme_end(trimmed) {
        Some(idx) => (&trimmed[..idx + 3], &trimmed[idx + 3..]),
        None => ("", trimmed),
    };
    let (authority, suffix) = match rest.find(['/', '?', '#']) {
        Some(pos) => rest.split_at(pos),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Some(trimmed.to_string());
    }
    let (userinfo_prefix, hostport) = match authority.rsplit_once('@') {
        Some((user, hp)) => (&authority[..user.len() + 1], hp),
        None => ("", authority),
    };
    if hostport.is_empty() {
        return Some(trimmed.to_string());
    }
    if hostport.starts_with('[') {
        let Some(close) = hostport.find(']') else {
            return Some(trimmed.to_string());
        };
        let inner = &hostport[1..close];
        let after = &hostport[close + 1..];
        if (!after.is_empty() && !after.starts_with(':')) || !is_loopback_host(inner) {
            return Some(trimmed.to_string());
        }
        return Some(format!(
            "{scheme_prefix}{userinfo_prefix}host.docker.internal{after}{suffix}"
        ));
    }
    if hostport.parse::<std::net::Ipv6Addr>().is_ok() {
        if is_loopback_host(hostport) {
            return Some(format!(
                "{scheme_prefix}{userinfo_prefix}host.docker.internal{suffix}"
            ));
        }
        return Some(trimmed.to_string());
    }
    let (host, port_suffix) = match hostport.split_once(':') {
        Some((h, p)) if !p.contains(':') => (h, &hostport[h.len()..]),
        Some(_) => return Some(trimmed.to_string()),
        None => (hostport, ""),
    };
    if is_loopback_host(host) {
        Some(format!(
            "{scheme_prefix}{userinfo_prefix}host.docker.internal{port_suffix}{suffix}"
        ))
    } else {
        Some(trimmed.to_string())
    }
}

fn normalize_system_proxy_entry(raw: &str, default_scheme: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let with_scheme = if find_url_scheme_end(trimmed).is_some() {
        trimmed.to_string()
    } else {
        format!("{default_scheme}://{trimmed}")
    };
    rewrite_docker_proxy_url(&with_scheme)
}

fn split_proto_kv(token: &str) -> Option<(&str, &str)> {
    let (proto, target) = token.split_once('=')?;
    let proto = proto.trim();
    let target = target.trim();
    if proto.is_empty()
        || target.is_empty()
        || !proto.as_bytes()[0].is_ascii_alphabetic()
        || !proto.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    Some((proto, target))
}

fn parse_windows_proxy_override(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    let mut entries: Vec<String> = Vec::new();
    for part in text.split(|c: char| c == ';' || c == ',' || c.is_whitespace()) {
        let item = part.trim();
        if item.is_empty() || item.eq_ignore_ascii_case("<local>") {
            continue;
        }
        if !entries.iter().any(|existing| existing.eq_ignore_ascii_case(item)) {
            entries.push(item.to_string());
        }
    }
    if entries.is_empty() {
        None
    } else {
        Some(entries.join(","))
    }
}

fn parse_windows_system_proxy(
    proxy_server: &str,
    proxy_override: Option<&str>,
) -> Option<WindowsSystemProxy> {
    let server = proxy_server.trim();
    if server.is_empty() || server.chars().any(char::is_control) {
        return None;
    }
    let tokens: Vec<&str> = server
        .split(|c: char| c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }

    let mut http_proxy: Option<String> = None;
    let mut https_proxy: Option<String> = None;
    let mut socks_proxy: Option<String> = None;

    if tokens.iter().any(|t| split_proto_kv(t).is_some()) {
        for token in tokens {
            let Some((proto, target)) = split_proto_kv(token) else {
                continue;
            };
            match proto.to_ascii_lowercase().as_str() {
                "http" => {
                    if http_proxy.is_none() {
                        http_proxy = normalize_system_proxy_entry(target, "http");
                    }
                }
                "https" => {
                    if https_proxy.is_none() {
                        https_proxy = normalize_system_proxy_entry(target, "http");
                    }
                }
                "socks" | "socks5" => {
                    if socks_proxy.is_none() {
                        socks_proxy = normalize_system_proxy_entry(target, "socks5");
                    }
                }
                "socks4" => {
                    if socks_proxy.is_none() {
                        socks_proxy = normalize_system_proxy_entry(target, "socks4");
                    }
                }
                "socks5h" => {
                    if socks_proxy.is_none() {
                        socks_proxy = normalize_system_proxy_entry(target, "socks5h");
                    }
                }
                _ => {}
            }
        }
        if http_proxy.is_none() {
            http_proxy = socks_proxy.clone();
        }
        if https_proxy.is_none() {
            https_proxy = socks_proxy;
        }
    } else {
        let single = normalize_system_proxy_entry(server, "http")?;
        http_proxy = Some(single.clone());
        https_proxy = Some(single);
    }

    if http_proxy.is_none() && https_proxy.is_none() {
        return None;
    }

    Some(WindowsSystemProxy {
        http_proxy,
        https_proxy,
        no_proxy: parse_windows_proxy_override(proxy_override),
    })
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct RegKeyGuard(isize);
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

fn reg_query_dword(hkey: isize, name: &str) -> Option<u32> {
    let wname = to_wide_z(name);
    let mut val = 0u32;
    let mut ty = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            std::ptr::null(),
            &mut ty,
            (&mut val as *mut u32).cast::<u8>(),
            &mut size,
        )
    };
    if status == 0 && ty == REG_DWORD && size == 4 {
        Some(val)
    } else {
        None
    }
}

fn reg_query_string(hkey: isize, name: &str) -> Option<String> {
    let wname = to_wide_z(name);
    let mut ty = 0u32;
    let mut bytes = 0u32;
    let probe = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            std::ptr::null(),
            &mut ty,
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if probe != 0
        || !matches!(ty, REG_SZ | REG_EXPAND_SZ)
        || bytes == 0
        || bytes > MAX_REG_PROXY_BYTES
    {
        return None;
    }
    let u16_len = (bytes as usize + 1) / 2 + 1;
    let mut buf = vec![0u16; u16_len];
    let mut actual_bytes = (buf.len() * 2) as u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr().cast::<u8>(),
            &mut actual_bytes,
        )
    };
    if status != 0 || !matches!(ty, REG_SZ | REG_EXPAND_SZ) {
        return None;
    }
    let units = (actual_bytes as usize / 2).min(buf.len());
    let end = buf[..units].iter().position(|&c| c == 0).unwrap_or(units);
    String::from_utf16(&buf[..end]).ok()
}

fn read_internet_settings_proxy_raw() -> Option<(String, Option<String>)> {
    let subkey = to_wide_z(INTERNET_SETTINGS_SUBKEY);
    let mut hkey: isize = 0;
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status != 0 || hkey == 0 {
        return None;
    }
    let _guard = RegKeyGuard(hkey);
    if reg_query_dword(hkey, "ProxyEnable").unwrap_or(0) == 0 {
        return None;
    }
    let server = reg_query_string(hkey, "ProxyServer")?;
    if server.trim().is_empty() {
        return None;
    }
    let override_list = reg_query_string(hkey, "ProxyOverride");
    Some((server, override_list))
}

struct WinHttpInfoGuard(WinHttpProxyInfo);
impl Drop for WinHttpInfoGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.proxy.is_null() {
                GlobalFree(self.0.proxy.cast::<std::ffi::c_void>());
                self.0.proxy = std::ptr::null_mut();
            }
            if !self.0.proxy_bypass.is_null() {
                GlobalFree(self.0.proxy_bypass.cast::<std::ffi::c_void>());
                self.0.proxy_bypass = std::ptr::null_mut();
            }
        }
    }
}

unsafe fn wide_ptr_to_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < 8192 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16(std::slice::from_raw_parts(ptr, len)).ok()
}

fn read_winhttp_proxy_raw() -> Option<(String, Option<String>)> {
    let mut guard = WinHttpInfoGuard(WinHttpProxyInfo {
        access_type: 0,
        proxy: std::ptr::null_mut(),
        proxy_bypass: std::ptr::null_mut(),
    });
    let ok = unsafe { WinHttpGetDefaultProxyConfiguration(&mut guard.0) };
    if ok == 0 || guard.0.access_type != WINHTTP_ACCESS_TYPE_NAMED_PROXY {
        return None;
    }
    let proxy = unsafe { wide_ptr_to_string(guard.0.proxy) }?;
    if proxy.trim().is_empty() {
        return None;
    }
    let bypass = unsafe { wide_ptr_to_string(guard.0.proxy_bypass) };
    Some((proxy, bypass))
}

fn read_windows_system_proxy() -> Option<WindowsSystemProxy> {
    if let Some((server, override_list)) = read_internet_settings_proxy_raw() {
        if let Some(parsed) = parse_windows_system_proxy(&server, override_list.as_deref()) {
            return Some(parsed);
        }
    }
    let (server, bypass) = read_winhttp_proxy_raw()?;
    parse_windows_system_proxy(&server, bypass.as_deref())
}

fn collect_docker_proxy_envs<E, S>(env_get: E, system_proxy_get: S) -> Vec<(&'static str, String)>
where
    E: Fn(&str) -> Option<String>,
    S: FnOnce() -> Option<WindowsSystemProxy>,
{
    let mut url_envs: Vec<(&'static str, String)> = Vec::new();
    for key in PROXY_URL_ENV_KEYS {
        if let Some(raw) = env_get(key) {
            if let Some(rewritten) = rewrite_docker_proxy_url(&raw) {
                url_envs.push((key, rewritten));
            }
        }
    }

    let mut no_proxy_envs: Vec<(&'static str, String)> = Vec::new();
    for key in NO_PROXY_ENV_KEYS {
        if let Some(raw) = env_get(key) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !trimmed.chars().any(char::is_control) {
                no_proxy_envs.push((key, trimmed.to_string()));
            }
        }
    }

    if !url_envs.is_empty() {
        url_envs.extend(no_proxy_envs);
        return url_envs;
    }

    if let Some(sys) = system_proxy_get() {
        let mut out = Vec::new();
        if let Some(http) = sys.http_proxy {
            out.push(("HTTP_PROXY", http.clone()));
            out.push(("http_proxy", http));
        }
        if let Some(https) = sys.https_proxy {
            out.push(("HTTPS_PROXY", https.clone()));
            out.push(("https_proxy", https));
        }
        if !no_proxy_envs.is_empty() {
            out.extend(no_proxy_envs);
        } else if let Some(np) = sys.no_proxy {
            out.push(("NO_PROXY", np.clone()));
            out.push(("no_proxy", np));
        }
        return out;
    }

    no_proxy_envs
}

/// Appends rewritten proxy `-e KEY=VALUE` arguments (falling back to Windows system proxy when env vars are empty).
pub(crate) fn append_docker_proxy_envs(cmd: &mut Command) {
    let pairs = collect_docker_proxy_envs(|key| env::var(key).ok(), read_windows_system_proxy);
    for (key, value) in pairs {
        cmd.arg("-e").arg(format!("{key}={value}"));
    }
}

/// Appends `--add-host=host.docker.internal:host-gateway` and proxy environment variables for networked `docker run` commands.
pub(crate) fn append_docker_network_proxy_args(cmd: &mut Command) {
    cmd.arg(DOCKER_HOST_GATEWAY_ARG);
    append_docker_proxy_envs(cmd);
}

fn ag_models_docker_command_with_tag(n: u32) -> (Command, String) {
    let seq = TAG_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let cname = format!("aihub-agy-models-{n}-{pid}-{seq}");
    let label = format!("local.aihub.models={pid}-{seq}");
    let mut cmd = docker();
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
    ])
    .arg(&label)
    .arg("--name")
    .arg(cname)
    .arg("--volume")
    .arg(format!("aihub-agy-home-{n}:/home/coach"))
    .args([
        "-e",
        "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        "-e",
        "NO_COLOR=1",
    ]);
    append_docker_network_proxy_args(&mut cmd);
    cmd.args([IMAGE, "models"]);
    (cmd, label)
}

#[cfg(test)]
fn ag_models_docker_command(n: u32) -> Command {
    ag_models_docker_command_with_tag(n).0
}

fn ag_models_command(model: &str) -> Result<(Command, Option<String>), String> {
    if model == "agy:local" {
        let bin = agy_bin();
        if !bin.is_file() {
            return Err("未找到本机 Antigravity CLI (agy)".into());
        }
        let mut cmd = Command::new(bin);
        cmd.arg("models").env("NO_COLOR", "1");
        return Ok((cmd, None));
    }
    let n = model
        .strip_prefix("agy:")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|n| (1..=8).contains(n))
        .ok_or("环境编号无效")?;
    if !ag_slots()?.contains(&n) {
        return Err("找不到该 Docker 环境".into());
    }
    let (cmd, label) = ag_models_docker_command_with_tag(n);
    Ok((cmd, Some(label)))
}

fn is_ag_auth_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "not signed in",
        "not logged in",
        "login required",
        "unauthenticated",
        "unauthorized",
        "please run agy login",
        "security verification",
        "verify your identity",
        "captcha",
        "mfa_required",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn is_ag_network_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "could not resolve",
        "no such host",
        "network is unreachable",
        "connection refused",
        "dial tcp",
        "temporary failure in name resolution",
        "timed out",
        "timeout",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn is_ag_session_not_found(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.contains("conversation") && lower.contains("not found"))
        || (lower.contains("session") && lower.contains("not found"))
}

fn is_ag_effort_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("conflicts with --effort")
        || lower.contains("--effort is not supported")
        || lower.contains("unsupported effort")
        || lower.contains("invalid effort")
}

fn is_ag_model_error(text: &str) -> bool {
    if is_ag_auth_error(text) || is_ag_session_not_found(text) || is_ag_effort_error(text) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    [
        "plan model not specified",
        "must specify a valid model",
        "invalid model selection",
        "invalid model",
        "model not found",
        "model is not available",
        "unknown model",
        "no model specified",
        "unsupported model",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn fetch_and_cache_ag_models_with_timeout(
    model: &str,
    cancel_flag: &AtomicBool,
    timeout: Duration,
) -> Result<Vec<AgModelEntry>, String> {
    let (cmd, tag) = ag_models_command(model)?;
    let _tag_guard = tag.clone().map(ContainerTagGuard::register);
    match execute_command_detail_with_timeout(
        cmd,
        vec![],
        cancel_flag,
        Some(timeout),
        |_| {},
        |_| {},
    ) {
        Ok(out) => {
            let stdout_text = String::from_utf8_lossy(&out.stdout);
            let entries = parse_ag_models_output(&stdout_text);
            if entries.is_empty() {
                let stderr_text = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{stdout_text}\n{stderr_text}");
                if is_ag_auth_error(&combined) {
                    return Err("该环境尚未登录 Antigravity，请先在账号页登录".into());
                }
                if let Some(hint) = stderr_hint(&out.stderr) {
                    return Err(format!("未能读取可用模型列表：{hint}"));
                }
                return Err("未能读取可用模型列表，请检查登录状态与网络连接".into());
            }
            store_cached_ag_models(model, &entries);
            Ok(entries)
        }
        Err(exec_err) => {
            if let Some(label) = tag {
                stop_container(&label);
            }
            let docker_msg = docker_error(&exec_err.stderr, "");
            if !docker_msg.is_empty() {
                return Err(docker_msg);
            }
            let detail = ag_failure_detail(&exec_err.stdout, &exec_err.stderr, &exec_err.message);
            let combined = format!(
                "{detail}\n{}\n{}",
                String::from_utf8_lossy(&exec_err.stdout),
                String::from_utf8_lossy(&exec_err.stderr)
            );
            if is_ag_auth_error(&combined) {
                return Err(format!("该环境尚未登录 Antigravity，请先在账号页登录（{detail}）"));
            }
            if is_ag_network_error(&combined) {
                return Err(format!("读取可用模型失败，请检查网络连接或代理设置（{detail}）"));
            }
            Err(detail)
        }
    }
}

fn fetch_and_cache_ag_models(
    model: &str,
    cancel_flag: &AtomicBool,
) -> Result<Vec<AgModelEntry>, String> {
    fetch_and_cache_ag_models_with_timeout(model, cancel_flag, Duration::from_secs(45))
}

pub(crate) fn should_warmup_after_slot_exit(login: bool, ok: bool) -> bool {
    login && ok
}

fn run_login_warmup_with<G, F, I>(
    n: u32,
    gate_check: G,
    fetcher: F,
    invalidate_cache: I,
) -> Value
where
    G: Fn() -> Result<(), String>,
    F: FnOnce(&str) -> Result<Vec<AgModelEntry>, String>,
    I: FnOnce(u32),
{
    let slot = format!("agy:{n}");
    if !(1..=8).contains(&n) {
        return json!({
            "n": n,
            "slot": slot,
            "ok": false,
            "error": "环境编号无效"
        });
    }
    if let Err(err) = gate_check() {
        return json!({
            "n": n,
            "slot": slot,
            "ok": false,
            "blocked": true,
            "error": err
        });
    }
    match fetcher(&slot) {
        Ok(entries) => {
            if let Err(err) = gate_check() {
                invalidate_cache(n);
                return json!({
                    "n": n,
                    "slot": slot,
                    "ok": false,
                    "blocked": true,
                    "error": err
                });
            }
            let models = format_ag_models_output(&entries);
            json!({
                "n": n,
                "slot": slot,
                "ok": true,
                "count": entries.len(),
                "models": models
            })
        }
        Err(err) => json!({
            "n": n,
            "slot": slot,
            "ok": false,
            "error": redact_proxy_credentials(&err)
        }),
    }
}

/// Warms up the Antigravity model cache in the background after `ag_sign` succeeds while honoring `check_gate`.
pub(crate) fn warmup_ag_models_after_login(window: &tauri::WebviewWindow, n: u32) {
    let payload = run_login_warmup_with(
        n,
        check_gate,
        |slot| {
            let cancel = AtomicBool::new(false);
            fetch_and_cache_ag_models_with_timeout(slot, &cancel, Duration::from_secs(35))
        },
        |slot_num| invalidate_ag_model_cache(Some(slot_num)),
    );
    let _ = window.emit("ag-models-warmed", payload);
}

#[tauri::command]
pub async fn ag_models(model: String) -> Result<String, String> {
    check_gate()?;
    tauri::async_runtime::spawn_blocking(move || {
        let entries = fetch_and_cache_ag_models(&model, &AtomicBool::new(false))?;
        Ok(format_ag_models_output(&entries))
    })
    .await
    .map_err(|e| e.to_string())?
}

const ENV_CHECK_FAST_TIMEOUT: Duration = Duration::from_secs(10);
const ENV_CHECK_AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const ENV_CHECK_MODELS_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckStatus {
    Green,
    Yellow,
    Red,
}

impl CheckStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Red => "red",
        }
    }

    fn text_zh(self) -> &'static str {
        match self {
            Self::Green => "正常",
            Self::Yellow => "注意",
            Self::Red => "异常",
        }
    }
}

#[derive(Clone, Debug)]
struct EnvCheckItem {
    id: &'static str,
    label: &'static str,
    status: CheckStatus,
    summary: String,
    detail: String,
    hint: String,
    duration_ms: u64,
    models_raw: Option<String>,
    models_count: Option<usize>,
}

impl EnvCheckItem {
    fn make(
        id: &'static str,
        label: &'static str,
        status: CheckStatus,
        summary: impl Into<String>,
        detail: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            id,
            label,
            status,
            summary: summary.into(),
            detail: detail.into(),
            hint: hint.into(),
            duration_ms: 0,
            models_raw: None,
            models_count: None,
        }
    }

    fn to_json(&self) -> Value {
        let mut obj = json!({
            "id": self.id,
            "label": self.label,
            "status": self.status.as_str(),
            "statusText": self.status.text_zh(),
            "summary": self.summary,
            "detail": self.detail,
            "hint": self.hint,
            "durationMs": self.duration_ms,
        });
        if let Some(ref raw) = self.models_raw {
            obj["models"] = json!(raw);
        }
        if let Some(count) = self.models_count {
            obj["modelsCount"] = json!(count);
        }
        obj
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EnvCheckTarget {
    Docker(u32),
    Local,
    Invalid(String),
}

impl EnvCheckTarget {
    fn slot_key(&self) -> String {
        match self {
            Self::Docker(n) => format!("agy:{n}"),
            Self::Local => "agy:local".to_string(),
            Self::Invalid(raw) => raw.clone(),
        }
    }

    fn slot_num(&self) -> Option<u32> {
        match self {
            Self::Docker(n) => Some(*n),
            Self::Local | Self::Invalid(_) => None,
        }
    }

    fn is_docker(&self) -> bool {
        matches!(self, Self::Docker(_))
    }
}

fn parse_explicit_env_check_slot(slot: Option<&str>) -> Option<EnvCheckTarget> {
    let trimmed = slot?.trim();
    if trimmed.is_empty() || trimmed == "codex" || trimmed.starts_with("ollama:") {
        return None;
    }
    if trimmed == "agy:local" {
        return Some(EnvCheckTarget::Local);
    }
    if let Some(rest) = trimmed.strip_prefix("agy:") {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=8).contains(&n) {
                return Some(EnvCheckTarget::Docker(n));
            }
        }
    }
    Some(EnvCheckTarget::Invalid(trimmed.to_string()))
}

fn resolve_env_check_target_with<S, L>(
    slot: Option<&str>,
    slots_fn: S,
    local_exists: L,
) -> EnvCheckTarget
where
    S: FnOnce() -> Result<Vec<u32>, String>,
    L: FnOnce() -> bool,
{
    if let Some(explicit) = parse_explicit_env_check_slot(slot) {
        return explicit;
    }
    if let Ok(list) = slots_fn() {
        if let Some(&first) = list.first() {
            return EnvCheckTarget::Docker(first);
        }
    }
    if local_exists() {
        return EnvCheckTarget::Local;
    }
    EnvCheckTarget::Docker(1)
}

fn run_probe_command(
    cmd: Command,
    label: Option<String>,
    timeout: Duration,
) -> Result<ExecOutput, ExecError> {
    let _tag_guard = label.clone().map(ContainerTagGuard::register);
    let cancel = AtomicBool::new(false);
    let res = execute_command_detail_with_timeout(
        cmd,
        vec![],
        &cancel,
        Some(timeout),
        |_| {},
        |_| {},
    );
    if res.is_err() {
        if let Some(ref tag) = label {
            stop_container(tag);
        }
    }
    res
}

fn is_docker_conn_or_pipe_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("docker desktop")
        || lower.contains("linux 引擎")
        || lower.contains("pipe/dockerdesktoplinuxengine")
        || lower.contains("cannot connect")
        || lower.contains("failed to connect")
        || lower.contains("没有权限访问 docker")
        || lower.contains("docker 不可用")
}

fn is_missing_image_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("no such image")
        || lower.contains("unable to find image")
        || lower.contains("pull access denied")
        || lower.contains("manifest unknown")
}

fn evaluate_docker_engine_probe(res: Result<ExecOutput, ExecError>) -> EnvCheckItem {
    match res {
        Ok(out) => {
            let raw = String::from_utf8_lossy(&out.stdout);
            let trimmed = raw.trim();
            let (os, ver) = trimmed
                .split_once('|')
                .map(|(a, b)| (a.trim(), b.trim()))
                .unwrap_or((trimmed, ""));
            if os.eq_ignore_ascii_case("linux") {
                let summary = if ver.is_empty() {
                    "Linux 引擎运行中".to_string()
                } else {
                    format!("Linux 引擎运行中 (Docker {ver})")
                };
                EnvCheckItem::make(
                    "docker_engine",
                    "Docker Desktop Linux 引擎",
                    CheckStatus::Green,
                    summary,
                    "Server.Os = linux",
                    "",
                )
            } else {
                let shown_os = if os.is_empty() { "unknown" } else { os };
                EnvCheckItem::make(
                    "docker_engine",
                    "Docker Desktop Linux 引擎",
                    CheckStatus::Red,
                    format!("当前为 {shown_os} 容器引擎，需切换至 Linux 模式"),
                    format!("Server.Os = {shown_os}"),
                    "右键 Docker Desktop 托盘图标 → Switch to Linux containers",
                )
            }
        }
        Err(exec_err) => {
            let conn = docker_error(&exec_err.stderr, "");
            let detail = if !conn.is_empty() {
                conn
            } else {
                ag_failure_detail(&exec_err.stdout, &exec_err.stderr, &exec_err.message)
            };
            EnvCheckItem::make(
                "docker_engine",
                "Docker Desktop Linux 引擎",
                CheckStatus::Red,
                "Docker Desktop Linux 引擎未就绪",
                redact_proxy_credentials(&detail),
                "请确认 Docker Desktop 已启动并切换到 Linux 容器，且与 AIHub 使用同一 Windows 用户",
            )
        }
    }
}

fn check_docker_engine() -> EnvCheckItem {
    let started = Instant::now();
    let mut cmd = docker();
    cmd.args(["version", "--format", "{{.Server.Os}}|{{.Server.Version}}"]);
    let mut item = evaluate_docker_engine_probe(run_probe_command(cmd, None, ENV_CHECK_FAST_TIMEOUT));
    item.duration_ms = started.elapsed().as_millis() as u64;
    item
}

fn parse_docker_image_tags(stdout: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.ends_with(":<none>"))
        .map(str::to_string)
        .collect()
}

fn evaluate_docker_image_probe(
    inspect_res: Result<ExecOutput, ExecError>,
    existing_tags: Vec<String>,
) -> EnvCheckItem {
    match inspect_res {
        Ok(out) => {
            let raw = String::from_utf8_lossy(&out.stdout);
            let trimmed = raw.trim();
            let (id_part, created_part) = trimmed
                .split_once('|')
                .map(|(a, b)| (a.trim(), b.trim()))
                .unwrap_or((trimmed, ""));
            let short_id: String = id_part
                .strip_prefix("sha256:")
                .unwrap_or(id_part)
                .chars()
                .take(12)
                .collect();
            let mut parts = Vec::new();
            if !short_id.is_empty() {
                parts.push(format!("ID {short_id}"));
            }
            if !created_part.is_empty() {
                let ts: String = created_part.chars().take(19).collect();
                parts.push(format!("创建时间 {ts}"));
            }
            EnvCheckItem::make(
                "docker_image",
                "镜像版本 (aihub-agy:017)",
                CheckStatus::Green,
                format!("已就绪 ({IMAGE})"),
                if parts.is_empty() {
                    format!("已安装 {IMAGE}")
                } else {
                    parts.join(" · ")
                },
                "",
            )
        }
        Err(exec_err) => {
            let conn = docker_error(&exec_err.stderr, "");
            if !conn.is_empty() {
                return EnvCheckItem::make(
                    "docker_image",
                    "镜像版本 (aihub-agy:017)",
                    CheckStatus::Red,
                    "Docker 未就绪，无法校验镜像",
                    redact_proxy_credentials(&conn),
                    "请先启动 Docker Desktop Linux 引擎",
                );
            }
            let older: Vec<String> = existing_tags
                .into_iter()
                .filter(|t| t != IMAGE)
                .collect();
            if !older.is_empty() {
                EnvCheckItem::make(
                    "docker_image",
                    "镜像版本 (aihub-agy:017)",
                    CheckStatus::Red,
                    format!("镜像过期：缺少 {IMAGE}"),
                    format!("当前仅有旧镜像：{}", older.join(", ")),
                    format!("请在主界面「多开 → 准备镜像」重建 {IMAGE}"),
                )
            } else {
                let detail = ag_failure_detail(&exec_err.stdout, &exec_err.stderr, &exec_err.message);
                EnvCheckItem::make(
                    "docker_image",
                    "镜像版本 (aihub-agy:017)",
                    CheckStatus::Red,
                    format!("未安装镜像 {IMAGE}"),
                    redact_proxy_credentials(&detail),
                    format!("请在主界面「多开 → 准备镜像」构建 {IMAGE}"),
                )
            }
        }
    }
}

fn check_docker_image() -> EnvCheckItem {
    let started = Instant::now();
    let mut inspect_cmd = docker();
    inspect_cmd.args(["image", "inspect", "--format", "{{.Id}}|{{.Created}}", IMAGE]);
    let inspect_res = run_probe_command(inspect_cmd, None, ENV_CHECK_FAST_TIMEOUT);
    let existing_tags = match &inspect_res {
        Err(exec_err) if docker_error(&exec_err.stderr, "").is_empty() => {
            let mut ls_cmd = docker();
            ls_cmd.args([
                "image",
                "ls",
                "--format",
                "{{.Repository}}:{{.Tag}}",
                "aihub-agy",
            ]);
            run_probe_command(ls_cmd, None, ENV_CHECK_FAST_TIMEOUT)
                .map(|o| parse_docker_image_tags(&o.stdout))
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let mut item = evaluate_docker_image_probe(inspect_res, existing_tags);
    item.duration_ms = started.elapsed().as_millis() as u64;
    item
}

fn extract_signed_in_email(text: &str) -> Option<String> {
    for raw_line in text.lines() {
        let clean = strip_ansi_sequences(raw_line);
        let trimmed = clean.trim();
        if let Some((_, rest)) = trimmed.split_once("Signed in as ") {
            if let Some(addr) = rest
                .split_whitespace()
                .next()
                .map(|v| v.trim_matches(|c| matches!(c, '<' | '>' | ',' | ';')))
                .filter(|v| v.contains('@'))
            {
                return Some(addr.to_string());
            }
        }
    }
    None
}

fn needs_ag_security_verification(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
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
    .any(|k| lower.contains(k))
}

fn parse_ag_login_status_output(
    stdout: &[u8],
    stderr: &[u8],
    success: bool,
    fallback_msg: &str,
    slot_label: &str,
) -> EnvCheckItem {
    let out_text = strip_ansi_sequences(&String::from_utf8_lossy(stdout));
    let err_text = strip_ansi_sequences(&String::from_utf8_lossy(stderr));
    let combined = format!("{out_text}\n{err_text}");
    let email = extract_signed_in_email(&combined);

    if needs_ag_security_verification(&combined) {
        let detail = ag_failure_detail(stdout, stderr, fallback_msg);
        return EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Red,
            format!("{slot_label} 需要安全验证"),
            detail,
            "请在账号安全中心或对应环境重新核实登录身份",
        );
    }

    if success {
        if let Some(addr) = email {
            return EnvCheckItem::make(
                "slot_auth",
                "所选槽位登录态",
                CheckStatus::Green,
                format!("{slot_label} 已登录 ({addr})"),
                format!("Signed in as {addr}"),
                "",
            );
        }
        let lower = combined.to_ascii_lowercase();
        if lower.contains("not signed in") || lower.contains("not logged in") {
            return EnvCheckItem::make(
                "slot_auth",
                "所选槽位登录态",
                CheckStatus::Red,
                format!("{slot_label} 尚未登录"),
                clip_single_line(&combined, 180),
                "请在主界面「多开」选择该环境点击「手动登录」",
            );
        }
        return EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Green,
            format!("{slot_label} 登录态有效"),
            "agy login --status 检查通过",
            "",
        );
    }

    let conn = docker_error(stderr, "");
    if !conn.is_empty() {
        return EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Red,
            "Docker 未就绪，无法检测槽位登录态",
            redact_proxy_credentials(&conn),
            "请先启动 Docker Desktop Linux 引擎",
        );
    }

    if is_missing_image_text(&combined) {
        return EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Red,
            format!("缺少镜像 {IMAGE}，无法检测 {slot_label} 登录态"),
            ag_failure_detail(stdout, stderr, fallback_msg),
            format!("请在主界面「多开 → 准备镜像」构建 {IMAGE}"),
        );
    }

    let detail = ag_failure_detail(stdout, stderr, fallback_msg);
    if is_ag_auth_error(&combined) || combined.to_ascii_lowercase().contains("not signed in") {
        return EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Red,
            format!("{slot_label} 未登录或凭据已失效"),
            detail,
            "请在主界面「多开」选择该环境点击「手动登录」",
        );
    }

    EnvCheckItem::make(
        "slot_auth",
        "所选槽位登录态",
        CheckStatus::Red,
        format!("{slot_label} 登录状态异常"),
        detail,
        "请检查该环境终端与登录态",
    )
}

fn check_docker_volume_exists(n: u32) -> Result<bool, String> {
    let mut cmd = docker();
    cmd.args([
        "volume",
        "inspect",
        "--format",
        "{{.Name}}",
        &format!("aihub-agy-home-{n}"),
    ]);
    match run_probe_command(cmd, None, ENV_CHECK_FAST_TIMEOUT) {
        Ok(out) => Ok(String::from_utf8_lossy(&out.stdout).trim() == format!("aihub-agy-home-{n}")),
        Err(exec_err) => {
            let conn = docker_error(&exec_err.stderr, "");
            if !conn.is_empty() {
                return Err(conn);
            }
            let lower = String::from_utf8_lossy(&exec_err.stderr).to_ascii_lowercase();
            if lower.contains("no such volume") || lower.contains("not found") {
                return Ok(false);
            }
            Err(ag_failure_detail(
                &exec_err.stdout,
                &exec_err.stderr,
                &exec_err.message,
            ))
        }
    }
}

fn slot_auth_docker_command(n: u32, existing: &ExistingTerminal) -> (Command, Option<String>) {
    let mut cmd = docker();
    let path_env =
        "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
    if let ExistingTerminal::Running(id) = existing {
        cmd.args(["exec", "-e", path_env, "-e", "NO_COLOR=1"]);
        append_docker_proxy_envs(&mut cmd);
        cmd.args([id, "agy", "login", "--status"]);
        (cmd, None)
    } else {
        let seq = TAG_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let cname = format!("aihub-agy-check-auth-{n}-{pid}-{seq}");
        let label = format!("local.aihub.check=auth-{pid}-{seq}");
        cmd.args([
            "run",
            "--rm",
            "--pull=never",
            "--init",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--memory=1g",
            "--cpus=1",
            "--pids-limit=128",
            "--label",
        ])
        .arg(&label)
        .arg("--name")
        .arg(cname)
        .arg("--volume")
        .arg(format!("aihub-agy-home-{n}:/home/coach"))
        .args(["-e", path_env, "-e", "NO_COLOR=1"]);
        append_docker_network_proxy_args(&mut cmd);
        cmd.args([IMAGE, "login", "--status"]);
        (cmd, Some(label))
    }
}

fn check_slot_auth(target: &EnvCheckTarget, gate_err: Option<&str>) -> EnvCheckItem {
    let started = Instant::now();
    let finish = |mut item: EnvCheckItem| {
        item.duration_ms = started.elapsed().as_millis() as u64;
        item
    };
    if let Some(err) = gate_err {
        return finish(EnvCheckItem::make(
            "slot_auth",
            "所选槽位登录态",
            CheckStatus::Red,
            "账号安全中心已暂停，跳过登录态检查",
            err,
            "请先在账号安全中心核实并恢复",
        ));
    }
    let slot_label = target.slot_key();
    let (cmd, label) = match target {
        EnvCheckTarget::Invalid(raw) => {
            return finish(EnvCheckItem::make(
                "slot_auth",
                "所选槽位登录态",
                CheckStatus::Red,
                "所选槽位无效",
                format!("无法识别环境标识：{raw}"),
                "请选择 agy:1..8 或 agy:local",
            ));
        }
        EnvCheckTarget::Local => {
            let bin = agy_bin();
            if !bin.is_file() {
                return finish(EnvCheckItem::make(
                    "slot_auth",
                    "所选槽位登录态",
                    CheckStatus::Red,
                    "未找到本机 Antigravity CLI (agy)",
                    bin.display().to_string(),
                    "请先安装本机 agy CLI 或改选 Docker 槽位",
                ));
            }
            let mut c = Command::new(bin);
            c.args(["login", "--status"]).env("NO_COLOR", "1");
            (c, None)
        }
        EnvCheckTarget::Docker(n) => {
            match check_docker_volume_exists(*n) {
                Ok(true) => {}
                Ok(false) => {
                    return finish(EnvCheckItem::make(
                        "slot_auth",
                        "所选槽位登录态",
                        CheckStatus::Red,
                        format!("环境 {n} 尚未初始化账号卷"),
                        format!("未发现 Docker 卷 aihub-agy-home-{n}"),
                        format!("请在主界面「多开」选择环境 {n} 点击「手动登录」"),
                    ));
                }
                Err(err) => {
                    return finish(EnvCheckItem::make(
                        "slot_auth",
                        "所选槽位登录态",
                        CheckStatus::Red,
                        "无法确认槽位账号卷",
                        redact_proxy_credentials(&err),
                        "请检查 Docker Desktop Linux 引擎是否启动",
                    ));
                }
            }
            let existing = existing_terminal(*n).unwrap_or(ExistingTerminal::None);
            slot_auth_docker_command(*n, &existing)
        }
    };
    let item = match run_probe_command(cmd, label, ENV_CHECK_AUTH_TIMEOUT) {
        Ok(out) => parse_ag_login_status_output(&out.stdout, &out.stderr, true, "", &slot_label),
        Err(exec_err) => parse_ag_login_status_output(
            &exec_err.stdout,
            &exec_err.stderr,
            false,
            &exec_err.message,
            &slot_label,
        ),
    };
    finish(item)
}

fn check_ag_models_connectivity(target: &EnvCheckTarget, gate_err: Option<&str>) -> EnvCheckItem {
    let started = Instant::now();
    let finish = |mut item: EnvCheckItem| {
        item.duration_ms = started.elapsed().as_millis() as u64;
        item
    };
    if let Some(err) = gate_err {
        return finish(EnvCheckItem::make(
            "ag_models",
            "agy models 连通性",
            CheckStatus::Red,
            "账号安全中心已暂停，跳过连通性检查",
            err,
            "请先在账号安全中心核实并恢复",
        ));
    }
    if let EnvCheckTarget::Invalid(raw) = target {
        return finish(EnvCheckItem::make(
            "ag_models",
            "agy models 连通性",
            CheckStatus::Red,
            "所选槽位无效",
            format!("无法识别环境标识：{raw}"),
            "请选择 agy:1..8 或 agy:local",
        ));
    }
    if let EnvCheckTarget::Docker(n) = target {
        match check_docker_volume_exists(*n) {
            Ok(true) => {}
            Ok(false) => {
                return finish(EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    format!("环境 {n} 未初始化，无法检测 agy models"),
                    format!("未发现 Docker 卷 aihub-agy-home-{n}"),
                    format!("请先在主界面「多开」对环境 {n} 执行手动登录"),
                ));
            }
            Err(err) => {
                return finish(EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    "Docker 未就绪，无法检测 agy models",
                    redact_proxy_credentials(&err),
                    "请先启动 Docker Desktop Linux 引擎",
                ));
            }
        }
    }
    let slot_key = target.slot_key();
    let cancel = AtomicBool::new(false);
    match fetch_and_cache_ag_models_with_timeout(&slot_key, &cancel, ENV_CHECK_MODELS_TIMEOUT) {
        Ok(entries) => {
            let formatted = format_ag_models_output(&entries);
            let preview: Vec<&str> = entries.iter().take(3).map(|e| e.id.as_str()).collect();
            let mut item = EnvCheckItem::make(
                "ag_models",
                "agy models 连通性",
                CheckStatus::Green,
                format!("连通正常 · {} 个可用模型", entries.len()),
                format!("可用示例：{}", preview.join(", ")),
                "",
            );
            item.models_raw = Some(formatted);
            item.models_count = Some(entries.len());
            finish(item)
        }
        Err(err) => {
            let safe_err = redact_proxy_credentials(&err);
            let item = if is_missing_image_text(&safe_err) {
                EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    format!("缺少镜像 {IMAGE}，无法检测 agy models"),
                    safe_err,
                    format!("请在主界面「多开 → 准备镜像」构建 {IMAGE}"),
                )
            } else if is_docker_conn_or_pipe_text(&safe_err) {
                EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    "Docker 未就绪，无法检测 agy models",
                    safe_err,
                    "请启动 Docker Desktop Linux 引擎后重试",
                )
            } else if is_ag_auth_error(&safe_err) || safe_err.contains("尚未登录") {
                EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    "槽位未登录，无法拉取模型列表",
                    safe_err,
                    "请先在账号页完成该环境登录",
                )
            } else if is_ag_network_error(&safe_err)
                || safe_err.contains("网络")
                || safe_err.contains("代理")
                || safe_err.contains("超时")
            {
                EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    "模型服务网络 / 代理不可达",
                    safe_err,
                    "请检查本机代理（127.0.0.1 会自动改写为 host.docker.internal）及网络连接",
                )
            } else {
                EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Red,
                    "agy models 执行失败",
                    safe_err,
                    "请检查槽位登录、镜像和代理设置",
                )
            };
            finish(item)
        }
    }
}

fn workspace_mount_probe_command(path: &str) -> Result<(Command, String), String> {
    let seq = TAG_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let cname = format!("aihub-agy-check-ws-{pid}-{seq}");
    let label = format!("local.aihub.check=ws-{pid}-{seq}");
    let mut cmd = docker();
    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "--init",
        "--network=none",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--memory=512m",
        "--cpus=1",
        "--pids-limit=64",
        "--label",
    ])
    .arg(&label)
    .arg("--name")
    .arg(cname);
    workspace::attach(&mut cmd, &json!({"path": path, "writable": false}))?;
    cmd.args([
        "--entrypoint",
        "sh",
        IMAGE,
        "-c",
        "test -d /workspace && test -r /workspace",
    ]);
    Ok((cmd, label))
}

fn evaluate_workspace_mount_probe(
    probe_res: Result<ExecOutput, ExecError>,
    validated_path: &str,
    slot_policy_ro: bool,
    host_ro: bool,
    slot_num: Option<u32>,
) -> EnvCheckItem {
    match probe_res {
        Ok(_) => {
            if slot_policy_ro {
                let slot_hint = slot_num
                    .map(|n| format!("环境 {n} "))
                    .unwrap_or_default();
                return EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Yellow,
                    "可只读挂载（槽位已锁定为只读）",
                    format!("{validated_path} 容器 /workspace 只读挂载通过；{slot_hint}在工作目录设置中配置为只读"),
                    "只读任务可直接运行；如需允许 AI 修改文件，请在主界面「工作目录」开启读写",
                );
            }
            if host_ro {
                return EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Yellow,
                    "容器挂载通过（宿主机目录为只读属性）",
                    format!("{validated_path} 容器 /workspace 只读探测通过，但宿主机目录属性为只读"),
                    "如需允许 AI 写入，请检查宿主机目录只读属性与权限",
                );
            }
            EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Green,
                "挂载权限正常（支持只读 / 读写）",
                format!("{validated_path} → 容器 /workspace 挂载探测通过"),
                "",
            )
        }
        Err(exec_err) => {
            let conn = docker_error(&exec_err.stderr, "");
            if !conn.is_empty() {
                return EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Yellow,
                    "宿主机目录有效，待 Docker 就绪后验证挂载",
                    format!("{validated_path} 已通过路径安全校验；{}", redact_proxy_credentials(&conn)),
                    "启动 Docker Desktop 后重新自检以验证容器挂载",
                );
            }
            let detail = ag_failure_detail(&exec_err.stdout, &exec_err.stderr, &exec_err.message);
            if is_missing_image_text(&detail) {
                return EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Yellow,
                    format!("宿主机目录有效，缺少镜像 {IMAGE}"),
                    format!("{validated_path} 已通过路径安全校验，无法在容器内实测挂载"),
                    format!("请先在主界面「多开 → 准备镜像」构建 {IMAGE}"),
                );
            }
            EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Red,
                "Docker 工作区挂载权限被拒绝",
                detail,
                "请在 Docker Desktop → Settings → Resources → File Sharing 授权该目录所在磁盘，或检查目录 ACL 权限",
            )
        }
    }
}

fn check_workspace_mount(root: Option<&str>, target: &EnvCheckTarget) -> EnvCheckItem {
    let started = Instant::now();
    let finish = |mut item: EnvCheckItem| {
        item.duration_ms = started.elapsed().as_millis() as u64;
        item
    };

    let cfg = workspace::workspaces().ok();
    let (candidate_path, from_root) = match root.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => {
            if let Err(err) = collab::authorize_root(r) {
                return finish(EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Red,
                    "项目目录授权未通过",
                    err,
                    "请通过协作空间「切换项目」重新选择工作区目录",
                ));
            }
            (r.to_string(), true)
        }
        None => {
            let slot_entry = target
                .slot_num()
                .and_then(|n| cfg.as_ref().and_then(|c| c.get(n.to_string())));
            if let Some(p) = slot_entry
                .and_then(|e| e["path"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                (p.to_string(), false)
            } else {
                return finish(EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Yellow,
                    "未选择协作项目目录",
                    "当前未打开项目且所选槽位未绑定共享目录",
                    "请在协作空间打开项目后自检以实测挂载权限",
                ));
            }
        }
    };

    let validated = match workspace::validate(&candidate_path) {
        Ok(p) => p,
        Err(err) => {
            return finish(EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Red,
                "工作区路径未通过安全校验",
                err,
                "请选择不含个人凭据的本机项目子目录，勿选盘符根目录或用户目录",
            ));
        }
    };

    if let Err(err) = fs::read_dir(&validated) {
        return finish(EnvCheckItem::make(
            "workspace_mount",
            "工作区挂载权限",
            CheckStatus::Red,
            "宿主机无法读取工作区目录",
            err.to_string(),
            "请检查当前 Windows 用户对该目录的读写权限",
        ));
    }
    let host_ro = fs::metadata(&validated)
        .map(|m| m.permissions().readonly())
        .unwrap_or(false);

    if matches!(target, EnvCheckTarget::Local) {
        return finish(if host_ro {
            EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Yellow,
                "本机工作区可读（目录属性为只读）",
                format!("{validated}（本机 CLI 模式，无需 Docker 挂载）"),
                "如需允许本机编辑，请检查目录只读属性",
            )
        } else {
            EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Green,
                "本机工作区权限正常",
                format!("{validated}（本机 CLI 模式，无需 Docker 挂载）"),
                "",
            )
        });
    }

    let slot_num = target.slot_num();
    let slot_policy_ro = slot_num.is_some_and(|n| {
        cfg.as_ref().is_some_and(|c| {
            let entry = &c[n.to_string()];
            !entry.is_null()
                && entry["writable"] != true
                && entry["path"].as_str().is_some_and(|p| {
                    !p.trim().is_empty()
                        && (!from_root || is_same_or_child_path(p, &validated))
                })
        })
    });

    let (cmd, label) = match workspace_mount_probe_command(&validated) {
        Ok(pair) => pair,
        Err(err) => {
            return finish(EnvCheckItem::make(
                "workspace_mount",
                "工作区挂载权限",
                CheckStatus::Red,
                "构建挂载探测命令失败",
                err,
                "请检查项目目录路径",
            ));
        }
    };
    let res = run_probe_command(cmd, Some(label), ENV_CHECK_FAST_TIMEOUT);
    finish(evaluate_workspace_mount_probe(
        res,
        &validated,
        slot_policy_ro,
        host_ro,
        slot_num,
    ))
}

fn postprocess_env_check_items(items: &mut [EnvCheckItem; 5], is_docker_slot: bool) {
    if items[0].status == CheckStatus::Red {
        if items[1].status == CheckStatus::Red && is_docker_conn_or_pipe_text(&items[1].detail) {
            items[1].summary = "Docker 未就绪，无法校验镜像".into();
        }
        if is_docker_slot {
            if items[2].status == CheckStatus::Red && is_docker_conn_or_pipe_text(&items[2].detail)
            {
                items[2].summary = "Docker 未就绪，无法检测槽位登录态".into();
            }
            if items[3].status == CheckStatus::Red && is_docker_conn_or_pipe_text(&items[3].detail)
            {
                items[3].summary = "Docker 未就绪，无法检测 agy models".into();
            }
        }
    } else if items[1].status == CheckStatus::Red && is_docker_slot {
        if items[2].status == CheckStatus::Red && is_missing_image_text(&items[2].detail) {
            items[2].summary = format!("缺少镜像 {IMAGE}，无法检测槽位登录态");
        }
        if items[3].status == CheckStatus::Red && is_missing_image_text(&items[3].detail) {
            items[3].summary = format!("缺少镜像 {IMAGE}，无法检测 agy models");
        }
    }
}

fn proxy_summary_for_env_check() -> (bool, String) {
    let pairs = collect_docker_proxy_envs(|key| env::var(key).ok(), read_windows_system_proxy);
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    for (k, v) in pairs {
        if k.eq_ignore_ascii_case("NO_PROXY") {
            continue;
        }
        let safe_val = redact_proxy_credentials(&v);
        let key_lower = k.to_ascii_lowercase();
        if !seen
            .iter()
            .any(|(ek, ev)| ek == &key_lower && ev == &safe_val)
        {
            seen.push((key_lower, safe_val.clone()));
            shown.push(format!("{k}={safe_val}"));
        }
    }
    if shown.is_empty() {
        (false, "直连（未配置代理环境变量或系统代理）".to_string())
    } else {
        (true, clip_single_line(&shown.join(" · "), 180))
    }
}

fn join_env_handle<'scope>(
    h: std::thread::ScopedJoinHandle<'scope, EnvCheckItem>,
    id: &'static str,
    label: &'static str,
) -> EnvCheckItem {
    h.join().unwrap_or_else(|_| {
        EnvCheckItem::make(id, label, CheckStatus::Red, "检查线程异常中断", "", "")
    })
}

#[allow(clippy::too_many_arguments)]
fn run_env_check_with<F1, F2, F3, F4, F5>(
    slot_key: &str,
    is_docker_slot: bool,
    root: Option<&str>,
    proxy_active: bool,
    proxy_summary: &str,
    c_engine: F1,
    c_image: F2,
    c_auth: F3,
    c_models: F4,
    c_mount: F5,
) -> Value
where
    F1: FnOnce() -> EnvCheckItem + Send,
    F2: FnOnce() -> EnvCheckItem + Send,
    F3: FnOnce() -> EnvCheckItem + Send,
    F4: FnOnce() -> EnvCheckItem + Send,
    F5: FnOnce() -> EnvCheckItem + Send,
{
    let started = Instant::now();
    let (r_engine, r_image, r_auth, r_models, r_mount) = std::thread::scope(|s| {
        let h_engine = s.spawn(c_engine);
        let h_image = s.spawn(c_image);
        let h_auth = s.spawn(c_auth);
        let h_models = s.spawn(c_models);
        let h_mount = s.spawn(c_mount);
        (
            join_env_handle(h_engine, "docker_engine", "Docker Desktop Linux 引擎"),
            join_env_handle(h_image, "docker_image", "镜像版本 (aihub-agy:017)"),
            join_env_handle(h_auth, "slot_auth", "所选槽位登录态"),
            join_env_handle(h_models, "ag_models", "agy models 连通性"),
            join_env_handle(h_mount, "workspace_mount", "工作区挂载权限"),
        )
    });

    let mut items = [r_engine, r_image, r_auth, r_models, r_mount];
    postprocess_env_check_items(&mut items, is_docker_slot);

    let overall = if items.iter().any(|it| it.status == CheckStatus::Red) {
        "red"
    } else if items.iter().any(|it| it.status == CheckStatus::Yellow) {
        "yellow"
    } else {
        "green"
    };
    let checked_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    json!({
        "overall": overall,
        "slot": slot_key,
        "root": root.unwrap_or(""),
        "checkedAt": checked_at,
        "durationMs": started.elapsed().as_millis() as u64,
        "proxyActive": proxy_active,
        "proxySummary": proxy_summary,
        "items": items.iter().map(EnvCheckItem::to_json).collect::<Vec<_>>(),
    })
}

fn run_env_check(root: Option<&str>, slot: Option<&str>) -> Value {
    let target = resolve_env_check_target_with(slot, ag_slots, || agy_bin().is_file());
    let slot_key = target.slot_key();
    let gate_err = check_gate().err();
    let (proxy_active, proxy_summary) = proxy_summary_for_env_check();
    run_env_check_with(
        &slot_key,
        target.is_docker(),
        root,
        proxy_active,
        &proxy_summary,
        check_docker_engine,
        check_docker_image,
        || check_slot_auth(&target, gate_err.as_deref()),
        || check_ag_models_connectivity(&target, gate_err.as_deref()),
        || check_workspace_mount(root, &target),
    )
}

#[tauri::command]
pub async fn env_check(root: Option<String>, slot: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || Ok(run_env_check(root.as_deref(), slot.as_deref())))
        .await
        .map_err(|e| e.to_string())?
}

#[test]
fn ag_model_flags() {
    let mut cmd = Command::new("agy");
    ag_selection(&mut cmd, Some("Model A"), Some("high")).unwrap();
    assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["--model","Model A","--effort","high"]);
    assert!(ag_selection(&mut cmd, Some("--oops"), None).is_err());
    assert!(ag_selection(&mut cmd, None, Some("other")).is_err());
    let dir = workspace::validate(env::current_dir().unwrap().to_str().unwrap()).unwrap();
    let online = ag_docker_net(2, &dir, false, "local.aihub.board=test", None, None, true).unwrap();
    assert!(!online.get_args().any(|a| a == "--network=none"));
    assert!(online.get_args().any(|a| a == AG_DOCKER_READONLY_SETTINGS));
}

fn agy_bin() -> PathBuf {
    toolchain::agy_bin()
}
fn ag_slots() -> Result<Vec<u32>, String> {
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
        .map_err(|_| "未找到 Docker Desktop")?;
    if !out.status.success() {
        return Err("Docker 不可用，请检查 Docker Desktop 是否运行及访问权限".into());
    }
    let names = String::from_utf8_lossy(&out.stdout);
    Ok((1..=8)
        .filter(|n| {
            names
                .lines()
                .any(|name| name == format!("aihub-agy-home-{n}"))
        })
        .collect())
}
fn ag_input(prompt: &str) -> Vec<u8> {
    let mut bytes = json!({"event":"user","message":{"content":prompt}})
        .to_string()
        .into_bytes();
    bytes.push(b'\n');
    bytes
}
const AG_DOCKER_READONLY_SETTINGS: &str = r#"{"permissions":{"deny":["write_file(*)","write_to_file(*)","edit_file(*)","replace_file_content(*)","multi_replace_file_content(*)","sed_file(*)","notebook_edit(*)","notebook_execution(*)","command(rm)","command(mv)","command(cp)","command(touch)","command(mkdir)","command(rmdir)","command(chmod)","command(chown)","command(tee)","command(dd)","command(truncate)","command(ln)","command(install)","command(bash)","command(sh)","command(dash)","command(zsh)","command(python)","command(python3)","command(perl)","command(node)","command(ruby)","command(sed)","command(awk)","command(git add)","command(git commit)","command(git push)","command(git reset)","command(git clean)","command(git checkout)","command(git switch)","command(git restore)","command(git apply)","command(git rm)","command(git mv)","command(git merge)","command(git rebase)","command(git cherry-pick)","command(git revert)","command(git stash)","command(curl)","command(wget)"]}}"#;
const AG_LOCAL_READONLY_SETTINGS: &str = r#"{"permissions":{"deny":["write_file(*)","write_to_file(*)","edit_file(*)","replace_file_content(*)","multi_replace_file_content(*)","sed_file(*)","notebook_edit(*)","notebook_execution(*)","command(*)","run_command(*)"]}}"#;

const AG_TIMEOUT_WRAPUP_PROMPT: &str = "已达到本轮时间上限。请立即停止调用任何工具、命令或子代理，不要再发起新的文件读取或搜索。请直接基于当前会话中已经收集到的全部信息，立即输出完整、清晰、结构化的最终答复或结论；若仍有未完成或缺失部分，请如实列出。";

#[derive(Debug, Default)]
struct AgStreamSummary {
    conversation_id: Option<String>,
    tool_calls: usize,
    last_tool: Option<String>,
    last_thinking: Option<String>,
    streamed_text: String,
    last_result: Option<Value>,
    last_error: Option<String>,
    stderr_print_timeout: bool,
    stderr_snippet: Option<String>,
}

fn summarize_ag_stream(stdout: &[u8], stderr: &[u8]) -> AgStreamSummary {
    let mut summary = AgStreamSummary::default();
    let mut current_step_idx: Option<i64> = None;
    let mut current_step_text = String::new();
    let mut last_non_empty_step_text = String::new();

    for line in stdout.split(|b| *b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if summary.conversation_id.is_none() {
            if let Ok(Some(cid)) = validate_session_id(
                v["conversation_id"]
                    .as_str()
                    .or_else(|| v["init"]["conversation_id"].as_str())
                    .or_else(|| v["result"]["conversation_id"].as_str())
                    .or_else(|| v["session_id"].as_str()),
            ) {
                summary.conversation_id = Some(cid);
            }
        }
        match v["event"].as_str() {
            Some("step_update") => {
                let su = &v["step_update"];
                match su["step_type"].as_str() {
                    Some("agent_response") => {
                        let idx = su["step_index"].as_i64();
                        if idx != current_step_idx {
                            if !current_step_text.trim().is_empty() {
                                last_non_empty_step_text = current_step_text.clone();
                            }
                            current_step_text.clear();
                            current_step_idx = idx;
                        }
                        if let Some(delta) = su["text_delta"].as_str() {
                            current_step_text.push_str(delta);
                        }
                    }
                    Some("tool") => {
                        let state = su["state"].as_str().unwrap_or("");
                        if state != "DONE" || summary.tool_calls == 0 {
                            summary.tool_calls += 1;
                        }
                        if let Some(name) = su["tool_name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            let detail = extract_tool_detail(su);
                            summary.last_tool = Some(if detail.is_empty() {
                                name.to_string()
                            } else {
                                format!("{name}: {detail}")
                            });
                        }
                    }
                    Some("thought") | Some("thinking") | Some("reasoning") => {
                        if let Some(text) = su["text_delta"]
                            .as_str()
                            .or_else(|| su["text"].as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            summary.last_thinking =
                                Some(clip_single_line(&redact_proxy_credentials(text), 160));
                        }
                    }
                    _ => {}
                }
            }
            Some("result") => summary.last_result = Some(v["result"].clone()),
            Some("error") => {
                let msg = v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(m) = msg {
                    summary.last_error =
                        Some(redact_proxy_credentials(m).chars().take(220).collect());
                }
            }
            _ => {}
        }
    }

    summary.streamed_text = if !current_step_text.trim().is_empty() {
        current_step_text.trim().to_string()
    } else {
        last_non_empty_step_text.trim().to_string()
    };

    let stderr_text = strip_ansi_sequences(&String::from_utf8_lossy(stderr));
    for seg in stderr_text.split(['\n', '\r']) {
        if let Some(idx) = seg.find("AGY_ERROR:") {
            let rest = seg[idx + "AGY_ERROR:".len()..].trim();
            if let (Some(start), Some(end)) = (rest.find('{'), rest.rfind('}')) {
                if end >= start {
                    if let Ok(v) = serde_json::from_str::<Value>(&rest[start..=end]) {
                        if v["reason"].as_str() == Some("print_timeout")
                            || v["status"].as_str() == Some("DEADLINE_EXCEEDED")
                        {
                            summary.stderr_print_timeout = true;
                        }
                    }
                }
            }
        }
    }
    if stderr_text.to_ascii_lowercase().contains("print timeout after") {
        summary.stderr_print_timeout = true;
    }
    summary.stderr_snippet = stderr_hint(stderr);
    summary
}

fn is_ag_timeout_failure(summary: &AgStreamSummary, msg: &str) -> bool {
    summary.stderr_print_timeout
        || summary
            .last_result
            .as_ref()
            .is_some_and(|r| r["finished_reason"].as_str() == Some("print_timeout"))
        || msg.contains("执行超时")
        || msg.contains("执行超过")
}

fn format_ag_timeout_diagnostics(summary: &AgStreamSummary, elapsed_secs: u64) -> String {
    let mut parts = vec![format!("耗时 {elapsed_secs}s")];
    if summary.tool_calls > 0 {
        parts.push(format!("工具调用 {} 次", summary.tool_calls));
    }
    if let Some(ref tool) = summary.last_tool {
        parts.push(format!("最后工具 {tool}"));
    } else if let Some(ref think) = summary.last_thinking {
        parts.push(format!("最后思考 {think}"));
    }
    if let Some(ref cid) = summary.conversation_id {
        parts.push(format!("会话 {cid}"));
    }
    if let Some(ref hint) = summary.stderr_snippet {
        if !hint.to_ascii_lowercase().contains("print timeout after") {
            parts.push(format!("stderr: {hint}"));
        }
    }
    parts.join(" · ")
}

fn ag_response(stdout: &[u8], stderr: &[u8]) -> Result<String, String> {
    let summary = summarize_ag_stream(stdout, stderr);
    let streamed = summary.streamed_text.as_str();

    if let Some(r) = summary.last_result {
        if r["status"] != "SUCCESS" {
            let detail = r["error"]["message"]
                .as_str()
                .or_else(|| r["error"].as_str())
                .or_else(|| r["message"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| redact_proxy_credentials(s).chars().take(220).collect::<String>())
                .or(summary.last_error)
                .or(summary.stderr_snippet);
            return Err(match detail {
                Some(d) => format!("Antigravity 未完成任务：{d}"),
                None => "Antigravity 未完成任务，请检查登录、可用额度或操作权限".into(),
            });
        }
        let timed_out = r["finished_reason"].as_str() == Some("print_timeout");
        let answer = r["response"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                if r["structured_output"].is_object() || r["structured_output"].is_array() {
                    serde_json::to_string(&r["structured_output"]).ok()
                } else {
                    r["structured_output"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                }
            })
            .or_else(|| {
                if !streamed.is_empty() {
                    Some(streamed.to_string())
                } else {
                    None
                }
            });
        if let Some(mut text) = answer {
            if timed_out {
                text.push_str("\n\n[注：本次执行达到时间上限，以上为部分结果]");
            }
            return Ok(text);
        }
        if timed_out {
            return Err("Antigravity 执行超时，未生成最终答复".into());
        }
        if let Some(denied) = r["denied_actions"].as_array().filter(|a| !a.is_empty()) {
            let names: Vec<String> = denied
                .iter()
                .filter_map(|item| {
                    item["display_name"]
                        .as_str()
                        .or_else(|| item["action"].as_str())
                        .map(str::to_owned)
                })
                .collect();
            let summary_text = if names.is_empty() {
                "未知操作".to_string()
            } else {
                names.join(", ")
            };
            return Err(format!(
                "Antigravity 无头模式权限被拦截（{summary_text}），未生成答复"
            ));
        }
        if let Some(hint) = summary.stderr_snippet {
            return Err(format!("Antigravity 返回空答复：{hint}"));
        }
        return Err("Antigravity 返回空答复".into());
    }

    if !streamed.is_empty() {
        return Ok(streamed.to_string());
    }
    if let Some(err) = summary.last_error {
        return Err(format!("Antigravity 执行错误：{err}"));
    }
    if let Some(hint) = summary.stderr_snippet {
        return Err(format!("未收到 Antigravity 最终答复：{hint}"));
    }
    Err("未收到 Antigravity 最终答复，请检查 CLI 版本和登录状态".into())
}
fn ag_args(
    cmd: &mut Command,
    write: bool,
    local_sandbox: bool,
    schema: Option<&str>,
    resume: Option<&str>,
) -> Result<(), String> {
    ag_args_with_timeout(cmd, write, local_sandbox, schema, resume, "0")
}
fn ag_args_with_timeout(
    cmd: &mut Command,
    write: bool,
    local_sandbox: bool,
    schema: Option<&str>,
    resume: Option<&str>,
    timeout_spec: &str,
) -> Result<(), String> {
    cmd.args([
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--dangerously-skip-permissions",
        "--disable-slash-commands",
        "--print-timeout",
        timeout_spec,
    ]);
    if write {
        cmd.args(["--mode", "accept-edits"]);
    } else {
        let settings = if local_sandbox {
            cmd.arg("--sandbox");
            AG_LOCAL_READONLY_SETTINGS
        } else {
            AG_DOCKER_READONLY_SETTINGS
        };
        cmd.args(["--settings", settings]);
    }
    if let Some(cid) = validate_session_id(resume)? {
        cmd.args(["--conversation", &cid]);
    }
    if let Some(s) = schema.map(str::trim).filter(|s| !s.is_empty()) {
        if s.len() > 16_384 {
            return Err("JSON Schema 超过长度限制".into());
        }
        let parsed: Value =
            serde_json::from_str(s).map_err(|_| "JSON Schema 格式无效".to_string())?;
        if !parsed.is_object() {
            return Err("JSON Schema 必须为对象".into());
        }
        cmd.args(["--json-schema", s]);
    }
    Ok(())
}
#[cfg(test)]
fn ag_docker(n: u32, path: &str, write: bool, tag: &str, schema: Option<&str>, resume: Option<&str>) -> Result<Command,String> {
    ag_docker_net(n,path,write,tag,schema,resume,false)
}
fn ag_docker_net(
    n: u32,
    path: &str,
    write: bool,
    tag: &str,
    schema: Option<&str>,
    resume: Option<&str>,
    online: bool,
) -> Result<Command, String> {
    ag_docker_net_with_timeout(n, path, write, tag, schema, resume, online, "0")
}
#[allow(clippy::too_many_arguments)]
fn ag_docker_net_with_timeout(
    n: u32,
    path: &str,
    write: bool,
    tag: &str,
    schema: Option<&str>,
    resume: Option<&str>,
    online: bool,
    timeout_spec: &str,
) -> Result<Command, String> {
    if !(1..=8).contains(&n) {
        return Err("环境编号无效".into());
    }
    let suffix: String = tag
        .strip_prefix("local.aihub.board=")
        .unwrap_or(tag)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let cname = if suffix.is_empty() {
        format!("aihub-agy-board-{n}")
    } else {
        format!("aihub-agy-board-{n}-{suffix}")
    };
    let mut cmd = docker();
    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "--init",
        "-i",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--memory=4g",
        "--cpus=2",
        "--pids-limit=512",
        "--name",
    ])
    .arg(cname)
    .arg("--label")
    .arg(tag);
    if !write && !online {
        cmd.arg("--network=none");
    }
    cmd.arg("--volume")
    .arg(format!("aihub-agy-home-{n}:/home/coach"))
    .args([
        "-e",
        "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        "-e",
        "NO_COLOR=1",
    ]);
    if write || online {
        append_docker_network_proxy_args(&mut cmd);
    }
    workspace::attach(&mut cmd, &json!({"path":path,"writable":write}))?;
    cmd.arg(IMAGE);
    ag_args_with_timeout(&mut cmd, write, false, schema, resume, timeout_spec)?;
    Ok(cmd)
}
fn stop_container(tag: &str) {
    let Ok(out) = docker()
        .creation_flags(0x08000000)
        .args([
            "ps",
            "--no-trunc",
            "--filter",
            &format!("label={tag}"),
            "--format",
            "{{.ID}}",
        ])
        .output()
    else {
        return;
    };
    for id in String::from_utf8_lossy(&out.stdout).lines() {
        if id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()) {
            let _ = docker()
                .creation_flags(0x08000000)
                .args(["stop", "--time", "2", id])
                .output();
        }
    }
}
struct ContainerTagGuard {
    tag: String,
}
impl ContainerTagGuard {
    fn register(tag: String) -> Self {
        let mut tags = toolchain::lock_recover(&ACTIVE_TAGS);
        if !tags.contains(&tag) {
            tags.push(tag.clone());
        }
        Self { tag }
    }
}
impl Drop for ContainerTagGuard {
    fn drop(&mut self) {
        toolchain::lock_recover(&ACTIVE_TAGS).retain(|t| t != &self.tag);
    }
}
pub(crate) fn stop_all_containers() {
    let tags = std::mem::take(&mut *toolchain::lock_recover(&ACTIVE_TAGS));
    for tag in tags {
        stop_container(&tag);
    }
}
fn normalize_path_cmp(raw: &str) -> String {
    let resolved = fs::canonicalize(raw)
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .unwrap_or_else(|| raw.trim().to_string());
    let stripped = resolved.strip_prefix(r"\\?\").unwrap_or(&resolved);
    let unified = stripped.replace('/', "\\");
    let trimmed = if unified.len() > 3 {
        unified.trim_end_matches('\\')
    } else {
        unified.as_str()
    };
    trimmed.to_lowercase()
}
fn is_same_or_child_path(base_raw: &str, target_raw: &str) -> bool {
    let base_slash = normalize_path_cmp(base_raw).replace('\\', "/");
    let target_slash = normalize_path_cmp(target_raw).replace('\\', "/");
    !base_slash.is_empty() && Path::new(&target_slash).starts_with(Path::new(&base_slash))
}
fn check_slot_workspace_writable(
    entry: &Value,
    mounted_path: &str,
    write: bool,
) -> Result<(), String> {
    if !entry.is_null() && write && entry["writable"] != true {
        let same_or_child = entry["path"].as_str().is_some_and(|p| {
            !p.trim().is_empty() && is_same_or_child_path(p, mounted_path)
        });
        if same_or_child {
            return Err("该环境的共享目录设置为只读，请取消写入或在目录设置中调整".into());
        }
    }
    Ok(())
}
fn ag_stdout_error(stdout: &[u8]) -> Option<String> {
    let mut err_msg: Option<String> = None;
    for line in stdout.split(|b| *b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        match v["event"].as_str() {
            Some("result") if v["result"]["status"] != "SUCCESS" => {
                let r = &v["result"];
                if let Some(m) = r["error"]["message"]
                    .as_str()
                    .or_else(|| r["error"].as_str())
                    .or_else(|| r["message"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    err_msg = Some(clip_single_line(&redact_proxy_credentials(m), 220));
                }
            }
            Some("error") => {
                if let Some(m) = v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    err_msg = Some(clip_single_line(&redact_proxy_credentials(m), 220));
                }
            }
            _ => {}
        }
    }
    err_msg
}
fn ag_failure_detail(stdout: &[u8], stderr: &[u8], fallback_msg: &str) -> String {
    let docker_msg = docker_error(stderr, "");
    if !docker_msg.is_empty() {
        return docker_msg;
    }
    let stderr_text = strip_ansi_sequences(&String::from_utf8_lossy(stderr));
    for seg in stderr_text.split(['\n', '\r']).rev() {
        if let Some(short) = extract_agy_short_error(seg) {
            return short;
        }
    }
    if let Some(out_err) = ag_stdout_error(stdout) {
        return out_err;
    }
    if let Some(hint) = stderr_hint(stderr) {
        return hint;
    }
    redact_proxy_credentials(fallback_msg)
}
struct AgAttemptFailure {
    display: String,
    is_model: bool,
    is_auth: bool,
    is_effort: bool,
    is_session_missing: bool,
    is_timeout: bool,
    summary: AgStreamSummary,
    elapsed_secs: u64,
}
fn prepare_ag_slot(model: &str, path: &str, write: bool) -> Result<Option<u32>, String> {
    if model == "agy:local" {
        if !agy_bin().is_file() {
            return Err("未找到本机 Antigravity CLI (agy)".into());
        }
        return Ok(None);
    }
    let n = model
        .strip_prefix("agy:")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=8).contains(n))
        .ok_or("环境编号无效")?;
    if !ag_slots()?.contains(&n) {
        return Err("未找到对应的 Antigravity 环境，请先在账号页初始化".into());
    }
    let cfg = workspace::workspaces()?;
    check_slot_workspace_writable(&cfg[n.to_string()], path, write)?;
    Ok(Some(n))
}
#[allow(clippy::too_many_arguments)]
fn build_ag_command(
    slot: Option<u32>,
    selected: Option<&str>,
    effort: Option<&str>,
    online: bool,
    path: &str,
    write: bool,
    schema: Option<&str>,
    resume: Option<&str>,
    timeout_spec: &str,
) -> Result<(Command, Option<String>), String> {
    let (mut cmd, tag) = match slot {
        None => {
            let mut cmd = Command::new(agy_bin());
            cmd.current_dir(path);
            ag_args_with_timeout(&mut cmd, write, true, schema, resume, timeout_spec)?;
            (cmd, None)
        }
        Some(n) => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let seq = TAG_SEQ.fetch_add(1, Ordering::Relaxed);
            let label = format!("local.aihub.board={}-{}-{}", std::process::id(), stamp, seq);
            let cmd = ag_docker_net_with_timeout(
                n,
                path,
                write,
                &label,
                schema,
                resume,
                online,
                timeout_spec,
            )?;
            (cmd, Some(label))
        }
    };
    ag_selection(&mut cmd, selected, effort)?;
    Ok((cmd, tag))
}
fn emit_ag_status(
    window: &tauri::WebviewWindow,
    id: &str,
    model: &str,
    detail: &str,
    log: &str,
) {
    let _ = window.emit(
        "ai-progress",
        json!({"id": id, "model": model, "phase": "status", "detail": detail, "log": log}),
    );
}
#[allow(clippy::too_many_arguments)]
fn run_ag_attempt(
    window: &tauri::WebviewWindow,
    id: &str,
    model: &str,
    slot: Option<u32>,
    selected: Option<&str>,
    effort: Option<&str>,
    online: bool,
    path: &str,
    write: bool,
    prompt: &str,
    schema: Option<&str>,
    resume: Option<&str>,
    timeout_spec: &str,
    outer_timeout: Option<Duration>,
    cancel_flag: &AtomicBool,
) -> Result<Result<String, AgAttemptFailure>, String> {
    check_gate()?;
    if cancel_flag.load(Ordering::SeqCst) {
        return Err("已取消".into());
    }
    let (cmd, tag) = build_ag_command(
        slot,
        selected,
        effort,
        online,
        path,
        write,
        schema,
        resume,
        timeout_spec,
    )?;
    let _tag_guard = tag.clone().map(ContainerTagGuard::register);
    let win = window.clone();
    let win_err = window.clone();
    let task_id = id.to_string();
    let task_id_err = id.to_string();
    let model_prog = model.to_string();
    let model_err = model.to_string();
    let mut chars = 0usize;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut last_err_emit = Instant::now() - Duration::from_secs(1);
    let attempt_start = Instant::now();
    match execute_command_detail_with_timeout(
        cmd,
        ag_input(prompt),
        cancel_flag,
        outer_timeout,
        move |line| {
            emit_progress_line(&win, &task_id, &model_prog, false, line, &mut chars, &mut last_emit);
        },
        move |err_line| {
            emit_stderr_line(&win_err, &task_id_err, &model_err, err_line, &mut last_err_emit);
        },
    ) {
        Ok(out) => match ag_response(&out.stdout, &out.stderr) {
            Ok(text) => Ok(Ok(text)),
            Err(resp_err) => {
                let summary = summarize_ag_stream(&out.stdout, &out.stderr);
                let is_timeout = is_ag_timeout_failure(&summary, &resp_err);
                let combined = format!(
                    "{resp_err}\n{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                Ok(Err(AgAttemptFailure {
                    is_auth: is_ag_auth_error(&combined),
                    is_effort: is_ag_effort_error(&combined),
                    is_session_missing: is_ag_session_not_found(&combined),
                    is_model: !is_timeout && is_ag_model_error(&combined),
                    is_timeout,
                    summary,
                    elapsed_secs: attempt_start.elapsed().as_secs(),
                    display: resp_err,
                }))
            }
        },
        Err(exec_err) => {
            if let Some(label) = tag {
                stop_container(&label);
            }
            if cancel_flag.load(Ordering::SeqCst) {
                return Err(exec_err.message);
            }
            let summary = summarize_ag_stream(&exec_err.stdout, &exec_err.stderr);
            let detail = ag_failure_detail(&exec_err.stdout, &exec_err.stderr, &exec_err.message);
            let is_timeout = is_ag_timeout_failure(&summary, &exec_err.message)
                || is_ag_timeout_failure(&summary, &detail);
            if is_timeout {
                if let Ok(mut partial) = ag_response(&exec_err.stdout, &exec_err.stderr) {
                    if !partial.contains("达到时间上限") {
                        partial.push_str("\n\n[注：本次执行达到时间上限，以上为部分结果]");
                    }
                    return Ok(Ok(partial));
                }
            }
            let combined = format!(
                "{detail}\n{}\n{}",
                String::from_utf8_lossy(&exec_err.stdout),
                String::from_utf8_lossy(&exec_err.stderr)
            );
            Ok(Err(AgAttemptFailure {
                is_auth: is_ag_auth_error(&combined),
                is_effort: is_ag_effort_error(&combined),
                is_session_missing: is_ag_session_not_found(&combined),
                is_model: !is_timeout && is_ag_model_error(&combined),
                is_timeout,
                summary,
                elapsed_secs: attempt_start.elapsed().as_secs(),
                display: detail,
            }))
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn handle_ag_timeout_recovery(
    window: &tauri::WebviewWindow,
    id: &str,
    model: &str,
    slot: Option<u32>,
    active_model: Option<&str>,
    active_effort: Option<&str>,
    online: bool,
    path: &str,
    write: bool,
    schema: Option<&str>,
    cancel_flag: &AtomicBool,
    fail: &AgAttemptFailure,
) -> Result<String, String> {
    let diag = format_ag_timeout_diagnostics(&fail.summary, fail.elapsed_secs);
    let Some(cid) = fail.summary.conversation_id.as_deref() else {
        return Err(format!("{model} · Antigravity 执行超时，未生成最终答复（{diag}）"));
    };
    if cancel_flag.load(Ordering::SeqCst) {
        return Err(format!("{model} · 已取消（{diag}）"));
    }
    emit_ag_status(
        window,
        id,
        model,
        "达到单轮时间上限，正在汇总结果",
        &format!(
            "[状态] 达到单轮时间上限（耗时 {}s，调用工具 {} 次），正在基于会话 {cid} 直接汇总最终结果…",
            fail.elapsed_secs, fail.summary.tool_calls
        ),
    );
    match run_ag_attempt(
        window,
        id,
        model,
        slot,
        active_model,
        active_effort,
        online,
        path,
        write,
        AG_TIMEOUT_WRAPUP_PROMPT,
        schema,
        Some(cid),
        "90s",
        Some(Duration::from_secs(120)),
        cancel_flag,
    ) {
        Ok(Ok(mut wrap_text)) => {
            if schema.is_none() && !wrap_text.contains("时间上限") {
                wrap_text.push_str("\n\n[注：主执行轮次达到时间上限，以上为基于已收集信息生成的最终汇总]");
            }
            Ok(wrap_text)
        }
        Ok(Err(wrap_fail)) => Err(format!(
            "{model} · Antigravity 执行超时，且自动汇总未成功（{}；{diag}）",
            wrap_fail.display
        )),
        Err(fatal) => Err(format!(
            "{model} · Antigravity 执行超时，自动汇总失败：{fatal}（{diag}）"
        )),
    }
}
#[allow(clippy::too_many_arguments)]
fn ag_run(
    window: &tauri::WebviewWindow,
    id: &str,
    model: &str,
    selected: Option<&str>,
    effort: Option<&str>,
    online: bool,
    timeout_mins: Option<u32>,
    path: &str,
    write: bool,
    prompt: &str,
    schema: Option<&str>,
    resume: Option<&str>,
    cancel_flag: &AtomicBool,
) -> Result<String, String> {
    let valid_effort = validate_ag_effort(effort)?;
    let requested_model = sanitize_requested_ag_model(selected)?;
    let slot = prepare_ag_slot(model, path, write)?;
    let timeout_spec = ag_timeout_cli_spec(timeout_mins);
    let outer_timeout = ag_outer_timeout(timeout_mins);

    let mut initial_lookup_err: Option<String> = None;
    let mut catalog_snapshot = cached_ag_models(model);
    let raw_model = match requested_model.as_deref() {
        Some(req) => {
            if let Some(ref entries) = catalog_snapshot {
                Some(resolve_catalog_match(req, entries).unwrap_or_else(|| req.to_string()))
            } else {
                Some(req.to_string())
            }
        }
        None => {
            if let Some(ref entries) = catalog_snapshot {
                pick_preferred_ag_model_for_effort(entries, None, valid_effort.as_deref())
            } else if model == "agy:local" || online || write {
                match fetch_and_cache_ag_models(model, cancel_flag) {
                    Ok(entries) => {
                        let picked = pick_preferred_ag_model_for_effort(
                            &entries,
                            None,
                            valid_effort.as_deref(),
                        );
                        catalog_snapshot = Some(entries);
                        picked
                    }
                    Err(err) => {
                        if cancel_flag.load(Ordering::SeqCst)
                            || is_ag_auth_error(&err)
                            || err.contains("Docker")
                        {
                            return Err(format!("{model} · {err}"));
                        }
                        initial_lookup_err = Some(err);
                        None
                    }
                }
            } else {
                None
            }
        }
    };

    let (active_model, active_effort) = reconcile_ag_model_and_effort(
        raw_model.as_deref(),
        valid_effort.as_deref(),
        catalog_snapshot.as_deref(),
    );

    emit_start_progress(
        window,
        id,
        model,
        active_model.as_deref(),
        active_effort.as_deref(),
        write,
        path,
        resume,
        timeout_mins,
    );

    if requested_model.is_none() {
        if let Some(ref resolved) = active_model {
            emit_ag_status(
                window,
                id,
                model,
                &format!("已选用模型 {resolved}"),
                &format!("[状态] 自动选用模型: {resolved}"),
            );
        }
    }

    let first_err = match run_ag_attempt(
        window,
        id,
        model,
        slot,
        active_model.as_deref(),
        active_effort.as_deref(),
        online,
        path,
        write,
        prompt,
        schema,
        resume,
        &timeout_spec,
        outer_timeout,
        cancel_flag,
    ) {
        Ok(Ok(text)) => return Ok(text),
        Ok(Err(fail)) => fail,
        Err(fatal) => return Err(format!("{model} · {fatal}")),
    };

    if first_err.is_auth {
        return Err(format!(
            "{model} · 该环境尚未登录或需要安全验证，请先在账号页检查登录状态（{}）",
            first_err.display
        ));
    }

    if resume.is_some() && first_err.is_session_missing {
        return Err(format!(
            "{model} · 原会话不存在或属于其他环境，请取消勾选「续跑上次会话」后重试（{}）",
            first_err.display
        ));
    }

    if first_err.is_timeout {
        return handle_ag_timeout_recovery(
            window,
            id,
            model,
            slot,
            active_model.as_deref(),
            active_effort.as_deref(),
            online,
            path,
            write,
            schema,
            cancel_flag,
            &first_err,
        );
    }

    if first_err.is_effort && active_effort.is_some() && !cancel_flag.load(Ordering::SeqCst) {
        emit_ag_status(
            window,
            id,
            model,
            "自动清除不兼容思考强度",
            "[状态] 当前模型不支持所选思考强度，正在省略 --effort 自动重试…",
        );
        return match run_ag_attempt(
            window,
            id,
            model,
            slot,
            active_model.as_deref(),
            None,
            online,
            path,
            write,
            prompt,
            schema,
            resume,
            &timeout_spec,
            outer_timeout,
            cancel_flag,
        ) {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(retry_err)) if retry_err.is_timeout => handle_ag_timeout_recovery(
                window,
                id,
                model,
                slot,
                active_model.as_deref(),
                None,
                online,
                path,
                write,
                schema,
                cancel_flag,
                &retry_err,
            ),
            Ok(Err(retry_err)) => Err(format!("{model} · {}", retry_err.display)),
            Err(fatal) => Err(format!("{model} · {fatal}")),
        };
    }

    if !first_err.is_model || cancel_flag.load(Ordering::SeqCst) {
        return Err(format!("{model} · {}", first_err.display));
    }

    if slot.is_some() && !write && !online {
        return Err(format!(
            "{model} · 当前环境已关闭只读任务联网（--network=none），Antigravity 无法解析云端模型。请在「AG 模型与思考」中开启「允许此环境的只读任务联网」后重试。（{}）",
            first_err.display
        ));
    }

    if let Some(lookup_err) = initial_lookup_err {
        return Err(format!(
            "{model} · {}（读取可用模型失败：{lookup_err}）",
            first_err.display
        ));
    }

    invalidate_ag_model_slot(model);
    emit_ag_status(
        window,
        id,
        model,
        "自动刷新可用模型",
        "[状态] 模型配置不可用，正在刷新可用模型列表并自动回退重试…",
    );

    let entries = fetch_and_cache_ag_models(model, cancel_flag)
        .map_err(|lookup_err| format!("{model} · {}（刷新可用模型失败：{lookup_err}）", first_err.display))?;
    let Some(raw_fallback) = pick_preferred_ag_model_for_effort(
        &entries,
        active_model.as_deref(),
        valid_effort.as_deref(),
    ) else {
        return Err(format!("{model} · 未找到可用的回退模型（{}）", first_err.display));
    };
    let (fallback_opt, fallback_effort) = reconcile_ag_model_and_effort(
        Some(&raw_fallback),
        valid_effort.as_deref(),
        Some(&entries),
    );
    let fallback = fallback_opt.unwrap_or(raw_fallback);

    emit_ag_status(
        window,
        id,
        model,
        &format!("回退模型 {fallback}"),
        &format!("[状态] 自动回退至可用模型: {fallback}"),
    );

    match run_ag_attempt(
        window,
        id,
        model,
        slot,
        Some(&fallback),
        fallback_effort.as_deref(),
        online,
        path,
        write,
        prompt,
        schema,
        resume,
        &timeout_spec,
        outer_timeout,
        cancel_flag,
    ) {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(retry_err)) if retry_err.is_timeout => handle_ag_timeout_recovery(
            window,
            id,
            model,
            slot,
            Some(&fallback),
            fallback_effort.as_deref(),
            online,
            path,
            write,
            schema,
            cancel_flag,
            &retry_err,
        ),
        Ok(Err(retry_err)) => Err(format!(
            "{model} · 已尝试自动回退至 {fallback} 仍失败：{}",
            retry_err.display
        )),
        Err(fatal) => Err(format!("{model} · {fatal}")),
    }
}
#[test]
fn ag_protocol() {
    let msg = "检查项目\n第二行 \"abc\"";
    let payload = ag_input(msg);
    assert_eq!(payload.iter().filter(|b| **b == 10).count(), 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&payload).unwrap()["message"]["content"],
        msg
    );
    assert_eq!(
        ag_response(
            br#"{"event":"text","text":"ignored"}
{"event":"result","result":{"status":"SUCCESS","response":"ok"}}"#,
            b""
        )
        .unwrap(),
        "ok"
    );
    assert!(
        ag_response(br#"{"event":"result","result":{"status":"ERROR","response":"oops"}}"#, b"")
            .is_err()
    );
    let p = env::current_dir().unwrap();
    let dir = workspace::validate(p.to_str().unwrap()).unwrap();
    let cmd = ag_docker(2, &dir, false, "local.aihub.board=test", None, None).unwrap();
    let args: Vec<_> = cmd
        .get_args()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
    assert!(args.contains(&"aihub-agy-home-2:/home/coach".into()));
    assert!(args
        .iter()
        .any(|a| a.ends_with("target=/workspace,readonly")));
    assert!(args.contains(&"--dangerously-skip-permissions".into()));
    assert!(ag_docker(9, &dir, false, "x", None, None).is_err());
}
#[test]
fn ag_help_only() {
    if !agy_bin().is_file() {
        return;
    }
    let out = Command::new(agy_bin())
        .arg("--help")
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    for arg in [
        "--input-format",
        "--output-format",
        "--mode",
        "--dangerously-skip-permissions",
        "--disable-slash-commands",
        "--json-schema",
        "--settings",
        "--print-timeout",
    ] {
        assert!(text.contains(arg), "missing {arg} in local agy --help")
    }
}
#[cfg(test)]
mod board_ai_tests {
    use super::*;

    #[test]
    fn ag_docker_uses_unique_board_name_and_volume_path() {
        let p = env::current_dir().unwrap();
        let dir = workspace::validate(p.to_str().unwrap()).unwrap();
        let schema = r#"{"type":"object","properties":{"tasks":{"type":"array"}}}"#;
        let cmd =
            ag_docker(1, &dir, false, "local.aihub.board=123-456", Some(schema), None).unwrap();
        let args: Vec<_> = cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let name_pos = args.iter().position(|a| a == "--name").unwrap();
        assert_eq!(args[name_pos + 1], "aihub-agy-board-1-123-456");
        assert!(!args.contains(&"aihub-agy-1".to_string()));
        assert!(!args.contains(&"--entrypoint".to_string()));
        assert!(args.contains(&"--memory=4g".to_string()));
        assert!(args.contains(&"--cpus=2".to_string()));
        assert!(args.contains(&"--pids-limit=512".to_string()));
        assert!(args.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(args.contains(&"--disable-slash-commands".to_string()));
        assert!(!args.contains(&"plan".to_string()));
        let settings_pos = args.iter().position(|a| a == "--settings").unwrap();
        assert!(args[settings_pos + 1].contains("write_file(*)"));
        let schema_pos = args.iter().position(|a| a == "--json-schema").unwrap();
        assert_eq!(args[schema_pos + 1], schema);
        let env_pos = args.iter().position(|a| a == "-e").unwrap();
        assert_eq!(
            args[env_pos + 1],
            "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        );

        let write_cmd =
            ag_docker(1, &dir, true, "local.aihub.board=123-456", None, None).unwrap();
        let wargs: Vec<_> = write_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(wargs.contains(&"--dangerously-skip-permissions".to_string()));
        let wmode_pos = wargs.iter().position(|a| a == "--mode").unwrap();
        assert_eq!(wargs[wmode_pos + 1], "accept-edits");
        assert!(!wargs.contains(&"--settings".to_string()));

        let mut local_cmd = Command::new("agy");
        ag_args(&mut local_cmd, false, true, None, None).unwrap();
        let largs: Vec<_> = local_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(largs.contains(&"--sandbox".to_string()));
        let lset = largs.iter().position(|a| a == "--settings").unwrap();
        assert!(largs[lset + 1].contains("command(*)"));
    }

    #[test]
    fn ag_response_recovers_streamed_text_delta() {
        let ndjson = br#"{"event":"init","init":{"permission_mode":"always-proceed"}}
{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"agent_response"}}
{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"run_command"}}
{"event":"step_update","step_update":{"step_index":9,"state":"ACTIVE","step_type":"agent_response","text_delta":"task A\xef\xbd\x9cdesc A\n"}}
{"event":"step_update","step_update":{"step_index":9,"state":"DONE","step_type":"agent_response","text_delta":"task B\xef\xbd\x9cdesc B"}}
{"event":"result","result":{"status":"SUCCESS","response":""}}"#;
        let raw = String::from_utf8_lossy(ndjson).replace("\\xef\\xbd\\x9c", "｜");
        assert_eq!(
            ag_response(raw.as_bytes(), b"").unwrap(),
            "task A｜desc A\ntask B｜desc B"
        );
    }

    #[test]
    fn ag_response_supports_structured_output_and_timeout_note() {
        let ndjson = br#"{"event":"result","result":{"status":"SUCCESS","response":"","structured_output":{"tasks":[{"title":"T1","body":"B1"}]},"finished_reason":"print_timeout"}}"#;
        let parsed = ag_response(ndjson, b"").unwrap();
        assert!(parsed.contains("\"title\":\"T1\""), "got: {parsed}");
        assert!(parsed.contains("部分结果"), "got: {parsed}");

        let empty_timeout =
            br#"{"event":"result","result":{"status":"SUCCESS","response":"","finished_reason":"print_timeout"}}"#;
        let err = ag_response(empty_timeout, b"").unwrap_err();
        assert!(err.contains("超时"), "got: {err}");
    }

    #[test]
    fn ag_response_reports_denied_actions() {
        let ndjson = br#"{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"action":"command","display_name":"Bash"}]}}"#;
        let err = ag_response(ndjson, b"").unwrap_err();
        assert!(err.contains("Bash") || err.contains("command"), "got: {err}");
    }

    #[test]
    fn ag_response_surfaces_stderr_on_zero_exit_empty() {
        let ndjson = br#"{"event":"result","result":{"status":"SUCCESS","response":""}}"#;
        let stderr = "warning: ignored\njetski: no output produced — tool auto-denied\n";
        let err = ag_response(ndjson, stderr.as_bytes()).unwrap_err();
        assert!(err.contains("jetski: no output produced"), "got: {err}");
    }

    #[test]
    fn format_exec_error_extracts_stderr() {
        assert_eq!(
            format_exec_error(b"permission denied while trying to connect to Docker"),
            "当前进程没有权限访问 Docker。请用启动 Docker Desktop 的同一 Windows 用户打开 AIHub。"
        );
        let msg = format_exec_error(
            b"warning: --mode plan has no effect while slash command expansion is disabled.\nError: invalid token\n",
        );
        assert!(msg.contains("Error: invalid token"), "got: {msg}");
        assert!(!msg.contains("warning:"), "got: {msg}");
        assert_eq!(
            format_exec_error(b"  \nwarning: harmless notice\n"),
            "AI 执行失败，请检查 CLI 登录、网络或模型服务"
        );
    }

    #[test]
    fn execute_streams_and_handles_nonzero_and_cancel() {
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let lines_ref = lines.clone();
        let mut ok_cmd = Command::new("cmd");
        ok_cmd.args(["/C", "echo line1& echo line2"]);
        let flag = AtomicBool::new(false);
        let out = execute(ok_cmd, Vec::new(), &flag, move |l| {
            lock_recover_vec(&lines_ref, l);
        })
        .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("line2"));
        assert!(lines.lock().unwrap().len() >= 2);

        let mut fail_cmd = Command::new("cmd");
        fail_cmd.args(["/C", "echo boom 1>&2 & exit /B 2"]);
        let err = execute(fail_cmd, Vec::new(), &flag, |_| {}).unwrap_err();
        assert!(err.contains("boom"), "got: {err}");

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_trigger = cancel_flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            cancel_trigger.store(true, Ordering::SeqCst);
        });
        let mut slow_cmd = Command::new("powershell.exe");
        slow_cmd.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep -Seconds 20"]);
        let cancelled = execute(slow_cmd, Vec::new(), &cancel_flag, |_| {}).unwrap_err();
        assert!(cancelled.contains("已停止"), "got: {cancelled}");
    }

    fn lock_recover_vec(v: &Arc<Mutex<Vec<String>>>, line: &str) {
        toolchain::lock_recover(v).push(line.to_string());
    }

    #[test]
    fn ag_args_supports_resume_and_rejects_invalid_id() {
        let mut cmd = Command::new("agy");
        ag_args(&mut cmd, true, false, None, Some("conv_abc-123")).unwrap();
        let args: Vec<_> = cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let pos = args.iter().position(|a| a == "--conversation").unwrap();
        assert_eq!(args[pos + 1], "conv_abc-123");

        let mut bad = Command::new("agy");
        assert!(ag_args(&mut bad, false, false, None, Some("../bad id")).is_err());
        assert!(ag_args(&mut bad, false, false, None, Some("ab")).is_err());
    }

    #[test]
    fn codex_command_supports_normal_and_resume() {
        let normal = codex_command(".", false, None, false).unwrap();
        let nargs: Vec<_> = normal
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            nargs,
            [
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "-"
            ]
        );

        let eph = codex_command(".", false, None, true).unwrap();
        let eargs: Vec<_> = eph
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(eargs.contains(&"--ephemeral".to_string()));

        let resumed = codex_command(".", true, Some("019b1234-5678-7abc-9012-abcdef123456"), false)
            .unwrap();
        let rargs: Vec<_> = resumed
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rargs,
            [
                "exec",
                "--sandbox",
                "workspace-write",
                "resume",
                "--all",
                "--json",
                "--skip-git-repo-check",
                "--",
                "019b1234-5678-7abc-9012-abcdef123456",
                "-"
            ]
        );
        assert!(codex_command(".", true, Some("bad space"), false).is_err());
        assert!(codex_command(".", true, Some("--dangerously-bypass-approvals-and-sandbox"), false).is_err());
    }

    #[test]
    fn validate_session_id_rejects_leading_dash() {
        assert!(validate_session_id(Some("--dangerously-bypass-approvals-and-sandbox")).is_err());
        assert!(validate_session_id(Some("-abcd")).is_err());
        assert!(validate_session_id(Some("  -flag  ")).is_err());
        assert_eq!(
            validate_session_id(Some("conv_abc-123")).unwrap().as_deref(),
            Some("conv_abc-123")
        );
        assert_eq!(validate_session_id(Some("   ")).unwrap(), None);
    }

    #[test]
    fn ag_docker_readonly_settings_and_network_isolation() {
        let parsed: Value = serde_json::from_str(AG_DOCKER_READONLY_SETTINGS).unwrap();
        let deny = parsed["permissions"]["deny"].as_array().unwrap();
        assert!(!deny.iter().any(|v| v == "command(*)"));
        assert!(!deny.iter().any(|v| v == "run_command(*)"));
        for required in [
            "write_file(*)",
            "write_to_file(*)",
            "edit_file(*)",
            "notebook_edit(*)",
            "notebook_execution(*)",
            "command(rm)",
            "command(bash)",
            "command(git commit)",
        ] {
            assert!(deny.iter().any(|v| v == required), "missing {required}");
        }
        let local_parsed: Value = serde_json::from_str(AG_LOCAL_READONLY_SETTINGS).unwrap();
        let local_deny = local_parsed["permissions"]["deny"].as_array().unwrap();
        assert!(local_deny.iter().any(|v| v == "command(*)"));
        assert!(local_deny.iter().any(|v| v == "run_command(*)"));
        assert!(local_deny.iter().any(|v| v == "write_to_file(*)"));
        assert!(local_deny.iter().any(|v| v == "edit_file(*)"));

        let p = env::current_dir().unwrap();
        let dir = workspace::validate(p.to_str().unwrap()).unwrap();
        let ro_cmd = ag_docker(1, &dir, false, "local.aihub.board=ro-net", None, None).unwrap();
        let ro_args: Vec<_> = ro_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(ro_args.contains(&"--network=none".to_string()));

        let rw_cmd = ag_docker(1, &dir, true, "local.aihub.board=rw-net", None, None).unwrap();
        let rw_args: Vec<_> = rw_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!rw_args.contains(&"--network=none".to_string()));
    }

    #[test]
    fn execute_drains_large_stderr_without_broken_pipe() {
        let mut cmd = Command::new("cmd");
        cmd.args([
            "/C",
            "for /L %i in (1,1,260) do @echo 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef 1>&2",
        ]);
        let flag = AtomicBool::new(false);
        let out = execute(cmd, Vec::new(), &flag, |_| {}).unwrap();
        assert_eq!(out.stderr.len(), 65_536);
    }

    #[test]
    fn is_running_reflects_running_map() {
        let id = format!("unit-check-{}", std::process::id());
        assert!(!is_running(&id));
        {
            let _guard = TaskGuard { key: id.clone() };
            toolchain::lock_recover(&RUNNING)
                .insert(id.clone(), Arc::new(AtomicBool::new(false)));
            assert!(is_running(&id));
        }
        assert!(!is_running(&id));
    }

    #[test]
    fn slot_workspace_writable_only_enforces_matching_mount() {
        let entry = json!({"path": r"D:\OtherRepo", "writable": false});
        assert!(check_slot_workspace_writable(&entry, r"D:\CurrentRepo", true).is_ok());

        let same = json!({"path": r"d:/CurrentRepo/", "writable": false});
        assert!(check_slot_workspace_writable(&same, r"D:\currentrepo", true).is_err());
        assert!(check_slot_workspace_writable(&same, r"D:\currentrepo\sub", true).is_err());
        assert!(check_slot_workspace_writable(&same, r"D:\CurrentRepo2", true).is_ok());
        assert!(check_slot_workspace_writable(&same, r"D:\currentrepo", false).is_ok());

        let rw = json!({"path": r"D:\CurrentRepo", "writable": true});
        assert!(check_slot_workspace_writable(&rw, r"D:\CurrentRepo", true).is_ok());
    }

    #[test]
    fn active_tags_tracks_and_drains() {
        let tag = format!("local.aihub.board=test-{}", std::process::id());
        {
            let _guard = ContainerTagGuard::register(tag.clone());
            assert!(toolchain::lock_recover(&ACTIVE_TAGS).contains(&tag));
        }
        assert!(!toolchain::lock_recover(&ACTIVE_TAGS).contains(&tag));
        let _guard2 = ContainerTagGuard::register(tag.clone());
        stop_all_containers();
        assert!(!toolchain::lock_recover(&ACTIVE_TAGS).contains(&tag));
    }

    #[test]
    fn extracts_session_ids_from_agy_and_codex_streams() {
        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let codex_evt = parse_progress_event(
            "t1",
            true,
            r#"{"type":"thread.started","thread_id":"019d-codex-thread"}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(codex_evt["phase"], "session");
        assert_eq!(codex_evt["sessionId"], "019d-codex-thread");

        let agy_evt = parse_progress_event(
            "t2",
            false,
            r#"{"event":"init","init":{"conversation_id":"agy-conv-9876"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(agy_evt["phase"], "session");
        assert_eq!(agy_evt["sessionId"], "agy-conv-9876");

        let agy_res = parse_progress_event(
            "t2",
            false,
            r#"{"event":"result","result":{"status":"SUCCESS","conversation_id":"agy-res-4321","response":"ok"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(agy_res["phase"], "session");
        assert_eq!(agy_res["sessionId"], "agy-res-4321");
    }

    #[test]
    fn streams_rich_tool_thinking_and_reply_events_for_all_providers() {
        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        let cmd_start = parse_progress_event(
            "t1",
            true,
            r#"{"type":"item.started","item":{"type":"command_execution","command":"cargo test"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(cmd_start["phase"], "tool");
        assert_eq!(cmd_start["log"], "$ cargo test");

        let cmd_done = parse_progress_event(
            "t1",
            true,
            r#"{"type":"item.completed","item":{"type":"command_execution","exit_code":0,"aggregated_output":"58 passed"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(cmd_done["phase"], "tool_done");
        assert!(cmd_done["log"].as_str().unwrap().contains("58 passed"));

        let think = parse_progress_event(
            "t1",
            true,
            r#"{"type":"item.completed","item":{"type":"reasoning","text":"check mutex lock"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(think["phase"], "thinking");
        assert!(think["log"].as_str().unwrap().contains("check mutex lock"));

        let msg_evt = parse_progress_event(
            "t1",
            true,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"final answer"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(msg_evt["phase"], "reply");
        assert_eq!(msg_evt["detail"], "已生成答复");
        assert_eq!(msg_evt["text"], "final answer");

        let ag_tool = parse_progress_event(
            "t2",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"ACTIVE","tool_name":"read_file","tool_input":{"path":"src/main.rs"}}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(ag_tool["phase"], "tool");
        assert!(ag_tool["log"].as_str().unwrap().contains("src/main.rs"));

        let ag_think = parse_progress_event(
            "t2",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"thought","text_delta":"plan next"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(ag_think["phase"], "thinking");
        assert_eq!(ag_think["delta"], "plan next");

        let mut ag_chars = 0usize;
        let d1 = parse_progress_event(
            "t2",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Hel"}}"#,
            &mut ag_chars,
            &mut last_emit,
        )
        .unwrap();
        let d2 = parse_progress_event(
            "t2",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"lo"}}"#,
            &mut ag_chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(d1["delta"], "Hel");
        assert_eq!(d2["delta"], "lo");

        let mut ol_chars = 0usize;
        let ol1 = parse_ollama_progress("t3", r#"{"response":"A"}"#, &mut ol_chars).unwrap();
        let ol2 = parse_ollama_progress("t3", r#"{"response":"B","done":true}"#, &mut ol_chars).unwrap();
        assert_eq!(ol1["delta"], "A");
        assert_eq!(ol2["delta"], "B");
        let stream_out = b"{\"response\":\"A\"}\n{\"response\":\"B\",\"done\":true}\n";
        assert_eq!(response(stream_out, b"", false).unwrap(), "AB");
    }

    #[test]
    fn resolve_ag_online_defaults_to_true_and_respects_explicit_false() {
        assert!(resolve_ag_online(None));
        assert!(resolve_ag_online(Some(true)));
        assert!(!resolve_ag_online(Some(false)));

        let p = env::current_dir().unwrap();
        let dir = workspace::validate(p.to_str().unwrap()).unwrap();
        let default_ro = ag_docker_net(
            2,
            &dir,
            false,
            "local.aihub.board=default-net",
            None,
            None,
            resolve_ag_online(None),
        )
        .unwrap();
        let dargs: Vec<_> = default_ro
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!dargs.contains(&"--network=none".to_string()));
        assert!(dargs.iter().any(|a| a.ends_with("target=/workspace,readonly")));
        assert!(dargs.contains(&AG_DOCKER_READONLY_SETTINGS.to_string()));

        let opt_out_ro = ag_docker_net(
            2,
            &dir,
            false,
            "local.aihub.board=optout-net",
            None,
            None,
            resolve_ag_online(Some(false)),
        )
        .unwrap();
        let oargs: Vec<_> = opt_out_ro
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(oargs.contains(&"--network=none".to_string()));
    }

    #[test]
    fn parse_ag_models_output_handles_columns_tabs_ansi_and_ignores_spinners() {
        let raw = "\r\x1b[2K⠋ Fetching available models...\r\n\
                   Warning: CLI update available\n\
                   Available models:\n\
                   \x1b[36mgemini-4-neon-high\x1b[0m             Gemini 4 Neon (High)\n\
                   gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n\
                   gemini-4-neon-high\tDuplicate Should Be Ignored\n\
                   - gemini-4-hydrogen-medium  Gemini 4 Hydrogen (Medium)\n\
                   {\"event\":\"error\",\"message\":\"noise\"}\n\
                   error: transient\n";
        let entries = parse_ag_models_output(raw);
        assert_eq!(
            entries,
            vec![
                AgModelEntry {
                    id: "gemini-4-neon-high".into(),
                    label: "Gemini 4 Neon (High)".into(),
                },
                AgModelEntry {
                    id: "gemini-pro-orchestrator-neon".into(),
                    label: "Orchestrator (Neon)".into(),
                },
                AgModelEntry {
                    id: "gemini-4-hydrogen-medium".into(),
                    label: "Gemini 4 Hydrogen (Medium)".into(),
                },
            ]
        );
        assert_eq!(
            format_ag_models_output(&entries),
            "gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-pro-orchestrator-neon\tOrchestrator (Neon)\ngemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)"
        );
        assert!(parse_ag_models_output("\r⠋ Fetching available models...\n").is_empty());
    }

    #[test]
    fn ag_model_resolution_sanitizes_polluted_and_maps_labels_and_fallbacks() {
        assert_eq!(
            sanitize_requested_ag_model(Some("⠋ Fetching available models...")).unwrap(),
            None
        );
        assert_eq!(
            sanitize_requested_ag_model(Some("Fetching available models...")).unwrap(),
            None
        );
        assert_eq!(sanitize_requested_ag_model(Some("   ")).unwrap(), None);
        assert!(sanitize_requested_ag_model(Some("--bad-flag")).is_err());

        let paid_entries = parse_ag_models_output(
            "gemini-4-neon-high             Gemini 4 Neon (High)\n\
             gemini-4-neon-medium           Gemini 4 Neon (Medium)\n\
             gemini-pro-orchestrator-neon   Orchestrator (Neon)\n\
             gemini-4-hydrogen-medium       Gemini 4 Hydrogen (Medium)\n",
        );
        assert_eq!(
            resolve_catalog_match("Gemini 4 Neon (High)", &paid_entries).as_deref(),
            Some("gemini-4-neon-high")
        );
        assert_eq!(
            resolve_catalog_match("gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)", &paid_entries)
                .as_deref(),
            Some("gemini-4-hydrogen-medium")
        );
        assert_eq!(
            pick_preferred_ag_model(&paid_entries, None).as_deref(),
            Some("gemini-pro-orchestrator-neon")
        );
        assert_eq!(
            pick_preferred_ag_model(&paid_entries, Some("gemini-pro-orchestrator-neon")).as_deref(),
            Some("gemini-4-neon-medium")
        );

        let free_entries = parse_ag_models_output(
            "gemini-4-hydrogen-low          Gemini 4 Hydrogen (Low)\n\
             gemini-4-hydrogen-medium       Gemini 4 Hydrogen (Medium)\n",
        );
        assert_eq!(
            pick_preferred_ag_model(&free_entries, None).as_deref(),
            Some("gemini-4-hydrogen-medium")
        );
        assert_eq!(
            pick_preferred_ag_model(
                &[AgModelEntry {
                    id: "gemini-4-hydrogen-medium".into(),
                    label: String::new(),
                }],
                Some("gemini-4-hydrogen-medium"),
            ),
            None
        );
    }

    #[test]
    fn ag_error_classification_and_agy_error_json_extraction() {
        let stderr = "\r⠋ Fetching available models...\n\
                      AGY_ERROR: {\"short_error\":\"failed to construct executor: plan model not specified; you must specify a valid model\",\"status\":\"UNKNOWN\",\"error_code\":2,\"code_kind\":\"grpc\"}\n\
                      \r⠙ Fetching available models...";
        let hint = stderr_hint(stderr.as_bytes()).unwrap();
        assert_eq!(
            hint,
            "failed to construct executor: plan model not specified; you must specify a valid model"
        );
        assert!(is_ag_model_error(&hint));
        assert!(!is_ag_auth_error(&hint));

        let stdout = br#"{"event":"result","result":{"status":"ERROR","error":{"message":"invalid model selection: bad-model"}}}"#;
        let out_err = ag_failure_detail(stdout, b"", "fallback");
        assert_eq!(out_err, "invalid model selection: bad-model");
        assert!(is_ag_model_error(&out_err));

        let auth_err = "not signed in; please run agy login";
        assert!(is_ag_auth_error(auth_err));
        assert!(!is_ag_model_error(auth_err));
    }

    #[test]
    fn ag_models_docker_command_sets_no_color_and_hardening_flags() {
        let cmd = ag_models_docker_command(2);
        let args: Vec<_> = cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!args.contains(&"--network=none".to_string()));
        assert!(args.contains(&"--init".to_string()));
        assert!(args.contains(&"--cap-drop=ALL".to_string()));
        assert!(args.contains(&"--security-opt=no-new-privileges".to_string()));
        assert!(args.contains(&"aihub-agy-home-2:/home/coach".to_string()));
        let img_pos = args.iter().position(|a| a == IMAGE).unwrap();
        let no_color_pos = args.windows(2).position(|w| w == ["-e", "NO_COLOR=1"]).unwrap();
        let host_pos = args
            .iter()
            .position(|a| a == DOCKER_HOST_GATEWAY_ARG)
            .unwrap();
        assert!(no_color_pos < img_pos);
        assert!(host_pos < img_pos);
        assert_eq!(&args[img_pos..], &[IMAGE.to_string(), "models".to_string()]);
    }

    #[test]
    fn ag_model_cache_stores_returns_and_invalidates() {
        let slot_key = "agy:999";
        let sample = vec![AgModelEntry {
            id: "gemini-4-hydrogen-medium".into(),
            label: "Gemini 4 Hydrogen (Medium)".into(),
        }];
        store_cached_ag_models(slot_key, &sample);
        assert_eq!(cached_ag_models(slot_key).unwrap(), sample);
        invalidate_ag_model_cache(Some(999));
        assert!(cached_ag_models(slot_key).is_none());
    }

    #[test]
    fn reconcile_ag_model_and_effort_avoids_cli_conflicts() {
        let catalog = parse_ag_models_output(
            "gemini-4-neon-high             Gemini 4 Neon (High)\n\
             gemini-4-neon-medium           Gemini 4 Neon (Medium)\n\
             gemini-pro-orchestrator-neon   Orchestrator (Neon)\n\
             claude-opus-5-5-high           Claude Opus 5.5 (High)\n",
        );

        assert_eq!(
            reconcile_ag_model_and_effort(Some("gemini-pro-orchestrator-neon"), Some("high"), Some(&catalog)),
            (Some("gemini-pro-orchestrator-neon".into()), None)
        );
        assert_eq!(
            reconcile_ag_model_and_effort(Some("Gemini 4 Neon (High)"), Some("medium"), Some(&catalog)),
            (Some("Gemini 4 Neon (High)".into()), None)
        );
        assert_eq!(
            reconcile_ag_model_and_effort(Some("gemini-4-neon-medium"), Some("high"), Some(&catalog)),
            (Some("gemini-4-neon-high".into()), None)
        );
        assert_eq!(
            reconcile_ag_model_and_effort(Some("claude-opus-5-5-high"), Some("xhigh"), Some(&catalog)),
            (Some("claude-opus-5-5-high".into()), None)
        );
        assert_eq!(
            reconcile_ag_model_and_effort(Some("gemini-4-neon"), Some("high"), Some(&catalog)),
            (Some("gemini-4-neon".into()), Some("high".into()))
        );
        assert_eq!(
            pick_preferred_ag_model_for_effort(&catalog, None, Some("medium")).as_deref(),
            Some("gemini-4-neon-medium")
        );
        assert!(is_ag_effort_error("--model gemini-4-neon-high conflicts with --effort=low"));
        assert!(is_ag_effort_error("--effort is not supported for model \"gemini-pro-orchestrator-neon\""));
        assert!(is_ag_session_not_found("error: conversation \"abc\" not found"));
        assert!(!is_ag_model_error("error: conversation \"abc\" not found"));
    }

    #[test]
    fn extract_tool_detail_and_failed_result_handle_agy_v1531_events() {
        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let tool_evt = parse_progress_event(
            "t-ag",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"run_command","tool_info":{"parameters":{"command":"ls -la /workspace"},"output":"ok"}}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(tool_evt["phase"], "tool_done");
        assert!(tool_evt["log"].as_str().unwrap().contains("ls -la /workspace"));

        let err_res = parse_progress_event(
            "t-ag",
            false,
            r#"{"event":"result","conversation_id":"conv-err-1","result":{"status":"ERROR","error":{"message":"invalid model selection"}}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        assert_eq!(err_res["phase"], "error");
        assert!(err_res["log"].as_str().unwrap().contains("invalid model selection"));
    }

    #[test]
    fn ag_docker_net_passes_no_color_and_proxy_envs_when_online() {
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

        let _lock = toolchain::lock_recover(&TEST_ENV_LOCK);
        let all_keys = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
        ];
        let _guard = ProxyEnvGuard {
            saved: all_keys.iter().map(|&k| (k, env::var_os(k))).collect(),
        };
        for k in all_keys {
            env::remove_var(k);
        }
        env::set_var("HTTP_PROXY", "http://LOCALHOST:7897/proxy");
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:7890");
        env::set_var("http_proxy", "http://[::1]:7891");
        env::set_var("https_proxy", "http://proxy.corp.local:8080/pac");
        env::set_var("NO_PROXY", "localhost,127.0.0.1");

        let p = env::current_dir().unwrap();
        let dir = workspace::validate(p.to_str().unwrap()).unwrap();
        let online_cmd =
            ag_docker_net(2, &dir, false, "local.aihub.board=proxy-on", None, None, true).unwrap();
        let offline_cmd =
            ag_docker_net(2, &dir, false, "local.aihub.board=proxy-off", None, None, false).unwrap();

        let on_args: Vec<_> = online_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let off_args: Vec<_> = offline_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(on_args.windows(2).any(|w| w == ["-e", "NO_COLOR=1"]));
        assert!(on_args.contains(&DOCKER_HOST_GATEWAY_ARG.to_string()));
        assert!(on_args
            .windows(2)
            .any(|w| w == ["-e", "HTTP_PROXY=http://host.docker.internal:7897/proxy"]));
        assert!(on_args
            .windows(2)
            .any(|w| w == ["-e", "HTTPS_PROXY=http://host.docker.internal:7890"]));
        assert!(on_args
            .windows(2)
            .any(|w| w == ["-e", "http_proxy=http://host.docker.internal:7891"]));
        assert!(on_args
            .windows(2)
            .any(|w| w == ["-e", "https_proxy=http://proxy.corp.local:8080/pac"]));
        assert!(on_args
            .windows(2)
            .any(|w| w == ["-e", "NO_PROXY=localhost,127.0.0.1"]));
        assert!(!on_args.windows(2).any(|w| w == ["-e", "HTTPS_PROXY"]));

        assert!(off_args.contains(&"--network=none".to_string()));
        assert!(!off_args.contains(&DOCKER_HOST_GATEWAY_ARG.to_string()));
        assert!(!off_args.iter().any(|a| {
            a.starts_with("HTTPS_PROXY")
                || a.starts_with("HTTP_PROXY")
                || a.starts_with("https_proxy")
                || a.starts_with("http_proxy")
                || a.starts_with("NO_PROXY")
                || a.starts_with("no_proxy")
        }));

        let models_cmd = ag_models_docker_command(2);
        let models_args: Vec<_> = models_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(models_args.contains(&DOCKER_HOST_GATEWAY_ARG.to_string()));
        assert!(models_args
            .windows(2)
            .any(|w| w == ["-e", "HTTPS_PROXY=http://host.docker.internal:7890"]));
        assert!(models_args
            .windows(2)
            .any(|w| w == ["-e", "http_proxy=http://host.docker.internal:7891"]));
    }

    #[test]
    fn rewrite_docker_proxy_url_handles_loopback_and_non_loopback() {
        assert_eq!(
            rewrite_docker_proxy_url("http://127.0.0.1:7890").as_deref(),
            Some("http://host.docker.internal:7890")
        );
        assert_eq!(
            rewrite_docker_proxy_url("https://127.0.0.1:8443/v1?x=1").as_deref(),
            Some("https://host.docker.internal:8443/v1?x=1")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://LOCALHOST:7897/proxy").as_deref(),
            Some("http://host.docker.internal:7897/proxy")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://LocalHost").as_deref(),
            Some("http://host.docker.internal")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://[::1]:7890").as_deref(),
            Some("http://host.docker.internal:7890")
        );
        assert_eq!(
            rewrite_docker_proxy_url("https://[::1]:8443/pac").as_deref(),
            Some("https://host.docker.internal:8443/pac")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://[0:0:0:0:0:0:0:1]:7890").as_deref(),
            Some("http://host.docker.internal:7890")
        );
        assert_eq!(
            rewrite_docker_proxy_url("socks5://[::1]:1080").as_deref(),
            Some("socks5://host.docker.internal:1080")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://user:localhost@127.0.0.1:7890/p").as_deref(),
            Some("http://user:localhost@host.docker.internal:7890/p")
        );
        // Non-loopback hosts must pass through untouched, even if credentials/paths look like loopback
        assert_eq!(
            rewrite_docker_proxy_url("http://192.168.1.50:8080").as_deref(),
            Some("http://192.168.1.50:8080")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://[2001:db8::1]:7890").as_deref(),
            Some("http://[2001:db8::1]:7890")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://localhost.corp.local:8080").as_deref(),
            Some("http://localhost.corp.local:8080")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://user:127.0.0.1@proxy.corp.local:8080/localhost")
                .as_deref(),
            Some("http://user:127.0.0.1@proxy.corp.local:8080/localhost")
        );
        assert_eq!(rewrite_docker_proxy_url("   "), None);
        assert_eq!(rewrite_docker_proxy_url("http://127.0.0.1:7890\nbad"), None);
    }

    #[test]
    fn parse_windows_system_proxy_and_fallback_mapping() {
        let single = parse_windows_system_proxy(
            "127.0.0.1:7897",
            Some("localhost;127.*;192.168.*;<local>"),
        )
        .unwrap();
        assert_eq!(
            single.http_proxy.as_deref(),
            Some("http://host.docker.internal:7897")
        );
        assert_eq!(
            single.https_proxy.as_deref(),
            Some("http://host.docker.internal:7897")
        );
        assert_eq!(single.no_proxy.as_deref(), Some("localhost,127.*,192.168.*"));

        let proto_map = parse_windows_system_proxy(
            "http=127.0.0.1:7890;https=LOCALHOST:7891;socks=[::1]:1080",
            Some("*.internal; <local>"),
        )
        .unwrap();
        assert_eq!(
            proto_map.http_proxy.as_deref(),
            Some("http://host.docker.internal:7890")
        );
        assert_eq!(
            proto_map.https_proxy.as_deref(),
            Some("http://host.docker.internal:7891")
        );
        assert_eq!(proto_map.no_proxy.as_deref(), Some("*.internal"));

        let winhttp_space = parse_windows_system_proxy(
            "http=127.0.0.1:8080 https=10.0.0.5:8080",
            Some("*.corp.local <local>"),
        )
        .unwrap();
        assert_eq!(
            winhttp_space.http_proxy.as_deref(),
            Some("http://host.docker.internal:8080")
        );
        assert_eq!(
            winhttp_space.https_proxy.as_deref(),
            Some("http://10.0.0.5:8080")
        );
        assert_eq!(winhttp_space.no_proxy.as_deref(), Some("*.corp.local"));

        let socks_only = parse_windows_system_proxy("socks=[::1]:1080", Some("<local>")).unwrap();
        assert_eq!(
            socks_only.http_proxy.as_deref(),
            Some("socks5://host.docker.internal:1080")
        );
        assert_eq!(
            socks_only.https_proxy.as_deref(),
            Some("socks5://host.docker.internal:1080")
        );
        assert_eq!(socks_only.no_proxy, None);

        assert_eq!(parse_windows_system_proxy("   ", None), None);

        let fallback_pairs = collect_docker_proxy_envs(|_| None, || Some(single.clone()));
        assert_eq!(
            fallback_pairs,
            vec![
                ("HTTP_PROXY", "http://host.docker.internal:7897".to_string()),
                ("http_proxy", "http://host.docker.internal:7897".to_string()),
                ("HTTPS_PROXY", "http://host.docker.internal:7897".to_string()),
                ("https_proxy", "http://host.docker.internal:7897".to_string()),
                ("NO_PROXY", "localhost,127.*,192.168.*".to_string()),
                ("no_proxy", "localhost,127.*,192.168.*".to_string()),
            ]
        );

        let env_wins = collect_docker_proxy_envs(
            |k| match k {
                "HTTPS_PROXY" => Some("http://[::1]:9000".into()),
                _ => None,
            },
            || panic!("system proxy fallback must not run when proxy env var is set"),
        );
        assert_eq!(
            env_wins,
            vec![("HTTPS_PROXY", "http://host.docker.internal:9000".to_string())]
        );

        let keep_env_no_proxy = collect_docker_proxy_envs(
            |k| match k {
                "NO_PROXY" => Some("10.0.0.0/8".into()),
                _ => None,
            },
            || Some(single),
        );
        assert!(keep_env_no_proxy.contains(&("NO_PROXY", "10.0.0.0/8".to_string())));
        assert!(!keep_env_no_proxy.iter().any(|(k, _)| *k == "no_proxy"));
    }

    #[test]
    fn redact_proxy_credentials_masks_userinfo_across_error_and_log_paths() {
        let raw = "dial tcp via http://alice:s3cr3t@127.0.0.1:7890 and https://bob:pw%40@[::1]:8443/pac; mail user@example.com; https://example.com/@me";
        let redacted = redact_proxy_credentials(raw);
        assert!(!redacted.contains("s3cr3t"));
        assert!(!redacted.contains("pw%40"));
        assert!(!redacted.contains("alice:"));
        assert!(redacted.contains("http://[redacted]@127.0.0.1:7890"));
        assert!(redacted.contains("https://[redacted]@[::1]:8443/pac"));
        assert!(redacted.contains("user@example.com"));
        assert!(redacted.contains("https://example.com/@me"));

        let hint = stderr_hint(b"proxyconnect tcp: http://alice:s3cr3t@host.docker.internal:7890: connection refused\n").unwrap();
        assert!(!hint.contains("s3cr3t"), "got: {hint}");
        assert!(hint.contains("http://[redacted]@host.docker.internal:7890"));

        let detail = ag_failure_detail(
            br#"{"event":"result","result":{"status":"ERROR","error":{"message":"connect http://bob:topsecret@proxy.local:3128 failed"}}}"#,
            b"",
            "fallback",
        );
        assert!(!detail.contains("topsecret"), "got: {detail}");
        assert!(detail.contains("http://[redacted]@proxy.local:3128"));

        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let evt = parse_progress_event(
            "t-sec",
            false,
            r#"{"event":"error","message":"socks5://tok:pass@host.docker.internal:1080 failed"}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        let log_str = evt["log"].as_str().unwrap();
        assert!(!log_str.contains("tok:pass"), "got: {log_str}");
        assert!(log_str.contains("socks5://[redacted]@host.docker.internal:1080"));
    }

    #[test]
    fn login_warmup_obeys_check_gate_and_formats_models() {
        let invalid = run_login_warmup_with(
            0,
            || Ok(()),
            |_| panic!("invalid slot must not fetch"),
            |_| {},
        );
        assert_eq!(invalid["ok"], false);

        let blocked = run_login_warmup_with(
            2,
            || Err("账号安全中心已暂停全部账号操作".into()),
            |_| panic!("blocked gate must not fetch"),
            |_| {},
        );
        assert_eq!(blocked["ok"], false);
        assert_eq!(blocked["blocked"], true);

        let ok_res = run_login_warmup_with(
            2,
            || Ok(()),
            |slot| {
                assert_eq!(slot, "agy:2");
                Ok(vec![
                    AgModelEntry {
                        id: "gemini-4-neon-medium".into(),
                        label: "Gemini 4 Neon (Medium)".into(),
                    },
                    AgModelEntry {
                        id: "gemini-4-hydrogen-high".into(),
                        label: "Gemini 4 Hydrogen (High)".into(),
                    },
                ])
            },
            |_| {},
        );
        assert_eq!(ok_res["ok"], true);
        assert_eq!(ok_res["slot"], "agy:2");
        assert_eq!(ok_res["n"], 2);
        assert_eq!(ok_res["count"], 2);
        let models_text = ok_res["models"].as_str().unwrap();
        assert!(models_text.contains("gemini-4-neon-medium\tGemini 4 Neon (Medium)"));
        assert!(models_text.contains("gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)"));

        let gate_calls = std::sync::atomic::AtomicUsize::new(0);
        let invalidated = std::sync::atomic::AtomicU32::new(0);
        let mid_flight_blocked = run_login_warmup_with(
            3,
            || {
                if gate_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    Ok(())
                } else {
                    Err("账号安全中心已暂停全部账号操作".into())
                }
            },
            |_| {
                Ok(vec![AgModelEntry {
                    id: "gemini-4-neon-medium".into(),
                    label: String::new(),
                }])
            },
            |slot_num| {
                invalidated.store(slot_num, Ordering::SeqCst);
            },
        );
        assert_eq!(mid_flight_blocked["ok"], false);
        assert_eq!(mid_flight_blocked["blocked"], true);
        assert_eq!(invalidated.load(Ordering::SeqCst), 3);

        let redacted_err = run_login_warmup_with(
            4,
            || Ok(()),
            |_| Err("connect http://alice:s3cr3t@host.docker.internal:7890 failed".into()),
            |_| {},
        );
        assert_eq!(redacted_err["ok"], false);
        let err_str = redacted_err["error"].as_str().unwrap();
        assert!(!err_str.contains("s3cr3t"), "got: {err_str}");
        assert!(err_str.contains("http://[redacted]@host.docker.internal:7890"));
    }

    #[test]
    fn env_check_runs_five_checks_in_parallel_and_aggregates_traffic_lights() {
        let sync = Arc::new((Mutex::new(0usize), std::sync::Condvar::new()));
        let sync_wait = |sync: &Arc<(Mutex<usize>, std::sync::Condvar)>| {
            let (lock, cv) = &**sync;
            let mut count = lock.lock().unwrap();
            *count += 1;
            if *count == 5 {
                cv.notify_all();
                return true;
            }
            let (guard, timeout) = cv
                .wait_timeout_while(count, Duration::from_secs(2), |c| *c < 5)
                .unwrap();
            !timeout.timed_out() && *guard == 5
        };

        let s1 = sync.clone();
        let s2 = sync.clone();
        let s3 = sync.clone();
        let s4 = sync.clone();
        let s5 = sync.clone();

        let report = run_env_check_with(
            "agy:2",
            true,
            Some("C:\\Projects\\demo"),
            true,
            "HTTPS_PROXY=http://[redacted]@host.docker.internal:7897",
            move || {
                assert!(sync_wait(&s1), "checks did not execute in parallel");
                EnvCheckItem::make(
                    "docker_engine",
                    "Docker Desktop Linux 引擎",
                    CheckStatus::Green,
                    "Linux 引擎运行中",
                    "Server.Os = linux",
                    "",
                )
            },
            move || {
                assert!(sync_wait(&s2), "checks did not execute in parallel");
                EnvCheckItem::make(
                    "docker_image",
                    "镜像版本 (aihub-agy:017)",
                    CheckStatus::Green,
                    "已就绪 (aihub-agy:017)",
                    "ID abcdef123456",
                    "",
                )
            },
            move || {
                assert!(sync_wait(&s3), "checks did not execute in parallel");
                EnvCheckItem::make(
                    "slot_auth",
                    "所选槽位登录态",
                    CheckStatus::Green,
                    "agy:2 已登录 (u@example.com)",
                    "Signed in as u@example.com",
                    "",
                )
            },
            move || {
                assert!(sync_wait(&s4), "checks did not execute in parallel");
                let mut item = EnvCheckItem::make(
                    "ag_models",
                    "agy models 连通性",
                    CheckStatus::Green,
                    "连通正常 · 1 个可用模型",
                    "可用示例：gemini-4-neon-medium",
                    "",
                );
                item.models_raw = Some("gemini-4-neon-medium\tGemini 4 Neon (Medium)".into());
                item.models_count = Some(1);
                item
            },
            move || {
                assert!(sync_wait(&s5), "checks did not execute in parallel");
                EnvCheckItem::make(
                    "workspace_mount",
                    "工作区挂载权限",
                    CheckStatus::Green,
                    "挂载权限正常",
                    "C:\\Projects\\demo",
                    "",
                )
            },
        );

        assert_eq!(report["overall"], "green");
        assert_eq!(report["slot"], "agy:2");
        assert_eq!(report["proxyActive"], true);
        let items = report["items"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        assert_eq!(
            items.iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(),
            vec![
                "docker_engine",
                "docker_image",
                "slot_auth",
                "ag_models",
                "workspace_mount",
            ]
        );
        assert_eq!(items[3]["modelsCount"], 1);

        let yellow_report = run_env_check_with(
            "agy:1",
            true,
            None,
            false,
            "直连",
            || EnvCheckItem::make("docker_engine", "e", CheckStatus::Green, "ok", "", ""),
            || EnvCheckItem::make("docker_image", "i", CheckStatus::Green, "ok", "", ""),
            || EnvCheckItem::make("slot_auth", "a", CheckStatus::Green, "ok", "", ""),
            || EnvCheckItem::make("ag_models", "m", CheckStatus::Green, "ok", "", ""),
            || EnvCheckItem::make("workspace_mount", "w", CheckStatus::Yellow, "ro", "", ""),
        );
        assert_eq!(yellow_report["overall"], "yellow");

        let red_report = run_env_check_with(
            "agy:1",
            true,
            None,
            false,
            "直连",
            || EnvCheckItem::make("docker_engine", "e", CheckStatus::Red, "down", "Docker Desktop 未连接", ""),
            || EnvCheckItem::make("docker_image", "i", CheckStatus::Red, "err", "cannot connect to pipe/dockerDesktopLinuxEngine", ""),
            || EnvCheckItem::make("slot_auth", "a", CheckStatus::Red, "err", "Docker 不可用", ""),
            || EnvCheckItem::make("ag_models", "m", CheckStatus::Red, "err", "Docker Desktop 未启动", ""),
            || EnvCheckItem::make("workspace_mount", "w", CheckStatus::Yellow, "wait", "", ""),
        );
        assert_eq!(red_report["overall"], "red");
        assert_eq!(red_report["items"][1]["summary"], "Docker 未就绪，无法校验镜像");
        assert_eq!(red_report["items"][2]["summary"], "Docker 未就绪，无法检测槽位登录态");
        assert_eq!(red_report["items"][3]["summary"], "Docker 未就绪，无法检测 agy models");
    }

    #[test]
    fn env_check_evaluates_engine_image_auth_mount_and_commands() {
        assert_eq!(
            resolve_env_check_target_with(Some("agy:3"), || Ok(vec![1]), || true),
            EnvCheckTarget::Docker(3)
        );
        assert_eq!(
            resolve_env_check_target_with(Some("agy:local"), || Ok(vec![1]), || false),
            EnvCheckTarget::Local
        );
        assert_eq!(
            resolve_env_check_target_with(Some("codex"), || Ok(vec![2, 4]), || true),
            EnvCheckTarget::Docker(2)
        );
        assert_eq!(
            resolve_env_check_target_with(None, || Ok(vec![]), || true),
            EnvCheckTarget::Local
        );
        assert!(matches!(
            resolve_env_check_target_with(Some("agy:9"), || Ok(vec![1]), || true),
            EnvCheckTarget::Invalid(_)
        ));

        let ok_engine = evaluate_docker_engine_probe(Ok(ExecOutput {
            stdout: b"linux|27.4.0\n".to_vec(),
            stderr: vec![],
        }));
        assert_eq!(ok_engine.status, CheckStatus::Green);
        assert!(ok_engine.summary.contains("27.4.0"));

        let win_engine = evaluate_docker_engine_probe(Ok(ExecOutput {
            stdout: b"windows|27.4.0\n".to_vec(),
            stderr: vec![],
        }));
        assert_eq!(win_engine.status, CheckStatus::Red);
        assert!(win_engine.summary.contains("windows"));

        let ok_img = evaluate_docker_image_probe(
            Ok(ExecOutput {
                stdout: b"sha256:1234567890abcdef|2026-12-14T10:00:00Z\n".to_vec(),
                stderr: vec![],
            }),
            vec![],
        );
        assert_eq!(ok_img.status, CheckStatus::Green);
        assert!(ok_img.detail.contains("1234567890ab"));

        let stale_img = evaluate_docker_image_probe(
            Err(ExecError {
                message: "Error: No such image: aihub-agy:017".into(),
                stdout: vec![],
                stderr: b"Error: No such image: aihub-agy:017".to_vec(),
            }),
            vec!["aihub-agy:016".into()],
        );
        assert_eq!(stale_img.status, CheckStatus::Red);
        assert!(stale_img.summary.contains("镜像过期"));
        assert!(stale_img.detail.contains("aihub-agy:016"));

        let signed = parse_ag_login_status_output(
            b"\x1b[32mSigned in as dev@example.com\x1b[0m\n",
            b"",
            true,
            "",
            "agy:2",
        );
        assert_eq!(signed.status, CheckStatus::Green);
        assert!(signed.summary.contains("dev@example.com"));

        let signed_out = parse_ag_login_status_output(
            b"Not signed in\n",
            b"",
            false,
            "not signed in",
            "agy:2",
        );
        assert_eq!(signed_out.status, CheckStatus::Red);

        let verify_req = parse_ag_login_status_output(
            b"",
            b"Security verification required (CAPTCHA)\n",
            false,
            "captcha",
            "agy:2",
        );
        assert_eq!(verify_req.status, CheckStatus::Red);
        assert!(verify_req.summary.contains("安全验证"));

        let mount_ok = evaluate_workspace_mount_probe(
            Ok(ExecOutput {
                stdout: vec![],
                stderr: vec![],
            }),
            "C:\\Projects\\demo",
            false,
            false,
            Some(2),
        );
        assert_eq!(mount_ok.status, CheckStatus::Green);

        let mount_policy_ro = evaluate_workspace_mount_probe(
            Ok(ExecOutput {
                stdout: vec![],
                stderr: vec![],
            }),
            "C:\\Projects\\demo",
            true,
            false,
            Some(2),
        );
        assert_eq!(mount_policy_ro.status, CheckStatus::Yellow);

        let mount_denied = evaluate_workspace_mount_probe(
            Err(ExecError {
                message: "Mounts denied".into(),
                stdout: vec![],
                stderr: b"docker: Error response from daemon: Mounts denied: The path C:\\Projects\\demo is not shared from the host.".to_vec(),
            }),
            "C:\\Projects\\demo",
            false,
            false,
            Some(2),
        );
        assert_eq!(mount_denied.status, CheckStatus::Red);
        assert!(mount_denied.summary.contains("挂载权限被拒绝"));

        let (auth_cmd, auth_label) = slot_auth_docker_command(2, &ExistingTerminal::None);
        assert!(auth_label.is_some());
        let auth_args: Vec<_> = auth_cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(auth_args.contains(&"--pull=never".to_string()));
        assert!(auth_args.contains(&"--cap-drop=ALL".to_string()));
        assert!(auth_args.contains(&DOCKER_HOST_GATEWAY_ARG.to_string()));
        assert!(auth_args.contains(&"aihub-agy-home-2:/home/coach".to_string()));
        assert!(auth_args.ends_with(&[IMAGE.to_string(), "login".to_string(), "--status".to_string()]));

        let (exec_cmd, exec_label) = slot_auth_docker_command(
            2,
            &ExistingTerminal::Running("ef1b09668364db277b57e05ec38e2c49e874974c1e764b48bae4b5e7f6d17a53".into()),
        );
        assert!(exec_label.is_none());
        let exec_args: Vec<_> = exec_cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(exec_args.contains(&"exec".to_string()));
        assert!(exec_args.ends_with(&["agy".to_string(), "login".to_string(), "--status".to_string()]));

        let dir = workspace::validate(env::current_dir().unwrap().to_str().unwrap()).unwrap();
        let (ws_cmd, ws_label) = workspace_mount_probe_command(&dir).unwrap();
        assert!(ws_label.starts_with("local.aihub.check=ws-"));
        let ws_args: Vec<_> = ws_cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(ws_args.contains(&"--network=none".to_string()));
        assert!(ws_args.contains(&"--cap-drop=ALL".to_string()));
        assert!(ws_args.iter().any(|a| a.ends_with("target=/workspace,readonly")));
    }

    #[test]
    fn resolve_ag_timeout_mins_and_timeout_flags() {
        assert_eq!(resolve_ag_timeout_mins(None), None);
        assert_eq!(resolve_ag_timeout_mins(Some(0)), None);
        assert_eq!(resolve_ag_timeout_mins(Some(9)), Some(9));
        assert_eq!(resolve_ag_timeout_mins(Some(90)), Some(60));
        assert_eq!(ag_timeout_cli_spec(None), "0");
        assert_eq!(ag_timeout_cli_spec(Some(15)), "15m");
        assert_eq!(ag_outer_timeout(None), None);
        assert_eq!(ag_outer_timeout(Some(15)), Some(Duration::from_secs(960)));

        let mut default_cmd = Command::new("agy");
        ag_args(&mut default_cmd, false, false, None, None).unwrap();
        let def_args: Vec<_> = default_cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(def_args.windows(2).any(|w| w == ["--print-timeout", "0"]));

        let mut cmd = Command::new("agy");
        ag_args_with_timeout(&mut cmd, false, false, None, None, "20m").unwrap();
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|w| w == ["--print-timeout", "20m"]));

        let dir = workspace::validate(env::current_dir().unwrap().to_str().unwrap()).unwrap();
        let default_dcmd = ag_docker_net(
            2,
            &dir,
            false,
            "local.aihub.board=default-unlimited",
            None,
            None,
            true,
        )
        .unwrap();
        let def_dargs: Vec<_> = default_dcmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(def_dargs.windows(2).any(|w| w == ["--print-timeout", "0"]));

        let dcmd = ag_docker_net_with_timeout(
            2,
            &dir,
            false,
            "local.aihub.board=timeout-test",
            None,
            None,
            true,
            "25m",
        )
        .unwrap();
        let dargs: Vec<_> = dcmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(dargs.windows(2).any(|w| w == ["--print-timeout", "25m"]));
    }

    #[test]
    fn summarize_ag_stream_extracts_timeout_tools_thinking_and_conversation_id() {
        let ndjson = br#"{"event":"init","conversation_id":"5856cd93-1234-4abc-8def-112233445566","init":{"permission_mode":"always-proceed"}}
{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"thought","text_delta":"Need to inspect src/task_ai.rs"}}
{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"parameters":{"Path":"src/task_ai.rs"}}}}
{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"tool","tool_name":"invoke_subagent","tool_info":{"parameters":{"SubagentName":"researcher","Prompt":"audit board"}}}}
{"event":"result","result":{"conversation_id":"5856cd93-1234-4abc-8def-112233445566","status":"SUCCESS","response":"","finished_reason":"print_timeout"}}"#;
        let stderr = br#"AGY_ERROR: {"short_error":"print timeout after 9m0s with the turn still in progress; the response is partial","status":"DEADLINE_EXCEEDED","retryable":false,"reason":"print_timeout"}"#;

        let summary = summarize_ag_stream(ndjson, stderr);
        assert_eq!(
            summary.conversation_id.as_deref(),
            Some("5856cd93-1234-4abc-8def-112233445566")
        );
        assert_eq!(summary.tool_calls, 2);
        assert!(summary
            .last_tool
            .as_deref()
            .is_some_and(|t| t.contains("invoke_subagent") && t.contains("researcher")));
        assert!(summary
            .last_thinking
            .as_deref()
            .is_some_and(|t| t.contains("src/task_ai.rs")));
        assert!(summary.stderr_print_timeout);

        let err = ag_response(ndjson, stderr).unwrap_err();
        assert!(err.contains("执行超时"), "got: {err}");
        assert!(is_ag_timeout_failure(&summary, &err));
        assert!(!is_ag_model_error(&err));

        let diag = format_ag_timeout_diagnostics(&summary, 540);
        assert!(diag.contains("耗时 540s"), "got: {diag}");
        assert!(diag.contains("工具调用 2 次"), "got: {diag}");
        assert!(diag.contains("5856cd93-1234-4abc-8def-112233445566"), "got: {diag}");
    }

    #[test]
    fn rewrite_docker_proxy_url_handles_unspecified_and_extract_tool_detail_pascal_keys() {
        assert_eq!(
            rewrite_docker_proxy_url("http://0.0.0.0:7890").as_deref(),
            Some("http://host.docker.internal:7890")
        );
        assert_eq!(
            rewrite_docker_proxy_url("http://[::]:7890").as_deref(),
            Some("http://host.docker.internal:7890")
        );
        let su = json!({
            "step_type": "tool",
            "tool_name": "grep_search",
            "tool_info": {"parameters": {"SearchPath": "/workspace/src", "Query": "print_timeout"}}
        });
        let detail = extract_tool_detail(&su);
        assert_eq!(detail, "/workspace/src");
    }

    #[test]
    fn execute_unlimited_timeout_none_completes_and_cancels_cleanly() {
        let flag = AtomicBool::new(false);
        let mut ok_cmd = Command::new("cmd");
        ok_cmd.args(["/C", "echo unlimited ok"]);
        let out = execute_command_detail_with_timeout(ok_cmd, Vec::new(), &flag, None, |_| {}, |_| {})
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("unlimited ok"));

        let cancel_flag = AtomicBool::new(false);
        let trigger = cancel_flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            trigger.store(true, Ordering::SeqCst);
        });
        let mut slow_cmd = Command::new("powershell.exe");
        slow_cmd.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep -Seconds 20"]);
        let err = execute_command_detail_with_timeout(
            slow_cmd,
            Vec::new(),
            &cancel_flag,
            None,
            |_| {},
            |_| {},
        )
        .unwrap_err();
        assert!(err.message.contains("已停止"), "got: {}", err.message);
    }

    #[test]
    fn ai_progress_start_model_field_thinking_delta_tool_done_and_stderr_priority() {
        let start_evt = build_start_progress_event(
            "card-1",
            "agy:2",
            Some("gemini-4-neon-high"),
            Some("high"),
            false,
            r"D:\Repo\demo",
            Some("conv_1234567890abcd"),
            None,
        );
        assert_eq!(start_evt["id"], "card-1");
        assert_eq!(start_evt["model"], "agy:2");
        assert_eq!(start_evt["phase"], "start");
        let start_log = start_evt["log"].as_str().unwrap();
        assert!(start_log.contains("agy:2"));
        assert!(start_log.contains("gemini-4-neon-high"));
        assert!(start_log.contains("不限时"));
        assert!(start_log.contains("只读"));

        let timed_start = build_start_progress_event(
            "card-2",
            "agy:5",
            None,
            None,
            true,
            r"D:\Repo\demo",
            None,
            Some(30),
        );
        assert!(timed_start["log"].as_str().unwrap().contains("限 30m"));
        assert!(timed_start["log"].as_str().unwrap().contains("允许写入"));

        let mut chars = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let think_delta = parse_progress_event(
            "card-1",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"thinking","thinking_delta":"check edge"}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        let think_with_model = attach_progress_model(think_delta, "agy:2");
        assert_eq!(think_with_model["model"], "agy:2");
        assert_eq!(think_with_model["phase"], "thinking");
        assert_eq!(think_with_model["delta"], "check edge");
        assert!(think_with_model.get("log").is_none());

        let tool_done = parse_progress_event(
            "card-1",
            false,
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"read_file","tool_info":{"parameters":{"Path":"src/main.rs"},"output":"1561 lines"}}}"#,
            &mut chars,
            &mut last_emit,
        )
        .unwrap();
        let tool_log = tool_done["log"].as_str().unwrap();
        assert_eq!(tool_done["phase"], "tool_done");
        assert!(tool_log.contains("src/main.rs"));
        assert!(tool_log.contains("1561 lines"));

        let mut ol_chars = 0usize;
        let ol = attach_progress_model(
            parse_ollama_progress("card-3", r#"{"thinking":"hmm"}"#, &mut ol_chars).unwrap(),
            "ollama:qwen3",
        );
        assert_eq!(ol["model"], "ollama:qwen3");
        assert_eq!(ol["phase"], "thinking");
        assert_eq!(ol["delta"], "hmm");

        let mut err_last = Instant::now();
        assert!(prepare_stderr_event(
            "card-1",
            "agy:2",
            "⠋ Fetching available models...",
            &mut err_last,
            err_last + Duration::from_millis(10),
        )
        .is_none());
        assert!(prepare_stderr_event(
            "card-1",
            "agy:2",
            "harmless info within throttle",
            &mut err_last,
            err_last + Duration::from_millis(10),
        )
        .is_none());
        let prio = prepare_stderr_event(
            "card-1",
            "agy:2",
            "AGY_ERROR: {\"short_error\":\"bad request\"}",
            &mut err_last,
            err_last + Duration::from_millis(10),
        )
        .unwrap();
        assert_eq!(prio["model"], "agy:2");
        assert_eq!(prio["phase"], "stderr");
        assert!(prio["log"].as_str().unwrap().contains("AGY_ERROR:"));
    }
}
