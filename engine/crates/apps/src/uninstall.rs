//! 关联目录必须依赖同一签名计划中已成功移除的唯一应用本体。
use super::*;
use sha2::{Digest, Sha256};
use talos_protocol::FileSnapshot;
use talos_security::fs_guard::canonical_no_symlink;

pub(super) fn bundle_key(path: &Path, id: &str) -> String {
    let mut h = Sha256::new();
    h.update(path.as_os_str().as_encoded_bytes());
    h.update([0]);
    h.update(id.to_ascii_lowercase());
    format!("uninstall-app-{}", hex::encode(h.finalize()))
}
pub(super) fn related(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{b}.")) || b.starts_with(&format!("{a}."))
}
fn parent(item: &PlanItem) -> Option<(&str, &Path, &str)> {
    let id = item.metadata["bundleId"].as_str()?;
    let app = Path::new(item.metadata["ownerPath"].as_str()?);
    let group = item.metadata["ownerId"].as_str()?;
    if id.is_empty() || !app.is_absolute() || group != bundle_key(app, id) {
        return None;
    }
    Some((id, app, group))
}
fn body(item: &PlanItem) -> bool {
    item.metadata["role"] == "app_bundle"
}
fn associated(path: &Path, home: &Path, bundle: &str) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Some(leaf) = path.file_name().and_then(|v| v.to_str()) else {
        return false;
    };
    let name = leaf.to_lowercase();
    let id = bundle.to_lowercase();
    let dir = home.join("Library");
    [
        "Application Support",
        "Caches",
        "Preferences",
        "Containers",
        "Saved Application State",
        "Logs",
        "HTTPStorages",
        "WebKit",
    ]
    .iter()
    .any(|n| parent == dir.join(n))
        && (name == id || name == format!("{id}.plist") || name == format!("{id}.savedstate"))
}
pub(super) fn protect_groups(items: &mut [PlanItem]) {
    let mut valid = HashSet::new();
    for it in items.iter_mut().filter(|x| body(x)) {
        if it.snapshot.is_none()
            || it.metadata["ownerPlist"].is_null()
            || it.metadata["conflict"] == true
        {
            it.protected = true;
            it.selected_by_default = false;
            it.reason = Some("应用身份不唯一或无法核实，保留整组。".into());
        }
        if !it.protected {
            valid.insert(it.id.clone());
        }
    }
    for it in items.iter_mut().filter(|x| !body(x)) {
        if it.snapshot.is_none() || !parent(it).is_some_and(|(_, _, owner)| valid.contains(owner)) {
            it.protected = true;
            it.selected_by_default = false;
            it.reason = Some("应用本体受保护，关联资料一并保留。".into());
        }
    }
}

pub fn validate_uninstall_selection(items: &mut [PlanItem]) -> Result<(), String> {
    let mut owners = HashSet::new();
    let mut bundles = HashSet::new();
    for it in items.iter().filter(|x| body(x)) {
        let Some((id, path, key)) = parent(it) else {
            return Err("旧卸载计划不含完整身份，请重新扫描。".into());
        };
        if it.protected
            || it.id != key
            || it.path.as_deref().map(Path::new) != Some(path)
            || it.metadata["conflict"] == true
            || !owners.insert(key.to_string())
            || !bundles.insert(id.to_lowercase())
        {
            return Err("应用本体不可操作或有重复标识。".into());
        }
    }
    for it in items.iter().filter(|x| !body(x)) {
        if it.protected
            || it.metadata["role"] != "remnant"
            || !parent(it).is_some_and(|(_, _, key)| owners.contains(key))
        {
            return Err("不可单独卸载关联资料，请同时核对应用本体。".into());
        }
    }
    items.sort_by_key(|it| !body(it));
    Ok(())
}

fn read_identifier(app: &Path) -> Option<String> {
    let info = app.join("Contents/Info.plist");
    canonical_no_symlink(info.to_str()?).ok()?;
    let plist = plist::Value::from_file(info).ok()?;
    Some(
        plist
            .as_dictionary()?
            .get("CFBundleIdentifier")?
            .as_string()?
            .trim()
            .to_ascii_lowercase(),
    )
}

fn conflict(home: &Path, original: &Path, bundle: &str, remnant: bool) -> bool {
    let id = bundle.to_lowercase();
    for root in [
        home.join("Applications"),
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ] {
        let list = match fs::read_dir(&root) {
            Ok(x) => x,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        for e in list {
            let Ok(entry) = e else { return true };
            let path = entry.path();
            if path == original || path.extension().and_then(|s| s.to_str()) != Some("app") {
                continue;
            }
            if let Some(other) = read_identifier(&path)
                && (other == id || remnant && related(&other, &id))
            {
                return true;
            }
        }
    }
    false
}

fn running(app: &Path, id: &str, paths: &HashSet<String>) -> bool {
    let id_lower = id.to_ascii_lowercase();
    let child_prefix = format!("{id_lower}.");
    paths.iter().map(Path::new).any(|p| {
        p.starts_with(app)
            || p.ancestors().any(|dir| {
                dir.extension().and_then(|s| s.to_str()) == Some("app")
                    && (dir.file_name() == app.file_name()
                        || read_identifier(dir).is_some_and(|b| {
                            b == id_lower || b.starts_with(&child_prefix)
                        }))
            })
    })
}

pub fn execute_uninstall_grouped(
    item: &PlanItem,
    trash: Option<&Path>,
    custom: &[String],
    results: &[ExecutionItemResult],
) -> ExecutionItemResult {
    execute_for_home(
        item,
        trash,
        custom,
        results,
        &protection::current_home(),
        &running_executable_paths(),
    )
}

fn execute_for_home(
    item: &PlanItem,
    trash: Option<&Path>,
    custom: &[String],
    results: &[ExecutionItemResult],
    home: &Path,
    running_paths: &HashSet<String>,
) -> ExecutionItemResult {
    let skip = |m: &str| ExecutionItemResult {
        id: item.id.clone(),
        title: item.title.clone(),
        status: ItemStatus::Skipped,
        bytes: 0,
        message: m.into(),
    };
    let Some((id, app, key)) = parent(item) else {
        return skip("应用身份信息不完整，保留整组。");
    };
    let Some(path) = item.path.as_deref().map(Path::new) else {
        return skip("缺少路径。");
    };
    if item.protected
        || protection::custom_matches(app, custom)
        || running_paths.is_empty()
        || running(app, id, running_paths)
    {
        return skip("应用受保护、正在运行或运行状态无法核实，保留关联资料。");
    }
    if app.parent() != Some(Path::new("/Applications"))
        && app.parent() != Some(home.join("Applications").as_path())
    {
        return skip("应用不在已确认的应用目录。");
    }
    if body(item) {
        if item.id != key
            || path != app
            || item.metadata["conflict"] == true
            || !read_identifier(app).is_some_and(|v| v.eq_ignore_ascii_case(id))
        {
            return skip("应用标识已变化，保留整组。");
        }
        let Ok(plist) = serde_json::from_value::<FileSnapshot>(item.metadata["ownerPlist"].clone())
        else {
            return skip("缺少应用标识快照。");
        };
        if Path::new(&plist.path) != app.join("Contents/Info.plist")
            || !verify_snapshot(&plist).unwrap_or(false)
        {
            return skip("应用身份文件已变化。");
        }
    } else if item.metadata["role"] != "remnant"
        || !associated(path, home, id)
        || !results
            .iter()
            .any(|r| r.id == key && r.status == ItemStatus::Success)
        || !app.try_exists().is_ok_and(|v| !v)
        || app.is_symlink()
    {
        return skip("未确认对应本体成功移出或目录归属异常，保留关联资料。");
    }
    if conflict(home, app, id, !body(item)) {
        return skip("应用标识冲突或目录归属不唯一，已保留。");
    }
    move_uninstall_item(item, trash, custom)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, InstalledApp) {
        let dir = tempfile::tempdir().unwrap();
        let h = dir.path().canonicalize().unwrap();
        let app = h.join("Applications/OrbitSample.app");
        let file = h.join("Library/Preferences/com.orbit-test.securityfixture.plist");
        fs::create_dir_all(app.join("Contents")).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "fixture").unwrap();
        fs::write(app.join("Contents/Info.plist"),r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.orbit-test.securityfixture</string></dict></plist>"#).unwrap();
        let app_info = inspect_app_bundle(&app, &HashSet::new()).unwrap();
        (dir, h, app, file, app_info)
    }

    #[test]
    fn blocked_owner_also_protects_preferences() {
        let (_dir, h, app, _, info) = setup();
        let p = app.to_string_lossy().to_string();
        let list = build_uninstall_plan_items_with_protected(
            &h,
            std::slice::from_ref(&p),
            &[info],
            std::slice::from_ref(&p),
        );
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|i| i.protected && !i.selected_by_default));
    }

    #[test]
    fn conflict_is_protected_and_not_merged_by_id() {
        let (_dir, h, app, _, info) = setup();
        let other = h.join("Applications/Another.app");
        fs::create_dir_all(other.join("Contents")).unwrap();
        fs::copy(
            app.join("Contents/Info.plist"),
            other.join("Contents/Info.plist"),
        )
        .unwrap();
        let app2 = inspect_app_bundle(&other, &HashSet::new()).unwrap();
        let paths = vec![info.path.clone(), app2.path.clone()];
        let list = build_uninstall_plan_items(&h, &paths, &[info, app2]);
        assert_eq!(list.len(), 3);
        assert_eq!(list.iter().map(|e| &e.id).collect::<HashSet<_>>().len(), 3);
        assert!(list.iter().all(|e| e.protected));
    }

    #[test]
    fn only_move_remnants_after_verified_owner_removal() {
        let (_dir, h, app, file, info) = setup();
        let trash = h.join("bin");
        fs::create_dir(&trash).unwrap();
        let mut plan = build_uninstall_plan_items(
            &h,
            std::slice::from_ref(&info.path),
            std::slice::from_ref(&info),
        );
        assert_eq!(plan.len(), 2);
        assert!(validate_uninstall_selection(&mut plan[1..]).is_err());
        plan.reverse();
        validate_uninstall_selection(&mut plan).unwrap();
        let live = HashSet::from([app
            .join("Contents/MacOS/Sample")
            .to_string_lossy()
            .to_string()]);
        let idle = HashSet::from(["/system/mock".to_string()]);
        let run = |i, results: &[ExecutionItemResult], paths| {
            execute_for_home(&plan[i], Some(&trash), &[], results, &h, paths)
        };
        let no = run(0, &[], &live);
        assert_eq!(no.status, ItemStatus::Skipped);
        assert_eq!(run(1, &[no], &idle).status, ItemStatus::Skipped);
        assert!(file.exists());
        let failed = execute_for_home(
            &plan[0],
            Some(&h.join("does-not-exist")),
            &[],
            &[],
            &h,
            &idle,
        );
        assert_eq!(failed.status, ItemStatus::Failed);
        assert_eq!(run(1, &[failed], &idle).status, ItemStatus::Skipped);
        assert!(file.is_file() && app.is_dir());
        let ok = run(0, &[], &idle);
        assert_eq!(ok.status, ItemStatus::Success, "{}", ok.message);
        assert_eq!(run(1, &[], &idle).status, ItemStatus::Skipped);
        assert_eq!(
            run(1, std::slice::from_ref(&ok), &live).status,
            ItemStatus::Skipped
        );
        assert_eq!(run(1, &[ok], &idle).status, ItemStatus::Success);
        assert!(!file.exists() && trash.join(file.file_name().unwrap()).exists());
    }
}
