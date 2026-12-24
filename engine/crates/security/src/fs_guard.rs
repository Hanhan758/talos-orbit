use crate::{Result, SecurityError};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use talos_protocol::FileSnapshot;

pub fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

pub fn canonical_no_symlink(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.bytes().any(|b| b < 32) {
        return Err(SecurityError::InvalidPath("路径为空或含控制字符。".into()));
    }
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        PathBuf::from(
            std::env::var("HOME")
                .map_err(|_| SecurityError::InvalidPath("无法解析 HOME。".into()))?,
        )
        .join(rest)
    } else if raw == "~" {
        PathBuf::from(
            std::env::var("HOME")
                .map_err(|_| SecurityError::InvalidPath("无法解析 HOME。".into()))?,
        )
    } else {
        PathBuf::from(raw)
    };
    if !expanded.is_absolute() {
        return Err(SecurityError::InvalidPath("必须提供绝对路径。".into()));
    }
    // 逐级校验路径每一层组件，拒绝中间路径符号链接（仅放行 macOS 根级 /var /tmp /etc 系统软链）
    let mut cur = PathBuf::new();
    for comp in expanded.components() {
        cur.push(comp);
        if cur == Path::new("/") {
            continue;
        }
        let m = fs::symlink_metadata(&cur)?;
        if m.file_type().is_symlink() {
            let s = cur.to_string_lossy();
            if !matches!(s.as_ref(), "/var" | "/tmp" | "/etc") {
                return Err(SecurityError::InvalidPath(format!("路径包含符号链接：{s}")));
            }
        }
    }
    let resolved = fs::canonicalize(&expanded)?;
    if fs::symlink_metadata(&expanded)?.file_type().is_symlink() {
        return Err(SecurityError::InvalidPath("目标路径是符号链接。".into()));
    }
    Ok(resolved)
}

pub fn ensure_private_dir(path: &Path) -> Result<PathBuf> {
    let mut ancs: Vec<&Path> = path.ancestors().collect();
    ancs.reverse();
    for anc in ancs {
        if anc.as_os_str().is_empty() || anc == Path::new("/") {
            continue;
        }
        if let Ok(m) = fs::symlink_metadata(anc)
            && m.file_type().is_symlink()
            && !matches!(anc.to_string_lossy().as_ref(), "/var" | "/tmp" | "/etc")
        {
            return Err(SecurityError::PermissionViolation(format!(
                "私人目录含符号链接：{}",
                anc.display()
            )));
        }
    }
    if !path.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir()
        || m.file_type().is_symlink()
        || m.uid() != current_uid()
        || (m.permissions().mode() & 0o077) != 0
    {
        return Err(SecurityError::PermissionViolation(
            "私人目录必须归属当前用户且权限 0700。".into(),
        ));
    }
    Ok(path.to_path_buf())
}

pub fn secure_read(path: &Path) -> Result<Vec<u8>> {
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != current_uid()
        || (m.permissions().mode() & 0o077) != 0
    {
        return Err(SecurityError::PermissionViolation(
            "私人文件所有者或权限不正确。".into(),
        ));
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn secure_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| SecurityError::InvalidPath("缺少父目录。".into()))?;
    ensure_private_dir(parent)?;
    let tmp = parent.join(format!(".write-{:016x}.tmp", rand::random::<u64>()));
    let res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        if let Ok(d) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)
        {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// 使用私有、单链接文件跨进程协调读写，关闭描述符自动释放锁。
pub fn state_lock(path: &Path, shared: bool) -> Result<File> {
    let parent = path
        .parent()
        .ok_or_else(|| SecurityError::InvalidPath("锁目录无效。".into()))?;
    ensure_private_dir(parent)?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != current_uid() || m.nlink() != 1 || m.mode() & 0o077 != 0 {
        return Err(SecurityError::PermissionViolation(
            "本地状态锁权限异常。".into(),
        ));
    }
    let op = if shared { libc::LOCK_SH } else { libc::LOCK_EX };
    if unsafe { libc::flock(f.as_raw_fd(), op | libc::LOCK_NB) } != 0 {
        return Err(SecurityError::MutationBlocked(
            "本地状态正在更新，请稍后再试。".into(),
        ));
    }
    Ok(f)
}
pub fn load_or_create_key(key_path: &Path) -> Result<Vec<u8>> {
    let _lock = if key_path.try_exists()? {
        None
    } else {
        let mut held = None;
        for _ in 0..50 {
            match state_lock(&key_path.with_extension("key-lock"), false) {
                Ok(f) => {
                    held = Some(f);
                    break;
                }
                Err(SecurityError::MutationBlocked(_)) => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                Err(e) => return Err(e),
            }
        }
        if held.is_none() {
            return Err(SecurityError::MutationBlocked(
                "等待签名密钥初始化超时。".into(),
            ));
        }
        held
    };
    if key_path.try_exists()? || key_path.is_symlink() {
        let d = secure_read(key_path)?;
        return if d.len() >= 32 {
            Ok(d)
        } else {
            Err(SecurityError::PermissionViolation("密钥长度无效。".into()))
        };
    }
    let key: Vec<u8> = (0..32).map(|_| rand::random()).collect();
    secure_write(key_path, &key)?;
    Ok(key)
}

pub fn capture_snapshot(path: &Path) -> Result<FileSnapshot> {
    let m = fs::symlink_metadata(path)?;
    let ft = m.file_type();
    Ok(FileSnapshot {
        path: path.to_string_lossy().into_owned(),
        dev: m.dev(),
        ino: m.ino(),
        size: m.size(),
        mtime_secs: m.mtime(),
        mtime_nanos: m.mtime_nsec(),
        file_type: if ft.is_file() {
            "file"
        } else if ft.is_dir() {
            "dir"
        } else if ft.is_symlink() {
            "symlink"
        } else {
            "other"
        }
        .into(),
    })
}

pub fn verify_snapshot(expected: &FileSnapshot) -> Result<bool> {
    let p = Path::new(&expected.path);
    if fs::symlink_metadata(p).is_err() {
        return Ok(false);
    }
    let c = capture_snapshot(p)?;
    Ok(c.dev == expected.dev
        && c.ino == expected.ino
        && c.file_type == expected.file_type
        && c.size == expected.size
        && c.mtime_secs == expected.mtime_secs
        && c.mtime_nanos == expected.mtime_nanos)
}

pub fn create_exclusive_file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?)
}
