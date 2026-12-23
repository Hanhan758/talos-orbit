//! 仅允许各厂商固定的 HTTPS 发布路径，不执行清单中的脚本、命令或任意下载地址。
use super::*;
use sha2::{Digest, Sha256};

pub(super) struct Asset {
    pub url: String,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    pub step: Option<String>,
}

fn asset(url: String, prefix: &str, suffix: &str, sha256: Option<&str>) -> Option<Asset> {
    let rel = url.strip_prefix(prefix)?;
    if !rel.ends_with(suffix)
        || rel.contains("..")
        || rel.len() > 512
        || !rel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
    {
        return None;
    }
    if sha256.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return None;
    }
    Some(Asset {
        url,
        sha256: sha256.map(str::to_ascii_lowercase),
        sha512: None,
        step: None,
    })
}

fn github(cx: &Context, repo: &str, target: &str, filename: &str) -> Option<Asset> {
    let d = cx.json(&format!(
        "https://api.github.com/repos/{repo}/releases/tags/v{target}"
    ))?;
    if d["tag_name"] != format!("v{target}") || d["draft"] != false || d["prerelease"] != false {
        return None;
    }
    let file = d["assets"]
        .as_array()?
        .iter()
        .find(|x| x["name"] == filename)?;
    let prefix = format!("https://github.com/{repo}/releases/download/v{target}/");
    if file["browser_download_url"] != format!("{prefix}{filename}") {
        return None;
    }
    asset(
        file["browser_download_url"].as_str()?.into(),
        &prefix,
        filename,
        Some(file["digest"].as_str()?.strip_prefix("sha256:")?),
    )
}

fn matches_location(headers: &str, expected: &str) -> bool {
    // 发行站点可能追加一次性跟踪参数。只绑定已验证的固定地址，不保存参数。
    headers.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.eq_ignore_ascii_case("location") && v.trim().split('?').next() == Some(expected)
        })
    })
}

fn cursor_feed(url: &str) -> Option<&str> {
    let tail = url
        .strip_prefix("https://api2.cursor.sh/updates/api/update/darwin-arm64/cursor/")?
        .strip_suffix("/stable")?;
    let (release, commit) = tail.split_once('/')?;
    (release.split('.').count() == 3
        && release.split('.').all(|v| v.parse::<u32>().is_ok())
        && commit.len() == 40
        && commit.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(url)
}

const DOCKER_ROOT: &str = "https://desktop.docker.com/mac/main/arm64/";
const DOCKER_FEED: &str = "https://desktop.docker.com/mac/main/arm64/appcast.xml";
const DOCKER_NOTES: &str = "https://docs.docker.com/desktop/release-notes/";

fn docker_step(feed: &str, notes: &str, current: &str, target: &str) -> Option<(String, String)> {
    use std::cmp::Ordering::{Equal, Less};
    let item = feed.split_once("<item>")?.1.split_once("</item>")?.0;
    let attr = |name: &str| item.split_once(name)?.1.split('"').next();
    let offered = attr("sparkle:shortVersionString=\"")?;
    let order = compare(current, offered)?;
    let (version, build) =
        if order == Less && matches!(compare(offered, target), Some(Less | Equal)) {
            let build = attr("sparkle:version=\"")?;
            if attr("<enclosure url=\"")? != format!("{DOCKER_ROOT}{build}/Docker.dmg") {
                return None;
            }
            (offered, build)
        } else {
            let section = notes.split("<h2").skip(1).find_map(|part| {
                let (h, content) = part.split_once("</h2>")?;
                (h.split_once("</a>")?.0.rsplit('>').next()? == target).then_some(content)
            })?;
            let build = section
                .split_once(DOCKER_ROOT)?
                .1
                .split_once("/Docker.dmg")?
                .0;
            (target, build)
        };
    if build.is_empty()
        || build.len() > 12
        || !build.bytes().all(|x| x.is_ascii_digit())
        || compare(current, version) != Some(Less)
    {
        return None;
    }
    Some((version.to_owned(), build.to_owned()))
}

fn docker_asset(cx: &Context, current: &str, target: &str) -> Option<Asset> {
    let feed = cx.get(DOCKER_FEED)?;
    let notes = cx.get(DOCKER_NOTES)?;
    let (version, build) = docker_step(&feed, &notes, current, target)?;
    let prefix = format!("{DOCKER_ROOT}{build}/");
    let checks = cx.get(&format!("{prefix}checksums.txt"))?;
    let hash = checks.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let sum = fields.next()?;
        (fields.next()?.trim_start_matches('*') == "Docker.dmg" && fields.next().is_none())
            .then_some(sum)
    })?;
    let mut candidate = asset(
        format!("{prefix}Docker.dmg"),
        &prefix,
        "Docker.dmg",
        Some(hash),
    )?;
    candidate.step = (version != target).then_some(version);
    Some(candidate)
}

// 厂商的通用 DMG 与分批推送的 ZIP 是两种发行渠道。灰度期间仅交接公开 DMG，
// 后续仍须核对其实际版本、安装标识、团队签名和公证，不替用户推断灰度资格。
fn deepseek_asset(feed: &str, target: &str) -> Option<Asset> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let scalar = |key: &str| {
        let mut lines = feed.lines();
        let s = lines.find_map(|line| line.strip_prefix(key))?.trim();
        Some(if matches!(s, ">-" | "|-") {
            lines.next()?.trim()
        } else {
            s
        })
    };
    if scalar("version:")? != target {
        return None;
    }
    let pct = scalar("stagingPercentage:")
        .unwrap_or("100")
        .parse::<u8>()
        .ok()?;
    if pct > 100 {
        return None;
    }
    if pct < 100 {
        let prefix = "https://download.deepseek.com/desktop/";
        let mut candidate = asset(
            format!("{prefix}dsh-latest-macos-arm64.dmg"),
            prefix,
            ".dmg",
            None,
        )?;
        candidate.step = Some(target.to_owned());
        return Some(candidate);
    }
    let prefix = "https://download.deepseek.com/dsh-desk/bin/mac-arm64/stable/";
    let url = format!("{prefix}deepseek-harness-{target}-mac-arm64.zip");
    if scalar("path:")? != url {
        return None;
    }
    let sri = scalar("sha512:")?;
    if STANDARD.decode(sri).ok()?.len() != 64 {
        return None;
    }
    let mut candidate = asset(url, prefix, ".zip", None)?;
    candidate.sha512 = Some(sri.to_owned());
    Some(candidate)
}

pub(super) fn resolve(
    cx: &Context,
    app: &App,
    target: &str,
    source: &str,
    current: &str,
) -> Option<Asset> {
    if cx.stopped()
        || target.len() > 64
        || target.is_empty()
        || target.contains("..")
        || !target
            .bytes()
            .all(|b| b.is_ascii_digit() || b".-rc".contains(&b))
    {
        return None;
    }
    match app.id {
        "com.openai.codex" => {
            let prefix = "https://persistent.oaistatic.com/codex-app-prod/";
            let url = format!("{prefix}ChatGPT-darwin-arm64-{target}.zip");
            let manifest = cx.get("https://persistent.oaistatic.com/codex-app-prod/appcast.xml")?;
            if !manifest.contains(&format!("<enclosure url=\"{url}\"")) {
                return None;
            }
            asset(url, prefix, ".zip", None)
        }
        "com.anthropic.claudefordesktop" => {
            let d =
                cx.json("https://downloads.claude.ai/releases/darwin/universal/RELEASES.json")?;
            let row = d["releases"]
                .as_array()?
                .iter()
                .find(|x| x["version"] == target && x["updateTo"]["version"] == target)?;
            asset(
                row["updateTo"]["url"].as_str()?.into(),
                &format!("https://downloads.claude.ai/releases/darwin/universal/{target}/Claude-"),
                ".zip",
                None,
            )
        }
        "com.todesktop.230313mzl4w4u92" | "com.anysphere.sand" => {
            let (feed, prefix, suffix) = if app.id == "com.anysphere.sand" {
                (
                    "https://api2.cursor.sh/updates/api/update/darwin-arm64/sand/0.0.0/stable",
                    "https://downloads.cursor.com/grokbot/stable/darwin-arm64/",
                    ".zip",
                )
            } else {
                (
                    cursor_feed(source)?,
                    "https://downloads.cursor.com/production/",
                    "/darwin/arm64/Cursor-darwin-arm64.zip",
                )
            };
            let d = cx.json(feed)?;
            if d["name"] != target {
                return None;
            }
            asset(d["url"].as_str()?.into(), prefix, suffix, None)
        }
        "com.deepseek.dsh" => deepseek_asset(
            &cx.get("https://download.deepseek.com/dsh-desk/feeds/mac-arm64/stable-mac.yml")?,
            target,
        ),
        DOCKER => docker_asset(cx, current, target),
        EPIC => {
            let prefix = "https://epicgames-download1.akamaized.net/Builds/UnrealEngineLauncher/Installers/Mac/";
            let url = format!("{prefix}EpicInstaller-{target}.dmg");
            let headers=cx.head("https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncher.dmg")?;
            if !matches_location(&headers, &url) {
                return None;
            }
            asset(url, prefix, ".dmg", None)
        }
        "com.google.GeminiMacOS" => {
            let d = cx.json("https://formulae.brew.sh/api/cask/google-gemini.json")?;
            if d["token"] != "google-gemini" || d["version"] != target {
                return None;
            }
            asset(
                d["url"].as_str()?.into(),
                "https://dl.google.com/release2/",
                "/release/Gemini.dmg",
                None,
            )
        }
        "com.google.Chrome" => asset(
            "https://dl.google.com/chrome/mac/universal/stable/GGRO/googlechrome.dmg".into(),
            "https://dl.google.com/chrome/mac/universal/stable/",
            "googlechrome.dmg",
            None,
        ),
        "com.yetone.magpie" => {
            let filename = "magpie-darwin-arm64.zip";
            let prefix =
                format!("https://github.com/yetone/magpie-releases/releases/download/v{target}/");
            github(cx, "yetone/magpie-releases", target, filename).or_else(|| {
                let d = cx.json("https://formulae.brew.sh/api/cask/magpie.json")?;
                if d["token"] != "magpie"
                    || d["version"] != target
                    || d["url"] != format!("{prefix}{filename}")
                {
                    return None;
                }
                asset(
                    d["url"].as_str()?.into(),
                    &prefix,
                    filename,
                    Some(d["sha256"].as_str()?),
                )
            })
        }
        "com.voicestudio.desktop" => github(
            cx,
            "debpalash/VoiceStudio",
            target,
            &format!("VoiceStudio-{target}-mac-arm64.zip"),
        ),
        "so.stencil.tern" => {
            let d = cx.json("https://build.stencil.so/api/products/tern/builds")?;
            let build = d["builds"].as_array()?.iter().find(|x| {
                x["channel"] == "stable" && x["version"] == target && !x["published_at"].is_null()
            })?;
            let file = build["files"].as_array()?.iter().find(|x| {
                x["kind"] == "installer" && x["platform"] == "macos" && x["arch"] == "arm64"
            })?;
            asset(
                format!("https://build.stencil.so{}", file["url"].as_str()?),
                "https://build.stencil.so/d/tern/",
                &format!("/Tern-{target}-macos-arm64.dmg"),
                Some(file["sha256"].as_str()?),
            )
        }
        _ => None,
    }
}

pub(in super::super) use super::super::download::{download, download_with_fallback};

pub(super) fn verify_file(path: &Path, asset: &Asset) -> bool {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    if let Some(sha) = &asset.sha256
        && !digest_ok(path, sha)
    {
        return false;
    }
    if let Some(sha) = &asset.sha512 {
        let Ok(mut file) = fs::File::open(path) else {
            return false;
        };
        let mut digest = sha2::Sha512::new();
        return std::io::copy(&mut file, &mut digest).is_ok()
            && STANDARD.encode(digest.finalize()) == *sha;
    }
    true
}

pub(super) fn digest_ok(path: &Path, expected: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).is_ok() && hex::encode(digest.finalize()) == expected
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirection_may_add_tracking_but_not_change_origin_or_version() {
        let expected = "https://cdn.example/EpicInstaller-1.2.3.dmg";
        assert!(matches_location(
            &format!("Location: {expected}?a=1"),
            expected
        ));
        assert!(!matches_location(
            &format!("Location: https://other.invalid/?url={expected}"),
            expected
        ));
        assert!(!matches_location(
            "location: https://cdn.example/EpicInstaller-1.3.0.dmg",
            expected
        ));
    }
    #[test]
    fn build_specific_feed_cannot_be_redirected_by_metadata() {
        let url = format!(
            "https://api2.cursor.sh/updates/api/update/darwin-arm64/cursor/1.2.3/{}/stable",
            "c".repeat(40)
        );
        assert_eq!(cursor_feed(&url), Some(url.as_str()));
        assert!(cursor_feed(&url.replace("api2.cursor.sh", "vendor.invalid")).is_none());
        assert!(cursor_feed(&url.replace("1.2.3", "../local")).is_none());
        assert!(cursor_feed(&url.replace("stable", "nightly")).is_none());
    }
    #[test]
    fn only_expected_vendor_artifacts() {
        let root = "https://vendor.example/updates/";
        for bad in [
            "https://vendor.example/updates/../x.zip",
            "https://vendor.example.evil/updates/x.zip",
            "https://vendor.example/updates/x.zip?redir=x.zip",
            "https://vendor.example/updates/x.pkg",
        ] {
            assert!(asset(bad.into(), root, ".zip", None).is_none());
        }
        let good = "https://vendor.example/updates/1.0/x.zip";
        assert!(asset(good.into(), root, ".zip", Some("bad")).is_none());
        assert!(asset(good.into(), root, ".zip", Some(&"a".repeat(64))).is_some());
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;

    #[test]
    fn bridge_precedes_the_latest_without_downgrading() {
        let feed = r#"<item><enclosure url="https://desktop.docker.com/mac/main/arm64/10/Docker.dmg" sparkle:version="10" sparkle:shortVersionString="2.0"/></item>"#;
        let notes = r#"<h2><a>3.0</a></h2>https://desktop.docker.com/mac/main/arm64/20/Docker.dmg?campaign=abc"#;
        assert_eq!(
            docker_step(feed, notes, "1.9", "3.0"),
            Some(("2.0".into(), "10".into()))
        );
        assert_eq!(
            docker_step(feed, notes, "2.0", "3.0"),
            Some(("3.0".into(), "20".into()))
        );
        assert!(docker_step(feed, notes, "3.0", "3.0").is_none());
        assert!(
            docker_step(
                &feed.replace("desktop.docker.com", "vendor.invalid"),
                notes,
                "1.9",
                "3.0"
            )
            .is_none()
        );
        assert!(docker_step(feed, "", "2.0", "3.0").is_none());
    }

    #[test]
    fn phased_release_never_silently_installs_a_test_zip() {
        let base = "version: 1.0.0-rc.2\nstagingPercentage: 10\n";
        let public = deepseek_asset(base, "1.0.0-rc.2").unwrap();
        assert!(public.url.ends_with(".dmg") && public.step.is_some());
        assert!(deepseek_asset(base, "1.0.0-rc.3").is_none());
        assert!(deepseek_asset(&base.replace("10", "100"), "1.0.0-rc.2").is_none());
        let full = format!(
            "{}path: >-\n  https://download.deepseek.com/dsh-desk/bin/mac-arm64/stable/deepseek-harness-1.0.0-rc.2-mac-arm64.zip\nsha512: >-\n  {}==\n",
            base.replace("10", "100"),
            "A".repeat(86)
        );
        let zip = deepseek_asset(&full, "1.0.0-rc.2").unwrap();
        assert!(zip.url.ends_with(".zip") && zip.sha512.is_some() && zip.step.is_none());
        assert!(
            deepseek_asset(
                &full.replace("download.deepseek.com", "vendor.invalid"),
                "1.0.0-rc.2"
            )
            .is_none()
        );
    }

    #[test]
    #[ignore = "用官方版本源和保留的原始介质交叉验证，不写入应用程序目录"]
    fn live_docker_and_deepseek_routes() {
        let root = PathBuf::from(std::env::var_os("ORBIT_QA_UPGRADE").unwrap()).join("vendor");
        let cx = Context::new(&Arc::new(AtomicBool::new(false)));
        for (current, next) in [("4.76.0", "4.99.0"), ("4.99.0", "4.103.0")] {
            let candidate = docker_asset(&cx, current, "4.103.0").unwrap();
            assert_eq!(candidate.step.as_deref().unwrap_or("4.103.0"), next);
            assert!(verify_file(
                &root.join(format!("Docker-{next}.dmg")),
                &candidate
            ));
            println!("Docker {current} -> {next} verified {}", candidate.url);
        }
        let feed = cx
            .get("https://download.deepseek.com/dsh-desk/feeds/mac-arm64/stable-mac.yml")
            .unwrap();
        let version = feed
            .lines()
            .find_map(|l| l.strip_prefix("version: "))
            .unwrap()
            .trim();
        let asset = deepseek_asset(&feed, version).unwrap();
        println!("DeepSeek {} {}", version, asset.url);
    }
}
