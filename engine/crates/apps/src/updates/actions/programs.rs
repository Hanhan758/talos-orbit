//! 程序更新仅使用固定的发布方、安装目录和参数。预检只读取身份和发行元数据。
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use talos_security::fs_guard::current_uid;

mod artifacts;
mod managed;

type Step<T> = Result<T, Outcome>;
const NODE: &str = "/usr/local/bin/node";
const NPM: &str = "/usr/local/lib/node_modules/npm/bin/npm-cli.js";
const RUSTUP: &str = ".cargo/bin/rustup";
const BUN: &str = ".bun/bin/bun";

fn numeric(v: &str) -> bool {
    v.len() <= 48
        && v.split('.').count() == 3
        && v.split('.').all(|n| {
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && n.parse::<u32>().is_ok()
        })
}

fn safely_owned(m: &fs::Metadata) -> bool {
    (m.uid() == current_uid() || m.uid() == 0)
        && m.mode() & 0o6002 == 0
        && (m.mode() & 0o020 == 0 || matches!(m.gid(), 0 | 80))
}

fn checked_dir(path: &Path) -> bool {
    path.is_absolute()
        && path
            .ancestors()
            .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && safely_owned(&m)))
}

fn writable(path: &Path) -> bool {
    checked_dir(path)
        && fs::metadata(path).is_ok_and(|m| m.uid() == current_uid() && m.mode() & 0o300 == 0o300)
}

fn identity(path: &Path) -> Option<Value> {
    let m = fs::symlink_metadata(path).ok()?;
    (m.is_file() && safely_owned(&m) && checked_dir(path.parent()?)).then(|| {
        json!([
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.uid(),
            m.mode()
        ])
    })
}

fn read(path: &Path) -> Option<String> {
    identity(path)?;
    if fs::metadata(path).ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    fs::read_to_string(path).ok()
}
fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&read(path)?).ok()
}

fn digest(cx: &Context, path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut sum = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    while !cx.stopped() {
        let n = f.read(&mut buffer).ok()?;
        if n == 0 {
            return Some(hex::encode(sum.finalize()));
        }
        sum.update(&buffer[..n]);
    }
    None
}

fn command(path: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .current_dir("/")
        .env("HOME", home)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "C")
        .env("NO_UPDATE_NOTIFIER", "1")
        .env("DISABLE_AUTOUPDATER", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

fn interrupted() -> Outcome {
    Outcome::skip("来源、目标版本或本机文件已变化，请重新扫描。")
}
fn failed() -> Outcome {
    Outcome::partial("未能核实安装后的精确版本，请重新扫描后再操作。")
}
fn check(b: bool) -> Step<()> {
    if b { Ok(()) } else { Err(interrupted()) }
}

fn binding(cx: &Context, home: &Path, id: &str, current: &str, target: &str) -> Option<Value> {
    if cx.stopped()
        || !numeric(target)
        || compare(current, target) != Some(std::cmp::Ordering::Less)
    {
        return None;
    }
    if managed::handles(id) {
        managed::binding(cx, home, id, current, target)
    } else {
        artifacts::binding(cx, home, id, current, target)
    }
}

pub(super) fn prepare(cx: &Context, f: &Finding, home: &Path) -> Option<Route> {
    let id = f.id.as_str();
    if id.starts_with("js:system:") {
        return None;
    }
    if !id.starts_with("cli:") && !id.starts_with("js:") && !id.starts_with("uv-python:") {
        return None;
    }
    if !numeric(&f.target) {
        return Some(Route::blocked("没有可精确锁定的稳定版本。"));
    }
    let Some(info) = binding(cx, home, id, &f.current, &f.target) else {
        return Some(Route::blocked(
            "未能确认原安装位置、权限或精确版本的官方发布凭据。",
        ));
    };
    let (provider, detail) = match id {
        "cli:node" => (
            "Node.js",
            "核对官方 SHA-256、Apple 安装签名后交给系统安装器。可能一并替换 npm，请安装后重新扫描。",
        ),
        "cli:rustc" => (
            "rustup",
            "锁定 stable 发布清单和当前组件，由 rustup 安装并复核工具链。",
        ),
        "cli:rustup" => ("Rust", "核对官方归档摘要，保留已有工具链和命令链接。"),
        "js:bun:@oh-my-pi/pi-coding-agent" => (
            "Bun",
            "只更新 Bun 全局安装及其已装本机依赖，禁用生命周期脚本。",
        ),
        _ if id.starts_with("js:") => ("npm", "在原用户前缀按精确版本安装，禁用生命周期脚本。"),
        _ if id.starts_with("uv-python:") => {
            ("uv", "按原小版本安装精确补丁，保留旧解释器和已有虚拟环境。")
        }
        _ => (
            "官方发行包",
            "核对发布方、架构和 SHA-256，保留旧程序并复核新版本。",
        ),
    };
    let route = Route::new(provider, detail, info);
    Some(if id == "cli:node" {
        route.interactive()
    } else {
        route
    })
}

pub(super) fn execute(cx: &Context, item: &PlanItem, home: &Path) -> Outcome {
    if !cx.executing || cx.stopped() {
        return Outcome::skip("非执行阶段或任务已取消。");
    }
    let m = &item.metadata;
    let (Some(id), Some(current), Some(target)) = (
        m["updateId"].as_str(),
        m["currentVersion"].as_str(),
        m["targetVersion"].as_str(),
    ) else {
        return interrupted();
    };
    let Some(info) = binding(cx, home, id, current, target) else {
        return interrupted();
    };
    if info != m["binding"] || cx.stopped() {
        return interrupted();
    }
    let result = if managed::handles(id) {
        managed::apply(cx, home, id, current, target, &info)
    } else {
        artifacts::apply(cx, home, id, current, target, &info)
    };
    match result {
        Ok(()) => Outcome::success(&format!("已核实安装版本 {target}。")),
        Err(outcome) => outcome,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_prefix_cannot_inject_an_action() {
        assert!(numeric("1.20.30"));
        for v in ["latest", "1.2", "1.2.3/../bad", "-1.2.3", "0.1.2\n"] {
            assert!(!numeric(v));
        }
        assert!(!managed::handles("js:local:../../x"));
    }

    #[test]
    fn a_preview_context_can_never_run_an_action() {
        let cx = Context::new(&Arc::new(AtomicBool::new(false)));
        let item = Finding::new("cli:bun", "Bun", "1.0.0", "1.1.0", "CLI")
            .item()
            .unwrap();
        assert_eq!(
            execute(&cx, &item, Path::new("/")).status,
            ItemStatus::Skipped
        );
    }
}
