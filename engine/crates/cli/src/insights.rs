//! 诊断结果只用于复核，清理必须另外生成受保护的签名计划。
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use talos_security::fs_guard::canonical_no_symlink;
pub fn private(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_lowercase();
        matches!(
            s.as_str(),
            ".ssh"
                | ".aws"
                | ".gnupg"
                | "keychains"
                | ".talos-private"
                | "customers"
                | "sanctum"
                | "mail"
                | "messages"
                | "cloudstorage"
                | "mobile documents"
        ) || s.contains("confidential")
            || s.contains("sanctum.ontos")
    })
}
pub fn scan_root(p: &Value) -> Result<PathBuf, String> {
    let raw = p
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("请先选择一个文件夹。")?;
    let root = canonical_no_symlink(raw).map_err(|e| e.to_string())?;
    if private(&root) || !root.is_dir() || root.parent().is_none() {
        return Err("请选择普通项目或资料目录，私密库和系统根目录不参与分析。".into());
    }
    Ok(root)
}
pub fn item(
    title: impl Into<String>,
    detail: impl Into<String>,
    bytes: u64,
    path: &Path,
    level: &str,
    category: &str,
) -> Value {
    json!({"title":title.into(),"detail":detail.into(),"path":path,"level":level,"category":category,"bytes":bytes})
}
pub fn measure(root: &Path, cancel: &AtomicBool) -> (u64, u64) {
    let mut stack = vec![root.to_path_buf()];
    let Some(dev) = root.symlink_metadata().ok().map(|m| m.dev()) else {
        return (0, 1);
    };
    let (mut sum, mut gaps) = (0u64, 0u64);
    let mut seen = HashSet::new();
    while let Some(p) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return (sum, gaps + 1);
        }
        if private(&p) {
            continue;
        }
        let Ok(m) = p.symlink_metadata() else {
            gaps += 1;
            continue;
        };
        if m.dev() != dev || m.is_symlink() {
            continue;
        }
        if m.is_dir() {
            let Ok(entries) = fs::read_dir(&p) else {
                gaps += 1;
                continue;
            };
            for f in entries {
                if let Ok(e) = f {
                    stack.push(e.path())
                } else {
                    gaps += 1
                }
            }
        } else if m.is_file() && (m.nlink() == 1 || seen.insert((m.dev(), m.ino()))) {
            sum = sum.saturating_add(m.blocks().saturating_mul(512));
        }
    }
    (sum, gaps)
}
pub fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
