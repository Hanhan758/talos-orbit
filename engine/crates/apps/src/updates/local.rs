//! 本地安装只用可核实的清单、宿主关系及源码声明。绝不执行脚本、导入包或拼接外部请求。
use super::*;
use std::cmp::Ordering;
use std::io::Read;
use talos_security::fs_guard::canonical_no_symlink;

// macOS 可能让文稿目录的 open 等待用户授权。仅把本地版本声明放到独立任务，
// 即使等待未结束，厂商检查、已安装程序和签名计划仍应按时返回。
pub(super) fn reconcile(
    cx: &Context,
    home: &Path,
    apps: &[InstalledApp],
    rows: &mut [Finding],
) -> bool {
    let mut pending = Vec::new();
    for (idx, row) in rows.iter_mut().enumerate() {
        if row.status != Status::Unknown || row.binding.is_some() {
            continue;
        }
        if (row.provider == "uv tool" && row.id == format!("python:uv tool:{}", row.name))
            || project_path(&row.id).is_some()
        {
            pending.push((idx, row.clone()));
            continue;
        }
        let Some(app) = apps
            .iter()
            .find(|a| a.bundle_id == row.id && a.version == row.current)
        else {
            continue;
        };
        if app.bundle_id == "com.bytedance.webcastmate.mac" {
            webcast(cx, app, row);
        } else if let Some((provider, note)) = launcher(home, apps, app) {
            row.status = Status::Managed;
            row.provider = provider.into();
            row.note = note;
        }
    }
    if pending.is_empty() {
        return true;
    }
    let home = home.to_owned();
    let apps = apps.to_vec();
    let cancel = Arc::clone(&cx.cancel);
    let work = pending.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let launched = std::thread::Builder::new()
        .name("orbit-local-versions".into())
        .spawn(move || {
            let worker = Context::new(&cancel);
            for (idx, mut row) in work {
                if worker.stopped() {
                    return;
                }
                reconcile_project(&worker, &home, &apps, &mut row);
                if tx.send((idx, row)).is_err() {
                    return;
                }
            }
        });
    let limit = cx.remaining().min(std::time::Duration::from_secs(5));
    let left = pending.into_iter().map(|(i, _)| i).collect();
    if launched.is_err() {
        return apply_projects(rx, rows, left, std::time::Duration::ZERO);
    }
    apply_projects(rx, rows, left, limit)
}

fn apply_projects(
    rx: std::sync::mpsc::Receiver<(usize, Finding)>,
    rows: &mut [Finding],
    mut pending: std::collections::HashSet<usize>,
    limit: std::time::Duration,
) -> bool {
    let start = std::time::Instant::now();
    while !pending.is_empty() {
        let Ok((idx, row)) = rx.recv_timeout(limit.saturating_sub(start.elapsed())) else {
            break;
        };
        if pending.remove(&idx) {
            rows[idx] = row;
        }
    }
    for idx in &pending {
        rows[*idx].note = "等待本地工程文件访问超时。处理系统访问提示后可重新检查。".into();
    }
    pending.is_empty()
}

fn reconcile_project(cx: &Context, home: &Path, apps: &[InstalledApp], row: &mut Finding) {
    if row.provider == "uv tool" {
        if let Some((v, origin)) = uv_source(home, &row.name) {
            local_version(row, &v, origin);
        }
        return;
    }
    let Some(app) = apps
        .iter()
        .find(|a| a.bundle_id == row.id && a.version == row.current)
    else {
        return;
    };
    if let Some(relative) = project_path(&app.bundle_id) {
        if let Some((path, v)) = source_version(home, relative, app) {
            local_version(row, &v, "本地应用工程");
            if compare(&app.version, &v) == Some(Ordering::Greater)
                && let Some(rev) = matching_branch(cx, &path, app)
            {
                row.target = app.version.clone();
                row.status = Status::Managed;
                row.note = format!(
                    "本地分支 {rev} 声明 {}，与安装版本号一致。工作目录为 {v}，未核验构建内容，避免回退。",
                    app.version
                );
            }
        } else {
            row.note = "未找到与安装包标识相符的本地工程版本声明。".into();
        }
    }
}

fn regular(path: &Path) -> Option<PathBuf> {
    let path = canonical_no_symlink(path.to_str()?).ok()?;
    fs::metadata(&path).ok()?.is_file().then_some(path)
}
fn text(path: &Path) -> Option<String> {
    const MAX: u64 = 256 * 1024;
    let mut s = String::new();
    fs::File::open(regular(path)?)
        .ok()?
        .take(MAX + 1)
        .read_to_string(&mut s)
        .ok()?;
    (s.len() <= MAX as usize).then_some(s)
}
fn field<'a>(plist: &'a plist::Value, key: &str) -> Option<&'a str> {
    plist.as_dictionary()?.get(key)?.as_string()
}

fn launcher(
    home: &Path,
    apps: &[InstalledApp],
    app: &InstalledApp,
) -> Option<(&'static str, String)> {
    let root = Path::new(&app.path).join("Contents");
    let plist = plist::Value::from_file(regular(&root.join("Info.plist"))?).ok()?;
    let executable = field(&plist, "CFBundleExecutable")?;
    let host = |id: &str| apps.iter().find(|a| a.bundle_id == id);
    let id = app.bundle_id.as_str();
    if id.starts_with("uninstall-app-")
        && field(&plist, "CFBundleIdentifier").is_none()
        && executable == "applet"
        && field(&plist, "CFBundleSignature") == Some("aplt")
        && Path::new(&app.path).starts_with(home.join("Applications"))
    {
        regular(&root.join("Resources/Scripts/main.scpt"))?;
        return Some((
            "本地 AppleScript",
            "已核对 applet 和内嵌 main.scpt，未声明独立版本或更新源。".into(),
        ));
    }
    if field(&plist, "CFBundleIdentifier") != Some(id) {
        return None;
    }
    if let Some(shortcut) = id.strip_prefix("com.google.Chrome.app.") {
        if executable != "app_mode_loader"
            || field(&plist, "CrBundleIdentifier")? != "com.google.Chrome"
            || shortcut.len() != 32
            || !shortcut.bytes().all(|c| (b'a'..=b'p').contains(&c))
            || field(&plist, "CrAppModeShortcutID")? != shortcut
        {
            return None;
        }
        regular(&root.join("MacOS/app_mode_loader"))?;
        let chrome = host("com.google.Chrome")?;
        return Some((
            "Chrome 网页应用",
            format!(
                "已核对 Chrome 快捷方式 ID。宿主 Chrome {}，此处版本号属于启动器，网页由站点维护。",
                chrome.version
            ),
        ));
    }
    if let Some(kind) = id.strip_prefix("com.google.drivefs.shortcuts.") {
        let name = match kind {
            "docs" => "Google Docs",
            "sheets" => "Google Sheets",
            "slides" => "Google Slides",
            _ => return None,
        };
        if name != executable {
            return None;
        }
        let drive = host("com.google.drivefs")?;
        let script = text(&root.join("MacOS").join(name))?;
        let call = format!(
            r#""{}/Contents/MacOS/Google Drive" --open_g{kind}_root"#,
            drive.path
        );
        if !script.lines().any(|line| line.trim() == call) {
            return None;
        }
        return Some((
            "Google Drive 快捷方式",
            format!(
                "已核对启动脚本指向 Google Drive {}，通过 Drive 维护。",
                drive.version
            ),
        ));
    }
    if id == "com.anthropic.claude-code-url-handler" && executable == "claude" {
        let link = root.join("MacOS/claude");
        let cli = home.join(".local/bin/claude");
        let binary = cli.canonicalize().ok()?;
        if fs::read_link(link).ok()? != cli
            || binary.parent()? != home.join(".local/share/claude/versions")
            || !binary.is_file()
        {
            return None;
        }
        let version = binary.file_name()?.to_str()?;
        compare(version, version)?;
        return Some((
            "Claude Code 协议入口",
            format!("启动链接指向已安装的 Claude Code {version}，由该 CLI 维护。"),
        ));
    }
    if id == "local.antigravity.zh-launcher" && executable == "AntigravityWorkbench" {
        let parent = host("com.google.antigravity")?;
        let marker: Value =
            serde_json::from_str(&text(&root.join("Resources/.talos-agw-managed.json"))?).ok()?;
        if field(&plist, "AGWAppPath")? == parent.path
            && marker["bundle_id"] == id
            && marker["managed_by"] == "talos-antigravity-workbench"
            && marker["kind"] == "launcher-app"
        {
            return Some((
                "本地中文启动器",
                format!(
                    "已核对工作台管理标记与启动路径。宿主 Antigravity {}，启动器由本地工作台维护。",
                    parent.version
                ),
            ));
        }
    }
    None
}

fn project_path(id: &str) -> Option<&'static str> {
    Some(match id {
        "world.talos.deck" => {
            "00-control/context/04-projects/talos-world/architecture-city/desktop/src-tauri/tauri.conf.json"
        }
        "world.talos.holo-city" => "01-products/talos-holo-city/src-tauri/tauri.conf.json",
        "ai.talos.quyuan.assistant" => {
            "01-products/talos-quyuan-assistant/apps/desktop/src-tauri/tauri.conf.json"
        }
        "md.talos.data-statistics" => "01-products/talos-data-statistics/src-tauri/tauri.conf.json",
        "local.workbench.tern-cn" => {
            "00-control/context/04-projects/tern-cn-workbench/app/Info.plist"
        }
        "com.talos.halo" => "01-products/talos-halo/scripts/package_macos_app.sh",
        _ => return None,
    })
}
fn source_version(home: &Path, relative: &str, app: &InstalledApp) -> Option<(PathBuf, String)> {
    let base = std::env::var_os("TALOS_WORKSPACE")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("Documents/TALOS-Workspace"));
    if !base.starts_with(home)
        || base
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return None;
    }
    let path = regular(&base.join(relative))?;
    if !path.starts_with(home) {
        return None;
    }
    let version = project_version(&text(&path)?, relative.ends_with(".json"), &app.bundle_id)?;
    Some((path, version))
}

// 工作目录可以停留在较早版本。只读本地分支尖端的配置 blob，不检出分支、不访问远端。
fn matching_branch(cx: &Context, path: &Path, app: &InstalledApp) -> Option<String> {
    const CONFIG: &str = "src-tauri/tauri.conf.json";
    let repo = path.parent()?.parent()?;
    if repo.join(CONFIG) != path {
        return None;
    }
    let dir = canonical_no_symlink(repo.join(".git").to_str()?).ok()?;
    if !dir.is_dir() {
        return None;
    }
    let git = |args: &[&str]| {
        let mut cmd = std::process::Command::new("/usr/bin/git");
        cmd.env_clear()
            .current_dir("/")
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_DIR", &dir)
            .env("GIT_COMMON_DIR", &dir)
            .args([
                "--no-pager",
                "--no-optional-locks",
                "--no-replace-objects",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args);
        let data = cx.run(&mut cmd, 2)?.stdout;
        if data.len() > 256 * 1024 {
            return None;
        }
        String::from_utf8(data).ok()
    };
    let tips = git(&[
        "for-each-ref",
        "--count=12",
        "--sort=-committerdate",
        "--format=%(objectname)",
        "refs/heads",
    ])?;
    let mut seen = std::collections::HashSet::new();
    tips.lines()
        .filter(|rev| {
            matches!(rev.len(), 40 | 64)
                && rev.bytes().all(|c| c.is_ascii_hexdigit())
                && seen.insert(*rev)
        })
        .find_map(|rev| {
            let content = git(&["cat-file", "blob", &format!("{rev}:{CONFIG}")])?;
            (project_version(&content, true, &app.bundle_id)? == app.version)
                .then(|| rev[..12].to_owned())
        })
}
fn project_version(content: &str, json: bool, bundle: &str) -> Option<String> {
    if json {
        let config: Value = serde_json::from_str(content).ok()?;
        return (config["identifier"] == bundle).then_some(config["version"].as_str()?.to_owned());
    }
    // Halo 的打包脚本内嵌完整 Info.plist，只解析静态 XML。
    let xml = content
        .get(content.find("<?xml")?..)?
        .split_once("</plist>")?
        .0;
    let plist = plist::Value::from_reader_xml(format!("{xml}</plist>").as_bytes()).ok()?;
    (field(&plist, "CFBundleIdentifier")? == bundle)
        .then_some(field(&plist, "CFBundleShortVersionString")?.into())
}

fn local_version(row: &mut Finding, version: &str, origin: &str) {
    let Some(order) = compare(&row.current, version) else {
        return;
    };
    if !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return;
    }
    row.provider = origin.into();
    row.target = version.to_owned();
    row.status = if order == Ordering::Equal {
        Status::Managed
    } else {
        Status::Review
    };
    row.note = match order {
        Ordering::Equal => {
            format!("本地源码声明 {version}，与安装版本号一致。未核验构建内容或外部发行版。")
        }
        Ordering::Greater => {
            format!("安装版本高于本地源码声明 {version}，请核对构建来源，避免回退。")
        }
        Ordering::Less => {
            format!("本地源码声明 {version}，未确认有对应发行包。请通过原工程核对构建。")
        }
    };
}

// 仅接受 uv 收据中的同名本地项目与简单字符串声明，不解释任意 TOML 或 Python 表达式。
fn literal<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let mut values = s.lines().filter_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        (k.trim() == key).then_some(v.trim())
    });
    let value = values.next()?.strip_prefix('"')?.strip_suffix('"')?;
    (values.next().is_none() && !value.contains(['"', '\\'])).then_some(value)
}
fn uv_source(home: &Path, name: &str) -> Option<(String, &'static str)> {
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    let receipt = text(
        &home
            .join(".local/share/uv/tools")
            .join(name)
            .join("uv-receipt.toml"),
    )?;
    let req = receipt
        .split_once("entrypoints")?
        .0
        .split('{')
        .skip(1)
        .find_map(|part| {
            let fields = part.split_once('}')?.0.replace(',', "\n");
            (literal(&fields, "name") == Some(name)).then_some(fields)
        })?;
    let (dir, kind) = if let Some(dir) = literal(&req, "editable") {
        (dir, "uv 可编辑安装")
    } else {
        (literal(&req, "directory")?, "uv 本地目录安装")
    };
    let root = canonical_no_symlink(dir).ok()?;
    if !root.starts_with(home) || root.file_name()? != name {
        return None;
    }
    let spec = text(&root.join("pyproject.toml"))?;
    let project = spec.split_once("[project]")?.1.split("\n[").next()?;
    if literal(project, "name")? != name {
        return None;
    }
    if let Some(version) = literal(project, "version") {
        return Some((version.into(), kind));
    }
    let dynamic = spec
        .split_once("[tool.setuptools.dynamic]")?
        .1
        .split("\n[")
        .next()?;
    let attr = format!(r#"version = {{attr = "{name}.__version__"}}"#);
    if !dynamic.lines().any(|line| line.trim() == attr) {
        return None;
    }
    let module = text(&root.join("src").join(name).join("__init__.py"))?;
    Some((literal(&module, "__version__")?.into(), kind))
}

// 仅信任固定公开清单，generic 源可能被多个产品复用，须同时验证文件名和平台。
const WEBCAST_FEED: &str =
    "https://lf3-cdn-tos.bytegoofy.com/obj/tron-demo/releases/latest-mac.yml";
fn webcast_version(data: &str) -> Option<&str> {
    let value = |k: &str| {
        data.lines()
            .find_map(|line| line.strip_prefix(k).map(str::trim))
    };
    let version = value("version:")?;
    let file = value("path:")?;
    if !file.starts_with(&format!("douyin-webcast-mate-v{version}-"))
        || !file.ends_with("-darwin-universal.zip")
        || file.contains(['/', '\\'])
        || !version.bytes().all(|c| c.is_ascii_digit() || c == b'.')
    {
        return None;
    }
    compare(version, version)?;
    Some(version)
}
fn webcast(cx: &Context, app: &InstalledApp, row: &mut Finding) {
    let path = Path::new(&app.path).join("Contents/Resources/app-update.yml");
    let Some(config) = text(&path) else { return };
    if ![
        "provider: generic",
        "channel: latest",
        "url: https://lf3-cdn-tos.bytegoofy.com/obj/tron-demo/releases/",
    ]
    .iter()
    .all(|key| config.lines().any(|line| line.trim() == *key))
    {
        return;
    }
    let Some(data) = cx.get(WEBCAST_FEED) else {
        row.note.push_str("未取得应用声明的 Mac 更新清单。");
        return;
    };
    let Some(version) = webcast_version(&data) else {
        row.note
            .push_str("声明的通用更新清单未匹配本应用的 Mac 安装包，已排除。");
        return;
    };
    if compare(&row.current, version).is_some_and(|o| o != Ordering::Greater) {
        *row = Finding::new(
            &row.id,
            &row.name,
            &row.current,
            version,
            "抖音直播伴侣更新清单",
        )
        .source(WEBCAST_FEED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_source_version_is_not_a_release_check() {
        let mut row = Finding::new("demo", "Demo", "1.2", "", "桌面应用");
        for (version, status) in [
            ("1.2", Status::Managed),
            ("1.1", Status::Review),
            ("1.3", Status::Review),
        ] {
            local_version(&mut row, version, "本地工程");
            assert_eq!(row.status, status);
            assert_eq!(row.target, version);
            assert!(row.binding.is_none());
        }
    }

    #[test]
    fn require_matching_project_identity() {
        let json = r#"{"identifier":"app.one","version":"1.2.3"}"#;
        assert_eq!(
            project_version(json, true, "app.one").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(project_version(json, true, "app.two"), None);
        let script = r#"wrapper
<?xml version="1.0"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.one</string>
<key>CFBundleShortVersionString</key><string>1.2</string></dict></plist>
never run this"#;
        assert_eq!(
            project_version(script, false, "app.one").as_deref(),
            Some("1.2")
        );
        assert_eq!(project_version(script, false, "app.two"), None);
    }

    #[test]
    fn reject_dynamic_expressions_and_unrelated_generic_channels() {
        assert!(literal("__version__ = load_version()", "__version__").is_none());
        assert!(literal("version = \"1\"\nversion = \"2\"", "version").is_none());
        assert!(webcast_version("version: 1.0.2\npath: Mixoul-1.0.2-arm64.zip").is_none());
        let valid =
            "version: 10.2.0\npath: douyin-webcast-mate-v10.2.0-master-darwin-universal.zip";
        assert_eq!(webcast_version(valid), Some("10.2.0"));
        assert_eq!(
            webcast_version(&valid.replacen("10.2.0", "11.0.0", 1)),
            None
        );
    }
}

#[cfg(test)]
mod authorization_tests {
    use super::*;
    #[test]
    fn pending_access_only_affects_local_rows() {
        let mut rows = vec![
            Finding::new("local", "local", "1", "", "本地"),
            Finding::new("another", "other", "2", "3", "官方"),
        ];
        let (_tx, rx) = std::sync::mpsc::channel();
        assert!(!apply_projects(
            rx,
            &mut rows,
            [0].into_iter().collect(),
            std::time::Duration::ZERO
        ));
        assert_eq!(rows[0].status, Status::Unknown);
        assert!(rows[0].note.contains("超时"));
        assert_eq!(rows[1].status, Status::Available);
    }
}
