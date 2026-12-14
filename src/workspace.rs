use super::*;
use std::sync::Mutex;

static PICKED: Mutex<Option<String>> = Mutex::new(None);
fn settings() -> PathBuf {
    base("LOCALAPPDATA").join("AIHubLite/workspaces.json")
}

fn validate(path: &str) -> Result<String, String> {
    let folder = Path::new(path);
    if !folder.is_dir() {
        return Err("工作目录不存在或不可用，请重新选择或解除挂载".into());
    }
    let resolved = fs::canonicalize(folder).map_err(|_| "无法读取目录")?;
    let raw = resolved.to_str().ok_or("目录名称无效")?;
    let local = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let bytes = local.as_bytes();
    if bytes.len() <= 3
        || !bytes[0].is_ascii_alphabetic()
        || &bytes[1..3] != b":\\"
        || local.contains([',', '"', '\n', '\r'])
    {
        return Err("请选择本机项目子目录，暂不支持网络路径、盘符根目录或带逗号的路径".into());
    }
    let lower = local.to_lowercase();
    for key in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "SystemRoot"] {
        let root = base(key).to_string_lossy().to_lowercase();
        if Path::new(&root).starts_with(&lower) {
            return Err("请仅选择项目子目录，不要选择整个用户目录或系统目录".into());
        }
    }
    for private in [
        base("LOCALAPPDATA").join("AIHubLite"),
        base("USERPROFILE").join(".codex"),
        base("USERPROFILE").join(".ssh"),
    ] {
        if Path::new(&lower).starts_with(private.to_string_lossy().to_lowercase()) {
            return Err("请不要挂载工作台数据或个人凭据目录".into());
        }
    }
    Ok(local.to_string())
}
#[tauri::command]
pub fn workspaces() -> Result<Value, String> {
    match fs::read(settings()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Ok(b) => serde_json::from_slice::<Value>(&b)
            .ok()
            .filter(Value::is_object)
            .ok_or("工作目录设置损坏".into()),
        _ => Err("工作目录设置无法读取".into()),
    }
}
#[tauri::command]
pub async fn pick_workspace() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let Some(path) = rfd::FileDialog::new()
            .set_title("选择要挂载的项目文件夹")
            .pick_folder()
        else {
            return Ok(None);
        };
        let selected = validate(path.to_str().ok_or("路径无效")?)?;
        *PICKED.lock().unwrap() = Some(selected.clone());
        Ok(Some(selected))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn save_workspace(
    slots: Vec<u32>,
    path: Option<String>,
    writable: bool,
) -> Result<Value, String> {
    if slots.is_empty() || slots.iter().any(|n| !(1..=8).contains(n)) {
        return Err("请选择环境".into());
    }
    let mut picked = PICKED.lock().unwrap();
    let mut state = workspaces()?;
    if let Some(ref folder) = path {
        let known = state
            .as_object()
            .unwrap()
            .values()
            .any(|v| v["path"].as_str() == Some(folder));
        if (!known && picked.as_ref() != Some(folder)) || validate(folder)? != *folder {
            return Err("请重新选择工作目录".into());
        }
    }
    for n in slots {
        let k = n.to_string();
        if let Some(ref folder) = path {
            state[&k] = json!({"path":folder,"writable":writable})
        } else {
            state.as_object_mut().unwrap().remove(&k);
        }
    }
    let dest = settings();
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = dest.with_extension("tmp");
    fs::write(&tmp, state.to_string())
        .and_then(|_| fs::rename(tmp, dest))
        .map_err(|e| e.to_string())?;
    *picked = None;
    Ok(state)
}
pub fn attach(cmd: &mut Command, entry: &Value) -> Result<(), String> {
    if entry.is_null() {
        return Ok(());
    }
    let path = entry["path"].as_str().ok_or("工作目录配置错误")?;
    if validate(path)? != path {
        return Err("工作目录发生变化，请重新选择".into());
    }
    let flag = if entry["writable"] == true {
        ""
    } else {
        ",readonly"
    };
    cmd.arg("--mount")
        .arg(format!("type=bind,source={path},target=/workspace{flag}"))
        .args(["--workdir", "/workspace"]);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mount_roundtrip() {
        let path = env::temp_dir().join(format!("AIHub 工作目录 {}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let folder = validate(path.to_str().unwrap()).unwrap();
        let run = |rw: bool, script: &str| {
            let mut c = docker();
            c.args([
                "run",
                "--rm",
                "--pull=never",
                "--network=none",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
            ]);
            attach(&mut c, &json!({"path":folder,"writable":rw})).unwrap();
            let result = c
                .args(["--entrypoint", "sh", IMAGE, "-c", script])
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        fs::write(path.join("input.txt"), "windows").unwrap();
        run(
            false,
            "test $(pwd) = /workspace && test $(cat input.txt) = windows && ! touch blocked.txt",
        );
        assert!(!path.join("blocked.txt").exists());
        run(true, "echo -n linux > output.txt");
        assert_eq!(
            fs::read_to_string(path.join("output.txt")).unwrap(),
            "linux"
        );
        run(false, "test $(cat output.txt) = linux");
        for name in ["input.txt", "output.txt"] {
            fs::remove_file(path.join(name)).unwrap();
        }
        fs::remove_dir(path).unwrap();
        assert!(validate("C:\\").is_err());
        assert!(validate(&folder).is_err());
    }
}
