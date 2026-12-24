//! 数据库仅统计目录项；备份只按登记元数据或显式到期日提示。深度校验限普通资源。
use super::insights::{item, measure, name, private};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
use talos_security::fs_guard::canonical_no_symlink;
fn db(n: &str) -> bool {
    [
        "db", "db3", "sqlite", "sqlite3", "duckdb", "mdb", "realm", "ldb", "sql", "rdb", "sqlite2",
        "lmdb", "pdb", "dbm", "accdb",
    ]
    .contains(&n.rsplit('.').next().unwrap_or(""))
}
fn archive(n: &str) -> bool {
    [
        ".tar",
        ".tgz",
        ".zip",
        ".tar.gz",
        ".bak",
        ".backup",
        ".sql.gz",
        ".db.gz",
        ".sqlite.gz",
        ".sqlite3.gz",
        ".tar.zst",
        ".bundle",
        ".aea",
        ".db.zst",
        ".sqlite.zst",
        ".sqlite3.zst",
        ".sql.zst",
        ".dump",
    ]
    .iter()
    .any(|s| n.ends_with(s))
}
fn sensitive(p: &Path) -> bool {
    private(p)
        || p.components().any(|x| {
            let s = x.as_os_str().to_string_lossy().to_lowercase();
            s.ends_with(".ontos")
                || s.starts_with("sanctum.")
                || s.starts_with(".env")
                || matches!(
                    s.as_str(),
                    "vault"
                        | "secrets"
                        | "credentials"
                        | "private-data"
                        | "private-vault"
                        | "客户"
                        | "个人档案"
                )
        })
}
fn unchanged(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.is_file()
        && b.is_file()
        && a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.nlink() == 1
        && b.nlink() == 1
}
fn open_file(path: &Path, st: &fs::Metadata) -> Option<fs::File> {
    if sensitive(path) || !st.is_file() || st.nlink() != 1 {
        return None;
    }
    #[cfg(target_os = "macos")]
    const LINKS: i32 = 0x20000000; // Darwin O_NOFOLLOW_ANY
    #[cfg(not(target_os = "macos"))]
    const LINKS: i32 = libc::O_NOFOLLOW;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(LINKS | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    unchanged(st, &f.metadata().ok()?).then_some(f)
}
// 元数据清单也拒绝软链、硬链接、越界和文件替换。
fn json_bytes(path: &Path) -> Option<Vec<u8>> {
    if sensitive(path) || path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let f = canonical_no_symlink(path.to_str()?).ok()?;
    let st = f.symlink_metadata().ok()?;
    if st.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut file = open_file(&f, &st)?;
    let mut data = Vec::new();
    (&mut file).take(st.len()).read_to_end(&mut data).ok()?;
    (data.len() as u64 == st.len() && unchanged(&st, &file.metadata().ok()?)).then_some(data)
}
fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&json_bytes(p)?).ok()
}
fn regular_hash(p: &Path, st: &fs::Metadata, cancel: &AtomicBool) -> Option<String> {
    let mut file = open_file(p, st)?;
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut left = st.len();
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).ok()?;
        sha.update(&buf[..n]);
        left -= n as u64
    }
    (unchanged(st, &file.metadata().ok()?) && unchanged(st, &p.symlink_metadata().ok()?))
        .then(|| hex::encode(sha.finalize()))
}
fn material(p: &Path) -> bool {
    let low = p.to_string_lossy().to_lowercase();
    if low.contains("secret")
        || low.contains("credential")
        || low.contains(".sqlite")
        || low.contains(".db.")
        || low.contains(".env")
    {
        return false;
    }
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "mp4"
            | "webm"
            | "mov"
            | "m4v"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "avif"
            | "tif"
            | "tiff"
            | "bmp"
            | "svg"
            | "ogg"
            | "wav"
            | "flac"
            | "mp3"
            | "m4a"
            | "aac"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "hdr"
            | "onnx"
            | "wasm"
            | "bin"
            | "mpeg"
            | "bif"
            | "glb"
    )
}
enum Target {
    Found(PathBuf, fs::Metadata),
    Missing,
    Unsafe,
}
fn target(root: &Path, sub: &Path) -> Target {
    if sub.as_os_str().is_empty()
        || sub.components().any(|x| !matches!(x, Component::Normal(_)))
        || sensitive(sub)
    {
        return Target::Unsafe;
    }
    let Ok(top) = root.symlink_metadata() else {
        return Target::Unsafe;
    };
    if !top.is_dir() {
        return Target::Unsafe;
    }
    let mut p = root.to_path_buf();
    for c in sub.components() {
        p.push(c);
        match p.symlink_metadata() {
            Ok(v) if !v.is_symlink() && v.dev() == top.dev() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Target::Missing,
            _ => return Target::Unsafe,
        }
    }
    if let Ok(m) = p.symlink_metadata()
        && m.is_file()
    {
        Target::Found(p, m)
    } else {
        Target::Unsafe
    }
}
fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit())
}
fn check_manifest(
    path: &Path,
    deep: bool,
    cancel: &AtomicBool,
    known: &mut HashSet<[u8; 32]>,
) -> Option<Value> {
    let m = read_json(path)?;
    let root = canonical_no_symlink(path.parent()?.to_str()?).ok()?;
    let list = m
        .get("entries")
        .or_else(|| m.get("files"))
        .or_else(|| m.get("resources"))?
        .as_array()?;
    let mut base = PathBuf::new();
    let asset = m.get("asset").is_some() || name(path) == "resource-manifest.json";
    if let Some(n) = m.pointer("/asset/source_path").and_then(Value::as_str) {
        let b = Path::new(n).file_name()?;
        base = PathBuf::from("payload").join(b);
    } else if name(path) == "resource-manifest.json" {
        base = PathBuf::from("resources");
    }
    let backup = !asset
        && (name(path) == "backup-manifest.json"
            || m.get("backup_id").is_some()
            || m["kind"] == "backup"
            || list.iter().any(|r| {
                r["kind"] == "sqlite"
                    || r.get("restore_path").is_some()
                    || (r.get("file").is_some() && m.get("entries").is_some())
            })
            || root.parent().is_some_and(|p| p.ends_with("backups")));
    let (mut found, mut absent, mut bad, mut skip, mut verified, mut size) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0u64);
    let mut sample = String::new();
    let mut ids = vec![];
    let mut visited = HashSet::new();
    for row in list {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if row["kind"] == "directory" || row["kind"] == "dir" {
            continue;
        }
        if row["kind"] == "symlink" {
            skip += 1;
            continue;
        }
        // 备份条目的 file 指向同目录数据，source / restore_path 仅描述来源和恢复位置。
        let rel = if backup {
            row["file"].as_str().or_else(|| row["path"].as_str())
        } else {
            row["path"].as_str().or_else(|| row["file"].as_str())
        };
        let Some(n) = rel else {
            skip += 1;
            continue;
        };
        let sub = Path::new(n);
        if n.is_empty()
            || n.contains('\\')
            || n.chars().any(char::is_control)
            || !sub.components().all(|x| matches!(x, Component::Normal(_)))
            || !visited.insert(sub)
        {
            skip += 1;
            continue;
        }
        let (f, st) = match target(&root, &base.join(sub)) {
            Target::Missing => {
                absent += 1;
                if sample.is_empty() && !backup {
                    sample = name(sub)
                }
                continue;
            }
            Target::Unsafe => {
                skip += 1;
                continue;
            }
            Target::Found(f, m) => (f, m),
        };
        found += 1;
        size = size.saturating_add(st.len());
        let expected_len = row["bytes"].as_u64().or_else(|| row["size"].as_u64());
        if expected_len.is_some_and(|b| b != st.len()) {
            bad += 1;
            if sample.is_empty() && !backup {
                sample = name(sub)
            }
            continue;
        }
        let digest = row["sha256"].as_str().filter(|s| hex_digest(s));
        if backup {
            if let (Some(h), Some(b)) = (digest, expected_len) {
                ids.push((h.to_ascii_lowercase(), b))
            }
            if deep {
                skip += 1
            }
            continue;
        }
        if !deep {
            continue;
        }
        let Some(expected) = digest else {
            skip += 1;
            continue;
        };
        if !material(sub) || (!asset && row.get("kind").is_some_and(|kind| kind != "file")) {
            skip += 1;
            continue;
        }
        let Some(actual) = regular_hash(&f, &st, cancel) else {
            skip += 1;
            continue;
        };
        if !actual.eq_ignore_ascii_case(expected) {
            bad += 1;
            if sample.is_empty() {
                sample = name(sub)
            }
        } else {
            verified += 1
        }
    }
    if found + absent + bad + skip == 0 {
        return None;
    }
    let mut text = format!("在盘 {found} · 缺失 {absent} · 不符 {bad} · 未核验 {skip}");
    if deep && !backup {
        text.push_str(&format!(" · 哈希通过 {verified}"))
    }
    if !sample.is_empty() {
        text.push_str(&format!(" · 示例 {sample}"))
    }
    let mut level = if absent + bad > 0 {
        "warning"
    } else if skip > 0 {
        "review"
    } else {
        "info"
    };
    if backup {
        text.push_str(" · 仅核对路径和大小，保留备份");
        if level != "warning" {
            level = "protected"
        }
        if m.get("status")
            .is_some_and(|s| s != "complete" && s != "verified")
        {
            text.push_str(" · 清单未标明已完成");
            if level != "warning" {
                level = "review"
            }
        } else if found > 0 && ids.len() == found && found == list.len() && absent + bad == 0 {
            ids.sort_unstable();
            let mut h = Sha256::new();
            for (s, b) in ids {
                h.update(s.as_bytes());
                h.update(b.to_be_bytes())
            }
            if !known.insert(h.finalize().into()) {
                text.push_str(" · 与另一份清单的登记摘要及大小相同，未验证可替代性");
                level = "review"
            }
        }
        if let Some(s) = m["expires_at"]
            .as_str()
            .or_else(|| m.pointer("/retention/expires_at").and_then(Value::as_str))
        {
            if let Ok(t) =
                time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
            {
                let expired = t <= time::OffsetDateTime::now_utc();
                text.push_str(&format!(
                    " · 清单{} {}",
                    if expired { "已到期" } else { "到期日" },
                    t.date()
                ));
                if expired && level != "warning" {
                    level = "review"
                }
            } else {
                text.push_str(" · 到期日期无法识别")
            }
        }
    }
    Some(item(
        name(&root),
        text,
        size,
        path,
        level,
        if backup {
            "备份清单"
        } else {
            "清单核验"
        },
    ))
}
pub fn scan(root: &Path, home: &Path, p: &Value, cancel: &AtomicBool) -> Value {
    let deep = p["verifyHashes"] == true;
    let defaults = p["standardLocations"] == true;
    let seeds = if defaults {
        vec![
            home.join(".local/share/noos/backups"),
            home.join(".local/share/talos"),
            home.join("Documents/obsidian-archives"),
            home.join("Library/Application Support/obsidian/IndexedDB"),
            home.join(".codex"),
            home.join("Backups"),
            home.join("Library/Application Support/md.talos.data-statistics"),
            home.join("Library/Application Support/md.talos.data-statistics.dev"),
            home.join("Library/Application Support/md.talos.lens-preview"),
            home.join("Library/Application Support/md.talos.lens-layout-qa"),
            home.join("Library/Application Support/md.talos.lens-overview-qa"),
        ]
    } else {
        vec![root.to_path_buf()]
    };
    let mut stack = vec![];
    let mut rows = vec![];
    let mut gaps = 0;
    let mut visited = 0;
    let mut seen = HashSet::new();
    let mut known = HashSet::new();
    for seed in seeds {
        if sensitive(&seed) || seed.components().any(|c| c == Component::ParentDir) {
            gaps += 1;
            continue;
        }
        let d = match talos_security::fs_guard::canonical_no_symlink(&seed.to_string_lossy()) {
            Ok(d) => d,
            Err(talos_security::SecurityError::Io(e))
                if e.kind() == std::io::ErrorKind::NotFound && defaults =>
            {
                continue;
            }
            Err(_) => {
                gaps += 1;
                continue;
            }
        };
        {
            if d.ends_with("IndexedDB") {
                let (b, g) = measure(&d, cancel);
                gaps += g;
                rows.push(item(
                    "Obsidian 共享索引",
                    "共享数据库和附件，不应分拆清理。",
                    b,
                    &d,
                    "protected",
                    "现有数据库",
                ));
            } else {
                stack.push((d, 0))
            }
        }
    }
    let mut stopped = false;
    while let Some((d, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if sensitive(&d) || !seen.insert(d.clone()) {
            continue;
        }
        if !d.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            gaps += 1;
            continue;
        }
        if depth > 14 || visited >= 180000 || rows.len() >= 2000 {
            stopped = true;
            break;
        }
        if depth > 0
            && d.ends_with("generations")
            && let Some(active) = d.parent().and_then(|p| read_json(&p.join("active.json")))
        {
            if let Ok(rd) = fs::read_dir(&d) {
                for e in rd.flatten() {
                    if cancel.load(Ordering::Relaxed) || rows.len() >= 2000 {
                        stopped = true;
                        break;
                    }
                    let f = e.path();
                    if sensitive(&f) || !f.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                        continue;
                    }
                    let tag = if active["generation"] == name(&f) {
                        "当前索引"
                    } else if active["previous"] == name(&f) {
                        "回滚索引"
                    } else {
                        "未确认用途"
                    };
                    let (b, g) = measure(&f, cancel);
                    gaps += g;
                    rows.push(item(
                        tag,
                        format!("由 active.json 标识 · {}", name(&f)),
                        b,
                        &f,
                        "protected",
                        "代际索引",
                    ));
                }
            }
            continue;
        }
        let receipt = d.join("restore-receipt.json");
        if receipt.symlink_metadata().is_ok_and(|st| st.is_file())
            && let Some(r) = read_json(&receipt)
        {
            let (bytes, g) = measure(&d, cancel);
            gaps += g;
            let done = r["in_place"] == false && r["status"] == "verified";
            let mut status = if done {
                "回执显示曾完成隔离恢复，未重新试恢复。保留原备份。".to_string()
            } else {
                "恢复状态不明确，保留完整目录。".to_string()
            };
            let mut level = "protected";
            if let (Some(id), Some(h)) = (r["backup_id"].as_str(), r["manifest_sha256"].as_str())
                && id.len() == 32
                && id.bytes().all(|c| c.is_ascii_hexdigit())
                && hex_digest(h)
                && depth > 0
                && d.parent().is_some_and(|p| p.ends_with("share/talos"))
                && name(&d).starts_with("unified-data-restore-")
            {
                let original = d
                    .parent()
                    .unwrap()
                    .join("unified-data/backups")
                    .join(id)
                    .join("manifest.json");
                match json_bytes(&original) {
                    Some(buf) if hex::encode(Sha256::digest(&buf)).eq_ignore_ascii_case(h) => {
                        status.push_str("原备份清单与回执摘要匹配。")
                    }
                    Some(_) => {
                        status.push_str("原备份清单摘要不符。");
                        level = "warning"
                    }
                    None => {
                        status.push_str("无法核对原备份清单。");
                        level = "review"
                    }
                }
            }
            rows.push(item(name(&d), status, bytes, &d, level, "恢复演练"));
            continue;
        }
        let Ok(rd) = fs::read_dir(&d) else {
            gaps += 1;
            continue;
        };
        for e in rd {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            visited += 1;
            if visited >= 180000 || rows.len() >= 2000 {
                stopped = true;
                break;
            }
            let Ok(e) = e else {
                gaps += 1;
                continue;
            };
            let f = e.path();
            if sensitive(&f) {
                continue;
            }
            let low = name(&f).to_lowercase();
            let Ok(st) = f.symlink_metadata() else {
                gaps += 1;
                continue;
            };
            if st.is_dir() {
                if matches!(
                    low.as_str(),
                    ".git"
                        | "node_modules"
                        | "target"
                        | ".venv"
                        | ".build"
                        | "vendor"
                        | "customers"
                        | "world.ontos"
                ) || (defaults
                    && d.ends_with(".codex")
                    && !matches!(low.as_str(), "backups" | "sqlite"))
                {
                    continue;
                }
                stack.push((f, depth + 1));
                continue;
            }
            if !st.is_file() {
                continue;
            }
            if matches!(
                low.as_str(),
                "manifest.json" | "resource-manifest.json" | "backup-manifest.json"
            ) {
                if let Some(v) = check_manifest(&f, deep, cancel, &mut known) {
                    rows.push(v)
                } else if !cancel.load(Ordering::Relaxed) {
                    gaps += 1;
                    rows.push(item(
                        name(&f),
                        "清单无法核验，可能为空、格式不支持、超出大小限制或不可读。",
                        0,
                        &f,
                        "warning",
                        "清单不可用",
                    ));
                }
                continue;
            }
            let bytes = st.blocks() * 512;
            let age = st
                .modified()
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .map(|s| format!("{} 天前更新", s.as_secs() / 86400))
                .unwrap_or_else(|| "日期未知".into());
            let related = ["-wal", "-shm", "-journal"]
                .iter()
                .find(|s| low.ends_with(**s));
            if let Some(suffix) = related {
                let n = name(&f);
                let orig = &n[..n.len() - suffix.len()];
                if !db(&orig.to_lowercase()) {
                    continue;
                }
                if !d.join(orig).symlink_metadata().is_ok_and(|m| m.is_file()) {
                    rows.push(item(
                        n,
                        "未找到对应主库。请先检查应用连接与备份，避免单独移除。",
                        bytes,
                        &f,
                        "warning",
                        "待查伴随文件",
                    ))
                }
            } else if db(&low) {
                let mut total = bytes;
                let mut count = 0;
                for suf in ["-wal", "-shm", "-journal"] {
                    if let Ok(side) = d.join(format!("{}{suf}", name(&f))).symlink_metadata()
                        && side.is_file()
                    {
                        total += side.blocks() * 512;
                        count += 1
                    }
                }
                let risk = if st.len() == 0 {
                    "主文件为空，需确认用途"
                } else {
                    "含主文件及其伴随文件"
                };
                rows.push(item(
                    name(&f),
                    format!("{age} · {count} 个伴随文件 · {risk}"),
                    total,
                    &f,
                    if st.len() == 0 {
                        "warning"
                    } else {
                        "protected"
                    },
                    "数据库",
                ))
            } else if archive(&low) || low.contains(".bak-") {
                let rotation = d.ends_with("noos/backups") && low.starts_with("noos-backup-");
                rows.push(item(
                    name(&f),
                    format!(
                        "{age} · {}",
                        if rotation {
                            "Noos 轮换备份，交由原应用管理"
                        } else {
                            "未解包，须验证恢复和保留期限"
                        }
                    ),
                    bytes,
                    &f,
                    "protected",
                    if rotation {
                        "轮换备份"
                    } else {
                        "历史包"
                    },
                ))
            }
        }
    }
    rows.sort_by_key(|r| {
        (
            r["level"] != "warning",
            std::cmp::Reverse(r["bytes"].as_u64().unwrap_or(0)),
        )
    });
    let mut notes = vec![format!(
        "不读取数据库记录。备份仅对照清单、文件大小及明确到期日，未试恢复。普通资源按{}核对。清单条目可能与目录统计重叠，不能相加。",
        if deep {
            "大小和 SHA-256"
        } else {
            "路径和大小"
        }
    )];
    if stopped || gaps > 0 {
        notes.push(format!(
            "扫描未完全覆盖，{} 处不可读或格式不支持。可缩小目录重试。",
            gaps
        ))
    }
    json!({"items":rows,"notes":notes,"cancelled":cancel.load(Ordering::Relaxed)})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupt_resource_manifest_reports_warning() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("resource-manifest.json"), b"{").unwrap();
        let r = scan(t.path(), t.path(), &json!({}), &AtomicBool::new(false));
        assert_eq!(r["items"][0]["level"], "warning");
        assert_eq!(r["items"][0]["category"], "清单不可用");
    }
    #[test]
    fn lemo_external_footage_is_hashed() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("resources")).unwrap();
        let f = d.path().join("resource-manifest.json");
        fs::write(d.path().join("resources/a.mp4"), b"abc").unwrap();
        fs::write(&f, json!({"resources":[{"kind":"external-material","path":"a.mp4","bytes":3,"sha256":"0".repeat(64)}]}).to_string()).unwrap();
        let r = check_manifest(&f, true, &AtomicBool::new(false), &mut HashSet::new()).unwrap();
        assert_eq!(r["level"], "warning");
    }
    #[test]
    fn snapshot_omission_tamper_and_escape() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let f = p.join("manifest.json");
        fs::write(p.join("test.bin"), "a").unwrap();
        fs::write(&f,json!({"entries":[{"path":"test.bin","bytes":1,"sha256":"0".repeat(64)},{"path":"missing.dat"},{"path":"../escape"}]}).to_string()).unwrap();
        let r = check_manifest(&f, true, &AtomicBool::new(false), &mut HashSet::new()).unwrap();
        assert_eq!(r["level"], "warning");
        let s = r["detail"].as_str().unwrap();
        assert!(s.contains("缺失 1") && s.contains("不符 1") && s.contains("未核验 1"));
    }
    #[test]
    fn live_sidecars_are_grouped() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        for f in ["a.sqlite", "a.sqlite-wal", "b.db-shm"] {
            fs::write(p.join(f), "sample").unwrap()
        }
        let r = scan(p, p, &json!({}), &AtomicBool::new(false));
        assert_eq!(r["items"].as_array().unwrap().len(), 2);
        assert_eq!(r["items"][0]["level"], "warning");
    }

    #[test]
    fn same_directory_backup_entries_respect_scope_and_declared_dates() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let cancel = AtomicBool::new(false);
        let mut known = HashSet::new();
        for (id, exp) in [("a", "2020-01-01T00:00:00Z"), ("b", "2099-01-01T00:00:00Z")] {
            let d = p.join(id);
            fs::create_dir(&d).unwrap();
            fs::write(d.join("snapshot.sqlite3"), "opaque").unwrap();
            let m = d.join("manifest.json");
            fs::write(&m,json!({"backup_id":id,"status":"complete","expires_at":exp,
      "entries":[{"kind":"sqlite","file":"snapshot.sqlite3","path":"/not/a/path/to/read","restore_path":"../elsewhere","bytes":6,"sha256":"0".repeat(64)}]}).to_string()).unwrap();
            let row = check_manifest(&m, true, &cancel, &mut known).unwrap();
            assert_eq!(row["level"], "review");
            let d = row["detail"].as_str().unwrap();
            assert!(
                d.contains("在盘 1") && d.contains("不符 0") && !d.contains("哈希通过"),
                "{d}"
            );
            assert!(if id == "a" {
                d.contains("已到期")
            } else {
                d.contains("另一份清单") && !d.contains("已到期")
            });
        }
    }
    #[test]
    fn rejects_manifest_links_private_paths_and_unsafe_intermediates() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let d = p.join("delivery");
        fs::create_dir(&d).unwrap();
        fs::write(p.join("outside.bin"), b"hello").unwrap();
        std::os::unix::fs::symlink(p, d.join("link")).unwrap();
        let m = d.join("manifest.json");
        fs::write(
            &m,
            json!({"entries":[
      {"path":"link/outside.bin"},{"path":"link/not-here.bin"},{"path":"../outside.bin"},
      {"path":"/etc/hosts"},{"path":"CONFIDENTIAL/exists.bin"},{"path":"sanctum.ontos/item.bin"}]})
            .to_string(),
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let row = check_manifest(&m, true, &cancel, &mut HashSet::new()).unwrap();
        let text = row["detail"].as_str().unwrap();
        assert!(
            text.contains("缺失 0") && text.contains("未核验 6") && text.contains("在盘 0"),
            "{text}"
        );
        std::os::unix::fs::symlink(&m, p.join("manifest.json")).unwrap();
        assert!(
            check_manifest(&p.join("manifest.json"), true, &cancel, &mut HashSet::new()).is_none()
        );
    }
    #[test]
    fn asset_expiration_is_not_a_backup_rule() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let cancel = AtomicBool::new(false);
        let payload = p.join("payload/edition");
        fs::create_dir_all(&payload).unwrap();
        fs::write(payload.join("a.mp4"), "verified").unwrap();
        let m = p.join("manifest.json");
        fs::write(
            &m,
            json!({"asset":{"source_path":"/build/edition"},"expires_at":"2000-01-01T00:00:00Z",
     "entries":[{"kind":"file","path":"a.mp4","bytes":8,"sha256":hex::encode(Sha256::digest(b"verified"))}]})
            .to_string(),
        )
        .unwrap();
        let row = check_manifest(&m, true, &cancel, &mut HashSet::new()).unwrap();
        assert_eq!(row["level"], "info");
        assert!(
            row["detail"].as_str().unwrap().contains("哈希通过 1")
                && !row["detail"].as_str().unwrap().contains("到期")
        );
    }
    #[test]
    fn deep_scan_never_hashes_working_databases_or_journals() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let cancel = AtomicBool::new(false);
        let mut rows = Vec::new();
        for n in [
            "app.db",
            "app.db-wal",
            "opaque.sqlite3",
            "app.sqlite3-shm",
            "backup.sql",
            "backup.zip",
            "record.jsonl",
            "record.md",
        ] {
            fs::write(p.join(n), "value").unwrap();
            rows.push(json!({"kind":"file","path":n,"bytes":5,"sha256":"0".repeat(64)}))
        }
        let m = p.join("manifest.json");
        fs::write(&m, json!({"entries":rows}).to_string()).unwrap();
        let row = check_manifest(&m, true, &cancel, &mut HashSet::new()).unwrap();
        let d = row["detail"].as_str().unwrap();
        assert!(
            d.contains("未核验 8") && d.contains("不符 0") && d.contains("哈希通过 0"),
            "{d}"
        );
    }
    #[test]
    fn receipt_references_only_manifest_in_selected_scope() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join(".local/share/talos");
        let id = "a".repeat(32);
        let copies = root.join("unified-data-restore-fixture");
        let source = root.join("unified-data/backups").join(&id);
        fs::create_dir_all(&copies).unwrap();
        fs::create_dir_all(&source).unwrap();
        let m = br#"{"entries":[]}"#;
        fs::write(source.join("manifest.json"), m).unwrap();
        fs::write(
            copies.join("restore-receipt.json"),
            json!({
                "in_place":false,"status":"verified","backup_id":id,
                "manifest_sha256":hex::encode(Sha256::digest(m))
            })
            .to_string(),
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let single = scan(&copies, t.path(), &json!({}), &cancel);
        assert!(!single.to_string().contains("回执摘要匹配"));
        let whole = scan(&root, t.path(), &json!({}), &cancel);
        assert!(whole.to_string().contains("原备份清单与回执摘要匹配"));
    }
}
