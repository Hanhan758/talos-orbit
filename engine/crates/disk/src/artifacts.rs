//! 代码仓构建产物雷达（rayon 全核并行测体积 + 7 天活跃项目保护）

use rayon::prelude::*;
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use talos_protocol::PlanItem;
use talos_security::fs_guard::capture_snapshot;

const SEVEN_DAYS: Duration = Duration::from_secs(7 * 86400);
const RULES: &[(&str, &str, Option<&str>)] = &[
    ("target", "Rust target", Some("Cargo.toml")),
    (".build", "Swift .build", Some("Package.swift")),
    ("node_modules", "Node node_modules", Some("package.json")),
    (".venv", "Python .venv", None),
    ("venv", "Python venv", Some("pyproject.toml")),
    (".next", "Next.js .next", Some("package.json")),
    (".gradle", "Gradle 缓存", None),
];

pub fn scan_build_artifacts(home_root: &Path, custom_roots: &[String], cancelled: &Arc<AtomicBool>) -> Vec<PlanItem> {
    let roots: Vec<PathBuf> = if !custom_roots.is_empty() {
        custom_roots.iter().map(PathBuf::from).filter(|p| p.is_dir()).collect()
    } else {
        ["Documents", "Projects", "Developer", "Workspace", "Code", "Sites"]
            .iter().map(|s| home_root.join(s)).filter(|p| p.is_dir()).collect()
    };

    let mut candidates: Vec<(PathBuf, PathBuf, &'static str, &'static str)> = Vec::new();
    let mut visited = HashSet::new();
    for root in roots {
        collect_candidates(&root, 0, 7, &mut visited, &mut candidates, cancelled);
    }

    let cutoff = SystemTime::now().checked_sub(SEVEN_DAYS).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut items: Vec<PlanItem> = candidates.into_par_iter().filter_map(|(dir, path, dir_name, label)| {
        if cancelled.load(Ordering::Relaxed) { return None; }
        let bytes: u64 = jwalk::WalkDir::new(&path).skip_hidden(false).follow_links(false)
            .parallelism(jwalk::Parallelism::Serial)
            .into_iter().take_while(|_| !cancelled.load(Ordering::Relaxed))
            .filter_map(|e| e.ok().and_then(|x| x.metadata().ok()))
            .filter(|m| m.is_file())
            .map(|m| m.blocks().saturating_mul(512).max(m.len()))
            .sum();
        if bytes < 1024 * 1024 { return None; }
        let active = [fs::symlink_metadata(&path), fs::symlink_metadata(&dir)]
            .into_iter().filter_map(|r| r.ok().and_then(|m| m.modified().ok())).any(|t| t > cutoff);
        let proj = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let snap = capture_snapshot(&path).ok()?;
        Some(PlanItem {
            id: format!("artifact-{dir_name}-{}", snap.ino),
            title: format!("{proj} / {dir_name}"),
            category: label.into(),
            group: Some(if active { "近期活跃项目（7天内）".into() } else { "沉睡构建产物".into() }),
            path: Some(path.to_string_lossy().into_owned()),
            bytes, protected: false, selected_by_default: !active, requires_admin: false,
            reason: Some(if active { "项目 7 天内有改动，默认不勾选；仍可手动移入废纸篓。".into() } else { format!("{label} 构建产物，移入废纸篓后可重新编译还原。") }),
            snapshot: Some(snap),
            metadata: json!({ "project": proj, "recentlyActive": active }),
        })
    }).collect();

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    items
}

fn collect_candidates(
    dir: &Path, depth: usize, max_depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<(PathBuf, PathBuf, &'static str, &'static str)>,
    cancelled: &Arc<AtomicBool>,
) {
    if depth > max_depth || cancelled.load(Ordering::Relaxed) { return; }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for p in rd.flatten().map(|e| e.path()) {
        let Ok(m) = fs::symlink_metadata(&p) else { continue };
        if !m.is_dir() || m.file_type().is_symlink() { continue; }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if matches!(name.as_str(), ".git" | ".Trash" | "Library") { continue; }
        if let Some(&(dn, label, marker)) = RULES.iter().find(|r| r.0 == name) {
            if marker.is_none_or(|mk| dir.join(mk).exists()) && visited.insert(p.clone()) {
                out.push((dir.to_path_buf(), p, dn, label));
            }
            continue;
        }
        if !name.starts_with('.') {
            collect_candidates(&p, depth + 1, max_depth, visited, out, cancelled);
        }
    }
}
