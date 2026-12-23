//! 桌面版更新只查固定公开源。应用名称、安装路径和本机提供的 URL 不进入请求。
use super::*;
use std::cmp::Ordering;
use std::collections::BTreeMap;

mod feeds;
use feeds::*;

fn update_id(app: &InstalledApp) -> String {
    // Unreal Engine 可并列安装多个分支。热修复只和同一主次版本比较。
    if app.bundle_id == "com.epicgames.UnrealEditor"
        && let Some(series) = branch(&app.version)
    {
        return format!("{}:{series}", app.bundle_id);
    }
    app.bundle_id.clone()
}

pub(super) fn scan(cx: &Context, home: &Path, apps: &[InstalledApp]) -> Vec<Finding> {
    let mut unique = BTreeMap::<String, &InstalledApp>::new();
    for app in apps {
        if matches!(app.bundle_id.as_str(), "" | "com.apple.Safari") || !cx.wants(&update_id(app)) {
            continue;
        }
        let selected = unique.entry(update_id(app)).or_insert(app);
        if newer(&app.version, &selected.version) {
            *selected = app;
        }
    }
    unique
        .into_values()
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|app| {
            if cx.stopped() {
                finding(app, "", "桌面应用")
                    .status(Status::Unknown)
                    .note("检查已取消或超时，未核实更新源。")
            } else {
                check(cx, home, app)
            }
        })
        .collect()
}

fn newer(a: &str, b: &str) -> bool {
    compare(a, b) == Some(Ordering::Greater)
}

fn finding(app: &InstalledApp, target: &str, provider: &str) -> Finding {
    let name = match app.bundle_id.as_str() {
        "org.freecad.FreeCAD" => "FreeCAD",
        "com.docker.docker" => "Docker Desktop",
        "com.tencent.QQMusicMac" => "QQ 音乐",
        "com.tencent.meeting" => "腾讯会议",
        "com.bytedance.webcastmate.mac" => "抖音直播伴侣",
        "com.epicgames.UnrealEditor" => "Unreal Engine",
        _ => &app.name,
    };
    Finding::new(&update_id(app), name, &app.version, target, provider)
}

// 目录版本的逗号后面可能是构建号、哈希或时间戳，不能拼接到桌面短版本中。
fn catalog(cx: &Context, token: &str) -> Option<String> {
    if token.is_empty() || cx.stopped() {
        return None;
    }
    let raw = cx.cask(token)?;
    version(raw.split(',').next()?)
}

fn lookup(
    cx: &Context,
    app: &InstalledApp,
    source: &str,
    target: Option<String>,
    token: &str,
) -> Finding {
    if let Some(v) = target {
        return finding(app, &v, "官方发布").source(source);
    }
    if let Some(v) = catalog(cx, token) {
        return finding(app, &v, "Homebrew Cask")
            .source(&format!("https://formulae.brew.sh/cask/{token}"))
            .note("按公开安装包目录比对，未确认应用内推送。");
    }
    finding(app, "", "桌面应用")
        .status(Status::Unknown)
        .source(source)
        .note("未能获取适用于此应用的公开版本。")
}

fn check(cx: &Context, home: &Path, app: &InstalledApp) -> Finding {
    // 只使用本程序内明确声明的渠道。不能根据用户自行编写的 bundle ID 生成网络请求。
    let text = |url: &str, parse: fn(&str) -> Option<String>, token: &str| {
        lookup(cx, app, url, cx.get(url).as_deref().and_then(parse), token)
    };
    let json_feed = |url: &str, parse: fn(&Value) -> Option<String>, token: &str| {
        lookup(cx, app, url, cx.json(url).as_ref().and_then(parse), token)
    };
    let github = |repo: &str, token: &str| {
        let url = format!("https://api.github.com/repos/{repo}/releases/latest");
        json_feed(&url, github_release, token)
    };
    match app.bundle_id.as_str() {
        "com.openai.codex" => text(
            "https://persistent.oaistatic.com/codex-app-prod/appcast.xml",
            sparkle,
            "chatgpt",
        ),
        "io.tailscale.ipn.macsys" => text(
            "https://pkgs.tailscale.com/stable/appcast.xml",
            sparkle,
            "tailscale-app",
        ),
        "com.anthropic.claudefordesktop" => json_feed(
            "https://downloads.claude.ai/releases/darwin/universal/RELEASES.json",
            |d| version(d["currentRelease"].as_str()?),
            "claude",
        ),
        "com.todesktop.230313mzl4w4u92" => cursor(cx, app),
        "com.anysphere.sand" => json_feed(
            "https://api2.cursor.sh/updates/api/update/darwin-arm64/sand/0.0.0/stable",
            |d| version(d["name"].as_str()?),
            "grok-bot",
        ),
        "com.google.Chrome" => json_feed(
            "https://versionhistory.googleapis.com/v1/chrome/platforms/mac_arm64/channels/stable/versions/all/releases?filter=endtime=none",
            chrome,
            "google-chrome",
        ),
        "com.google.antigravity" => text(
            "https://antigravity-hub-auto-updater-974169037036.us-central1.run.app/manifest/latest-arm64-mac.yml",
            yaml_version,
            "antigravity",
        ),
        "com.google.antigravity-ide" => json_feed(
            "https://antigravity-ide-auto-updater-974169037036.us-central1.run.app/api/update/darwin-arm64/stable/latest",
            |d| version(between(d["url"].as_str()?, "/stable/", "-")?),
            "antigravity-ide",
        ),
        "com.google.GeminiMacOS" => lookup(cx, app, "", None, "google-gemini"),
        "com.google.drivefs" => lookup(cx, app, "", None, "google-drive"),
        "com.deepseek.dsh" => text(
            "https://download.deepseek.com/dsh-desk/feeds/mac-arm64/stable-mac.yml",
            yaml_version,
            "deepseek-harness",
        ),
        "com.tencent.QQMusicMac" => text(
            "https://y.qq.com/download/download.js",
            |s| version(between(s, "QQMusicMac", "Build")?),
            "qqmusic",
        ),
        "com.tencent.xinWeChat" => text(
            "https://mac.weixin.qq.com/",
            |s| version(between(s, "WeChatMac_", ".dmg")?),
            "wechat",
        ),
        "com.tencent.meeting" => json_feed(
            "https://meeting.tencent.com/web-service/query-download-info?q=%5B%7B%22package-type%22%3A%22app%22%2C%22channel%22%3A%220300000000%22%2C%22platform%22%3A%22mac%22%2C%22arch%22%3A%22arm64%22%7D%5D&nonce=1234567890123456",
            |d| {
                version(
                    d["info-list"]
                        .as_array()?
                        .iter()
                        .find(|x| x["platform"] == "mac_arm64")?["version"]
                        .as_str()?,
                )
            },
            "tencent-meeting",
        ),
        "com.epicgames.EpicGamesLauncher" => {
            let url = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncher.dmg";
            let target = cx
                .head(url)
                .and_then(|s| redirected_version(&s, "EpicInstaller-", ".dmg"));
            lookup(cx, app, url, target, "epic-games")
        }
        "so.stencil.tern" => json_feed(
            "https://build.stencil.so/api/products/tern/builds",
            tern,
            "",
        ),
        "com.yetone.magpie" => github("yetone/magpie-releases", "magpie"),
        "com.voicestudio.desktop" => github("debpalash/VoiceStudio", ""),
        "org.freecad.FreeCAD" => github("FreeCAD/FreeCAD", "freecad"),
        "local.talos.orbit" => github("Hanhan758/talos-orbit", ""),
        "com.docker.docker" => docker(cx, app),
        "com.epicgames.UnrealEditor" => unreal(cx, app),
        "org.blenderfoundation.blender" => blender(cx, app),
        "md.obsidian" => obsidian(cx, home, app),
        "com.bytedance.webcastmate.mac" => douyin(cx, app),
        "com.apple.dt.Xcode" | "com.hako.network" => app_store(cx, app),
        _ => finding(app, "", "桌面应用")
            .status(Status::Unknown)
            .note("未匹配公开更新源，需通过应用自身或原安装渠道检查。"),
    }
}

// Cursor 的公共最新版与特定构建的分批推送可能不同。只把合法发行标识发送至固定厂商域名。
fn cursor_url(installed: &str, product: &Value) -> Option<String> {
    let commit = product["commit"].as_str()?;
    if product["applicationName"] != "cursor"
        || product["quality"] != "stable"
        || product["version"] != installed
        || version(installed)?.as_str() != installed
        || commit.len() != 40
        || !commit.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "https://api2.cursor.sh/updates/api/update/darwin-arm64/cursor/{installed}/{commit}/stable"
    ))
}

fn cursor(cx: &Context, app: &InstalledApp) -> Finding {
    let path = Path::new(&app.path).join("Contents/Resources/app/product.json");
    let url = fs::symlink_metadata(&path)
        .ok()
        .filter(|m| m.is_file() && m.len() < 2 * 1024 * 1024)
        .and_then(|_| fs::read(&path).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|p| cursor_url(&app.version, &p));
    let Some(url) = url else {
        return finding(app, "", "Cursor").note("无法核实当前构建的更新通道。");
    };
    if let Some(body) = cx.get(&url) {
        if body.is_empty() {
            return finding(app, &app.version, "Cursor")
                .source(&url)
                .note("当前构建未收到更新推送。");
        }
        if let Some(v) = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|d| version(d["name"].as_str()?))
        {
            return finding(app, &v, "Cursor").source(&url);
        }
    }
    lookup(cx, app, &url, None, "grok-build-app")
}

fn docker(cx: &Context, app: &InstalledApp) -> Finding {
    // 旧客户端的 appcast 可能只提供必经的过渡版本。最终版本以 ARM 下载页为准。
    let url = "https://docs.docker.com/desktop/release-notes/";
    let feed = "https://desktop.docker.com/mac/main/arm64/appcast.xml";
    let (latest, step) = rayon::join(
        || cx.get(url).and_then(|s| docker_release(&s)),
        || cx.get(feed).and_then(|s| sparkle(&s)),
    );
    let result = lookup(cx, app, url, latest, "docker-desktop");
    if result.target.is_empty() {
        return lookup(cx, app, feed, step, "");
    }
    if let Some(first) = step.filter(|v| newer(&result.target, v) && newer(v, &app.version)) {
        return result.note(&format!("应用内更新通道先提供 {first}，完成后需再次检查。"));
    }
    result
}

fn unreal(cx: &Context, app: &InstalledApp) -> Finding {
    let Some(series) = branch(&app.version) else {
        return lookup(cx, app, "", None, "");
    };
    let url = format!(
        "https://forums.unrealengine.com/search.json?q=hotfix%20released%20in%3Atitle%20{series}"
    );
    let target = cx.json(&url).and_then(|d| hotfix(&d, &series));
    lookup(cx, app, &url, target, "").note("仅核对 Epic 官方公告中同一主次版本的热修复。")
}

fn blender(cx: &Context, app: &InstalledApp) -> Finding {
    let Some(series) = branch(&app.version) else {
        return lookup(cx, app, "", None, "");
    };
    let source = format!("https://download.blender.org/release/Blender{series}/");
    let (same, latest) = rayon::join(
        || cx.get(&source).and_then(|s| blender_release(&s, &series)),
        || catalog(cx, "blender"),
    );
    if same.as_ref().is_some_and(|v| newer(v, &app.version)) {
        return lookup(cx, app, &source, same, "");
    }
    if let Some(v) = latest.filter(|v| newer(v, &app.version)) {
        let result =
            finding(app, &v, "Homebrew Cask").source("https://formulae.brew.sh/cask/blender");
        if branch(&v).as_ref() != Some(&series) {
            return result
                .status(Status::Optional)
                .note("此版本需要切换 Blender 分支，未计入常规补丁更新。");
        }
        return result;
    }
    lookup(cx, app, &source, same, "")
}

fn obsidian(cx: &Context, home: &Path, app: &InstalledApp) -> Finding {
    let url = "https://api.github.com/repos/obsidianmd/obsidian-releases/releases/latest";
    let release = cx.json(url).as_ref().and_then(github_release);
    let result = lookup(cx, app, url, release, "obsidian");
    let dir = home.join("Library/Application Support/obsidian");
    let core = latest(
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }
                let name = entry.file_name();
                version(
                    name.to_str()?
                        .strip_prefix("obsidian-")?
                        .strip_suffix(".asar")?,
                )
            }),
    );
    obsidian_result(result, core)
}

fn obsidian_result(result: Finding, core: Option<String>) -> Finding {
    if let Some(core) = core.filter(|v| newer(v, &result.current)) {
        let installer = &result.current;
        let note = format!("安装器 {installer}，本机已有核心文件 {core}，未核实实际加载的版本。");
        let annotated = result.note(&note);
        if !annotated.target.is_empty() && !newer(&annotated.target, &core) {
            return annotated.status(Status::Review);
        }
        return annotated;
    }
    result
}

fn douyin(cx: &Context, app: &InstalledApp) -> Finding {
    let url =
        "https://streamingtool.douyin.com/api/invoke/download-mac?arch=universal&isAutoUpdate=1";
    let target = cx
        .head(url)
        .and_then(|s| redirected_version(&s, "douyin-webcast-mate-v", "-"));
    if let Some(v) = target.as_ref().filter(|v| newer(&app.version, v)) {
        return finding(app, "", "官网安装包")
            .source(url)
            .status(Status::Unknown)
            .note(&format!(
                "官网下载版本 {v} 早于已安装版本，无法确认应用内更新。"
            ));
    }
    lookup(cx, app, url, target, "")
}

fn app_store(cx: &Context, app: &InstalledApp) -> Finding {
    // 只允许预定义的公开商店 ID，不查询账户、收据或当前登录地区。
    let id = match app.bundle_id.as_str() {
        "com.apple.dt.Xcode" => "com.apple.dt.Xcode",
        "com.hako.network" => "com.hako.network",
        _ => return finding(app, "", "App Store"),
    };
    let url =
        |country: &str| format!("https://itunes.apple.com/lookup?bundleId={id}&country={country}");
    let (cn, us) = rayon::join(|| cx.json(&url("cn")), || cx.json(&url("us")));
    store_result(app, &cx.os_version, cn.as_ref(), us.as_ref())
}

fn store_row<'a>(data: Option<&'a Value>, id: &str) -> Option<&'a Value> {
    data?["results"]
        .as_array()?
        .iter()
        .find(|row| row["bundleId"] == id)
}

fn store_result(app: &InstalledApp, os: &str, cn: Option<&Value>, us: Option<&Value>) -> Finding {
    let id = &app.bundle_id;
    let china = store_row(cn, id);
    let usa = store_row(us, id);
    let mut releases = [("cn", china), ("us", usa)]
        .into_iter()
        .filter_map(|(region, row)| {
            let row = row?;
            Some((region, row, version(row["version"].as_str()?)?))
        });
    let Some(mut selected) = releases.next() else {
        return finding(app, "", "App Store").note("中国大陆和美国商店均未取得有效版本。");
    };
    let consistent = if let Some(other) = releases.next() {
        let order = compare(&other.2, &selected.2);
        if order == Some(Ordering::Greater) {
            selected = other;
        }
        order == Some(Ordering::Equal)
    } else {
        false
    };
    let (region, row, target) = selected;
    let mut result = finding(app, &target, "App Store").source(&format!(
        "https://itunes.apple.com/lookup?bundleId={id}&country={region}"
    ));
    if !consistent {
        let reason = if cn.is_none() || us.is_none() {
            "部分商店查询未成功，无法确认本机可用版本。"
        } else if china.is_none() {
            "仅美国商店有匹配记录，未查询账户地区。"
        } else if usa.is_none() {
            "仅中国大陆商店有匹配记录，未查询账户地区。"
        } else {
            "两地商店的可用版本不一致，需在本机商店确认。"
        };
        return result.status(Status::Review).note(reason);
    }
    if !newer(&target, &app.version) {
        return result;
    }
    if row["kind"] != "mac-software" {
        return result
            .status(Status::Review)
            .note("商店记录未标明原生 Mac 版本，需确认设备兼容性。");
    }
    let min = row["minimumOsVersion"].as_str().unwrap_or_default();
    match compare(os, min) {
        Some(Ordering::Less) => {
            result = result
                .status(Status::Review)
                .note(&format!("新版要求 macOS {min} 或更高版本，当前为 {os}。"))
        }
        None => {
            result = result
                .status(Status::Review)
                .note("未能核实 macOS 最低版本要求。")
        }
        _ => {}
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_cursor_update_must_match_product_and_build() {
        let mut p = json!({"applicationName":"cursor","quality":"stable","version":"1.2.3",
            "commit":"a".repeat(40),"updateUrl":"https://untrusted.invalid"});
        assert!(
            cursor_url("1.2.3", &p).unwrap().starts_with(
                "https://api2.cursor.sh/updates/api/update/darwin-arm64/cursor/1.2.3/"
            )
        );
        assert!(cursor_url("1.2.4", &p).is_none());
        p["commit"] = json!("../other");
        assert!(cursor_url("1.2.3", &p).is_none());
    }
    fn app(id: &str) -> InstalledApp {
        InstalledApp {
            id: id.into(),
            bundle_id: id.into(),
            name: "Demo".into(),
            version: "1.0".into(),
            path: String::new(),
            bytes: 0,
            running: false,
            protected: false,
            protected_reason: None,
        }
    }

    #[test]
    fn store_conflict_is_review_in_both_directions() {
        let installed = app("com.apple.dt.Xcode");
        let release = |v: &str| json!({"results":[{"bundleId":installed.bundle_id,"version":v,"kind":"mac-software","minimumOsVersion":"14.0"}]});
        let (current, upgraded) = (release("1.0"), release("1.1"));
        for (cn, us, source) in [
            (&current, &upgraded, "country=us"),
            (&upgraded, &current, "country=cn"),
        ] {
            let found = store_result(&installed, "16.0", Some(cn), Some(us));
            assert_eq!(found.status, Status::Review);
            assert_eq!(found.target, "1.1");
            assert!(found.source.ends_with(source));
        }
    }

    #[test]
    fn timed_out_scan_retains_installed_apps_and_each_engine_branch() {
        let cx = Context::new(&Arc::new(AtomicBool::new(true)));
        let editor = |v: &str| InstalledApp {
            version: v.into(),
            ..app("com.epicgames.UnrealEditor")
        };
        let apps = [
            editor("5.3.1"),
            editor("5.4.0"),
            editor("5.3.2"),
            app("com.google.Chrome"),
            app("com.apple.Safari"),
        ];
        let rows = scan(&cx, Path::new("/"), &apps);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|r| r.status == Status::Unknown && r.target.is_empty())
        );
        assert!(
            rows.iter()
                .any(|r| r.id == "com.epicgames.UnrealEditor:5.3" && r.current == "5.3.2")
        );
        assert!(
            rows.iter()
                .any(|r| r.id == "com.epicgames.UnrealEditor:5.4")
        );
        assert!(rows.iter().any(|r| r.id == "com.google.Chrome"));
    }

    #[test]
    fn distinguish_installer_from_downloaded_core() {
        let installed = app("md.obsidian");
        let result = |target, core: &str| {
            obsidian_result(finding(&installed, target, "官网"), Some(core.into()))
        };
        assert_eq!(result("1.1", "1.1").status, Status::Review);
        assert_eq!(result("1.2", "1.1").status, Status::Available);
        assert_eq!(result("", "1.1").status, Status::Unknown);
        assert!(result("1.1", "1.1").note.contains("安装器 1.0"));
    }

    #[test]
    fn store_checks_identity_region_and_minimum_os() {
        let app = app("com.apple.dt.Xcode");
        let data = json!({"results":[
            {"bundleId":"unrelated","version":"99.0"},
            {"bundleId":app.bundle_id,"version":"2.0","kind":"mac-software","minimumOsVersion":"15.3"}
        ]});
        let empty = json!({"results":[]});
        let both = |os| store_result(&app, os, Some(&data), Some(&data));
        assert_eq!(both("15.2").status, Status::Review);
        assert_eq!(both("15.3").status, Status::Available);
        assert_eq!(both("15.3").target, "2.0");
        assert_eq!(
            store_result(&app, "16.0", Some(&empty), Some(&data)).status,
            Status::Review
        );
        assert_eq!(
            store_result(&app, "16.0", None, None).status,
            Status::Unknown
        );
    }
}
