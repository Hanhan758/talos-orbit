//! 全量 AI 生态声明式规则引擎（JSON 单一事实源 + 编译期内嵌）+ 未知 AI 桌面端启发式兜底发现器。
//!
//! 规则数据位于 `data/ai-ecosystem.json`，通过 `include_str!` 零成本编入单二进制；
//! 同时驱动「AI 生态体检（audit）」与「缓存清理（clean）」，消除双表漂移。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const AI_ECOSYSTEM_JSON: &str = include_str!("../data/ai-ecosystem.json");

/// AI 生态六大品类（面向小白的直观分组）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiCategory {
    VendorDesktop,
    AiIde,
    CliAgent,
    LocalHarness,
    LocalModel,
    HiddenRuntime,
}

impl AiCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::VendorDesktop => "模型厂商桌面端",
            Self::AiIde => "AI 编程 IDE",
            Self::CliAgent => "终端智能体",
            Self::LocalHarness => "本地 Harness 与 Agent",
            Self::LocalModel => "本地模型与多模态",
            Self::HiddenRuntime => "AI 隐形运行时",
        }
    }
}

/// 三色安全分级（从 Rust 领域层直穿 Swift UI）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SafetyTier {
    /// 放心清：渲染/编译/运行日志缓存，删除后重启自动恢复，不影响记忆与配置
    SafeCache,
    /// 可瘦身：浏览器内核/超大临时缓存，删除后可重装或按需重建，默认不强选
    ReviewSlim,
    /// 已锁定：会话记忆、模型权重、知识库、凭据与规则配置，严禁自动清理
    ProtectedAsset,
}

impl SafetyTier {
    pub const fn is_protected(self) -> bool {
        matches!(self, Self::ProtectedAsset)
    }

    pub const fn default_selected(self) -> bool {
        matches!(self, Self::SafeCache)
    }
}

/// 单条 AI 路径规则（从 `ai-ecosystem.json` 加载）
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPathRule {
    pub rule_id: String,
    pub rel_path: String,
    pub whole_dir: bool,
    pub tier: SafetyTier,
    pub legacy_category: String,
    pub title: String,
    pub plain_hint: String,
}

/// 单个 AI 应用 / 工具的声明式档案
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAppSpec {
    pub app_id: String,
    pub display_name: String,
    pub vendor: String,
    pub category: AiCategory,
    pub icon_symbol: String,
    #[serde(default)]
    pub known_support_dirs: Vec<String>,
    pub rules: Vec<AiPathRule>,
}

/// 聚合根（序列化的单张 AI 应用卡片）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAppProfile {
    pub id: String,
    pub display_name: String,
    pub vendor: String,
    pub category: AiCategory,
    pub icon_symbol: String,
    pub is_heuristic: bool,
    pub safe_cache_bytes: u64,
    pub review_slim_bytes: u64,
    pub protected_bytes: u64,
    pub total_bytes: u64,
    pub items: Vec<AiStorageItem>,
}

/// 聚合内的单条存储明细
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStorageItem {
    pub id: String,
    pub rule_id: String,
    pub title: String,
    pub plain_hint: String,
    pub path: String,
    pub bytes: u64,
    pub tier: SafetyTier,
    pub protected: bool,
}

/// 启发式发现的未知 AI 缓存候选
#[derive(Debug, Clone)]
pub struct HeuristicCacheCandidate {
    pub app_id: String,
    pub display_name: String,
    pub cache_label: String,
    pub rule_id: String,
    pub path: PathBuf,
    pub plain_hint: &'static str,
}

/// 单一事实源加载器：首次访问反序列化内嵌 JSON 并常驻内存缓存
pub fn ai_ecosystem_apps() -> &'static [AiAppSpec] {
    static REGISTRY: OnceLock<Vec<AiAppSpec>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        serde_json::from_str(AI_ECOSYSTEM_JSON)
            .expect("built-in data/ai-ecosystem.json must be valid JSON")
    })
}

/// 启发式兜底：仅识别已知 AI 关键词命名的未知桌面端应用中的标准可重建缓存子目录。
/// 严禁触碰同目录下的任何数据库、配置、存储或记忆目录。
const HEURISTIC_AI_KEYWORDS: &[&str] = &[
    "ai",
    "gpt",
    "claude",
    "gemini",
    "llm",
    "agent",
    "copilot",
    "bot",
    "deepseek",
    "qwen",
    "doubao",
    "kimi",
    "coze",
    "dify",
    "claw",
    "buddy",
    "jan",
    "poe",
    "perplexity",
    "monica",
    "ima",
    "manus",
    "flowith",
];

const SAFE_ELECTRON_CACHE_SUBDIRS: &[(&str, &str)] = &[
    ("Cache", "界面加速缓存"),
    ("Code Cache", "脚本编译缓存"),
    ("GPUCache", "图形渲染缓存"),
    ("DawnGraphiteCache", "图形着色器缓存"),
    ("DawnWebGPUCache", "WebGPU 渲染缓存"),
    ("Crashpad", "崩溃转储临时文件"),
    ("logs", "运行诊断日志"),
];

pub fn discover_heuristic_ai_caches(home_root: &Path) -> Vec<HeuristicCacheCandidate> {
    let support = home_root.join("Library/Application Support");
    let Ok(rd) = fs::read_dir(&support) else {
        return Vec::new();
    };

    let known: HashSet<&str> = ai_ecosystem_apps()
        .iter()
        .flat_map(|app| app.known_support_dirs.iter().map(String::as_str))
        .collect();

    let mut out = Vec::new();
    for entry in rd.flatten() {
        let dir = entry.path();
        if fs::symlink_metadata(&dir)
            .map(|m| !m.is_dir() || m.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        let Some(raw_name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let lower = raw_name.to_lowercase();
        if known.contains(lower.as_str())
            || lower.starts_with("com.apple.")
            || lower.contains("talos")
        {
            continue;
        }
        if !matches_ai_keyword(&lower) {
            continue;
        }
        let app_slug = slugify(&lower);
        for &(sub, label) in SAFE_ELECTRON_CACHE_SUBDIRS {
            let sub_path = dir.join(sub);
            if fs::symlink_metadata(&sub_path)
                .map(|m| m.is_dir() && !m.file_type().is_symlink())
                .unwrap_or(false)
            {
                out.push(HeuristicCacheCandidate {
                    app_id: format!("heuristic-{app_slug}"),
                    display_name: raw_name.clone(),
                    cache_label: format!("{raw_name} · {label}"),
                    rule_id: format!("heuristic-{app_slug}-{}", slugify(&sub.to_lowercase())),
                    path: sub_path,
                    plain_hint: "自动识别的 AI 客户端临时缓存，删后重开软件自动重建，不触碰数据与登录态。",
                });
            }
        }
    }
    out
}

fn matches_ai_keyword(lower_name: &str) -> bool {
    let tokens: Vec<&str> = lower_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    for &kw in HEURISTIC_AI_KEYWORDS {
        if kw.len() <= 3 {
            if tokens.contains(&kw) {
                return true;
            }
        } else if lower_name.contains(kw) {
            return true;
        }
    }
    false
}

fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn json_registry_loads_and_passes_strict_schema_invariants() {
        let apps = ai_ecosystem_apps();
        assert!(
            apps.len() >= 60,
            "expected >= 60 AI tools in registry, got {}",
            apps.len()
        );

        let mut app_ids = HashSet::new();
        let mut rule_ids = HashSet::new();
        for app in apps {
            assert!(
                !app.app_id.is_empty() && !app.display_name.is_empty() && !app.vendor.is_empty()
            );
            assert!(
                app_ids.insert(app.app_id.as_str()),
                "duplicate app_id: {}",
                app.app_id
            );
            assert!(!app.rules.is_empty(), "app {} has no rules", app.app_id);
            for rule in &app.rules {
                assert!(
                    rule_ids.insert(rule.rule_id.as_str()),
                    "duplicate rule_id: {}",
                    rule.rule_id
                );
                assert!(
                    !rule.rel_path.is_empty() && !rule.rel_path.starts_with('/'),
                    "rule {} must be relative",
                    rule.rule_id
                );
                assert!(
                    !rule.rel_path.contains(".."),
                    "rule {} must not escape home",
                    rule.rule_id
                );
                assert!(
                    !rule.title.is_empty() && !rule.plain_hint.is_empty(),
                    "rule {} missing user text",
                    rule.rule_id
                );
            }
        }
    }

    #[test]
    fn heuristic_matches_ai_apps_without_false_positives_on_regular_apps() {
        assert!(matches_ai_keyword("perplexity"));
        assert!(matches_ai_keyword("my-ai-studio"));
        assert!(matches_ai_keyword("monica-bot"));
        assert!(!matches_ai_keyword("mail"));
        assert!(!matches_ai_keyword("containers"));
        assert!(!matches_ai_keyword("safari"));
    }

    #[test]
    fn heuristic_only_collects_safe_cache_subdirs_and_skips_databases() {
        let home = tempdir().unwrap();
        let app = home.path().join("Library/Application Support/MyCustom-AI");
        fs::create_dir_all(app.join("Cache")).unwrap();
        fs::create_dir_all(app.join("Local Storage")).unwrap();
        fs::write(app.join("Cache/a.bin"), b"123").unwrap();
        fs::write(app.join("Local Storage/db.sqlite"), b"secret").unwrap();

        let found = discover_heuristic_ai_caches(home.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].path.ends_with("MyCustom-AI/Cache"));
    }
}
