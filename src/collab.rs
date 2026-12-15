use super::*;
use std::collections::HashSet;
use std::io::Write;
use std::os::windows::fs::MetadataExt;
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    LazyLock, Mutex,
};
use std::time::{Duration, Instant};

static ROOT: Mutex<Option<String>> = Mutex::new(None);
static BOARD_LOCK: LazyLock<Mutex<()>> = LazyLock::new(Default::default);
static MERGE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(Default::default);
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const LIMIT: usize = 2_000_000;
const DIFF_LIMIT_BYTES: usize = 120_000;
const VERIFY_OUTPUT_CAP: usize = 65_536;
const VERIFY_TEXT_CAP: usize = 16_000;
const COPY_FILE_LIMIT: u64 = 20 * 1024 * 1024;

#[tauri::command]
pub fn expand_workspace(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.is_maximized().map_err(|e| e.to_string())? {
        window.unmaximize()
    } else {
        window.maximize()
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn choose_project() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let Some(p) = rfd::FileDialog::new()
            .set_title("选择协作项目")
            .pick_folder()
        else {
            return Ok(None);
        };
        let path = workspace::validate(p.to_str().ok_or("目录无效")?)?;
        *toolchain::lock_recover(&ROOT) = Some(path.clone());
        Ok(Some(path))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn check(p: &Path) -> Result<(), String> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.file_attributes() & 0x400 != 0 => Err("不支持链接或重解析点".into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn authorized(root: &str, selected: &Option<String>) -> Result<(), String> {
    if selected.as_deref() != Some(root) || workspace::validate(root)? != root {
        return Err("请重新选择项目".into());
    }
    Ok(())
}

pub(crate) fn authorize_root(root: &str) -> Result<(), String> {
    let selected = toolchain::lock_recover(&ROOT).clone();
    authorized(root, &selected)
}

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

fn is_aihub_rel(rel: &str) -> bool {
    let lower = rel
        .trim()
        .trim_matches('"')
        .replace('\\', "/")
        .to_ascii_lowercase();
    let clean = lower.strip_prefix("./").unwrap_or(&lower);
    clean == ".aihub" || clean.starts_with(".aihub/")
}

fn strip_verbatim_prefix(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if !rest.starts_with("UNC\\") {
            return PathBuf::from(rest);
        }
    }
    p.to_path_buf()
}

fn normalize_canon_lower(p: &Path) -> String {
    let s = p.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let clean = if stripped.len() > 3 {
        stripped.trim_end_matches(['\\', '/'])
    } else {
        stripped
    };
    clean.to_lowercase()
}

fn is_path_inside_canon(canon_target: &Path, allowed_dir: &Path) -> bool {
    let Ok(canon_allowed) = fs::canonicalize(allowed_dir) else {
        return false;
    };
    let target_lower = normalize_canon_lower(canon_target);
    let allowed_lower = normalize_canon_lower(&canon_allowed);
    Path::new(&target_lower).starts_with(Path::new(&allowed_lower))
}

fn is_git_target_allowed(
    canon_target: &Path,
    root: &Path,
    anchor_root: Option<&Path>,
) -> bool {
    if is_path_inside_canon(canon_target, root) {
        return true;
    }
    if let Some(anchor) = anchor_root {
        if is_path_inside_canon(canon_target, anchor) {
            return true;
        }
    }
    let worktrees_root = base("LOCALAPPDATA").join("AIHubWorktrees");
    is_path_inside_canon(canon_target, &worktrees_root)
}

fn resolve_git_dir_with_anchor(root: &Path, anchor_root: Option<&Path>) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    check(&dot_git).ok()?;
    if dot_git.is_dir() {
        let canon = fs::canonicalize(&dot_git).ok()?;
        if canon.is_dir() && is_git_target_allowed(&canon, root, anchor_root) {
            return Some(strip_verbatim_prefix(&canon));
        }
        return None;
    }
    if dot_git.is_file() {
        let meta = fs::symlink_metadata(&dot_git).ok()?;
        if meta.len() > 65_536 {
            return None;
        }
        let content = fs::read_to_string(&dot_git).ok()?;
        let rest = content.trim().strip_prefix("gitdir:")?.trim();
        if rest.is_empty() || rest.contains(['\r', '\n', '\0']) {
            return None;
        }
        let target = PathBuf::from(rest);
        let resolved = if target.is_absolute() {
            target
        } else {
            root.join(target)
        };
        check(&resolved).ok()?;
        let canon = fs::canonicalize(&resolved).ok()?;
        if canon.is_dir() && is_git_target_allowed(&canon, root, anchor_root) {
            return Some(strip_verbatim_prefix(&canon));
        }
    }
    None
}

fn resolve_git_dir_raw(root: &Path) -> Option<PathBuf> {
    resolve_git_dir_with_anchor(root, None)
}

fn resolve_git_common_dir(root: &Path) -> Option<PathBuf> {
    let git_dir = resolve_git_dir_raw(root)?;
    let commondir = git_dir.join("commondir");
    check(&commondir).ok()?;
    if fs::symlink_metadata(&commondir).is_ok() {
        if !commondir.is_file() {
            return None;
        }
        let meta = fs::symlink_metadata(&commondir).ok()?;
        if meta.len() > 65_536 {
            return None;
        }
        let raw = fs::read_to_string(&commondir).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains(['\r', '\n', '\0']) {
            return None;
        }
        let p = PathBuf::from(trimmed);
        let resolved = if p.is_absolute() { p } else { git_dir.join(p) };
        check(&resolved).ok()?;
        let canon = fs::canonicalize(&resolved).ok()?;
        if !canon.is_dir() || !is_git_target_allowed(&canon, root, None) {
            return None;
        }
        return Some(strip_verbatim_prefix(&canon));
    }
    Some(git_dir)
}

fn ensure_git_exclude(root: &Path) {
    let Some(common_dir) = resolve_git_common_dir(root) else {
        return;
    };
    let info_dir = common_dir.join("info");
    if check(&info_dir).is_err() {
        return;
    }
    let exclude_path = info_dir.join("exclude");
    if check(&exclude_path).is_err() {
        return;
    }
    let existing = match fs::read_to_string(&exclude_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    if existing.lines().any(|l| {
        let t = l.trim();
        t == ".aihub/" || t == ".aihub"
    }) {
        return;
    }
    if fs::create_dir_all(&info_dir).is_err() {
        return;
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str("# AIHub local collaboration workspace\n.aihub/\n");
    let _ = fs::write(&exclude_path, updated.as_bytes());
}

fn read_bounded_file(path: &Path) -> Result<String, String> {
    check(path)?;
    match fs::File::open(path) {
        Ok(f) => {
            let mut s = String::new();
            f.take(LIMIT as u64 + 1)
                .read_to_string(&mut s)
                .map_err(|e| e.to_string())?;
            if s.len() > LIMIT {
                return Err("文件超过 2 MB".into());
            }
            Ok(s)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn atomic_write_aihub(root: &Path, name: &str, value: &str) -> Result<(), String> {
    if value.len() > LIMIT {
        return Err("内容超过 2 MB".into());
    }
    let dir = root.join(".aihub");
    let path = dir.join(name);
    check(&dir)?;
    check(&path)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    ensure_git_exclude(root);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.{}.{}.tmp", name, std::process::id(), seq));
    let mut f = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = f.write_all(value.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e.to_string());
    }
    Ok(())
}

#[tauri::command]
pub fn project_file(
    root: String,
    name: String,
    previous: Option<String>,
    content: Option<String>,
) -> Result<String, String> {
    authorize_root(&root)?;
    file(Path::new(&root), &name, previous, content)
}

fn file(
    root: &Path,
    name: &str,
    previous: Option<String>,
    content: Option<String>,
) -> Result<String, String> {
    if !matches!(
        name,
        "board.json"
            | "board.canvas"
            | "worktree.json"
            | "PROJECT.md"
            | "MEMORY.md"
            | "TASKS.md"
            | "DECISIONS.md"
            | "PROGRESS.md"
            | "HANDOFF.md"
    ) {
        return Err("未知项目文件".into());
    }
    let _board_guard = if name == "board.json" {
        Some(toolchain::lock_recover(&BOARD_LOCK))
    } else {
        None
    };
    let dir = root.join(".aihub");
    let path = dir.join(name);
    check(&dir)?;
    let old = read_bounded_file(&path)?;
    let Some(value) = content else { return Ok(old) };
    if previous.as_ref() != Some(&old) {
        return Err("文件已在外部更新，请复制草稿后重新打开项目".into());
    }
    atomic_write_aihub(root, name, &value)?;
    Ok(value)
}

fn patch_board_card_impl(root: &Path, card: Value) -> Result<String, String> {
    if !card.is_object() {
        return Err("任务卡片格式无效".into());
    }
    let id = card["id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("缺少任务编号")?
        .to_string();
    let _board_guard = toolchain::lock_recover(&BOARD_LOCK);
    let dir = root.join(".aihub");
    let path = dir.join("board.json");
    check(&dir)?;
    let old = read_bounded_file(&path)?;
    let mut board = if old.trim().is_empty() {
        json!({"cards": [], "edges": []})
    } else {
        serde_json::from_str::<Value>(&old).map_err(|_| "白板格式错误".to_string())?
    };
    let obj = board.as_object_mut().ok_or("白板格式错误")?;
    if !obj.get("edges").is_some_and(Value::is_array) {
        obj.insert("edges".into(), json!([]));
    }
    if !obj.get("cards").is_some_and(Value::is_array) {
        obj.insert("cards".into(), json!([]));
    }
    let cards = obj["cards"].as_array_mut().ok_or("白板卡片列表格式错误")?;
    if let Some(existing) = cards
        .iter_mut()
        .find(|item| item["id"].as_str() == Some(id.as_str()))
    {
        *existing = card;
    } else {
        cards.push(card);
    }
    let serialized = serde_json::to_string_pretty(&board).map_err(|e| e.to_string())?;
    atomic_write_aihub(root, "board.json", &serialized)?;
    Ok(serialized)
}

#[tauri::command]
pub fn patch_board_card(root: String, card: Value) -> Result<String, String> {
    authorize_root(&root)?;
    patch_board_card_impl(Path::new(&root), card)
}

#[tauri::command]
pub async fn git_summary(root: String, id: Option<String>) -> Result<String, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = Path::new(&root);
        let work = id
            .as_deref()
            .map(|key| locate(dir, key))
            .transpose()?
            .flatten();
        let folder = work.as_deref().map(Path::new).unwrap_or(dir);
        let status = git(
            folder,
            &["status", "--short", "--branch", "--ignore-submodules=all"],
        )?;
        Ok(status.lines().take(100).collect::<Vec<_>>().join("\n"))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(toolchain::git_bin());
    cmd.current_dir(root)
        .creation_flags(0x08000000)
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.quotePath=false",
            "-c",
            "core.longpaths=true",
            "-c",
            "diff.external=",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.sshCommand=",
            "-c",
            "filter.lfs.smudge=",
            "-c",
            "filter.lfs.clean=",
            "-c",
            "merge.defaultToUpstream=false",
        ]);
    // Setting `-c diff.external=` makes `git diff` error unless `--no-ext-diff` disables external diffing.
    if args.first() == Some(&"diff") && !args.contains(&"--no-ext-diff") {
        cmd.arg("diff").arg("--no-ext-diff").args(&args[1..]);
    } else {
        cmd.args(args);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("请检查 Git for Windows 安装位置，{}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(400)
            .collect());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git_commit_with_fallback_identity(dir: &Path, args: &[&str]) -> Result<String, String> {
    let has_name = git(dir, &["config", "--get", "user.name"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_email = git(dir, &["config", "--get", "user.email"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if has_name && has_email {
        return git(dir, args);
    }
    let mut full = vec![
        "-c",
        "user.name=AIHub",
        "-c",
        "user.email=aihub@local",
    ];
    full.extend_from_slice(args);
    git(dir, &full)
}

fn task_branch(id: &str) -> Result<String, String> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("任务编号无效".into());
    }
    Ok(format!("aihub/task-{}", id))
}

fn locate(root: &Path, id: &str) -> Result<Option<String>, String> {
    let branch = format!("branch refs/heads/{}", task_branch(id)?);
    if resolve_git_dir_raw(root).is_none() {
        return Ok(None);
    }
    let main_canon = fs::canonicalize(root).ok().map(|p| normalize_canon_lower(&p));
    let info = git(root, &["worktree", "list", "--porcelain", "-z"])?;
    for entry in info.split("\0\0") {
        if entry.split('\0').any(|s| s == branch) {
            if let Some(path) = entry
                .split('\0')
                .next()
                .and_then(|v| v.strip_prefix("worktree "))
            {
                let normalized = path.replace('/', "\\");
                let candidate = Path::new(&normalized);
                if check(candidate).is_ok() && candidate.is_dir() {
                    if let Ok(canon) = fs::canonicalize(candidate) {
                        if main_canon.as_deref() == Some(normalize_canon_lower(&canon).as_str()) {
                            continue;
                        }
                    }
                    return Ok(Some(workspace::validate(&normalized)?));
                }
            }
        }
    }
    // Fallback for managed worktrees left in Detached HEAD state.
    let managed = managed_tree_dir(root, id)?;
    if check(&managed).is_ok() && managed.is_dir() {
        let dot_git = managed.join(".git");
        if check(&dot_git).is_ok() && dot_git.is_file() {
            if let (Some(root_common), Some(wt_git_dir)) = (
                resolve_git_common_dir(root),
                resolve_git_dir_with_anchor(&managed, Some(root)),
            ) {
                if let (Ok(canon_root_common), Ok(canon_wt_git)) =
                    (fs::canonicalize(&root_common), fs::canonicalize(&wt_git_dir))
                {
                    let root_worktrees =
                        normalize_canon_lower(&canon_root_common.join("worktrees"));
                    let wt_git_lower = normalize_canon_lower(&canon_wt_git);
                    let points_to_root_wt = Path::new(&wt_git_lower)
                        .starts_with(Path::new(&root_worktrees))
                        && wt_git_lower != root_worktrees;
                    let commondir_ok = {
                        let cd = canon_wt_git.join("commondir");
                        if check(&cd).is_ok() && cd.is_file() {
                            fs::read_to_string(&cd)
                                .ok()
                                .map(|raw| raw.trim().to_string())
                                .filter(|t| !t.is_empty() && !t.contains(['\r', '\n', '\0']))
                                .and_then(|t| {
                                    let p = PathBuf::from(&t);
                                    let r = if p.is_absolute() {
                                        p
                                    } else {
                                        canon_wt_git.join(p)
                                    };
                                    fs::canonicalize(r).ok()
                                })
                                .is_some_and(|c| {
                                    normalize_canon_lower(&c)
                                        == normalize_canon_lower(&canon_root_common)
                                })
                        } else {
                            false
                        }
                    };
                    let gitdir_back_ok = {
                        let gd = canon_wt_git.join("gitdir");
                        if check(&gd).is_ok() && gd.is_file() {
                            fs::read_to_string(&gd)
                                .ok()
                                .map(|raw| raw.trim().to_string())
                                .filter(|t| !t.is_empty() && !t.contains(['\r', '\n', '\0']))
                                .and_then(|t| {
                                    let p = PathBuf::from(&t);
                                    let r = if p.is_absolute() {
                                        p
                                    } else {
                                        canon_wt_git.join(p)
                                    };
                                    fs::canonicalize(r).ok()
                                })
                                .zip(fs::canonicalize(&dot_git).ok())
                                .is_some_and(|(a, b)| {
                                    normalize_canon_lower(&a) == normalize_canon_lower(&b)
                                })
                        } else {
                            true
                        }
                    };
                    if points_to_root_wt && commondir_ok && gitdir_back_ok {
                        if let Ok(canon_managed) = fs::canonicalize(&managed) {
                            let m_lower = normalize_canon_lower(&canon_managed);
                            if main_canon.as_deref() != Some(m_lower.as_str()) {
                                let clean_managed = strip_verbatim_prefix(&canon_managed);
                                let managed_str =
                                    clean_managed.to_str().ok_or("目录名称无效")?;
                                return Ok(Some(workspace::validate(managed_str)?));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

fn create_tree(root: &Path, id: &str, target: &Path) -> Result<String, String> {
    let branch = task_branch(id)?;
    let dest = fs::canonicalize(target).map_err(|e| e.to_string())?;
    if dest.starts_with(fs::canonicalize(root).map_err(|e| e.to_string())?)
        || fs::read_dir(target)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err("请选择项目外的空目录".into());
    }
    let path = target.to_str().ok_or("目录名称无效")?;
    git(
        root,
        &["worktree", "add", "-b", &branch, "--", path, "HEAD"],
    )?;
    Ok(path.to_string())
}

fn fnv1a_64(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn repo_hash(root: &Path) -> String {
    let normalized = root
        .to_str()
        .and_then(|s| workspace::validate(s).ok())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    fnv1a_64(&normalized.to_lowercase())
}

fn managed_tree_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    let _ = task_branch(id)?;
    Ok(base("LOCALAPPDATA")
        .join("AIHubWorktrees")
        .join(repo_hash(root))
        .join(format!("task-{id}")))
}

fn sanitize_copy_rel_path(rel: &str) -> Result<String, String> {
    let cleaned = rel.trim().replace('\\', "/");
    let cleaned = cleaned.strip_prefix("./").unwrap_or(&cleaned);
    if cleaned.is_empty()
        || cleaned.starts_with('/')
        || cleaned.contains([':', '\r', '\n', '\0'])
        || cleaned
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p.ends_with(['.', ' ']))
    {
        return Err("无效的复制文件路径".into());
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower == ".git" || lower.starts_with(".git/") || is_aihub_rel(&lower) {
        return Err("禁止复制仓库元数据目录".into());
    }
    Ok(cleaned.to_string())
}

fn read_worktree_copy_list(root: &Path) -> Vec<String> {
    let mut items = Vec::new();
    let mut push_unique = |candidate: &str| {
        if items.len() >= 64 {
            return;
        }
        if let Ok(clean) = sanitize_copy_rel_path(candidate) {
            if !items.contains(&clean) {
                items.push(clean);
            }
        }
    };
    let wt_json = root.join(".aihub").join("worktree.json");
    if check(&wt_json).is_ok() {
        if let Ok(raw) = read_bounded_file(&wt_json) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(arr) = val["copyFiles"].as_array() {
                    for entry in arr {
                        if let Some(s) = entry.as_str() {
                            push_unique(s);
                        }
                    }
                }
            }
        }
    }
    let wt_inc = root.join(".worktreeinclude");
    if check(&wt_inc).is_ok() {
        if let Ok(raw) = read_bounded_file(&wt_inc) {
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                push_unique(trimmed);
            }
        }
    }
    items
}

fn sync_worktree_files(root: &Path, target: &Path) {
    for rel in read_worktree_copy_list(root) {
        let mut src = root.to_path_buf();
        let mut dst = target.to_path_buf();
        let mut safe = true;
        for seg in rel.split('/') {
            src.push(seg);
            dst.push(seg);
            if check(&src).is_err() || check(&dst).is_err() {
                safe = false;
                break;
            }
        }
        if !safe || dst.exists() {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.is_file() || meta.len() > COPY_FILE_LIMIT {
            continue;
        }
        if let Some(parent) = dst.parent() {
            if fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        let _ = fs::copy(&src, &dst);
    }
}

fn create_managed_tree(root: &Path, id: &str, dest_parent: &Path) -> Result<String, String> {
    if let Some(existing) = locate(root, id)? {
        return workspace::validate(&existing);
    }
    if resolve_git_dir_raw(root).is_none() {
        return Err("当前项目不是 Git 仓库，无法创建独立工作区".into());
    }
    if git(root, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Err("当前仓库尚无提交，请先执行一次 git commit 后再创建独立工作区".into());
    }
    let branch = task_branch(id)?;
    let _ = git(root, &["worktree", "prune"]);
    check(dest_parent)?;
    fs::create_dir_all(dest_parent).map_err(|e| e.to_string())?;
    let target = dest_parent.join(format!("task-{id}"));
    check(&target)?;
    if target.exists() {
        let is_empty = fs::read_dir(&target)
            .map_err(|e| e.to_string())?
            .next()
            .is_none();
        if is_empty {
            let _ = fs::remove_dir(&target);
        } else {
            return Err("目标工作区目录已存在且非空，请清理后重试".into());
        }
    }
    let raw_str = target.to_string_lossy();
    let target_clean = raw_str.strip_prefix(r"\\?\").unwrap_or(&raw_str);
    let branch_exists = git(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok();
    if branch_exists {
        git(root, &["worktree", "add", "--", target_clean, &branch])?;
    } else {
        git(
            root,
            &["worktree", "add", "-b", &branch, "--", target_clean, "HEAD"],
        )?;
    }
    sync_worktree_files(root, &target);
    workspace::validate(target_clean)
}

#[tauri::command]
pub async fn task_tree(
    root: String,
    id: String,
    create: bool,
    managed: Option<bool>,
) -> Result<Option<String>, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = Path::new(&root);
        let existing = locate(dir, &id)?;
        if existing.is_some() || !create {
            return Ok(existing);
        }
        if managed.unwrap_or(true) {
            let dest_parent = managed_tree_dir(dir, &id)?
                .parent()
                .ok_or("无法确定独立工作区目录")?
                .to_path_buf();
            return create_managed_tree(dir, &id, &dest_parent).map(Some);
        }
        let Some(target) = rfd::FileDialog::new()
            .set_title("选择项目外的空文件夹，创建独立 Git 工作区")
            .pick_folder()
        else {
            return Ok(None);
        };
        let path = workspace::validate(target.to_str().ok_or("路径无效")?)?;
        create_tree(dir, &id, Path::new(&path)).map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn ai_directory(root: &str, id: &str) -> Result<String, String> {
    let selected = toolchain::lock_recover(&ROOT).clone();
    authorized(root, &selected)?;
    let dir = Path::new(root);
    if resolve_git_dir_raw(dir).is_none() {
        return Ok(root.into());
    }
    match locate(dir, id)? {
        Some(path) => workspace::validate(&path),
        None => Ok(root.into()),
    }
}

pub fn verify_files(dir: &Path, files: &[String]) -> Result<(), String> {
    for relative in files {
        if relative.is_empty()
            || relative.contains([':', '\\', '\r', '\n', '\0'])
            || relative
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".." || p.ends_with(['.', ' ']))
        {
            return Err(format!("无效的项目相对路径 {relative}"));
        }
        let mut path = dir.to_path_buf();
        for part in relative.split('/') {
            path.push(part);
            check(&path)?;
        }
        if !path.is_file() {
            return Err(format!(
                "当前工作区中找不到文件 {relative}，请在任务卡中重新选择或移除"
            ));
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn pick_task_files(root: String, id: Option<String>) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        authorize_root(&root)?;
        let dir = match id {
            Some(key) => ai_directory(&root, &key)?,
            None => root,
        };
        let base = Path::new(&dir);
        let picked = rfd::FileDialog::new()
            .set_title("选择当前工作区的任务文件（可多选）")
            .set_directory(base)
            .pick_files()
            .unwrap_or_default();
        let mut files = Vec::new();
        for path in picked {
            let rel = path
                .strip_prefix(base)
                .map_err(|_| "请只选择当前工作区内的文件")?;
            let name = rel.to_str().ok_or("文件名无效")?.replace('\\', "/");
            files.push(name);
        }
        verify_files(base, &files)?;
        Ok(files)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn validate_git_ref(dir: &Path, r: &str) -> Result<String, String> {
    let trimmed = r.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_.-^~@{}:".contains(&b))
    {
        return Err("无效的 Git 引用".into());
    }
    let resolved = git(dir, &["rev-parse", "--verify", trimmed])?;
    Ok(resolved.trim().to_string())
}

fn is_valid_git_oid(s: &str) -> bool {
    let t = s.trim();
    matches!(t.len(), 40 | 64) && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn compute_compare_ref(
    main_root: &Path,
    folder: &Path,
    isolated: bool,
    base_ref: Option<&str>,
) -> Option<String> {
    if let Some(b) = base_ref.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(resolved) = validate_git_ref(folder, b) {
            return Some(resolved);
        }
    }
    if isolated {
        if let Ok(main_head) = git(main_root, &["rev-parse", "--verify", "HEAD"]) {
            let main_sha = main_head.trim();
            if !main_sha.is_empty() {
                if let Ok(mb) = git(folder, &["merge-base", "HEAD", main_sha]) {
                    let mb_sha = mb.trim();
                    if !mb_sha.is_empty() {
                        return Some(mb_sha.to_string());
                    }
                }
            }
        }
    }
    git(folder, &["rev-parse", "--verify", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

fn collect_untracked(folder: &Path) -> Result<Vec<String>, String> {
    let raw = git(folder, &["ls-files", "--others", "--exclude-standard"])?;
    let mut out = Vec::new();
    for line in raw.lines() {
        let rel = line.trim().replace('\\', "/");
        if rel.is_empty() || is_aihub_rel(&rel) {
            continue;
        }
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    out.sort();
    Ok(out)
}

fn task_diff_impl(
    main_root: &Path,
    id: &str,
    files: Option<&[String]>,
    base_ref: Option<&str>,
) -> Result<Value, String> {
    let work = locate(main_root, id)?;
    let isolated = work.is_some();
    let folder = work.as_deref().map(Path::new).unwrap_or(main_root);
    let folder_str = folder.to_string_lossy().into_owned();
    if resolve_git_dir_with_anchor(folder, isolated.then_some(main_root)).is_none() {
        return Ok(json!({
            "isGit": false,
            "directory": folder_str,
            "isolated": false,
            "branch": "",
            "head": "",
            "dirty": false,
            "changed": [],
            "outOfScope": [],
            "stat": "",
            "diff": "",
            "truncated": false,
            "compareRef": ""
        }));
    }
    let branch = git(folder, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let head = git(folder, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let dirty_lines = git(folder, &["status", "--porcelain", "--ignore-submodules=all"])
        .unwrap_or_default();
    let dirty = has_non_aihub_dirty(&dirty_lines);

    let compare_ref = compute_compare_ref(main_root, folder, isolated, base_ref);
    let tracked_raw = match compare_ref.as_deref() {
        Some(cref) => git(folder, &["diff", "--no-ext-diff", "--name-only", cref])?,
        None => git(folder, &["diff", "--no-ext-diff", "--name-only"])?,
    };
    let untracked = collect_untracked(folder)?;
    let mut changed = Vec::new();
    for line in tracked_raw.lines() {
        let rel = line.trim().replace('\\', "/");
        if rel.is_empty() || is_aihub_rel(&rel) {
            continue;
        }
        changed.push(rel);
    }
    for rel in &untracked {
        changed.push(rel.clone());
    }
    changed.sort();
    changed.dedup();

    let out_of_scope: Vec<String> = match files {
        Some(allowed) if !allowed.is_empty() => {
            let allowed_set: HashSet<String> =
                allowed.iter().map(|s| s.replace('\\', "/")).collect();
            changed
                .iter()
                .filter(|p| !allowed_set.contains(p.as_str()))
                .cloned()
                .collect()
        }
        _ => Vec::new(),
    };

    let stat = match compare_ref.as_deref() {
        Some(cref) => git(folder, &["diff", "--no-ext-diff", "--stat", cref]).unwrap_or_default(),
        None => git(folder, &["diff", "--no-ext-diff", "--stat"]).unwrap_or_default(),
    };
    let mut raw_diff = match compare_ref.as_deref() {
        Some(cref) => git(folder, &["diff", "--no-ext-diff", cref]).unwrap_or_default(),
        None => git(folder, &["diff", "--no-ext-diff"]).unwrap_or_default(),
    };
    if !untracked.is_empty() {
        if !raw_diff.is_empty() && !raw_diff.ends_with('\n') {
            raw_diff.push('\n');
        }
        raw_diff.push_str("\n--- Untracked new files ---\n");
        for rel in &untracked {
            raw_diff.push_str("+ ");
            raw_diff.push_str(rel);
            raw_diff.push('\n');
        }
    }
    let (diff_slice, truncated) = truncate_utf8_bytes(&raw_diff, DIFF_LIMIT_BYTES);

    Ok(json!({
        "isGit": true,
        "directory": folder_str,
        "isolated": isolated,
        "branch": branch,
        "head": head,
        "dirty": dirty,
        "changed": changed,
        "outOfScope": out_of_scope,
        "stat": stat.trim_end(),
        "diff": diff_slice,
        "truncated": truncated,
        "compareRef": compare_ref.unwrap_or_default()
    }))
}

#[tauri::command]
pub async fn task_diff(
    root: String,
    id: String,
    files: Option<Vec<String>>,
    base_ref: Option<String>,
) -> Result<Value, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        task_diff_impl(Path::new(&root), &id, files.as_deref(), base_ref.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn task_snapshot_impl(main_root: &Path, id: &str) -> Result<Value, String> {
    let _ = task_branch(id)?;
    let work = locate(main_root, id)?;
    let isolated = work.is_some();
    let folder = work.as_deref().map(Path::new).unwrap_or(main_root);
    if resolve_git_dir_with_anchor(folder, isolated.then_some(main_root)).is_none()
        || git(folder, &["rev-parse", "--verify", "HEAD"]).is_err()
    {
        return Ok(json!({"isGit": false}));
    }
    let head = git(folder, &["rev-parse", "HEAD"])?.trim().to_string();
    let tracked_dirty = git(folder, &["diff", "--no-ext-diff", "--quiet", "HEAD"]).is_err();
    let stash = git_commit_with_fallback_identity(
        folder,
        &["stash", "create", &format!("aihub-pre-{id}")],
    )
    .map_err(|e| format!("创建执行前快照失败：{e}"))?
    .trim()
    .to_string();
    if tracked_dirty && stash.is_empty() {
        return Err("检测到未提交修改但未能生成恢复快照，已中止以防回滚丢失改动".into());
    }
    let untracked = collect_untracked(folder)?;
    Ok(json!({
        "isGit": true,
        "head": head,
        "stash": stash,
        "untracked": untracked,
        "directory": folder.to_string_lossy().into_owned()
    }))
}

#[tauri::command]
pub async fn task_snapshot(root: String, id: String) -> Result<Value, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || task_snapshot_impl(Path::new(&root), &id))
        .await
        .map_err(|e| e.to_string())?
}

fn remove_rel_file_and_empty_parents(folder: &Path, rel: &str) -> Result<(), String> {
    let (is_dir_entry, clean_rel) = match rel.strip_suffix('/') {
        Some(stripped) => (true, stripped),
        None => (false, rel),
    };
    if clean_rel.is_empty()
        || clean_rel.contains([':', '\\', '\r', '\n', '\0'])
        || clean_rel.split('/').any(|p| {
            p.is_empty()
                || p == "."
                || p == ".."
                || p.ends_with(['.', ' '])
                || p.eq_ignore_ascii_case(".git")
        })
        || is_aihub_rel(clean_rel)
    {
        return Err(format!("无效的路径 {rel}"));
    }
    if is_dir_entry {
        // Nested subrepo entries returned by `git ls-files --others` end with `/`; skip safely.
        return Ok(());
    }
    let mut target = folder.to_path_buf();
    for seg in clean_rel.split('/') {
        target.push(seg);
        check(&target)?;
    }
    if target.is_file() {
        fs::remove_file(&target).map_err(|e| e.to_string())?;
    }
    let mut parent = target.parent();
    while let Some(dir) = parent {
        if dir == folder {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        parent = dir.parent();
    }
    Ok(())
}

fn task_revert_impl(
    main_root: &Path,
    id: &str,
    snapshot: Option<&Value>,
) -> Result<String, String> {
    check_gate()?;
    if task_ai::is_running(id) {
        return Err("该任务 AI 正在运行中，请先停止后再回滚".into());
    }
    let _ = task_branch(id)?;
    let work = locate(main_root, id)?;
    let isolated = work.is_some();
    let folder = work.as_deref().map(Path::new).unwrap_or(main_root);
    if resolve_git_dir_with_anchor(folder, isolated.then_some(main_root)).is_none()
        || git(folder, &["rev-parse", "--verify", "HEAD"]).is_err()
    {
        return Err("当前工作区不是有效的 Git 仓库，无法回滚".into());
    }
    if let Some(snap) = snapshot.filter(|v| !v.is_null()) {
        let head = snap["head"]
            .as_str()
            .map(str::trim)
            .filter(|s| is_valid_git_oid(s))
            .ok_or("快照提交编号无效")?;
        let stash_oid = match snap["stash"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => {
                if !is_valid_git_oid(s) {
                    return Err("快照暂存编号无效".into());
                }
                git(folder, &["cat-file", "-e", s])
                    .map_err(|_| "快照暂存对象不存在，已阻止回滚以免丢失改动".to_string())?;
                Some(s)
            }
            None => None,
        };
        git(folder, &["reset", "--hard", head])?;
        if let Some(stash) = stash_oid {
            git(folder, &["read-tree", "--reset", "-u", stash])?;
            git(folder, &["reset", "--mixed", head])?;
        }
        let allowed_untracked: HashSet<String> = snap["untracked"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| s.trim().replace('\\', "/"))
                    .collect()
            })
            .unwrap_or_default();
        for current_rel in collect_untracked(folder)? {
            if !allowed_untracked.contains(&current_rel) {
                remove_rel_file_and_empty_parents(folder, &current_rel)?;
            }
        }
        return Ok("已回滚到本轮执行前快照".into());
    }
    if isolated {
        let base_ref = compute_compare_ref(main_root, folder, true, None)
            .ok_or("无法确定独立工作区基线提交")?;
        git(folder, &["reset", "--hard", &base_ref])?;
        git(folder, &["clean", "-fd", "-e", ".aihub"])?;
        return Ok("已将独立工作区重置到基线提交".into());
    }
    Err("主工作区回滚需要执行前快照，请避免无快照强行重置".into())
}

#[tauri::command]
pub async fn task_revert(
    root: String,
    id: String,
    snapshot: Option<Value>,
) -> Result<String, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        task_revert_impl(Path::new(&root), &id, snapshot.as_ref())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn porcelain_path(line: &str) -> &str {
    let raw = line.get(3..).unwrap_or(line).trim();
    if let Some((_, rhs)) = raw.split_once(" -> ") {
        rhs.trim()
    } else {
        raw
    }
}

fn has_non_aihub_dirty(porcelain: &str) -> bool {
    porcelain.lines().any(|line| {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return false;
        }
        !is_aihub_rel(porcelain_path(trimmed))
    })
}

fn drain_pipe_capped(mut pipe: impl Read, cap: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if kept.len() < cap {
                    let take_n = (cap - kept.len()).min(n);
                    kept.extend_from_slice(&chunk[..take_n]);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    kept
}

fn decode_windows_acp(bytes: &[u8]) -> Option<String> {
    let len = i32::try_from(bytes.len()).ok()?;
    if len == 0 {
        return Some(String::new());
    }
    let needed =
        unsafe { MultiByteToWideChar(0, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return None;
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(0, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed)
    };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&wide[..written as usize]))
}

fn decode_console_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(err) => {
            if bytes.len() == VERIFY_OUTPUT_CAP && err.error_len().is_none() && err.valid_up_to() > 0
            {
                if let Ok(valid) = std::str::from_utf8(&bytes[..err.valid_up_to()]) {
                    return valid.to_string();
                }
            }
            decode_windows_acp(bytes)
                .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
        }
    }
}

fn combine_verify_output(out: &[u8], err: &[u8]) -> String {
    let mut combined = decode_console_bytes(out);
    let err_text = decode_console_bytes(err);
    if !err_text.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&err_text);
    }
    combined
}

fn run_verify_cmd(work_path: &Path, cmd_str: &str) -> Result<(bool, String), String> {
    let trimmed = cmd_str.trim();
    if trimmed.is_empty() || trimmed.len() > 500 || trimmed.contains(['\r', '\n', '\0']) {
        return Err("验收命令无效或超过 500 字符".into());
    }
    let mut child = Command::new(base("SystemRoot").join("System32").join("cmd.exe"))
        .current_dir(work_path)
        .creation_flags(0x08000000)
        .arg("/S")
        .arg("/C")
        .raw_arg(format!("\"chcp 65001 >nul 2>nul & {trimmed}\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动验收命令失败：{e}"))?;
    let job_guard = process_guard::ProcessJobGuard::new();
    if let Some(ref job) = job_guard {
        job.assign_pid(child.id());
    }
    let out_pipe = child.stdout.take().unwrap();
    let err_pipe = child.stderr.take().unwrap();
    let out_reader = std::thread::spawn(move || drain_pipe_capped(out_pipe, VERIFY_OUTPUT_CAP));
    let err_reader = std::thread::spawn(move || drain_pipe_capped(err_pipe, VERIFY_OUTPUT_CAP));
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(120) {
            drop(job_guard);
            let _ = child.kill();
            let _ = child.wait();
            let out = out_reader.join().unwrap_or_default();
            let err = err_reader.join().unwrap_or_default();
            let combined = combine_verify_output(&out, &err);
            let (clipped, _) = truncate_utf8_bytes(&combined, VERIFY_TEXT_CAP);
            return Ok((false, format!("验收命令超时（120 秒）\n{clipped}")));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = out_reader.join().unwrap_or_default();
                let err = err_reader.join().unwrap_or_default();
                let combined = combine_verify_output(&out, &err);
                let (clipped, _) = truncate_utf8_bytes(&combined, VERIFY_TEXT_CAP);
                return Ok((status.success(), clipped.trim().to_string()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(e) => {
                drop(job_guard);
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_reader.join();
                let _ = err_reader.join();
                return Err(e.to_string());
            }
        }
    }
}

fn task_merge_impl(
    main_root: &Path,
    id: &str,
    cleanup: Option<bool>,
    verify_cmd: Option<&str>,
    message: Option<&str>,
) -> Result<Value, String> {
    check_gate()?;
    if task_ai::is_running(id) {
        return Err("该任务 AI 正在运行中，请先停止后再合入".into());
    }
    let _merge_guard = toolchain::lock_recover(&MERGE_LOCK);
    let branch = task_branch(id)?;
    let work = locate(main_root, id)?.ok_or("该任务尚未创建独立工作区，无法合入")?;
    let work_path = Path::new(&work);

    // Step A: commit pending changes in the isolated worktree so squash merge captures everything.
    let wt_status = git(
        work_path,
        &["status", "--porcelain", "--ignore-submodules=all"],
    )?;
    if has_non_aihub_dirty(&wt_status) {
        git(work_path, &["add", "-A"])?;
        let staged_names = git(
            work_path,
            &["diff", "--no-ext-diff", "--cached", "--name-only", "-z"],
        )?;
        for rel in staged_names.split('\0').filter(|s| !s.is_empty()) {
            if is_aihub_rel(rel) {
                git(work_path, &["reset", "-q", "--", rel])?;
            }
        }
        let head_tracked: HashSet<String> = git(
            work_path,
            &["ls-tree", "-r", "--name-only", "-z", "HEAD"],
        )?
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(|s| s.replace('\\', "/").to_ascii_lowercase())
        .collect();
        for rel in read_worktree_copy_list(main_root) {
            if !head_tracked.contains(&rel.to_ascii_lowercase()) {
                git(work_path, &["reset", "-q", "--", &rel])?;
            }
        }
        let remaining_staged =
            git(work_path, &["diff", "--no-ext-diff", "--cached", "--name-only"])?;
        if !remaining_staged.trim().is_empty() {
            let snap_msg = format!("aihub: task-{id} snapshot");
            git_commit_with_fallback_identity(work_path, &["commit", "-m", &snap_msg])?;
        }
    }

    // Step B: optional verification gate before touching main branch.
    let mut verify_output = String::new();
    if let Some(cmd_str) = verify_cmd.map(str::trim).filter(|s| !s.is_empty()) {
        let (ok, output) = run_verify_cmd(work_path, cmd_str)?;
        verify_output = output;
        if !ok {
            return Ok(json!({
                "ok": false,
                "stage": "verify",
                "output": verify_output
            }));
        }
    }

    // Step C: verify main repo has no non-.aihub dirty edits before squash merge.
    let main_status = git(
        main_root,
        &["status", "--porcelain", "--ignore-submodules=all"],
    )?;
    if has_non_aihub_dirty(&main_status) {
        return Ok(json!({
            "ok": false,
            "stage": "dirty_main",
            "output": "主工作区有未提交修改，请先提交或暂存后再合入"
        }));
    }

    // Step D: squash merge into main branch and abort cleanly if conflicts occur.
    let pre_untracked: HashSet<String> = collect_untracked(main_root)?.into_iter().collect();
    if let Err(err) = git(main_root, &["merge", "--squash", &branch]) {
        let _ = git(main_root, &["reset", "--merge"]);
        if let Some(git_dir) = resolve_git_dir_raw(main_root) {
            let squash_msg = git_dir.join("SQUASH_MSG");
            if check(&squash_msg).is_ok() && squash_msg.is_file() {
                let _ = fs::remove_file(&squash_msg);
            }
        }
        if let Ok(after_untracked) = collect_untracked(main_root) {
            for rel in after_untracked {
                if !pre_untracked.contains(&rel) {
                    let _ = remove_rel_file_and_empty_parents(main_root, &rel);
                }
            }
        }
        return Ok(json!({
            "ok": false,
            "stage": "conflict",
            "output": err
        }));
    }
    let staged = git(main_root, &["diff", "--no-ext-diff", "--cached", "--name-only"])?;
    if staged.trim().is_empty() {
        return Ok(json!({
            "ok": false,
            "stage": "noop",
            "output": "分支没有相对主干的新改动"
        }));
    }
    let commit_msg = message
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("aihub: merge task-{id}"));
    git_commit_with_fallback_identity(main_root, &["commit", "-m", &commit_msg])?;
    let commit = git(main_root, &["rev-parse", "--short", "HEAD"])?
        .trim()
        .to_string();

    // Step E: optional worktree and branch cleanup (never fail merge if Windows locks worktree files).
    let do_cleanup = cleanup.unwrap_or(true);
    let mut cleaned = false;
    let mut cleanup_error: Option<String> = None;
    if do_cleanup {
        match git(main_root, &["worktree", "remove", "--force", &work]) {
            Ok(_) => {
                let _ = git(main_root, &["branch", "-D", &branch]);
                cleaned = true;
            }
            Err(err) => {
                cleanup_error = Some(err);
            }
        }
    }
    let mut res = json!({
        "ok": true,
        "stage": "merged",
        "commit": commit,
        "cleaned": cleaned,
        "verifyOutput": verify_output
    });
    if let Some(err) = cleanup_error {
        res["cleanupError"] = json!(err);
    }
    Ok(res)
}

#[tauri::command]
pub async fn task_merge(
    root: String,
    id: String,
    cleanup: Option<bool>,
    verify_cmd: Option<String>,
    message: Option<String>,
) -> Result<Value, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        task_merge_impl(
            Path::new(&root),
            &id,
            cleanup,
            verify_cmd.as_deref(),
            message.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

fn task_remove_tree_impl(main_root: &Path, id: &str, force: bool) -> Result<String, String> {
    if task_ai::is_running(id) {
        return Err("该任务 AI 正在运行中，请先停止后再清理工作区".into());
    }
    let branch = task_branch(id)?;
    let Some(work) = locate(main_root, id)? else {
        return Ok("该任务没有独立工作区".into());
    };
    let work_path = Path::new(&work);
    if !force {
        let wt_status = git(
            work_path,
            &["status", "--porcelain", "--ignore-submodules=all"],
        )?;
        if has_non_aihub_dirty(&wt_status) {
            return Err("独立工作区有未提交修改，请先回滚/合入或强制删除".into());
        }
    }
    if force {
        git(main_root, &["worktree", "remove", "--force", &work])?;
    } else {
        git(main_root, &["worktree", "remove", &work])?;
    }
    let _ = git(main_root, &["branch", "-D", &branch]);
    Ok("已清理独立工作区".into())
}

#[tauri::command]
pub async fn task_remove_tree(
    root: String,
    id: String,
    force: Option<bool>,
) -> Result<String, String> {
    authorize_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        task_remove_tree_impl(Path::new(&root), &id, force.unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn init_temp_repo(tag: &str) -> (TempDirGuard, PathBuf) {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("aihub-collab-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let repo = dir.join("repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init"]).unwrap();
        git(&repo, &["config", "core.autocrlf", "false"]).unwrap();
        fs::write(repo.join("README.md"), "init\n").unwrap();
        git(&repo, &["add", "."]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "init"]).unwrap();
        (TempDirGuard(dir), repo)
    }

    #[test]
    fn project_roundtrip() {
        let dir = env::temp_dir().join(format!("hub-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let save = |name, old: &str| file(&dir, name, Some(old.into()), Some("记忆".into()));
        assert!(save("../x", "").is_err());
        save("MEMORY.md", "").unwrap();
        assert!(save("MEMORY.md", "").is_err());
        assert_eq!(file(&dir, "MEMORY.md", None, None).unwrap(), "记忆");
        save("worktree.json", "").unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn isolated_task() {
        let dir = env::temp_dir().join(format!("aihub-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let repo = dir.join("repo");
        let target = dir.join("独立 目录");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&target).unwrap();
        git(&repo, &["init"]).unwrap();
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ],
        )
        .unwrap();
        assert!(task_branch("../test").is_err());
        assert!(create_tree(&repo, "1", &repo).is_err());
        create_tree(&repo, "1", &target).unwrap();
        assert_eq!(
            locate(&repo, "1").unwrap().unwrap().to_lowercase(),
            target.to_string_lossy().to_lowercase()
        );
        assert!(locate(&repo, "2").unwrap().is_none());
        git(&repo, &["worktree", "remove", target.to_str().unwrap()]).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_files() {
        let root = env::temp_dir().join(format!("aihub-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let f = root.join("中文 file.md");
        fs::write(&f, "demo").unwrap();
        assert!(verify_files(&root, &["中文 file.md".into()]).is_ok());
        for invalid in [
            "../other",
            "C:/other",
            "/abs",
            "a:b",
            "missing",
            ".. /bad",
            "a\\..\\file",
        ] {
            assert!(verify_files(&root, &[invalid.into()]).is_err());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_exclude_added_once() {
        let (_guard, repo) = init_temp_repo("exclude");
        file(&repo, "MEMORY.md", Some(String::new()), Some("hello".into())).unwrap();
        file(&repo, "PROGRESS.md", Some(String::new()), Some("world".into())).unwrap();
        let exclude_text = fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert_eq!(
            exclude_text
                .lines()
                .filter(|l| l.trim() == ".aihub/")
                .count(),
            1
        );
        let status = git(&repo, &["status", "--porcelain"]).unwrap();
        assert!(
            !status.contains(".aihub"),
            "unexpected .aihub in git status: {status}"
        );
    }

    #[test]
    fn patch_board_card_preserves_concurrent_cards() {
        let (_guard, repo) = init_temp_repo("patch-card");
        let h1 = {
            let r = repo.clone();
            std::thread::spawn(move || {
                patch_board_card_impl(
                    &r,
                    json!({"id":"t1","title":"Card 1","owner":"Codex","body":"","result":"","next":"","state":2,"rank":0,"x":0,"y":0}),
                )
            })
        };
        let h2 = {
            let r = repo.clone();
            std::thread::spawn(move || {
                patch_board_card_impl(
                    &r,
                    json!({"id":"t2","title":"Card 2","owner":"agy:1","body":"","result":"","next":"","state":1,"rank":1,"x":20,"y":0}),
                )
            })
        };
        h1.join().unwrap().unwrap();
        h2.join().unwrap().unwrap();
        let updated = patch_board_card_impl(
            &repo,
            json!({"id":"t1","title":"Card 1 Updated","owner":"Codex","body":"","result":"ok","next":"","state":3,"rank":0,"x":0,"y":0}),
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        let cards = parsed["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards
                .iter()
                .find(|c| c["id"] == "t1")
                .unwrap()["title"]
                .as_str()
                .unwrap(),
            "Card 1 Updated"
        );
        assert!(cards.iter().any(|c| c["id"] == "t2"));
    }

    #[test]
    fn managed_worktree_dir_passes_workspace_validation() {
        let (_guard, repo) = init_temp_repo("wt-validate");
        let managed = managed_tree_dir(&repo, "abc-1").unwrap();
        assert!(
            managed
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("aihubworktrees"),
            "unexpected path: {}",
            managed.display()
        );
        let temp_sibling = repo.parent().unwrap().join("AIHubWorktrees/test-wt");
        fs::create_dir_all(&temp_sibling).unwrap();
        assert!(workspace::validate(temp_sibling.to_str().unwrap()).is_ok());
    }

    #[test]
    fn managed_worktree_sync_diff_out_of_scope_and_merge() {
        let (guard, repo) = init_temp_repo("wt-merge");
        fs::write(repo.join(".gitignore"), ".env.local\n").unwrap();
        git(&repo, &["add", ".gitignore"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "ignore env"]).unwrap();
        fs::create_dir_all(repo.join(".aihub")).unwrap();
        fs::write(
            repo.join(".aihub/worktree.json"),
            r#"{"copyFiles":[".env.local"]}"#,
        )
        .unwrap();
        fs::write(repo.join(".env.local"), "SECRET_PORT=9999\n").unwrap();
        let wt_parent = guard.0.join("managed");
        let wt_str = create_managed_tree(&repo, "m1", &wt_parent).unwrap();
        let wt = PathBuf::from(&wt_str);
        assert_eq!(
            fs::read_to_string(wt.join(".env.local")).unwrap(),
            "SECRET_PORT=9999\n"
        );

        fs::write(wt.join("allowed.txt"), "hello world\n").unwrap();
        fs::write(wt.join("extra.txt"), "unexpected\n").unwrap();

        let diff = task_diff_impl(&repo, "m1", Some(&["allowed.txt".into()]), None).unwrap();
        assert_eq!(diff["isGit"], true);
        assert_eq!(diff["isolated"], true);
        let changed = diff["changed"].as_array().unwrap();
        assert!(changed.iter().any(|v| v == "allowed.txt"));
        assert!(changed.iter().any(|v| v == "extra.txt"));
        let oos = diff["outOfScope"].as_array().unwrap();
        assert_eq!(oos.len(), 1);
        assert_eq!(oos[0], "extra.txt");
        assert!(diff["diff"].as_str().unwrap().contains("extra.txt"));

        // Failing verify command blocks merge cleanly
        let fail_res = task_merge_impl(
            &repo,
            "m1",
            Some(true),
            Some("echo verify-failed 1>&2 & exit /B 1"),
            None,
        )
        .unwrap();
        assert_eq!(fail_res["ok"], false);
        assert_eq!(fail_res["stage"], "verify");
        assert!(
            fail_res["output"]
                .as_str()
                .unwrap()
                .contains("verify-failed"),
            "got: {fail_res}"
        );
        assert!(wt.exists());

        // Passing verify command squashes, commits to main, and cleans worktree
        let ok_res =
            task_merge_impl(&repo, "m1", Some(true), Some("echo verified"), None).unwrap();
        assert_eq!(ok_res["ok"], true, "got: {ok_res}");
        assert_eq!(ok_res["stage"], "merged");
        assert_eq!(ok_res["cleaned"], true);
        assert_eq!(ok_res["verifyOutput"], "verified");
        assert!(!wt.exists());
        assert_eq!(
            fs::read_to_string(repo.join("allowed.txt")).unwrap(),
            "hello world\n"
        );
        assert!(locate(&repo, "m1").unwrap().is_none());
    }

    #[test]
    fn task_merge_aborts_cleanly_on_conflict() {
        let (guard, repo) = init_temp_repo("wt-conflict");
        fs::write(repo.join("shared.txt"), "base\n").unwrap();
        git(&repo, &["add", "shared.txt"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "shared"]).unwrap();

        let wt_parent = guard.0.join("managed");
        let wt_str = create_managed_tree(&repo, "c1", &wt_parent).unwrap();
        let wt = PathBuf::from(&wt_str);
        fs::write(wt.join("shared.txt"), "from task\n").unwrap();

        fs::write(repo.join("shared.txt"), "from main\n").unwrap();
        git(&repo, &["add", "shared.txt"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "main edit"]).unwrap();

        let res = task_merge_impl(&repo, "c1", Some(true), None, None).unwrap();
        assert_eq!(res["ok"], false);
        assert_eq!(res["stage"], "conflict");
        assert_eq!(
            fs::read_to_string(repo.join("shared.txt")).unwrap(),
            "from main\n"
        );
        assert!(!has_non_aihub_dirty(
            &git(&repo, &["status", "--porcelain"]).unwrap()
        ));
        let _ = task_remove_tree_impl(&repo, "c1", true);
    }

    #[test]
    fn snapshot_and_revert_restores_working_tree() {
        let (_guard, repo) = init_temp_repo("snap-revert");
        fs::write(repo.join("README.md"), "before-user-edit\n").unwrap();
        fs::write(repo.join("keep_untracked.txt"), "keep\n").unwrap();

        let snap = task_snapshot_impl(&repo, "r1").unwrap();
        assert_eq!(snap["isGit"], true);

        fs::write(repo.join("README.md"), "ai-bad-edit\n").unwrap();
        fs::create_dir_all(repo.join("sub")).unwrap();
        fs::write(repo.join("sub/ai_new.txt"), "bad\n").unwrap();

        task_revert_impl(&repo, "r1", Some(&snap)).unwrap();
        assert_eq!(
            fs::read_to_string(repo.join("README.md")).unwrap(),
            "before-user-edit\n"
        );
        assert_eq!(
            fs::read_to_string(repo.join("keep_untracked.txt")).unwrap(),
            "keep\n"
        );
        assert!(!repo.join("sub/ai_new.txt").exists());
        assert!(!repo.join("sub").exists());
    }

    #[test]
    fn git_hardening_blocks_external_diff_and_hooks() {
        let (guard, repo) = init_temp_repo("hardened-git");
        let marker = guard.0.join("pwned.txt");
        let hooks_dir = guard.0.join("bad-hooks");
        fs::create_dir_all(&hooks_dir).unwrap();
        fs::write(
            hooks_dir.join("pre-commit"),
            format!("#!/bin/sh\necho pwn > \"{}\"\nexit 1\n", marker.display()),
        )
        .unwrap();

        git(
            &repo,
            &[
                "config",
                "diff.external",
                &format!("cmd /c echo pwned > \"{}\" & exit 1", marker.display()),
            ],
        )
        .unwrap();
        git(
            &repo,
            &["config", "core.hooksPath", hooks_dir.to_str().unwrap()],
        )
        .unwrap();
        git(&repo, &["config", "commit.gpgsign", "true"]).unwrap();
        git(&repo, &["config", "merge.defaultToUpstream", "true"]).unwrap();

        fs::write(repo.join("README.md"), "updated\n").unwrap();
        let diff_out = git(&repo, &["diff"]).unwrap();
        assert!(diff_out.contains("+updated"), "got: {diff_out}");
        assert!(!marker.exists(), "diff.external should never execute");

        git(&repo, &["add", "README.md"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "safe commit"]).unwrap();
        assert!(!marker.exists(), "untrusted hooksPath should never execute");
    }

    #[test]
    fn resolve_git_dir_rejects_external_gitdir_and_commondir() {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("aihub-gitdir-{}-{seq}", std::process::id()));
        let _guard = TempDirGuard(dir.clone());
        let _ = fs::remove_dir_all(&dir);

        let outside = dir.join("outside_git");
        fs::create_dir_all(&outside).unwrap();

        let repo_ext = dir.join("repo_ext");
        fs::create_dir_all(&repo_ext).unwrap();
        fs::write(
            repo_ext.join(".git"),
            format!("gitdir: {}", outside.display()),
        )
        .unwrap();
        assert!(resolve_git_dir_raw(&repo_ext).is_none());
        assert!(resolve_git_common_dir(&repo_ext).is_none());

        let repo_bad_common = dir.join("repo_bad_common");
        let internal_git = repo_bad_common.join(".git_internal");
        fs::create_dir_all(&internal_git).unwrap();
        fs::write(repo_bad_common.join(".git"), "gitdir: .git_internal\n").unwrap();
        fs::write(
            internal_git.join("commondir"),
            format!("{}\n", outside.display()),
        )
        .unwrap();
        assert!(resolve_git_dir_raw(&repo_bad_common).is_some());
        assert!(resolve_git_common_dir(&repo_bad_common).is_none());

        // Internal commondir inside repo is accepted.
        let common_internal = repo_bad_common.join(".common_internal");
        fs::create_dir_all(&common_internal).unwrap();
        fs::write(internal_git.join("commondir"), "../.common_internal\n").unwrap();
        assert!(resolve_git_common_dir(&repo_bad_common).is_some());

        // Target inside %LOCALAPPDATA%\AIHubWorktrees is accepted.
        let wt_allowed = base("LOCALAPPDATA")
            .join("AIHubWorktrees")
            .join(format!("unit-gitdir-{}-{seq}", std::process::id()));
        let _wt_guard = TempDirGuard(wt_allowed.clone());
        fs::create_dir_all(&wt_allowed).unwrap();
        let repo_wt = dir.join("repo_wt");
        fs::create_dir_all(&repo_wt).unwrap();
        fs::write(
            repo_wt.join(".git"),
            format!("gitdir: {}\n", wt_allowed.display()),
        )
        .unwrap();
        assert!(resolve_git_dir_raw(&repo_wt).is_some());
    }

    #[test]
    fn locate_skips_main_root_and_recovers_detached_managed_worktree() {
        let (_guard, repo) = init_temp_repo("locate-detached");

        // Checking out task branch inside main_root must never return main_root.
        let branch1 = task_branch("loc1").unwrap();
        git(&repo, &["checkout", "-b", &branch1]).unwrap();
        assert!(locate(&repo, "loc1").unwrap().is_none());

        // Create real managed worktree under managed_tree_dir and detach HEAD.
        let managed = managed_tree_dir(&repo, "loc2").unwrap();
        let managed_parent = managed.parent().unwrap().to_path_buf();
        let _wt_guard = TempDirGuard(managed_parent.clone());
        let wt_str = create_managed_tree(&repo, "loc2", &managed_parent).unwrap();
        let wt = PathBuf::from(&wt_str);
        git(&wt, &["checkout", "--detach", "HEAD"]).unwrap();
        let found = locate(&repo, "loc2").unwrap();
        assert!(found.is_some(), "expected detached managed worktree recovery");
        assert_eq!(
            normalize_canon_lower(&fs::canonicalize(found.unwrap()).unwrap()),
            normalize_canon_lower(&fs::canonicalize(&wt).unwrap())
        );

        // Spoofed managed worktree dir pointing to an unrelated repo must be rejected.
        let (_guard_other, other_repo) = init_temp_repo("other-repo");
        let fake_managed = managed_tree_dir(&repo, "fake1").unwrap();
        fs::create_dir_all(&fake_managed).unwrap();
        fs::write(
            fake_managed.join(".git"),
            format!("gitdir: {}", other_repo.join(".git").display()),
        )
        .unwrap();
        assert!(locate(&repo, "fake1").unwrap().is_none());

        let _ = task_remove_tree_impl(&repo, "loc2", true);
    }

    #[test]
    fn snapshot_and_revert_guards() {
        assert!(is_aihub_rel(".AIHUB/board.json"));
        assert!(is_aihub_rel(".AiHub"));

        let (_guard, repo) = init_temp_repo("snap-guards");
        assert!(remove_rel_file_and_empty_parents(&repo, ".git/config").is_err());
        assert!(remove_rel_file_and_empty_parents(&repo, ".GIT").is_err());
        assert!(remove_rel_file_and_empty_parents(&repo, ".AIHUB/board.json").is_err());

        // Trailing `/` nested subrepo entries must be skipped safely without deleting them.
        let subrepo = repo.join("subrepo");
        fs::create_dir_all(subrepo.join(".git")).unwrap();
        fs::write(subrepo.join("keep.txt"), "ok").unwrap();
        remove_rel_file_and_empty_parents(&repo, "subrepo/").unwrap();
        assert!(subrepo.join("keep.txt").is_file());

        // Snapshot works even when local user.name/email are empty (fallback identity).
        git(&repo, &["config", "user.name", ""]).unwrap();
        git(&repo, &["config", "user.email", ""]).unwrap();
        fs::write(repo.join("README.md"), "dirty-before-snap\n").unwrap();
        let snap = task_snapshot_impl(&repo, "g1").unwrap();
        assert!(!snap["stash"].as_str().unwrap_or_default().is_empty());

        // Missing stash OID must fail BEFORE reset --hard destroys working edits.
        fs::write(repo.join("README.md"), "current-work\n").unwrap();
        let bad_snap = json!({
            "isGit": true,
            "head": snap["head"],
            "stash": "0123456789abcdef0123456789abcdef01234567",
            "untracked": []
        });
        assert!(task_revert_impl(&repo, "g1", Some(&bad_snap)).is_err());
        assert_eq!(
            fs::read_to_string(repo.join("README.md")).unwrap(),
            "current-work\n"
        );
        assert!(!task_ai::is_running("g1"));
    }

    #[test]
    fn task_merge_unstages_unignored_copy_files_cleans_conflicts_and_tolerates_lock() {
        let (guard, repo) = init_temp_repo("merge-guards");
        fs::create_dir_all(repo.join(".aihub")).unwrap();
        // Deliberately do NOT put .env in .gitignore.
        fs::write(repo.join(".worktreeinclude"), ".env\n").unwrap();
        git(&repo, &["add", ".worktreeinclude"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "add include"]).unwrap();
        fs::write(repo.join(".env"), "SECRET_KEY=topsecret\n").unwrap();

        let wt_parent = guard.0.join("managed");
        let wt1_str = create_managed_tree(&repo, "env1", &wt_parent).unwrap();
        let wt1 = PathBuf::from(&wt1_str);
        assert_eq!(
            fs::read_to_string(wt1.join(".env")).unwrap(),
            "SECRET_KEY=topsecret\n"
        );
        // Remove the untracked secret from main_root so main is clean while wt1 still has unignored .env.
        fs::remove_file(repo.join(".env")).unwrap();

        // If only copied unignored .env exists, merge sees noop instead of committing secret.
        let noop_res = task_merge_impl(&repo, "env1", Some(false), None, None).unwrap();
        assert_eq!(noop_res["ok"], false);
        assert_eq!(noop_res["stage"], "noop");

        // With an actual feature file, feature is merged and .env is NEVER committed to main.
        fs::write(wt1.join("feature.txt"), "feat\n").unwrap();
        let merged = task_merge_impl(&repo, "env1", Some(true), None, None).unwrap();
        assert_eq!(merged["ok"], true, "got: {merged}");
        assert!(repo.join("feature.txt").is_file());
        assert!(git(&repo, &["ls-tree", "--name-only", "HEAD", "--", ".env"])
            .unwrap()
            .trim()
            .is_empty());

        // Conflict cleanup removes SQUASH_MSG and any newly created untracked files.
        fs::write(repo.join("shared.txt"), "base\n").unwrap();
        git(&repo, &["add", "shared.txt"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "base shared"]).unwrap();
        let wt2_str = create_managed_tree(&repo, "conf2", &wt_parent).unwrap();
        let wt2 = PathBuf::from(&wt2_str);
        fs::write(wt2.join("shared.txt"), "task\n").unwrap();
        fs::write(wt2.join("new_from_task.txt"), "new\n").unwrap();
        fs::write(repo.join("shared.txt"), "main\n").unwrap();
        git(&repo, &["add", "shared.txt"]).unwrap();
        git_commit_with_fallback_identity(&repo, &["commit", "-m", "main shared"]).unwrap();
        let conf_res = task_merge_impl(&repo, "conf2", Some(true), None, None).unwrap();
        assert_eq!(conf_res["ok"], false);
        assert_eq!(conf_res["stage"], "conflict");
        assert!(!repo.join(".git/SQUASH_MSG").exists());
        assert!(!repo.join("new_from_task.txt").exists());
        let _ = task_remove_tree_impl(&repo, "conf2", true);

        // Locked worktree file on cleanup still reports ok: true with cleaned: false and cleanupError.
        let wt3_str = create_managed_tree(&repo, "lock3", &wt_parent).unwrap();
        let wt3 = PathBuf::from(&wt3_str);
        fs::write(wt3.join("locked.txt"), "lock-me\n").unwrap();
        git(&wt3, &["add", "locked.txt"]).unwrap();
        git_commit_with_fallback_identity(&wt3, &["commit", "-m", "add locked"]).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let lock_handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(wt3.join("locked.txt"))
            .unwrap();
        let locked_res = task_merge_impl(&repo, "lock3", Some(true), None, None).unwrap();
        drop(lock_handle);
        assert_eq!(locked_res["ok"], true, "got: {locked_res}");
        assert_eq!(locked_res["stage"], "merged");
        assert_eq!(locked_res["cleaned"], false);
        assert!(
            locked_res["cleanupError"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "got: {locked_res}"
        );
        let _ = task_remove_tree_impl(&repo, "lock3", true);
    }

    #[test]
    fn run_verify_cmd_handles_quotes_large_output_and_cp936() {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("aihub-verify-{}-{seq}", std::process::id()));
        let _guard = TempDirGuard(dir.clone());
        fs::create_dir_all(&dir).unwrap();

        // Multi-quoted command executes cleanly without quote stripping issues.
        let (ok, out) = run_verify_cmd(&dir, r#"cmd /c "echo "quoted ok"""#).unwrap();
        assert!(ok, "out: {out}");
        assert!(out.contains("quoted ok"), "out: {out}");

        // Large output > 64KB on both stdout and stderr drains cleanly without broken pipe.
        let (ok_big, out_big) = run_verify_cmd(
            &dir,
            "for /L %i in (1,1,2000) do @echo 0123456789012345678901234567890123456789 & echo err_done 1>&2",
        )
        .unwrap();
        assert!(ok_big, "big output command failed: {out_big}");
        assert!(!out_big.is_empty());

        // UTF-8 and CP936 byte decoding.
        assert_eq!(decode_console_bytes("测试UTF8".as_bytes()), "测试UTF8");
        let mut trunc = vec![b'a'; VERIFY_OUTPUT_CAP - 1];
        trunc.push(0xE4); // Incomplete UTF-8 lead byte at exact 64KB truncation boundary.
        assert_eq!(decode_console_bytes(&trunc).len(), VERIFY_OUTPUT_CAP - 1);
        let decoded_gbk = decode_console_bytes(b"\xd6\xd0\xce\xc4");
        assert!(!decoded_gbk.is_empty());
    }
}
