//! TALOS Orbit 单一 Rust 原生引擎入口（NDJSON / 常驻 serve 协议）

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use talos_protocol::{
    now_iso8601, EngineResponse, ExecutionItemResult, ExecutionSummary, ItemStatus, PlanEffect,
    PlanItem, PlanKind, PlanPayload, ProgressEvent,
};
use talos_security::fs_guard::{ensure_private_dir, load_or_create_key};
use talos_security::gate::MutationGate;
use talos_security::journal::ExecutionJournal;
use talos_security::plan_store::{PlanState, PlanStore, PLAN_TTL_SECS};

static GLOBAL_CANCEL: AtomicBool = AtomicBool::new(false);
extern "C" fn handle_signal(_: libc::c_int) { GLOBAL_CANCEL.store(true, Ordering::SeqCst); }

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
    let op = std::env::args().nth(1).unwrap_or_else(|| "ping".into());
    let cancel = Arc::new(AtomicBool::new(false));
    let needs_signal_bridge = matches!(
        op.as_str(),
        "serve" | "watch-status" | "disk-scan" | "artifacts-plan" | "clean-plan" | "updates-plan" | "execute"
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

    println!("{}", serde_json::to_string(&dispatch(&op, &job_id, &payload, &cancel)).unwrap());
}

fn dispatch(op: &str, job_id: &str, p: &Value, cancel: &Arc<AtomicBool>) -> EngineResponse<Value> {
    let ok = |v: Value| EngineResponse::success(op, Some(job_id.into()), v);
    let err = |code: &str, msg: String| EngineResponse::failure(op, Some(job_id.into()), code, msg, false);
    let home = home_dir();

    match op {
        "ping" => ok(json!({ "engine": "talos-orbit-engine", "version": env!("CARGO_PKG_VERSION"), "arch": std::env::consts::ARCH })),
        "gate-status" => open_sec().and_then(|(_, g, _, _)| g.inspect().map_err(|e| e.to_string())).map(|s| ok(json!(s))).unwrap_or_else(|e| err("GATE_ERR", e)),
        "status" => ok(json!(talos_monitor::StatusSampler::new().sample(true))),
        "disk-scan" => {
            let path = p.get("path").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| home.to_string_lossy().into_owned());
            talos_disk::scan_directory(&path, cancel).map(|r| ok(json!(r))).unwrap_or_else(|e| err("DISK_SCAN", e.to_string()))
        }
        "disk-trash-plan" => {
            let root = p.get("root").and_then(|v| v.as_str()).unwrap_or("");
            match talos_disk::build_disk_trash_items(root, &str_array(p, "paths")) {
                Ok(items) => save_plan(op, job_id, PlanKind::DiskTrash, PlanEffect::Trash, items, vec![], json!({ "root": root })),
                Err(e) => err("DISK_PLAN", e.to_string()),
            }
        }
        "artifacts-plan" => save_plan(
            op, job_id, PlanKind::BuildArtifacts, PlanEffect::Trash,
            talos_disk::artifacts::scan_build_artifacts(&home, &str_array(p, "roots"), cancel),
            vec!["最近 7 天活跃项目默认不勾选；统一移入废纸篓可恢复。".into()], json!({}),
        ),
        "clean-plan" => save_plan(
            op, job_id, PlanKind::Clean, PlanEffect::Trash,
            talos_cleaner::scan_clean_candidates(&home, cancel),
            vec!["严格白名单模式：记忆库、对话、配置与大模型权重受硬编码保护。".into()], json!({}),
        ),
        "apps-list" => ok(json!({ "apps": talos_apps::list_installed_apps(&home) })),
        "dev-tools" => ok(json!({ "tools": talos_apps::list_dev_tools(&home, cancel) })),
        "uninstall-plan" => {
            let paths = str_array(p, "paths");
            let items = talos_apps::build_uninstall_plan_items(&home, &paths, &talos_apps::list_installed_apps(&home));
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
    let total_bytes = items.iter().map(|i| i.bytes).sum();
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
        let res = match plan.kind {
            PlanKind::Clean | PlanKind::DiskTrash | PlanKind::BuildArtifacts => talos_cleaner::execute_clean_item(item, sandbox_trash.as_deref()),
            PlanKind::Uninstall => talos_apps::execute_uninstall_item(item, sandbox_trash.as_deref()),
            PlanKind::AppUpdate => talos_apps::execute_update_item(item, cancel),
            PlanKind::StartupEnable | PlanKind::StartupDisable => talos_apps::execute_startup_item(item, cancel),
        };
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
