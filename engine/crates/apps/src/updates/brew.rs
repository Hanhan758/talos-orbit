//! 目录只交给 Homebrew 刷新和验签；版本从活动 keg 与真实 app 取得。
//! 保留完整收据用于执行前核验，不能将展示版本（例如去掉构建哈希）作为升级凭据。
use super::super::commands::{brew_command, brew_identity, find_brew, valid_token};
use super::*;
use std::cmp::Ordering;

pub(super) fn scan(cx: &Context, apps: &[InstalledApp]) -> (Vec<Finding>, Vec<String>) {
    let Some(brew) = find_brew() else {
        return (
            vec![],
            vec!["未找到可信的 Homebrew，已继续检查其他来源。".into()],
        );
    };
    let (tool, catalog) = rayon::join(
        || manager(cx, &brew),
        || {
            let mut cmd = brew_command(&brew);
            cmd.args(["outdated", "--greedy", "--json=v2"])
                .env("HOMEBREW_FORCE_API_AUTO_UPDATE", "1")
                .env("HOMEBREW_API_AUTO_UPDATE_SECS", "900");
            cx.run(&mut cmd, 40)
        },
    );
    let mut rows = vec![tool];
    let mut warnings = vec![];
    let data = catalog
        .as_ref()
        .and_then(|out| serde_json::from_slice::<Value>(&out.stdout).ok())
        .filter(|v| v["formulae"].is_array() && v["casks"].is_array());
    let fresh = catalog.as_ref().is_some_and(|out| {
        let err = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
        !["failed", "error:", "using cached", "could not", "fallback"]
            .iter()
            .any(|s| err.contains(s))
    }) && data.is_some();
    if !fresh {
        warnings.push("Homebrew 无法核实最新目录，已将相关结果标为待核对或未验证。".into());
    }
    let report = data.unwrap_or_default();
    let Some(prefix) = brew.parent().and_then(Path::parent) else {
        return (rows, warnings);
    };
    // --greedy 也会列出自更新应用，只有默认升级路径同样能核验的项目才能执行。
    let ordinary = if fresh && report["casks"].as_array().is_some_and(|c| !c.is_empty()) {
        let mut cmd = brew_command(&brew);
        cmd.args(["outdated", "--cask", "--json=v2"]);
        cx.run(&mut cmd, 20)
            .and_then(|out| serde_json::from_slice::<Value>(&out.stdout).ok())
    } else {
        None
    };
    let mut missing = vec![];
    for (key, is_formula) in [("formulae", true), ("casks", false)] {
        for entry in report[key].as_array().into_iter().flatten() {
            let Some(n) = entry["name"].as_str().filter(|n| valid_token(n)) else {
                continue;
            };
            let Some(token) = n.rsplit('/').next() else {
                continue;
            };
            let Some(versions) = entry["installed_versions"].as_array() else {
                continue;
            };
            let to = entry["current_version"].as_str().unwrap_or_default();
            let mut row = if is_formula {
                let active = active_version(prefix, token, versions);
                formula(n, active.as_deref().unwrap_or(""), to)
            } else {
                let Some(app) = installed_app(prefix, token, apps) else {
                    missing.push(n);
                    // 纯命令行 Cask 没有 .app；保留收据供核对，不把失效链接当作已装应用。
                    if !has_app_artifact(prefix, token) {
                        let current = versions.first().and_then(Value::as_str).unwrap_or_default();
                        rows.push(
                            Finding::new(&format!("cask:{n}"), n, current, to, "homebrew-cask")
                                .status(Status::Review)
                                .note("仅有 Cask 收据，未能核实实际程序版本。"),
                        );
                    }
                    continue;
                };
                let target = to.split(',').next().unwrap_or_default();
                Finding::new(
                    &app.bundle_id,
                    &app.name,
                    &app.version,
                    target,
                    "homebrew-cask",
                )
            };
            if entry["pinned"] == true || !fresh {
                row = row.status(Status::Review).note(if !fresh {
                    "目录刷新失败，不能确认目标版本。"
                } else {
                    "已固定版本。"
                });
            }
            if row.status == Status::Available {
                let provider = if is_formula {
                    "homebrew-formula"
                } else {
                    "homebrew-cask"
                };
                let active = if is_formula {
                    versions
                        .iter()
                        .find_map(|v| v.as_str().filter(|v| *v == row.current))
                } else {
                    versions.first().and_then(Value::as_str).filter(|v| {
                        versions.len() == 1 && v.split(',').next() == Some(row.current.as_str())
                    })
                };
                if let Some(from) = active
                    && (is_formula
                        || ordinary.as_ref().is_some_and(|report| {
                            report["casks"]
                                .as_array()
                                .is_some_and(|c| c.iter().any(|v| v == entry))
                        }))
                    && !to.is_empty()
                    && to != from
                    && !to.contains(char::is_control)
                    && let Some(identity) = brew_identity(&brew)
                {
                    row.binding = Some(
                        json!({"provider":provider,"token":n,"brewIdentity":identity,
                        "installedVersions":versions,"currentVersion":from,"targetVersion":to}),
                    );
                } else {
                    row.note = "无法绑定默认升级路径或收据与实际版本不一致。".into();
                }
            }
            rows.push(row);
        }
    }
    if !missing.is_empty() {
        warnings.push(format!(
            "未在原位置找到对应应用，未将这些 Cask 收据计为可用更新：{}。",
            missing.join("、")
        ));
    }
    // 目录返回的只有过期项。将其余已装 Formula 也纳入核对，离线时不得标作最新。
    let cellar = prefix.join("Cellar");
    let reported: std::collections::HashSet<_> = rows
        .iter()
        .filter_map(|r| r.id.strip_prefix("formula:").map(str::to_owned))
        .collect();
    for entry in fs::read_dir(cellar).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_token(&name) || reported.contains(&name) {
            continue;
        }
        let active = active_version(prefix, &name, &[]).unwrap_or_default();
        let current = fresh && !active.is_empty();
        let mut f = formula(&name, &active, if current { &active } else { "" });
        if current {
            f.status = Status::Current;
            f.note = "Homebrew 未报告可用更新。".into();
        }
        rows.push(f);
    }
    (rows, warnings)
}

fn manager(cx: &Context, path: &Path) -> Finding {
    let url = "https://api.github.com/repos/Homebrew/brew/releases/latest";
    let version = cx.version(path, &["--version"]).unwrap_or_default();
    let local = version.split_whitespace().nth(1).unwrap_or_default();
    let latest = cx.json(url).unwrap_or_default();
    let target = latest["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('v');
    Finding::new("tool:brew", "Homebrew", local, target, "Homebrew")
        .tool("brew")
        .source(url)
}

pub(crate) fn active_version(prefix: &Path, name: &str, versions: &[Value]) -> Option<String> {
    let cellar = prefix.join("Cellar").join(name);
    for dir in ["opt", "var/homebrew/linked"] {
        if let Ok(path) = prefix.join(dir).join(name).canonicalize()
            && path.parent() == Some(cellar.as_path())
            && path.join("INSTALL_RECEIPT.json").is_file()
        {
            return Some(path.file_name()?.to_str()?.into());
        }
    }
    if let [Value::String(v)] = versions
        && valid_token(v)
        && !v.contains('/')
        && cellar.join(v).join("INSTALL_RECEIPT.json").is_file()
    {
        return Some(v.clone());
    }
    None
}

fn formula(name: &str, active: &str, to: &str) -> Finding {
    let token = name.rsplit('/').next().unwrap_or(name);
    let mut row = Finding::new(
        &format!("formula:{token}"),
        token,
        active,
        to,
        "homebrew-formula",
    );
    if !name.contains('/') {
        row.source = format!("https://formulae.brew.sh/formula/{token}");
    }
    row.tool = match token {
        "git" | "go" | "node" | "uv" | "bun" | "pnpm" => token,
        "rust" => "rustc",
        t if t.starts_with("python@") => "python3",
        _ => "",
    }
    .into();
    if compare(active, to) == Some(Ordering::Greater) {
        row.note = "目标版本号较低，可能是配方分支变更，未计入升级。".into();
    }
    row
}

fn installed_app<'a>(
    prefix: &Path,
    token: &str,
    apps: &'a [InstalledApp],
) -> Option<&'a InstalledApp> {
    let root = prefix.join("Caskroom").join(token);
    let mut found = None;
    for dir in fs::read_dir(root).ok()?.flatten() {
        if dir.file_name().to_string_lossy().starts_with('.') || !dir.file_type().ok()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(dir.path()).ok()?.flatten() {
            if file.path().extension().is_none_or(|e| e != "app") {
                continue;
            }
            let Ok(real) = file.path().canonicalize() else {
                continue;
            };
            let Some(app) = apps.iter().find(|a| Path::new(&a.path) == real) else {
                continue;
            };
            if found.is_some_and(|prior: &InstalledApp| prior.bundle_id != app.bundle_id) {
                return None;
            }
            found = Some(app);
        }
    }
    found
}

fn has_app_artifact(prefix: &Path, token: &str) -> bool {
    fs::read_dir(prefix.join("Caskroom").join(token))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && !e.file_name().to_string_lossy().starts_with('.')
        })
        .flat_map(|e| fs::read_dir(e.path()).into_iter().flatten().flatten())
        .any(|e| e.path().extension().is_some_and(|ext| ext == "app"))
}

pub(crate) fn verify_app(brew: &Path, token: &str, id: &str, version: &str) -> bool {
    let Some(prefix) = brew.parent().and_then(Path::parent) else {
        return false;
    };
    let apps = crate::inventory::scan(&talos_security::protection::current_home(), false);
    installed_app(prefix, token.rsplit('/').next().unwrap_or_default(), &apps).is_some_and(|app| {
        app.bundle_id == id
            && version.split(',').next() == Some(app.version.as_str())
            && apps
                .iter()
                .filter(|a| a.bundle_id.eq_ignore_ascii_case(id))
                .count()
                == 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_version_is_not_first_keg() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().canonicalize().unwrap();
        fs::create_dir_all(p.join("Cellar/demo/2.0")).unwrap();
        fs::write(p.join("Cellar/demo/2.0/INSTALL_RECEIPT.json"), "{}").unwrap();
        fs::create_dir_all(p.join("opt")).unwrap();
        std::os::unix::fs::symlink("../Cellar/demo/2.0", p.join("opt/demo")).unwrap();
        assert_eq!(
            active_version(&p, "demo", &[json!("1.0"), json!("2.0")]).as_deref(),
            Some("2.0")
        );
        assert_eq!(formula("demo", "3.6.3", "3.5.10").status, Status::Review);
        assert_eq!(formula("demo", "2.0", "latest").status, Status::Unknown);
        assert!(installed_app(&p, "missing", &[]).is_none());
    }
}
