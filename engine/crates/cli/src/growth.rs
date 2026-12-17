//! 本机按日保留目录级容量；只采集路径、时间和计数，不保存内容。
use super::insights::{item, private, scan_root};
use chrono::{Local, NaiveDate};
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
use talos_security::SecurityError;
use talos_security::fs_guard::{
    canonical_no_symlink, ensure_private_dir, secure_read, secure_write,
};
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
#[derive(Serialize, Deserialize, Clone, Default)]
struct Point {
    day: NaiveDate,
    at: i64,
    values: BTreeMap<String, u64>,
    #[serde(default)]
    gaps: u64,
}
#[derive(Serialize, Deserialize, Default)]
struct History {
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
fn render(h: &History, home: &Path, days: i64, custom: bool) -> Value {
    let Some(cur) = h.daily.last() else {
        return json!({"items":[],"notes":["等待首次采样。"]});
    };
    let date = cur.day - chrono::Duration::days(days);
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
        let path = home.join(k);
        let title = if custom {
            k.clone()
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
                    k,
                    "该路径已不在本次结果中，可能已移走或更名",
                    0,
                    &home.join(k),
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
    if cur.gaps > 0 || base.is_some_and(|b| b.gaps > 0) {
        notes.push("部分路径不可读，变化可能受权限影响。".into());
    }
    notes.push("同卷硬链接只计一次，APFS 同族共享块取最大共享量估算，计入首个路径。受权限限制或部分共享时存在误差；不等于磁盘净增量。后台仅在应用运行时按日采样常用目录。".into());
    json!({"items":items,"series":series,"notes":notes})
}
fn stamp(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|v| v.with_timezone(&Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_default()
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
    let id = if custom {
        hex::encode(Sha256::digest(scope.as_os_str().as_encoded_bytes()))
    } else {
        "apps".into()
    };
    let dir = ensure_private_dir(&state.join("growth")).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{id}.json"));
    let mut h: History = if file.try_exists().map_err(|e| e.to_string())? {
        serde_json::from_slice(&secure_read(&file).map_err(|e| e.to_string())?)
            .map_err(|_| "容量历史不可读，已保留原记录。")?
    } else {
        History::default()
    };
    let now = Local::now();
    if let Some(last) = h.daily.last()
        && (p["historyOnly"] == true || (p["automatic"] == true && last.day == now.date_naive()))
    {
        return Ok(render(&h, &scope, days, custom));
    }
    let mut cur = Point {
        day: now.date_naive(),
        at: now.timestamp(),
        ..Point::default()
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
        cur.values.insert(k, bytes);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消采样。".into());
    }
    write_point(&mut h, cur);
    secure_write(&file, &serde_json::to_vec(&h).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(render(&h, &scope, days, custom))
}
#[cfg(test)]
mod tests {
    use super::*;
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
}
