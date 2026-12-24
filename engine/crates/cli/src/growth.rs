//! 本机按日保留目录级容量；只采集路径、时间和计数，不保存内容。
use super::insights::{item, private, scan_root};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use talos_disk::Ledger;
use talos_security::fs_guard::{
    canonical_no_symlink, ensure_private_dir, load_or_create_key, secure_read, secure_write,
    state_lock,
};
use talos_security::{SecurityError, hmac_sha256_hex};
use time::{Date, OffsetDateTime, UtcOffset};
const WATCH: &[(&str, &str)] = &[
    ("Codex 会话", ".codex/sessions"),
    ("Codex 归档", ".codex/archived_sessions"),
    ("Codex 历史库", ".codex/thread_history_1.sqlite"),
    ("Claude 项目", ".claude/projects"),
    (
        "Cursor / Grok Build 快照",
        "Library/Application Support/Cursor/snapshots",
    ),
    ("Cursor 缓存", "Library/Application Support/Cursor/Cache"),
    (
        "Obsidian 共享索引",
        "Library/Application Support/obsidian/IndexedDB",
    ),
    ("Noos 轮换备份", ".local/share/noos/backups"),
    ("Xcode 构建", "Library/Developer/Xcode/DerivedData"),
    ("Cargo 依赖", ".cargo/registry"),
    ("npm 缓存", ".npm/_cacache"),
    ("uv 缓存", ".cache/uv"),
    ("应用缓存", "Library/Caches"),
];
#[derive(Serialize, Deserialize, Clone)]
struct Point {
    day: Date,
    at: i64,
    values: BTreeMap<String, u64>,
    #[serde(default)]
    gaps: u64,
}
#[derive(Serialize, Deserialize, Default)]
struct History {
    #[serde(default)]
    encoded: bool,
    daily: Vec<Point>,
    first: Option<Point>,
}
fn write_point(h: &mut History, p: Point) {
    if h.daily.last().is_some_and(|v| v.day == p.day) {
        h.daily.pop();
    } else {
        h.first = Some(p.clone())
    }
    h.daily.push(p);
    if h.daily.len() > 91 {
        h.daily.drain(..h.daily.len() - 91);
    }
}
fn render(
    h: &History,
    home: &Path,
    days: i64,
    custom: bool,
    labels: &BTreeMap<String, String>,
    paused: bool,
) -> Value {
    let Some(cur) = h.daily.last() else {
        return json!({"items":[],"notes":["等待首次采样。"]});
    };
    let date = cur.day.saturating_sub(time::Duration::days(days));
    let base = h
        .daily
        .iter()
        .rev()
        .skip(1)
        .find(|s| s.day <= date)
        .or_else(|| {
            if h.daily.len() > 1 {
                h.daily.first()
            } else {
                h.first
                    .as_ref()
                    .filter(|v| v.at != cur.at || v.values != cur.values)
            }
        });
    let mut items = vec![];
    for (k, v) in &cur.values {
        let old = base
            .and_then(|p| p.values.get(k))
            .copied()
            .or_else(|| base.filter(|b| b.gaps == 0 && custom).map(|_| 0));
        let delta = old.map(|b| (*v as i64) - (b as i64));
        if *v == 0 && old.unwrap_or(0) == 0 {
            continue;
        }
        // 旧目录不再存在时不复原文件名，也不把历史内容当作路径。
        let label = if custom { labels.get(k) } else { None };
        if !custom && !WATCH.iter().any(|(_, n)| *n == k) {
            continue;
        }
        let path = if custom && label.is_none() {
            std::path::PathBuf::new()
        } else {
            home.join(label.unwrap_or(k))
        };
        let title = if custom {
            label.cloned().unwrap_or_else(|| "已移出的项目".into())
        } else {
            WATCH
                .iter()
                .find(|(_, path)| path == k)
                .map_or_else(|| k.clone(), |(n, _)| n.to_string())
        };
        let cat = if custom {
            "所选目录"
        } else {
            "应用与开发"
        };
        let mut row = item(
            title,
            if old.is_none() {
                "此项首次记录"
            } else if delta.is_some_and(|v| v >= 500_000_000) {
                "增长超过 500 MB，建议复核"
            } else {
                "较基准的占用变化"
            },
            *v,
            &path,
            if delta.is_some_and(|v| v >= 500_000_000) {
                "warning"
            } else {
                "info"
            },
            cat,
        );
        row["delta"] = json!(delta);
        items.push(row)
    }
    if custom
        && cur.gaps == 0
        && let Some(b) = base
    {
        for (k, v) in &b.values {
            if !cur.values.contains_key(k) && *v > 0 {
                let mut row = item(
                    "已移出的项目",
                    "该路径已不在本次结果中，历史未保存原始文件名。",
                    0,
                    Path::new(""),
                    "info",
                    "所选目录",
                );
                row["delta"] = json!(-(*v as i64));
                items.push(row)
            }
        }
    }
    items.sort_by_key(|r| {
        std::cmp::Reverse((
            r["delta"].as_i64().unwrap_or(0),
            r["bytes"].as_u64().unwrap_or(0),
        ))
    });
    let series: Vec<_> = h
        .daily
        .iter()
        .filter(|x| x.day >= date)
        .map(|s| json!({"day":s.day.to_string(),"bytes":s.values.values().sum::<u64>()}))
        .collect();
    let mut notes = vec![match base {
        None => "首份基准已保存，下次采样即可比较变化。".to_string(),
        Some(b) => format!("比较基准 {} · 当前 {}。", stamp(b.at), stamp(cur.at)),
    }];
    if paused {
        notes[0] = "已暂停增长记录，仅展示本次统计或现有历史。".into();
    }
    if cur.gaps > 0 || base.is_some_and(|b| b.gaps > 0) {
        notes.push("部分路径不可读，变化可能受权限影响。".into());
    }
    notes.push("同卷硬链接只计一次，APFS 同族共享块取最大共享量估算，计入首个路径。受权限限制或部分共享时存在误差；不等于磁盘净增量。后台仅在应用运行时按日采样常用目录。".into());
    json!({"items":items,"series":series,"notes":notes})
}
fn stamp(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .map(local)
        .and_then(|v| {
            v.format(time::macros::format_description!(
                "[month]-[day] [hour]:[minute]"
            ))
            .ok()
        })
        .unwrap_or_default()
}
fn local(utc: OffsetDateTime) -> OffsetDateTime {
    utc.to_offset(UtcOffset::local_offset_at(utc).unwrap_or(UtcOffset::UTC))
}

/// 共用磁盘地图的计量规则。栈中仅保存尚未访问的子目录，不积累全部文件路径。
fn measure_scope(
    root: &Path,
    dev: u64,
    history_dir: &Path,
    ledger: &mut Ledger,
    cancel: &AtomicBool,
) -> (u64, u64) {
    let mut stack = vec![root.to_path_buf()];
    let (mut bytes, mut gaps) = (0u64, 0u64);
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if dir == history_dir {
            continue;
        }
        let Ok(meta) = dir.symlink_metadata() else {
            gaps += 1;
            continue;
        };
        if meta.dev() != dev || meta.is_symlink() {
            continue;
        }
        if meta.is_file() {
            bytes = bytes.saturating_add(ledger.account_file(&dir, &meta));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            gaps += 1;
            continue;
        };
        for next in entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(child) = next else {
                gaps += 1;
                continue;
            };
            // 父目录已通过检查。只检查当前组件，在查询元数据前排除私密条目。
            if private(Path::new(&child.file_name())) {
                continue;
            }
            let Ok(m) = child.metadata() else {
                gaps += 1;
                continue;
            };
            if m.dev() != dev || m.is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(child.path());
            } else if m.is_file() {
                bytes = bytes.saturating_add(ledger.account_file(&child.path(), &m));
            }
        }
    }
    (bytes, gaps)
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    recording: bool,
    keep_days: i64,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            recording: true,
            keep_days: 91,
        }
    }
}
fn checked(pref: Preferences) -> Result<Preferences, String> {
    if !matches!(pref.keep_days, 7 | 30 | 91) {
        return Err("保留期限必须是 7、30 或 91 天。".into());
    }
    Ok(pref)
}
pub fn preferences(state: &Path) -> Result<Preferences, String> {
    match secure_read(&state.join("growth-preferences.json")) {
        Ok(data) => {
            checked(serde_json::from_slice(&data).map_err(|_| "采样设置不可读，暂停记录。")?)
        }
        Err(SecurityError::Io(e))
            if e.kind() == std::io::ErrorKind::NotFound
                && !state.join("growth-preferences.json").is_symlink() =>
        {
            Ok(Preferences::default())
        }
        Err(_) => Err("采样设置读取失败，暂停记录。".into()),
    }
}
fn identifier(key: &[u8], scope: &str, name: &str) -> String {
    hmac_sha256_hex(key, format!("growth-v1/{scope}/{name}").as_bytes())
}
fn persist(p: &Path, h: &History) -> Result<(), String> {
    secure_write(p, &serde_json::to_vec(h).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
fn history_files(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let f = item.map_err(|e| e.to_string())?.path();
        let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if f.extension().is_some_and(|x| x == "json")
            && (stem == "apps" || (stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            let m = f.symlink_metadata().map_err(|e| e.to_string())?;
            if !m.is_file()
                || m.nlink() != 1
                || m.uid() != talos_security::fs_guard::current_uid()
                || m.mode() & 0o077 != 0
                || m.len() > 64 * 1024 * 1024
            {
                return Err("历史文件异常，未继续。".into());
            }
            entries.push(f)
        }
    }
    Ok(entries)
}
fn maintain(dir: &Path, key: &[u8], today: Date, keep: i64) -> Result<(), String> {
    let cutoff = today.saturating_sub(time::Duration::days(keep - 1));
    for path in history_files(dir)? {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("历史范围不明。")?;
        let mut h: History =
            serde_json::from_slice(&secure_read(&path).map_err(|e| e.to_string())?)
                .map_err(|_| "历史格式异常，已保留原件。")?;
        let old = h.daily.len();
        h.daily.retain(|p| p.day >= cutoff);
        let expired = h.first.as_ref().is_some_and(|p| p.day < cutoff);
        if expired {
            h.first = None;
        }
        let migrate = id != "apps" && !h.encoded;
        if migrate {
            for point in h.daily.iter_mut().chain(h.first.iter_mut()) {
                point.values = std::mem::take(&mut point.values)
                    .into_iter()
                    .map(|(k, b)| (identifier(key, id, &k), b))
                    .collect();
            }
            h.encoded = true;
        }
        if migrate || expired || old != h.daily.len() {
            persist(&path, &h)?
        }
    }
    Ok(())
}
pub fn control(state: &Path, p: &Value, clear: bool) -> Result<Preferences, String> {
    let _lock = state_lock(&state.join("growth.lock"), false).map_err(|e| e.to_string())?;
    let dir = ensure_private_dir(&state.join("growth")).map_err(|e| e.to_string())?;
    if clear {
        if p["confirmClear"] != true {
            return Err("未确认清除容量历史。".into());
        }
        let current = preferences(state)?;
        // 只清除 Orbit 自有采样，拒绝链接，不接收外部传入的文件路径。
        for f in history_files(&dir)? {
            let _: History = serde_json::from_slice(&secure_read(&f).map_err(|e| e.to_string())?)
                .map_err(|_| "历史文件无法确认，保留原件。")?;
            persist(&f, &History::default())?;
        }
        return Ok(current);
    }
    let new = checked(
        serde_json::from_value::<Preferences>(p["preferences"].clone())
            .map_err(|_| "增长设置不完整。")?,
    )?;
    secure_write(
        &state.join("growth-preferences.json"),
        &serde_json::to_vec(&new).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let key = load_or_create_key(&state.join("growth-names.key")).map_err(|e| e.to_string())?;
    maintain(
        &dir,
        &key,
        local(OffsetDateTime::now_utc()).date(),
        new.keep_days,
    )?;
    Ok(new)
}

pub fn sample(home: &Path, state: &Path, p: &Value, cancel: &AtomicBool) -> Result<Value, String> {
    let custom = p
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let scope = if custom {
        scan_root(p)?
    } else {
        home.to_path_buf()
    };
    let days = p
        .get("days")
        .and_then(Value::as_i64)
        .unwrap_or(7)
        .clamp(1, 90);
    let _lock = state_lock(&state.join("growth.lock"), false).map_err(|e| e.to_string())?;
    let policy = preferences(state)?;
    let id = if custom {
        hex::encode(Sha256::digest(scope.as_os_str().as_encoded_bytes()))
    } else {
        "apps".into()
    };
    let dir = ensure_private_dir(&state.join("growth")).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{id}.json"));
    let now = local(OffsetDateTime::now_utc());
    let key = load_or_create_key(&state.join("growth-names.key")).map_err(|e| e.to_string())?;
    maintain(&dir, &key, now.date(), policy.keep_days)?;
    let mut h: History = if file.try_exists().map_err(|e| e.to_string())? {
        serde_json::from_slice(&secure_read(&file).map_err(|e| e.to_string())?)
            .map_err(|_| "容量历史不可读，已保留原记录。")?
    } else {
        History::default()
    };
    if custom {
        h.encoded = true;
    }
    if !custom
        && (p["historyOnly"] == true
            || (p["automatic"] == true
                && (!policy.recording
                    || h.daily.last().is_some_and(|last| last.day == now.date()))))
    {
        return Ok(render(
            &h,
            &scope,
            days,
            false,
            &BTreeMap::new(),
            !policy.recording,
        ));
    }
    let mut cur = Point {
        day: now.date(),
        at: now.unix_timestamp(),
        values: BTreeMap::new(),
        gaps: 0,
    };
    let mut ledger = Ledger::default();
    let dev = scope.metadata().map_err(|e| e.to_string())?.dev();
    let history_dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let mut keys: Vec<String> = if custom {
        fs::read_dir(&scope)
            .map_err(|e| e.to_string())?
            .filter_map(|f| match f {
                Ok(f) => f.file_name().into_string().map_err(|_| cur.gaps += 1).ok(),
                Err(_) => {
                    cur.gaps += 1;
                    None
                }
            })
            .collect()
    } else {
        WATCH.iter().map(|x| x.1.to_string()).collect()
    };
    let labels: BTreeMap<_, _> = if custom {
        keys.iter()
            .filter(|k| !private(Path::new(k)))
            .map(|k| (identifier(&key, &id, k), k.clone()))
            .collect()
    } else {
        BTreeMap::new()
    };
    if p["historyOnly"] == true {
        return Ok(render(&h, &scope, days, custom, &labels, !policy.recording));
    }
    // 和磁盘地图一致，以路径顺序确定共享块的归属，避免每次枚举顺序不同造成虚假波动。
    keys.sort();
    for k in keys {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消，未写入不完整采样。".into());
        }
        let path = scope.join(&k);
        if private(&path) {
            continue;
        }
        let target = match canonical_no_symlink(&path.to_string_lossy()) {
            Ok(target) => target,
            Err(SecurityError::Io(e)) if !custom && e.kind() == std::io::ErrorKind::NotFound => {
                cur.values.insert(k, 0);
                continue;
            }
            Err(_) => {
                cur.gaps += 1;
                continue;
            }
        };
        if target.starts_with(&history_dir) || private(&target) {
            continue;
        }
        let (bytes, gaps) = measure_scope(&target, dev, &history_dir, &mut ledger, cancel);
        cur.gaps += gaps;
        let name = if custom { identifier(&key, &id, &k) } else { k };
        cur.values.insert(name, bytes);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消采样。".into());
    }
    write_point(&mut h, cur);
    if policy.recording {
        persist(&file, &h)?;
    }
    Ok(render(&h, &scope, days, custom, &labels, !policy.recording))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_names_pause_and_clear_are_scoped() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("work");
        let state = t.path().join("state");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("sample-name"), vec![5; 4096]).unwrap();
        let p = json!({"path":data});
        let c = AtomicBool::new(false);
        let r = sample(t.path(), &state, &p, &c).unwrap();
        assert_eq!(r["items"][0]["title"], "sample-name");
        let f = history_files(&state.join("growth")).unwrap().pop().unwrap();
        let pre = fs::read_to_string(&f).unwrap();
        assert!(!pre.contains("sample-name"));
        control(
            &state,
            &json!({"preferences":{"recording":false,"keepDays":7}}),
            false,
        )
        .unwrap();
        fs::write(data.join("second"), vec![3; 4096]).unwrap();
        sample(t.path(), &state, &p, &c).unwrap();
        assert_eq!(pre, fs::read_to_string(&f).unwrap());
        assert!(control(&state, &json!({}), true).is_err());
        control(&state, &json!({"confirmClear":true}), true).unwrap();
        assert!(data.join("sample-name").exists() && preferences(&state).unwrap().keep_days == 7);
        assert_eq!(
            sample(
                t.path(),
                &state,
                &json!({"path":data,"historyOnly":true}),
                &c
            )
            .unwrap()["items"],
            json!([])
        );
    }
    #[test]
    fn growth_baseline_deltas_and_history() {
        let t = tempfile::tempdir().unwrap();
        let h = t.path();
        let state = h.join("state");
        let data = h.join("work");
        fs::create_dir(&data).unwrap();
        let p = json!({"path":data});
        let c = AtomicBool::new(false);
        let old = sample(h, &state, &p, &c).unwrap();
        assert_eq!(old["series"].as_array().unwrap().len(), 1);
        fs::write(data.join("blob"), vec![1; 20480]).unwrap();
        let new = sample(h, &state, &p, &c).unwrap();
        assert!(new["items"][0]["delta"].as_i64().unwrap() > 0);
        c.store(true, Ordering::Relaxed);
        assert!(sample(h, &state, &p, &c).is_err());
    }

    fn assert_single_copy(home: &Path, root: &Path, opts: &Value) {
        let state = home.join("orbit-state");
        let c = AtomicBool::new(false);
        let report = sample(home, &state, opts, &c).unwrap();
        let again = sample(home, &state, opts, &c).unwrap();
        let map = talos_disk::scan_directory(
            root.to_str().unwrap(),
            &std::sync::Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let series = report["series"].as_array().unwrap();
        assert_eq!(series.last().unwrap()["bytes"], map.total_bytes);
        assert_eq!(map.total_bytes, 65536);
        assert_eq!(report["items"].as_array().unwrap().len(), 1);
        assert_eq!(again["items"][0]["bytes"], 65536);
        assert_eq!(report["items"][0]["path"], again["items"][0]["path"]);
    }

    #[test]
    fn selected_root_shares_hardlinks_and_skips_private_entries() {
        let t = tempfile::tempdir().unwrap();
        let h = t.path();
        let r = h.join("work");
        let a = r.join("a");
        let b = r.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("blob"), vec![3u8; 65536]).unwrap();
        fs::hard_link(a.join("blob"), b.join("copy")).unwrap();
        assert_single_copy(h, &r, &json!({"path":r}));
        fs::create_dir(a.join(".talos-private")).unwrap();
        fs::write(a.join(".talos-private/skip"), vec![1u8; 8192]).unwrap();
        fs::write(r.join("CONFIDENTIAL.txt"), vec![2u8; 16384]).unwrap();
        std::os::unix::fs::symlink(a.join("blob"), b.join("symlink")).unwrap();
        let view = sample(
            h,
            &h.join("state"),
            &json!({"path":r}),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(view["series"][0]["bytes"], 65536);
        assert_eq!(view["items"].as_array().unwrap().len(), 1);
        assert_eq!(view["items"][0]["title"], "a");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn watched_and_selected_paths_share_apfs_clone_and_hardlink_accounting() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let t = tempfile::tempdir().unwrap();
        let h = t.path().canonicalize().unwrap();
        let r = h.join(".codex");
        let a = r.join("archived_sessions");
        let b = r.join("sessions");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let src = a.join("history");
        let dst = b.join("copy");
        fs::write(&src, vec![7u8; 65536]).unwrap();
        let from = CString::new(src.as_os_str().as_bytes()).unwrap();
        let to = CString::new(dst.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) }, 0);
        fs::hard_link(&src, r.join("thread_history_1.sqlite")).unwrap();
        assert_single_copy(&h, &r, &json!({}));
        assert_single_copy(&h, &r, &json!({"path":r}));
    }
    #[test]
    fn old_iso_dates_migrate_and_expire_by_calendar_day() {
        let t = tempfile::tempdir().unwrap();
        let dir = ensure_private_dir(&t.path().join("growth")).unwrap();
        let p = dir.join(format!("{}.json", "1".repeat(64)));
        let old = json!({"first":null,"daily":[{"day":"2026-11-01","at":11,"values":{"private-label":8}},{"day":"2026-12-16","at":16,"values":{"recent-label":22}}]});
        secure_write(&p, old.to_string().as_bytes()).unwrap();
        let day = time::macros::date!(2026 - 12 - 17);
        maintain(&dir, &[3; 32], day, 7).unwrap();
        let bytes = secure_read(&p).unwrap();
        let migrated: History = serde_json::from_slice(&bytes).unwrap();
        assert!(migrated.encoded && migrated.daily.len() == 1);
        assert_eq!(migrated.daily[0].values.values().copied().sum::<u64>(), 22);
        assert!(!String::from_utf8(bytes).unwrap().contains("label"));
    }
}
