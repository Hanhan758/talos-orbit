//! 枚举可见应用。更新检查只读 Info.plist，不递归统计体积，也不扩大卸载范围。
use super::*;
use std::collections::BTreeMap;
use talos_security::fs_guard::canonical_no_symlink;

fn discover(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n.starts_with('.')
            || n.ends_with(".noindex")
            || n.ends_with(" Backups")
            || n == "Backups"
        {
            continue;
        }
        if path == Path::new("/Applications/Safari.app") && path.is_symlink() {
            if let Ok(real) = path.canonicalize()
                && real.starts_with("/System")
                && real.ends_with("Safari.app")
            {
                out.push(real);
            }
        } else if e.file_type().is_ok_and(|t| t.is_dir()) {
            if n.ends_with(".app") {
                out.push(path);
            } else if depth > 0 && (path.extension().is_none() || n.ends_with(".localized")) {
                discover(&path, depth - 1, out);
            }
        }
    }
}

pub(super) fn scan(home: &Path, with_size: bool) -> Vec<InstalledApp> {
    let mut paths = Vec::new();
    for root in [PathBuf::from("/Applications"), home.join("Applications")] {
        discover(&root, 2, &mut paths);
    }
    if let Some(users) = home.parent()
        && let Ok(games) = fs::read_dir(users.join("Shared/Epic Games"))
    {
        for e in games.flatten() {
            if e.file_name().to_string_lossy().starts_with("UE_") {
                paths.push(e.path().join("Engine/Binaries/Mac/UnrealEditor.app"));
            }
        }
    }
    let running = if with_size {
        running_executable_paths()
    } else {
        HashSet::new()
    };
    paths.sort();
    let mut seen = BTreeMap::new();
    let apps: Vec<_> = paths
        .par_iter()
        .filter_map(|p| inspect(p, &running, with_size))
        .collect();
    // 更新源还需要逐路径核对 Cask 及同一 Bundle ID 下的不同安装版本。
    if !with_size {
        return apps;
    }
    for mut app in apps {
        // 同一 Bundle 的多份真实安装须保留卸载冲突信息，不能用去重解除保护。
        let mut key = app.bundle_id.to_ascii_lowercase();
        if key == "com.epicgames.unrealeditor" {
            key.push_str(&app.version);
        }
        if let Some(previous) = seen.get_mut(&key) {
            let prior: &mut InstalledApp = previous;
            if (app.running && !prior.running)
                || (app.running == prior.running
                    && updates::compare(&app.version, &prior.version)
                        == Some(std::cmp::Ordering::Greater))
            {
                std::mem::swap(prior, &mut app);
            }
            prior.protected = true;
            prior.protected_reason = Some("存在多个安装副本，请先核对来源。".into());
        } else {
            seen.insert(key, app);
        }
    }
    let mut apps: Vec<_> = seen.into_values().collect();
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps
}

fn field(d: &plist::Dictionary, key: &str) -> Option<String> {
    let v = d.get(key)?;
    let s = v
        .as_string()
        .map(str::to_owned)
        .or_else(|| v.as_unsigned_integer().map(|n| n.to_string()))?;
    let s = s.trim();
    (!s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)).then(|| s.into())
}
fn version(d: &plist::Dictionary, bundle: &str) -> String {
    let short = field(d, "CFBundleShortVersionString");
    let build = field(d, "CFBundleVersion");
    match (bundle, short.as_deref(), build.as_deref()) {
        ("com.tencent.meeting", Some(v), Some(b))
            if v.split('.').count() == 3 && b.parse::<u64>().is_ok() =>
        {
            format!("{v}.{b}")
        }
        ("com.google.drivefs", Some(v), Some(b)) if b.starts_with(&format!("{v}.")) => b.to_owned(),
        _ => short.or(build).unwrap_or_else(|| "未知".into()),
    }
}
pub(super) fn inspect(
    path: &Path,
    running_exes: &HashSet<String>,
    with_size: bool,
) -> Option<InstalledApp> {
    let file = canonical_no_symlink(path.join("Contents/Info.plist").to_str()?).ok()?;
    let plist = plist::Value::from_file(file).ok()?;
    let dict = plist.as_dictionary()?;
    let path_str = path.to_str()?.to_owned();
    let bundle = field(dict, "CFBundleIdentifier");
    let missing = bundle.is_none();
    let bundle_id = bundle.unwrap_or_else(|| uninstall::bundle_key(path, "unidentified"));
    let name = field(dict, "CFBundleDisplayName")
        .or_else(|| field(dict, "CFBundleName"))
        .unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
    let version = version(dict, &bundle_id);
    let running = running_exes.iter().any(|p| Path::new(p).starts_with(path));
    let protected_reason = if missing {
        Some("缺少 Bundle ID，仅展示。")
    } else if matches!(
        bundle_id.as_str(),
        "local.talos.orbit" | "local.talos.mac-care"
    ) {
        Some("当前正在使用的 TALOS Orbit 本体受保护。")
    } else if path.starts_with("/System")
        || !path.parent().is_some_and(|p| p.ends_with("Applications"))
    {
        Some("系统应用或由其他程序管理，请通过原渠道处理。")
    } else if running {
        Some("应用正在运行中，请先退出后再卸载。")
    } else {
        None
    };
    Some(InstalledApp {
        id: format!("app:{bundle_id}:{path_str}"),
        name,
        bundle_id,
        version,
        path: path_str,
        bytes: if with_size {
            accurate_dir_size(path)
        } else {
            0
        },
        running,
        protected: protected_reason.is_some(),
        protected_reason: protected_reason.map(str::to_owned),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_short_falls_back_and_build_is_only_appended_for_known_apps() {
        let mut d = plist::Dictionary::new();
        d.insert("CFBundleShortVersionString".into(), " ".into());
        d.insert("CFBundleVersion".into(), "1.1.3".into());
        assert_eq!(version(&d, "freecad"), "1.1.3");
        d.insert("CFBundleShortVersionString".into(), "3.50.0".into());
        d.insert("CFBundleVersion".into(), "440".into());
        assert_eq!(version(&d, "com.tencent.meeting"), "3.50.0.440");
        assert_eq!(version(&d, "other"), "3.50.0");
    }
    #[test]
    fn bounded_search_skips_nested_helpers_and_hidden_backups() {
        let t = tempfile::tempdir().unwrap();
        for p in [
            "Visible.app/Contents/Helper.app",
            "Chrome Apps.localized/X.app",
            ".old.app",
            "Agent Backups/Old.app",
        ] {
            fs::create_dir_all(t.path().join(p)).unwrap();
        }
        let mut out = vec![];
        discover(t.path(), 2, &mut out);
        assert_eq!(out.len(), 2);
    }
}
