//! 声明式白名单清理引擎（rayon 全核并行 + 硬编码 AI 资产黑名单 + 自定义保护路径 + AI 资产体检）

use jwalk::WalkDir;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use talos_protocol::{ExecutionItemResult, ItemStatus, PlanItem};
use talos_security::fs_guard::{capture_snapshot, verify_snapshot};
use talos_security::protection;

type RuleTuple = (&'static str, &'static str, &'static str, &'static str, &'static str, bool, bool, &'static str);
type CleanJob = (PathBuf, String, &'static str, &'static str, &'static str, &'static str, bool, &'static str);

/// (id, group, category, title, rel_to_home, whole_dir, default_selected, reason)
const RULES: &[RuleTuple] = &[
    // 1. 智能体与本地 AI 缓存（优先精确匹配，严守模型与记忆黑名单）
    ("agent-playwright", "智能体开发缓存", "浏览器缓存", "Playwright 浏览器缓存", "Library/Caches/ms-playwright", false, false, "自动化浏览器临时内核，可按需重装。"),
    ("agent-puppeteer", "智能体开发缓存", "浏览器缓存", "Puppeteer 浏览器缓存", ".cache/puppeteer", true, false, "Puppeteer 临时浏览器缓存。"),
    ("agent-cursor-cache", "智能体开发缓存", "AI IDE 缓存", "Cursor 渲染缓存", "Library/Application Support/Cursor/Cache", true, true, "仅渲染缓存，不触碰配置与对话。"),
    ("agent-cursor-data", "智能体开发缓存", "AI IDE 缓存", "Cursor V8 编译缓存", "Library/Application Support/Cursor/CachedData", true, true, "脚本字节码缓存，可安全重建。"),
    ("agent-cursor-logs", "智能体开发缓存", "AI IDE 日志", "Cursor 运行日志", "Library/Application Support/Cursor/logs", false, true, "诊断日志，不影响历史对话。"),
    ("agent-claude-cache", "智能体开发缓存", "AI 客户端", "Claude Desktop 缓存", "Library/Application Support/Claude/Cache", true, true, "网页缓存，不触碰登录态与配置。"),
    ("agent-claude-debug", "智能体开发缓存", "Agent 日志", "Claude Code 调试日志", ".claude/debug", false, true, "调试日志，不触碰会话与 CLAUDE.md。"),
    ("agent-codex-logs", "智能体开发缓存", "Agent 日志", "Codex CLI 日志", ".codex/log", false, true, "运行日志，不触碰配置与历史。"),
    ("agent-vscode-data", "智能体开发缓存", "AI IDE 缓存", "VS Code 编译缓存", "Library/Application Support/Code/CachedData", true, true, "脚本缓存，不触碰插件与工作区。"),
    ("agent-agy-cache", "智能体开发缓存", "Agent 客户端", "Antigravity 渲染缓存", "Library/Application Support/Antigravity/Cache", true, true, "仅渲染缓存，严禁触碰 brain 与记忆。"),
    ("agent-agy-logs", "智能体开发缓存", "Agent 日志", "Antigravity 运行日志", "Library/Application Support/Antigravity/logs", false, true, "仅旧运行日志，不触碰对话与规则。"),
    ("ai-ollama-logs", "智能体开发缓存", "本地模型日志", "Ollama 运行日志", ".ollama/logs", false, true, "仅服务运行日志，严禁触碰 .ollama/models 权重。"),
    ("ai-lmstudio-cache", "智能体开发缓存", "本地模型缓存", "LM Studio 界面缓存", "Library/Application Support/LM Studio/Cache", true, true, "仅界面渲染缓存，严禁触碰本地模型权重。"),
    ("ai-lmstudio-logs", "智能体开发缓存", "本地模型日志", "LM Studio 运行日志", "Library/Application Support/LM Studio/logs", false, true, "运行诊断日志，不触碰模型与配置。"),
    // 2. 开发者工具与容器缓存
    ("xcode-derived", "开发者工具缓存", "Xcode", "Xcode DerivedData", "Library/Developer/Xcode/DerivedData", false, true, "编译中间索引，可完全重编。"),
    ("xcode-sim-cache", "开发者工具缓存", "Xcode", "CoreSimulator 缓存", "Library/Developer/CoreSimulator/Caches", false, true, "模拟器运行镜像缓存，可安全重建。"),
    ("xcode-ios-support", "开发者工具缓存", "Xcode", "Xcode iOS DeviceSupport", "Library/Developer/Xcode/iOS DeviceSupport", false, false, "旧版真机调试符号（体积巨大），按需勾选清理。"),
    ("xcode-archives", "开发者工具缓存", "Xcode", "Xcode Archives 归档", "Library/Developer/Xcode/Archives", false, false, "历史打包归档，默认不勾选，请确认无需回溯后再清理。"),
    ("docker-logs", "开发者工具缓存", "Docker", "Docker Desktop 运行日志", "Library/Containers/com.docker.docker/Data/log", false, true, "容器引擎运行日志，不影响镜像与数据卷。"),
    ("cargo-cache", "开发者工具缓存", "Rust", "Cargo 下载缓存", ".cargo/registry/cache", true, true, "crate 压缩包缓存，可自动重拉。"),
    ("npm-cache", "开发者工具缓存", "Node", "npm 缓存", ".npm/_cacache", true, true, "npm 本地缓存。"),
    ("pnpm-cache", "开发者工具缓存", "Node", "pnpm 缓存", "Library/Caches/pnpm", true, true, "pnpm 临时缓存。"),
    ("yarn-cache", "开发者工具缓存", "Node", "Yarn 缓存", "Library/Caches/Yarn", true, true, "Yarn 本地包缓存。"),
    ("bun-cache", "开发者工具缓存", "Node", "Bun 缓存", ".bun/install/cache", true, true, "Bun 包下载缓存。"),
    ("pip-cache", "开发者工具缓存", "Python", "pip 缓存", "Library/Caches/pip", true, true, "Python wheel 缓存。"),
    ("uv-cache", "开发者工具缓存", "Python", "uv 缓存", "Library/Caches/uv", true, true, "uv 包管理器缓存。"),
    ("homebrew-cache", "开发者工具缓存", "Homebrew", "Homebrew 缓存", "Library/Caches/Homebrew", true, true, "已下载安装包缓存。"),
    ("cocoapods-cache", "开发者工具缓存", "Apple / iOS", "CocoaPods 缓存", "Library/Caches/CocoaPods", true, true, "Pod 依赖下载缓存，可自动重拉。"),
    ("gradle-cache", "开发者工具缓存", "JVM", "Gradle 构建缓存", ".gradle/caches", false, false, "Gradle 本地依赖与构建缓存，按需清理。"),
    ("go-build", "开发者工具缓存", "Go", "Go 编译缓存", "Library/Caches/go-build", true, true, "Go 编译产物缓存。"),
    // 3. 系统与应用缓存（兜底）
    ("chrome-cache", "系统与应用缓存", "浏览器", "Chrome 缓存", "Library/Caches/Google/Chrome", true, true, "网页缓存，不影响书签与登录。"),
    ("user-caches", "系统与应用缓存", "应用缓存", "用户应用缓存", "Library/Caches", false, false, "应用运行缓存，移入废纸篓可重建。"),
    ("user-logs", "系统与应用缓存", "应用日志", "用户应用日志", "Library/Logs", false, true, "应用运行日志，可安全移入废纸篓。"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAssetEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub path: String,
    pub bytes: u64,
    pub protected: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAssetAuditReport {
    pub protected_bytes: u64,
    pub cleanable_bytes: u64,
    pub total_bytes: u64,
    pub items: Vec<AiAssetEntry>,
}

pub fn is_forbidden_asset_path(path: &Path) -> bool {
    protection::builtin_matches(path, &protection::current_home())
}

pub fn is_user_protected_path(path: &Path, custom_protected: &[String]) -> bool {
    protection::custom_matches(path, custom_protected)
}

/// 专用规则优先。相同路径只收一次，通用规则不再把子项的父目录整包列入。
fn push_candidate(jobs: &mut Vec<CleanJob>, seen: &mut HashSet<PathBuf>, job: CleanJob) {
    let p = &job.0;
    if seen.contains(p) || seen.iter().any(|q| q.starts_with(p) || p.starts_with(q)) { return; }
    seen.insert(p.clone());
    jobs.push(job);
}

/// 全核并行扫描白名单候选（兼容无自定义保护路径签名）
pub fn scan_clean_candidates(home_root: &Path, cancelled: &Arc<AtomicBool>) -> Vec<PlanItem> {
    scan_clean_candidates_with_protected(home_root, &[], cancelled)
}

/// 全核并行扫描白名单候选（叠加硬编码 AI 黑名单 + 用户自定义保护路径）
pub fn scan_clean_candidates_with_protected(
    home_root: &Path,
    custom_protected: &[String],
    cancelled: &Arc<AtomicBool>,
) -> Vec<PlanItem> {
    let mut seen = HashSet::<PathBuf>::new();
    let mut jobs: Vec<CleanJob> = Vec::new();

    for &(id, group, cat, title, rel, whole, def_sel, reason) in RULES {
        if cancelled.load(Ordering::SeqCst) { break; }
        let target = home_root.join(rel);
        let Ok(meta) = fs::symlink_metadata(&target) else { continue };
        if meta.file_type().is_symlink() { continue; }

        if whole {
            if protection::reason(&target, home_root, custom_protected).is_none() {
                push_candidate(&mut jobs, &mut seen, (target, title.into(), id, group, cat, reason, def_sel, ""));
            }
        } else if let Ok(rd) = fs::read_dir(&target) {
            for entry in rd.flatten() {
                let child = entry.path();
                if protection::reason(&child, home_root, custom_protected).is_some() { continue; }
                if fs::symlink_metadata(&child).map(|m| m.file_type().is_symlink()).unwrap_or(true) { continue; }
                let name = child.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if id == "user-caches" && name.starts_with("com.apple.") { continue; }
                // 专用规则命中 Chrome 时保留 Google 目录的其他同级缓存，避免父级吞掉例外。
                if id == "user-caches" && child.is_dir() && seen.iter().any(|q| q != &child && q.starts_with(&child)) {
                    if let Ok(children) = fs::read_dir(&child) {
                        for next in children.flatten() {
                            let part = next.path();
                            let label = format!("{title} · {name}/{}", next.file_name().to_string_lossy());
                            push_candidate(&mut jobs, &mut seen, (part, label, id, group, cat, reason, def_sel, ""));
                        }
                    }
                    continue;
                }
                push_candidate(&mut jobs, &mut seen, (child, format!("{title} · {name}"), id, group, cat, reason, def_sel, ""));
            }
        }
    }

    let items = Mutex::new(Vec::with_capacity(jobs.len()));
    jobs.into_par_iter().for_each(|(path, full_title, id, group, cat, reason, def_sel, _)| {
        if cancelled.load(Ordering::SeqCst) { return; }
        let Ok(bytes) = protection::cleanable_bytes(&path, home_root, custom_protected, cancelled) else { return; };
        if bytes == 0 { return; }
        if let Ok(snap) = capture_snapshot(&path) {
            items.lock().unwrap().push(PlanItem {
                id: format!("clean-{id}-{}", snap.ino),
                title: full_title,
                category: cat.into(),
                group: Some(group.into()),
                path: Some(path.to_string_lossy().into_owned()),
                bytes,
                protected: false,
                selected_by_default: def_sel,
                requires_admin: false,
                reason: Some(reason.into()),
                snapshot: Some(snap),
                metadata: json!({ "ruleId": id }),
            });
        }
    });

    let mut out = items.into_inner().unwrap();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    out
}

/// AI 资产只读体检：全景盘点受保护的模型权重/记忆库与可安全清理的 AI 缓存
pub fn audit_ai_assets(home_root: &Path, cancelled: &Arc<AtomicBool>) -> AiAssetAuditReport {
    audit_ai_assets_with_protected(home_root, &[], cancelled)
}

pub fn audit_ai_assets_with_protected(home_root: &Path, custom_protected: &[String], cancelled: &Arc<AtomicBool>) -> AiAssetAuditReport {
    let specs: &[(&str, &str, &str, &str, bool, &str)] = &[
        ("ollama-models", "Ollama 本地模型权重", "本地大模型权重", ".ollama/models", true, "硬编码永久保护，不参与任何自动清理。"),
        ("hf-hub", "HuggingFace 模型缓存", "本地大模型权重", ".cache/huggingface/hub", true, "硬编码永久保护，避免重复下载数十 GB 权重。"),
        ("lmstudio-models", "LM Studio 模型权重", "本地大模型权重", ".lmstudio/models", true, "硬编码永久保护的本地模型权重目录。"),
        ("lmstudio-cache-models", "LM Studio 历史模型", "本地大模型权重", ".cache/lm-studio/models", true, "硬编码永久保护的本地模型权重目录。"),
        ("agy-brain", "Antigravity 对话与记忆", "Agent 记忆库", ".gemini/antigravity/brain", true, "对话、产物与知识库，永久受黑名单保护。"),
        ("noos-store", "Noos 个人知识与外脑", "Agent 记忆库", ".local/share/noos", true, "个人认知底座，永久受黑名单保护。"),
        ("claude-projects", "Claude Code 会话记录", "Agent 记忆库", ".claude/projects", true, "历史编码会话与上下文，受保护。"),
        ("codex-home", "Codex CLI 配置与历史", "Agent 配置", ".codex", true, "Codex 配置与状态目录，核心资产受保护。"),
        ("cursor-snapshots", "Cursor / Grok Build 检查点", "Agent 记忆库", "Library/Application Support/Cursor/snapshots", true, "快照可能引用其他智能体的会话。请勿按文件年龄单独删除对象包。"),
        ("cursor-user", "Cursor 规则与工作区配置", "Agent 配置", "Library/Application Support/Cursor/User", true, "IDE 设置、快捷键与规则，受保护。"),
        ("playwright-cache", "Playwright 浏览器内核", "可清理 AI 缓存", "Library/Caches/ms-playwright", false, "自动化测试浏览器内核，可在空间气泡按需清理。"),
        ("puppeteer-cache", "Puppeteer 浏览器缓存", "可清理 AI 缓存", ".cache/puppeteer", false, "临时浏览器内核，可安全清理。"),
        ("cursor-cache", "Cursor 渲染与编译缓存", "可清理 AI 缓存", "Library/Application Support/Cursor/Cache", false, "界面渲染缓存，可在空间气泡安全释放。"),
        ("agy-cache", "Antigravity 渲染缓存", "可清理 AI 缓存", "Library/Application Support/Antigravity/Cache", false, "仅界面缓存，不触碰 brain 记忆库。"),
        ("claude-cache", "Claude Desktop 渲染缓存", "可清理 AI 缓存", "Library/Application Support/Claude/Cache", false, "桌面客户端临时缓存，可安全释放。"),
        ("ollama-logs", "Ollama 服务日志", "可清理 AI 缓存", ".ollama/logs", false, "服务运行日志，可安全释放。"),
    ];

    let mut items: Vec<AiAssetEntry> = specs
        .par_iter()
        .filter_map(|&(id, name, category, rel, protected, note)| {
            if cancelled.load(Ordering::Relaxed) { return None; }
            let p = home_root.join(rel);
            if protection::no_scan(&p) || talos_security::fs_guard::canonical_no_symlink(p.to_str()?).is_err() { return None; }
            let (bytes, extra) = if protected {
                (measure_bytes(&p, cancelled), None)
            } else {
                match protection::cleanable_bytes(&p, home_root, custom_protected, cancelled) {
                    Ok(bytes) => (bytes, None),
                    Err(reason) => (measure_bytes(&p, cancelled), Some(reason)),
                }
            };
            let protected = protected || extra.is_some();
            if bytes == 0 { return None; }
            Some(AiAssetEntry {
                id: id.into(),
                name: name.into(),
                category: if extra.is_some() { "受保护目录".into() } else { category.into() },
                path: p.to_string_lossy().into_owned(),
                bytes,
                protected,
                note: extra.unwrap_or_else(|| note.into()),
            })
        })
        .collect();

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let protected_bytes = items.iter().filter(|i| i.protected).map(|i| i.bytes).sum();
    let cleanable_bytes = items.iter().filter(|i| !i.protected).map(|i| i.bytes).sum();
    AiAssetAuditReport {
        protected_bytes,
        cleanable_bytes,
        total_bytes: protected_bytes + cleanable_bytes,
        items,
    }
}

pub fn execute_clean_item(item: &PlanItem, sandbox_trash: Option<&Path>) -> ExecutionItemResult {
    execute_clean_item_with_protected(item, sandbox_trash, &[])
}

pub fn execute_clean_item_with_protected(
    item: &PlanItem,
    sandbox_trash: Option<&Path>,
    custom_protected: &[String],
) -> ExecutionItemResult {
    let mk = |status, bytes, msg: String| ExecutionItemResult {
        id: item.id.clone(), title: item.title.clone(), status, bytes, message: msg,
    };
    if item.protected {
        return mk(ItemStatus::Skipped, 0, item.reason.clone().unwrap_or_else(|| "受保护项目，已跳过。".into()));
    }
    let Some(ref raw) = item.path else { return mk(ItemStatus::Failed, 0, "缺少目标路径。".into()); };
    let path = Path::new(raw);
    if fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return mk(ItemStatus::Skipped, 0, "目标为符号链接，已拒绝删除。".into());
    }
    if let Some(why) = protection::tree_reason(path, &protection::current_home(), custom_protected, &AtomicBool::new(false)) {
        return mk(ItemStatus::Skipped, 0, why);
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
        Ok(()) => mk(ItemStatus::Success, item.bytes, "已移入废纸篓（可在 Finder 恢复）。".into()),
        Err(e) => mk(ItemStatus::Failed, 0, format!("移入废纸篓失败：{e}")),
    }
}

fn measure_bytes(path: &Path, cancelled: &Arc<AtomicBool>) -> u64 {
    let mut seen = HashSet::new();
    WalkDir::new(path).skip_hidden(false).follow_links(false)
        .process_read_dir(|_,_,_,children|children.retain(|e|e.as_ref().map_or(true,|v|!protection::no_scan_name(&v.file_name))))
        .parallelism(jwalk::Parallelism::Serial)
        .into_iter()
        .take_while(|_| !cancelled.load(Ordering::Relaxed))
        .filter_map(|e| {
            let entry = e.ok()?;
            let m = entry.metadata().ok()?;
            if !m.is_file() { return None; }
            if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) { return None; }
            Some(m.blocks().saturating_mul(512))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn forbidden_blacklist_protects_ai_assets_and_models() {
        assert!(is_forbidden_asset_path(Path::new("/sandbox/.gemini/antigravity/brain/conv-1")));
        assert!(is_forbidden_asset_path(Path::new("/sandbox/.local/share/noos/notes")));
        assert!(is_forbidden_asset_path(Path::new("/sandbox/.ollama/models/blobs/sha256-1")));
        assert!(is_forbidden_asset_path(Path::new("/sandbox/models/llama.gguf")));
        assert!(is_forbidden_asset_path(Path::new("/sandbox/project/.env")));
        assert!(!is_forbidden_asset_path(Path::new("/sandbox/Library/Application Support/Cursor/Cache")));
    }

    #[test]
    fn cleaner_scans_agent_and_dev_caches_and_executes_safely_in_sandbox() {
        let home = tempdir().unwrap();
        let cursor = home.path().join("Library/Application Support/Cursor/Cache");
        fs::create_dir_all(&cursor).unwrap();
        fs::write(cursor.join("blob.dat"), vec![7u8; 4096]).unwrap();
        let uv = home.path().join("Library/Caches/uv");
        fs::create_dir_all(&uv).unwrap();
        fs::write(uv.join("w.whl"), vec![3u8; 8192]).unwrap();
        let noos = home.path().join("Library/Caches/noos");
        fs::create_dir_all(&noos).unwrap();
        fs::write(noos.join("db.sqlite"), vec![9u8; 2048]).unwrap();

        let items = scan_clean_candidates(home.path(), &Arc::new(AtomicBool::new(false)));
        assert!(items.iter().any(|i| i.group.as_deref() == Some("智能体开发缓存")));
        assert!(items.iter().any(|i| i.group.as_deref() == Some("开发者工具缓存")));
        assert!(!items.iter().any(|i| i.path.as_deref().unwrap_or("").contains("noos")));

        let trash_dir = tempdir().unwrap();
        let target = items.iter().find(|i| i.title.contains("Cursor")).unwrap();
        assert_eq!(execute_clean_item(target, Some(trash_dir.path())).status, ItemStatus::Success);
        assert!(!cursor.exists());
    }

    #[test]
    fn custom_protected_paths_and_ai_audit_work() {
        let home = tempdir().unwrap();
        let uv = home.path().join("Library/Caches/uv");
        fs::create_dir_all(&uv).unwrap();
        fs::write(uv.join("pkg.whl"), vec![2u8; 4096]).unwrap();

        let ollama_models = home.path().join(".ollama/models");
        fs::create_dir_all(&ollama_models).unwrap();
        fs::write(ollama_models.join("qwen.gguf"), vec![5u8; 8192]).unwrap();

        let ollama_logs = home.path().join(".ollama/logs");
        fs::create_dir_all(&ollama_logs).unwrap();
        fs::write(ollama_logs.join("server.log"), vec![1u8; 2048]).unwrap();

        let protected = vec![uv.to_string_lossy().into_owned()];
        let items = scan_clean_candidates_with_protected(home.path(), &protected, &Arc::new(AtomicBool::new(false)));
        assert!(!items.iter().any(|i| i.title.contains("uv")));
        assert!(items.iter().any(|i| i.title.contains("Ollama")));

        let audit = audit_ai_assets(home.path(), &Arc::new(AtomicBool::new(false)));
        assert!(audit.protected_bytes >= 8192);
        assert!(audit.cleanable_bytes >= 2048);
        assert!(audit.items.iter().any(|i| i.id == "ollama-models" && i.protected));
        assert!(audit.items.iter().any(|i| i.id == "ollama-logs" && !i.protected));
    }

    #[test]
    fn execute_blocks_missing_snapshot_symlink_and_case_variant_protected() {
        let dir = tempdir().unwrap();
        let protected_dir = dir.path().join("KeepCase");
        fs::create_dir_all(&protected_dir).unwrap();
        let file = protected_dir.join("data.bin");
        fs::write(&file, b"secret").unwrap();
        let snap = capture_snapshot(&file).unwrap();

        // 1. 大小写变体绕过自定义保护目录必须被拦截
        let item_case = PlanItem {
            id: "t1".into(), title: "case".into(), category: "c".into(), group: None,
            path: Some(file.to_string_lossy().into_owned()), bytes: 6, protected: false,
            selected_by_default: true, requires_admin: false, reason: None,
            snapshot: Some(snap), metadata: json!({}),
        };
        let lower_protected = vec![protected_dir.to_string_lossy().to_lowercase()];
        let r1 = execute_clean_item_with_protected(&item_case, None, &lower_protected);
        assert_eq!(r1.status, ItemStatus::Skipped);
        assert!(file.exists());

        // 2. 缺少快照的伪造项必须被拒绝
        let mut item_no_snap = item_case.clone();
        item_no_snap.snapshot = None;
        let r2 = execute_clean_item_with_protected(&item_no_snap, None, &[]);
        assert_eq!(r2.status, ItemStatus::Skipped);
        assert!(file.exists());

        // 3. 符号链接目标必须被拒绝
        let link = dir.path().join("evil-link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let link_snap = capture_snapshot(&link).unwrap();
        let item_link = PlanItem {
            id: "t3".into(), title: "link".into(), category: "c".into(), group: None,
            path: Some(link.to_string_lossy().into_owned()), bytes: 6, protected: false,
            selected_by_default: true, requires_admin: false, reason: None,
            snapshot: Some(link_snap), metadata: json!({}),
        };
        let r3 = execute_clean_item_with_protected(&item_link, None, &[]);
        assert_eq!(r3.status, ItemStatus::Skipped);
        assert!(link.symlink_metadata().is_ok());
    }

    #[test]
    fn clean_plan_has_no_overlapping_paths_and_preserves_siblings() {
        let h = tempdir().unwrap();
        let c = h.path().join("Library/Caches");
        for name in ["Google/Chrome", "Google/Separate", "ms-playwright/Webkit", "ms-playwright/Chromium"] {
            let d = c.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("data.bin"), vec![1; 4096]).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let plan = scan_clean_candidates(h.path(), &cancel);
        assert_eq!(plan.len(), 4);
        for (i, left) in plan.iter().enumerate() {
            let path = Path::new(left.path.as_deref().unwrap());
            assert!(plan.iter().enumerate().all(|(j, right)| i == j || !path.starts_with(right.path.as_deref().unwrap())));
        }
        let protected = [c.join("Google/Chrome").to_string_lossy().into_owned()];
        let second = scan_clean_candidates_with_protected(h.path(), &protected, &cancel);
        assert!(!second.iter().any(|i| i.path.as_deref().unwrap().contains("Google/Chrome")));
        assert!(!second.iter().any(|i| Path::new(i.path.as_deref().unwrap()) == c.join("Google")));
    }

    #[test]
    fn execute_rechecks_nested_database_and_new_custom_rules() {
        let h = tempdir().unwrap();
        let dir = h.path().join("Library/Caches/uv/child");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("blob"), vec![7; 4096]).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let plan = scan_clean_candidates(h.path(), &cancel);
        assert_eq!(plan.len(), 1);
        let trash = tempdir().unwrap();
        let custom = [dir.to_string_lossy().into_owned()];
        let it=&plan[0];
        assert_eq!(execute_clean_item_with_protected(it,Some(trash.path()),&custom).status,ItemStatus::Skipped);
        fs::write(dir.join("build.db"), b"fixture").unwrap();
        assert!(scan_clean_candidates(h.path(), &cancel).is_empty());
        assert_eq!(execute_clean_item(it,Some(trash.path())).status,ItemStatus::Skipped);
        assert!(dir.join("blob").exists());
    }

    #[test]
    fn custom_ai_protection_and_checkpoint_are_reflected_in_audit() {
        let h=tempdir().unwrap();
        let cursor=h.path().join("Library/Application Support/Cursor");
        for name in ["snapshots","Cache"] {
            let folder=cursor.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("data.bin"),vec![3;4096]).unwrap();
        }
        let report=audit_ai_assets_with_protected(h.path(),&[cursor.join("Cache/data.bin").to_string_lossy().into_owned()],&Arc::new(AtomicBool::new(false)));
        assert_eq!(report.items.len(),2);
        assert_eq!(report.cleanable_bytes,0);
        assert!(report.items.iter().all(|r|r.protected));
    }
}
