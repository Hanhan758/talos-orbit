//! 外部探测共用取消信号和截止时间。不使用用户 Shell、curl 配置、Cookie 或登录态。
use super::*;
use std::process::{Command, Output};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use talos_security::supervisor::{SupervisedOutput, run_supervised_limited};

pub(super) struct Context {
    processes: std::sync::OnceLock<std::collections::HashSet<String>>,
    targets: Option<std::collections::HashSet<String>>,
    releases: std::sync::Mutex<BTreeMap<String, Value>>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) executing: bool,
    deadline: Instant,
    pub(super) os_version: String,
}

impl Context {
    pub(super) fn new(cancel: &Arc<AtomicBool>) -> Self {
        let os_version =
            plist::Value::from_file("/System/Library/CoreServices/SystemVersion.plist")
                .ok()
                .and_then(|v| {
                    Some(
                        v.as_dictionary()?
                            .get("ProductVersion")?
                            .as_string()?
                            .to_string(),
                    )
                })
                .unwrap_or_default();
        Self {
            processes: std::sync::OnceLock::new(),
            targets: None,
            releases: std::sync::Mutex::new(BTreeMap::new()),
            cancel: Arc::clone(cancel),
            executing: false,
            deadline: Instant::now() + Duration::from_secs(75),
            os_version,
        }
    }
    pub(super) fn running(&self) -> &std::collections::HashSet<String> {
        self.processes.get_or_init(crate::running_executable_paths)
    }
    pub(super) fn selected(cancel: &Arc<AtomicBool>, items: &[PlanItem]) -> Self {
        let ids = items
            .iter()
            .filter_map(|i| i.metadata["updateId"].as_str().map(str::to_owned))
            .collect();
        Self {
            targets: Some(ids),
            ..Self::new(cancel)
        }
    }
    pub(super) fn wants(&self, id: &str) -> bool {
        self.targets.as_ref().is_none_or(|ids| ids.contains(id))
    }
    pub(super) fn wants_prefix(&self, prefix: &str) -> bool {
        self.targets
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id.starts_with(prefix)))
    }
    pub(super) fn execution(cancel: &Arc<AtomicBool>) -> Self {
        Self {
            executing: true,
            deadline: Instant::now() + Duration::from_secs(1800),
            ..Self::new(cancel)
        }
    }
    pub(super) fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }
    pub(super) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    pub(super) fn run(&self, cmd: &mut Command, secs: u64) -> Option<Output> {
        let timeout =
            Duration::from_secs(secs).min(self.deadline.saturating_duration_since(Instant::now()));
        if self.stopped() || timeout.is_zero() {
            return None;
        }
        const LIMIT: usize = 16 * 1024 * 1024;
        match run_supervised_limited(cmd, timeout, &self.cancel, LIMIT + 1).ok()? {
            SupervisedOutput::Finished(out)
                if out.status.success() && out.stdout.len() <= LIMIT =>
            {
                Some(out)
            }
            _ => None,
        }
    }
    pub(super) fn version(&self, path: &Path, args: &[&str]) -> Option<String> {
        if !super::super::trusted_tool(path, &talos_security::protection::current_home()) {
            return None;
        }
        let mut cmd = super::super::commands::clean_command(path);
        cmd.args(args)
            .env("NO_UPDATE_NOTIFIER", "1")
            .env("DISABLE_AUTOUPDATER", "1");
        let out = self.run(&mut cmd, 4)?;
        String::from_utf8(out.stdout)
            .ok()
            .map(|s| s.trim().to_owned())
    }
    fn request(&self, url: &str, head: bool) -> Option<String> {
        if !url.starts_with("https://") || url.len() > 2048 || url.chars().any(char::is_control) {
            return None;
        }
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.env_clear().current_dir("/").args([
            "-q",
            "--silent",
            "--fail",
            "--globoff",
            "--compressed",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "6",
            "--max-time",
            "14",
            "--retry",
            "1",
            "--retry-max-time",
            "16",
            "--max-filesize",
            "16777216",
            "--user-agent",
            "TALOS-Orbit/UpdateCheck",
        ]);
        if head {
            cmd.arg("--head");
        } else {
            cmd.args(["--location", "--max-redirs", "3"]);
        }
        cmd.args(["--url", url]);
        String::from_utf8(self.run(&mut cmd, 23)?.stdout).ok()
    }
    pub(super) fn get(&self, url: &str) -> Option<String> {
        self.request(url, false)
    }
    pub(super) fn head(&self, url: &str) -> Option<String> {
        self.request(url, true)
    }
    pub(super) fn json(&self, url: &str) -> Option<Value> {
        if url.starts_with("https://api.github.com/repos/") && url.contains("/releases/") {
            if let Some(v) = self.releases.lock().ok()?.get(url) {
                return Some(v.clone());
            }
            let v = super::releases::github(self, url)
                .or_else(|| serde_json::from_str(&self.get(url)?).ok())?;
            self.releases.lock().ok()?.insert(url.to_owned(), v.clone());
            return Some(v);
        }
        serde_json::from_str(&self.get(url)?).ok()
    }
    pub(super) fn cask(&self, token: &str) -> Option<String> {
        if !super::super::commands::valid_token(token) || token.contains('/') {
            return None;
        }
        let value = self.json(&format!("https://formulae.brew.sh/api/cask/{token}.json"))?;
        (value["token"] == token).then_some(value["version"].as_str()?.to_owned())
    }
}
