//! 应用管理核心（rayon 并行扫描 + 共享/运行中保护 + Homebrew 更新 + LaunchAgent 启停）

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use talos_protocol::{ExecutionItemResult, ItemStatus, PlanItem};
use talos_security::fs_guard::{capture_snapshot, current_uid, verify_snapshot};
use talos_security::protection;
use talos_security::supervisor::{SupervisedOutput, run_supervised};
mod uninstall;
pub use uninstall::{execute_uninstall_grouped, validate_uninstall_selection};
mod commands;
pub use commands::{execute_update_checked, execute_update_item};
use commands::{tool_version, trusted_tool};
mod inventory;
mod updates;
pub use updates::{
    Preflight, UpdateReport, execute_preflighted, preflight_updates, scan_updates,
    validate_update_selection,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub bundle_id: String,
    pub version: String,
    pub path: String,
    pub bytes: u64,
    pub running: bool,
    pub protected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protected_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevToolEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub version: String,
    pub path: String,
    pub manager: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brew_formula: Option<String>,
    pub has_update: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupEntry {
    pub id: String,
    pub label: String,
    pub path: String,
    pub program: Option<String>,
    pub domain: String,
    pub enabled: bool,
    pub manageable: bool,
    pub program_exists: bool,
    pub reason: String,
}

pub fn list_installed_apps(home_root: &Path) -> Vec<InstalledApp> {
    inventory::scan(home_root, true)
}

fn inspect_app_bundle(path: &Path, running_exes: &HashSet<String>) -> Option<InstalledApp> {
    inventory::inspect(path, running_exes, true)
}

pub fn build_uninstall_plan_items(
    home_root: &Path,
    app_paths: &[String],
    all_apps: &[InstalledApp],
) -> Vec<PlanItem> {
    build_uninstall_plan_items_with_protected(home_root, app_paths, all_apps, &[])
}

pub fn build_uninstall_plan_items_with_protected(
    home_root: &Path,
    app_paths: &[String],
    all_apps: &[InstalledApp],
    custom: &[String],
) -> Vec<PlanItem> {
    let running_exes = running_executable_paths();
    let other_bundles: HashSet<String> = all_apps
        .iter()
        .filter(|a| !app_paths.contains(&a.path))
        .map(|a| a.bundle_id.to_lowercase())
        .collect();
    let search_dirs = [
        ("Application Support", "应用支持数据"),
        ("Caches", "应用缓存"),
        ("Preferences", "偏好设置"),
        ("Containers", "沙箱容器"),
        ("Saved Application State", "窗口恢复状态"),
        ("Logs", "应用日志"),
        ("HTTPStorages", "网络存储"),
        ("WebKit", "WebKit 数据"),
    ];
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for raw in app_paths {
        let app_path = PathBuf::from(raw);
        if !all_apps.iter().any(|a| a.path == *raw && !a.protected) {
            continue;
        }
        let Some(info) = inspect_app_bundle(&app_path, &running_exes) else {
            continue;
        };
        if !all_apps
            .iter()
            .any(|a| a.path == *raw && a.bundle_id == info.bundle_id)
        {
            continue;
        }
        let app_id = uninstall::bundle_key(&app_path, &info.bundle_id);
        let plist_snap = capture_snapshot(&app_path.join("Contents/Info.plist")).ok();
        let conflict = all_apps
            .iter()
            .any(|a| a.path != *raw && a.bundle_id.eq_ignore_ascii_case(&info.bundle_id));
        if seen.insert(app_path.clone()) {
            items.push(PlanItem {
                id: app_id.clone(),
                title: format!("应用本体 · {}", info.name),
                category: "应用".into(), group: Some(info.name.clone()), path: Some(info.path.clone()),
                bytes: info.bytes, protected: info.protected, selected_by_default: !info.protected, requires_admin: false,
                reason: info.protected_reason.clone().or_else(|| Some("应用本体移入废纸篓，可在 Finder 恢复。".into())),
                snapshot: capture_snapshot(&app_path).ok(),
                metadata: json!({ "bundleId": info.bundle_id, "role": "app_bundle", "ownerPath": raw, "ownerId":app_id,"ownerPlist":plist_snap,"conflict":conflict }),
            });
        }
        let target_l = info.bundle_id.to_lowercase();
        let vendor = target_l.split('.').take(2).collect::<Vec<_>>().join(".");
        for (sub, label) in search_dirs {
            let Ok(rd) = fs::read_dir(home_root.join("Library").join(sub)) else {
                continue;
            };
            for p in rd.flatten().map(|e| e.path()) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let nl = name.to_lowercase();
                let exact = nl == target_l
                    || nl == format!("{target_l}.plist")
                    || nl == format!("{target_l}.savedstate");
                let fuzzy = !exact
                    && vendor.len() >= 6
                    && nl.starts_with(&format!("{vendor}."))
                    && nl.contains(&info.name.to_lowercase());
                if (!exact && !fuzzy) || !seen.insert(p.clone()) {
                    continue;
                }
                let shared = fuzzy
                    || conflict
                    || other_bundles
                        .iter()
                        .any(|b| uninstall::related(b, &target_l));
                let protected = info.protected || shared;
                let snap = capture_snapshot(&p).ok();
                let bytes = if p.is_dir() {
                    accurate_dir_size(&p)
                } else {
                    fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0)
                };
                items.push(PlanItem {
                    id: format!("uninstall-rem-{}",uninstall::bundle_key(&p,&info.bundle_id)),
                    title: format!("{label} · {name}"), category: label.into(), group: Some(info.name.clone()),
                    path: Some(p.to_string_lossy().into_owned()), bytes, protected, selected_by_default: !protected, requires_admin: false,
                    reason: if info.protected { info.protected_reason.clone() }
                        else if shared { Some("疑似与其他应用共享或归属不明确，已自动保护保留。".into()) }
                        else { Some(format!("精确匹配 Bundle ID ({})，移入废纸篓可恢复。", info.bundle_id)) },
                    snapshot: snap, metadata: json!({ "bundleId": info.bundle_id, "role": "remnant", "ownerPath": raw,"ownerId":app_id }),
                });
            }
        }
    }
    for item in items.iter_mut().filter(|i| !i.protected) {
        let Some(p) = item.path.as_deref() else {
            continue;
        };
        let bundle = item.metadata["role"] == "app_bundle";
        if let Some(why) = protection::uninstall_reason(Path::new(p), home_root, custom, bundle) {
            item.protected = true;
            item.selected_by_default = false;
            item.reason = Some(why);
        }
    }
    uninstall::protect_groups(&mut items);
    items
}

pub fn execute_uninstall_item(
    item: &PlanItem,
    sandbox_trash: Option<&Path>,
) -> ExecutionItemResult {
    execute_uninstall_item_with_protected(item, sandbox_trash, &[])
}

pub fn execute_uninstall_item_with_protected(
    item: &PlanItem,
    sandbox_trash: Option<&Path>,
    custom_protected: &[String],
) -> ExecutionItemResult {
    execute_uninstall_grouped(item, sandbox_trash, custom_protected, &[])
}

fn move_uninstall_item(
    item: &PlanItem,
    sandbox_trash: Option<&Path>,
    custom_protected: &[String],
) -> ExecutionItemResult {
    let mk = |status, bytes, msg: String| ExecutionItemResult {
        id: item.id.clone(),
        title: item.title.clone(),
        status,
        bytes,
        message: msg,
    };
    if item.protected {
        return mk(
            ItemStatus::Skipped,
            0,
            item.reason
                .clone()
                .unwrap_or_else(|| "受保护项目，已跳过。".into()),
        );
    }
    let Some(ref raw) = item.path else {
        return mk(ItemStatus::Failed, 0, "缺少路径。".into());
    };
    let path = Path::new(raw);
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return mk(
            ItemStatus::Skipped,
            0,
            "目标为符号链接，已拒绝删除。".into(),
        );
    }
    let app_bundle = item.metadata["role"] == "app_bundle";
    if let Some(why) = protection::uninstall_reason(
        path,
        &protection::current_home(),
        custom_protected,
        app_bundle,
    ) {
        return mk(ItemStatus::Skipped, 0, why);
    }
    if item.metadata.get("role").and_then(|v| v.as_str()) == Some("app_bundle")
        && running_executable_paths()
            .iter()
            .any(|e| e.starts_with(raw))
    {
        return mk(
            ItemStatus::Skipped,
            0,
            "应用正在运行中，已保护跳过。".into(),
        );
    }
    let Some(ref snap) = item.snapshot else {
        return mk(
            ItemStatus::Skipped,
            0,
            "缺少文件快照校验信息，已拒绝删除。".into(),
        );
    };
    if snap.path != *raw {
        return mk(ItemStatus::Skipped, 0, "目标路径与计划快照不符。".into());
    }
    match verify_snapshot(snap) {
        Ok(true) => {}
        Ok(false) => {
            return mk(
                ItemStatus::Skipped,
                0,
                "目标在确认后已变化，已保护跳过。".into(),
            );
        }
        Err(e) => return mk(ItemStatus::Failed, 0, format!("快照校验失败：{e}")),
    }
    let res = match sandbox_trash {
        Some(dir) => fs::rename(path, dir.join(path.file_name().unwrap_or_default()))
            .map_err(|e| e.to_string()),
        None => move_to_system_trash(path),
    };
    match res {
        Ok(()) => mk(ItemStatus::Success, item.bytes, "已移入废纸篓。".into()),
        Err(e) => mk(ItemStatus::Failed, 0, format!("移入废纸篓失败：{e}")),
    }
}

/// 在 macOS 上使用原生 `NSFileManager` 移入废纸篓，避免 Finder AppleScript 弹窗阻断。
fn move_to_system_trash(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut ctx = trash::TrashContext::new();
        ctx.set_delete_method(DeleteMethod::NsFileManager);
        ctx.delete(path).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        trash::delete(path).map_err(|e| e.to_string())
    }
}

/// 全核并行极速探测本机编程工具与运行时（不阻塞等 brew Ruby，毫秒级返回；更新由 updates-plan 异步合并）
pub fn list_dev_tools(home_root: &Path, _cancelled: &Arc<AtomicBool>) -> Vec<DevToolEntry> {
    let specs: &[(&str, &str, &str, &str, Option<&str>)] = &[
        ("Node.js", "node", "JavaScript / TS", "-v", Some("node")),
        ("npm", "npm", "JavaScript / TS", "-v", None),
        ("Bun", "bun", "JavaScript / TS", "--version", Some("bun")),
        ("pnpm", "pnpm", "JavaScript / TS", "-v", Some("pnpm")),
        ("Rust (rustc)", "rustc", "Rust", "--version", Some("rust")),
        ("Cargo", "cargo", "Rust", "--version", Some("rust")),
        (
            "Python 3",
            "python3",
            "Python",
            "--version",
            Some("python@3"),
        ),
        ("uv", "uv", "Python", "--version", Some("uv")),
        ("Go", "go", "Go", "version", Some("go")),
        ("Swift", "swift", "Apple / Swift", "--version", None),
        ("Git", "git", "版本控制", "--version", Some("git")),
        ("Homebrew", "brew", "包管理器", "--version", None),
        ("Docker", "docker", "容器", "--version", None),
        ("Claude Code", "claude", "AI / Agent CLI", "--version", None),
        ("Codex CLI", "codex", "AI / Agent CLI", "--version", None),
    ];

    let dirs = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home_root.join(".bun/bin"),
        home_root.join(".cargo/bin"),
        home_root.join(".local/bin"),
        PathBuf::from("/usr/bin"),
    ];

    let mut tools: Vec<DevToolEntry> = specs
        .par_iter()
        .filter_map(|&(display, bin, cat, arg, formula_hint)| {
            let bin_path = dirs
                .iter()
                .map(|d| d.join(bin))
                .find(|p| trusted_tool(p, home_root))?;
            let path_str = bin_path.to_string_lossy().into_owned();
            let version = tool_version(&bin_path, arg, _cancelled)?;
            let resolved_s = fs::canonicalize(&bin_path)
                .unwrap_or(bin_path)
                .to_string_lossy()
                .into_owned();
            let manager =
                if resolved_s.contains("/Cellar/") || path_str.starts_with("/opt/homebrew/") {
                    "Homebrew"
                } else if resolved_s.contains(".rustup") || resolved_s.contains(".cargo") {
                    "rustup / Cargo"
                } else if resolved_s.contains(".bun") {
                    "Bun"
                } else if resolved_s.contains(".nvm") || resolved_s.contains("fnm") {
                    "Node 版本管理器"
                } else if path_str.starts_with("/usr/bin/")
                    || resolved_s.contains("Xcode")
                    || resolved_s.contains("CommandLineTools")
                {
                    "macOS / Xcode"
                } else {
                    "官方安装"
                };
            Some(DevToolEntry {
                id: format!("tool:{bin}"),
                name: display.into(),
                category: cat.into(),
                version,
                path: path_str,
                manager: manager.into(),
                has_update: false,
                latest_version: None,
                brew_formula: formula_hint.filter(|_| manager == "Homebrew").map(|hint| {
                    resolved_s
                        .split_once("/Cellar/")
                        .and_then(|(_, rest)| rest.split('/').next())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(hint)
                        .to_owned()
                }),
            })
        })
        .collect();
    tools.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.cmp(&b.name))
    });
    tools
}

fn clean_version_line(line: &str) -> String {
    for token in line.split_whitespace() {
        let trimmed = token
            .trim_start_matches("go")
            .trim_start_matches('v')
            .trim_end_matches(',');
        if trimmed.len() <= 48
            && trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
            && trimmed.contains('.')
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b'_'))
        {
            return trimmed.to_string();
        }
    }
    "已安装".into()
}

pub fn list_user_startup_items(home_root: &Path) -> Vec<StartupEntry> {
    let disabled_map = query_launchctl_disabled(current_uid(), &AtomicBool::new(false)).ok();
    let Ok(rd) = fs::read_dir(home_root.join("Library/LaunchAgents")) else {
        return Vec::new();
    };
    let mut entries: Vec<StartupEntry> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("plist"))
        .filter_map(|p| {
            let dict = plist::Value::from_file(&p).ok()?.into_dictionary()?;
            let label = dict.get("Label")?.as_string()?.to_string();
            let program = dict
                .get("Program")
                .and_then(|v| v.as_string())
                .map(String::from)
                .or_else(|| {
                    dict.get("ProgramArguments")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_string())
                        .map(String::from)
                });
            let exists = program.as_deref().is_some_and(|pr| Path::new(pr).exists());
            let is_apple = label.starts_with("com.apple.");
            Some(StartupEntry {
                id: format!("launchagent:{label}"),
                enabled: !disabled_map
                    .as_ref()
                    .and_then(|m| m.get(&label))
                    .copied()
                    .unwrap_or(false),
                manageable: !is_apple && disabled_map.is_some(),
                program_exists: exists,
                domain: format!("gui/{}", current_uid()),
                reason: if disabled_map.is_none() {
                    "无法核实启动项状态，暂不允许更改。".into()
                } else if is_apple {
                    "系统内置条目，保留手动管理。".into()
                } else if !exists {
                    "目标程序缺失。".into()
                } else {
                    "当前用户域 LaunchAgent，启停不删除 plist。".into()
                },
                label,
                path: p.to_string_lossy().into_owned(),
                program,
            })
        })
        .collect();
    entries.sort_by(|a, b| a.label.cmp(&b.label));
    entries
}

pub fn build_startup_plan_items(
    home_root: &Path,
    labels: &[String],
    enable: bool,
) -> Vec<PlanItem> {
    let wanted: HashSet<&str> = labels.iter().map(String::as_str).collect();
    list_user_startup_items(home_root).into_iter().filter(|e| wanted.contains(e.label.as_str())).map(|e| PlanItem {
        id: format!("startup-{}-{}", if enable { "en" } else { "dis" }, e.label),
        title: e.label.clone(), category: "用户启动项".into(), group: Some(e.domain.clone()),
        path: Some(e.path.clone()), bytes: 0, protected: !e.manageable, selected_by_default: e.manageable, requires_admin: false,
        reason: Some(e.reason), snapshot: capture_snapshot(Path::new(&e.path)).ok(),
        metadata: json!({ "label": e.label, "enable": enable,
            "iconPath": e.program.as_deref().filter(|path| e.program_exists && path.contains(".app/")) }),
    }).collect()
}

pub fn execute_startup_item(item: &PlanItem, cancelled: &Arc<AtomicBool>) -> ExecutionItemResult {
    execute_startup_checked(item, cancelled).0
}

pub fn execute_startup_checked(
    item: &PlanItem,
    cancelled: &Arc<AtomicBool>,
) -> (ExecutionItemResult, bool) {
    let mk = |status, msg: String| {
        (
            ExecutionItemResult {
                id: item.id.clone(),
                title: item.title.clone(),
                status,
                bytes: 0,
                message: msg,
            },
            true,
        )
    };
    if item.protected {
        return mk(ItemStatus::Skipped, "受保护启动项，已跳过。".into());
    }
    let Some(snapshot) = &item.snapshot else {
        return mk(ItemStatus::Skipped, "启动项缺少快照，已跳过。".into());
    };
    if item.path.as_ref() != Some(&snapshot.path) || !matches!(verify_snapshot(snapshot), Ok(true))
    {
        return mk(ItemStatus::Skipped, "plist 文件已变化，已保护跳过。".into());
    }
    let Some(label) = item.metadata.get("label").and_then(|v| v.as_str()) else {
        return mk(ItemStatus::Failed, "缺少 Label。".into());
    };
    if label.is_empty()
        || label.starts_with('-')
        || label.starts_with("com.apple.")
        || label.contains("..")
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return mk(
            ItemStatus::Skipped,
            "启动项 Label 不合法或属于系统保留域，已拒绝。".into(),
        );
    }
    let Some(enable) = item.metadata.get("enable").and_then(|v| v.as_bool()) else {
        return mk(ItemStatus::Skipped, "缺少启动项状态。".into());
    };
    let uid = current_uid();
    let status = |settled| {
        let mut result = mk(ItemStatus::Partial, "启动项状态未核实，请检查。".into());
        result.1 = settled;
        result
    };
    let Ok(path) = talos_security::fs_guard::canonical_no_symlink(&snapshot.path) else {
        return mk(ItemStatus::Skipped, "启动项路径无效。".into());
    };
    let root = protection::current_home().join("Library/LaunchAgents");
    if path.parent() != fs::canonicalize(&root).ok().as_deref()
        || !plist::Value::from_file(&path).is_ok_and(|v| {
            v.as_dictionary()
                .and_then(|d| d.get("Label"))
                .and_then(|v| v.as_string())
                == Some(label)
        })
    {
        return mk(ItemStatus::Skipped, "启动项身份无法核实。".into());
    }
    let before = match query_launchctl_disabled(uid, cancelled) {
        Ok(v) => v,
        Err(settled) => return status(settled),
    };
    if before.get(label).copied().unwrap_or(false) != enable {
        return mk(ItemStatus::Skipped, "启动项状态已变化。".into());
    }
    if !verify_snapshot(snapshot).unwrap_or(false) {
        return mk(ItemStatus::Skipped, "启动项已变化。".into());
    }
    let mut cmd = Command::new("/bin/launchctl");
    cmd.args([
        if enable { "enable" } else { "disable" },
        &format!("gui/{uid}/{label}"),
    ]);
    match run_supervised(&mut cmd, Duration::from_secs(15), cancelled) {
        Ok(SupervisedOutput::Finished(out)) if out.status.success() => {
            let now = match query_launchctl_disabled(uid, cancelled) {
                Ok(v) => v,
                Err(settled) => return status(settled),
            };
            if now.get(label).copied().unwrap_or(false) != enable {
                mk(
                    ItemStatus::Success,
                    if enable {
                        "已启用并核实状态。".into()
                    } else {
                        "已停用并核实状态。".into()
                    },
                )
            } else {
                status(true)
            }
        }
        Ok(SupervisedOutput::Finished(_)) => mk(ItemStatus::Failed, "launchctl 执行失败。".into()),
        Ok(SupervisedOutput::Cancelled { settled } | SupervisedOutput::TimedOut { settled }) => {
            status(settled)
        }
        Err(_) => mk(ItemStatus::Failed, "启动命令未完成。".into()),
    }
}

fn query_launchctl_disabled(uid: u32, cancel: &AtomicBool) -> Result<HashMap<String, bool>, bool> {
    let mut cmd = Command::new("/bin/launchctl");
    cmd.args(["print-disabled", &format!("gui/{uid}")]);
    let out = match run_supervised(&mut cmd, Duration::from_secs(8), cancel) {
        Ok(SupervisedOutput::Finished(out))
            if out.status.success() && out.stdout.len() < 8 * 1024 * 1024 =>
        {
            out
        }
        Ok(SupervisedOutput::TimedOut { settled } | SupervisedOutput::Cancelled { settled }) => {
            return Err(settled);
        }
        _ => return Err(true),
    };
    let text = std::str::from_utf8(&out.stdout).map_err(|_| true)?;
    if !text.contains('{') || !text.contains('}') {
        return Err(true);
    }
    Ok(text
        .lines()
        .filter_map(|line| {
            let (k, v) = line.trim().split_once("=>")?;
            let label = k.trim().trim_matches('"').to_string();
            let val = v.trim();
            if val.starts_with("disabled") || val.starts_with("true") {
                Some((label, true))
            } else if val.starts_with("enabled") || val.starts_with("false") {
                Some((label, false))
            } else {
                None
            }
        })
        .collect())
}

fn running_executable_paths() -> HashSet<String> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet),
    );
    sys.processes()
        .values()
        .filter_map(|p| p.exe().map(|e| e.to_string_lossy().into_owned()))
        .collect()
}

const APP_SIZE_CACHE_TTL: Duration = Duration::from_secs(30);
type AppSizeEntry = (u64, std::time::Instant, u64);
type AppSizeCache = Mutex<HashMap<PathBuf, AppSizeEntry>>;

fn app_size_cache() -> &'static AppSizeCache {
    static CACHE: OnceLock<AppSizeCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 真实目录物理块占用统计（无文件数截断 + 硬链接去重 + 短 TTL mtime 缓存，避免深层子目录变更长期脏读）
fn accurate_dir_size(path: &Path) -> u64 {
    let mtime = fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if mtime > 0
        && let Ok(guard) = app_size_cache().lock()
        && let Some(&(cached_mtime, cached_at, cached_size)) = guard.get(path)
        && cached_mtime == mtime
        && cached_at.elapsed() < APP_SIZE_CACHE_TTL
    {
        return cached_size;
    }

    let (mut total, mut seen) = (0u64, HashSet::<(u64, u64)>::new());
    if protection::no_scan(path) {
        return 0;
    }
    for entry in jwalk::WalkDir::new(path)
        .skip_hidden(false)
        .follow_links(false)
        .process_read_dir(|_, _, _, children| {
            children.retain(|e| {
                e.as_ref()
                    .map_or(true, |v| !protection::no_scan_name(&v.file_name))
            })
        })
        .parallelism(jwalk::Parallelism::Serial)
    {
        if let Ok(m) = entry.and_then(|e| e.metadata())
            && m.is_file()
        {
            if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) {
                continue;
            }
            let blocks = m.blocks().saturating_mul(512);
            total = total.saturating_add(if blocks > 0 { blocks } else { m.len() });
        }
    }
    if mtime > 0
        && let Ok(mut guard) = app_size_cache().lock()
    {
        let now = std::time::Instant::now();
        guard.retain(|_, (_, at, _)| now.duration_since(*at) < APP_SIZE_CACHE_TTL);
        guard.insert(path.to_path_buf(), (mtime, now, total));
    }
    total
}

/// 扫描已卸载应用的孤立残留（保守高精度：仅识别 3 段反向域名 Bundle ID 命名条目，排除 Apple/系统/当前已安装及其嵌套组件/活跃 LaunchAgent/AI 资产）
pub fn scan_orphan_remnants(
    home_root: &Path,
    custom_protected: &[String],
    cancelled: &Arc<AtomicBool>,
) -> Vec<PlanItem> {
    let installed_bundles = collect_installed_and_active_bundle_ids(home_root);
    let installed_vendor_products: HashSet<String> = installed_bundles
        .iter()
        .filter_map(|b| bundle_without_tld(b))
        .collect();

    let safe_prefixes = [
        "com.apple.",
        "group.com.apple.",
        "local.talos.",
        "com.talos.",
        "ai.talos.",
        "org.swift.",
        "com.google.googleupdater",
        "com.anthropic.",
        "com.openai.",
        "com.docker.",
        "com.microsoft.vscode",
        "com.todesktop.230313mzl4w4u92",
        "com.google.antigravity",
    ];
    let sensitive_words = [
        "noos",
        "sanctum",
        "memory",
        "brain",
        "keychain",
        "cloudkit",
        "tcc",
        "ollama",
        "huggingface",
        "lmstudio",
        "lm-studio",
        "ssh",
        "gnupg",
    ];
    let scan_dirs = [
        ("Caches", "孤立缓存"),
        ("Saved Application State", "孤立窗口状态"),
        ("HTTPStorages", "孤立网络存储"),
        ("WebKit", "孤立 WebKit 数据"),
        ("Containers", "孤立沙箱容器"),
        ("Preferences", "孤立偏好设置"),
    ];

    let mut candidates: Vec<(PathBuf, String, &'static str)> = Vec::new();
    let mut seen = HashSet::<PathBuf>::new();

    for (sub, label) in scan_dirs {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let dir = home_root.join("Library").join(sub);
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if !seen.insert(p.clone()) {
                continue;
            }
            if fs::symlink_metadata(&p)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(true)
            {
                continue;
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let raw_lower = name.to_lowercase();
            let normalized = raw_lower
                .trim_end_matches(".plist")
                .trim_end_matches(".savedstate")
                .trim_end_matches(".binarycookies");

            if !looks_like_bundle_id(normalized) {
                continue;
            }
            if safe_prefixes
                .iter()
                .any(|pref| normalized.starts_with(pref))
            {
                continue;
            }
            if sensitive_words.iter().any(|w| normalized.contains(w)) {
                continue;
            }
            if protection::reason(&p, home_root, custom_protected).is_some() {
                continue;
            }

            // 与已安装应用（含嵌套 Helper/PlugIn/LoginItem、活跃 LaunchAgent、伴随别名及跨 TLD 同名包）匹配则跳过
            let belongs_to_installed = installed_bundles.iter().any(|b| {
                normalized == b
                    || normalized.starts_with(&format!("{b}."))
                    || b.starts_with(&format!("{normalized}."))
            }) || bundle_without_tld(normalized)
                .is_some_and(|vp| installed_vendor_products.contains(&vp));
            if belongs_to_installed {
                continue;
            }

            candidates.push((p, name, label));
        }
    }

    let mut items: Vec<PlanItem> = candidates
        .into_par_iter()
        .filter_map(|(p, name, label)| {
            if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            let bytes =
                protection::cleanable_bytes(&p, home_root, custom_protected, cancelled).ok()?;
            if bytes == 0 {
                return None;
            }
            let snap = capture_snapshot(&p).ok()?;
            Some(PlanItem {
                id: format!("orphan-{}-{}", snap.dev, snap.ino),
                title: format!("{label} · {name}"),
                category: label.into(),
                group: Some("孤立残留".into()),
                path: Some(p.to_string_lossy().into_owned()),
                bytes,
                protected: false,
                selected_by_default: false,
                requires_admin: false,
                reason: Some("未在已安装应用中匹配到此 Bundle ID，移入废纸篓可随时恢复。".into()),
                snapshot: Some(snap),
                metadata: json!({ "role": "orphan_remnant", "entryName": name }),
            })
        })
        .collect();

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    items
}

fn bundle_without_tld(bundle_id: &str) -> Option<String> {
    let mut parts = bundle_id.split('.');
    let _tld = parts.next()?;
    let vendor = parts.next()?;
    let product = parts.next()?;
    if vendor.is_empty() || product.is_empty() {
        return None;
    }
    let mut rest = vec![vendor, product];
    rest.extend(parts);
    Some(rest.join("."))
}

fn read_bundle_id_from_plist(info_plist: &Path) -> Option<String> {
    let val = plist::Value::from_file(info_plist).ok()?;
    let dict = val.into_dictionary()?;
    let bid = dict.get("CFBundleIdentifier")?.as_string()?;
    let lower = bid.trim().to_lowercase();
    (!lower.is_empty()).then_some(lower)
}

fn collect_nested_bundle_ids(app_path: &Path, out: &mut HashSet<String>) {
    let contents = app_path.join("Contents");
    let nested_dirs = [
        contents.join("MacOS"),
        contents.join("Helpers"),
        contents.join("PlugIns"),
        contents.join("Frameworks"),
        contents.join("Library/LoginItems"),
        contents.join("Library/QuickLook"),
        contents.join("XPCServices"),
    ];
    for dir in nested_dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str());
            if !matches!(ext, Some("app" | "appex" | "xpc" | "framework" | "qlgenerator")) {
                continue;
            }
            for rel in ["Contents/Info.plist", "Resources/Info.plist", "Info.plist"] {
                if let Some(bid) = read_bundle_id_from_plist(&p.join(rel)) {
                    out.insert(bid);
                    break;
                }
            }
        }
    }
}

fn collect_launch_agent_bundle_ids(home_root: &Path, out: &mut HashSet<String>) {
    let agent_dirs = [
        home_root.join("Library/LaunchAgents"),
        PathBuf::from("/Library/LaunchAgents"),
        PathBuf::from("/Library/LaunchDaemons"),
    ];
    for dir in agent_dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("plist") {
                continue;
            }
            let Ok(val) = plist::Value::from_file(&p) else {
                continue;
            };
            let Some(dict) = val.into_dictionary() else {
                continue;
            };
            if let Some(label) = dict.get("Label").and_then(|v| v.as_string()) {
                let lower = label.trim().to_lowercase();
                if !lower.is_empty() {
                    out.insert(lower);
                }
            }
            if let Some(assoc) = dict
                .get("AssociatedBundleIdentifiers")
                .and_then(|v| v.as_array())
            {
                for item in assoc {
                    if let Some(s) = item.as_string() {
                        let lower = s.trim().to_lowercase();
                        if !lower.is_empty() {
                            out.insert(lower);
                        }
                    }
                }
            }
        }
    }
}

/// 收集当前已安装应用（含嵌套 Helper/PlugIn/LoginItem）、活跃 LaunchAgent 及已安装主应用的已知伴随前缀。
fn collect_installed_and_active_bundle_ids(home_root: &Path) -> HashSet<String> {
    let mut bundles = HashSet::new();
    let app_roots = [
        PathBuf::from("/Applications"),
        home_root.join("Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    for root in app_roots {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            if let Some(bid) = read_bundle_id_from_plist(&p.join("Contents/Info.plist")) {
                bundles.insert(bid);
            }
            collect_nested_bundle_ids(&p, &mut bundles);
        }
    }

    collect_launch_agent_bundle_ids(home_root, &mut bundles);

    // 仅当主应用确实已安装时，将其官方伴随前缀加入活跃集合，卸载主应用后仍可正常检出
    const COMPANION_ALIASES: &[(&str, &[&str])] = &[
        (
            "com.tencent.meeting",
            &["com.tencent.wemeet", "com.tencent.tds.bugly"],
        ),
        ("com.tencent.xinwechat", &["com.tencent.tds.bugly"]),
        ("com.tencent.qqmusicmac", &["com.tencent.tds.bugly"]),
        ("com.tencent.qq", &["com.tencent.tds.bugly"]),
        (
            "com.epicgames.epicgameslauncher",
            &["com.epicgames.epicgamesmodsdk"],
        ),
        (
            "com.docker.docker",
            &["com.electron.dockerdesktop", "com.docker.sailor"],
        ),
        ("com.google.chrome", &["com.google.keystone"]),
    ];
    let snapshot: Vec<String> = bundles.iter().cloned().collect();
    for (primary, companions) in COMPANION_ALIASES {
        if snapshot
            .iter()
            .any(|b| b == primary || b.starts_with(&format!("{primary}.")))
        {
            for &alias in *companions {
                bundles.insert(alias.to_owned());
            }
        }
    }

    bundles
}

fn looks_like_bundle_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 3 {
        return false;
    }
    let tld = parts[0];
    if !matches!(
        tld,
        "com"
            | "org"
            | "net"
            | "io"
            | "app"
            | "dev"
            | "me"
            | "co"
            | "cn"
            | "ai"
            | "gg"
            | "tv"
            | "uk"
            | "de"
            | "fr"
            | "jp"
    ) {
        return false;
    }
    parts.iter().all(|seg| {
        !seg.is_empty()
            && seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn uninstall_plan_protects_shared_remnants() {
        let home = tempdir().unwrap();
        let app_dir = home.path().join("Applications/Demo.app/Contents");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(app_dir.join("Info.plist"), r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.demo</string><key>CFBundleName</key><string>Demo</string><key>CFBundleShortVersionString</key><string>1.0.0</string></dict></plist>"#).unwrap();
        let exact = home.path().join("Library/Caches/com.example.demo");
        fs::create_dir_all(&exact).unwrap();
        fs::write(exact.join("a.bin"), b"1234").unwrap();
        let apps = list_installed_apps(home.path());
        let demo = apps
            .iter()
            .find(|a| a.bundle_id == "com.example.demo")
            .unwrap();
        let items =
            build_uninstall_plan_items(home.path(), std::slice::from_ref(&demo.path), &apps);
        assert!(items.iter().any(|i| i.title.contains("应用本体")));
        assert!(
            items
                .iter()
                .any(|i| i.title.contains("com.example.demo") && !i.protected)
        );
    }

    #[test]
    fn orphan_scan_finds_uninstalled_bundle_and_skips_installed_and_apple() {
        let home = tempdir().unwrap();
        let app_dir = home.path().join("Applications/Alive.app/Contents");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(app_dir.join("Info.plist"), r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.vendor.alive</string><key>CFBundleName</key><string>Alive</string></dict></plist>"#).unwrap();

        let alive_cache = home.path().join("Library/Caches/com.vendor.alive");
        let ghost_cache = home.path().join("Library/Caches/com.vendor.ghostapp");
        let apple_cache = home.path().join("Library/Caches/com.apple.Safari");
        let protected_cache = home.path().join("Library/Caches/com.vendor.keepme");
        for d in [&alive_cache, &ghost_cache, &apple_cache, &protected_cache] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("data.bin"), vec![1u8; 4096]).unwrap();
        }

        let orphans = scan_orphan_remnants(
            home.path(),
            &[protected_cache.to_string_lossy().into_owned()],
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(
            orphans
                .iter()
                .any(|i| i.title.contains("com.vendor.ghostapp"))
        );
        assert!(!orphans.iter().any(|i| i.title.contains("com.vendor.alive")));
        assert!(!orphans.iter().any(|i| i.title.contains("com.apple.Safari")));
        assert!(
            !orphans
                .iter()
                .any(|i| i.title.contains("com.vendor.keepme"))
        );
    }

    #[test]
    fn orphan_scan_skips_nested_helpers_tld_variants_launch_agents_and_companions() {
        let home = tempdir().unwrap();

        // 1. 嵌套 Helper .app（模拟 Docker.app 内嵌 com.electron.dockerdesktop）
        let nested_app =
            home.path()
                .join("Applications/ContainerTool.app/Contents/MacOS/Desktop Helper.app/Contents");
        fs::create_dir_all(&nested_app).unwrap();
        fs::write(
            home.path()
                .join("Applications/ContainerTool.app/Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.container</string></dict></plist>"#,
        )
        .unwrap();
        fs::write(
            nested_app.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.electron.containerhelper</string></dict></plist>"#,
        )
        .unwrap();

        // 2. 跨 TLD 同名包（模拟 org.freecad.FreeCAD vs com.freecad.FreeCAD.plist）
        let cad_app = home.path().join("Applications/CadApp.app/Contents");
        fs::create_dir_all(&cad_app).unwrap();
        fs::write(
            cad_app.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.samplecad.SampleCAD</string></dict></plist>"#,
        )
        .unwrap();

        // 3. 活跃 LaunchAgent Label（模拟 com.google.keystone.agent）
        let agents_dir = home.path().join("Library/LaunchAgents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(
            agents_dir.join("com.sample.updater.agent.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key><string>com.sample.updater.agent</string></dict></plist>"#,
        )
        .unwrap();

        // 4. 已安装腾讯系主应用时，其共享 Bugly SDK 偏好不应误判为孤儿
        let tencent_app = home.path().join("Applications/SampleWeChat.app/Contents");
        fs::create_dir_all(&tencent_app).unwrap();
        fs::write(
            tencent_app.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.tencent.xinWeChat</string></dict></plist>"#,
        )
        .unwrap();

        let prefs = home.path().join("Library/Preferences");
        fs::create_dir_all(&prefs).unwrap();
        for name in [
            "com.electron.containerhelper.plist",
            "com.samplecad.SampleCAD.plist",
            "com.sample.updater.agent.plist",
            "com.tencent.tds.bugly.plist",
            "com.removed.realorphan.plist",
        ] {
            fs::write(prefs.join(name), b"bplist00").unwrap();
        }

        let orphans = scan_orphan_remnants(home.path(), &[], &Arc::new(AtomicBool::new(false)));
        let titles: Vec<&str> = orphans.iter().map(|i| i.title.as_str()).collect();
        assert!(
            !titles
                .iter()
                .any(|t| t.contains("com.electron.containerhelper")),
            "nested helper must not be flagged as orphan: {titles:?}"
        );
        assert!(
            !titles
                .iter()
                .any(|t| t.contains("com.samplecad.SampleCAD")),
            "cross-TLD same vendor.product must not be flagged as orphan: {titles:?}"
        );
        assert!(
            !titles
                .iter()
                .any(|t| t.contains("com.sample.updater.agent")),
            "active LaunchAgent preference must not be flagged as orphan: {titles:?}"
        );
        assert!(
            !titles.iter().any(|t| t.contains("com.tencent.tds.bugly")),
            "active Tencent Bugly SDK preference must not be flagged when WeChat is installed: {titles:?}"
        );
        assert!(
            titles.iter().any(|t| t.contains("com.removed.realorphan")),
            "real uninstalled app preference must still be detected: {titles:?}"
        );
    }

    #[test]
    fn brew_and_launchctl_reject_option_and_path_injection() {
        let cancel = Arc::new(AtomicBool::new(false));
        let bad_brew = PlanItem {
            id: "u1".into(),
            title: "bad".into(),
            category: "c".into(),
            group: None,
            path: None,
            bytes: 0,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: None,
            metadata: json!({ "provider": "homebrew-formula", "token": "--HEAD", "currentVersion":"1", "targetVersion":"2" }),
        };
        assert_eq!(
            execute_update_item(&bad_brew, &cancel).status,
            ItemStatus::Skipped
        );

        let bad_startup = PlanItem {
            id: "s1".into(),
            title: "bad".into(),
            category: "c".into(),
            group: None,
            path: None,
            bytes: 0,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: None,
            metadata: json!({ "label": "com.apple.Finder", "enable": false }),
        };
        assert_eq!(
            execute_startup_item(&bad_startup, &cancel).status,
            ItemStatus::Skipped
        );

        let bad_startup2 = PlanItem {
            id: "s2".into(),
            title: "bad2".into(),
            category: "c".into(),
            group: None,
            path: None,
            bytes: 0,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: None,
            metadata: json!({ "label": "../evil", "enable": false }),
        };
        assert_eq!(
            execute_startup_item(&bad_startup2, &cancel).status,
            ItemStatus::Skipped
        );
    }

    #[test]
    fn uninstall_rechecks_nested_and_custom_protections() {
        let home = tempdir().unwrap();
        let bundle = home.path().join("Applications/Sample.app");
        let contents = bundle.join("Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(contents.join("Info.plist"), r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.localtest.sample</string></dict></plist>"#).unwrap();
        let app = inspect_app_bundle(&bundle, &HashSet::new()).unwrap();
        let paths = [app.path.clone()];
        let apps = [app];
        let custom = [contents.to_string_lossy().into_owned()];
        let protected =
            build_uninstall_plan_items_with_protected(home.path(), &paths, &apps, &custom);
        assert!(protected[0].protected && !protected[0].selected_by_default);
        let plan = build_uninstall_plan_items(home.path(), &paths, &apps);
        assert!(!plan[0].protected);
        let trash = tempdir().unwrap();
        assert_eq!(
            execute_uninstall_item_with_protected(&plan[0], Some(trash.path()), &custom).status,
            ItemStatus::Skipped
        );
        fs::write(contents.join("state.sqlite-wal"), b"fixture").unwrap();
        assert_eq!(
            execute_uninstall_item(&plan[0], Some(trash.path())).status,
            ItemStatus::Skipped
        );
        assert!(contents.exists());
    }
}
