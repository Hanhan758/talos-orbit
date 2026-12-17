//! TALOS Orbit 单一 Rust 原生引擎入口（NDJSON / 常驻 serve 协议 + 终端 `orbit` CLI 快捷模式）

mod ai_depth;
mod insights;
mod growth;
mod projects;
mod databases;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use talos_protocol::{
    now_iso8601, EngineResponse, ExecutionItemResult, ExecutionSummary, ItemStatus, PlanEffect,
    PlanItem, PlanKind, PlanPayload, ProgressEvent,
};
use talos_security::fs_guard::{ensure_private_dir, load_or_create_key, secure_read, secure_write};
use talos_security::gate::MutationGate;
use talos_security::journal::ExecutionJournal;
use talos_security::plan_store::{PlanState, PlanStore, PLAN_TTL_SECS};

static GLOBAL_CANCEL: AtomicBool = AtomicBool::new(false);
extern "C" fn handle_signal(_: libc::c_int) { GLOBAL_CANCEL.store(true, Ordering::SeqCst); }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserSettings {
    custom_protected_paths: Vec<String>,
}

fn env_or_legacy(new_key: &str, legacy_key: &str) -> Result<String, std::env::VarError> {
    std::env::var(new_key).or_else(|_| std::env::var(legacy_key))
}
fn home_dir() -> PathBuf {
    env_or_legacy("TALOS_ORBIT_HOME_OVERRIDE", "TALOS_CARE_HOME_OVERRIDE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}
fn state_root() -> PathBuf {
    env_or_legacy("TALOS_ORBIT_STATE_DIR", "TALOS_CARE_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home_dir().join("Library/Application Support/TALOS Orbit/private"))
}
fn settings_path() -> PathBuf {
    state_root().join("user-settings.json")
}
fn read_settings(path: &std::path::Path) -> Result<UserSettings, String> {
    let bytes = match secure_read(path) {
        Ok(b) => b,
        Err(talos_security::SecurityError::Io(e)) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => return Ok(UserSettings::default()),
        Err(_) => return Err("无法安全读取保护设置，已暂停清理和去重。".into()),
    };
    let cfg: UserSettings = serde_json::from_slice(&bytes).map_err(|_| "保护设置格式异常，请恢复原设置。")?;
    if cfg.custom_protected_paths.iter().any(|p| !std::path::Path::new(p).is_absolute()) {
        return Err("保护路径不是绝对路径，已暂停操作。".into());
    }
    Ok(cfg)
}
fn save_user_settings(mut cfg: UserSettings) -> Result<UserSettings, String> {
    let root = ensure_private_dir(&state_root()).map_err(|e| e.to_string())?;
    let home = home_dir();
    let mut seen = HashSet::new();
    let mut cleaned = Vec::new();
    for raw in cfg.custom_protected_paths {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() || trimmed.bytes().any(|b| b < 32) { continue; }
        let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
            home.join(rest)
        } else if trimmed == "~" {
            home.clone()
        } else {
            PathBuf::from(trimmed)
        };
        if !expanded.is_absolute() {
            return Err(format!("保护路径必须是绝对路径：{trimmed}"));
        }
        let normalized = fs::canonicalize(&expanded)
            .unwrap_or(expanded)
            .to_string_lossy()
            .trim_end_matches('/')
            .to_string();
        if !normalized.is_empty() && seen.insert(normalized.to_lowercase()) {
            cleaned.push(normalized);
        }
    }
    cfg.custom_protected_paths = cleaned;
    let body = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
    secure_write(&root.join("user-settings.json"), &body).map_err(|e| e.to_string())?;
    Ok(cfg)
}
fn str_array(v: &Value, key: &str) -> Vec<String> {
    v.get(key).and_then(|a| a.as_array()).into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect()
}
fn open_sec() -> Result<(PlanStore, MutationGate, PathBuf, Vec<u8>), String> {
    let root = ensure_private_dir(&state_root()).map_err(|e| e.to_string())?;
    let key = load_or_create_key(&root.join("hmac.key")).map_err(|e| e.to_string())?;
    Ok((
        PlanStore::new(root.join("plans"), key.clone()).map_err(|e| e.to_string())?,
        MutationGate::new(root.join("gate")).map_err(|e| e.to_string())?,
        ensure_private_dir(&root.join("journals")).map_err(|e| e.to_string())?,
        key,
    ))
}

fn main() {
    unsafe {
        libc::signal(libc::SIGTERM, handle_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_signal as *const () as libc::sighandler_t);
    }
    let args: Vec<String> = std::env::args().collect();
    let invoked_as_orbit = args
        .first()
        .and_then(|a| std::path::Path::new(a).file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "orbit");

    let op = args.get(1).cloned().unwrap_or_else(|| if invoked_as_orbit { "--help".into() } else { "ping".into() });
    let want_json = args.iter().any(|a| a == "--json");
    let want_human = args.iter().any(|a| a == "--human") || (invoked_as_orbit && !want_json);

    if matches!(op.as_str(), "-h" | "--help" | "help") {
        print_cli_help();
        return;
    }
    if matches!(op.as_str(), "-v" | "--version" | "version") {
        println!("TALOS Orbit {} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH);
        return;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let needs_signal_bridge = matches!(
        op.as_str(),
        "growth-scan" | "ai-depth" | "projects-audit" | "backup-audit" | "duplicates-plan" | "serve" | "watch-status" | "disk-scan" | "artifacts-plan" | "clean-plan" | "orphans-plan"
            | "ai-assets-audit" | "updates-plan" | "execute" | "clean" | "orphans" | "ai-audit"
    );
    if needs_signal_bridge {
        let cm = Arc::clone(&cancel);
        std::thread::spawn(move || loop {
            if GLOBAL_CANCEL.load(Ordering::SeqCst) { cm.store(true, Ordering::SeqCst); break; }
            std::thread::sleep(Duration::from_millis(20));
        });
    }

    if op == "serve" {
        // 常驻 JSON-RPC NDJSON 守护模式：复用内核 StatusSampler 与 rayon 线程池，消除 fork/exec 与 AMFI 开销
        use std::io::BufRead;
        let mut sampler = talos_monitor::StatusSampler::new();
        let mut first_status = true;
        let stdin = io::stdin();
        for line in stdin.lock().lines().map_while(Result::ok) {
            if cancel.load(Ordering::SeqCst) { break; }
            let trimmed = line.trim();
            if trimmed.is_empty() { continue; }
            let req: Value = serde_json::from_str(trimmed).unwrap_or_else(|_| json!({}));
            let req_op = req.get("operation").and_then(|v| v.as_str()).unwrap_or("ping");
            let req_id = req.get("jobId").and_then(|v| v.as_str()).unwrap_or("serve");
            let req_payload = req.get("payload").cloned().unwrap_or_else(|| json!({}));
            let resp = if req_op == "status" {
                let snap = sampler.sample(first_status);
                first_status = false;
                EngineResponse::success("status", Some(req_id.into()), json!(snap))
            } else {
                dispatch(req_op, req_id, &req_payload, &cancel)
            };
            let out_line = serde_json::to_string(&resp).unwrap();
            let mut out = io::stdout().lock();
            if writeln!(out, "{out_line}").is_err() || out.flush().is_err() { break; }
        }
        return;
    }

    if want_human && run_human_cli(&op, &args[2..], &cancel) {
        return;
    }

    let payload: Value = if unsafe { libc::isatty(libc::STDIN_FILENO) } != 0 {
        json!({})
    } else {
        let mut s = String::new();
        io::stdin().read_to_string(&mut s).ok().and_then(|_| serde_json::from_str(s.trim()).ok()).unwrap_or_else(|| json!({}))
    };
    let job_id = payload.get("jobId").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| format!("job-{}", std::process::id()));

    if op == "watch-status" {
        let ms = payload.get("intervalMs").and_then(|v| v.as_u64()).unwrap_or(2000).clamp(500, 15000);
        let mut sampler = talos_monitor::StatusSampler::new();
        let mut first = true;
        while !cancel.load(Ordering::SeqCst) {
            let line = serde_json::to_string(&EngineResponse::success("watch-status", None, sampler.sample(first))).unwrap();
            first = false;
            if writeln!(io::stdout().lock(), "{line}").is_err() { break; }
            for _ in 0..(ms / 100).max(1) {
                if cancel.load(Ordering::SeqCst) { break; }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        return;
    }

    let mapped_op = match op.as_str() {
        "clean" => "clean-plan",
        "orphans" => "orphans-plan",
        "ai-audit" => "ai-assets-audit",
        "ports" => "dev-ports",
        "tools" => "dev-tools",
        other => other,
    };

    println!("{}", serde_json::to_string(&dispatch(mapped_op, &job_id, &payload, &cancel)).unwrap());
}

fn dispatch(op: &str, job_id: &str, p: &Value, cancel: &Arc<AtomicBool>) -> EngineResponse<Value> {
    let ok = |v: Value| EngineResponse::success(op, Some(job_id.into()), v);
    let err = |code: &str, msg: String| EngineResponse::failure(op, Some(job_id.into()), code, msg, false);
    let home = home_dir();
    let cfg = match read_settings(&settings_path()) {
        Ok(c) => c,
        Err(_) if matches!(op, "ping" | "status" | "gate-status" | "dev-ports" | "growth-scan" | "projects-audit" | "backup-audit") => UserSettings::default(),
        Err(e) => return err("PROTECTION_SETTINGS", e),
    };

    match op {
        "ping" => ok(json!({ "engine": "talos-orbit-engine", "version": env!("CARGO_PKG_VERSION"), "arch": std::env::consts::ARCH })),
        "gate-status" => open_sec().and_then(|(_, g, _, _)| g.inspect().map_err(|e| e.to_string())).map(|s| ok(json!(s))).unwrap_or_else(|e| err("GATE_ERR", e)),
        "settings-get" => ok(json!(cfg)),
        "settings-save" => {
            let paths = str_array(p, "customProtectedPaths");
            match save_user_settings(UserSettings { custom_protected_paths: paths }) {
                Ok(saved) => ok(json!(saved)),
                Err(e) => err("SETTINGS_SAVE", e),
            }
        }
        "status" => ok(json!(talos_monitor::StatusSampler::new().sample(true))),
        "growth-scan" => growth::sample(&home, &state_root(), p, cancel)
            .map(ok).unwrap_or_else(|e| err("GROWTH", e)),
        "ai-depth" => ok(ai_depth::scan(&home, cancel)),
        "projects-audit" | "backup-audit" => {
            let root = match insights::scan_root(p) {
                Ok(root) => root, Err(e) => return err("INVALID_ROOT", e)
            };
            if op == "projects-audit" {
                ok(projects::scan(&root, cancel))
            } else {
                ok(databases::scan(&root, &home, p, cancel))
            }
        }
        "duplicates-plan" => {
            let root = match insights::scan_root(p) {
                Ok(root) => root, Err(e) => return err("INVALID_ROOT", e)
            };
            let min = p.get("minBytes").and_then(Value::as_u64).unwrap_or(1024 * 1024).max(1);
            match talos_disk::duplicates::scan_duplicates(&root.to_string_lossy(), min, &cfg.custom_protected_paths, cancel) {
                Ok(_) if cancel.load(Ordering::Relaxed) => err("CANCELLED", "已取消，未生成操作计划。".into()),
                Ok(items) => save_plan(op, job_id, PlanKind::Deduplicate, PlanEffect::Deduplicate, items,
                    vec!["保留每个文件路径，写入时自动分离。仅处理同一 APFS 卷内、内容和属性均已复核的副本。".into()], json!({"root":root})),
                Err(e) => err("DUPLICATES",e.to_string())
            }
        }
        "disk-scan" => {
            let path = p.get("path").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| home.to_string_lossy().into_owned());
            talos_disk::scan_directory_with_protected(&path, &cfg.custom_protected_paths, cancel).map(|r| ok(json!(r))).unwrap_or_else(|e| err("DISK_SCAN", e.to_string()))
        }
        "disk-trash-plan" => {
            let root = p.get("root").and_then(|v| v.as_str()).unwrap_or("");
            match talos_disk::build_disk_trash_items_with_protected(root, &str_array(p, "paths"), &cfg.custom_protected_paths) {
                Ok(items) => save_plan(op, job_id, PlanKind::DiskTrash, PlanEffect::Trash, items, vec![], json!({ "root": root })),
                Err(e) => err("DISK_PLAN", e.to_string()),
            }
        }
        "artifacts-plan" => {
            let items = talos_disk::artifacts::scan_build_artifacts_with_protected(&home, &str_array(p, "roots"), &cfg.custom_protected_paths, cancel);
            save_plan(op, job_id, PlanKind::BuildArtifacts, PlanEffect::Trash, items,
                vec!["近 7 天活跃的项目默认不勾选。含受保护文件的目录已锁定。".into()], json!({}))
        },
        "clean-plan" => save_plan(
            op, job_id, PlanKind::Clean, PlanEffect::Trash,
            talos_cleaner::scan_clean_candidates_with_protected(&home, &cfg.custom_protected_paths, cancel),
            vec!["严格白名单模式：记忆库、对话、配置、大模型权重及用户自定义保护目录受硬保护。".into()], json!({}),
        ),
        "ai-assets-audit" => ok(json!(talos_cleaner::audit_ai_assets_with_protected(&home, &cfg.custom_protected_paths, cancel))),
        "apps-list" => ok(json!({ "apps": talos_apps::list_installed_apps(&home) })),
        "orphans-plan" => save_plan(
            op, job_id, PlanKind::Orphans, PlanEffect::Trash,
            talos_apps::scan_orphan_remnants(&home, &cfg.custom_protected_paths, cancel),
            vec!["仅识别未匹配到已安装应用的反向域名残留，默认不勾选；移入废纸篓可恢复。".into()], json!({}),
        ),
        "dev-tools" => ok(json!({ "tools": talos_apps::list_dev_tools(&home, cancel) })),
        "uninstall-plan" => {
            let paths = str_array(p, "paths");
            let items = talos_apps::build_uninstall_plan_items_with_protected(&home, &paths, &talos_apps::list_installed_apps(&home), &cfg.custom_protected_paths);
            save_plan(op, job_id, PlanKind::Uninstall, PlanEffect::Trash, items, vec!["共享数据与运行中应用已自动保护。".into()], json!({}))
        }
        "updates-plan" => {
            let (items, warns) = talos_apps::scan_brew_cask_updates(cancel);
            save_plan(op, job_id, PlanKind::AppUpdate, PlanEffect::Update, items, warns, json!({}))
        }
        "startup-list" => ok(json!({ "items": talos_apps::list_user_startup_items(&home) })),
        "startup-plan" => {
            let en = p.get("enable").and_then(|v| v.as_bool()).unwrap_or(false);
            let items = talos_apps::build_startup_plan_items(&home, &str_array(p, "labels"), en);
            save_plan(op, job_id, if en { PlanKind::StartupEnable } else { PlanKind::StartupDisable }, if en { PlanEffect::EnableStartup } else { PlanEffect::DisableStartup }, items, vec![], json!({}))
        }
        "dev-ports" => ok(json!({ "ports": talos_runtime::list_listening_dev_ports() })),
        "stop-dev-process" => match p.get("pid").and_then(|v| v.as_u64()) {
            Some(pid) => {
                let res = talos_runtime::stop_dev_process_gracefully(pid as u32);
                if res.ok { ok(json!(res)) } else { err("STOP_DENIED", res.message) }
            }
            None => err("BAD_REQUEST", "缺少 PID。".into()),
        },
        "execute" => execute_plan(op, job_id, p, cancel),
        other => err("UNKNOWN_OP", format!("不支持的操作：{other}")),
    }
}

fn save_plan(op: &str, job_id: &str, kind: PlanKind, effect: PlanEffect, items: Vec<PlanItem>, warnings: Vec<String>, ctx: Value) -> EngineResponse<Value> {
    let total_bytes = items.iter().filter(|i| !i.protected).map(|i| i.bytes).sum();
    match open_sec().and_then(|(store, _, _, _)| store.save_new(kind, effect, items.clone(), ctx).map_err(|e| e.to_string())) {
        Ok(stored) => EngineResponse::success(op, Some(job_id.into()), json!(PlanPayload {
            plan_id: stored.id, kind, effect, expires_in_secs: PLAN_TTL_SECS, items, total_bytes, warnings,
        })),
        Err(e) => EngineResponse::failure(op, Some(job_id.into()), "PLAN_SAVE", e, false),
    }
}

fn execute_plan(op: &str, job_id: &str, p: &Value, cancel: &Arc<AtomicBool>) -> EngineResponse<Value> {
    let err = |code: &str, msg: String| EngineResponse::failure(op, Some(job_id.into()), code, msg, false);
    let Some(plan_id) = p.get("planId").and_then(|v| v.as_str()) else { return err("BAD_REQUEST", "缺少 planId。".into()); };
    let selected_ids = str_array(p, "selectedIds");
    if selected_ids.is_empty() { return err("EMPTY_SELECTION", "未选择任何项目。".into()); }

    let (store, gate, journals_dir, key) = match open_sec() { Ok(c) => c, Err(e) => return err("SEC_INIT", e) };
    let lease = match gate.claim(plan_id, job_id) { Ok(l) => l, Err(e) => return err("MUTATION_BLOCKED", e.to_string()) };
    let mut plan = match store.load_ready(plan_id) { Ok(p) => p, Err(e) => { let _ = lease.release(); return err("INVALID_PLAN", e.to_string()); } };

    let map: HashMap<String, PlanItem> = plan.items.iter().cloned().map(|i| (i.id.clone(), i)).collect();
    let (mut uniq, mut targets) = (HashSet::new(), Vec::new());
    for id in &selected_ids {
        if !uniq.insert(id.clone()) { continue; }
        match map.get(id) { Some(it) => targets.push(it.clone()), None => { let _ = lease.release(); return err("UNKNOWN_ITEM_ID", format!("确认项 {id} 不在原计划内。")); } }
    }

    if targets.iter().any(|it| it.protected) {
        let _ = lease.release();
        return err("PROTECTED", "所选项目含受保护的数据，请重新扫描。".into());
    }
    // 防止旧计划或交叉选中父子目录造成重复执行。
    let paths: HashSet<_> = targets.iter().filter_map(|it| it.path.as_deref().map(std::path::Path::new)).collect();
    if targets.iter().filter(|it| it.path.is_some()).count() != paths.len() ||
        paths.iter().any(|path| path.ancestors().skip(1).any(|a| paths.contains(a))) {
        let _ = lease.release();
        return err("OVERLAP", "所选路径重叠，请重新扫描并只选一个层级。".into());
    }
    plan.state = PlanState::Running;
    if let Err(e) = store.write_plan(&plan) { let _ = lease.release(); return err("PLAN_CLAIM", e.to_string()); }
    let mut journal = match ExecutionJournal::create(&journals_dir, key, plan_id, &selected_ids, job_id) {
        Ok(j) => j, Err(e) => { let _ = lease.release(); return err("JOURNAL_INIT", e.to_string()); }
    };

    let sandbox_trash = env_or_legacy("TALOS_ORBIT_SANDBOX_TRASH", "TALOS_CARE_SANDBOX_TRASH").ok().map(PathBuf::from);
    let (total, mut seq, mut results, mut was_cancelled) = (targets.len() as u64, 0u64, Vec::with_capacity(targets.len()), false);

    for (idx, item) in targets.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            was_cancelled = true;
            let rem: Vec<_> = targets[idx..].iter().map(|r| ExecutionItemResult {
                id: r.id.clone(), title: r.title.clone(), status: ItemStatus::Cancelled, bytes: 0, message: "操作已取消。".into(),
            }).collect();
            let _ = journal.cancelled(&rem);
            results.extend(rem);
            break;
        }
        emit_progress(job_id, &mut seq, idx as u64, total, Some(item.title.clone()));
        if let Err(e) = journal.intent(&item.id, &item.title) {
            results.push(ExecutionItemResult { id: item.id.clone(), title: item.title.clone(), status: ItemStatus::Failed, bytes: 0, message: e.to_string() });
            break;
        }
        let settings = read_settings(&settings_path());
        let skip = |message:String| ExecutionItemResult { id:item.id.clone(), title:item.title.clone(), status:ItemStatus::Skipped, bytes:0, message };
        let mut res = match settings {
            Err(e) => skip(e),
            Ok(cfg) => match plan.kind {
            PlanKind::BuildArtifacts if !talos_disk::artifacts::revalidate(item, &home_dir(), &cfg.custom_protected_paths, cancel) => skip("目录内容、源码或保护规则已变化，请重新扫描。".into()),
            PlanKind::Deduplicate => talos_disk::duplicates::execute_duplicate(item, &cfg.custom_protected_paths),
            PlanKind::Clean | PlanKind::DiskTrash | PlanKind::BuildArtifacts | PlanKind::Orphans => {
                talos_cleaner::execute_clean_item_with_protected(item, sandbox_trash.as_deref(), &cfg.custom_protected_paths)
            }
            PlanKind::Uninstall => talos_apps::execute_uninstall_item_with_protected(item, sandbox_trash.as_deref(), &cfg.custom_protected_paths),
            PlanKind::AppUpdate => talos_apps::execute_update_item(item, cancel),
            PlanKind::StartupEnable | PlanKind::StartupDisable => talos_apps::execute_startup_item(item, cancel),
            }
        };
        if plan.effect == PlanEffect::Trash && res.status == ItemStatus::Success {
            if let Some(ref path) = item.path {
                if std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                    res.message.push_str(" 已复核原路径。");
                } else {
                    res.status = ItemStatus::Partial;
                    res.bytes = 0;
                    res.message = "未能验证原路径已经移出，请在 Finder 中复核。".into();
                }
            }
        }
        let _ = journal.result(&res);
        results.push(res);
        emit_progress(job_id, &mut seq, (idx + 1) as u64, total, Some(item.title.clone()));
    }

    let count = |st: ItemStatus| results.iter().filter(|r| r.status == st).count();
    let (succeeded, failed) = (count(ItemStatus::Success), count(ItemStatus::Failed));
    plan.state = if was_cancelled { PlanState::Cancelled } else if failed > 0 && succeeded == 0 { PlanState::Failed } else { PlanState::Completed };
    plan.results = results.clone();
    let _ = store.write_plan(&plan);
    let _ = lease.release();

    EngineResponse::success(op, Some(job_id.into()), json!(ExecutionSummary {
        plan_id: plan.id, kind: plan.kind,
        reclaimed_bytes: results.iter().filter(|r| r.status == ItemStatus::Success).map(|r| r.bytes).sum(),
        succeeded, skipped: count(ItemStatus::Skipped), failed, cancelled: count(ItemStatus::Cancelled), partial: count(ItemStatus::Partial),
        results, journal_path: journal.path().to_string_lossy().into_owned(), replay_allowed: false,
    }))
}

fn emit_progress(job_id: &str, seq: &mut u64, completed: u64, total: u64, title: Option<String>) {
    *seq += 1;
    let ev = ProgressEvent { event_type: "progress".into(), job_id: job_id.into(), sequence: *seq, phase: "executing".into(), completed, total, current_title: title, message: None, timestamp: now_iso8601() };
    if let Ok(line) = serde_json::to_string(&ev) { let _ = writeln!(io::stderr().lock(), "{line}"); }
}

fn fmt_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = b as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 { format!("{b} B") } else { format!("{val:.1} {}", UNITS[idx]) }
}

fn print_cli_help() {
    println!(
        "TALOS Orbit {} — AI 时代开发者专属原生 Mac 管家 CLI\n\n\
        用法:\n  orbit <命令> [选项]\n\n\
        常用命令:\n  \
          status               实时硬件负载、内存、磁盘与电池健康摘要\n  \
          clean [--dry-run]    扫描可安全释放的 AI / 开发者 / 系统缓存（默认只读预览）\n  \
          orphans [--dry-run]  扫描已卸载应用的孤立残留（默认只读预览）\n  \
          ai-audit             AI 资产体检（受保护模型权重/记忆库 vs 可清理缓存）\n  \
          growth-scan / ai-depth / projects-audit / backup-audit / duplicates-plan  存储体检（JSON）\n  \
          ports                探测本地开发 / Agent / MCP 监听端口\n  \
          tools                并行探测 15 项编程工具版本与管理来源\n\n\
        全局选项:\n  \
          --json               输出标准 NDJSON 机器可读结果\n  \
          --human              以人类可读表格输出\n  \
          -v, --version        查看版本号\n  \
          -h, --help           显示此帮助\n\n\
        安全声明：所有 CLI 扫描默认只读；正式清理请通过 TALOS Orbit 图形界面确认签名计划，清理移入废纸篓，去重使用 APFS 独立克隆。",
        env!("CARGO_PKG_VERSION")
    );
}

fn run_human_cli(op: &str, _extra: &[String], cancel: &Arc<AtomicBool>) -> bool {
    let home = home_dir();
    let cfg = match read_settings(&settings_path()) { Ok(c)=>c,Err(e)=>{eprintln!("{e}");return true} };
    match op {
        "status" => {
            let s = talos_monitor::StatusSampler::new().sample(true);
            println!("TALOS Orbit {} · {} ({})", env!("CARGO_PKG_VERSION"), s.host_name, s.os_version);
            println!("  CPU   : {:.1}% ({} 核 · 负载 {:.2} / {:.2} / {:.2})", s.cpu.usage_percent, s.cpu.logical_cores, s.cpu.load_avg_1m, s.cpu.load_avg_5m, s.cpu.load_avg_15m);
            println!("  内存  : {} / {} ({:.1}%)", fmt_bytes(s.memory.used_bytes), fmt_bytes(s.memory.total_bytes), s.memory.usage_percent);
            println!("  磁盘  : {} 可用 / {} 总量 ({:.1}% 已用)", fmt_bytes(s.disk.available_bytes), fmt_bytes(s.disk.total_bytes), s.disk.usage_percent);
            if s.battery.present {
                println!(
                    "  电池  : {:.0}% · 健康 {:.1}% · 循环 {} 次",
                    s.battery.level_percent.unwrap_or(0.0),
                    s.battery.health_percent.unwrap_or(0.0),
                    s.battery.cycle_count.unwrap_or(0)
                );
            }
            true
        }
        "clean" | "clean-plan" => {
            let items = talos_cleaner::scan_clean_candidates_with_protected(&home, &cfg.custom_protected_paths, cancel);
            let total: u64 = items.iter().map(|i| i.bytes).sum();
            println!("TALOS Orbit 空间清理预览（只读 · 严守 AI 资产黑名单）");
            println!("共发现 {} 项，可安全释放 {}（前 15 项）：", items.len(), fmt_bytes(total));
            for item in items.iter().take(15) {
                println!("  {:>9}  [{}] {}", fmt_bytes(item.bytes), item.category, item.title);
            }
            if items.len() > 15 {
                println!("  ... 另有 {} 项，可打开 TALOS Orbit 图形界面查看并确认清理。", items.len() - 15);
            }
            true
        }
        "orphans" | "orphans-plan" => {
            let items = talos_apps::scan_orphan_remnants(&home, &cfg.custom_protected_paths, cancel);
            let total: u64 = items.iter().map(|i| i.bytes).sum();
            println!("TALOS Orbit 孤立残留扫描预览（只读）");
            println!("共发现 {} 项孤立残留，合计 {}：", items.len(), fmt_bytes(total));
            for item in items.iter().take(15) {
                println!("  {:>9}  [{}] {}", fmt_bytes(item.bytes), item.category, item.title);
            }
            true
        }
        "ai-audit" | "ai-assets-audit" => {
            let report = talos_cleaner::audit_ai_assets_with_protected(&home, &cfg.custom_protected_paths, cancel);
            println!("TALOS Orbit AI 资产体检报告");
            println!("  永久受保护资产 : {}", fmt_bytes(report.protected_bytes));
            println!("  可安全清理缓存 : {}", fmt_bytes(report.cleanable_bytes));
            println!("  AI 资产总占用  : {}\n", fmt_bytes(report.total_bytes));
            for item in &report.items {
                let tag = if item.protected { "🔒 保护" } else { "🫧 可清" };
                println!("  {} {:>9}  {:<22}  {}", tag, fmt_bytes(item.bytes), item.name, item.path);
            }
            true
        }
        "ports" | "dev-ports" => {
            let ports = talos_runtime::list_listening_dev_ports();
            println!("TALOS Orbit 本地监听端口雷达（共 {} 项）：", ports.len());
            for p in &ports {
                let ctl = if p.manageable { "可停" } else { "保护" };
                println!("  :{:<5}  [{}] {:<14}  PID {:<6}  {:>8}  {}", p.port, ctl, p.category, p.pid, fmt_bytes(p.memory_bytes), p.process_name);
            }
            true
        }
        "tools" | "dev-tools" => {
            let tools = talos_apps::list_dev_tools(&home, cancel);
            println!("TALOS Orbit 开发工具探测（共 {} 项）：", tools.len());
            for t in &tools {
                println!("  {:<14}  v{:<14}  [{}] {}", t.name, t.version, t.manager, t.path);
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    #[test]
    fn damaged_settings_do_not_disable_protection() {
        let dir=tempfile::tempdir().unwrap();
        let p=dir.path().join("private/settings.json");
        assert!(read_settings(&p).unwrap().custom_protected_paths.is_empty());
        secure_write(&p, b"{}").unwrap();
        assert!(read_settings(&p).is_err());
        secure_write(&p, br#"{"customProtectedPaths":["/example"]}"#).unwrap();
        assert_eq!(read_settings(&p).unwrap().custom_protected_paths,["/example"]);
    }
}
