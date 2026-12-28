//! 声明式白名单清理引擎（rayon 全核并行 + AI 生态单一事实源注册表 + 启发式兜底 + 硬编码保护黑名单）

pub mod registry;

use jwalk::WalkDir;
use rayon::prelude::*;
pub use registry::{AiAppProfile, AiCategory, AiStorageItem, SafetyTier};
use registry::{ai_ecosystem_apps, discover_heuristic_ai_caches};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use talos_protocol::{ExecutionItemResult, ItemStatus, PlanItem};
use talos_security::fs_guard::{capture_snapshot, verify_snapshot};
use talos_security::protection;

type RuleTuple = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    bool,
    bool,
    &'static str,
);

struct CleanJob {
    path: PathBuf,
    full_title: String,
    rule_id: String,
    group: &'static str,
    category: &'static str,
    reason: String,
    default_selected: bool,
    metadata: Value,
}

/// 开发者工具与系统应用基础规则（AI 生态规则已收敛至 `registry::AI_ECOSYSTEM_APPS` 单一事实源）
const DEV_AND_SYSTEM_RULES: &[RuleTuple] = &[
    // 1. 开发者工具与容器缓存
    (
        "xcode-derived",
        "开发者工具缓存",
        "Xcode",
        "Xcode DerivedData",
        "Library/Developer/Xcode/DerivedData",
        false,
        true,
        "编译中间索引，可完全重编。",
    ),
    (
        "xcode-sim-cache",
        "开发者工具缓存",
        "Xcode",
        "CoreSimulator 缓存",
        "Library/Developer/CoreSimulator/Caches",
        false,
        true,
        "模拟器运行镜像缓存，可安全重建。",
    ),
    (
        "xcode-ios-support",
        "开发者工具缓存",
        "Xcode",
        "Xcode iOS DeviceSupport",
        "Library/Developer/Xcode/iOS DeviceSupport",
        false,
        false,
        "旧版真机调试符号（体积巨大），按需勾选清理。",
    ),
    (
        "xcode-archives",
        "开发者工具缓存",
        "Xcode",
        "Xcode Archives 归档",
        "Library/Developer/Xcode/Archives",
        false,
        false,
        "历史打包归档，默认不勾选，请确认无需回溯后再清理。",
    ),
    (
        "docker-logs",
        "开发者工具缓存",
        "Docker",
        "Docker Desktop 运行日志",
        "Library/Containers/com.docker.docker/Data/log",
        false,
        true,
        "容器引擎运行日志，不影响镜像与数据卷。",
    ),
    (
        "cargo-cache",
        "开发者工具缓存",
        "Rust",
        "Cargo 下载缓存",
        ".cargo/registry/cache",
        true,
        true,
        "crate 压缩包缓存，可自动重拉。",
    ),
    (
        "npm-cache",
        "开发者工具缓存",
        "Node",
        "npm 缓存",
        ".npm/_cacache",
        true,
        true,
        "npm 本地缓存。",
    ),
    (
        "pnpm-cache",
        "开发者工具缓存",
        "Node",
        "pnpm 缓存",
        "Library/Caches/pnpm",
        true,
        true,
        "pnpm 临时缓存。",
    ),
    (
        "yarn-cache",
        "开发者工具缓存",
        "Node",
        "Yarn 缓存",
        "Library/Caches/Yarn",
        true,
        true,
        "Yarn 本地包缓存。",
    ),
    (
        "bun-cache",
        "开发者工具缓存",
        "Node",
        "Bun 缓存",
        ".bun/install/cache",
        true,
        true,
        "Bun 包下载缓存。",
    ),
    (
        "pip-cache",
        "开发者工具缓存",
        "Python",
        "pip 缓存",
        "Library/Caches/pip",
        true,
        true,
        "Python wheel 缓存。",
    ),
    (
        "uv-cache",
        "开发者工具缓存",
        "Python",
        "uv 缓存",
        "Library/Caches/uv",
        true,
        false,
        "uv 包管理器缓存，默认不勾选按需清理。",
    ),
    (
        "uv-dot-cache",
        "开发者工具缓存",
        "Python",
        "uv 缓存 (~/.cache/uv)",
        ".cache/uv",
        false,
        false,
        "uv 默认下载与 wheel 解压缓存（按子目录核定，默认不勾选按需清理）。",
    ),
    (
        "homebrew-cache",
        "开发者工具缓存",
        "Homebrew",
        "Homebrew 缓存",
        "Library/Caches/Homebrew",
        true,
        true,
        "已下载安装包缓存。",
    ),
    (
        "cocoapods-cache",
        "开发者工具缓存",
        "Apple / iOS",
        "CocoaPods 缓存",
        "Library/Caches/CocoaPods",
        true,
        true,
        "Pod 依赖下载缓存，可自动重拉。",
    ),
    (
        "gradle-cache",
        "开发者工具缓存",
        "JVM",
        "Gradle 构建缓存",
        ".gradle/caches",
        false,
        false,
        "Gradle 本地依赖与构建缓存，按需清理。",
    ),
    (
        "go-build",
        "开发者工具缓存",
        "Go",
        "Go 编译缓存",
        "Library/Caches/go-build",
        true,
        true,
        "Go 编译产物缓存。",
    ),
    // 2. 系统与应用缓存（兜底）
    (
        "chrome-cache",
        "系统与应用缓存",
        "浏览器",
        "Chrome 缓存",
        "Library/Caches/Google/Chrome",
        true,
        true,
        "网页缓存，不影响书签与登录。",
    ),
    (
        "user-caches",
        "系统与应用缓存",
        "应用缓存",
        "用户应用缓存",
        "Library/Caches",
        false,
        false,
        "应用运行缓存，移入废纸篓可重建。",
    ),
    (
        "user-logs",
        "系统与应用缓存",
        "应用日志",
        "用户应用日志",
        "Library/Logs",
        false,
        true,
        "应用运行日志，可安全移入废纸篓。",
    ),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_tier: Option<SafetyTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_category: Option<AiCategory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAssetAuditReport {
    pub protected_bytes: u64,
    pub cleanable_bytes: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub safe_cache_bytes: u64,
    #[serde(default)]
    pub review_slim_bytes: u64,
    pub items: Vec<AiAssetEntry>,
    #[serde(default)]
    pub profiles: Vec<AiAppProfile>,
}

pub fn is_forbidden_asset_path(path: &Path) -> bool {
    protection::builtin_matches(path, &protection::current_home())
}

pub fn is_user_protected_path(path: &Path, custom_protected: &[String]) -> bool {
    protection::custom_matches(path, custom_protected)
}

fn path_key(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

/// 专用规则优先。按不区分大小写（APFS 语义）去重，通用规则不再把子项的父目录整包列入。
fn push_candidate(jobs: &mut Vec<CleanJob>, seen: &mut HashSet<PathBuf>, job: CleanJob) {
    let key = path_key(&job.path);
    if seen.contains(&key)
        || seen
            .iter()
            .any(|q| q.starts_with(&key) || key.starts_with(q))
    {
        return;
    }
    seen.insert(key);
    jobs.push(job);
}

/// 全核并行扫描白名单候选（兼容无自定义保护路径签名）
pub fn scan_clean_candidates(home_root: &Path, cancelled: &Arc<AtomicBool>) -> Vec<PlanItem> {
    scan_clean_candidates_with_protected(home_root, &[], cancelled)
}

/// 全核并行扫描白名单候选（AI 生态单一事实源 + 启发式兜底 + 开发/系统基础规则 + 自定义保护路径）
pub fn scan_clean_candidates_with_protected(
    home_root: &Path,
    custom_protected: &[String],
    cancelled: &Arc<AtomicBool>,
) -> Vec<PlanItem> {
    let mut seen = HashSet::<PathBuf>::new();
    let mut jobs: Vec<CleanJob> = Vec::new();

    // 1. 全量 AI 生态声明式规则（来自 ai-ecosystem.json，仅收集非红区规则）
    for app in ai_ecosystem_apps() {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        for rule in &app.rules {
            if rule.tier.is_protected() {
                continue;
            }
            let target = home_root.join(&rule.rel_path);
            let Ok(meta) = fs::symlink_metadata(&target) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let meta_val = json!({
                "ruleId": rule.rule_id,
                "appId": app.app_id,
                "safetyTier": rule.tier,
                "aiCategory": app.category,
                "plainHint": rule.plain_hint,
            });
            if rule.whole_dir {
                if protection::reason(&target, home_root, custom_protected).is_none() {
                    push_candidate(
                        &mut jobs,
                        &mut seen,
                        CleanJob {
                            path: target,
                            full_title: rule.title.clone(),
                            rule_id: rule.rule_id.clone(),
                            group: "智能体开发缓存",
                            category: app.category.label(),
                            reason: rule.plain_hint.clone(),
                            default_selected: rule.tier.default_selected(),
                            metadata: meta_val,
                        },
                    );
                }
            } else if let Ok(rd) = fs::read_dir(&target) {
                for entry in rd.flatten() {
                    let child = entry.path();
                    if protection::reason(&child, home_root, custom_protected).is_some() {
                        continue;
                    }
                    if fs::symlink_metadata(&child)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(true)
                    {
                        continue;
                    }
                    let name = child
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    push_candidate(
                        &mut jobs,
                        &mut seen,
                        CleanJob {
                            path: child,
                            full_title: format!("{} · {name}", rule.title),
                            rule_id: rule.rule_id.clone(),
                            group: "智能体开发缓存",
                            category: app.category.label(),
                            reason: rule.plain_hint.clone(),
                            default_selected: rule.tier.default_selected(),
                            metadata: meta_val.clone(),
                        },
                    );
                }
            }
        }
    }

    // 2. 未知 AI 桌面端启发式安全缓存兜底
    if !cancelled.load(Ordering::SeqCst) {
        for cand in discover_heuristic_ai_caches(home_root) {
            if protection::reason(&cand.path, home_root, custom_protected).is_some() {
                continue;
            }
            let meta_val = json!({
                "ruleId": cand.rule_id,
                "appId": cand.app_id,
                "safetyTier": SafetyTier::SafeCache,
                "aiCategory": AiCategory::VendorDesktop,
                "plainHint": cand.plain_hint,
                "heuristic": true,
            });
            push_candidate(
                &mut jobs,
                &mut seen,
                CleanJob {
                    path: cand.path,
                    full_title: cand.cache_label,
                    rule_id: cand.rule_id,
                    group: "智能体开发缓存",
                    category: AiCategory::VendorDesktop.label(),
                    reason: cand.plain_hint.into(),
                    default_selected: true,
                    metadata: meta_val,
                },
            );
        }
    }

    // 3. 开发者工具与系统基础缓存
    for &(id, group, cat, title, rel, whole, def_sel, reason) in DEV_AND_SYSTEM_RULES {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        let target = home_root.join(rel);
        let Ok(meta) = fs::symlink_metadata(&target) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }

        if whole {
            if protection::reason(&target, home_root, custom_protected).is_none() {
                push_candidate(
                    &mut jobs,
                    &mut seen,
                    CleanJob {
                        path: target,
                        full_title: title.into(),
                        rule_id: id.into(),
                        group,
                        category: cat,
                        reason: reason.into(),
                        default_selected: def_sel,
                        metadata: json!({ "ruleId": id }),
                    },
                );
            }
        } else if let Ok(rd) = fs::read_dir(&target) {
            for entry in rd.flatten() {
                let child = entry.path();
                if protection::reason(&child, home_root, custom_protected).is_some() {
                    continue;
                }
                if fs::symlink_metadata(&child)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(true)
                {
                    continue;
                }
                let name = child
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if id == "user-caches" && name.starts_with("com.apple.") {
                    continue;
                }
                // 专用规则命中 Chrome 时保留 Google 目录的其他同级缓存，避免父级吞掉例外。
                let child_key = path_key(&child);
                if id == "user-caches"
                    && child.is_dir()
                    && seen
                        .iter()
                        .any(|q| q != &child_key && q.starts_with(&child_key))
                {
                    if let Ok(children) = fs::read_dir(&child) {
                        for next in children.flatten() {
                            let part = next.path();
                            if protection::reason(&part, home_root, custom_protected).is_some() {
                                continue;
                            }
                            if fs::symlink_metadata(&part)
                                .map(|m| m.file_type().is_symlink())
                                .unwrap_or(true)
                            {
                                continue;
                            }
                            let label =
                                format!("{title} · {name}/{}", next.file_name().to_string_lossy());
                            push_candidate(
                                &mut jobs,
                                &mut seen,
                                CleanJob {
                                    path: part,
                                    full_title: label,
                                    rule_id: id.into(),
                                    group,
                                    category: cat,
                                    reason: reason.into(),
                                    default_selected: def_sel,
                                    metadata: json!({ "ruleId": id }),
                                },
                            );
                        }
                    }
                    continue;
                }
                push_candidate(
                    &mut jobs,
                    &mut seen,
                    CleanJob {
                        path: child,
                        full_title: format!("{title} · {name}"),
                        rule_id: id.into(),
                        group,
                        category: cat,
                        reason: reason.into(),
                        default_selected: def_sel,
                        metadata: json!({ "ruleId": id }),
                    },
                );
            }
        }
    }

    let items = Mutex::new(Vec::with_capacity(jobs.len()));
    jobs.into_par_iter().for_each(|job| {
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        let Ok(bytes) =
            protection::cleanable_bytes(&job.path, home_root, custom_protected, cancelled)
        else {
            return;
        };
        if bytes == 0 {
            return;
        }
        if let Ok(snap) = capture_snapshot(&job.path) {
            items.lock().unwrap().push(PlanItem {
                id: format!("clean-{}-{}", job.rule_id, snap.ino),
                title: job.full_title,
                category: job.category.into(),
                group: Some(job.group.into()),
                path: Some(job.path.to_string_lossy().into_owned()),
                bytes,
                protected: false,
                selected_by_default: job.default_selected,
                requires_admin: false,
                reason: Some(job.reason),
                snapshot: Some(snap),
                metadata: job.metadata,
            });
        }
    });

    let mut out = items.into_inner().unwrap();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    out
}

/// AI 生态全景只读体检：按应用聚合 🟢放心清 / 🟡可瘦身 / 🔴已锁定，并向后兼容 `items` 列表
pub fn audit_ai_assets(home_root: &Path, cancelled: &Arc<AtomicBool>) -> AiAssetAuditReport {
    audit_ai_assets_with_protected(home_root, &[], cancelled)
}

pub fn audit_ai_assets_with_protected(
    home_root: &Path,
    custom_protected: &[String],
    cancelled: &Arc<AtomicBool>,
) -> AiAssetAuditReport {
    struct MeasuredRule {
        app_id: String,
        display_name: String,
        vendor: String,
        ai_category: AiCategory,
        icon_symbol: String,
        is_heuristic: bool,
        entry: AiAssetEntry,
        tier: SafetyTier,
    }

    let static_tasks: Vec<_> = ai_ecosystem_apps()
        .iter()
        .flat_map(|app| app.rules.iter().map(move |rule| (app, rule)))
        .collect();

    let mut measured: Vec<MeasuredRule> = static_tasks
        .par_iter()
        .flat_map_iter(|&(app, rule)| -> Vec<MeasuredRule> {
            if cancelled.load(Ordering::Relaxed) {
                return Vec::new();
            }
            let p = home_root.join(&rule.rel_path);
            if protection::no_scan(&p)
                || talos_security::fs_guard::canonical_no_symlink(p.to_str().unwrap_or("")).is_err()
            {
                return Vec::new();
            }
            let mk_rule = |id: String,
                           name: String,
                           bytes: u64,
                           protected: bool,
                           tier: SafetyTier,
                           cat: String,
                           note: String| MeasuredRule {
                app_id: app.app_id.clone(),
                display_name: app.display_name.clone(),
                vendor: app.vendor.clone(),
                ai_category: app.category,
                icon_symbol: app.icon_symbol.clone(),
                is_heuristic: false,
                tier,
                entry: AiAssetEntry {
                    id,
                    name,
                    category: cat,
                    path: p.to_string_lossy().into_owned(),
                    bytes,
                    protected,
                    note,
                    app_id: Some(app.app_id.clone()),
                    safety_tier: Some(tier),
                    ai_category: Some(app.category),
                },
            };
            // 与 clean-plan 共用同一展开口径：whole_dir=false 时逐子项核定，避免单个受保护子项掩盖可清理缓存。
            if !rule.tier.is_protected() && !rule.whole_dir {
                let Ok(rd) = fs::read_dir(&p) else {
                    return Vec::new();
                };
                let mut cleanable_bytes = 0u64;
                let mut protected_bytes = 0u64;
                let mut last_reason: Option<String> = None;
                for entry in rd.flatten() {
                    if cancelled.load(Ordering::Relaxed) {
                        return Vec::new();
                    }
                    let child = entry.path();
                    if protection::no_scan(&child) {
                        continue;
                    }
                    if fs::symlink_metadata(&child)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(true)
                    {
                        continue;
                    }
                    match protection::cleanable_bytes(
                        &child,
                        home_root,
                        custom_protected,
                        cancelled,
                    ) {
                        Ok(b) => cleanable_bytes = cleanable_bytes.saturating_add(b),
                        Err(reason) => {
                            protected_bytes =
                                protected_bytes.saturating_add(measure_bytes(&child, cancelled));
                            last_reason.get_or_insert(reason);
                        }
                    }
                }
                let mut out = Vec::new();
                if cleanable_bytes > 0 {
                    out.push(mk_rule(
                        rule.rule_id.clone(),
                        rule.title.clone(),
                        cleanable_bytes,
                        false,
                        rule.tier,
                        rule.legacy_category.clone(),
                        rule.plain_hint.clone(),
                    ));
                }
                if protected_bytes > 0 {
                    let pid = if cleanable_bytes > 0 {
                        format!("{}-protected", rule.rule_id)
                    } else {
                        rule.rule_id.clone()
                    };
                    let pname = if cleanable_bytes > 0 {
                        format!("{}（受保护子项）", rule.title)
                    } else {
                        rule.title.clone()
                    };
                    out.push(mk_rule(
                        pid,
                        pname,
                        protected_bytes,
                        true,
                        SafetyTier::ProtectedAsset,
                        "受保护目录".into(),
                        last_reason.unwrap_or_else(|| rule.plain_hint.clone()),
                    ));
                }
                return out;
            }
            let (bytes, extra) = if rule.tier.is_protected() {
                (measure_bytes(&p, cancelled), None)
            } else {
                match protection::cleanable_bytes(&p, home_root, custom_protected, cancelled) {
                    Ok(bytes) => (bytes, None),
                    Err(reason) => (measure_bytes(&p, cancelled), Some(reason)),
                }
            };
            if bytes == 0 {
                return Vec::new();
            }
            let effective_protected = rule.tier.is_protected() || extra.is_some();
            let effective_tier = if effective_protected {
                SafetyTier::ProtectedAsset
            } else {
                rule.tier
            };
            vec![mk_rule(
                rule.rule_id.clone(),
                rule.title.clone(),
                bytes,
                effective_protected,
                effective_tier,
                if extra.is_some() {
                    "受保护目录".into()
                } else {
                    rule.legacy_category.clone()
                },
                extra.unwrap_or_else(|| rule.plain_hint.clone()),
            )]
        })
        .collect();

    // 合并启发式发现的未知 AI 桌面端安全缓存
    let heuristics = discover_heuristic_ai_caches(home_root);
    let heuristic_measured: Vec<MeasuredRule> = heuristics
        .into_par_iter()
        .filter_map(|cand| {
            if cancelled.load(Ordering::Relaxed) {
                return None;
            }
            if protection::no_scan(&cand.path)
                || talos_security::fs_guard::canonical_no_symlink(cand.path.to_str()?).is_err()
            {
                return None;
            }
            let (bytes, extra) = match protection::cleanable_bytes(
                &cand.path,
                home_root,
                custom_protected,
                cancelled,
            ) {
                Ok(b) => (b, None),
                Err(reason) => (measure_bytes(&cand.path, cancelled), Some(reason)),
            };
            if bytes == 0 {
                return None;
            }
            let protected = extra.is_some();
            let tier = if protected {
                SafetyTier::ProtectedAsset
            } else {
                SafetyTier::SafeCache
            };
            Some(MeasuredRule {
                app_id: cand.app_id.clone(),
                display_name: cand.display_name,
                vendor: "自动识别 AI 应用".into(),
                ai_category: AiCategory::VendorDesktop,
                icon_symbol: "sparkles".into(),
                is_heuristic: true,
                tier,
                entry: AiAssetEntry {
                    id: cand.rule_id,
                    name: cand.cache_label,
                    category: if protected {
                        "受保护目录".into()
                    } else {
                        "可清理 AI 缓存".into()
                    },
                    path: cand.path.to_string_lossy().into_owned(),
                    bytes,
                    protected,
                    note: extra.unwrap_or_else(|| cand.plain_hint.into()),
                    app_id: Some(cand.app_id),
                    safety_tier: Some(tier),
                    ai_category: Some(AiCategory::VendorDesktop),
                },
            })
        })
        .collect();

    measured.extend(heuristic_measured);

    // 若保护目录规则与其子目录规则同时命中（如 `.codex` 与 `.codex/log`），
    // 从父级保护项扣除最大直接子规则字节数，避免同一字节被父子两项重复计入总量。
    let keys: Vec<PathBuf> = measured
        .iter()
        .map(|m| path_key(Path::new(&m.entry.path)))
        .collect();
    let raw_bytes: Vec<u64> = measured.iter().map(|m| m.entry.bytes).collect();
    let deductions: Vec<u64> = (0..measured.len())
        .map(|i| {
            if !measured[i].entry.protected {
                return 0;
            }
            let parent_key = &keys[i];
            let desc: Vec<usize> = (0..measured.len())
                .filter(|&j| j != i && keys[j] != *parent_key && keys[j].starts_with(parent_key))
                .collect();
            desc.iter()
                .copied()
                .filter(|&j| {
                    !desc
                        .iter()
                        .any(|&k| k != j && keys[j] != keys[k] && keys[j].starts_with(&keys[k]))
                })
                .map(|j| raw_bytes[j])
                .sum()
        })
        .collect();
    for (m, deduct) in measured.iter_mut().zip(deductions) {
        if deduct > 0 {
            m.entry.bytes = m.entry.bytes.saturating_sub(deduct);
        }
    }
    measured.retain(|m| m.entry.bytes > 0);

    // 按应用 ID 聚合为 DDD 聚合根 AiAppProfile
    let mut profile_map: HashMap<String, AiAppProfile> = HashMap::new();
    let mut items: Vec<AiAssetEntry> = Vec::with_capacity(measured.len());

    for m in measured {
        let storage_item = AiStorageItem {
            id: m.entry.id.clone(),
            rule_id: m.entry.id.clone(),
            title: m.entry.name.clone(),
            plain_hint: m.entry.note.clone(),
            path: m.entry.path.clone(),
            bytes: m.entry.bytes,
            tier: m.tier,
            protected: m.entry.protected,
        };
        let profile = profile_map
            .entry(m.app_id.clone())
            .or_insert_with(|| AiAppProfile {
                id: m.app_id,
                display_name: m.display_name,
                vendor: m.vendor,
                category: m.ai_category,
                icon_symbol: m.icon_symbol,
                is_heuristic: m.is_heuristic,
                safe_cache_bytes: 0,
                review_slim_bytes: 0,
                protected_bytes: 0,
                total_bytes: 0,
                items: Vec::new(),
            });
        match m.tier {
            SafetyTier::SafeCache => profile.safe_cache_bytes += storage_item.bytes,
            SafetyTier::ReviewSlim => profile.review_slim_bytes += storage_item.bytes,
            SafetyTier::ProtectedAsset => profile.protected_bytes += storage_item.bytes,
        }
        profile.total_bytes += storage_item.bytes;
        profile.items.push(storage_item);
        items.push(m.entry);
    }

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let mut profiles: Vec<AiAppProfile> = profile_map.into_values().collect();
    for p in &mut profiles {
        p.items
            .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    }
    profiles.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    let protected_bytes = items.iter().filter(|i| i.protected).map(|i| i.bytes).sum();
    let safe_cache_bytes = items
        .iter()
        .filter(|i| !i.protected && i.safety_tier == Some(SafetyTier::SafeCache))
        .map(|i| i.bytes)
        .sum();
    let review_slim_bytes = items
        .iter()
        .filter(|i| !i.protected && i.safety_tier == Some(SafetyTier::ReviewSlim))
        .map(|i| i.bytes)
        .sum();
    let cleanable_bytes = safe_cache_bytes + review_slim_bytes;

    AiAssetAuditReport {
        protected_bytes,
        cleanable_bytes,
        total_bytes: protected_bytes + cleanable_bytes,
        safe_cache_bytes,
        review_slim_bytes,
        items,
        profiles,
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
        return mk(ItemStatus::Failed, 0, "缺少目标路径。".into());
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
    if let Some(why) = protection::tree_reason(
        path,
        &protection::current_home(),
        custom_protected,
        &AtomicBool::new(false),
    ) {
        return mk(ItemStatus::Skipped, 0, why);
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
        Ok(()) => mk(
            ItemStatus::Success,
            item.bytes,
            "已移入废纸篓（可在 Finder 恢复）。".into(),
        ),
        Err(e) => mk(ItemStatus::Failed, 0, format!("移入废纸篓失败：{e}")),
    }
}

/// 在 macOS 上使用原生 `NSFileManager` 移入废纸篓，不经过 Finder AppleScript，避免触发访达权限阻断弹窗。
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

fn measure_bytes(path: &Path, cancelled: &Arc<AtomicBool>) -> u64 {
    let mut seen = HashSet::new();
    WalkDir::new(path)
        .skip_hidden(false)
        .follow_links(false)
        .process_read_dir(|_, _, _, children| {
            children.retain(|e| {
                e.as_ref()
                    .map_or(true, |v| !protection::no_scan_name(&v.file_name))
            })
        })
        .parallelism(jwalk::Parallelism::Serial)
        .into_iter()
        .take_while(|_| !cancelled.load(Ordering::Relaxed))
        .filter_map(|e| {
            let entry = e.ok()?;
            let m = entry.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) {
                return None;
            }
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
        assert!(is_forbidden_asset_path(Path::new(
            "/sandbox/.gemini/antigravity/brain/conv-1"
        )));
        assert!(is_forbidden_asset_path(Path::new(
            "/sandbox/.local/share/noos/notes"
        )));
        assert!(is_forbidden_asset_path(Path::new(
            "/sandbox/.ollama/models/blobs/sha256-1"
        )));
        assert!(is_forbidden_asset_path(Path::new(
            "/sandbox/models/llama.gguf"
        )));
        assert!(is_forbidden_asset_path(Path::new("/sandbox/project/.env")));
        assert!(!is_forbidden_asset_path(Path::new(
            "/sandbox/Library/Application Support/Cursor/Cache"
        )));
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
        assert!(
            items
                .iter()
                .any(|i| i.group.as_deref() == Some("智能体开发缓存"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.group.as_deref() == Some("开发者工具缓存"))
        );
        assert!(
            !items
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("noos"))
        );

        let trash_dir = tempdir().unwrap();
        let target = items.iter().find(|i| i.title.contains("Cursor")).unwrap();
        assert_eq!(
            execute_clean_item(target, Some(trash_dir.path())).status,
            ItemStatus::Success
        );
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
        let items = scan_clean_candidates_with_protected(
            home.path(),
            &protected,
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(!items.iter().any(|i| i.title.contains("uv")));
        assert!(items.iter().any(|i| i.title.contains("Ollama")));

        let audit = audit_ai_assets(home.path(), &Arc::new(AtomicBool::new(false)));
        assert!(audit.protected_bytes >= 8192);
        assert!(audit.cleanable_bytes >= 2048);
        assert!(
            audit
                .items
                .iter()
                .any(|i| i.id == "ollama-models" && i.protected)
        );
        assert!(
            audit
                .items
                .iter()
                .any(|i| i.id == "ollama-logs" && !i.protected)
        );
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
            id: "t1".into(),
            title: "case".into(),
            category: "c".into(),
            group: None,
            path: Some(file.to_string_lossy().into_owned()),
            bytes: 6,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: Some(snap),
            metadata: json!({}),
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
            id: "t3".into(),
            title: "link".into(),
            category: "c".into(),
            group: None,
            path: Some(link.to_string_lossy().into_owned()),
            bytes: 6,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: Some(link_snap),
            metadata: json!({}),
        };
        let r3 = execute_clean_item_with_protected(&item_link, None, &[]);
        assert_eq!(r3.status, ItemStatus::Skipped);
        assert!(link.symlink_metadata().is_ok());
    }

    #[test]
    fn clean_plan_has_no_overlapping_paths_and_preserves_siblings() {
        let h = tempdir().unwrap();
        let c = h.path().join("Library/Caches");
        for name in [
            "Google/Chrome",
            "Google/Separate",
            "ms-playwright/Webkit",
            "ms-playwright/Chromium",
        ] {
            let d = c.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("data.bin"), vec![1; 4096]).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let plan = scan_clean_candidates(h.path(), &cancel);
        assert_eq!(plan.len(), 4);
        for (i, left) in plan.iter().enumerate() {
            let path = Path::new(left.path.as_deref().unwrap());
            assert!(
                plan.iter()
                    .enumerate()
                    .all(|(j, right)| i == j || !path.starts_with(right.path.as_deref().unwrap()))
            );
        }
        let protected = [c.join("Google/Chrome").to_string_lossy().into_owned()];
        let second = scan_clean_candidates_with_protected(h.path(), &protected, &cancel);
        assert!(
            !second
                .iter()
                .any(|i| i.path.as_deref().unwrap().contains("Google/Chrome"))
        );
        assert!(
            !second
                .iter()
                .any(|i| Path::new(i.path.as_deref().unwrap()) == c.join("Google"))
        );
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
        let it = &plan[0];
        assert_eq!(
            execute_clean_item_with_protected(it, Some(trash.path()), &custom).status,
            ItemStatus::Skipped
        );
        fs::write(dir.join("build.db"), b"fixture").unwrap();
        assert!(scan_clean_candidates(h.path(), &cancel).is_empty());
        assert_eq!(
            execute_clean_item(it, Some(trash.path())).status,
            ItemStatus::Skipped
        );
        assert!(dir.join("blob").exists());
    }

    #[test]
    fn custom_ai_protection_and_checkpoint_are_reflected_in_audit() {
        let h = tempdir().unwrap();
        let cursor = h.path().join("Library/Application Support/Cursor");
        for name in ["snapshots", "Cache"] {
            let folder = cursor.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("data.bin"), vec![3; 4096]).unwrap();
        }
        let report = audit_ai_assets_with_protected(
            h.path(),
            &[cursor.join("Cache/data.bin").to_string_lossy().into_owned()],
            &Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.cleanable_bytes, 0);
        assert!(report.items.iter().all(|r| r.protected));
    }

    #[test]
    fn ecosystem_profiles_aggregate_multi_vendor_and_heuristic_safely() {
        let h = tempdir().unwrap();
        let doubao_cache = h.path().join("Library/Application Support/Doubao/Cache");
        let workbuddy_cache = h.path().join("Library/Application Support/WorkBuddy/Cache");
        let unknown_ai_cache = h.path().join("Library/Application Support/MyNext-AI/Cache");
        let unknown_ai_db = h
            .path()
            .join("Library/Application Support/MyNext-AI/Local Storage");
        let ollama_models = h.path().join(".ollama/models");
        for d in [
            &doubao_cache,
            &workbuddy_cache,
            &unknown_ai_cache,
            &unknown_ai_db,
            &ollama_models,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(doubao_cache.join("a.bin"), vec![1u8; 4096]).unwrap();
        fs::write(workbuddy_cache.join("b.bin"), vec![2u8; 4096]).unwrap();
        fs::write(unknown_ai_cache.join("c.bin"), vec![3u8; 4096]).unwrap();
        fs::write(unknown_ai_db.join("chat.sqlite"), vec![4u8; 4096]).unwrap();
        fs::write(ollama_models.join("qwen.gguf"), vec![5u8; 8192]).unwrap();

        let report = audit_ai_assets(h.path(), &Arc::new(AtomicBool::new(false)));
        assert!(
            report
                .profiles
                .iter()
                .any(|p| p.id == "doubao" && p.safe_cache_bytes >= 4096)
        );
        assert!(
            report
                .profiles
                .iter()
                .any(|p| p.id == "workbuddy" && p.safe_cache_bytes >= 4096)
        );
        assert!(report.profiles.iter().any(|p| p.id == "heuristic-mynext-ai"
            && p.is_heuristic
            && p.safe_cache_bytes >= 4096));
        assert!(
            report
                .profiles
                .iter()
                .any(|p| p.id == "ollama" && p.protected_bytes >= 8192 && p.safe_cache_bytes == 0)
        );
        assert!(
            !report
                .items
                .iter()
                .any(|i| i.path.contains("Local Storage"))
        );

        let clean = scan_clean_candidates(h.path(), &Arc::new(AtomicBool::new(false)));
        assert!(
            clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("Doubao/Cache"))
        );
        assert!(
            clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("WorkBuddy/Cache"))
        );
        assert!(
            clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("MyNext-AI/Cache"))
        );
        assert!(
            !clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("Local Storage"))
        );
    }

    #[test]
    fn whole_dir_false_matches_between_clean_plan_and_ai_audit() {
        let h = tempdir().unwrap();
        let logs = h.path().join("Library/Application Support/Doubao/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("safe_child.bin"), vec![1u8; 8192]).unwrap();
        let mut sqlite = b"SQLite format 3\0".to_vec();
        sqlite.extend(vec![2u8; 4096]);
        fs::write(logs.join("protected.db"), sqlite).unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let clean = scan_clean_candidates(h.path(), &cancel);
        let clean_doubao: u64 = clean
            .iter()
            .filter(|i| i.metadata["ruleId"] == "ai-doubao-logs" && !i.protected)
            .map(|i| i.bytes)
            .sum();

        let audit = audit_ai_assets(h.path(), &cancel);
        let audit_clean = audit
            .items
            .iter()
            .filter(|i| i.id == "ai-doubao-logs" && !i.protected)
            .map(|i| i.bytes)
            .sum::<u64>();
        let audit_prot = audit
            .items
            .iter()
            .filter(|i| i.id == "ai-doubao-logs-protected" && i.protected)
            .map(|i| i.bytes)
            .sum::<u64>();

        assert!(clean_doubao > 0);
        assert_eq!(clean_doubao, audit_clean);
        assert!(audit_prot > 0);
    }

    #[test]
    fn gemini_and_qwen_tmp_rules_are_review_slim_and_protect_chat_assets() {
        let h = tempdir().unwrap();
        let g_safe = h.path().join(".gemini/tmp/safe-only");
        let g_logs = h.path().join(".gemini/tmp/with-logs");
        let q_ckpt = h.path().join(".qwen/tmp/with-ckpt");
        let g_chats = h.path().join(".gemini/tmp/with-chats/chats");
        for d in [&g_safe, &g_logs, &q_ckpt, &g_chats] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(g_safe.join("scratch.bin"), vec![1u8; 4096]).unwrap();
        fs::write(g_logs.join("logs.json"), b"[]").unwrap();
        fs::write(q_ckpt.join("checkpoint-save1.json"), b"{}").unwrap();
        fs::write(g_chats.join("chat.json"), b"{}").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let clean = scan_clean_candidates(h.path(), &cancel);
        let safe_item = clean
            .iter()
            .find(|i| i.path.as_deref().unwrap_or("").ends_with("safe-only"));
        assert!(safe_item.is_some());
        assert!(!safe_item.unwrap().selected_by_default);
        assert!(
            !clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("with-logs"))
        );
        assert!(
            !clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("with-ckpt"))
        );
        assert!(
            !clean
                .iter()
                .any(|i| i.path.as_deref().unwrap_or("").contains("with-chats"))
        );
    }

    #[test]
    fn audit_ai_assets_deducts_nested_child_rules_without_double_counting() {
        let h = tempdir().unwrap();
        let codex_log = h.path().join(".codex/log");
        let codex_sessions = h.path().join(".codex/sessions");
        fs::create_dir_all(&codex_log).unwrap();
        fs::create_dir_all(&codex_sessions).unwrap();
        fs::write(codex_log.join("run.log"), vec![1u8; 8192]).unwrap();
        fs::write(codex_sessions.join("s.jsonl"), vec![2u8; 16384]).unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let whole_codex = measure_bytes(&h.path().join(".codex"), &cancel);
        let audit = audit_ai_assets(h.path(), &cancel);
        let log_entry = audit
            .items
            .iter()
            .find(|i| i.id == "agent-codex-logs")
            .expect("expected .codex/log safeCache entry");
        let home_entry = audit
            .items
            .iter()
            .find(|i| i.id == "codex-home")
            .expect("expected .codex protectedAsset entry");
        assert!(!log_entry.protected && log_entry.bytes > 0);
        assert!(home_entry.protected && home_entry.bytes > 0);
        assert_eq!(
            log_entry.bytes + home_entry.bytes,
            whole_codex,
            "parent .codex must deduct child .codex/log to prevent double counting"
        );
    }

    #[test]
    fn push_candidate_deduplicates_case_insensitively() {
        let mut jobs = Vec::new();
        let mut seen = HashSet::new();
        let mk = |p: &str| CleanJob {
            path: PathBuf::from(p),
            full_title: "t".into(),
            rule_id: "r".into(),
            group: "g",
            category: "c",
            reason: "reason".into(),
            default_selected: false,
            metadata: json!({}),
        };
        push_candidate(&mut jobs, &mut seen, mk("/tmp/Library/Caches/Yarn"));
        push_candidate(&mut jobs, &mut seen, mk("/tmp/Library/Caches/yarn"));
        push_candidate(&mut jobs, &mut seen, mk("/tmp/library/caches/yarn/sub"));
        push_candidate(&mut jobs, &mut seen, mk("/tmp/library/caches"));
        assert_eq!(jobs.len(), 1);
    }
}
