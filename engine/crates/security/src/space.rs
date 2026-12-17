//! 同一个文件分别报告逻辑长度、已分配块和独占块。查询失败不能当作独占。
use std::{fs::Metadata, os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy, Debug)]
pub struct Allocation {
    pub logical: u64,
    pub allocated: u64,
    pub exclusive: Option<u64>,
    pub clone_id: Option<u64>,
}

pub fn exclusive_bytes(path: &Path, meta: &Metadata) -> Option<u64> {
    if meta.nlink() > 1 {
        return Some(0);
    }
    allocation(path, meta).exclusive
}

pub fn allocation(path: &Path, meta: &Metadata) -> Allocation {
    let allocated = meta.blocks().saturating_mul(512);
    let native = if allocated != 0 && meta.is_file() {
        attributes(path)
    } else {
        None
    };
    let exclusive = if meta.nlink() > 1 || allocated == 0 {
        Some(0)
    } else {
        native.map(|(n, _)| n.min(allocated))
    };
    Allocation {
        logical: meta.len(),
        allocated,
        exclusive,
        clone_id: native.and_then(|(_, id)| id),
    }
}

#[cfg(not(target_os = "macos"))]
fn attributes(_: &Path) -> Option<(u64, Option<u64>)> {
    None
}

#[cfg(target_os = "macos")]
fn attributes(path: &Path) -> Option<(u64, Option<u64>)> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut request = libc::attrlist {
        bitmapcount: 5,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: libc::ATTR_CMNEXT_PRIVATESIZE | libc::ATTR_CMNEXT_CLONEID,
    };
    // getattrlist 返回包为 4 字节对齐。先验返回字段掩码，避免将缺失属性误读为 0。
    let mut result = [0_u32; 10];
    let flags = libc::FSOPT_NOFOLLOW | libc::FSOPT_NOFOLLOW_ANY | libc::FSOPT_ATTR_CMN_EXTENDED;
    let rc = unsafe {
        libc::getattrlist(
            path.as_ptr(),
            (&raw mut request).cast(),
            result.as_mut_ptr().cast(),
            std::mem::size_of_val(&result),
            flags,
        )
    };
    if rc != 0 || result[0] < 32 || result[5] & libc::ATTR_CMNEXT_PRIVATESIZE == 0 {
        return None;
    }
    let pair = |i: usize| u64::from(result[i]) | (u64::from(result[i + 1]) << 32);
    let private = pair(6);
    if private > i64::MAX as u64 {
        return None;
    }
    let id = (result[0] >= 40 && result[5] & libc::ATTR_CMNEXT_CLONEID != 0)
        .then(|| pair(8))
        .filter(|&v| v != 0);
    Some((private, id))
}
