//! Homebrew 管理器本身和 Apple 系统更新。系统授权始终由 macOS 处理。
use super::*;
use crate::commands::{brew_command, brew_identity, find_brew};

const SOFTWARE_UPDATE: &str = "/usr/sbin/softwareupdate";
fn valid_label(id: &str, target: &str, label: &str) -> bool {
    if label.is_empty()
        || label.len() > 160
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" .-_".contains(&b))
    {
        return false;
    }
    let Some((name, build)) = label.rsplit_once('-') else {
        return false;
    };
    match id {
        "macos" => {
            name.starts_with("macOS ")
                && name.split_whitespace().last() == Some(target)
                && !build.is_empty()
                && build.bytes().all(|b| b.is_ascii_alphanumeric())
        }
        "com.apple.Safari" => name.starts_with("Safari") && build == target,
        _ => false,
    }
}
fn brew_binding(cx: &Context) -> Option<Value> {
    let bin = find_brew()?;
    let root = bin.parent()?.parent()?;
    let git = |args: &[&str]| {
        let mut cmd = Command::new("/usr/bin/git");
        cmd.current_dir(root)
            .env_clear()
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args);
        String::from_utf8(cx.run(&mut cmd, 5)?.stdout).ok()
    };
    let remote = git(&["remote", "get-url", "origin"])?;
    if remote.trim().trim_end_matches(".git") != "https://github.com/Homebrew/brew"
        || !git(&[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ])?
        .is_empty()
    {
        return None;
    }
    Some(json!({"identity":brew_identity(&bin)?,"head":git(&["rev-parse","HEAD"])?.trim()}))
}
pub(super) fn prepare(cx: &Context, f: &Finding) -> Option<Route> {
    if f.id == "tool:brew" {
        return Some(match brew_binding(cx) {
            Some(b) => Route::new(
                "Homebrew",
                "更新 Homebrew 至稳定标签，同时刷新已登记的软件源。此步骤安排在其他包之后。",
                b,
            ),
            None => Route::blocked("无法确认 Homebrew 官方仓库或存在本地修改，请检查安装来源。"),
        });
    }
    if !matches!(f.id.as_str(), "macos" | "com.apple.Safari") {
        return None;
    }
    let Some(label) = f
        .apple_label
        .as_deref()
        .filter(|l| valid_label(&f.id, &f.target, l))
    else {
        return Some(Route::blocked("缺少 Apple 当前列出的唯一安装标签。"));
    };
    if !Path::new(SOFTWARE_UPDATE).is_file() {
        return Some(Route::blocked("系统软件更新工具不可用。"));
    }
    Some(
        Route::new(
            "Apple 软件更新",
            "单独请求系统安装此版本，可能需要管理员或设备所有者确认。不会自动重启。",
            json!({"label":label}),
        )
        .interactive(),
    )
}

fn update_brew(cx: &Context, m: &Value) -> Outcome {
    let Some(bin) = find_brew() else {
        return Outcome::skip("找不到受信 Homebrew。");
    };
    if brew_binding(cx).as_ref() != Some(&m["binding"]) {
        return Outcome::skip("Homebrew 仓库已变化。");
    }
    let mut cmd = brew_command(&bin);
    cmd.env("HOMEBREW_UPDATE_TO_TAG", "1").arg("update");
    if let Err(e) = run_action(cx, &mut cmd, 600) {
        return e;
    }
    if cx
        .version(&bin, &["--version"])
        .is_some_and(|v| v.split_whitespace().nth(1) == m["targetVersion"].as_str())
    {
        Outcome::success("Homebrew 已更新并复核稳定版本。")
    } else {
        Outcome::partial("Homebrew 已返回，但安装版本与目标未能对应，请重新检查。")
    }
}

fn install_command(label: &str) -> Command {
    // 使用固定系统程序和一条经复核的标签，不收集密码，不自动接受许可或重启。
    let mut cmd = Command::new(SOFTWARE_UPDATE);
    cmd.env_clear()
        .current_dir("/")
        .env("LANG", "en_US.UTF-8")
        .args(["--install", label]);
    cmd
}

pub(super) fn execute(cx: &Context, item: &PlanItem) -> Outcome {
    let m = &item.metadata;
    if m["updateId"] == "tool:brew" {
        return update_brew(cx, m);
    }
    let (Some(id), Some(target), Some(label)) = (
        m["updateId"].as_str(),
        m["targetVersion"].as_str(),
        m["binding"]["label"].as_str(),
    ) else {
        return Outcome::skip("系统更新标签缺失。");
    };
    if !valid_label(id, target, label) {
        return Outcome::skip("系统更新标签失效。");
    }
    let result = run_action(cx, &mut install_command(label), 1500);
    if let Err(e) = result {
        if !e.settled || cx.stopped() {
            return e;
        }
        return Outcome::partial(
            "系统没有确认安装完成。若需设备所有者授权，请在系统设置的软件更新中核对，不会重试或重启。",
        );
    }
    let post = if id == "macos" {
        Context::new(&cx.cancel).os_version
    } else {
        crate::inventory::scan(&talos_security::protection::current_home(), false)
            .into_iter()
            .find(|a| a.bundle_id == id)
            .map(|a| a.version)
            .unwrap_or_default()
    };
    if post == target {
        Outcome::success("已核验系统安装版本。")
    } else {
        Outcome::handoff("已将安装请求交给 Apple，尚未核实目标版本。请在系统设置中完成授权或重启。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apple_never_uses_wildcards_or_forced_restart() {
        let label = "macOS Tahoe 26.7.5-25G450";
        assert!(valid_label("macos", "26.7.5", label));
        assert!(!valid_label("macos", "27.1", label));
        assert!(!valid_label("macos", "26.7.5", "macOS 26.7.5-25G450;echo"));
        assert!(!valid_label("com.apple.Safari", "26.7.5", label));
        let command = install_command(label);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["--install", label]
        );
    }
}
