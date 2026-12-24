//! 局部重复文件分析。只有已签名的单文件计划可进入 APFS 交换事务。
use crate::{space, user_home};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use talos_protocol::{ExecutionItemResult, FileSnapshot, ItemStatus, PlanItem};
use talos_security::{
    SecurityError,
    fs_guard::{canonical_no_symlink, capture_snapshot, current_uid},
    protection,
};

fn invalid(s: &str) -> SecurityError {
    SecurityError::InvalidPlan(s.into())
}
fn denied(s: &str) -> SecurityError {
    SecurityError::PermissionViolation(s.into())
}

fn excluded(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    let name = name.to_lowercase();
    name.starts_with('.')
        || name.contains("sanctum")
        || name.contains("confidential")
        || name.ends_with(".photoslibrary")
        || name.ends_with(".framework")
        || name.ends_with(".xcassets")
        || name.ends_with(".git")
        || name.ends_with(".xpc")
        || matches!(
            name.as_str(),
            "node_modules"
                | "system"
                | "library"
                | "target"
                | "venv"
                | "vendor"
                | "src"
                | "sources"
                | "source"
                | "交付"
                | "发布"
                | "备份"
        )
        || protection::is_protected_entry(path)
}

fn checked_path(raw: &str, root: &Path, custom: &[String]) -> Result<PathBuf, SecurityError> {
    let p = canonical_no_symlink(raw)?;
    if !p.starts_with(root)
        || p == root
        || p.ancestors().take_while(|a| *a != root).any(excluded)
        || protection::reason(&p, &user_home(), custom).is_some()
    {
        return Err(denied("目录已保护，禁止处理。"));
    }
    Ok(p)
}

fn open_regular(p: &Path) -> io::Result<File> {
    #[cfg(not(target_os = "macos"))]
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    #[cfg(target_os = "macos")]
    let flags = libc::O_NONBLOCK | libc::O_NOFOLLOW_ANY;
    let f = OpenOptions::new().read(true).custom_flags(flags).open(p)?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != current_uid() || m.mode() & 0o7111 != 0 {
        return Err(io::Error::other(
            "仅处理本人拥有且非可执行的单链接普通文件。",
        ));
    }
    Ok(f)
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "操作已取消。")
}

fn hash(file: &mut File, expected: u64, cancel: &AtomicBool) -> io::Result<String> {
    file.rewind()?;
    let mut bytes = vec![0u8; 256 * 1024];
    let mut sha = Sha256::new();
    let mut first = true;
    let mut remaining = expected;
    // 文件被并发追加时也只读取预期的长度，不能任由写入方拖住结算。
    while remaining > 0 {
        if cancel.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        let limit = remaining.min(bytes.len() as u64) as usize;
        let n = file.read(&mut bytes[..limit])?;
        if n == 0 {
            return Err(io::Error::other("文件长度变化。"));
        }
        remaining -= n as u64;
        if first && bytes[..n].starts_with(b"SQLite format 3\0") {
            return Err(io::Error::other("数据库不参与去重。"));
        }
        first = false;
        sha.update(&bytes[..n]);
    }
    if file.metadata()?.len() != expected {
        return Err(io::Error::other("文件长度变化。"));
    }
    Ok(hex::encode(sha.finalize()))
}

// 只容忍 lsof 对无关挂载点或 UID 的告警，遇到 status error 等异常一律视为状态不明。
fn lsof_stderr_acceptable(stderr: &[u8]) -> bool {
    if stderr.is_empty() {
        return true;
    }
    String::from_utf8_lossy(stderr).lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty()
            || trimmed.starts_with("lsof: WARNING:")
            || trimmed.starts_with("lsof: no pwd entry")
    })
}

// 仅查询目标文件路径（分批），不扫描全系统进程；状态不明时返回 None 以保持保守语义。
fn open_paths(
    targets: &[&Path],
    cancel: &AtomicBool,
    ignore_own: bool,
) -> Option<HashSet<PathBuf>> {
    use talos_security::supervisor::{SupervisedOutput, run_supervised};
    let mut seen = HashSet::new();
    let unique: Vec<&Path> = targets
        .iter()
        .copied()
        .filter(|p| seen.insert(*p))
        .collect();
    if unique.is_empty() {
        return Some(HashSet::new());
    }
    let mut files = HashSet::new();
    for batch in unique.chunks(64) {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let mut command = std::process::Command::new("/usr/sbin/lsof");
        command.args(["-nP", "-F0pn", "--"]);
        command.args(batch);
        let SupervisedOutput::Finished(output) =
            run_supervised(&mut command, std::time::Duration::from_secs(6), cancel).ok()?
        else {
            return None;
        };
        // macOS 上 lsof 在目标文件均未被打开时返回退出码 1 且 stdout 为空。
        if !matches!(output.status.code(), Some(0) | Some(1))
            || !lsof_stderr_acceptable(&output.stderr)
            || output.stdout.len() >= 8 * 1024 * 1024
        {
            return None;
        }
        let mut own = false;
        for field in output.stdout.split(|c| *c == 0) {
            let field = field.strip_prefix(b"\n").unwrap_or(field);
            if let Some(pid) = field.strip_prefix(b"p") {
                own = std::str::from_utf8(pid).ok()?.parse::<u32>().ok()? == std::process::id();
            } else if let Some(path) = field.strip_prefix(b"n")
                && path.starts_with(b"/")
                && !(ignore_own && own)
            {
                files.insert(PathBuf::from(std::ffi::OsStr::from_bytes(path)));
            }
        }
    }
    Some(files)
}

struct Candidate {
    path: PathBuf,
    snapshot: FileSnapshot,
    space: space::Allocation,
    attributes: Option<String>,
    reason: Option<&'static str>,
}

fn metadata_ok(s: &FileSnapshot, m: &fs::Metadata) -> bool {
    m.is_file()
        && m.dev() == s.dev
        && m.ino() == s.ino
        && m.size() == s.size
        && m.mtime() == s.mtime_secs
        && m.mtime_nsec() == s.mtime_nanos
        && m.nlink() == 1
}

fn inspect(
    p: &Path,
    cancel: &AtomicBool,
    active: &Option<HashSet<PathBuf>>,
) -> Option<(String, Candidate)> {
    let snapshot = capture_snapshot(p).ok()?;
    let mut file = open_regular(p).ok()?;
    let m = file.metadata().ok()?;
    if !metadata_ok(&snapshot, &m) {
        return None;
    }
    let attributes = platform::fingerprint(&file).ok();
    let space = space::allocation(p, &m);
    let reason = if active.is_none() {
        Some("无法确认文件占用状态，仅供查看。")
    } else if active.as_ref()?.contains(p) {
        Some("文件正在使用。")
    } else if space.clone_id.is_none() || space.exclusive.is_none() {
        Some("此卷无法确认 APFS 共享信息。")
    } else if attributes.is_none() {
        Some("扩展权限或文件属性不兼容。")
    } else {
        None
    };
    let sha = hash(&mut file, snapshot.size, cancel).ok()?;
    if !metadata_ok(&snapshot, &file.metadata().ok()?) || capture_snapshot(p).ok()? != snapshot {
        return None;
    }
    Some((
        sha,
        Candidate {
            path: p.into(),
            snapshot,
            space,
            attributes,
            reason,
        },
    ))
}

/// 不跨卷，不跟随链接，跳过受保护目录。先按长度筛选，再流式计算摘要。
pub fn scan_duplicates(
    raw_root: &str,
    min_bytes: u64,
    custom: &[String],
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<PlanItem>, SecurityError> {
    let root = canonical_no_symlink(raw_root)?;
    let meta = fs::symlink_metadata(&root)?;
    if !meta.is_dir() || root.parent().is_none() {
        return Err(SecurityError::InvalidPath("请选择要分析的文件夹。".into()));
    }
    if root.ancestors().any(protection::is_protected_entry)
        || protection::custom_matches(&root, custom)
    {
        return Err(denied("选中的目录受保护。"));
    }
    let dev = meta.dev();
    let mut by_size = BTreeMap::<u64, Vec<PathBuf>>::new();
    let mut leftover_staging = Vec::<(PathBuf, fs::Metadata)>::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(vec![]);
        }
        let Ok(iter) = fs::read_dir(&dir) else {
            continue;
        };
        for e in iter.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(vec![]);
            }
            let path = e.path();
            if path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with(".orbit-share-"))
            {
                // 仅报告崩溃或冲突后遗留的暂存文件，绝不自动删除。
                if let Ok(m) = fs::symlink_metadata(&path)
                    && m.dev() == dev
                    && !m.is_symlink()
                    && m.is_file()
                {
                    leftover_staging.push((path, m));
                }
                continue;
            }
            if excluded(&path) {
                continue;
            }
            let Ok(m) = fs::symlink_metadata(&path) else {
                continue;
            };
            if m.dev() != dev || m.is_symlink() {
                continue;
            }
            if m.is_dir() {
                if !protection::custom_matches(&path, custom) {
                    dirs.push(path);
                }
            } else if m.is_file()
                && m.nlink() == 1
                && m.uid() == current_uid()
                && m.len() >= min_bytes.max(1)
                && m.blocks() > 0
            {
                by_size.entry(m.len()).or_default().push(path)
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    by_size.retain(|_, members| members.len() > 1);
    let mut result = vec![];
    for (staging_path, staging_meta) in leftover_staging {
        let title = staging_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        result.push(PlanItem {
            id: format!(
                "duplicate-staging-{}-{}",
                staging_meta.dev(),
                staging_meta.ino()
            ),
            title,
            category: "遗留暂存文件".into(),
            group: None,
            path: Some(staging_path.to_string_lossy().into_owned()),
            bytes: 0,
            protected: true,
            selected_by_default: false,
            requires_admin: false,
            reason: Some(
                "检测到上次去重中断遗留的隐藏暂存文件，请核对后手动处理（未自动删除）。".into(),
            ),
            snapshot: None,
            metadata: json!({
                "kind": "leftoverStaging",
                "fileBytes": staging_meta.len(),
                "root": root,
            }),
        });
    }
    if by_size.is_empty() {
        result.sort_by(|a, b| a.path.cmp(&b.path));
        return Ok(result);
    }
    let candidate_paths: Vec<&Path> = by_size
        .values()
        .flat_map(|members| members.iter().map(PathBuf::as_path))
        .collect();
    let active = open_paths(&candidate_paths, cancel, false);
    for paths in by_size.into_values() {
        let mut groups = BTreeMap::<String, Vec<Candidate>>::new();
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                return Ok(vec![]);
            }
            let Some(s) = path.to_str() else { continue };
            if checked_path(s, &root, custom).is_err() {
                continue;
            }
            if let Some((key, candidate)) = inspect(&path, cancel, &active) {
                groups.entry(key).or_default().push(candidate)
            }
        }
        for (sha, mut group) in groups.into_iter().filter(|(_, g)| g.len() > 1) {
            // 优先复用已有克隆及未占用的路径。保留文件永不列为替换对象。
            group.sort_by_key(|c| (c.reason.is_some(), c.space.exclusive, c.path.clone()));
            let source = &group[0];
            for other in group.iter().skip(1) {
                let info = other.space;
                let issue = source.reason.or(other.reason).or_else(|| {
                    if source.space.clone_id == info.clone_id
                        || info.exclusive != Some(info.allocated)
                    {
                        Some("存在共享数据块，跳过重复优化。")
                    } else if source.attributes != other.attributes {
                        Some("权限或扩展属性不同，仅供查看。")
                    } else {
                        None
                    }
                });
                let id = format!("duplicate-{}-{}", other.snapshot.dev, other.snapshot.ino);
                let backup = source.snapshot.path.clone();
                let title = other
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                result.push(PlanItem{
                    id,title,category:"SHA-256 重复文件".into(),group:Some(backup.clone()),
                    path:Some(other.snapshot.path.clone()),bytes:if issue.is_none(){info.exclusive.unwrap_or(0)}else{0},
                    protected:issue.is_some(),selected_by_default:false,requires_admin:false,
                    reason:Some(issue.map(str::to_owned).unwrap_or_else(||format!("与 {backup} 共享 APFS 数据块，保留两个独立路径。"))),
                    snapshot:Some(other.snapshot.clone()),
                    metadata:json!({"sourcePath":backup,"sha256":sha,"sourceSnapshot":source.snapshot,"fileBytes":info.logical,
                        "root":root,"attributes":other.attributes,"allocatedBytes":info.allocated,"sharedBytes":info.allocated.saturating_sub(info.exclusive.unwrap_or(info.allocated))}),
                });
            }
        }
    }
    result.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Ok(result)
}

pub fn execute_duplicate(item: &PlanItem, custom: &[String]) -> ExecutionItemResult {
    execute_duplicate_cancellable(item, custom, &AtomicBool::new(false))
}

enum Outcome {
    Applied,
    Preserved(String),
}

pub fn execute_duplicate_cancellable(
    item: &PlanItem,
    custom: &[String],
    cancel: &AtomicBool,
) -> ExecutionItemResult {
    let mut result = ExecutionItemResult {
        id: item.id.clone(),
        title: item.title.clone(),
        status: ItemStatus::Skipped,
        bytes: 0,
        message: String::new(),
    };
    match execute(item, custom, cancel) {
        Ok(Outcome::Preserved(message)) => {
            result.status = ItemStatus::Partial;
            result.message = message;
        }
        Ok(Outcome::Applied) => {
            result.status = ItemStatus::Success;
            result.bytes = item.bytes;
            result.message = "已验证共享块及文件摘要，两个路径均保留。".into();
        }
        Err(e) => {
            if matches!(&e, SecurityError::Io(err) if err.kind()==io::ErrorKind::Interrupted && cancel.load(Ordering::Acquire))
            {
                result.status = ItemStatus::Cancelled;
            } else if matches!(e, SecurityError::Io(_)) {
                result.status = ItemStatus::Failed;
            }
            result.message = e.to_string();
        }
    }
    result
}

fn execute(
    item: &PlanItem,
    custom: &[String],
    cancel: &AtomicBool,
) -> Result<Outcome, SecurityError> {
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled().into());
    }
    if item.protected || item.bytes == 0 {
        return Err(denied("不可操作的重复文件。"));
    }
    let field = |k: &str| {
        item.metadata[k]
            .as_str()
            .ok_or_else(|| invalid("去重计划不完整。"))
    };
    let target = item
        .snapshot
        .as_ref()
        .ok_or_else(|| invalid("缺少目标快照。"))?;
    let source: FileSnapshot = serde_json::from_value(item.metadata["sourceSnapshot"].clone())?;
    let root = canonical_no_symlink(field("root")?)?;
    let src = checked_path(&source.path, &root, custom)?;
    let dst = checked_path(&target.path, &root, custom)?;
    if source.path != field("sourcePath")?
        || item.path.as_ref() != Some(&target.path)
        || source.dev != target.dev
        || source.dev != fs::metadata(&root)?.dev()
        || source.ino == target.ino
        || source.size != target.size
        || capture_snapshot(&src)? != source
        || capture_snapshot(&dst)? != *target
    {
        return Err(invalid("文件或路径已改变，请重新扫描。"));
    }
    let current = space::allocation(&dst, &fs::symlink_metadata(&dst)?);
    if current.exclusive != Some(item.bytes)
        || current.allocated != item.bytes
        || current.clone_id.is_none()
    {
        return Err(invalid("目标的独占块已改变。"));
    }
    let handles = open_paths(&[src.as_path(), dst.as_path()], cancel, false);
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled().into());
    }
    let handles = handles.ok_or_else(|| denied("无法确认文件占用状态。"))?;
    if handles.contains(&src) || handles.contains(&dst) {
        return Err(denied("文件正在使用，请稍后再试。"));
    }
    platform::replace(
        &src,
        &dst,
        &source,
        target,
        field("attributes")?,
        field("sha256")?,
        cancel,
    )
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;
    pub fn fingerprint(_: &File) -> io::Result<String> {
        Err(io::Error::other("仅支持 macOS。"))
    }
    pub fn replace(
        _: &Path,
        _: &Path,
        _: &FileSnapshot,
        _: &FileSnapshot,
        _: &str,
        _: &str,
        _: &AtomicBool,
    ) -> Result<Outcome, SecurityError> {
        Err(denied("仅支持本地 APFS。"))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::{CStr, CString, c_void};
    use std::os::fd::{AsRawFd, RawFd};
    use std::ptr::null_mut;

    unsafe extern "C" {
        fn acl_get_fd(fd: RawFd) -> *mut c_void;
        fn acl_free(acl: *mut c_void) -> i32;
    }

    fn ok(rc: i32) -> io::Result<()> {
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn full_sync(file: &File) -> io::Result<()> {
        // APFS 上 fsync/sync_all 不保证落盘到物理介质，优先调用 F_FULLFSYNC，失败时回退 sync_all。
        let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
        if rc == 0 { Ok(()) } else { file.sync_all() }
    }

    fn info(f: &File) -> io::Result<libc::stat> {
        let mut s = std::mem::MaybeUninit::uninit();
        unsafe {
            ok(libc::fstat(f.as_raw_fd(), s.as_mut_ptr()))?;
            Ok(s.assume_init())
        }
    }

    /// 只处理无额外 ACL 和文件标志的文件；逐个比对包括资源分支在内的属性。
    pub(super) fn fingerprint(file: &File) -> io::Result<String> {
        let stat = info(file)?;
        if stat.st_flags != 0 {
            return Err(io::Error::other("文件带有特殊标记。"));
        }
        let fd = file.as_raw_fd();
        let acl = unsafe { acl_get_fd(fd) };
        if !acl.is_null() {
            unsafe { acl_free(acl) };
            return Err(io::Error::other("文件设有访问控制表。"));
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ENOENT) {
            return Err(error);
        }
        let mut h = Sha256::new();
        h.update(stat.st_mode.to_le_bytes());
        h.update(stat.st_uid.to_le_bytes());
        h.update(stat.st_gid.to_le_bytes());
        let mut buf = [0u8; 8192];
        let len = unsafe { libc::flistxattr(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if len < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut names: Vec<_> = buf[..len as usize]
            .split(|b| *b == 0)
            .filter(|n| !n.is_empty())
            .collect();
        names.sort_unstable();
        for name in names {
            let key = CString::new(name)?;
            let len = unsafe { libc::fgetxattr(fd, key.as_ptr(), null_mut(), 0, 0, 0) };
            if !(0..=1024 * 1024).contains(&len) {
                return Err(io::Error::other("扩展属性不可验证。"));
            }
            let mut value = vec![0u8; len as usize];
            let read = unsafe {
                libc::fgetxattr(
                    fd,
                    key.as_ptr(),
                    value.as_mut_ptr().cast(),
                    value.len(),
                    0,
                    0,
                )
            };
            if read != len {
                return Err(io::Error::other("扩展属性变化。"));
            }
            h.update(key.to_bytes_with_nul());
            h.update(len.to_le_bytes());
            h.update(value);
        }
        Ok(hex::encode(h.finalize()))
    }

    fn dates(file: &File) -> io::Result<[i64; 6]> {
        let s = info(file)?;
        Ok([
            s.st_birthtime,
            s.st_birthtime_nsec,
            s.st_mtime,
            s.st_mtime_nsec,
            s.st_atime,
            s.st_atime_nsec,
        ])
    }
    fn restore_dates(file: &File, mut times: [i64; 6]) -> io::Result<()> {
        let mut attr = libc::attrlist {
            bitmapcount: 5,
            reserved: 0,
            commonattr: libc::ATTR_CMN_CRTIME | libc::ATTR_CMN_MODTIME | libc::ATTR_CMN_ACCTIME,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        unsafe {
            ok(libc::fsetattrlist(
                file.as_raw_fd(),
                (&raw mut attr).cast(),
                times.as_mut_ptr().cast(),
                std::mem::size_of_val(&times),
                0,
            ))
        }
    }
    fn identity(dir: RawFd, leaf: &CStr) -> io::Result<(u64, u16)> {
        let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
        unsafe {
            ok(libc::fstatat(
                dir,
                leaf.as_ptr(),
                s.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            ))?;
            let st = s.assume_init();
            Ok((st.st_ino, st.st_nlink))
        }
    }
    fn swap(dir: RawFd, name: &CStr, temp: &CStr) -> io::Result<()> {
        unsafe {
            ok(libc::renameatx_np(
                dir,
                name.as_ptr(),
                dir,
                temp.as_ptr(),
                libc::RENAME_SWAP,
            ))
        }
    }
    fn unlink_checked(dir: RawFd, leaf: &CStr, ino: u64, watch: &ChangeWatch) -> io::Result<()> {
        if identity(dir, leaf)? != (ino, 1) || !watch.quiet() {
            return Err(io::Error::other("暂存文件身份变化，保留现场。"));
        }
        unsafe { ok(libc::unlinkat(dir, leaf.as_ptr(), 0)) }
    }

    // flock 不能拦住未参与协作的写入方。持续监视文件本身，避免两次采样之间的
    // 短暂改写被当成“从未修改”。RENAME_SWAP 本身会触发 NOTE_DELETE，路径和链接另行校验。
    struct ChangeWatch(std::os::fd::OwnedFd);
    impl ChangeWatch {
        fn new() -> io::Result<Self> {
            use std::os::fd::FromRawFd;
            let fd = unsafe { libc::kqueue() };
            ok(fd)?;
            let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
            ok(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
            Ok(Self(owned))
        }
        fn add(&self, file: &File) -> io::Result<()> {
            let event = libc::kevent {
                ident: file.as_raw_fd() as usize,
                filter: libc::EVFILT_VNODE,
                flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR,
                fflags: libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_REVOKE | libc::NOTE_LINK,
                data: 0,
                udata: null_mut(),
            };
            ok(unsafe {
                libc::kevent(
                    self.0.as_raw_fd(),
                    &event,
                    1,
                    null_mut(),
                    0,
                    std::ptr::null(),
                )
            })
        }
        fn quiet(&self) -> bool {
            let timeout = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
            let rc = unsafe {
                libc::kevent(
                    self.0.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    event.as_mut_ptr(),
                    1,
                    &timeout,
                )
            };
            rc == 0
        }
    }

    #[cfg(test)]
    thread_local! {
        pub(super) static FORCE_ROLLBACK:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};
        pub(super) static INJECT:std::cell::Cell<&'static str>=const {std::cell::Cell::new("")};
    }

    pub(super) fn replace(
        src: &Path,
        dst: &Path,
        source: &FileSnapshot,
        target: &FileSnapshot,
        attributes: &str,
        sha: &str,
        cancel: &AtomicBool,
    ) -> Result<Outcome, SecurityError> {
        let mut left = open_regular(src)?;
        let mut right = open_regular(dst)?;
        let watch = ChangeWatch::new()?;
        let expected_dates = dates(&right)?;
        for (file, snap) in [(&mut left, source), (&mut right, target)] {
            ok(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) })?;
            watch.add(file)?;
            if !metadata_ok(snap, &file.metadata()?)
                || fingerprint(file)? != attributes
                || hash(file, snap.size, cancel)? != sha
            {
                return Err(invalid("文件内容、权限或属性已改变。"));
            }
        }
        let parent = dst.parent().ok_or_else(|| invalid("目标目录无效。"))?;
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
            .open(parent)?;
        let fd = dir.as_raw_fd();
        let dest = CString::new(
            dst.file_name()
                .ok_or_else(|| invalid("目标文件名为空。"))?
                .as_bytes(),
        )
        .map_err(|_| invalid("文件名无效。"))?;
        let temp_name = format!(".orbit-share-{:032x}", rand::random::<u128>());
        let tmp = CString::new(temp_name.as_bytes()).unwrap();
        let tmp_path = parent.join(&temp_name);
        let preserve = |reason: &str| {
            Ok(Outcome::Preserved(format!(
                "{reason} 已停止本项，不再移除任何版本。请在访达核对目标 {} 和暂存路径 {}（隐藏文件），来源 {}。",
                dst.display(),
                tmp_path.display(),
                src.display()
            )))
        };
        if cancel.load(Ordering::Acquire) {
            return Err(cancelled().into());
        }
        if identity(fd, &dest)? != (target.ino, 1) || !watch.quiet() {
            return Err(invalid("文件已改变。"));
        }
        ok(unsafe { libc::fclonefileat(left.as_raw_fd(), fd, tmp.as_ptr(), 0) })?;
        // 从创建暂存文件起，未验证的结果一律标为部分完成，留下可定位的路径。
        let prepare = || -> Result<_, SecurityError> {
            let (ino, links) = identity(fd, &tmp)?;
            if links != 1 || ino == source.ino || ino == target.ino {
                return Err(invalid("暂存文件身份异常。"));
            }
            let clone = open_regular(&tmp_path)?;
            ok(unsafe { libc::flock(clone.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) })?;
            watch.add(&clone)?;
            if clone.metadata()?.ino() != ino || fingerprint(&clone)? != attributes {
                return Err(invalid("克隆属性变化。"));
            }
            restore_dates(&clone, expected_dates)?;
            full_sync(&clone)?;
            Ok((clone, ino))
        };
        let Ok((mut clone, new_ino)) = prepare() else {
            return preserve("未能确认暂存文件的身份或属性。");
        };
        let mut clone_snapshot = target.clone();
        clone_snapshot.ino = new_ino;
        // 每次交换及移除前均核对路径映射、句柄、链接数、时间、权限和变更事件。
        let stable =
            |swapped: bool, left: &File, right: &File, clone: &File| -> Result<(), SecurityError> {
                let (current, staged) = if swapped {
                    (new_ino, target.ino)
                } else {
                    (target.ino, new_ino)
                };
                let same = |path: &Path, ino: u64| {
                    fs::symlink_metadata(path)
                        .is_ok_and(|m| m.is_file() && m.dev() == target.dev && m.ino() == ino)
                };
                if identity(fd, &dest)? != (current, 1)
                    || identity(fd, &tmp)? != (staged, 1)
                    || !same(dst, current)
                    || !same(&tmp_path, staged)
                    || capture_snapshot(src)? != *source
                    || !metadata_ok(source, &left.metadata()?)
                    || !metadata_ok(target, &right.metadata()?)
                    || !metadata_ok(&clone_snapshot, &clone.metadata()?)
                    || fingerprint(left)? != attributes
                    || fingerprint(right)? != attributes
                    || fingerprint(clone)? != attributes
                    || dates(right)?[..4] != expected_dates[..4]
                    || dates(clone)?[..4] != expected_dates[..4]
                    || !watch.quiet()
                {
                    return Err(invalid("检测到文件写入、属性变化或路径冲突。"));
                }
                Ok(())
            };
        let hash_result = hash(&mut clone, target.size, cancel);
        if stable(false, &left, &right, &clone).is_err() {
            return preserve("交换前检测到文件变化。");
        }
        if hash_result
            .as_ref()
            .is_err_and(|e| e.kind() != io::ErrorKind::Interrupted)
            || hash_result.as_ref().is_ok_and(|actual| actual != sha)
        {
            return preserve("暂存文件摘要无法确认。");
        }
        #[cfg(test)]
        if INJECT.get() == "cancel-before" {
            cancel.store(true, Ordering::Release);
        }
        let exchange = if cancel.load(Ordering::Acquire) || hash_result.is_err() {
            Err(cancelled())
        } else {
            swap(fd, &dest, &tmp)
        };
        if let Err(err) = exchange {
            if stable(false, &left, &right, &clone).is_err()
                || unlink_checked(fd, &tmp, new_ino, &watch).is_err()
            {
                return preserve("未交换，暂存文件状态不明。");
            }
            return Err(err.into());
        }

        // 交换已完成。此时的取消只影响后续项目，当前项目一定要完成验证或安全保留。
        let settle = AtomicBool::new(false);
        #[cfg(test)]
        match INJECT.get() {
            "edited-new" => fs::write(dst, b"new edit").unwrap(),
            "edited-original" => fs::write(&tmp_path, b"original edit").unwrap(),
            "cancel-after" => cancel.store(true, Ordering::Release),
            _ => (),
        }
        let verify =
            |swapped: bool, right: &mut File, clone: &mut File| -> Result<(), SecurityError> {
                if hash(clone, target.size, &settle)? != sha
                    || hash(right, target.size, &settle)? != sha
                {
                    return Err(invalid("文件内容已变化。"));
                }
                // 先做耗时摘要，再检查外部打开句柄与文件身份，缩短检查和处理之间的窗口。
                let handles = open_paths(&[src, dst, tmp_path.as_path()], &settle, true)
                    .ok_or_else(|| denied("无法确认外部文件占用。"))?;
                if [src, dst, tmp_path.as_path()]
                    .iter()
                    .any(|p| handles.contains(*p))
                {
                    return Err(denied("事务期间文件被其他进程打开。"));
                }
                stable(swapped, &left, right, clone)
            };
        let shared = || -> io::Result<bool> {
            let a = space::allocation(src, &left.metadata()?);
            let b = space::allocation(dst, &fs::symlink_metadata(dst)?);
            Ok(b.exclusive == Some(0) && a.clone_id.is_some() && a.clone_id == b.clone_id)
        };
        let verified = shared().unwrap_or(false) && full_sync(&dir).is_ok();
        #[cfg(test)]
        let verified = verified && !FORCE_ROLLBACK.get() && INJECT.get() != "edited-rollback";
        if let Err(e) = verify(true, &mut right, &mut clone) {
            return preserve(&format!("交换后未能确认完整性：{e}"));
        }
        if !verified {
            // 只回滚两份均未变化的技术失败。换回后再次核验，绝不按 inode 单独判断能否清除。
            if swap(fd, &dest, &tmp).is_err() {
                return preserve("无法安全回滚。");
            }
            #[cfg(test)]
            if INJECT.get() == "edited-rollback" {
                fs::write(&tmp_path, b"edit during rollback").unwrap();
            }
            if full_sync(&dir).is_err()
                || verify(false, &mut right, &mut clone).is_err()
                || unlink_checked(fd, &tmp, new_ino, &watch).is_err()
            {
                return preserve("已换回原件，检测到回滚期间的写入或路径变化。");
            }
            return Err(io::Error::other("共享状态或持久性校验未通过，已回滚。").into());
        }
        #[cfg(test)]
        if INJECT.get() == "edited-late" {
            fs::write(&tmp_path, b"last edit").unwrap();
        }
        if unlink_checked(fd, &tmp, target.ino, &watch).is_err() {
            return preserve("原件暂存路径发生变化。");
        }
        Ok(Outcome::Applied)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().canonicalize().unwrap();
        let a = root.join("a.bin");
        let b = root.join("b.bin");
        for p in [&a, &b] {
            fs::write(p, [79; 65536]).unwrap();
        }
        (td, a, b)
    }
    fn scan(td: &tempfile::TempDir) -> Vec<PlanItem> {
        scan_duplicates(
            td.path().to_str().unwrap(),
            1,
            &[],
            &Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
    }
    #[test]
    fn duplicate_filter_rejects_links_databases_secrets_and_changed_files() {
        let (td, a, b) = sample();
        for f in ["db.sqlite", "main.rs", "api.key", ".hidden", "vault.ontos"] {
            fs::write(td.path().join(f), [79; 65536]).unwrap();
        }
        std::os::unix::fs::symlink(&a, td.path().join("sym")).unwrap();
        let hard = td.path().join("hard");
        fs::write(&hard, [79; 65536]).unwrap();
        fs::hard_link(&hard, td.path().join("link")).unwrap();
        let plan = scan(&td);
        assert_eq!(plan.len(), 1);
        let item = &plan[0];
        assert!(!item.protected, "{:?}", item.reason);
        assert!(!item.selected_by_default);
        assert_ne!(
            execute_duplicate(item, &[b.to_string_lossy().into_owned()]).status,
            ItemStatus::Success
        );
        fs::write(&b, [4; 65536]).unwrap();
        assert_ne!(execute_duplicate(item, &[]).status, ItemStatus::Success);
        assert_eq!(fs::read(&b).unwrap(), vec![4; 65536]);
    }
    #[test]
    fn clones_share_blocks_and_later_changes_are_independent() {
        let (d, a, b) = sample();
        let cancel = Arc::new(AtomicBool::new(false));
        let before = crate::scan_directory(d.path().to_str().unwrap(), &cancel).unwrap();
        assert_eq!(before.total_bytes, 131072);
        assert_eq!(before.total_exclusive_bytes, 131072);
        let pair = scan(&d);
        assert_eq!(pair.len(), 1);
        let result = execute_duplicate(&pair[0], &[]);
        assert_eq!(
            result.status,
            ItemStatus::Success,
            "{:?} {:?}",
            pair[0].reason,
            result
        );
        let after = crate::scan_directory(d.path().to_str().unwrap(), &cancel).unwrap();
        assert_eq!(after.total_bytes, 65536);
        assert_eq!(after.total_shared_bytes, 65536);
        assert_eq!(after.total_allocated_bytes, 131072);
        assert_eq!(after.total_exclusive_bytes, 0);
        assert_ne!(a.metadata().unwrap().ino(), b.metadata().unwrap().ino());
        assert_eq!(
            b.metadata().unwrap().mtime_nsec(),
            pair[0].snapshot.as_ref().unwrap().mtime_nanos
        );
        assert!(scan(&d).iter().all(|r| r.protected && r.bytes == 0));
        fs::write(&b, b"after").unwrap();
        assert_eq!(fs::read(&a).unwrap(), vec![79; 65536]);
    }
    #[test]
    fn failure_after_exchange_restores_original_inode() {
        let (td, _a, b) = sample();
        let inode = b.metadata().unwrap().ino();
        let pair = scan(&td);
        platform::FORCE_ROLLBACK.set(true);
        let result = execute_duplicate(&pair[0], &[]);
        platform::FORCE_ROLLBACK.set(false);
        assert!(result.message.contains("已回滚"), "{result:?}");
        assert_eq!(b.metadata().unwrap().ino(), inode);
        assert_eq!(fs::read_dir(td.path()).unwrap().count(), 2);
    }
    #[test]
    fn different_permissions_are_not_merged() {
        use std::os::unix::fs::PermissionsExt;
        let (td, a, b) = sample();
        fs::set_permissions(&a, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&b, fs::Permissions::from_mode(0o640)).unwrap();
        let plan = scan(&td);
        assert_eq!(plan.len(), 1);
        assert!(plan[0].protected && plan[0].bytes == 0);
        assert_eq!(execute_duplicate(&plan[0], &[]).status, ItemStatus::Skipped);
        assert_eq!(b.metadata().unwrap().mode() & 0o777, 0o640);
    }

    #[test]
    fn cancelled_scan_and_protected_roots_do_not_produce_plans() {
        let (td, _, _) = sample();
        let raw = td.path().to_str().unwrap();
        assert!(
            scan_duplicates(raw, 1, &[], &Arc::new(AtomicBool::new(true)))
                .unwrap()
                .is_empty()
        );
        let inside = td.path().join("虚拟测试数据");
        fs::create_dir(&inside).unwrap();
        let out = scan_duplicates(
            raw,
            1,
            &[td.path()
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()],
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(out.is_err());
    }
    #[test]
    fn open_file_report_only() {
        let (td, a, _b) = sample();
        let _live = File::open(&a).unwrap();
        let pair = scan(&td);
        assert!(
            pair[0].protected && pair[0].bytes == 0,
            "{:?}",
            pair[0].reason
        );
    }
    #[test]
    fn exchanged_write_conflicts_keep_both_versions() {
        for (event, change, at_dest) in [
            ("edited-new", "new edit", true),
            ("edited-original", "original edit", false),
            ("edited-rollback", "edit during rollback", false),
            ("edited-late", "last edit", false),
        ] {
            let (td, a, b) = sample();
            let pairs = scan(&td);
            assert_eq!(pairs.len(), 1);
            platform::INJECT.set(event);
            let r = execute_duplicate(&pairs[0], &[]);
            platform::INJECT.set("");
            assert_eq!(r.status, ItemStatus::Partial, "{event}: {r:?}");
            assert_eq!(r.bytes, 0);
            let path = fs::read_dir(td.path())
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".orbit-share-")
                })
                .unwrap();
            assert!(
                r.message
                    .contains(path.file_name().unwrap().to_str().unwrap())
            );
            assert!(r.message.contains(&b.to_string_lossy()[..]));
            assert_eq!(fs::read(&a).unwrap(), vec![79; 65536]);
            let (changed, unchanged) = if at_dest { (&b, &path) } else { (&path, &b) };
            assert_eq!(fs::read(changed).unwrap(), change.as_bytes());
            assert_eq!(fs::read(unchanged).unwrap(), vec![79; 65536]);
        }
    }

    #[test]
    fn cancellation_before_exchange_stops_and_after_exchange_settles() {
        for event in ["cancel-before", "cancel-after"] {
            let (td, a, b) = sample();
            let original = b.metadata().unwrap().ino();
            let pairs = scan(&td);
            let cancel = AtomicBool::new(false);
            platform::INJECT.set(event);
            let r = execute_duplicate_cancellable(&pairs[0], &[], &cancel);
            platform::INJECT.set("");
            assert!(cancel.load(Ordering::Relaxed), "{event}: {r:?}");
            if event == "cancel-before" {
                assert_eq!(r.status, ItemStatus::Cancelled, "{r:?}");
                assert_eq!(b.metadata().unwrap().ino(), original);
            } else {
                assert_eq!(r.status, ItemStatus::Success, "{r:?}");
                assert_ne!(b.metadata().unwrap().ino(), original);
            }
            assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
            assert_eq!(fs::read_dir(td.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn digest_respects_length_and_cancel() {
        let (_td, a, _) = sample();
        let mut file = open_regular(&a).unwrap();
        assert!(hash(&mut file, 12, &AtomicBool::new(false)).is_err());
        assert_eq!(file.stream_position().unwrap(), 12);
        assert_eq!(
            hash(&mut file, 65536, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn lsof_stderr_filter_tolerates_warnings_and_rejects_errors() {
        assert!(lsof_stderr_acceptable(b""));
        assert!(lsof_stderr_acceptable(
            b"lsof: WARNING: can't stat() smbfs file system /Volumes/tmp\n"
        ));
        assert!(lsof_stderr_acceptable(b"lsof: no pwd entry for UID 505\n"));
        assert!(!lsof_stderr_acceptable(
            b"lsof: status error on /tmp/missing: No such file or directory\n"
        ));
        assert!(!lsof_stderr_acceptable(b"lsof: illegal option -- Z\n"));
    }

    #[test]
    fn open_paths_checks_only_targets_and_returns_empty_when_closed() {
        let (_td, a, b) = sample();
        let closed = open_paths(&[a.as_path(), b.as_path()], &AtomicBool::new(false), false)
            .expect("closed targets should succeed");
        assert!(closed.is_empty(), "{closed:?}");
        let _live = File::open(&a).unwrap();
        let opened = open_paths(&[a.as_path(), b.as_path()], &AtomicBool::new(false), false)
            .expect("open targets should succeed");
        assert!(opened.contains(&a));
        assert!(!opened.contains(&b));
    }

    #[test]
    fn scan_reports_leftover_staging_files_without_deleting_them() {
        let td = tempfile::tempdir().unwrap();
        let staging = td
            .path()
            .join(".orbit-share-00000000000000000000000000000001");
        fs::write(&staging, b"leftover").unwrap();
        let plan = scan(&td);
        assert_eq!(plan.len(), 1);
        let item = &plan[0];
        assert_eq!(item.category, "遗留暂存文件");
        assert!(item.protected && !item.selected_by_default && item.bytes == 0);
        assert!(item.reason.as_deref().unwrap_or("").contains("未自动删除"));
        assert!(staging.exists());
        assert_ne!(execute_duplicate(item, &[]).status, ItemStatus::Success);
    }
}
