//! GitHub 的稳定版重定向与发布页列出的分文件摘要。只接受同仓库、同标签的附件。
use super::*;

fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.contains("..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}
fn release_tag(headers: &str, repo: &str) -> Option<String> {
    let prefix = format!("https://github.com/{repo}/releases/tag/");
    headers.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.eq_ignore_ascii_case("location") {
            return None;
        }
        let tag = value.trim().strip_prefix(&prefix)?;
        component(tag).then(|| tag.to_owned())
    })
}
fn assets(repo: &str, tag: &str, html: &str) -> Vec<Value> {
    let prefix = format!("/{repo}/releases/download/{tag}/");
    let mut files = BTreeMap::new();
    for entry in html.split("<li ").skip(1) {
        let entry = entry.split("</li>").next().unwrap_or_default();
        let Some(path) = entry
            .split_once("href=\"")
            .and_then(|(_, s)| s.split('"').next())
        else {
            continue;
        };
        let Some(name) = path.strip_prefix(&prefix).filter(|s| component(s)) else {
            continue;
        };
        let marker = format!("aria-label=\"Copy to clipboard digest for {name}\"");
        let Some(tag) = entry
            .split("<clipboard-copy ")
            .skip(1)
            .filter_map(|s| s.split('>').next())
            .find(|s| s.contains(&marker))
        else {
            continue;
        };
        let Some(digest) = tag
            .split_once("value=\"sha256:")
            .and_then(|(_, s)| s.split('"').next())
        else {
            continue;
        };
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let file = json!({"name":name,"browser_download_url":format!("https://github.com{path}"),"digest":format!("sha256:{digest}")});
        if files.insert(name, file).is_some() {
            return vec![];
        }
    }
    files.into_values().collect()
}
pub(super) fn github(cx: &Context, url: &str) -> Option<Value> {
    let (repo, request) = url
        .strip_prefix("https://api.github.com/repos/")?
        .split_once("/releases/")?;
    let (owner, project) = repo.split_once('/')?;
    if !component(owner) || !component(project) {
        return None;
    }
    let latest = || {
        release_tag(
            &cx.head(&format!("https://github.com/{repo}/releases/latest"))?,
            repo,
        )
    };
    let tag = if request == "latest" {
        latest()?
    } else {
        let tag = request.strip_prefix("tags/")?;
        if !component(tag)
            || !matches!(
                repo,
                "openai/codex"
                    | "oven-sh/bun"
                    | "anomalyco/opencode"
                    | "yetone/magpie-releases"
                    | "debpalash/VoiceStudio"
            )
        {
            return None;
        }
        let version = tag
            .trim_start_matches("rust-")
            .trim_start_matches("bun-")
            .trim_start_matches('v');
        if version.split('.').count() != 3 || !version.split('.').all(|v| v.parse::<u32>().is_ok())
        {
            return None;
        }
        tag.to_owned()
    };
    let list = if matches!(
        repo,
        "Homebrew/brew"
            | "Hanhan758/talos-orbit"
            | "obsidianmd/obsidian-releases"
            | "FreeCAD/FreeCAD"
    ) {
        vec![]
    } else {
        let html = cx.get(&format!(
            "https://github.com/{repo}/releases/expanded_assets/{tag}"
        ))?;
        let files = assets(repo, &tag, &html);
        if files.is_empty() {
            return None;
        }
        files
    };
    Some(json!({"tag_name":tag,"assets":list,"draft":false,"prerelease":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_digest_for_the_expected_release_asset() {
        let html = format!(
            r#"<li class="x"><a href="/foo/bar/releases/download/v1/file.zip">FILE</a><clipboard-copy aria-label="Copy to clipboard digest for file.zip" value="sha256:{}"></clipboard-copy></li>"#,
            "a".repeat(64)
        );
        assert_eq!(assets("foo/bar", "v1", &html).len(), 1);
        assert!(assets("foo/bar", "v2", &html).is_empty());
        assert!(assets("foo/bar", "v1", &html.replace("for file", "for other")).is_empty());
        assert!(
            release_tag(
                "Location: https://github.com/foo/baz/releases/tag/v1",
                "foo/bar"
            )
            .is_none()
        );
    }
}
