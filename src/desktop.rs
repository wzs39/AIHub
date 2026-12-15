use super::*;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::HashMap,
    io::Write,
    sync::{Arc, LazyLock, Mutex},
};
use tauri::{ipc::Channel, menu::MenuBuilder, tray::TrayIconBuilder, Manager};
struct Pane {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
}
enum PaneSlot {
    Starting,
    Ready(Pane),
}
static PANES: LazyLock<Mutex<HashMap<u32, PaneSlot>>> = LazyLock::new(Default::default);
struct StartingGuard {
    n: u32,
    armed: bool,
}
impl StartingGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}
impl Drop for StartingGuard {
    fn drop(&mut self) {
        if self.armed {
            let mut panes = toolchain::lock_recover(&PANES);
            if matches!(panes.get(&self.n), Some(PaneSlot::Starting)) {
                panes.remove(&self.n);
            }
        }
    }
}
fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(10, 400),
        rows: rows.clamp(3, 150),
        ..Default::default()
    }
}
#[tauri::command]
pub async fn pane_start(
    n: u32,
    cols: u16,
    rows: u16,
    output: Channel<Value>,
    stock: Option<bool>,
) -> Result<(), String> {
    check_gate()?;
    let stock_mode = stock.unwrap_or(false);
    {
        let mut panes = toolchain::lock_recover(&PANES);
        if panes.contains_key(&n) {
            return Err("终端已存在".into());
        }
        panes.insert(n, PaneSlot::Starting);
    }
    let mut guard = StartingGuard { n, armed: true };
    let (c, _) = tauri::async_runtime::spawn_blocking(move || prepare_terminal_cmd(n, stock_mode))
        .await
        .map_err(|e| e.to_string())??;
    check_gate()?;
    if !matches!(toolchain::lock_recover(&PANES).get(&n), Some(PaneSlot::Starting)) {
        return Err("终端已取消".into());
    }
    let mut cmd = CommandBuilder::new(c.get_program());
    cmd.args(c.get_args());
    cmd.env_remove("DOCKER_CONTEXT");
    cmd.env_remove("DOCKER_HOST");
    let pty_size = size(cols, rows);
    let spawned = tauri::async_runtime::spawn_blocking(move || {
        let pair = native_pty_system()
            .openpty(pty_size)
            .map_err(|e| e.to_string())?;
        let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
        drop(pair.slave);
        Ok::<_, String>((pair.master, reader, writer, child))
    })
    .await
    .map_err(|e| e.to_string())??;
    let (master, mut reader, writer, mut child) = spawned;
    {
        let mut panes = toolchain::lock_recover(&PANES);
        if !matches!(panes.get(&n), Some(PaneSlot::Starting)) {
            drop(panes);
            let _ = child.kill();
            let _ = child.wait();
            return Err("终端已取消".into());
        }
        panes.insert(
            n,
            PaneSlot::Ready(Pane {
                master: Arc::new(Mutex::new(master)),
                writer: Arc::new(Mutex::new(writer)),
                killer: child.clone_killer(),
            }),
        );
        guard.disarm();
    }
    let mut pump_killer = child.clone_killer();
    std::thread::spawn(move || {
        let sink = output.clone();
        let pump = std::thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(count) = reader.read(&mut buf) {
                if count == 0 {
                    break;
                }
                if sink.send(json!(&buf[..count])).is_err() {
                    let _ = pump_killer.kill();
                    break;
                }
            }
        });
        let _ = child.wait();
        toolchain::lock_recover(&PANES).remove(&n);
        let _ = pump.join();
        let _ = output.send(Value::Null);
    });
    Ok(())
}
#[tauri::command]
pub fn pane_io(n: u32, data: String, this_cols: u16, rows: u16) -> Result<(), String> {
    let (master, writer) = {
        let panes = toolchain::lock_recover(&PANES);
        match panes.get(&n) {
            Some(PaneSlot::Ready(p)) => (p.master.clone(), p.writer.clone()),
            Some(PaneSlot::Starting) => return Err("终端正在启动".into()),
            None => return Err("终端已结束".into()),
        }
    };
    if this_cols > 0 {
        toolchain::lock_recover(&master)
            .resize(size(this_cols, rows))
            .map_err(|e| e.to_string())
    } else {
        toolchain::lock_recover(&writer)
            .write_all(data.as_bytes())
            .map_err(|e| e.to_string())
    }
}
pub fn cleanup() {
    let drained: Vec<_> = {
        let mut panes = toolchain::lock_recover(&PANES);
        panes.drain().collect()
    };
    for (_, slot) in drained {
        if let PaneSlot::Ready(mut p) = slot {
            let _ = p.killer.kill();
        }
    }
}
#[tauri::command]
pub async fn resources() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let out = docker()
            .creation_flags(0x08000000)
            .args([
                "stats",
                "--no-stream",
                "--format",
                "{{.Name}}   CPU {{.CPUPerc}}   RAM {{.MemUsage}}",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err("Docker 未就绪".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| l.starts_with("aihub-agy-"))
            .collect::<Vec<_>>()
            .join("\n"))
    })
    .await
    .map_err(|e| e.to_string())?
}
fn toggle(w: &tauri::WebviewWindow) {
    if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
        let _ = w.hide();
    } else {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
#[tauri::command]
pub fn view_mode(window: tauri::WebviewWindow, mode: String) -> Result<(), String> {
    if mode == "hide" {
        return window.hide().map_err(|e| e.to_string());
    }
    let mini = mode == "mini";
    let (a, b, c, d) = if mini {
        (425., 370., 510., 620.)
    } else {
        (750., 590., 970., 805.)
    };
    window
        .set_min_size(Some(tauri::LogicalSize::new(a, b)))
        .map_err(|e| e.to_string())?;
    window
        .set_size(tauri::LogicalSize::new(c, d))
        .map_err(|e| e.to_string())
}
#[link(name = "user32")]
extern "system" {
    fn RegisterHotKey(h: usize, id: i32, mods: u32, key: u32) -> i32;
    fn GetMessageW(msg: *mut usize, h: usize, low: u32, high: u32) -> i32;
}
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let menu = MenuBuilder::new(app)
        .text("show", "打开 AIHub")
        .text("quit", "退出")
        .build()?;
    let w = app.get_webview_window("main").unwrap();
    if std::env::args().any(|a| a == "--check-terminal") {
        let target = w.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let _ = target.eval("window.openPane(0)");
        });
    }
    listen_wake(w.clone());
    let holder = w.clone();
    TrayIconBuilder::new()
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/icon.ico"
        ))?)
        .tooltip("AIHub · Ctrl+Alt+H")
        .menu(&menu)
        .on_menu_event(move |_, e| {
            if e.id().as_ref() == "quit" {
                let _ = holder.close();
            } else {
                let _ = holder.show();
                let _ = holder.unminimize();
                let _ = holder.set_focus();
            }
        })
        .build(app)?;
    std::thread::spawn(move || unsafe {
        if RegisterHotKey(0, 42, 0x4003, 0x48) == 0 {
            let _ = w.set_title("AIHub 0.32 · Ctrl+Alt+H 已占用");
            return;
        }
        let mut msg = [0usize; 12];
        while GetMessageW(msg.as_mut_ptr(), 0, 0x312, 0x312) > 0 {
            toggle(&w)
        }
    });
    Ok(())
}
#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn terminal_docker_help() {
        let c = docker();
        let mut cmd = CommandBuilder::new(c.get_program());
        cmd.args(c.get_args());
        cmd.args([
            "run",
            "--rm",
            "--pull=never",
            "--init",
            "-it",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "-e",
            "PATH=/home/coach/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            IMAGE,
            "--help",
        ]);
        let pair = native_pty_system().openpty(size(100, 30)).unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut input = pair.master.take_writer().unwrap();
        let reader = std::thread::spawn(move || {
            let mut data = vec![];
            let mut chunk = [0; 4096];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if chunk[..n].windows(4).any(|s| s == b"\x1b[6n") {
                    let _ = input.write_all(b"\x1b[1;1R");
                }
                data.extend_from_slice(&chunk[..n]);
            }
            data
        });
        for _ in 0..100 {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if child.try_wait().unwrap().is_none() {
            let _ = child.kill();
            panic!("docker help timeout")
        }
        assert!(child.wait().unwrap().success());
        drop(pair.master);
        assert!(String::from_utf8_lossy(&reader.join().unwrap()).contains("usage"));
    }
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attr: usize, manual: i32, initial: i32, name: *const u16) -> usize;
    fn GetLastError() -> u32;
    fn SetEvent(handle: usize) -> i32;
    fn WaitForSingleObject(handle: usize, millis: u32) -> u32;
}
static WAKE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
pub fn primary_instance() -> bool {
    let name: Vec<_> = "Local\\AIHubLite.ShowWindow\0".encode_utf16().collect();
    unsafe {
        let handle = CreateEventW(0, 0, 0, name.as_ptr());
        let error = GetLastError();
        if handle == 0 {
            return false;
        }
        if error == 183 {
            SetEvent(handle);
            return false;
        }
        let _ = WAKE.set(handle);
    }
    true
}
fn listen_wake(w: tauri::WebviewWindow) {
    let handle = *WAKE.get().unwrap();
    std::thread::spawn(move || {
        while unsafe { WaitForSingleObject(handle, u32::MAX) } == 0 {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    });
}
#[tauri::command]
pub fn fullscreen(window: tauri::WebviewWindow, on: bool) -> Result<(), String> {
    window.set_fullscreen(on).map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn diagnose() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let ok = |args: &[&str]| {
            docker()
                .creation_flags(0x08000000)
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        let engine = ok(&["version", "--format", "{{.Server.Os}}"]);
        let tests = [
            ("Node.js", node().is_file()),
            ("Codex CLI", cli().is_file()),
            ("Antigravity IDE", ide().is_file()),
            ("Antigravity CLI", toolchain::agy_bin().is_file()),
            ("Python", toolchain::python_bin().is_file()),
            ("Docker Desktop", engine),
            ("AIHub 镜像", engine && ok(&["image", "inspect", IMAGE])),
        ];
        let mut lines: Vec<String> = tests
            .iter()
            .map(|(key, pass)| format!("{}  {}", if *pass { "正常" } else { "未就绪" }, key))
            .collect();
        let old = Command::new(base("SystemRoot").join("System32").join("tasklist.exe"))
            .creation_flags(0x08000000)
            .args(["/FO", "CSV", "/NH"])
            .output();
        if let Ok(o) = old {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let name = line.split(',').next().unwrap_or("").trim_matches('"');
                if name.to_lowercase().starts_with("aihub-") && name.ends_with(".exe") {
                    lines.push(format!("旧版运行中  {name}"))
                }
            }
        }
        lines.join("\n")
    })
    .await
    .map_err(|e| e.to_string())
}
