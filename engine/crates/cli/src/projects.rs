//! 从本地 Git 登记核对工作树，永不 fetch、prune 或改动索引。
use super::insights::*;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
fn git(dir: &Path, args: &[&str], cancel: &AtomicBool) -> Option<(bool, Vec<u8>)> {
    let mut c = Command::new("/usr/bin/git");
    c.args([
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.untrackedCache=false",
        "-C",
    ])
    .arg(dir)
    .args(args)
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_ALLOW_PROTOCOL", "")
    .env("GIT_NO_LAZY_FETCH", "1")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        c.env_remove(key);
    }
    let mut child = c.spawn().ok()?;
    let pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        pipe.take(8 * 1024 * 1024).read_to_end(&mut b).ok()?;
        Some(b)
    });
    let start = Instant::now();
    let ok = loop {
        if cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(12) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if let Some(s) = child.try_wait().ok()? {
            break s.code()?;
        }
        std::thread::sleep(Duration::from_millis(12))
    };
    if ok > 1 {
        return None;
    }
    let bytes = reader.join().ok()??;
    (bytes.len() < 8 * 1024 * 1024).then_some((ok == 0, bytes))
}
fn worktrees(root: &Path, cancel: &AtomicBool, seen: &mut HashSet<PathBuf>, rows: &mut Vec<Value>) {
    let Some((true, raw)) = git(root, &["worktree", "list", "--porcelain", "-z"], cancel) else {
        rows.push(item(
            name(root),
            "Git 登记不可用，请检查关联路径。",
            0,
            root,
            "warning",
            "登记异常",
        ));
        return;
    };
    let mut main = None;
    for record in String::from_utf8_lossy(&raw).split("\0\0") {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let fields: Vec<_> = record.split('\0').collect();
        let Some(path) = fields[0].strip_prefix("worktree ").map(PathBuf::from) else {
            continue;
        };
        let head = fields
            .iter()
            .find_map(|x| x.strip_prefix("HEAD "))
            .filter(|s| s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let primary = main.is_none();
        if primary {
            main = Some(head.unwrap_or("").to_string());
        }
        if !seen.insert(path.clone()) || private(&path) {
            continue;
        }
        let locked = fields.iter().any(|s| s.starts_with("locked"));
        if fields.iter().any(|s| s.starts_with("prunable"))
            || !path.join(".git").exists()
            || !path.is_dir()
            || talos_security::fs_guard::canonical_no_symlink(&path.to_string_lossy()).is_err()
        {
            rows.push(item(
                name(&path),
                if locked {
                    "路径缺失或不可访问，登记已锁定。"
                } else {
                    "路径缺失或不可访问，未更改登记。"
                },
                0,
                &path,
                "warning",
                "登记异常",
            ));
            continue;
        }
        let branch = fields
            .iter()
            .find_map(|s| s.strip_prefix("branch refs/heads/"))
            .unwrap_or("游离 HEAD");
        // 仓库声明了外部过滤器时只报告登记信息，不执行过滤命令。
        let safe = matches!(
            git(
                &path,
                &["config", "--get-regexp", r"^filter\..*\.(clean|process)$"],
                cancel
            ),
            Some((false, _))
        );
        let state = if !safe {
            None
        } else {
            git(
                &path,
                &[
                    "status",
                    "--porcelain=v1",
                    "--no-renames",
                    "-z",
                    "--untracked-files=normal",
                    "--ignore-submodules=all",
                ],
                cancel,
            )
        };
        let (clean, changes) = match state {
            Some((true, b)) => {
                let files: Vec<_> = b.split(|n| *n == 0).filter(|n| !n.is_empty()).collect();
                let unknown = files.iter().filter(|v| v.starts_with(b"??")).count();
                (
                    files.is_empty(),
                    format!(
                        "已跟踪变更 {} · 未跟踪 {} 项",
                        files.len() - unknown,
                        unknown
                    ),
                )
            }
            _ => (false, "状态未能核实".into()),
        };
        let merged = if primary {
            None
        } else {
            head.and_then(|h| {
                git(
                    root,
                    &["merge-base", "--is-ancestor", h, main.as_ref()?.as_str()],
                    cancel,
                )
                .map(|x| x.0)
            })
        };
        let relation = if primary {
            "主检出"
        } else {
            match merged {
                Some(true) => "已合入本地主检出",
                Some(false) => "尚未合入本地主检出",
                None => "合入状态未知",
            }
        };
        let ignored = if clean && !primary {
            git(
                &path,
                &[
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ],
                cancel,
            )
            .and_then(|(ok, v)| ok.then(|| v.split(|&x| x == 0).filter(|s| !s.is_empty()).count()))
        } else {
            None
        };
        let (size, gaps) = measure(&path, cancel);
        let category = if locked {
            "已锁定"
        } else if !clean {
            "本地变更或状态未知"
        } else if primary {
            "主检出"
        } else if merged == Some(true) && ignored == Some(0) && gaps == 0 {
            "可复核"
        } else {
            "保留"
        };
        let mut detail = format!("{branch} · {relation} · {changes}");
        if let Some(count) = ignored {
            detail.push_str(&format!(" · 忽略项 {count}"))
        }
        if gaps > 0 {
            detail.push_str(" · 统计不完整")
        }
        rows.push(item(
            name(&path),
            detail,
            size,
            &path,
            if category == "可复核" {
                "review"
            } else {
                "protected"
            },
            category,
        ));
    }
}
pub fn scan(root: &Path, cancel: &AtomicBool) -> Value {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(root.to_path_buf(), 0)];
    let mut incomplete = false;
    let mut visited = 0;
    while let Some((p, n)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if visited >= 12000 || rows.len() >= 250 {
            incomplete = true;
            break;
        }
        visited += 1;
        if private(&p) || p.is_symlink() {
            continue;
        }
        let marker = p.join(".git");
        if !marker.is_symlink() && marker.exists() {
            if !seen.contains(&p) {
                worktrees(&p, cancel, &mut seen, &mut rows)
            }
            if p != root {
                continue;
            }
        }
        let label = name(&p).to_lowercase();
        if [
            "task-backups",
            "dream-quarantine",
            "backups",
            "archive",
            "archives",
        ]
        .contains(&label.as_str())
            || label.starts_with("context-task-worktrees-")
        {
            let (b, g) = measure(&p, cancel);
            rows.push(item(
                name(&p),
                if g == 0 {
                    "历史恢复资料，可能含未合入提交、补丁和交付物。"
                } else {
                    "部分文件不可读取，保留全部恢复资料。"
                },
                b,
                &p,
                "protected",
                "恢复归档",
            ));
        }
        if n >= 6 {
            incomplete = true;
            continue;
        }
        let Ok(rd) = fs::read_dir(&p) else {
            incomplete = true;
            continue;
        };
        for x in rd.flatten() {
            let q = x.path();
            let nm = name(&q);
            if x.file_type().is_ok_and(|t| t.is_dir())
                && (!nm.starts_with('.') || nm == ".talos")
                && !matches!(
                    nm.as_str(),
                    "node_modules" | "target" | "venv" | "build" | "Library" | "vendor" | "dist"
                )
            {
                stack.push((q, n + 1))
            }
        }
    }
    rows.sort_by_key(|v| std::cmp::Reverse(v["bytes"].as_u64().unwrap_or(0)));
    let mut notes = vec![
        "只读核查 Git 登记，含关联目录。合入以本地主检出 HEAD 为准，不刷新远端。主检出、归档和工作树可能重叠。子模块需单独选取检查。",
    ];
    if incomplete {
        notes.push("有未扫描的子目录。请直接选择仓库或其上级目录以缩小范围。")
    }
    json!({"items":rows,"notes":notes,"cancelled":cancel.load(Ordering::Relaxed)})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repo_has_untracked_changes() {
        let d = tempfile::tempdir().unwrap();
        assert!(
            Command::new("/usr/bin/git")
                .args(["init", "-q"])
                .arg(d.path())
                .status()
                .unwrap()
                .success()
        );
        fs::write(d.path().join("local.txt"), "test").unwrap();
        let r = scan(d.path(), &AtomicBool::new(false));
        assert_eq!(r["items"][0]["level"], "protected");
        assert!(
            r["items"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("未跟踪 1")
        );
    }
}
