//! Apple 同时提供当前分支补丁与大版本迁移。只保留一个系统更新身份。
use super::*;
use std::cmp::Ordering;
use std::process::Command;
use std::time::Duration;

fn labels(s: &str) -> Vec<String> {
    s.lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("* Label: ")
                .or_else(|| l.trim().strip_prefix("- Label: "))
                .map(str::to_owned)
        })
        .collect()
}

fn recommended() -> Vec<String> {
    let path = Path::new("/Library/Preferences/com.apple.SoftwareUpdate.plist");
    let Some(pl) = plist::Value::from_file(path).ok() else {
        return vec![];
    };
    let Some(dict) = pl.as_dictionary() else {
        return vec![];
    };
    let fresh = ["LastSuccessfulDate", "LastSuccessfulBackgroundMSUScanDate"]
        .iter()
        .any(|k| {
            dict.get(k)
                .and_then(plist::Value::as_date)
                .map(std::time::SystemTime::from)
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d < Duration::from_secs(86400))
        });
    if !fresh {
        return vec![];
    }
    dict.get("RecommendedUpdates")
        .and_then(plist::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let d = v.as_dictionary()?;
            let name = d.get("Display Name")?.as_string()?;
            let ver = d.get("Display Version")?.as_string()?;
            Some(format!("{name} {ver}"))
        })
        .collect()
}

fn resolve(lines: &[String], os: &str, safari: Option<&str>, cache: bool) -> Vec<Finding> {
    let mut targets = vec![];
    let mut browser = vec![];
    let mut out = Vec::new();
    for l in lines {
        let title = l.split('-').next().unwrap_or_default();
        let v = title
            .split_whitespace()
            .rev()
            .find(|v| v.contains('.') && compare(v, v).is_some());
        if l.starts_with("macOS ") {
            if let Some(v) = v {
                targets.push(v);
            }
        } else if l.starts_with("Safari") {
            let v = v.or_else(|| l.rsplit_once('-').map(|(_, v)| v));
            if let Some(v) = v {
                browser.push(v);
            }
        } else if !cache {
            // 例如 Command Line Tools。仅信任系统实际列出的标签，不猜测本机版本。
            let (name, target) = l
                .rsplit_once('-')
                .filter(|(_, v)| compare(v, v).is_some())
                .unwrap_or((l.as_str(), ""));
            out.push(
                Finding::new(
                    &format!("apple:{name}"),
                    name,
                    "系统未提供",
                    target,
                    "Apple 软件更新",
                )
                .status(if target.is_empty() {
                    Status::Review
                } else {
                    Status::Available
                })
                .note("由系统软件更新列出。"),
            );
        }
    }
    for (id, name, cur, mut versions) in [
        ("macos", "macOS", os, targets),
        ("com.apple.Safari", "Safari", safari.unwrap_or(""), browser),
    ] {
        if cur.is_empty() && name == "Safari" {
            continue;
        }
        versions.retain(|v| compare(cur, v) == Some(Ordering::Less));
        versions.sort_by(|a, b| compare(a, b).unwrap_or(Ordering::Equal));
        versions.dedup();
        let same = versions
            .iter()
            .copied()
            .rev()
            .find(|v| v.split('.').next() == cur.split('.').next());
        let target = same
            .or_else(|| versions.last().copied())
            .unwrap_or_default();
        let mut row = Finding::new(id, name, cur, target, "Apple 软件更新");
        if !cache && !target.is_empty() {
            row.apple_label = lines
                .iter()
                .find(|line| {
                    if id == "macos" {
                        line.starts_with("macOS ")
                            && line.rsplit_once('-').is_some_and(|(name, _)| {
                                name.split_whitespace().last() == Some(target)
                            })
                    } else {
                        line.starts_with("Safari")
                            && line
                                .rsplit_once('-')
                                .is_some_and(|(_, version)| version == target)
                    }
                })
                .cloned();
        }
        if let Some(other) = versions.last().filter(|v| **v != target) {
            row.note = format!("另可选择 macOS {other}，两条路线只计一次。");
        }
        if cache {
            row.note
                .push_str("实时查询未完成，仅参考最近 24 小时系统推荐。");
            if !target.is_empty() {
                row.status = Status::Review;
            }
        } else if target.is_empty() {
            row.note = "系统未给出可核实的更高版本。".into();
        }
        out.push(row);
    }
    out
}

pub(super) fn scan(cx: &Context, apps: &[InstalledApp]) -> Vec<Finding> {
    let mut cmd = Command::new("/usr/sbin/softwareupdate");
    cmd.env_clear()
        .current_dir("/")
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .arg("--list");
    let result = cx.run(&mut cmd, 40).and_then(|o| {
        let s = String::from_utf8(o.stdout).ok()?;
        (!s.contains("Scan finished with error")
            && !String::from_utf8_lossy(&o.stderr).contains("Error Domain="))
        .then(|| labels(&s))
    });
    let safari = apps
        .iter()
        .find(|a| a.bundle_id == "com.apple.Safari")
        .map(|a| a.version.as_str());
    let cache = result.is_none();
    resolve(
        &result.unwrap_or_else(recommended),
        &cx.os_version,
        safari,
        cache,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternative_major_is_not_a_second_update() {
        let r = resolve(
            &labels(
                "* Label: Safari27.3.1TahoeAuto-27.3.1\n* Label: macOS 27.3.1-26C91\n* Label: macOS Tahoe 26.7.5-25G450",
            ),
            "26.4.1",
            Some("26.4"),
            false,
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].target, "26.7.5");
        assert!(r[0].note.contains("27.3.1"));
        assert_eq!(r[1].target, "27.3.1");
        assert_eq!(resolve(&[], "26", None, true)[0].status, Status::Unknown);
        let tools = resolve(
            &labels("* Label: Command Line Tools for Xcode-26.6"),
            "26.4",
            None,
            false,
        );
        assert_eq!(tools[0].target, "26.6");
        assert_eq!(tools[0].status, Status::Available);
    }
}
