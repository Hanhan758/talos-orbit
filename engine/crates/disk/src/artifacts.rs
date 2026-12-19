//! 构建目录发现与单遍计量。按独占块估算，Git 项目及工作树一律先复核。
use rayon::prelude::*;
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use talos_protocol::PlanItem;
use talos_security::{
    fs_guard::{canonical_no_symlink, capture_snapshot, verify_snapshot},
    protection, space,
};

const SEVEN_DAYS: Duration = Duration::from_secs(7 * 86400);
const MAX_DEPTH: usize = 14;
const RULES: &[(&str, &str, Option<&str>)] = &[
    ("target", "Rust target", Some("Cargo.toml")),
    (".build", "Swift .build", Some("Package.swift")),
    ("node_modules", "Node node_modules", Some("package.json")),
    (".venv", "Python .venv", None),
    ("venv", "Python venv", Some("pyproject.toml")),
    ("__pycache__", "Python 字节码", None),
    (".pytest_cache", "pytest 缓存", None),
    (".mypy_cache", "mypy 类型检查缓存", None),
    (".ruff_cache", "Ruff 缓存", None),
    (".next", "Next.js .next", Some("package.json")),
    (".gradle", "Gradle 缓存", None),
    ("ModuleCache.noindex", "Xcode 模块缓存", None),
    ("Index.noindex", "Xcode 编译索引", None),
    ("SDKStatCaches.noindex", "Xcode SDK 缓存", None),
    ("CompilationCache.noindex", "Xcode 编译缓存", None),
    ("Intermediates.noindex", "Xcode 中间产物", None),
];

struct Candidate {
    path: PathBuf,
    rule: &'static str,
    label: &'static str,
    volume: u64,
    needs_review: bool,
}

pub fn scan_build_artifacts(
    home_root: &Path,
    custom_roots: &[String],
    cancelled: &Arc<AtomicBool>,
) -> Vec<PlanItem> {
    scan_build_artifacts_with_protected(home_root, custom_roots, &[], cancelled)
}

pub fn scan_build_artifacts_with_protected(
    home_root: &Path,
    custom_roots: &[String],
    custom_protected: &[String],
    cancelled: &Arc<AtomicBool>,
) -> Vec<PlanItem> {
    let roots: Vec<PathBuf> = if custom_roots.is_empty() {
        [
            "Documents",
            "Projects",
            "Developer",
            "Workspace",
            "Code",
            "Sites",
        ]
        .iter()
        .map(|s| home_root.join(s))
        .collect()
    } else {
        custom_roots.iter().map(PathBuf::from).collect()
    };
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    let mut roots: Vec<_> = roots
        .into_iter()
        .filter_map(|raw| {
            let root = canonical_no_symlink(raw.to_str()?).ok()?;
            if root.parent().is_none() || root.ancestors().any(prune) {
                return None;
            }
            Some(root)
        })
        .collect();
    roots.sort();
    for root in roots {
        if cancelled.load(Ordering::Relaxed) {
            return vec![];
        }
        let Ok(meta) = fs::symlink_metadata(&root) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if cancelled.load(Ordering::Relaxed) {
                return vec![];
            }
            if !seen.insert(dir.clone()) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let in_talos = dir.file_name().is_some_and(|n| n == ".talos");
            for e in entries.flatten() {
                if cancelled.load(Ordering::Relaxed) {
                    return vec![];
                }
                if !e.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let path = e.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if in_talos && name != "worktrees" {
                    continue;
                }
                let rule = RULES.iter().find(|r| r.0 == name);
                if rule.is_none()
                    && ((name.starts_with('.') && name != ".talos")
                        || matches!(
                            name,
                            "Library"
                                | "vendor"
                                | "Pods"
                                | "Carthage"
                                | "DerivedSources"
                                | "SourcePackages"
                                | "Products"
                        )
                        || prune(&path)
                        || depth >= MAX_DEPTH)
                {
                    continue;
                }
                let Ok(info) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !info.is_dir() || info.dev() != meta.dev() {
                    continue;
                }
                if let Some(&(rule, label, marker)) = rule {
                    if !marker.is_none_or(|m| {
                        dir.join(m).is_file()
                            || (rule == "venv" && path.join("pyvenv.cfg").is_file())
                    }) {
                        continue;
                    }
                    if seen.insert(path.clone()) {
                        let needs_review = dir.ancestors().any(|parent| {
                            parent
                                .file_name()
                                .is_some_and(|n| n.eq_ignore_ascii_case("worktrees"))
                                || match fs::symlink_metadata(parent.join(".git")) {
                                    Ok(_) => true,
                                    Err(e) => e.kind() != std::io::ErrorKind::NotFound,
                                }
                        });
                        candidates.push(Candidate {
                            path,
                            rule,
                            label,
                            volume: meta.dev(),
                            needs_review,
                        });
                    }
                } else {
                    stack.push((path, depth + 1));
                }
            }
        }
    }
    // 多个自定义根可能跨过层级限制指向已计量目录内部。
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    let mut covered = HashSet::new();
    candidates.retain(|c| {
        if c.path.ancestors().any(|p| covered.contains(p)) {
            return false;
        }
        covered.insert(c.path.clone());
        true
    });
    let cutoff = SystemTime::now()
        .checked_sub(SEVEN_DAYS)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut items: Vec<_> = candidates
        .into_par_iter()
        .filter_map(|c| measure(c, home_root, custom_protected, cancelled, cutoff))
        .collect();
    if cancelled.load(Ordering::Relaxed) {
        return vec![];
    }
    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    items
}

fn prune(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let n = name.to_lowercase();
    protection::is_protected_entry(path)
        || matches!(
            n.as_str(),
            ".trash" | ".cache" | ".svn" | ".hg" | ".github" | "__macosx"
        )
        || n.contains("backup")
        || n.contains("交付")
        || n.contains("备份")
        || n.contains("delivery-")
        || n.ends_with("-delivery")
}

fn measure(
    c: Candidate,
    home: &Path,
    custom: &[String],
    cancel: &AtomicBool,
    cutoff: SystemTime,
) -> Option<PlanItem> {
    let Candidate {
        path,
        rule,
        label,
        volume,
        needs_review,
    } = c;
    let parent = path.parent()?;
    let snap = capture_snapshot(&path).ok()?;
    if snap.dev != volume || snap.file_type != "dir" {
        return None;
    }
    let mut reason = protection::reason(&path, home, custom);
    let mut bytes = 0u64;
    let mut allocated = 0u64;
    let mut estimated = 0u64;
    let mut linked = HashSet::new();
    let mut gaps = 0u64;
    let mut fingerprints = Vec::new();
    let mut active = fs::symlink_metadata(parent)
        .and_then(|m| m.modified())
        .map_or(true, |t| t > cutoff);
    let mut stack = vec![path.clone()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(dm) = fs::symlink_metadata(&dir) else {
            gaps += 1;
            continue;
        };
        if !dm.is_dir() || dm.dev() != volume {
            gaps += 1;
            continue;
        }
        active |= dm.modified().map_or(true, |t| t > cutoff);
        let Ok(rd) = fs::read_dir(&dir) else {
            gaps += 1;
            continue;
        };
        for child in rd {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(e) = child else {
                gaps += 1;
                continue;
            };
            let file = e.path();
            let Ok(m) = fs::symlink_metadata(&file) else {
                gaps += 1;
                continue;
            };
            if m.dev() != volume {
                gaps += 1;
                continue;
            }
            {
                use sha2::{Digest, Sha256};
                let mut h = Sha256::new();
                h.update(file.as_os_str().as_encoded_bytes());
                for value in [
                    m.ino(),
                    m.len(),
                    m.mode() as u64,
                    m.ctime() as u64,
                    m.ctime_nsec() as u64,
                    m.mtime() as u64,
                    m.mtime_nsec() as u64,
                ] {
                    h.update(value.to_be_bytes());
                }
                fingerprints.push(h.finalize());
            }
            if protection::is_protected_entry(&file) {
                reason.get_or_insert_with(|| {
                    "内部含数据库、源码或其他受保护资料，不能整目录移除。".to_owned()
                });
                if m.is_dir() {
                    gaps += 1;
                    continue;
                }
            }
            if m.is_dir() {
                stack.push(file);
                continue;
            }
            if m.is_symlink() {
                continue;
            }
            if !m.is_file() {
                gaps += 1;
                continue;
            }
            active |= m.modified().map_or(true, |t| t > cutoff);
            if rule == "__pycache__"
                && !file.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.ends_with(".pyc")
                        && n.split_once('.')
                            .is_some_and(|(stem, _)| parent.join(format!("{stem}.py")).is_file())
                })
            {
                reason.get_or_insert_with(|| {
                    "发现缺少对应源码的字节码或其他文件，建议保留。".to_owned()
                });
            }
            if m.nlink() > 1 && !linked.insert(m.ino()) {
                continue;
            }
            let size = space::allocation(&file, &m);
            allocated = allocated.saturating_add(size.allocated);
            if let Some(n) = size.exclusive {
                bytes = bytes.saturating_add(n);
            } else {
                estimated = estimated.saturating_add(size.allocated);
                bytes = bytes.saturating_add(size.allocated);
            }
        }
    }
    if !verify_snapshot(&snap).unwrap_or(false) {
        return None;
    }
    if gaps > 0 {
        reason.get_or_insert_with(|| {
            "目录含受保护、跨卷或无法读取的内容，统计不完整，已锁定。".to_owned()
        });
    }
    if allocated == 0 && gaps == 0 {
        return None;
    }
    if bytes == 0 {
        reason.get_or_insert_with(|| "所见数据均为共享块或硬链接，未确认可释放空间。".to_owned());
    }
    let protected = reason.is_some();
    let group = if protected {
        "受保护的构建目录"
    } else if needs_review {
        "Git 项目与工作树"
    } else if active {
        "近期活跃项目（7天内）"
    } else {
        "沉睡构建产物"
    };
    let note = reason.unwrap_or_else(|| {
        if needs_review {
            "Git 项目或工作树，合入和本地改动请在「项目状态」中核实，默认不勾选。".into()
        } else if active {
            "近 7 天存在改动，默认不勾选。".into()
        } else if estimated > 0 {
            "文件系统未提供全部独占空间信息，容量为估算值，默认不勾选。".into()
        } else {
            format!("{label}，请确认能重新构建后再移入废纸篓。")
        }
    });
    use sha2::{Digest, Sha256};
    fingerprints.sort_unstable();
    let mut hash = Sha256::new();
    for v in fingerprints {
        hash.update(v);
    }
    let identity = hex::encode(hash.finalize());
    let project = parent.file_name()?.to_string_lossy().into_owned();
    Some(PlanItem {
        id: format!("artifact-{rule}-{}-{}", snap.dev, snap.ino),
        title: format!("{project} / {rule}"),
        group: Some(group.into()),
        category: label.into(),
        path: Some(path.to_str()?.into()),
        bytes,
        protected,
        selected_by_default: !protected && !active && !needs_review && estimated == 0,
        requires_admin: false,
        reason: Some(note),
        snapshot: Some(snap),
        metadata: json!({"tree":identity,"project":project,"recentlyActive":active,"needsGitReview":needs_review,"allocatedBytes":allocated,
            "exclusiveBytes":bytes-estimated,"estimatedBytes":estimated,"permissionGaps":gaps}),
    })
}

pub fn revalidate(item: &PlanItem, home: &Path, custom: &[String], cancel: &AtomicBool) -> bool {
    let Some(raw) = item.path.as_deref() else {
        return false;
    };
    let Ok(path) = canonical_no_symlink(raw) else {
        return false;
    };
    let Some(&(rule, label, marker)) = RULES.iter().find(|(rule, _, _)| path.ends_with(rule))
    else {
        return false;
    };
    let Some(parent) = path.parent() else {
        return false;
    };
    if marker.is_some_and(|file| {
        !parent.join(file).is_file() && !(rule == "venv" && path.join("pyvenv.cfg").is_file())
    }) {
        return false;
    }
    let Some(snap) = item.snapshot.as_ref() else {
        return false;
    };
    if !verify_snapshot(snap).unwrap_or(false) {
        return false;
    }
    let c = Candidate {
        path,
        rule,
        label,
        volume: snap.dev,
        needs_review: true,
    };
    measure(c, home, custom, cancel, SystemTime::UNIX_EPOCH).is_some_and(|next| {
        !next.protected
            && next.bytes == item.bytes
            && next.metadata["tree"].is_string()
            && next.metadata["tree"] == item.metadata["tree"]
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn fixture(root: &Path, relative: &str) -> PathBuf {
        let p = root.join(relative);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![47; 8192]).unwrap();
        p
    }

    #[test]
    fn recheck_python_source_and_nested_content() {
        let t = tempdir().unwrap();
        let base = t.path().join("Example");
        let src = fixture(&base, "test.py");
        fixture(&base, "__pycache__/test.cpython-313.pyc");
        let c = Arc::new(AtomicBool::new(false));
        let rows = scan_build_artifacts(t.path(), &[base.to_string_lossy().to_string()], &c);
        assert_eq!(rows.len(), 1);
        let ok = revalidate(&rows[0], t.path(), &[], &c);
        assert!(
            ok,
            "revalidate failed unexpectedly: item={:?} verify_snap={:?}",
            rows[0],
            rows[0].snapshot.as_ref().map(verify_snapshot)
        );
        fs::rename(src, base.join("changed.py")).unwrap();
        assert!(!revalidate(&rows[0], t.path(), &[], &c));
    }

    #[test]
    fn worktrees_xcode_and_python_found_with_no_private_or_archive_paths() {
        let h = tempdir().unwrap();
        let docs = h.path().join("Documents");
        let worktree = docs.join(
            "workspace/01-products/.talos/worktrees/project/branch/app/packages/compiler/rust",
        );
        fixture(&worktree, "Cargo.toml");
        fixture(&worktree, "target/debug/deps/a.rlib");
        fixture(&docs, "mobile/CustomDD/Index.noindex/units/test");
        fixture(&docs, "mobile/CustomDD/ModuleCache.noindex/sub/a.pcm");
        fixture(
            &docs,
            "mobile/CustomDD/SDKStatCaches.noindex/cache.sdkstatcache",
        );
        fixture(&docs, "service/main.py");
        fixture(&docs, "service/__pycache__/main.cpython-314.pyc");
        fixture(&docs, "service/.pytest_cache/v/cache/nodeids");
        fixture(&docs, "service/.mypy_cache/3.14/cache.db");
        for dir in [
            "部署资产",
            "obsidian",
            "private-backup-2026",
            "task-backups",
            ".talos/task-backups",
            ".git",
            "vendor",
            "sanctum.ontos",
            "CONFIDENTIAL",
        ] {
            fixture(&docs.join(dir), "ModuleCache.noindex/foo.pcm");
        }
        let items = scan_build_artifacts(h.path(), &[], &Arc::new(AtomicBool::new(false)));
        assert_eq!(items.len(), 7);
        let rust = items.iter().find(|i| i.category == "Rust target").unwrap();
        assert_eq!(rust.metadata["needsGitReview"], true);
        assert!(!rust.selected_by_default);
        assert_eq!(items.iter().filter(|i| i.protected).count(), 1);
        assert!(
            items
                .iter()
                .any(|i| i.protected && i.title.contains(".mypy_cache"))
        );
    }

    #[test]
    fn mixed_content_custom_descendant_and_unrecoverable_bytecode_are_locked() {
        let h = tempdir().unwrap();
        let docs = h.path().join("Documents");
        let lock = fixture(&docs, "app/Index.noindex/records/one");
        fixture(&docs, "tools/__pycache__/gone.cpython-314.pyc");
        fixture(&docs, "swift/Package.swift");
        fixture(&docs, "swift/.build/debug/main.swift");
        fixture(&docs, "derived/Intermediates.noindex/Build/build.db-wal");
        let items = scan_build_artifacts_with_protected(
            h.path(),
            &[],
            &[lock.to_string_lossy().into_owned()],
            &Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(items.len(), 4);
        assert!(items.iter().all(|i| i.protected && !i.selected_by_default));
    }

    #[test]
    fn linked_files_and_nested_roots_are_not_charged_twice() {
        let h = tempdir().unwrap();
        let docs = h.path().join("Documents");
        let blob = fixture(&docs, "one/ModuleCache.noindex/one.pcm");
        let allocated = blob.metadata().unwrap().blocks() * 512;
        fs::hard_link(&blob, blob.with_file_name("two.pcm")).unwrap();
        let other = fixture(h.path(), "outside/Index.noindex/file");
        std::os::unix::fs::symlink(other.parent().unwrap(), docs.join("link")).unwrap();
        let roots = [docs.clone(), docs.join("one")].map(|p| p.to_string_lossy().into_owned());
        let items = scan_build_artifacts(h.path(), &roots, &Arc::new(AtomicBool::new(false)));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].metadata["allocatedBytes"], allocated);
        assert_eq!(items[0].bytes, 0);
        assert!(items[0].protected);
        assert!(scan_build_artifacts(h.path(), &[], &Arc::new(AtomicBool::new(true))).is_empty());
    }

    #[test]
    fn old_git_project_and_sparse_file_are_conservative() {
        let h = tempdir().unwrap();
        let dir = h.path().join("Documents/code");
        fixture(&dir, ".git");
        let f = fixture(&dir, "SDKStatCaches.noindex/cache.sdkstatcache");
        fs::OpenOptions::new()
            .write(true)
            .open(&f)
            .unwrap()
            .set_len(16 * 1024 * 1024)
            .unwrap();
        let dates = fs::FileTimes::new().set_modified(SystemTime::now() - SEVEN_DAYS * 2);
        for p in [&f, f.parent().unwrap(), &dir] {
            fs::File::open(p).unwrap().set_times(dates).unwrap();
        }
        let items = scan_build_artifacts(h.path(), &[], &Arc::new(AtomicBool::new(false)));
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert!(item.bytes <= f.metadata().unwrap().blocks() * 512);
        assert_eq!(item.metadata["needsGitReview"], true);
        assert_eq!(item.metadata["recentlyActive"], false);
        assert!(!item.selected_by_default);
    }
}
