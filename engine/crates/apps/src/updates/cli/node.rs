use super::*;

fn node_version(header: &str) -> Option<String> {
    let fields: Option<Vec<_>> = ["MAJOR", "MINOR", "PATCH"]
        .iter()
        .map(|field| {
            let key = format!("NODE_{field}_VERSION");
            header
                .lines()
                .find_map(|line| {
                    let mut words = line.split_whitespace();
                    (words.next()? == "#define" && words.next()? == key)
                        .then(|| words.next()?.parse::<u32>().ok())?
                })
                .map(|v| v.to_string())
        })
        .collect();
    Some(fields?.join("."))
}

fn latest_node(cx: &Context, current: &str) -> Option<String> {
    let releases = cx.json("https://nodejs.org/dist/index.json")?;
    let arch = if cfg!(target_arch = "aarch64") {
        "osx-arm64-tar"
    } else {
        "osx-x64-tar"
    };
    releases.as_array()?.iter().find_map(|release| {
        let version = release["version"].as_str()?.strip_prefix('v')?;
        (version.split('.').next() == current.split('.').next()
            && !version.contains('-')
            && release["files"].as_array()?.iter().any(|file| file == arch))
        .then(|| version.to_owned())
    })
}

// 支持全局 CLI 常用的 Node engines 写法，无法解析的范围交给用户核实。
fn compatible(node: &str, engines: &str) -> bool {
    use std::cmp::Ordering::*;
    engines.split("||").any(|set| {
        !set.trim().is_empty()
            && set.split_whitespace().all(|rule| {
                if rule == "*" {
                    return true;
                }
                let value = rule.trim_start_matches(['>', '<', '=', '^', '~']);
                let operator = &rule[..rule.len() - value.len()];
                let Some(order) = compare(node, value) else {
                    return false;
                };
                match operator {
                    ">" => order == Greater,
                    "<" => order == Less,
                    ">=" => order != Less,
                    "<=" => order != Greater,
                    "^" => order != Less && node.split('.').next() == value.split('.').next(),
                    "~" => order != Less && node.split('.').take(2).eq(value.split('.').take(2)),
                    "" | "=" => node
                        .split('.')
                        .take(value.split('.').count())
                        .eq(value.split('.')),
                    _ => false,
                }
            })
    })
}

// 只有显式支持的公开发行渠道可以联网。不能用任意全局包名拼 URL。
fn registry_command(pkg: &str) -> Option<&'static str> {
    Some(match pkg {
        "npm" => "npm",
        "corepack" => "corepack",
        "pnpm" => "pnpm",
        "yarn" => "yarn",
        "typescript" => "tsc",
        "@earendil-works/pi-coding-agent" => "pi",
        "@google/gemini-cli" => "gemini",
        "@open-dy/interest-card-cli" => "interest-card-cli",
        "@oh-my-pi/pi-coding-agent" => "omp",
        "@anthropic-ai/claude-code" => "claude",
        "@openai/codex" => "codex",
        "opencode-ai" | "@opencode/cli" => "opencode",
        _ => return None,
    })
}

fn package(cx: &Context, root: &str, path: &Path, node: &str, bun_deps: &Value) -> Option<Finding> {
    let data: Value = serde_json::from_str(&metadata(&path.join("package.json"))?).ok()?;
    let name = data["name"].as_str()?;
    let current = data["version"].as_str()?;
    let bun = root == "bun";
    if !valid_version(current) || data["bin"].is_null() || (bun && bun_deps.get(name).is_none()) {
        return None;
    }
    let label = if bun { "Bun 全局" } else { "npm" };
    let id = format!("js:{root}:{name}");
    if !cx.wants(&id) {
        return None;
    }
    let command = registry_command(name).filter(|cmd| {
        data["private"] != true
            && data["publishConfig"]["registry"]
                .as_str()
                .is_none_or(|s| s.trim_end_matches('/') == "https://registry.npmjs.org")
            && (data["bin"].get(cmd).is_some() || data["bin"].is_string())
    });
    let Some(command) = command else {
        return Some(
            Finding::new(&id, name, current, "", label)
                .status(Status::Unknown)
                .note("未确认公开发行渠道，包名未发送"),
        );
    };
    let url = format!(
        "https://registry.npmjs.org/{}/latest",
        name.replace('/', "%2f")
    );
    let release = cx.json(&url).unwrap_or_default();
    let version = release["version"]
        .as_str()
        .filter(|v| valid_version(v) && release["name"] == name)
        .unwrap_or_default();
    let display = if bun {
        format!("{command}（Bun 全局）")
    } else if name.starts_with('@') {
        format!("npm 包 {name}")
    } else {
        name.to_owned()
    };
    let f = Finding::new(&id, &display, current, version, label)
        .tool(command)
        .source(&url);
    if !bun
        && compare(current, version) == Some(std::cmp::Ordering::Less)
        && let Some(required) = release["engines"]["node"].as_str()
        && !compatible(node, required)
    {
        return Some(
            f.status(Status::Review)
                .note("未确认本机 Node.js 满足目标包的 engines 要求"),
        );
    }
    Some(f)
}

pub(super) fn scan(cx: &Context, home: &Path) -> Vec<Finding> {
    let mut out = Vec::new();
    let standalone = Path::new("/usr/local/bin/node").is_file()
        && !Path::new("/usr/local/bin/node").is_symlink();
    let node = if standalone {
        metadata(Path::new("/usr/local/include/node/node_version.h"))
            .and_then(|s| node_version(&s))
            .unwrap_or_default()
    } else {
        String::new()
    };
    if standalone && cx.wants("cli:node") {
        let latest = (!node.is_empty())
            .then(|| latest_node(cx, &node))
            .flatten()
            .unwrap_or_default();
        out.push(
            Finding::new("cli:node", "Node.js", &node, &latest, "CLI")
                .tool("node")
                .source("https://nodejs.org/dist/index.json")
                .note("同一主版本的 macOS 构建"),
        );
    }
    let bun = home.join(".bun/install/global");
    let manifest: Value = metadata(&bun.join("package.json"))
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut packages = Vec::new();
    for (key, dir) in [
        ("system", PathBuf::from("/usr/local/lib/node_modules")),
        ("local", home.join(".local/lib/node_modules")),
        ("brew", PathBuf::from("/opt/homebrew/lib/node_modules")),
        ("bun", bun.join("node_modules")),
    ] {
        for path in children(&dir) {
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('@'))
            {
                packages.extend(children(&path).map(|p| (key, p)));
            } else {
                packages.push((key, path));
            }
        }
    }
    out.extend(
        packages
            .par_iter()
            .filter_map(|(key, path)| package(cx, key, path, &node, &manifest["dependencies"]))
            .collect::<Vec<_>>(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_privacy_and_engines() {
        assert!(registry_command("@internal/my-cli").is_none());
        assert!(registry_command("@google/gemini-cli?private").is_none());
        assert!(compatible("24.15.0", "^22.22.2 || ^24.15.0 || >=26.0.0"));
        assert!(!compatible("24.14.9", "^22.22.2 || ^24.15.0 || >=26.0.0"));
        assert!(compatible("24.15.0", ">=22"));
        assert!(!compatible("19.0.0", ">=20"));
    }

    #[test]
    fn node_header_is_parsed_numerically() {
        let h = "#define NODE_MAJOR_VERSION 25\n#define NODE_MINOR_VERSION 1\n#define NODE_PATCH_VERSION 3\n";
        assert_eq!(node_version(h).as_deref(), Some("25.1.3"));
        assert_eq!(node_version("#define NODE_MAJOR_VERSION 25"), None);
    }
}
