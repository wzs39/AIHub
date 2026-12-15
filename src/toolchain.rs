use std::{
    env,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

/// Acquires a mutex while recovering from prior thread panics instead of cascading panics.
pub(crate) fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn is_windowsapps_python_stub(candidate: &Path, exe_name: &str) -> bool {
    exe_name.to_ascii_lowercase().starts_with("python")
        && candidate
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('/', "\\")
            .contains("\\microsoft\\windowsapps\\")
}

/// Resolves an executable via explicit env override, PATH lookup, and ordered fallback paths.
pub(crate) fn resolve_binary(
    env_var: &str,
    exe_names: &[&str],
    fallbacks: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(override_path) = env_path(env_var) {
        if override_path.is_file() {
            return Some(override_path);
        }
    }
    if !exe_names.is_empty() {
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                for name in exe_names {
                    let candidate = dir.join(name);
                    if candidate.is_file() && !is_windowsapps_python_stub(&candidate, name) {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    fallbacks.iter().find(|p| p.is_file()).cloned()
}

fn resolve_or_default(env_var: &str, exe_names: &[&str], fallbacks: Vec<PathBuf>) -> PathBuf {
    resolve_binary(env_var, exe_names, &fallbacks)
        .unwrap_or_else(|| fallbacks.into_iter().next().unwrap_or_default())
}

pub(crate) fn docker_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(local) = env_path("LOCALAPPDATA") {
        fallbacks.push(local.join("Programs/DockerDesktop/resources/bin/docker.exe"));
    }
    if let Some(pf) = env_path("ProgramFiles") {
        fallbacks.push(pf.join("Docker/Docker/resources/bin/docker.exe"));
    }
    fallbacks.push(PathBuf::from(
        r"C:\Program Files\Docker\Docker\resources\bin\docker.exe",
    ));
    resolve_or_default("AIHUB_DOCKER_BIN", &["docker.exe"], fallbacks)
}

pub(crate) fn git_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(pf) = env_path("ProgramFiles") {
        fallbacks.push(pf.join("Git/cmd/git.exe"));
    }
    fallbacks.push(PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"));
    resolve_or_default("AIHUB_GIT_BIN", &["git.exe"], fallbacks)
}

pub(crate) fn python_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(local) = env_path("LOCALAPPDATA") {
        for ver in ["Python313", "Python312", "Python311", "Python314"] {
            fallbacks.push(local.join(format!("Programs/Python/{ver}/python.exe")));
        }
    }
    resolve_or_default("AIHUB_PYTHON_BIN", &["python.exe"], fallbacks)
}

pub(crate) fn node_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(pf) = env_path("ProgramFiles") {
        fallbacks.push(pf.join("nodejs/node.exe"));
    }
    fallbacks.push(PathBuf::from(r"C:\Program Files\nodejs\node.exe"));
    resolve_or_default("AIHUB_NODE_BIN", &["node.exe"], fallbacks)
}

pub(crate) fn codex_cli_js() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(appdata) = env_path("APPDATA") {
        fallbacks.push(appdata.join("npm/node_modules/@openai/codex/bin/codex.js"));
    }
    resolve_or_default("AIHUB_CODEX_JS", &[], fallbacks)
}

pub(crate) fn codex_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(appdata) = env_path("APPDATA") {
        fallbacks.push(
            appdata.join("npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe"),
        );
    }
    resolve_or_default("AIHUB_CODEX_BIN", &["codex.exe"], fallbacks)
}

pub(crate) fn ide_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(local) = env_path("LOCALAPPDATA") {
        fallbacks.push(local.join("Programs/antigravity/Antigravity.exe"));
    }
    resolve_or_default("AIHUB_IDE_BIN", &["Antigravity.exe"], fallbacks)
}

pub(crate) fn agy_bin() -> PathBuf {
    let mut fallbacks = Vec::new();
    if let Some(local) = env_path("LOCALAPPDATA") {
        fallbacks.push(local.join("AIHubLite/tools/agy.exe"));
        fallbacks.push(local.join("Programs/antigravity/bin/agy.exe"));
    }
    if let Some(home) = env_path("USERPROFILE") {
        fallbacks.push(home.join(".local/bin/agy.exe"));
    }
    resolve_or_default("AIHUB_AGY_BIN", &["agy.exe"], fallbacks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn resolve_binary_prefers_env_and_falls_back() {
        let dir = env::temp_dir().join(format!("aihub-tc-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let env_exe = dir.join("env-tool.exe");
        let fb_exe = dir.join("fb-tool.exe");
        fs::write(&env_exe, b"stub1").unwrap();
        fs::write(&fb_exe, b"stub2").unwrap();

        let env_key = "AIHUB_UNIT_TEST_RESOLVE_BIN";
        env::set_var(env_key, &env_exe);
        assert_eq!(
            resolve_binary(env_key, &[], std::slice::from_ref(&fb_exe)).unwrap(),
            env_exe
        );

        env::set_var(env_key, dir.join("missing.exe"));
        assert_eq!(
            resolve_binary(env_key, &[], std::slice::from_ref(&fb_exe)).unwrap(),
            fb_exe
        );
        env::remove_var(env_key);

        let _ = fs::remove_file(env_exe);
        let _ = fs::remove_file(fb_exe);
        let _ = fs::remove_dir(dir);
    }

    #[test]
    fn lock_recover_survives_poisoned_mutex() {
        let lock = std::sync::Arc::new(Mutex::new(41u32));
        let cloned = lock.clone();
        let handle = std::thread::spawn(move || {
            let mut guard = cloned.lock().unwrap();
            *guard = 42;
            panic!("intentional poison");
        });
        assert!(handle.join().is_err());
        let guard = lock_recover(&lock);
        assert_eq!(*guard, 42);
    }

    #[test]
    fn detects_windowsapps_python_stub_with_mixed_slashes() {
        assert!(is_windowsapps_python_stub(
            Path::new(r"C:\Users\demo\AppData\Local\Microsoft\WindowsApps\python.exe"),
            "python.exe"
        ));
        assert!(is_windowsapps_python_stub(
            Path::new("C:/Users/demo/AppData/Local/Microsoft/WindowsApps/python3.exe"),
            "python3.exe"
        ));
        assert!(!is_windowsapps_python_stub(
            Path::new("C:/Users/demo/AppData/Local/Programs/Python/Python312/python.exe"),
            "python.exe"
        ));
    }
}
