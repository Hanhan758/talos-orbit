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

fn hash(file: &mut File, cancel: &AtomicBool) -> io::Result<String> {
    file.rewind()?;
    let mut bytes = vec![0u8; 256 * 1024];
    let mut sha = Sha256::new();
    let mut first = true;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "扫描已取消。"));
        }
        let n = file.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        if first && bytes[..n].starts_with(b"SQLite format 3\0") {
            return Err(io::Error::other("数据库不参与去重。"));
        }
        first = false;
        sha.update(&bytes[..n]);
    }
    Ok(hex::encode(sha.finalize()))
}

// 只使用当前用户可见的文件路径；不储存进程列表。不可判断时禁用修改。
fn open_paths() -> Option<HashSet<PathBuf>> {
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-F0pn"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() || !output.stderr.is_empty() {
        return None;
    }
    let files: HashSet<_> = output
        .stdout
        .split(|c| *c == 0)
        .filter_map(|f| f.strip_prefix(b"n").or_else(|| f.strip_prefix(b"\nn")))
        .filter(|f| f.starts_with(b"/"))
        .map(|f| PathBuf::from(std::ffi::OsStr::from_bytes(f)))
        .collect();
    (!files.is_empty()).then_some(files)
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
    let sha = hash(&mut file, cancel).ok()?;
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
        || custom.iter().any(|p| root.starts_with(Path::new(p)))
    {
        return Err(denied("选中的目录受保护。"));
    }
    let dev = meta.dev();
    let mut by_size = BTreeMap::<u64, Vec<PathBuf>>::new();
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
                if !custom.iter().any(|p| path.starts_with(Path::new(p))) {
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
    by_size.retain(|_, members| members.len() > 1);
    if by_size.is_empty() || cancel.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let active = open_paths();
    let mut result = vec![];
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
    let mut result = ExecutionItemResult {
        id: item.id.clone(),
        title: item.title.clone(),
        status: ItemStatus::Skipped,
        bytes: 0,
        message: String::new(),
    };
    match execute(item, custom) {
        Ok(bytes) => {
            result.status = ItemStatus::Success;
            result.bytes = bytes;
            result.message = "已验证共享块及文件摘要，两个路径均保留。".into();
        }
        Err(e) => {
            if matches!(e, SecurityError::Io(_)) {
                result.status = ItemStatus::Failed;
            }
            result.message = e.to_string();
        }
    }
    result
}

fn execute(item: &PlanItem, custom: &[String]) -> Result<u64, SecurityError> {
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
    let handles = open_paths().ok_or_else(|| denied("无法确认文件占用状态。"))?;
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
    )?;
    Ok(item.bytes)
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
    ) -> Result<(), SecurityError> {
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
    fn unlink_checked(dir: RawFd, leaf: &CStr, ino: u64) -> io::Result<()> {
        if identity(dir, leaf)? != (ino, 1) {
            return Err(io::Error::other("暂存文件身份变化，保留现场。"));
        }
        unsafe { ok(libc::unlinkat(dir, leaf.as_ptr(), 0)) }
    }

    #[cfg(test)]
    thread_local! {pub(super) static FORCE_ROLLBACK:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}

    pub(super) fn replace(
        src: &Path,
        dst: &Path,
        source: &FileSnapshot,
        target: &FileSnapshot,
        attributes: &str,
        sha: &str,
    ) -> Result<(), SecurityError> {
        let mut left = open_regular(src)?;
        let mut right = open_regular(dst)?;
        let expected_dates = dates(&right)?;
        let cancel = AtomicBool::new(false);
        for (file, snap) in [(&mut left, source), (&mut right, target)] {
            ok(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) })?;
            if !metadata_ok(snap, &file.metadata()?)
                || fingerprint(file)? != attributes
                || hash(file, &cancel)? != sha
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
        if identity(fd, &dest)? != (target.ino, 1) {
            return Err(invalid("源路径已改变。"));
        }
        // 目录和源文件都由描述符固定。临时名称由内核以独占方式创建。
        ok(unsafe { libc::fclonefileat(left.as_raw_fd(), fd, tmp.as_ptr(), 0) })?;
        let (new_ino, links) = identity(fd, &tmp)?;
        if links != 1 || new_ino == target.ino || new_ino == source.ino {
            return Err(invalid("暂存文件身份异常。"));
        }
        let validate = || -> Result<File, SecurityError> {
            let mut clone = open_regular(&tmp_path)?;
            ok(unsafe { libc::flock(clone.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) })?;
            if clone.metadata()?.ino() != new_ino
                || hash(&mut clone, &cancel)? != sha
                || fingerprint(&clone)? != attributes
            {
                return Err(invalid("克隆的摘要或权限不匹配。"));
            }
            restore_dates(&clone, expected_dates)?;
            clone.sync_all()?;
            if dates(&clone)?[..4] != expected_dates[..4]
                || capture_snapshot(src)? != *source
                || capture_snapshot(dst)? != *target
                || fingerprint(&right)? != attributes
                || fingerprint(&left)? != attributes
                || identity(fd, &tmp)? != (new_ino, 1)
                || identity(fd, &dest)? != (target.ino, 1)
            {
                return Err(invalid("交换前检测到路径或属性变化。"));
            }
            Ok(clone)
        };
        let mut clone = match validate() {
            Ok(c) => c,
            Err(err) => {
                unlink_checked(fd, &tmp, new_ino)?;
                return Err(err);
            }
        };
        if let Err(err) = swap(fd, &dest, &tmp) {
            unlink_checked(fd, &tmp, new_ino)?;
            return Err(err.into());
        }
        let mut check = || -> Result<(), SecurityError> {
            #[cfg(test)]
            if FORCE_ROLLBACK.get() {
                return Err(invalid("模拟交换后校验失败。"));
            }
            let a = space::allocation(src, &left.metadata()?);
            let b = space::allocation(dst, &clone.metadata()?);
            if b.exclusive != Some(0)
                || a.clone_id.is_none()
                || a.clone_id != b.clone_id
                || identity(fd, &dest)? != (new_ino, 1)
                || identity(fd, &tmp)? != (target.ino, 1)
                || fs::symlink_metadata(dst)?.ino() != new_ino
                || capture_snapshot(src)? != *source
                || !metadata_ok(target, &right.metadata()?)
                || hash(&mut clone, &cancel)? != sha
                || hash(&mut right, &cancel)? != sha
                || fingerprint(&clone)? != attributes
                || dates(&clone)?[..4] != expected_dates[..4]
            {
                return Err(invalid("交换后校验未通过。"));
            }
            dir.sync_all()?;
            if !metadata_ok(target, &right.metadata()?)
                || identity(fd, &dest)? != (new_ino, 1)
                || fingerprint(&right)? != attributes
                || fingerprint(&left)? != attributes
                || capture_snapshot(src)? != *source
                || dates(&clone)?[..4] != expected_dates[..4]
            {
                return Err(invalid("完成验证时文件发生变化。"));
            }
            unlink_checked(fd, &tmp, target.ino)?;
            Ok(())
        };
        if let Err(err) = check() {
            if identity(fd, &dest).ok() == Some((new_ino, 1))
                && identity(fd, &tmp).ok() == Some((target.ino, 1))
                && swap(fd, &dest, &tmp).is_ok()
            {
                unlink_checked(fd, &tmp, new_ino)?;
                return Err(io::Error::other(format!("已回滚：{err}")).into());
            }
            return Err(io::Error::other(format!(
                "文件在交换时发生变化，请检查保留的原件：{}",
                tmp_path.display()
            ))
            .into());
        }
        Ok(())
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
}
