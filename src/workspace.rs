use super::*;
use std::sync::Mutex;

static PICKED: Mutex<Option<String>> = Mutex::new(None);
fn settings() -> PathBuf {
    base("LOCALAPPDATA").join("AIHubLite/workspaces.json")
}

fn canon_lower(p: &Path) -> String {
    let resolved = if let Ok(c) = fs::canonicalize(p) {
        c
    } else {
        // Canonicalize the longest existing ancestor so junctions or 8.3 names in base paths resolve.
        let mut suffix = Vec::new();
        let mut cur = p.to_path_buf();
        loop {
            if let Ok(c) = fs::canonicalize(&cur) {
                let mut out = c;
                for seg in suffix.into_iter().rev() {
                    out.push(seg);
                }
                break out;
            }
            let Some(name) = cur.file_name().map(|s| s.to_os_string()) else {
                break p.to_path_buf();
            };
            suffix.push(name);
            if !cur.pop() {
                break p.to_path_buf();
            }
        }
    };
    let s = resolved.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let clean = if stripped.len() > 3 {
        stripped.trim_end_matches(['\\', '/'])
    } else {
        stripped
    };
    clean.to_lowercase()
}

fn validate_with_bases(
    path: &str,
    user_profile: &Path,
    local_appdata: &Path,
    appdata: &Path,
    system_root: &Path,
) -> Result<String, String> {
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
    let lower = canon_lower(Path::new(local));
    for env_dir in [user_profile, local_appdata, appdata, system_root] {
        let root = canon_lower(env_dir);
        if Path::new(&root).starts_with(Path::new(&lower)) {
            return Err("请仅选择项目子目录，不要选择整个用户目录或系统目录".into());
        }
    }
    let sys_root = canon_lower(system_root);
    if Path::new(&lower).starts_with(Path::new(&sys_root)) {
        return Err("请仅选择项目子目录，不要选择整个用户目录或系统目录".into());
    }
    for private in [
        local_appdata.join("AIHubLite"),
        local_appdata.join("Microsoft").join("Edge").join("User Data"),
        user_profile.join(".codex"),
        user_profile.join(".ssh"),
        user_profile.join(".aws"),
        user_profile.join(".kube"),
        user_profile.join(".gnupg"),
        user_profile.join(".docker"),
        user_profile.join(".gemini"),
        appdata.join("Microsoft").join("Protect"),
    ] {
        let priv_lower = canon_lower(&private);
        if Path::new(&lower).starts_with(Path::new(&priv_lower)) {
            return Err("请不要挂载工作台数据或个人凭据目录".into());
        }
    }
    Ok(local.to_string())
}

pub(super) fn validate(path: &str) -> Result<String, String> {
    validate_with_bases(
        path,
        &base("USERPROFILE"),
        &base("LOCALAPPDATA"),
        &base("APPDATA"),
        &base("SystemRoot"),
    )
}
fn workspaces_at(settings_path: &Path) -> Result<Value, String> {
    match fs::read(settings_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Ok(b) => serde_json::from_slice::<Value>(&b)
            .ok()
            .filter(Value::is_object)
            .ok_or("工作目录设置损坏".into()),
        _ => Err("工作目录设置无法读取".into()),
    }
}
#[tauri::command]
pub fn workspaces() -> Result<Value, String> {
    workspaces_at(&settings())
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
        *toolchain::lock_recover(&PICKED) = Some(selected.clone());
        Ok(Some(selected))
    })
    .await
    .map_err(|e| e.to_string())?
}
fn save_workspace_at(
    settings_path: &Path,
    picked_slot: &Mutex<Option<String>>,
    slots: Vec<u32>,
    path: Option<String>,
    writable: bool,
    validator: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Value, String> {
    if slots.is_empty() || slots.iter().any(|n| !(1..=8).contains(n)) {
        return Err("请选择环境".into());
    }
    let mut picked = toolchain::lock_recover(picked_slot);
    let mut state = workspaces_at(settings_path)?;
    if let Some(ref folder) = path {
        if validator(folder)? != *folder {
            return Err("请重新选择工作目录".into());
        }
        let freshly_picked = picked
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(folder));
        let obj = state.as_object().ok_or("工作目录设置损坏")?;
        let known = obj.values().any(|v| {
            v["path"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(folder))
        });
        let already_writable = obj.values().any(|v| {
            v["path"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(folder))
                && v["writable"] == true
        });
        if !freshly_picked && (!known || (writable && !already_writable)) {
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
    fs::create_dir_all(settings_path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = settings_path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, state.to_string())
        .and_then(|_| fs::rename(&tmp, settings_path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    *picked = None;
    Ok(state)
}
#[tauri::command]
pub fn save_workspace(
    slots: Vec<u32>,
    path: Option<String>,
    writable: bool,
) -> Result<Value, String> {
    save_workspace_at(&settings(), &PICKED, slots, path, writable, &validate)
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

    #[test]
    fn validate_blocks_sensitive_and_system_subdirs() {
        let base_dir = env::temp_dir().join(format!("aihub-ws-sec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base_dir);
        let user_profile = base_dir.join("User");
        let local_appdata = user_profile.join("AppData").join("Local");
        let appdata = user_profile.join("AppData").join("Roaming");
        let system_root = base_dir.join("Windows");

        let blocked = [
            local_appdata.join("AIHubLite"),
            local_appdata.join("AIHubLite").join("profiles"),
            local_appdata.join("Microsoft").join("Edge").join("User Data"),
            local_appdata
                .join("Microsoft")
                .join("Edge")
                .join("User Data")
                .join("Default"),
            user_profile.join(".codex"),
            user_profile.join(".ssh"),
            user_profile.join(".aws"),
            user_profile.join(".kube"),
            user_profile.join(".gnupg"),
            user_profile.join(".docker"),
            user_profile.join(".gemini"),
            appdata.join("Microsoft").join("Protect"),
            system_root.clone(),
            system_root.join("System32"),
        ];
        for p in &blocked {
            fs::create_dir_all(p).unwrap();
            let res = validate_with_bases(
                p.to_str().unwrap(),
                &user_profile,
                &local_appdata,
                &appdata,
                &system_root,
            );
            assert!(res.is_err(), "expected blocked path to fail: {}", p.display());
        }

        // Ancestor of env dirs must be blocked too.
        assert!(validate_with_bases(
            base_dir.to_str().unwrap(),
            &user_profile,
            &local_appdata,
            &appdata,
            &system_root,
        )
        .is_err());

        // Real SystemRoot subdirectory check.
        let sys32 = base("SystemRoot").join("System32");
        if sys32.is_dir() {
            assert!(validate(sys32.to_str().unwrap()).is_err());
        }

        // Similar-prefix sibling and AIHubWorktrees remain allowed.
        for ok_dir in [
            user_profile.join(".aws_project"),
            local_appdata.join("AIHubWorktrees").join("proj-1"),
            user_profile.join("Projects").join("demo"),
        ] {
            fs::create_dir_all(&ok_dir).unwrap();
            let res = validate_with_bases(
                ok_dir.to_str().unwrap(),
                &user_profile,
                &local_appdata,
                &appdata,
                &system_root,
            );
            assert!(res.is_ok(), "expected allowed path to pass: {}", ok_dir.display());
        }

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn save_workspace_blocks_silent_writable_escalation() {
        let dir = env::temp_dir().join(format!("aihub-ws-save-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let proj = dir.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let folder = validate(proj.to_str().unwrap()).unwrap();
        let cfg = dir.join("workspaces.json");
        let picked = Mutex::new(None);

        // Unpicked unknown path must be rejected.
        assert!(save_workspace_at(&cfg, &picked, vec![1], Some(folder.clone()), false, &validate).is_err());

        // Picked path can be saved as readonly.
        *toolchain::lock_recover(&picked) = Some(folder.clone());
        let st = save_workspace_at(&cfg, &picked, vec![1], Some(folder.clone()), false, &validate)
            .unwrap();
        assert_eq!(st["1"]["writable"], false);
        assert!(toolchain::lock_recover(&picked).is_none());

        // Escalating known readonly path to writable without re-picking must be rejected.
        assert!(save_workspace_at(&cfg, &picked, vec![1], Some(folder.clone()), true, &validate).is_err());
        assert!(save_workspace_at(&cfg, &picked, vec![2], Some(folder.clone()), true, &validate).is_err());

        // Copying readonly setting to another slot without re-picking is allowed.
        let st2 = save_workspace_at(&cfg, &picked, vec![2], Some(folder.clone()), false, &validate)
            .unwrap();
        assert_eq!(st2["2"]["writable"], false);

        // Re-picking allows setting writable: true.
        *toolchain::lock_recover(&picked) = Some(folder.clone());
        let st3 = save_workspace_at(&cfg, &picked, vec![1], Some(folder.clone()), true, &validate)
            .unwrap();
        assert_eq!(st3["1"]["writable"], true);

        // Once writable: true is established on that path, applying writable: true to another slot or downgrading works.
        let st4 = save_workspace_at(&cfg, &picked, vec![3], Some(folder.clone()), true, &validate)
            .unwrap();
        assert_eq!(st4["3"]["writable"], true);
        let st5 = save_workspace_at(&cfg, &picked, vec![1], Some(folder.clone()), false, &validate)
            .unwrap();
        assert_eq!(st5["1"]["writable"], false);

        let _ = fs::remove_dir_all(&dir);
    }
}
