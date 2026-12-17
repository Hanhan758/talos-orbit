//! 范围内读取 Git 登记。外部工作树只计数，不探测其路径、不执行命令。
use super::insights::*;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use talos_security::{
    fs_guard::{canonical_no_symlink, current_uid},
    supervisor::{SupervisedOutput, run_supervised},
};

/// 先按组件归一化指针，再检查是否在选择范围内；范围外不得做 canonicalize 或 stat。
fn pointer(base: &Path, raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return None;
    }
    let mut path = PathBuf::new();
    for c in base.join(raw).components() {
        match c {
            Component::ParentDir => {
                if !path.pop() {
                    return None;
                }
            }
            Component::CurDir => (),
            _ => path.push(c),
        }
    }
    #[cfg(target_os = "macos")]
    for alias in ["/var", "/tmp", "/etc"] {
        if path.starts_with(alias) {
            return Some(Path::new("/private").join(path.strip_prefix("/").ok()?));
        }
    }
    Some(path)
}

struct Scope<'a> {
    root: &'a Path,
    dev: u64,
    cancel: &'a AtomicBool,
    seen: HashSet<PathBuf>,
    stores: HashSet<PathBuf>,
    external: usize,
    incomplete: bool,
    rows: Vec<Value>,
}

impl Scope<'_> {
    fn allowed(&self, p: &Path) -> bool {
        p.starts_with(self.root)
            && !private(p)
            && !p.components().any(|c| c == Component::ParentDir)
    }
    fn metadata(&self, p: &Path) -> Option<fs::Metadata> {
        if !self.allowed(p) || canonical_no_symlink(p.to_str()?).ok()?.as_path() != p {
            return None;
        }
        let m = p.symlink_metadata().ok()?;
        if m.is_symlink() || m.dev() != self.dev || m.uid() != current_uid() {
            return None;
        }
        Some(m)
    }
    fn small(&self, p: &Path) -> Option<String> {
        let meta = self.metadata(p)?;
        if !meta.is_file() || meta.len() > 8192 {
            return None;
        }
        let mut f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
            .open(p)
            .ok()?;
        if f.metadata().ok()?.ino() != meta.ino() {
            return None;
        }
        let mut s = String::new();
        f.by_ref().take(8193).read_to_string(&mut s).ok()?;
        if s.len() > 8192 {
            return None;
        }
        Some(s.trim_end_matches(['\n', '\r']).to_owned())
    }
    fn absent_or_regular(&self, p: &Path) -> bool {
        self.allowed(p)
            && match p.symlink_metadata() {
                Ok(m) => m.is_file() && self.metadata(p).is_some(),
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
    }
    fn warn(&mut self, path: &Path) {
        if self.seen.insert(path.into()) {
            self.rows.push(item(
                name(path),
                "目录或 Git 归属未通过核验，未查询状态。",
                0,
                path,
                "warning",
                "登记异常",
            ))
        }
    }
    fn register(&mut self, path: &Path) {
        let marker = path.join(".git");
        let Some(m) = self.metadata(&marker) else {
            return self.warn(path);
        };
        let common = if m.is_dir() {
            marker.clone()
        } else {
            let Some(dir) = self
                .small(&marker)
                .and_then(|s| pointer(path, s.strip_prefix("gitdir: ")?))
            else {
                return self.warn(path);
            };
            if !self.allowed(&dir) {
                self.external += 1;
                self.warn(path);
                return;
            }
            let Some(parent) = dir
                .parent()
                .filter(|p| p.ends_with("worktrees"))
                .and_then(Path::parent)
            else {
                return self.warn(path);
            };
            if !parent.ends_with(".git") || !self.owned_link(path, &dir, parent) {
                return self.warn(path);
            }
            parent.to_owned()
        };
        if !self.stores.insert(common.clone()) {
            return;
        }
        let Some(primary) = common.parent().filter(|p| self.allowed(p)) else {
            return self.warn(path);
        };
        if !self.metadata(&common).is_some_and(|m| m.is_dir())
            || !self.metadata(primary).is_some_and(|m| m.is_dir())
        {
            return self.warn(path);
        }
        let trusted = self.safe_common(&common);
        let main = if trusted {
            rev(primary, &common, &common, self.cancel)
        } else {
            None
        };
        self.inspect(primary, &common, &common, main.as_deref(), trusted);
        let registered = common.join("worktrees");
        if !self.metadata(&registered).is_some_and(|m| m.is_dir()) {
            return;
        }
        let Ok(entries) = registered.read_dir() else {
            self.incomplete = true;
            return;
        };
        for e in entries {
            if self.cancel.load(Ordering::Relaxed) || self.rows.len() >= 250 {
                self.incomplete = true;
                break;
            }
            let Some(dir) = e.ok().map(|t| t.path()) else {
                self.incomplete = true;
                continue;
            };
            if !self.metadata(&dir).is_some_and(|m| m.is_dir()) {
                self.incomplete = true;
                continue;
            }
            let Some(dest) = self
                .small(&dir.join("gitdir"))
                .and_then(|s| pointer(&dir, &s))
            else {
                self.incomplete = true;
                continue;
            };
            if !self.allowed(&dest) {
                self.external += 1;
                continue;
            }
            let Some(other) = dest
                .parent()
                .filter(|p| self.allowed(p) && dest.ends_with(".git"))
            else {
                self.incomplete = true;
                continue;
            };
            if !self.owned_link(other, &dir, &common) {
                self.warn(other);
                continue;
            }
            self.inspect(other, &dir, &common, main.as_deref(), trusted)
        }
    }
    fn owned_link(&self, root: &Path, gitdir: &Path, common: &Path) -> bool {
        let marker = root.join(".git");
        self.metadata(root).is_some_and(|m| m.is_dir())
            && self.metadata(gitdir).is_some_and(|m| m.is_dir())
            && self
                .small(&marker)
                .and_then(|s| pointer(root, s.strip_prefix("gitdir: ")?))
                .as_deref()
                == Some(gitdir)
            && self
                .small(&gitdir.join("gitdir"))
                .and_then(|s| pointer(gitdir, &s))
                .as_deref()
                == Some(&marker)
            && self
                .small(&gitdir.join("commondir"))
                .and_then(|s| pointer(gitdir, &s))
                .as_deref()
                == Some(common)
    }
    fn safe_common(&self, root: &Path) -> bool {
        // 不解析外部替代对象库或通过软链跳出的 Git 存储。
        ["objects", "refs"]
            .iter()
            .all(|n| self.metadata(&root.join(n)).is_some_and(|m| m.is_dir()))
            && [
                "commondir",
                "objects/info/alternates",
                "objects/info/http-alternates",
            ]
            .iter()
            .all(|n| {
                root.join(n)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            })
            && self
                .metadata(&root.join("HEAD"))
                .is_some_and(|m| m.is_file())
            && self.safe_config(&root.join("config"))
            && self.safe_config(&root.join("config.worktree"))
            && self.absent_or_regular(&root.join("packed-refs"))
    }
    fn safe_config(&self, file: &Path) -> bool {
        if !self.absent_or_regular(file) {
            return false;
        }
        if !file.exists() {
            return true;
        }
        let Some(path) = file.to_str() else {
            return false;
        };
        matches!(
            run(
                Path::new("/"),
                None,
                &[
                    "config",
                    "--file",
                    path,
                    "--no-includes",
                    "--name-only",
                    "--get-regexp",
                    r"^(include(if)?\.|filter\..*\.(clean|process)$|core\.(worktree|attributesfile|excludesfile)$)"
                ],
                self.cancel
            ),
            Some((false, _))
        )
    }
    fn inspect(
        &mut self,
        path: &Path,
        gitdir: &Path,
        common: &Path,
        main: Option<&str>,
        trusted: bool,
    ) {
        if !self.seen.insert(path.to_owned()) || self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let primary = gitdir == common;
        let locked = gitdir.join("locked").symlink_metadata().is_ok();
        let allowed = trusted
            && (primary || self.safe_config(&gitdir.join("config.worktree")))
            && self
                .metadata(&gitdir.join("HEAD"))
                .is_some_and(|m| m.is_file())
            && self.absent_or_regular(&gitdir.join("index"));
        let git = |args: &[&str]| {
            if allowed {
                run(path, Some((gitdir, common)), args, self.cancel)
            } else {
                None
            }
        };
        let branch = if allowed {
            self.small(&gitdir.join("HEAD"))
                .and_then(|s| s.strip_prefix("ref: refs/heads/").map(String::from))
                .unwrap_or_else(|| "游离 HEAD".into())
        } else {
            "配置待核验".to_string()
        };
        let status = git(&[
            "status",
            "--porcelain=v1",
            "--no-renames",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=all",
        ]);
        let (clean, changes) = match status {
            Some((true, b)) => {
                let mut unknown = 0;
                let mut changed = 0;
                for s in b.split(|n| *n == 0).filter(|s| !s.is_empty()) {
                    if s.starts_with(b"??") {
                        unknown += 1
                    } else {
                        changed += 1
                    }
                }
                (
                    unknown + changed == 0,
                    format!("已跟踪变更 {changed} · 未跟踪 {unknown} 项"),
                )
            }
            _ => (false, "状态未能核实".into()),
        };
        let merged = if primary || !allowed {
            None
        } else {
            main.and_then(|head| {
                rev(path, gitdir, common, self.cancel)
                    .and_then(|h| git(&["merge-base", "--is-ancestor", &h, head]).map(|r| r.0))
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
            git(&[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ])
            .and_then(|(ok, v)| ok.then(|| v.split(|&x| x == 0).filter(|s| !s.is_empty()).count()))
        } else {
            None
        };
        let modules = path.join(".gitmodules").symlink_metadata().is_ok()
            || (clean
                && !primary
                && !matches!(git(&["ls-files","--stage","-z"]), Some((true,b)) if !b.split(|n| *n==0).any(|s|s.starts_with(b"160000 "))));
        let (size, gaps) = measure(path, self.cancel);
        let category = if locked {
            "已锁定"
        } else if !clean {
            "本地变更或状态未知"
        } else if primary {
            "主检出"
        } else if merged == Some(true) && ignored == Some(0) && gaps == 0 && !modules {
            "可复核"
        } else {
            "保留"
        };
        let mut detail = format!("{branch} · {relation} · {changes}");
        if let Some(n) = ignored {
            detail.push_str(&format!(" · 忽略项 {n}"))
        }
        if modules {
            detail.push_str(" · 子模块未单独核验")
        }
        if gaps > 0 {
            detail.push_str(" · 统计不完整")
        }
        self.rows.push(item(
            name(path),
            detail,
            size,
            path,
            if category == "可复核" {
                "review"
            } else {
                "protected"
            },
            category,
        ));
    }
}
fn run(
    path: &Path,
    identity: Option<(&Path, &Path)>,
    args: &[&str],
    cancel: &AtomicBool,
) -> Option<(bool, Vec<u8>)> {
    let mut cmd = Command::new("/usr/bin/git");
    cmd.current_dir(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "submodule.recurse=false",
        ]);
    if let Some((dir, common)) = identity {
        cmd.env("GIT_DIR", dir)
            .env("GIT_COMMON_DIR", common)
            .env("GIT_WORK_TREE", path);
    }
    cmd.args(args);
    let SupervisedOutput::Finished(output) =
        run_supervised(&mut cmd, Duration::from_secs(12), cancel).ok()?
    else {
        return None;
    };
    let code = output.status.code()?;
    (code <= 1 && output.stdout.len() < 8 * 1024 * 1024).then_some((code == 0, output.stdout))
}
fn rev(path: &Path, dir: &Path, common: &Path, cancel: &AtomicBool) -> Option<String> {
    let (true, s) = run(
        path,
        Some((dir, common)),
        &["rev-parse", "--verify", "HEAD"],
        cancel,
    )?
    else {
        return None;
    };
    let h = String::from_utf8(s).ok()?.trim().to_owned();
    ((h.len() == 40 || h.len() == 64) && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

pub fn scan(root: &Path, cancel: &AtomicBool) -> Value {
    let invalid = || json!({"items":[],"notes":["请选择可读取的非私密目录。"],"cancelled":false});
    if private(root) {
        return invalid();
    }
    let Some(root) = root.to_str().and_then(|s| canonical_no_symlink(s).ok()) else {
        return invalid();
    };
    if private(&root) || root.parent().is_none() || !root.is_dir() {
        return invalid();
    }
    let Ok(meta) = root.symlink_metadata() else {
        return invalid();
    };
    let mut scope = Scope {
        root: &root,
        dev: meta.dev(),
        cancel,
        seen: HashSet::new(),
        stores: HashSet::new(),
        external: 0,
        incomplete: false,
        rows: vec![],
    };
    let mut stack = vec![(root.clone(), 0)];
    let mut visited = 0;
    while let Some((p, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if visited >= 12000 || scope.rows.len() >= 250 {
            scope.incomplete = true;
            break;
        }
        visited += 1;
        if !scope.allowed(&p)
            || !p
                .symlink_metadata()
                .is_ok_and(|m| m.dev() == scope.dev && m.is_dir())
        {
            continue;
        }
        if p.join(".git").symlink_metadata().is_ok() && !scope.seen.contains(&p) {
            scope.register(&p)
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
            scope.rows.push(item(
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
        if depth >= 6 {
            scope.incomplete = true;
            continue;
        }
        let Ok(rd) = p.read_dir() else {
            scope.incomplete = true;
            continue;
        };
        for entry in rd {
            let Ok(e) = entry else {
                scope.incomplete = true;
                continue;
            };
            if !e.file_type().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let child = e.path();
            let n = name(&child);
            if (!n.starts_with('.') || n == ".talos")
                && !matches!(
                    n.as_str(),
                    "node_modules" | "target" | "venv" | "build" | "Library" | "vendor" | "dist"
                )
                && !private(&child)
            {
                stack.push((child, depth + 1))
            }
        }
    }
    scope
        .rows
        .sort_by_key(|v| std::cmp::Reverse(v["bytes"].as_u64().unwrap_or(0)));
    let mut notes=vec!["仅核查所选目录内的同卷 Git 登记和恢复资料，按本地主检出 HEAD 比较，不刷新远端。子模块需单独核验。".to_string()];
    if scope.external > 0 {
        notes.push(format!(
            "已跳过 {} 个范围外关联，未扫描其内容。关联工作树请明确选择共同父目录后再核查。",
            scope.external
        ))
    }
    if scope.incomplete {
        notes.push("有未扫描的子目录，建议缩小检查范围。".into())
    }
    json!({"items":scope.rows,"notes":notes,"cancelled":cancel.load(Ordering::Relaxed)})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_git(p: &Path, args: &[&str]) {
        assert!(
            Command::new("/usr/bin/git")
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(p)
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid"
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    }
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let main = base.join("repo");
        let side = base.join("hiddenbranch");
        fs::create_dir(&main).unwrap();
        test_git(&main, &["init", "-q"]);
        test_git(&main, &["commit", "-qm", "first", "--allow-empty"]);
        test_git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "alsooutside",
                side.to_str().unwrap(),
            ],
        );
        (tmp, main, side)
    }
    #[test]
    fn repo_has_untracked_changes() {
        let d = tempfile::tempdir().unwrap();
        test_git(d.path(), &["init", "-q"]);
        fs::write(d.path().join("local.txt"), "test").unwrap();
        let r = scan(d.path(), &AtomicBool::new(false));
        assert_eq!(r["items"][0]["level"], "protected");
        assert!(
            r["items"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("未跟踪 1"),
            "{r}"
        );
    }
    #[test]
    fn in_scope_and_external_and_ignored_submodule() {
        let (t, main, side) = fixture();
        let c = AtomicBool::new(false);
        let top = scan(&main, &c);
        assert_eq!(top["items"].as_array().unwrap().len(), 1, "{top}");
        assert!(
            !top.to_string().contains("hiddenbranch") && !top.to_string().contains("alsooutside")
        );
        assert!(top["notes"].to_string().contains("1 个范围外"));
        let isolated = scan(&side, &c);
        assert!(!isolated.to_string().contains(main.to_str().unwrap()));
        let all = scan(t.path(), &c);
        assert!(
            all["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["category"] == "可复核"),
            "{all}"
        );
        fs::write(side.join(".gitmodules"), "").unwrap();
        let r = scan(t.path(), &c);
        assert!(
            !r["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|it| it["category"] == "可复核"),
            "{r}"
        );
    }
    #[test]
    fn detached_root_and_symlinked_registration_are_rejected() {
        let (t, main, side) = fixture();
        let dir = main.join(".git/worktrees/hiddenbranch");
        let f = dir.join("gitdir");
        fs::rename(&f, dir.join("real-gitdir")).unwrap();
        std::os::unix::fs::symlink("real-gitdir", &f).unwrap();
        let result = scan(t.path(), &AtomicBool::new(false));
        assert!(!result.to_string().contains("可复核"));
        let damaged = scan(&side, &AtomicBool::new(false));
        assert!(!damaged.to_string().contains("alsooutside"));
    }
    #[test]
    fn reject_different_worktree_owner_and_filters() {
        let (t, main, side) = fixture();
        fs::write(side.join(".git"), "gitdir: ../missing\n").unwrap();
        test_git(&main, &["config", "filter.test.clean", "false"]);
        let r = scan(t.path(), &AtomicBool::new(false));
        assert!(!r.to_string().contains("可复核"), "{r}");
        assert!(
            r.to_string().contains("登记异常") && r.to_string().contains("未能核实"),
            "{r}"
        );
    }
}
