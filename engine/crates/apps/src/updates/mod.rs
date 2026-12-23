//! 按真实安装身份合并，执行前重新核验本地版本、更新来源和可用渠道。
use super::{InstalledApp, PlanItem};
use rayon::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
mod actions;
mod brew;
mod local;
mod releases;
pub use actions::{Preflight, execute_preflighted, preflight_updates, validate_update_selection};
pub(super) use brew::{active_version, verify_app};
mod cli;
mod context;
mod desktop;
mod system;
mod version;
use context::Context;
pub(super) use version::compare;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Available,
    Current,
    Unknown,
    Review,
    Optional,
    Library,
    Managed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    id: String,
    name: String,
    current: String,
    target: String,
    provider: String,
    status: Status,
    note: String,
    source: String,
    tool: String,
    #[serde(rename = "iconPath", skip_serializing_if = "Option::is_none")]
    icon_path: Option<String>,
    #[serde(skip)]
    binding: Option<Value>,
    #[serde(skip)]
    apple_label: Option<String>,
}

impl Finding {
    fn new(id: &str, name: &str, current: &str, target: &str, provider: &str) -> Self {
        let status = match compare(current, target) {
            Some(std::cmp::Ordering::Less) => Status::Available,
            Some(std::cmp::Ordering::Equal) => Status::Current,
            Some(std::cmp::Ordering::Greater) => Status::Review,
            None => Status::Unknown,
        };
        Self {
            id: id.into(),
            name: name.into(),
            current: current.into(),
            target: target.into(),
            provider: provider.into(),
            status,
            note: String::new(),
            source: String::new(),
            tool: String::new(),
            icon_path: None,
            binding: None,
            apple_label: None,
        }
    }
    fn status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }
    fn note(mut self, note: &str) -> Self {
        self.note = note.into();
        self
    }
    fn source(mut self, source: &str) -> Self {
        self.source = source.into();
        self
    }
    fn tool(mut self, tool: &str) -> Self {
        self.tool = tool.into();
        self
    }
    fn item(&self) -> Option<PlanItem> {
        if self.status != Status::Available {
            return None;
        }
        let protected = self.binding.is_none();
        let mut metadata = self.binding.clone().unwrap_or_else(|| {
            json!({"provider": self.provider,
            "currentVersion": self.current,"targetVersion":self.target})
        });
        metadata["tool"] = json!(self.tool);
        metadata["source"] = json!(self.source);
        metadata["updateId"] = json!(self.id);
        if metadata["token"].is_null()
            && let Some(token) = self.id.strip_prefix("formula:")
        {
            metadata["token"] = json!(token);
        }
        let id = match (metadata["provider"].as_str(), metadata["token"].as_str()) {
            (Some("homebrew-formula"), Some(n)) => format!("brew-formula-{n}"),
            (Some("homebrew-cask"), Some(n)) => format!("brew-cask-{n}"),
            _ => format!("update:{}", self.id),
        };
        let label = if protected {
            "请在原安装渠道更新"
        } else {
            "Homebrew 更新前将再次核验版本"
        };
        Some(PlanItem {
            id,
            title: format!("{} ({} → {})", self.name, self.current, self.target),
            category: self.provider.clone(),
            group: Some(
                if protected {
                    "手动更新"
                } else {
                    "Homebrew"
                }
                .into(),
            ),
            path: None,
            bytes: 0,
            protected,
            selected_by_default: false,
            requires_admin: false,
            reason: Some(if self.note.is_empty() {
                label.into()
            } else {
                format!("{} · {label}", self.note)
            }),
            snapshot: None,
            metadata,
        })
    }
}

#[derive(Serialize)]
pub struct UpdateReport {
    pub items: Vec<PlanItem>,
    pub findings: Vec<Finding>,
    pub warnings: Vec<String>,
}

// 调用方按来源优先级提供数据。相同应用已有明确厂商结果时，收据不能覆盖实际版本。
fn merge(rows: impl IntoIterator<Item = Finding>, warnings: Vec<String>) -> UpdateReport {
    let mut result: BTreeMap<String, Finding> = BTreeMap::new();
    for mut row in rows {
        if row.id.trim().is_empty() {
            continue;
        }
        if row.status == Status::Available
            && (row.current.trim().is_empty()
                || row.target.trim().is_empty()
                || row.current == row.target)
        {
            row.status = Status::Unknown;
        }
        let key = row.id.to_ascii_lowercase();
        if let Some(prior) = result.get_mut(&key) {
            if prior.status == Status::Unknown && row.status != Status::Unknown {
                *prior = row;
            } else if prior.status == Status::Available
                && prior.current == row.current
                && prior.target == row.target
                && row.binding.is_some()
            {
                prior.binding = row.binding;
            }
        } else {
            result.insert(key, row);
        }
    }
    let mut findings: Vec<_> = result.into_values().collect();
    findings.sort_by_cached_key(|f| f.name.to_lowercase());
    let items = Vec::new();
    UpdateReport {
        items,
        findings,
        warnings,
    }
}

pub fn scan_updates(home: &Path, cancel: &Arc<AtomicBool>) -> UpdateReport {
    collect_updates(home, Context::new(cancel), true)
}
fn collect_updates(home: &Path, cx: Context, need_brew: bool) -> UpdateReport {
    let apps = super::inventory::scan(home, false);
    let work = || {
        rayon::join(
            || {
                rayon::join(
                    || {
                        if cx.wants("macos")
                            || cx.wants("com.apple.Safari")
                            || cx.wants_prefix("apple:")
                        {
                            system::scan(&cx, &apps)
                        } else {
                            vec![]
                        }
                    },
                    || {
                        if need_brew {
                            brew::scan(&cx, &apps)
                        } else {
                            (vec![], vec![])
                        }
                    },
                )
            },
            || rayon::join(|| desktop::scan(&cx, home, &apps), || cli::scan(&cx, home)),
        )
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(12).build();
    let ((os, (packages, warnings)), (desktop, cli)) = match &pool {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    };
    let rows = os.into_iter().chain(desktop).chain(cli).chain(packages);
    let mut report = merge(
        rows.filter(|r| cx.wants(&r.id))
            .map(|r| check_copies(r, &apps)),
        warnings,
    );
    if !local::reconcile(&cx, home, &apps, &mut report.findings) {
        report
            .warnings
            .push("部分本地工程访问未完成，其他更新已继续核对。请处理文稿访问提示后刷新。".into());
    }
    let bind = || {
        report
            .findings
            .par_iter()
            .filter_map(|r| actions::bind(&cx, r, home, &apps))
            .collect()
    };
    report.items = match pool {
        Ok(p) => p.install(bind),
        Err(_) => bind(),
    };
    if cx.stopped() {
        report
            .warnings
            .push("检查已取消或超时，部分更新源未能核实。".into());
    }
    // 所有来源查询与执行绑定完成后才添加本机显示字段，不参与网络请求、合并或执行。
    attach_icons(home, &apps, &mut report);
    report
}

fn installed_icon<'a>(home: &Path, apps: &'a [InstalledApp], row: &Finding) -> Option<&'a str> {
    let (id, series) = match row.id.split_once(':') {
        Some(("com.epicgames.UnrealEditor", series)) => {
            ("com.epicgames.UnrealEditor", Some(series))
        }
        Some(_) => return None, // CLI、软件包和系统更新标签不映射到同名应用。
        None if row.id == "macos" => return None,
        None => (row.id.as_str(), None),
    };
    let mut matches = apps.iter().filter(|app| {
        app.bundle_id.eq_ignore_ascii_case(id)
            && series.is_none_or(|s| {
                app.version
                    .strip_prefix(s)
                    .is_some_and(|v| v.is_empty() || v.starts_with('.'))
            })
    });
    let app = matches.next()?;
    if matches.next().is_some() || app.version != row.current {
        return None;
    }
    let path = Path::new(&app.path);
    let local = path.starts_with("/Applications")
        || path.starts_with(home.join("Applications"))
        || (id == "com.apple.Safari"
            && path.starts_with("/System")
            && path.ends_with("Applications/Safari.app"))
        || (series.is_some()
            && home
                .parent()
                .is_some_and(|p| path.starts_with(p.join("Shared/Epic Games")))
            && path.ends_with("Engine/Binaries/Mac/UnrealEditor.app"));
    if !local
        || !path.is_absolute()
        || app.path.starts_with("//")
        || path.extension()? != "app"
        || app.path.chars().any(char::is_control)
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    // 只复核枚举得到的本地路径，拒绝扫描期间被替换为链接或已移走的副本。
    let plist = path.join("Contents/Info.plist");
    let checked = talos_security::fs_guard::canonical_no_symlink(plist.to_str()?).ok()?;
    checked.is_file().then_some(app.path.as_str())
}

fn attach_icons(home: &Path, apps: &[InstalledApp], report: &mut UpdateReport) {
    let mut icons = BTreeMap::new();
    for row in &mut report.findings {
        row.icon_path = installed_icon(home, apps, row).map(str::to_owned);
        if let Some(path) = &row.icon_path {
            icons.insert(row.id.as_str(), path);
        }
    }
    for item in &mut report.items {
        if let Some(meta) = item.metadata.as_object_mut() {
            meta.remove("iconPath");
            if let Some(path) = meta
                .get("updateId")
                .and_then(Value::as_str)
                .and_then(|id| icons.get(id))
            {
                meta.insert("iconPath".into(), json!(path));
            }
        }
    }
}

fn check_copies(mut row: Finding, apps: &[InstalledApp]) -> Finding {
    // Docker 的 Cask 卸载步骤会处理特权辅助服务。只走厂商签名介质的单独交接。
    if row.id == "com.docker.docker" {
        row.binding = None;
    }
    let mut versions: Vec<_> = apps
        .iter()
        .filter(|a| a.bundle_id.eq_ignore_ascii_case(&row.id))
        .map(|a| a.version.as_str())
        .collect();
    if versions.len() > 1 {
        row.binding = None;
        versions.sort_unstable();
        versions.dedup();
        if versions.len() > 1 {
            row.status = Status::Review;
            row.note = format!(
                "检测到多个实际安装版本（{}），请核对当前使用的副本。",
                versions.join("、")
            );
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_app(path: &Path, id: &str, version: &str) -> InstalledApp {
        fs::create_dir_all(path.join("Contents")).unwrap();
        let fields = BTreeMap::from([
            ("CFBundleIdentifier", id),
            ("CFBundleShortVersionString", version),
        ]);
        plist::to_file_xml(path.join("Contents/Info.plist"), &fields).unwrap();
        crate::inventory::inspect(path, &Default::default(), false).unwrap()
    }

    #[test]
    fn local_icons_are_display_only_and_ambiguous_copies_are_omitted() {
        let home = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
        let app = fixture_app(
            &home.join("Applications/Example.app"),
            "com.example.App",
            "1",
        );
        let row = Finding::new("com.example.app", "Example", "1", "2", "官方")
            .source("https://example.invalid/remote.app");
        let mut report = merge([row], vec![]);
        report.items = report.findings.iter().filter_map(Finding::item).collect();
        let original = report.items[0].metadata.clone();
        attach_icons(&home, std::slice::from_ref(&app), &mut report);
        assert_eq!(
            serde_json::to_value(&report.findings[0]).unwrap()["iconPath"],
            app.path
        );
        let item = &report.items[0];
        assert_eq!(item.metadata["iconPath"], app.path);
        assert!(item.path.is_none());
        assert!(item.protected);
        report.items[0].metadata["iconPath"] = json!("https://example.invalid/remote.app");
        let other = fixture_app(&home.join("Applications/Other.app"), "com.example.app", "1");
        attach_icons(&home, &[app, other], &mut report);
        assert!(
            serde_json::to_value(&report.findings[0])
                .unwrap()
                .get("iconPath")
                .is_none()
        );
        assert_eq!(report.items[0].metadata, original);
    }

    #[test]
    fn icons_reject_external_paths_symlinks_and_non_application_ids() {
        let home = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
        let mut app = fixture_app(&home.join("Other.app"), "example", "1");
        let row = Finding::new("example", "Example", "1", "2", "test");
        let missing =
            |app: &InstalledApp| installed_icon(&home, std::slice::from_ref(app), &row).is_none();
        assert!(missing(&app));
        let local = home.join("Applications");
        fs::create_dir(&local).unwrap();
        let link = local.join("Link.app");
        std::os::unix::fs::symlink(&app.path, &link).unwrap();
        for path in [
            link,
            local.join("../Other.app"),
            PathBuf::from("https://example.invalid/Other.app"),
        ] {
            app.path = path.to_str().unwrap().to_owned();
            assert!(missing(&app));
        }
        let cli = fixture_app(&local.join("Demo.app"), "cli:example", "1");
        let tool = Finding::new("cli:example", "Example", "1", "2", "test");
        assert!(installed_icon(&home, &[cli], &tool).is_none());
    }

    #[test]
    fn unreal_icons_follow_the_installed_branch() {
        let base = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
        let id = "com.epicgames.UnrealEditor";
        let apps = ["4.1", "4.10"].map(|s| {
            fixture_app(
                &base.join(format!(
                    "Shared/Epic Games/UE_{s}/Engine/Binaries/Mac/UnrealEditor.app"
                )),
                id,
                &format!("{s}.0"),
            )
        });
        let row = Finding::new(&format!("{id}:4.1"), "UE", "4.1.0", "4.1.1", "test");
        assert_eq!(
            installed_icon(&base.join("home"), &apps, &row),
            Some(apps[0].path.as_str())
        );
    }

    #[test]
    fn official_and_cask_are_one_result_and_only_available_is_counted() {
        let native = Finding::new("com.example.App", "Demo", "2", "2", "官方");
        let stale = Finding::new("com.example.app", "Demo", "1", "2", "Cask");
        let other = Finding::new("tool:n", "N", "3", "4", "npm");
        let mut r = merge([native, stale, other], vec![]);
        r.items = r.findings.iter().filter_map(Finding::item).collect();
        assert_eq!(r.findings.len(), 2);
        assert_eq!(r.items.len(), 1);
        assert!(r.items[0].protected);
        assert_eq!(r.items[0].metadata["updateId"], "tool:n");
    }
}
