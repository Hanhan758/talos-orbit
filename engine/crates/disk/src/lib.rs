//! 高并发磁盘空间分析与安全废纸篓操作

pub mod artifacts;

use jwalk::WalkDir;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use talos_protocol::PlanItem;
use talos_security::fs_guard::{canonical_no_symlink, capture_snapshot};
use talos_security::SecurityError;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskEntry {
    pub id: String, pub name: String, pub path: String, pub is_dir: bool,
    pub bytes: u64, pub file_count: u64, pub percent_of_parent: f32,
    pub protected: bool, #[serde(skip_serializing_if = "Option::is_none")] pub protected_reason: Option<String>,
    pub permission_gaps: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskScanResult {
    pub root_path: String, pub total_bytes: u64, pub total_files: u64,
    pub permission_gaps: u64, pub gap_samples: Vec<String>, pub accounting_note: String,
    pub entries: Vec<DiskEntry>, pub cancelled: bool,
}

pub fn scan_directory(raw_path: &str, cancelled: &Arc<AtomicBool>) -> Result<DiskScanResult, SecurityError> {
    let root = canonical_no_symlink(raw_path)?;
    let root_meta = fs::symlink_metadata(&root)?;
    if !root_meta.is_dir() { return Err(SecurityError::InvalidPath("磁盘分析目标必须是目录。".into())); }
    let (root_dev, home) = (root_meta.dev(), std::env::var("HOME").ok().map(PathBuf::from));
    let (mut children, mut root_gaps, mut gap_samples) = (Vec::new(), 0u64, Vec::new());

    match fs::read_dir(&root) {
        Ok(rd) => for e in rd {
            if cancelled.load(Ordering::Relaxed) { return Ok(cancelled_res(&root)); }
            match e { Ok(x) => children.push(x.path()), Err(_) => root_gaps += 1 }
        },
        Err(_) => { root_gaps += 1; gap_samples.push(root.to_string_lossy().into_owned()); }
    }

    let total_gaps = AtomicU64::new(root_gaps);
    let mut entries: Vec<DiskEntry> = children.par_iter().filter_map(|child| {
        if cancelled.load(Ordering::Relaxed) { return None; }
        let Ok(meta) = fs::symlink_metadata(child) else { total_gaps.fetch_add(1, Ordering::Relaxed); return None; };
        let (protected, reason) = trash_protection(child, &root, home.as_deref());
        let name = child.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let path_s = child.to_string_lossy().into_owned();
        if meta.file_type().is_symlink() {
            return Some(DiskEntry { id: path_s.clone(), name, path: path_s, is_dir: false, bytes: meta.len(), file_count: 1, percent_of_parent: 0.0, protected, protected_reason: reason, permission_gaps: 0 });
        }
        if meta.dev() != root_dev { return None; }
        let (bytes, files, gaps) = if meta.is_dir() { measure_dir(child, root_dev, cancelled) } else { (actual_bytes(&meta), 1, 0) };
        total_gaps.fetch_add(gaps, Ordering::Relaxed);
        Some(DiskEntry { id: path_s.clone(), name, path: path_s, is_dir: meta.is_dir(), bytes, file_count: files, percent_of_parent: 0.0, protected, protected_reason: reason, permission_gaps: gaps })
    }).collect();

    if cancelled.load(Ordering::Relaxed) { return Ok(cancelled_res(&root)); }
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let (total_bytes, total_files) = (entries.iter().map(|e| e.bytes).sum::<u64>(), entries.iter().map(|e| e.file_count).sum());
    if total_bytes > 0 {
        for e in &mut entries { e.percent_of_parent = ((e.bytes as f64 / total_bytes as f64 * 1000.0).round() / 10.0) as f32; }
    }
    let final_gaps = total_gaps.load(Ordering::Relaxed);
    if final_gaps > 0 && gap_samples.is_empty() {
        gap_samples.extend(entries.iter().filter(|e| e.permission_gaps > 0).take(5).map(|e| e.path.clone()));
    }
    Ok(DiskScanResult {
        root_path: root.to_string_lossy().into_owned(), total_bytes, total_files, permission_gaps: final_gaps, gap_samples,
        accounting_note: "按物理块占用统计，硬链接已去重，不跨挂载点且不跟随符号链接。".into(), entries, cancelled: false,
    })
}

fn measure_dir(dir: &Path, root_dev: u64, cancelled: &Arc<AtomicBool>) -> (u64, u64, u64) {
    let (mut bytes, mut files, mut gaps, mut seen) = (0u64, 0u64, 0u64, HashSet::<(u64, u64)>::new());
    let walker = WalkDir::new(dir)
        .skip_hidden(false)
        .follow_links(false)
        .parallelism(jwalk::Parallelism::Serial)
        .process_read_dir(move |_, _, _, children| {
            // 在目录层级提前剪枝跨挂载点子目录，避免无意义递归外接卷/网络卷
            for entry in children.iter_mut().flatten() {
                if entry.file_type.is_dir() && entry.metadata().is_ok_and(|m| m.dev() != root_dev) {
                    entry.read_children_path = None;
                }
            }
        });
    for res in walker {
        if cancelled.load(Ordering::Relaxed) { break; }
        match res.ok().and_then(|e| e.metadata().ok()) {
            Some(m) if m.dev() == root_dev && m.is_file() => {
                if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) { continue; }
                bytes = bytes.saturating_add(actual_bytes(&m));
                files += 1;
            }
            None => gaps += 1,
            _ => {}
        }
    }
    (bytes, files, gaps)
}

fn actual_bytes(m: &fs::Metadata) -> u64 { let b = m.blocks().saturating_mul(512); if b > 0 { b } else { m.len() } }
fn cancelled_res(root: &Path) -> DiskScanResult {
    DiskScanResult { root_path: root.to_string_lossy().into_owned(), total_bytes: 0, total_files: 0, permission_gaps: 0, gap_samples: vec![], accounting_note: "扫描已取消。".into(), entries: vec![], cancelled: true }
}

pub fn trash_protection(path: &Path, root: &Path, home: Option<&Path>) -> (bool, Option<String>) {
    const SYS: &[&str] = &["/", "/System", "/usr", "/bin", "/sbin", "/private", "/Library", "/Applications", "/Users", "/Volumes", "/dev", "/etc", "/var"];
    if SYS.contains(&path.to_string_lossy().as_ref()) { return (true, Some("系统核心目录受保护。".into())); }
    if path == root { return (true, Some("当前根目录不可移除。".into())); }
    if let Some(h) = home {
        if path == h { return (true, Some("用户主目录受保护。".into())); }
        if ["Desktop", "Documents", "Downloads", "Library", "Applications", "Pictures", "Movies", "Music", ".ssh", ".gnupg"].iter().any(|c| path == h.join(c)) {
            return (true, Some("用户核心一级目录受保护。".into()));
        }
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) { return (true, Some("符号链接暂不直接移除。".into())); }
    let lower = path.to_string_lossy().to_lowercase();
    const AI_SENSITIVE: &[&str] = &[
        "/noos", "/sanctum", "/.ollama/models", "/huggingface/hub", "/.lmstudio/models", "/lm-studio/models",
        "/.gemini/antigravity/brain", "/.ssh", "/.gnupg", "/keychains",
    ];
    if AI_SENSITIVE.iter().any(|s| lower.ends_with(s) || lower.contains(&format!("{s}/"))) {
        return (true, Some("AI 核心资产或凭据目录受硬编码保护。".into()));
    }
    (false, None)
}

pub fn build_disk_trash_items(raw_root: &str, paths: &[String]) -> Result<Vec<PlanItem>, SecurityError> {
    let (root, home) = (canonical_no_symlink(raw_root)?, std::env::var("HOME").ok().map(PathBuf::from));
    paths.iter().enumerate().map(|(idx, raw)| {
        let p = canonical_no_symlink(raw)?;
        if !p.starts_with(&root) || p == root { return Err(SecurityError::InvalidPath(format!("目标越界：{}", p.display()))); }
        let (protected, reason) = trash_protection(&p, &root, home.as_deref());
        let snap = capture_snapshot(&p)?;
        let bytes = if p.is_dir() { measure_dir(&p, fs::symlink_metadata(&p)?.dev(), &Arc::new(AtomicBool::new(false))).0 } else { snap.size };
        Ok(PlanItem {
            id: format!("disk-{idx}-{}", snap.ino), title: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            category: "磁盘文件".into(), group: Some(root.to_string_lossy().into_owned()), path: Some(p.to_string_lossy().into_owned()),
            bytes, protected, selected_by_default: !protected, requires_admin: false,
            reason: reason.or_else(|| Some("移入废纸篓，可在 Finder 恢复。".into())), snapshot: Some(snap), metadata: json!({}),
        })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn scan_directory_measures_nested_files_and_respects_cancel() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("alpha");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("a.bin"), vec![1u8; 8192]).unwrap();
        fs::write(dir.path().join("b.bin"), vec![2u8; 4096]).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let res = scan_directory(dir.path().to_str().unwrap(), &cancel).unwrap();
        assert!(!res.cancelled && res.entries.len() == 2 && res.total_files == 2 && res.total_bytes >= 12288 && res.entries[0].name == "alpha");
        cancel.store(true, Ordering::SeqCst);
        assert!(scan_directory(dir.path().to_str().unwrap(), &cancel).unwrap().cancelled);
    }
}
