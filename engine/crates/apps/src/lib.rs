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
use talos_security::supervisor::{run_supervised, SupervisedOutput};
use talos_security::protection;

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

/// 全核并行扫描 `/Applications` 与 `~/Applications`
pub fn list_installed_apps(home_root: &Path) -> Vec<InstalledApp> {
    let running_exes = running_executable_paths();
    let app_paths: Vec<PathBuf> = [PathBuf::from("/Applications"), home_root.join("Applications")]
        .into_iter()
        .filter_map(|r| fs::read_dir(r).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("app"))
        .collect();

    let mut apps: Vec<InstalledApp> = app_paths
        .par_iter()
        .filter_map(|p| inspect_app_bundle(p, &running_exes))
        .collect();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn inspect_app_bundle(path: &Path, running_exes: &HashSet<String>) -> Option<InstalledApp> {
    let dict = plist::Value::from_file(path.join("Contents/Info.plist")).ok()?.into_dictionary()?;
    let bundle_id = dict.get("CFBundleIdentifier")?.as_string()?.trim().to_string();
    if bundle_id.is_empty() { return None; }
    let name = dict.get("CFBundleDisplayName").or_else(|| dict.get("CFBundleName")).and_then(|v| v.as_string())
        .map(String::from)
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| bundle_id.clone()));
    let version = dict.get("CFBundleShortVersionString").or_else(|| dict.get("CFBundleVersion"))
        .and_then(|v| v.as_string()).unwrap_or("未知").to_string();

    let path_str = path.to_string_lossy().into_owned();
    let running = running_exes.iter().any(|exe| exe.starts_with(&path_str));
    let (protected, protected_reason) = if bundle_id == "local.talos.orbit" || bundle_id == "local.talos.mac-care" {
        (true, Some("当前正在使用的 TALOS Orbit 本体受保护。".into()))
    } else if bundle_id.starts_with("com.apple.") && path_str.starts_with("/System/") {
        (true, Some("macOS 系统内置应用受保护。".into()))
    } else if running {
        (true, Some("应用正在运行中，请先退出后再卸载。".into()))
    } else {
        (false, None)
    };

    Some(InstalledApp {
        id: format!("app:{bundle_id}"), name, bundle_id, version, path: path_str,
        bytes: accurate_dir_size(path), running, protected, protected_reason,
    })
}

pub fn build_uninstall_plan_items(home_root: &Path, app_paths: &[String], all_apps: &[InstalledApp]) -> Vec<PlanItem> {
    build_uninstall_plan_items_with_protected(home_root, app_paths, all_apps, &[])
}

pub fn build_uninstall_plan_items_with_protected(home_root: &Path, app_paths: &[String], all_apps: &[InstalledApp], custom: &[String]) -> Vec<PlanItem> {
    let running_exes = running_executable_paths();
    let other_bundles: HashSet<String> = all_apps.iter().filter(|a| !app_paths.contains(&a.path)).map(|a| a.bundle_id.to_lowercase()).collect();
    let search_dirs = [
        ("Application Support", "应用支持数据"), ("Caches", "应用缓存"), ("Preferences", "偏好设置"),
        ("Containers", "沙箱容器"), ("Saved Application State", "窗口恢复状态"),
        ("Logs", "应用日志"), ("HTTPStorages", "网络存储"), ("WebKit", "WebKit 数据"),
    ];
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for raw in app_paths {
        let app_path = PathBuf::from(raw);
        if !all_apps.iter().any(|a| a.path == *raw) { continue; }
        let Some(info) = inspect_app_bundle(&app_path, &running_exes) else { continue };
        if seen.insert(app_path.clone()) {
            items.push(PlanItem {
                id: format!("uninstall-app-{}", info.bundle_id),
                title: format!("应用本体 · {}", info.name),
                category: "应用".into(), group: Some(info.name.clone()), path: Some(info.path.clone()),
                bytes: info.bytes, protected: info.protected, selected_by_default: !info.protected, requires_admin: false,
                reason: info.protected_reason.clone().or_else(|| Some("应用本体移入废纸篓，可在 Finder 恢复。".into())),
                snapshot: capture_snapshot(&app_path).ok(),
                metadata: json!({ "bundleId": info.bundle_id, "role": "app_bundle" }),
            });
        }
        let target_l = info.bundle_id.to_lowercase();
        let vendor = target_l.split('.').take(2).collect::<Vec<_>>().join(".");
        for (sub, label) in search_dirs {
            let Ok(rd) = fs::read_dir(home_root.join("Library").join(sub)) else { continue };
            for p in rd.flatten().map(|e| e.path()) {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let nl = name.to_lowercase();
                let exact = nl == target_l || nl == format!("{target_l}.plist") || nl == format!("{target_l}.savedstate");
                let fuzzy = !exact && vendor.len() >= 6 && nl.starts_with(&format!("{vendor}.")) && nl.contains(&info.name.to_lowercase());
                if (!exact && !fuzzy) || !seen.insert(p.clone()) { continue; }
                let shared = fuzzy || other_bundles.iter().any(|b| nl == *b || b.starts_with(&format!("{nl}.")));
                let protected = info.protected || shared;
                let snap = capture_snapshot(&p).ok();
                let bytes = if p.is_dir() { accurate_dir_size(&p) } else { fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0) };
                items.push(PlanItem {
                    id: format!("uninstall-rem-{}-{}", info.bundle_id, snap.as_ref().map(|s| s.ino).unwrap_or(0)),
                    title: format!("{label} · {name}"), category: label.into(), group: Some(info.name.clone()),
                    path: Some(p.to_string_lossy().into_owned()), bytes, protected, selected_by_default: !protected, requires_admin: false,
                    reason: if info.protected { info.protected_reason.clone() }
                        else if shared { Some("疑似与其他应用共享或归属不明确，已自动保护保留。".into()) }
                        else { Some(format!("精确匹配 Bundle ID ({})，移入废纸篓可恢复。", info.bundle_id)) },
                    snapshot: snap, metadata: json!({ "bundleId": info.bundle_id, "role": "remnant" }),
                });
            }
        }
    }
    for item in items.iter_mut().filter(|i| !i.protected) {
        let Some(p) = item.path.as_deref() else { continue; };
        let bundle = item.metadata["role"] == "app_bundle";
        if let Some(why) = protection::uninstall_reason(Path::new(p), home_root, custom, bundle) {
            item.protected = true;
            item.selected_by_default = false;
            item.reason = Some(why);
        }
    }
    items
}

pub fn execute_uninstall_item(item: &PlanItem, sandbox_trash: Option<&Path>) -> ExecutionItemResult {
    execute_uninstall_item_with_protected(item, sandbox_trash, &[])
}

pub fn execute_uninstall_item_with_protected(
    item: &PlanItem,
    sandbox_trash: Option<&Path>,
    custom_protected: &[String],
) -> ExecutionItemResult {
    let mk = |status, bytes, msg: String| ExecutionItemResult { id: item.id.clone(), title: item.title.clone(), status, bytes, message: msg };
    if item.protected { return mk(ItemStatus::Skipped, 0, item.reason.clone().unwrap_or_else(|| "受保护项目，已跳过。".into())); }
    let Some(ref raw) = item.path else { return mk(ItemStatus::Failed, 0, "缺少路径。".into()); };
    let path = Path::new(raw);
    if fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return mk(ItemStatus::Skipped, 0, "目标为符号链接，已拒绝删除。".into());
    }
    let app_bundle = item.metadata["role"] == "app_bundle";
    if let Some(why) = protection::uninstall_reason(path, &protection::current_home(), custom_protected, app_bundle) {
        return mk(ItemStatus::Skipped, 0, why);
    }
    if item.metadata.get("role").and_then(|v| v.as_str()) == Some("app_bundle") && running_executable_paths().iter().any(|e| e.starts_with(raw)) {
        return mk(ItemStatus::Skipped, 0, "应用正在运行中，已保护跳过。".into());
    }
    let Some(ref snap) = item.snapshot else {
        return mk(ItemStatus::Skipped, 0, "缺少文件快照校验信息，已拒绝删除。".into());
    };
    if snap.path != *raw {
        return mk(ItemStatus::Skipped, 0, "目标路径与计划快照不符。".into());
    }
    match verify_snapshot(snap) {
        Ok(true) => {}
        Ok(false) => return mk(ItemStatus::Skipped, 0, "目标在确认后已变化，已保护跳过。".into()),
        Err(e) => return mk(ItemStatus::Failed, 0, format!("快照校验失败：{e}")),
    }
    let res = match sandbox_trash {
        Some(dir) => fs::rename(path, dir.join(path.file_name().unwrap_or_default())).map_err(|e| e.to_string()),
        None => trash::delete(path).map_err(|e| e.to_string()),
    };
    match res {
        Ok(()) => mk(ItemStatus::Success, item.bytes, "已移入废纸篓。".into()),
        Err(e) => mk(ItemStatus::Failed, 0, format!("移入废纸篓失败：{e}")),
    }
}

pub fn scan_brew_cask_updates(cancelled: &Arc<AtomicBool>) -> (Vec<PlanItem>, Vec<String>) {
    let Some(brew) = find_brew() else {
        return (Vec::new(), vec!["未检测到 Homebrew；其他应用与编程工具请通过官方入口更新。".into()]);
    };
    let mut cmd = Command::new(brew);
    cmd.args(["outdated", "--json=v2"]);
    let Ok(SupervisedOutput::Finished(out)) = run_supervised(&mut cmd, Duration::from_secs(30), cancelled) else {
        return (Vec::new(), vec!["查询 Homebrew 更新超时或已取消。".into()]);
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else { return (Vec::new(), Vec::new()); };
    let mut items = Vec::new();

    // 1. 桌面应用（Cask）
    for c in val.get("casks").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(token) = c.get("name").and_then(|v| v.as_str()) else { continue };
        let cur = c.get("installed_versions").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or("未知");
        let tgt = c.get("current_version").and_then(|v| v.as_str()).unwrap_or("最新");
        items.push(PlanItem {
            id: format!("brew-cask-{token}"), title: format!("{token} ({cur} → {tgt})"),
            category: "桌面应用 (Cask)".into(), group: Some("桌面应用".into()), path: None, bytes: 0,
            protected: false, selected_by_default: false, requires_admin: false,
            reason: Some("由本机 Homebrew Cask 执行版本绑定更新。".into()), snapshot: None,
            metadata: json!({ "provider": "homebrew-cask", "token": token, "currentVersion": cur, "targetVersion": tgt }),
        });
    }

    // 2. 编程工具与命令行包（Formula，如 node / rust / go / python / git / uv 等）
    for f in val.get("formulae").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(name) = f.get("name").and_then(|v| v.as_str()) else { continue };
        let cur = f.get("installed_versions").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or("未知");
        let tgt = f.get("current_version").and_then(|v| v.as_str()).unwrap_or("最新");
        items.push(PlanItem {
            id: format!("brew-formula-{name}"), title: format!("{name} ({cur} → {tgt})"),
            category: "编程工具 (Formula)".into(), group: Some("编程工具".into()), path: None, bytes: 0,
            protected: false, selected_by_default: false, requires_admin: false,
            reason: Some("由本机 Homebrew Formula 执行版本绑定升级。".into()), snapshot: None,
            metadata: json!({ "provider": "homebrew-formula", "token": name, "currentVersion": cur, "targetVersion": tgt }),
        });
    }
    (items, Vec::new())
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
        ("Python 3", "python3", "Python", "--version", Some("python@3")),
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
        PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"),
        home_root.join(".bun/bin"), home_root.join(".cargo/bin"),
        home_root.join(".local/bin"), PathBuf::from("/usr/bin"),
    ];

    let mut tools: Vec<DevToolEntry> = specs.par_iter().filter_map(|&(display, bin, cat, arg, formula_hint)| {
        let bin_path = dirs.iter().map(|d| d.join(bin)).find(|p| p.exists())?;
        let path_str = bin_path.to_string_lossy().into_owned();
        let out = Command::new(&bin_path).arg(arg).output().ok()?;
        let version = clean_version_line(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim());
        let resolved_s = fs::canonicalize(&bin_path).unwrap_or(bin_path).to_string_lossy().into_owned();
        let manager = if resolved_s.contains("/Cellar/") || path_str.starts_with("/opt/homebrew/") { "Homebrew" }
            else if resolved_s.contains(".rustup") || resolved_s.contains(".cargo") { "rustup / Cargo" }
            else if resolved_s.contains(".bun") { "Bun" }
            else if resolved_s.contains(".nvm") || resolved_s.contains("fnm") { "Node 版本管理器" }
            else if path_str.starts_with("/usr/bin/") || resolved_s.contains("Xcode") || resolved_s.contains("CommandLineTools") { "macOS / Xcode" }
            else { "官方安装" };
        Some(DevToolEntry {
            id: format!("tool:{bin}"), name: display.into(), category: cat.into(), version, path: path_str,
            manager: manager.into(), has_update: false, latest_version: None,
            brew_formula: formula_hint.filter(|_| manager == "Homebrew").map(String::from),
        })
    }).collect();
    tools.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.name.cmp(&b.name)));
    tools
}

fn clean_version_line(line: &str) -> String {
    for token in line.split_whitespace() {
        let trimmed = token.trim_start_matches("go").trim_start_matches('v').trim_end_matches(',');
        if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) && trimmed.contains('.') {
            return trimmed.to_string();
        }
    }
    if line.is_empty() { "已安装".into() } else { line.chars().take(24).collect() }
}

pub fn execute_update_item(item: &PlanItem, cancelled: &Arc<AtomicBool>) -> ExecutionItemResult {
    let mk = |status, msg: String| ExecutionItemResult { id: item.id.clone(), title: item.title.clone(), status, bytes: 0, message: msg };
    let (Some(brew), Some(token)) = (find_brew(), item.metadata.get("token").and_then(|v| v.as_str())) else {
        return mk(ItemStatus::Failed, "缺少 Homebrew 或包标识。".into());
    };
    if token.is_empty()
        || token.starts_with('-')
        || token.contains("..")
        || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'@' | b'.' | b'/'))
    {
        return mk(ItemStatus::Skipped, "包名包含非法字符或选项前缀，已拒绝。".into());
    }
    let provider = item.metadata.get("provider").and_then(|v| v.as_str()).unwrap_or("homebrew-cask");
    let mut cmd = Command::new(brew);
    if provider == "homebrew-formula" {
        cmd.args(["upgrade", "--", token]);
    } else {
        cmd.args(["upgrade", "--cask", "--", token]);
    }
    match run_supervised(&mut cmd, Duration::from_secs(300), cancelled) {
        Ok(SupervisedOutput::Finished(out)) if out.status.success() => mk(ItemStatus::Success, "Homebrew 更新完成。".into()),
        Ok(SupervisedOutput::Finished(out)) => mk(ItemStatus::Failed, format!("更新失败：{}", String::from_utf8_lossy(&out.stderr).trim())),
        Ok(SupervisedOutput::Cancelled { .. }) => mk(ItemStatus::Cancelled, "更新已取消。".into()),
        _ => mk(ItemStatus::Failed, "更新超时或启动失败。".into()),
    }
}

pub fn list_user_startup_items(home_root: &Path) -> Vec<StartupEntry> {
    let disabled_map = query_launchctl_disabled(current_uid());
    let Ok(rd) = fs::read_dir(home_root.join("Library/LaunchAgents")) else { return Vec::new(); };
    let mut entries: Vec<StartupEntry> = rd.flatten().map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("plist"))
        .filter_map(|p| {
            let dict = plist::Value::from_file(&p).ok()?.into_dictionary()?;
            let label = dict.get("Label")?.as_string()?.to_string();
            let program = dict.get("Program").and_then(|v| v.as_string()).map(String::from)
                .or_else(|| dict.get("ProgramArguments").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_string()).map(String::from));
            let exists = program.as_deref().is_some_and(|pr| Path::new(pr).exists());
            let is_apple = label.starts_with("com.apple.");
            Some(StartupEntry {
                id: format!("launchagent:{label}"), enabled: !disabled_map.get(&label).copied().unwrap_or(false),
                manageable: !is_apple, program_exists: exists, domain: format!("gui/{}", current_uid()),
                reason: if is_apple { "系统内置条目，保留手动管理。".into() } else if !exists { "目标程序缺失。".into() } else { "当前用户域 LaunchAgent，启停不删除 plist。".into() },
                label, path: p.to_string_lossy().into_owned(), program,
            })
        }).collect();
    entries.sort_by(|a, b| a.label.cmp(&b.label));
    entries
}

pub fn build_startup_plan_items(home_root: &Path, labels: &[String], enable: bool) -> Vec<PlanItem> {
    let wanted: HashSet<&str> = labels.iter().map(String::as_str).collect();
    list_user_startup_items(home_root).into_iter().filter(|e| wanted.contains(e.label.as_str())).map(|e| PlanItem {
        id: format!("startup-{}-{}", if enable { "en" } else { "dis" }, e.label),
        title: e.label.clone(), category: "用户启动项".into(), group: Some(e.domain.clone()),
        path: Some(e.path.clone()), bytes: 0, protected: !e.manageable, selected_by_default: e.manageable, requires_admin: false,
        reason: Some(e.reason), snapshot: capture_snapshot(Path::new(&e.path)).ok(),
        metadata: json!({ "label": e.label, "enable": enable }),
    }).collect()
}

pub fn execute_startup_item(item: &PlanItem, cancelled: &Arc<AtomicBool>) -> ExecutionItemResult {
    let mk = |status, msg: String| ExecutionItemResult { id: item.id.clone(), title: item.title.clone(), status, bytes: 0, message: msg };
    if item.protected { return mk(ItemStatus::Skipped, "受保护启动项，已跳过。".into()); }
    if let Some(ref snap) = item.snapshot
        && !matches!(verify_snapshot(snap), Ok(true))
    {
        return mk(ItemStatus::Skipped, "plist 文件已变化，已保护跳过。".into());
    }
    let Some(label) = item.metadata.get("label").and_then(|v| v.as_str()) else { return mk(ItemStatus::Failed, "缺少 Label。".into()); };
    if label.is_empty()
        || label.starts_with('-')
        || label.starts_with("com.apple.")
        || label.contains("..")
        || !label.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return mk(ItemStatus::Skipped, "启动项 Label 不合法或属于系统保留域，已拒绝。".into());
    }
    let enable = item.metadata.get("enable").and_then(|v| v.as_bool()).unwrap_or(false);
    let uid = current_uid();
    let mut cmd = Command::new("/bin/launchctl");
    cmd.args([if enable { "enable" } else { "disable" }, &format!("gui/{uid}/{label}")]);
    match run_supervised(&mut cmd, Duration::from_secs(15), cancelled) {
        Ok(SupervisedOutput::Finished(out)) if out.status.success() => {
            let now_dis = query_launchctl_disabled(uid).get(label).copied().unwrap_or(false);
            if now_dis == !enable { mk(ItemStatus::Success, if enable { "已启用并核实状态。".into() } else { "已停用并核实状态。".into() }) }
            else { mk(ItemStatus::Partial, "命令已返回，但持久状态复核未达预期。".into()) }
        }
        Ok(SupervisedOutput::Finished(out)) => mk(ItemStatus::Failed, format!("launchctl 失败：{}", String::from_utf8_lossy(&out.stderr).trim())),
        Ok(SupervisedOutput::Cancelled { .. }) => mk(ItemStatus::Cancelled, "已取消。".into()),
        _ => mk(ItemStatus::Failed, "执行超时。".into()),
    }
}

fn query_launchctl_disabled(uid: u32) -> HashMap<String, bool> {
    let Ok(out) = Command::new("/bin/launchctl").args(["print-disabled", &format!("gui/{uid}")]).output() else { return HashMap::new() };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| {
        let (k, v) = line.trim().split_once("=>")?;
        let label = k.trim().trim_matches('"').to_string();
        let val = v.trim();
        if val.starts_with("disabled") || val.starts_with("true") { Some((label, true)) }
        else if val.starts_with("enabled") || val.starts_with("false") { Some((label, false)) }
        else { None }
    }).collect()
}

fn find_brew() -> Option<PathBuf> {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].iter().map(PathBuf::from).find(|p| p.exists())
}

fn running_executable_paths() -> HashSet<String> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
    sys.processes().values().filter_map(|p| p.exe().map(|e| e.to_string_lossy().into_owned())).collect()
}

fn app_size_cache() -> &'static Mutex<HashMap<(PathBuf, u64), u64>> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, u64), u64>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 真实目录物理块占用统计（无文件数截断 + 硬链接去重 + mtime 常驻缓存）
fn accurate_dir_size(path: &Path) -> u64 {
    let mtime = fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = (path.to_path_buf(), mtime);
    if mtime > 0
        && let Ok(guard) = app_size_cache().lock()
        && let Some(&cached) = guard.get(&key)
    {
        return cached;
    }

    let (mut total, mut seen) = (0u64, HashSet::<(u64, u64)>::new());
    for entry in jwalk::WalkDir::new(path).skip_hidden(false).follow_links(false).parallelism(jwalk::Parallelism::Serial) {
        if let Ok(m) = entry.and_then(|e| e.metadata())
            && m.is_file()
        {
            if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) { continue; }
            let blocks = m.blocks().saturating_mul(512);
            total = total.saturating_add(if blocks > 0 { blocks } else { m.len() });
        }
    }
    if mtime > 0
        && let Ok(mut guard) = app_size_cache().lock()
    {
        guard.insert(key, total);
    }
    total
}

/// 扫描已卸载应用的孤立残留（保守高精度：仅识别 3 段反向域名 Bundle ID 命名条目，排除 Apple/系统/当前已安装/AI 资产）
pub fn scan_orphan_remnants(home_root: &Path, custom_protected: &[String], cancelled: &Arc<AtomicBool>) -> Vec<PlanItem> {
    let mut installed_bundles: HashSet<String> = HashSet::new();
    let app_roots = [
        PathBuf::from("/Applications"),
        home_root.join("Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    for root in app_roots {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("app") { continue; }
            if let Ok(val) = plist::Value::from_file(p.join("Contents/Info.plist"))
                && let Some(dict) = val.into_dictionary()
                && let Some(bid) = dict.get("CFBundleIdentifier").and_then(|v| v.as_string())
            {
                let b = bid.trim().to_lowercase();
                if !b.is_empty() {
                    installed_bundles.insert(b);
                }
            }
        }
    }

    let safe_prefixes = [
        "com.apple.", "group.com.apple.", "local.talos.", "com.talos.", "ai.talos.",
        "org.swift.", "com.google.googleupdater", "com.anthropic.", "com.openai.",
        "com.docker.", "com.microsoft.vscode", "com.todesktop.230313mzl4w4u92",
        "com.google.antigravity",
    ];
    let sensitive_words = [
        "noos", "sanctum", "memory", "brain", "keychain", "cloudkit", "tcc",
        "ollama", "huggingface", "lmstudio", "lm-studio", "ssh", "gnupg",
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
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) { break; }
        let dir = home_root.join("Library").join(sub);
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if !seen.insert(p.clone()) { continue; }
            if fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) { continue; }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let raw_lower = name.to_lowercase();
            let normalized = raw_lower
                .trim_end_matches(".plist")
                .trim_end_matches(".savedstate")
                .trim_end_matches(".binarycookies");

            if !looks_like_bundle_id(normalized) { continue; }
            if safe_prefixes.iter().any(|pref| normalized.starts_with(pref)) { continue; }
            if sensitive_words.iter().any(|w| normalized.contains(w)) { continue; }
            if protection::reason(&p, home_root, custom_protected).is_some() { continue; }

            // 与已安装应用精确匹配或归属同一应用前缀（如 helper / shipit）则跳过
            let belongs_to_installed = installed_bundles.iter().any(|b| {
                normalized == b
                    || normalized.starts_with(&format!("{b}."))
                    || b.starts_with(&format!("{normalized}."))
            });
            if belongs_to_installed { continue; }

            candidates.push((p, name, label));
        }
    }

    let mut items: Vec<PlanItem> = candidates
        .into_par_iter()
        .filter_map(|(p, name, label)| {
            if cancelled.load(std::sync::atomic::Ordering::Relaxed) { return None; }
            let bytes = protection::cleanable_bytes(&p, home_root, custom_protected, cancelled).ok()?;
            if bytes == 0 { return None; }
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

fn looks_like_bundle_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 3 { return false; }
    let tld = parts[0];
    if !matches!(tld, "com" | "org" | "net" | "io" | "app" | "dev" | "me" | "co" | "cn" | "ai" | "gg" | "tv" | "uk" | "de" | "fr" | "jp") {
        return false;
    }
    parts.iter().all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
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
        let demo = apps.iter().find(|a| a.bundle_id == "com.example.demo").unwrap();
        let items = build_uninstall_plan_items(home.path(), std::slice::from_ref(&demo.path), &apps);
        assert!(items.iter().any(|i| i.title.contains("应用本体")));
        assert!(items.iter().any(|i| i.title.contains("com.example.demo") && !i.protected));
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
        assert!(orphans.iter().any(|i| i.title.contains("com.vendor.ghostapp")));
        assert!(!orphans.iter().any(|i| i.title.contains("com.vendor.alive")));
        assert!(!orphans.iter().any(|i| i.title.contains("com.apple.Safari")));
        assert!(!orphans.iter().any(|i| i.title.contains("com.vendor.keepme")));
    }

    #[test]
    fn brew_and_launchctl_reject_option_and_path_injection() {
        let cancel = Arc::new(AtomicBool::new(false));
        let bad_brew = PlanItem {
            id: "u1".into(), title: "bad".into(), category: "c".into(), group: None, path: None,
            bytes: 0, protected: false, selected_by_default: true, requires_admin: false, reason: None,
            snapshot: None, metadata: json!({ "provider": "homebrew-formula", "token": "--HEAD" }),
        };
        assert_eq!(execute_update_item(&bad_brew, &cancel).status, ItemStatus::Skipped);

        let bad_startup = PlanItem {
            id: "s1".into(), title: "bad".into(), category: "c".into(), group: None, path: None,
            bytes: 0, protected: false, selected_by_default: true, requires_admin: false, reason: None,
            snapshot: None, metadata: json!({ "label": "com.apple.Finder", "enable": false }),
        };
        assert_eq!(execute_startup_item(&bad_startup, &cancel).status, ItemStatus::Skipped);

        let bad_startup2 = PlanItem {
            id: "s2".into(), title: "bad2".into(), category: "c".into(), group: None, path: None,
            bytes: 0, protected: false, selected_by_default: true, requires_admin: false, reason: None,
            snapshot: None, metadata: json!({ "label": "../evil", "enable": false }),
        };
        assert_eq!(execute_startup_item(&bad_startup2, &cancel).status, ItemStatus::Skipped);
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
        let protected = build_uninstall_plan_items_with_protected(home.path(), &paths, &apps, &custom);
        assert!(protected[0].protected && !protected[0].selected_by_default);
        let plan = build_uninstall_plan_items(home.path(), &paths, &apps);
        assert!(!plan[0].protected);
        let trash = tempdir().unwrap();
        assert_eq!(execute_uninstall_item_with_protected(&plan[0], Some(trash.path()), &custom).status, ItemStatus::Skipped);
        fs::write(contents.join("state.sqlite-wal"), b"fixture").unwrap();
        assert_eq!(execute_uninstall_item(&plan[0], Some(trash.path())).status, ItemStatus::Skipped);
        assert!(contents.exists());
    }
}
