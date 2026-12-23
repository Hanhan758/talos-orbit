//! 只提取版本字段。服务端 URL、HTML 或下载器内容均不执行。
use super::*;

pub(super) fn version(raw: &str) -> Option<String> {
    let s = raw.trim().trim_start_matches('v');
    if !s.starts_with(|c: char| c.is_ascii_digit())
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        || !s.contains('.')
        || s.ends_with(['.', '-'])
    {
        return None;
    }
    compare(s, s).map(|_| s.to_owned())
}

pub(super) fn branch(raw: &str) -> Option<String> {
    let mut parts = raw.split('.');
    let major = parts.next()?.parse::<u16>().ok()?;
    let minor = parts.next()?.parse::<u16>().ok()?;
    Some(format!("{major}.{minor}"))
}

pub(super) fn latest(values: impl Iterator<Item = String>) -> Option<String> {
    values.max_by(|a, b| compare(a, b).unwrap_or(Ordering::Equal))
}

pub(super) fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    s.split_once(start)?.1.split_once(end).map(|(v, _)| v)
}

pub(super) fn redirected_version(headers: &str, start: &str, end: &str) -> Option<String> {
    headers.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.eq_ignore_ascii_case("location") {
            return None;
        }
        let path = value.trim().strip_prefix("https://")?.split('?').next()?;
        version(between(path.rsplit('/').next()?, start, end)?)
    })
}

pub(super) fn sparkle(s: &str) -> Option<String> {
    s.split("<item>").skip(1).find_map(|part| {
        let item = part.split_once("</item>")?.0;
        if between(
            item,
            "<sparkle:hardwareRequirements>",
            "</sparkle:hardwareRequirements>",
        )
        .is_some_and(|s| !s.contains("arm64"))
            || item.contains("<sparkle:channel>")
        {
            return None;
        }
        let short = between(
            item,
            "<sparkle:shortVersionString>",
            "</sparkle:shortVersionString>",
        )
        .or_else(|| between(item, "sparkle:shortVersionString=\"", "\""))?;
        version(short)
    })
}

pub(super) fn yaml_version(s: &str) -> Option<String> {
    s.lines().find_map(|line| {
        version(
            line.strip_prefix("version:")?
                .trim()
                .trim_matches(['\'', '"']),
        )
    })
}

pub(super) fn github_release(d: &Value) -> Option<String> {
    if d["draft"] == true || d["prerelease"] == true {
        return None;
    }
    version(d["tag_name"].as_str()?)
}

pub(super) fn chrome(d: &Value) -> Option<String> {
    // 版本历史里含灰度发布、甚至 0% 的记录，按当前主流推送比例选择。
    latest(d["releases"].as_array()?.iter().filter_map(|item| {
        if item["fraction"].as_f64()? < 0.5 || !item["serving"]["endTime"].is_null() {
            return None;
        }
        version(item["version"].as_str()?)
    }))
}

pub(super) fn tern(d: &Value) -> Option<String> {
    latest(d["builds"].as_array()?.iter().filter_map(|item| {
        if item["channel"] != "stable" || item["published_at"].is_null() {
            return None;
        }
        item["files"].as_array()?.iter().find(|f| {
            f["platform"] == "macos" && f["arch"] == "arm64" && f["kind"] == "installer"
        })?;
        version(item["version"].as_str()?)
    }))
}

pub(super) fn hotfix(d: &Value, series: &str) -> Option<String> {
    latest(d["topics"].as_array()?.iter().filter_map(|topic| {
        // 49 为 Epic 的 Announcements，过滤社区提问和跨分支同名公告。
        if topic["category_id"] != 49 {
            return None;
        }
        let v = version(topic["title"].as_str()?.strip_suffix(" Hotfix Released")?)?;
        (branch(&v)? == series).then_some(v)
    }))
}

pub(super) fn blender_release(s: &str, series: &str) -> Option<String> {
    latest(s.split("blender-").skip(1).filter_map(|part| {
        let v = version(part.split_once("-macos-arm64.dmg")?.0)?;
        (branch(&v)? == series).then_some(v)
    }))
}

pub(super) fn docker_release(s: &str) -> Option<String> {
    s.split("<h2").skip(1).find_map(|section| {
        let (heading, content) = section.split_once("</h2>")?;
        if !content.contains("desktop.docker.com/mac/main/arm64/") {
            return None;
        }
        version(heading.split_once("</a>")?.0.rsplit('>').next()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vendor_versions_are_not_build_numbers() {
        assert_eq!(sparkle("<item><sparkle:version>9988</sparkle:version><sparkle:shortVersionString>3.5</sparkle:shortVersionString></item>").as_deref(), Some("3.5"));
        assert_eq!(
            sparkle("<item><enclosure sparkle:shortVersionString=\"3.7.3\"/></item>").as_deref(),
            Some("3.7.3")
        );
        assert_eq!(
            yaml_version("version: '2.1.0-rc.2'\nfiles:").as_deref(),
            Some("2.1.0-rc.2")
        );
        assert_eq!(
            redirected_version(
                "Location: https://cdn.example/EpicInstaller-2.7.dmg?p=1\r\n",
                "EpicInstaller-",
                ".dmg"
            )
            .as_deref(),
            Some("2.7")
        );
        assert_eq!(
            redirected_version(
                "X-URL: https://cdn.example/EpicInstaller-2.7.dmg",
                "EpicInstaller-",
                ".dmg"
            ),
            None
        );
        assert_eq!(docker_release("<h2><a>9.0</a></h2>Windows<h2><a>3.0</a></h2>https://desktop.docker.com/mac/main/arm64/").as_deref(), Some("3.0"));
        assert!(version("1.0/other").is_none());
        assert!(branch("1./host").is_none());
    }

    #[test]
    fn ignore_rollouts_drafts_and_wrong_platform() {
        let d = json!({"releases":[{"version":"9.0","fraction":0.005},{"version":"8.1","fraction":0.99},{"version":"7.0","fraction":1}]});
        assert_eq!(chrome(&d).as_deref(), Some("8.1"));
        assert!(github_release(&json!({"tag_name":"v3.4","draft":true})).is_none());
        let f = json!({"platform":"macos","arch":"arm64","kind":"installer"});
        let builds = json!({"builds":[
            {"version":"3.0","published_at":"today","channel":"stable","files":[]},
            {"version":"2.0","published_at":"today","channel":"nightly","files":[f]},
            {"version":"1.5","published_at":"today","channel":"stable","files":[f]}]});
        assert_eq!(tern(&builds).as_deref(), Some("1.5"));
    }

    #[test]
    fn patches_stay_on_the_installed_branch() {
        let topics = json!({"topics":[
            {"title":"7.2.1 Hotfix Released","category_id":49},
            {"title":"7.1.1 Hotfix Released","category_id":49},
            {"title":"7.1.11 Hotfix Released","category_id":49},
            {"title":"7.1.12 Hotfix Released","category_id":19}]});
        assert_eq!(hotfix(&topics, "7.1").as_deref(), Some("7.1.11"));
        assert_eq!(blender_release("blender-5.1.4-macos-arm64.dmg blender-5.1.7-macos-x64.dmg blender-5.2.8-macos-arm64.dmg","5.1").as_deref(),Some("5.1.4"));
    }
}
