//! 扫描只能构造绑定，不能执行命令。执行器不接受网络提供的命令行。
use super::*;
use std::process::Command;
use std::time::Duration;
use talos_protocol::{ExecutionItemResult, ItemStatus};
use talos_security::supervisor::{SupervisedOutput, run_supervised};

mod desktop;
mod download;
mod platform;
mod programs;
mod system_npm;

// 将 npm 的精确版本对应到预检时的 SRI。只在最终确认后获取程序包。
fn npm_tarball(
    cx: &Context,
    name: &str,
    target: &str,
    sri: &str,
) -> Result<(PathBuf, String), Outcome> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha512};
    use std::os::unix::fs::PermissionsExt;
    let rejected = || Outcome::skip("未能核对 npm 包和签名计划中的 SHA-512 摘要。");
    let expected = sri
        .strip_prefix("sha512-")
        .and_then(|s| STANDARD.decode(s).ok())
        .filter(|v| v.len() == 64)
        .ok_or_else(rejected)?;
    if !cx.executing
        || !matches!(
            name,
            "npm"
                | "corepack"
                | "@open-dy/interest-card-cli"
                | "@google/gemini-cli"
                | "@earendil-works/pi-coding-agent"
        )
        || !target.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err(rejected());
    }
    let base = name.rsplit('/').next().ok_or_else(rejected)?;
    let url = format!("https://registry.npmjs.org/{name}/-/{base}-{target}.tgz");
    let stage = tempfile::Builder::new()
        .prefix("orbit-npm-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| rejected())?
        .keep()
        .canonicalize()
        .map_err(|_| rejected())?;
    let path = stage.join("package.tgz");
    desktop::download(cx, &url, &path)?;
    let mut file = fs::File::open(&path).map_err(|_| rejected())?;
    let mut hasher = Sha512::new();
    std::io::copy(&mut file, &mut hasher).map_err(|_| rejected())?;
    if hasher.finalize()[..] != expected[..] {
        return Err(rejected());
    }
    Ok((path, hex::encode(expected)))
}

struct Route {
    provider: String,
    detail: String,
    binding: Value,
    mode: &'static str,
    condition: String,
}
impl Route {
    fn new(provider: &str, detail: &str, binding: Value) -> Self {
        Self {
            provider: provider.into(),
            detail: detail.into(),
            binding,
            mode: "automatic",
            condition: String::new(),
        }
    }
    fn interactive(mut self) -> Self {
        self.mode = "interactive";
        self
    }
    fn blocked(detail: &str) -> Self {
        Self {
            mode: "blocked",
            ..Self::new("unavailable", detail, Value::Null)
        }
    }
    fn condition(mut self, note: &str) -> Self {
        if !self.condition.is_empty() {
            self.condition.push(' ');
        }
        self.condition.push_str(note);
        self
    }
}

struct Outcome {
    status: ItemStatus,
    message: String,
    settled: bool,
}
impl Outcome {
    fn of(status: ItemStatus, msg: &str) -> Self {
        Self {
            status,
            message: msg.into(),
            settled: true,
        }
    }
    fn success(msg: &str) -> Self {
        Self::of(ItemStatus::Success, msg)
    }
    fn skip(msg: &str) -> Self {
        Self::of(ItemStatus::Skipped, msg)
    }
    fn partial(msg: &str) -> Self {
        Self::of(ItemStatus::Partial, msg)
    }
    fn handoff(msg: &str) -> Self {
        Self::of(ItemStatus::Handoff, msg)
    }
    fn receipt(self, item: &PlanItem) -> (ExecutionItemResult, bool) {
        (
            ExecutionItemResult {
                id: item.id.clone(),
                title: item.title.clone(),
                bytes: 0,
                status: self.status,
                message: self.message,
            },
            self.settled,
        )
    }
}

// 所有具有副作用的子进程只在用户确认后由独立执行上下文启动。不返回命令输出或环境数据。
fn run_action(cx: &Context, cmd: &mut Command, seconds: u64) -> Result<(), Outcome> {
    if !cx.executing || cx.stopped() {
        return Err(Outcome::skip("本次为预检或任务已取消。"));
    }
    let budget = Duration::from_secs(seconds).min(cx.remaining());
    if budget.is_zero() {
        return Err(Outcome::skip("执行时限已到。"));
    }
    match run_supervised(cmd, budget, &cx.cancel) {
        Ok(SupervisedOutput::Finished(o)) if o.status.success() => Ok(()),
        Ok(SupervisedOutput::Cancelled { settled } | SupervisedOutput::TimedOut { settled }) => {
            Err(Outcome {
                settled,
                ..Outcome::partial("已取消或超时，原渠道可能已执行部分步骤，请重新核对版本。")
            })
        }
        Ok(SupervisedOutput::Finished(_)) => {
            Err(Outcome::partial("原渠道未成功返回，请核对当前版本及权限。"))
        }
        Err(_) => Err(Outcome {
            settled: false,
            ..Outcome::partial("未能确认更新进程状态，已停止后续操作。")
        }),
    }
}

// 这些命令只操作未提交的暂存区。已退出、未触碰安装副本的失败不应中断其他独立项目。
fn staging_error(cx: &Context, out: Outcome, context: &str) -> Outcome {
    if !out.settled || cx.stopped() || out.status == ItemStatus::Cancelled {
        return out;
    }
    Outcome::of(ItemStatus::Failed, &format!("{context}，未变更原应用。"))
}

fn stage_action(cx: &Context, cmd: &mut Command, secs: u64, context: &str) -> Result<(), Outcome> {
    run_action(cx, cmd, secs).map_err(|out| staging_error(cx, out, context))
}

fn route(cx: &Context, f: &Finding, home: &Path) -> (&'static str, Route) {
    if let Some(meta) = f.binding.as_ref() {
        let r = Route::new(
            "Homebrew",
            "通过 Homebrew 更新，保留旧版本。执行前再次核对安装记录与运行状态。",
            Value::Null,
        );
        return (
            "homebrew",
            if meta["provider"] == "homebrew-cask" {
                Route {
                    detail: "通过 Homebrew Cask 更新，请先退出应用。".into(),
                    ..r
                }
            } else {
                r
            },
        );
    }
    if let Some(r) = platform::prepare(cx, f) {
        return ("platform", r);
    }
    if let Some(r) = system_npm::prepare(cx, f) {
        return ("system-npm", r);
    }
    if let Some(r) = programs::prepare(cx, f, home) {
        return ("program", r);
    }
    if let Some(r) = desktop::prepare(cx, f, home) {
        return ("desktop", r);
    }
    ("none", Route::blocked("缺少可验证的原安装渠道。"))
}

fn brew_conditions(
    cx: &Context,
    meta: &Value,
    f: &Finding,
    apps: &[InstalledApp],
    mut route: Route,
) -> Route {
    let Some(token) = meta["token"].as_str().and_then(|n| n.rsplit('/').next()) else {
        return Route::blocked("Homebrew 包标识缺失。");
    };
    if cx.running().is_empty() {
        return route.condition("未能读取进程状态，请刷新重试。");
    }
    let in_use = if meta["provider"] == "homebrew-formula" {
        let part = format!("/cellar/{}/", token.to_ascii_lowercase());
        cx.running()
            .iter()
            .any(|p| p.to_ascii_lowercase().contains(&part))
    } else {
        let Some(app) = apps
            .iter()
            .find(|a| a.bundle_id == f.id && a.version == f.current)
        else {
            return Route::blocked("无法在原安装位置核对应用身份。");
        };
        cx.running()
            .iter()
            .any(|p| Path::new(p).starts_with(&app.path))
    };
    if in_use {
        route = route.condition("请先退出正在使用该安装版本的程序，再次检查。");
    }
    route
}
pub(super) fn bind(
    cx: &Context,
    f: &Finding,
    home: &Path,
    apps: &[InstalledApp],
) -> Option<PlanItem> {
    let mut item = f.item()?;
    let (executor, mut r) = route(cx, f, home);
    if executor == "homebrew" {
        r = brew_conditions(cx, &item.metadata, f, apps, r);
    }
    if r.mode == "automatic" && executor != "homebrew" && !r.binding.is_object() {
        r = Route::blocked("无法绑定可验证的安装信息。");
    }
    item.protected = r.mode == "blocked";
    item.group = Some(
        match r.mode {
            "automatic" => "可批量更新",
            "interactive" => "需单独确认",
            _ => "暂不可执行",
        }
        .into(),
    );
    item.reason = Some(
        [f.note.as_str(), &r.detail, &r.condition]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
    );
    item.metadata["executor"] = json!(executor);
    item.metadata["actionKind"] = json!(r.mode);
    item.metadata["actionProvider"] = json!(r.provider);
    item.metadata["actionDetail"] = json!(r.detail);
    item.metadata["condition"] = json!(r.condition);
    if executor != "homebrew" {
        item.metadata["binding"] = r.binding;
    }
    item.requires_admin = executor == "system-npm"
        || (executor == "platform" && f.id != "tool:brew")
        || f.id == "cli:node";
    Some(item)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preflight {
    pub id: String,
    pub state: &'static str,
    pub reason: String,
}

fn binding_matches(old: &PlanItem, fresh: &PlanItem) -> bool {
    let a = &old.metadata;
    let b = &fresh.metadata;
    old.id == fresh.id
        && !old.protected
        && !fresh.protected
        && matches!(a["actionKind"].as_str(), Some("automatic" | "interactive"))
        && [
            "updateId",
            "currentVersion",
            "targetVersion",
            "executor",
            "actionKind",
            "actionProvider",
            "provider",
            "binding",
            "token",
            "installedVersions",
            "brewIdentity",
        ]
        .iter()
        .all(|key| a[*key] == b[*key])
}
fn assess(item: &PlanItem, latest: &[PlanItem]) -> Preflight {
    let result = |state, reason: &str| Preflight {
        id: item.id.clone(),
        state,
        reason: reason.into(),
    };
    if item.protected {
        return result("blocked", item.reason.as_deref().unwrap_or("项目受保护。"));
    }
    let mut found = latest.iter().filter(|f| f.id == item.id);
    let Some(fresh) = found.next() else {
        return result("stale", "未重新核实原更新，请刷新。");
    };
    if fresh.protected {
        return result(
            "blocked",
            fresh.reason.as_deref().unwrap_or("未能重新核实安装来源。"),
        );
    }
    if found.next().is_some() || !binding_matches(item, fresh) {
        return result(
            "stale",
            "安装身份、版本、来源或可执行条件已变化，请重新扫描。",
        );
    }
    if let Some(condition) = fresh.metadata["condition"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return result("condition", condition);
    }
    if fresh.metadata["actionKind"] == "interactive" {
        return result("interactive", "入口已核实，需要单项确认或由原渠道继续。");
    }
    result("ready", "已核实来源、安装身份和目标版本。")
}

/// 预检与执行调用同一校验函数。此处没有执行态 Context，不消耗计划。
pub fn preflight_updates(
    items: &[PlanItem],
    home: &Path,
    cancel: &Arc<AtomicBool>,
) -> Vec<Preflight> {
    let need_brew = items
        .iter()
        .any(|i| i.metadata["executor"] == "homebrew" || i.metadata["updateId"] == "tool:brew");
    let fresh = super::collect_updates(home, Context::selected(cancel, items), need_brew);
    items
        .iter()
        .map(|item| assess(item, &fresh.items))
        .collect()
}

pub fn validate_update_selection(items: &[PlanItem]) -> Result<(), String> {
    if items.is_empty()
        || items.iter().any(|i| {
            i.protected
                || !matches!(
                    i.metadata["actionKind"].as_str(),
                    Some("automatic" | "interactive")
                )
        })
    {
        return Err("更新计划含受限项或缺少执行信息，请重新检查。".into());
    }
    if items.len() != 1
        && items
            .iter()
            .any(|i| i.metadata["actionKind"] == "interactive")
    {
        return Err("需要系统授权或原渠道确认的项目必须单独执行。".into());
    }
    Ok(())
}

pub fn execute_preflighted(
    item: &PlanItem,
    check: &Preflight,
    home: &Path,
    cancel: &Arc<AtomicBool>,
) -> (ExecutionItemResult, bool) {
    if check.id != item.id || item.protected || !matches!(check.state, "ready" | "interactive") {
        return Outcome::skip(&check.reason).receipt(item);
    }
    let cx = Context::execution(cancel);
    match item.metadata["executor"].as_str() {
        Some("homebrew") => crate::commands::execute_update_checked(item, cancel),
        Some("platform") => platform::execute(&cx, item).receipt(item),
        Some("system-npm") => system_npm::execute(&cx, item).receipt(item),
        Some("program") => programs::execute(&cx, item, home).receipt(item),
        Some("desktop") => desktop::execute(&cx, item, home).receipt(item),
        _ => Outcome::skip("没有对应的更新通道。").receipt(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_is_not_a_launcher() {
        let cx = Context::new(&Arc::new(AtomicBool::new(false)));
        let mut cmd = Command::new("/usr/bin/true");
        assert!(matches!(
            run_action(&cx, &mut cmd, 5),
            Err(Outcome {
                status: ItemStatus::Skipped,
                ..
            })
        ));
    }
    #[test]
    fn stale_or_interactive_update_is_not_treated_as_ready() {
        let mut item = Finding::new("test", "test", "1", "2", "test")
            .item()
            .unwrap();
        item.protected = false;
        item.metadata["actionKind"] = json!("interactive");
        let mut changed = item.clone();
        changed.metadata["binding"] = json!({"other":true});
        assert_eq!(
            assess(&item, std::slice::from_ref(&item)).state,
            "interactive"
        );
        assert_eq!(assess(&item, std::slice::from_ref(&changed)).state, "stale");
        assert!(validate_update_selection(&[item.clone(), changed]).is_err());
        assert_eq!(assess(&item, &[]).state, "stale");
        item.protected = true;
        assert_eq!(assess(&item, std::slice::from_ref(&item)).state, "blocked");
    }
}
