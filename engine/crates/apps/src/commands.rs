//! 开发工具只从固定目录解析。所有版本探测和更新均限时执行，不解析用户 shell 配置。
use super::*;
use serde_json::Value;
use std::os::unix::process::CommandExt;

fn trusted_metadata(m: &fs::Metadata) -> bool {
    let trusted_group = matches!(m.gid(), 0 | 80);
    (m.uid() == current_uid() || m.uid() == 0)
        && m.mode() & 0o6002 == 0
        && (m.mode() & 0o020 == 0 || trusted_group)
}

pub(super) fn trusted_tool(path: &Path, home: &Path) -> bool {
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };
    let known = |p: &Path| {
        [
            "/usr/bin",
            "/opt/homebrew",
            "/usr/local",
            "/Applications/Xcode.app",
            "/Applications/Docker.app",
        ]
        .iter()
        .any(|root| p.starts_with(root))
            || [
                ".cargo/bin",
                ".local/bin",
                ".bun/bin",
                ".codex/packages",
                ".rustup/toolchains",
                ".local/share/claude/versions",
            ]
            .iter()
            .any(|r| p.starts_with(home.join(r)))
    };
    if !known(&real) || !known(path) {
        return false;
    }
    // 不认可世界可写的安装目录或执行文件。Homebrew 的 admin 组允许写入。
    for root in [path, &real] {
        for parent in root.ancestors().skip(1) {
            if !fs::symlink_metadata(parent).is_ok_and(|m| m.is_dir() && trusted_metadata(&m)) {
                return false;
            }
        }
    }
    fs::symlink_metadata(&real)
        .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0 && trusted_metadata(&m))
}

pub(super) fn find_brew() -> Option<PathBuf> {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| {
            trusted_tool(p, &protection::current_home())
                && fs::canonicalize(p)
                    .is_ok_and(|r| r == *p || r == Path::new("/usr/local/Homebrew/bin/brew"))
        })
}

pub(super) fn brew_identity(p: &Path) -> Option<String> {
    let path = fs::canonicalize(p).ok()?;
    let m = fs::symlink_metadata(&path).ok()?;
    Some(format!(
        "{}:{}:{}:{}:{}:{}",
        path.display(),
        m.dev(),
        m.ino(),
        m.mtime(),
        m.mtime_nsec(),
        m.size()
    ))
}

pub(super) fn clean_command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .current_dir("/")
        .env("HOME", protection::current_home())
        .env(
            "PATH",
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin",
        )
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ANALYTICS", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    for key in ["USER", "LOGNAME", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd
}
pub(super) fn brew_command(path: &Path) -> Command {
    let mut cmd = clean_command(path);
    cmd.env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
        .env("HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK", "1");
    cmd
}

pub(super) fn tool_version(path: &Path, arg: &str, cancel: &AtomicBool) -> Option<String> {
    let resolved = fs::canonicalize(path).ok()?;
    if !trusted_tool(&resolved, &protection::current_home()) {
        return None;
    }
    let mut cmd = clean_command(&resolved);
    cmd.arg0(path).arg(arg);
    let SupervisedOutput::Finished(out) =
        run_supervised(&mut cmd, Duration::from_secs(6), cancel).ok()?
    else {
        return None;
    };
    if !out.status.success() {
        return None;
    }
    Some(clean_version_line(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim(),
    ))
}

pub(super) fn valid_token(token: &str) -> bool {
    let parts: Vec<_> = token.split('/').collect();
    matches!(parts.len(), 1 | 3)
        && parts.iter().all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.starts_with('.')
                && !part.contains("..")
                && part.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'_' | b'.' | b'@')
                })
        })
}
fn bound(plan: &Value, report: &Value, formula: bool) -> bool {
    let (Some(token), Some(from), Some(to), Some(versions)) = (
        plan["token"].as_str(),
        plan["currentVersion"].as_str(),
        plan["targetVersion"].as_str(),
        plan["installedVersions"].as_array(),
    ) else {
        return false;
    };
    if (!formula && versions.len() != 1)
        || versions.iter().filter(|v| **v == from).count() != 1
        || versions
            .iter()
            .any(|v| v.as_str().is_none_or(str::is_empty))
        || (formula && updates::compare(from, to) != Some(std::cmp::Ordering::Less))
        || from == to
        || from.is_empty()
        || to.is_empty()
        || matches!(to, "latest" | "HEAD" | "最新")
        || from == "未知"
    {
        return false;
    }
    let Some(list) = report[if formula { "formulae" } else { "casks" }].as_array() else {
        return false;
    };
    let mut found = list.iter().filter(|r| r["name"] == token);
    let Some(r) = found.next() else { return false };
    found.next().is_none()
        && r["installed_versions"] == plan["installedVersions"]
        && r["current_version"] == to
        && r["pinned"] != true
}

fn installed(output: &[u8], token: &str, expected: &str) -> bool {
    let Ok(s) = std::str::from_utf8(output) else {
        return false;
    };
    let lines: Vec<_> = s.lines().filter(|s| !s.trim().is_empty()).collect();
    if lines.len() != 1 {
        return false;
    }
    let mut parts = lines[0].split_whitespace();
    let Some(name) = parts.next() else {
        return false;
    };
    (name == token || Some(name) == token.rsplit('/').next()) && parts.any(|v| v == expected)
}

/// 在预览和执行之间禁用 brew 自动更新，重新核对两端，并在返回后核对实际安装版本。
pub fn execute_update_item(item: &PlanItem, cancel: &Arc<AtomicBool>) -> ExecutionItemResult {
    execute_update_checked(item, cancel).0
}
pub fn execute_update_checked(
    item: &PlanItem,
    cancel: &Arc<AtomicBool>,
) -> (ExecutionItemResult, bool) {
    use ItemStatus::*;
    let ret = |status, msg: &str, settled| {
        (
            ExecutionItemResult {
                id: item.id.clone(),
                title: item.title.clone(),
                status,
                bytes: 0,
                message: if settled {
                    msg.into()
                } else {
                    "未能确认更新进程组已退出。请复核系统状态，暂不继续执行。".into()
                },
            },
            settled,
        )
    };
    let plan = &item.metadata;
    let (Some(token), Some(to), Some(from)) = (
        plan["token"].as_str(),
        plan["targetVersion"].as_str(),
        plan["currentVersion"].as_str(),
    ) else {
        return ret(Skipped, "更新计划缺少版本，请重新检查。", true);
    };
    if item.protected || !valid_token(token) {
        return ret(Skipped, "软件包标识无效或受保护。", true);
    }
    let formula = match plan["provider"].as_str() {
        Some("homebrew-formula") => true,
        Some("homebrew-cask") => false,
        _ => return ret(Skipped, "未知更新来源。", true),
    };
    let Some(brew) = find_brew() else {
        return ret(Skipped, "未找到可信的 Homebrew。", true);
    };
    let flag = if formula { "--formula" } else { "--cask" };
    let run = |args: &[&str], secs, post: bool| -> Result<Vec<u8>, (ExecutionItemResult, bool)> {
        let failure = if post { Partial } else { Skipped };
        if !trusted_tool(&brew, &protection::current_home())
            || !brew_identity(&brew).is_some_and(|s| plan["brewIdentity"] == s)
        {
            return Err(ret(
                failure,
                "Homebrew 路径或版本已变化，请重新检查。",
                true,
            ));
        }
        let mut cmd = brew_command(&brew);
        cmd.args(args);
        match run_supervised(&mut cmd, Duration::from_secs(secs), cancel) {
            Ok(SupervisedOutput::Finished(output)) if output.status.success() => Ok(output.stdout),
            Ok(SupervisedOutput::Cancelled { settled }) => Err(ret(
                if post || !settled { Partial } else { Cancelled },
                "操作中止，请重新核对安装状态。",
                settled,
            )),
            Ok(SupervisedOutput::TimedOut { settled }) => Err(ret(
                if !settled { Partial } else { failure },
                "Homebrew 超时，请核对安装状态。",
                settled,
            )),
            _ => Err(ret(
                failure,
                "Homebrew 命令未成功，请重新核对安装状态。",
                true,
            )),
        }
    };
    let list = ["list", "--versions", flag, "--", token];
    let before = match run(&list, 30, false) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let active = |expected: &str| {
        !formula
            || brew.parent().and_then(Path::parent).is_some_and(|prefix| {
                updates::active_version(prefix, token.rsplit('/').next().unwrap_or_default(), &[])
                    .as_deref()
                    == Some(expected)
            })
    };
    if !installed(&before, token, from) || !active(from) {
        return ret(Skipped, "当前安装版本与确认计划不符，已跳过。", true);
    }
    let mut app_names = vec![];
    if !formula {
        if !plan["updateId"]
            .as_str()
            .is_some_and(|id| updates::verify_app(&brew, token, id, from))
        {
            return ret(Skipped, "实际应用或版本与计划不符，请重新检查。", true);
        }
        let data = match run(&["info", "--json=v2", "--cask", "--", token], 30, false) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(cask) = serde_json::from_slice::<Value>(&data)
            .ok()
            .and_then(|info| info["casks"].as_array()?.first().cloned())
        else {
            return ret(Skipped, "无法验证应用身份。", true);
        };
        if cask["token"] != token.rsplit('/').next().unwrap_or_default() || cask["version"] != to {
            return ret(Skipped, "应用版本发生变化。", true);
        }
        if let Some(artifacts) = cask["artifacts"].as_array() {
            for a in artifacts {
                if let Some(values) = a["app"].as_array() {
                    for v in values {
                        if let Some(n) = v
                            .as_str()
                            .or_else(|| v["target"].as_str())
                            .and_then(|s| Path::new(s).file_name())
                        {
                            app_names.push(n.to_string_lossy().to_lowercase())
                        }
                    }
                }
            }
        }
        if app_names.is_empty() {
            return ret(Skipped, "无法确认桌面应用的运行范围，请手动检查。", true);
        }
    }
    let data = match run(&["outdated", "--json=v2"], 30, false) {
        Ok(v) => v,
        Err(r) => return r,
    };
    if !serde_json::from_slice::<Value>(&data).is_ok_and(|v| bound(plan, &v, formula)) {
        return ret(
            Skipped,
            "可更新版本、固定状态或当前版本已变化，请重新检查。",
            true,
        );
    }
    let running = running_executable_paths();
    let pathpart = format!(
        "/cellar/{}/",
        token.rsplit('/').next().unwrap_or_default().to_lowercase()
    );
    if running.is_empty()
        || running.iter().any(|s| {
            let lower = s.to_lowercase();
            if formula {
                lower.contains(&pathpart)
            } else {
                lower
                    .split('/')
                    .any(|part| app_names.iter().any(|n| n == part))
            }
        })
    {
        return ret(Skipped, "软件仍在运行，或其状态无法确认。", true);
    }
    if let Err(r) = run(&["upgrade", flag, "--", token], 300, true) {
        return r;
    }
    match run(&list, 30, true) {
        Ok(data)
            if installed(&data, token, to)
                && active(to)
                && (formula
                    || plan["updateId"]
                        .as_str()
                        .is_some_and(|id| updates::verify_app(&brew, token, id, to))) =>
        {
            ret(Success, "已核实实际安装版本。", true)
        }
        Ok(_) => ret(Partial, "命令已返回，但安装版本与预期不一致。", true),
        Err(r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_active_formula_can_have_several_installed_kegs() {
        let mut plan = json!({"token":"demo","currentVersion":"2.1","targetVersion":"2.2","installedVersions":["2.0","2.1"]});
        let mut report = json!({"formulae":[{"name":"demo","installed_versions":["2.0","2.1"],"current_version":"2.2"}]});
        assert!(bound(&plan, &report, true));
        report["formulae"][0]["installed_versions"] = json!(["2.1"]);
        assert!(!bound(&plan, &report, true));
        report["formulae"][0]["installed_versions"] = json!(["2.0", "2.1"]);
        plan["currentVersion"] = json!("2.9");
        assert!(!bound(&plan, &report, true));
    }
    #[test]
    fn target_and_installed_version_are_both_required() {
        let plan = json!({"token":"sample","currentVersion":"1.2.3","targetVersion":"1.3.0","installedVersions":["1.2.3"]});
        let mut report = json!({"formulae":[{"name":"sample","installed_versions":["1.2.3"],"current_version":"1.3.0"}]});
        assert!(bound(&plan, &report, true));
        assert!(!bound(&plan, &report, false));
        report["formulae"][0]["current_version"] = json!("1.3.1");
        assert!(!bound(&plan, &report, true));
        report["formulae"][0]["current_version"] = json!("1.3.0");
        report["formulae"][0]["installed_versions"] = json!(["1.2.2"]);
        assert!(!bound(&plan, &report, true));
        assert!(!installed(b"sample 1.2.3\n", "sample", "1.3.0"));
        assert!(!installed(b"sample 1.3.0\nother 1.3.0", "sample", "1.3.0"));
        assert!(installed(b"sample 1.3.0\n", "sample", "1.3.0"));
    }

    #[test]
    fn tool_checks_permissions_and_link_target_before_running() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let d = tempfile::tempdir().unwrap();
        let h = d.path().canonicalize().unwrap();
        let path = h.join(".local/bin/tool");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"fake").unwrap();
        assert!(!trusted_tool(&path, &h));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!trusted_tool(&path, &h));
        let fake = h.join("Downloads/some-tool");
        fs::create_dir_all(fake.parent().unwrap()).unwrap();
        fs::write(&fake, b"fake").unwrap();
        symlink(&fake, h.join(".local/bin/probe")).unwrap();
        assert!(!trusted_tool(&h.join(".local/bin/probe"), &h));
        assert!(trusted_tool(Path::new("/usr/bin/git"), &h));
        assert!(!valid_token("tap/../pkg"));
        assert!(valid_token("owner/tap/pkg@3"));
    }
}
