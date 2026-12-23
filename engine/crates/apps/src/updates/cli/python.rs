use super::*;
use std::cmp::Ordering::{Equal, Greater, Less};
use std::collections::{BTreeMap, HashSet};

const UV_CATALOG: &str = "https://raw.githubusercontent.com/astral-sh/uv/main/crates/uv-python-managed/download-metadata.json";
// 在本机求公开索引与实际安装的交集，保护使用私有索引的项目名。
const PUBLIC_PROJECTS: &str =
    "https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json";

pub(super) fn scan(cx: &Context, home: &Path) -> Vec<Finding> {
    let root = home.join(".local/share/uv");
    let (mut python, packages) = rayon::join(
        || interpreters(cx, &root.join("python")),
        || distributions(cx, home, &root.join("tools")),
    );
    python.extend(packages);
    python
}

fn interpreters(cx: &Context, root: &Path) -> Vec<Finding> {
    if !cx.wants_prefix("uv-python:") {
        return Vec::new();
    }
    let suffix = format!("-macos-{}-none", std::env::consts::ARCH);
    let versions: Vec<_> = children(root)
        .filter_map(|path| {
            let version = path
                .file_name()?
                .to_str()?
                .strip_prefix("cpython-")?
                .strip_suffix(&suffix)?;
            let (series, patch) = version.rsplit_once('.')?;
            if series.split('.').count() != 2
                || !version.split('.').all(|x| x.parse::<u32>().is_ok())
            {
                return None;
            }
            // uv 会保留已有环境使用的旧补丁。存在有效的同分支入口时，仅检查其活动解释器。
            let active = root.join(format!("cpython-{series}{suffix}"));
            if active.is_symlink()
                && let Ok(real) = fs::canonicalize(&active)
                && real.parent() == Some(root)
                && real
                    .file_name()?
                    .to_str()?
                    .starts_with(&format!("cpython-{series}."))
                && real.join(format!("bin/python{series}")).is_file()
                && real != path
            {
                return None;
            }
            Some((series.to_owned(), format!("{series}.{patch}")))
        })
        .collect();
    if versions.is_empty() {
        return Vec::new();
    }
    let catalog = cx.json(UV_CATALOG).unwrap_or_default();
    versions
        .into_iter()
        .map(|(series, current)| {
            let latest = catalog
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, build)| {
                    if build["name"] != "cpython"
                        || build["os"] != "darwin"
                        || build["arch"]["family"] != std::env::consts::ARCH
                        || !build["variant"].is_null()
                        || build["prerelease"].as_str().is_some_and(|v| !v.is_empty())
                    {
                        return None;
                    }
                    let branch =
                        format!("{}.{}", build["major"].as_u64()?, build["minor"].as_u64()?);
                    (branch == series).then(|| build["patch"].as_u64())?
                })
                .max()
                .map(|patch| format!("{series}.{patch}"))
                .unwrap_or_default();
            Finding::new(
                &format!("uv-python:{current}"),
                &format!("Python {series}（uv）"),
                &current,
                &latest,
                "uv",
            )
            .tool("python3")
            .source(UV_CATALOG)
            .note("同一 Python 分支的 macOS 构建")
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Library,
    Tool,
    Wheel,
    Pin,
    Local,
}

struct Package {
    name: String,
    current: String,
    interpreter: String,
    environment: String,
    kind: Kind,
}

fn public_key(name: &str) -> Option<String> {
    if name.is_empty()
        || name.len() > 150
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    let parts: Vec<_> = name
        .split(['.', '_', '-'])
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("-").to_ascii_lowercase())
}

fn python_version(series: &str) -> String {
    for root in [
        format!("/opt/homebrew/opt/python@{series}/Frameworks/Python.framework"),
        format!("/usr/local/opt/python@{series}/Frameworks/Python.framework"),
        "/Library/Frameworks/Python.framework".to_owned(),
        "/Applications/Xcode.app/Contents/Developer/Library/Frameworks/Python3.framework"
            .to_owned(),
        "/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework".to_owned(),
    ] {
        let path = Path::new(&root).join(format!("Versions/{series}/Headers/patchlevel.h"));
        if let Some(text) = metadata(&path)
            && let Some(line) = text
                .lines()
                .find(|l| l.split_whitespace().nth(1) == Some("PY_VERSION"))
            && let Some(version) = line.split('"').nth(1).filter(|v| valid_version(v))
        {
            return version.to_owned();
        }
    }
    series.to_owned()
}

fn read_distribution(dir: &Path) -> Option<(String, String)> {
    if dir.extension()? != "dist-info" {
        return None;
    }
    let text = metadata(&dir.join("METADATA"))?;
    let field = |key: &str| {
        text.lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix(key))
            .map(str::trim)
    };
    let (name, version) = (field("Name: ")?, field("Version: ")?);
    public_key(name)?;
    valid_version(version).then(|| (name.to_owned(), version.to_owned()))
}

fn uv_tool(dir: &Path) -> Option<Package> {
    let name = public_key(dir.file_name()?.to_str()?)?;
    let receipt = metadata(&dir.join("uv-receipt.toml"))?;
    let requirements = receipt.split("entrypoints").next()?;
    let kind = if requirements.contains("editable =")
        || requirements.contains("directory =")
        || requirements.contains("git =")
        || requirements.contains("url =")
        || (receipt.contains("index =") && !receipt.contains("https://pypi.org/simple"))
    {
        Kind::Local
    } else if requirements.contains("path =") {
        if requirements.contains(".whl\"") {
            Kind::Wheel
        } else {
            Kind::Local
        }
    } else if requirements.contains("specifier =") {
        Kind::Pin
    } else {
        Kind::Tool
    };
    let interpreter = metadata(&dir.join("pyvenv.cfg"))?
        .lines()
        .find_map(|line| line.strip_prefix("version_info = "))?
        .trim()
        .to_owned();
    let (name, current) = children(&dir.join("lib"))
        .flat_map(|p| children(&p.join("site-packages")))
        .filter_map(|path| read_distribution(&path))
        .find(|(pkg, _)| public_key(pkg).as_deref() == Some(&name))?;
    Some(Package {
        name,
        current,
        interpreter,
        environment: "uv tool".into(),
        kind,
    })
}

fn inventory(home: &Path, tools: &Path) -> Vec<Package> {
    let mut packages: Vec<_> = children(tools).filter_map(|p| uv_tool(&p)).collect();
    for (prefix, scope) in [
        (home.join("Library/Python"), "用户"),
        (PathBuf::from("/opt/homebrew/lib"), "全局"),
        (PathBuf::from("/usr/local/lib"), "全局"),
    ] {
        for path in children(&prefix) {
            let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            let series = name.trim_start_matches("python");
            if !series.starts_with("3.") || series[2..].parse::<u32>().is_err() {
                continue;
            }
            let interpreter = python_version(series);
            let site = path.join(if scope == "用户" {
                "lib/python/site-packages"
            } else {
                "site-packages"
            });
            for dir in children(&site) {
                let Some((name, current)) = read_distribution(&dir) else {
                    continue;
                };
                // Homebrew 自带的 pip、wheel 使用指向 Cellar 的符号链接。
                if !metadata(&dir.join("INSTALLER"))
                    .is_some_and(|s| matches!(s.trim(), "pip" | "uv"))
                {
                    continue;
                }
                let local = dir.join("direct_url.json").exists() || current.contains('+');
                packages.push(Package {
                    name,
                    current,
                    interpreter: interpreter.clone(),
                    environment: format!("{scope} Python {series}"),
                    kind: if local { Kind::Local } else { Kind::Library },
                });
            }
        }
    }
    packages
}

fn supports(python: &str, spec: &str) -> bool {
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .all(|rule| {
            let raw = rule.trim_start_matches(['=', '<', '>', '!', '~']);
            let op = &rule[..rule.len() - raw.len()];
            let value = raw.trim();
            if let Some(prefix) = value.strip_suffix(".*") {
                let matches = python == prefix || python.starts_with(&format!("{prefix}."));
                return (op == "==" && matches) || (op == "!=" && !matches);
            }
            let Some(order) = compare(python, value) else {
                return false;
            };
            match op {
                "==" => order == Equal,
                "!=" => order != Equal,
                "<" => order == Less,
                ">" => order == Greater,
                "<=" => order != Greater,
                ">=" => order != Less,
                "~=" => {
                    order != Less
                        && value
                            .rsplit_once('.')
                            .is_some_and(|(prefix, _)| python.starts_with(&format!("{prefix}.")))
                }
                _ => false,
            }
        })
}

fn wheel_matches(filename: &str, python: &str, os: &str) -> bool {
    let Some(stem) = filename.strip_suffix(".whl") else {
        return false;
    };
    let mut parts = stem.rsplitn(4, '-');
    let (Some(platforms), Some(abi), Some(versions), Some(_)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let tag = python.split('.').take(2).collect::<String>();
    let platform_ok = platforms.split('.').any(|platform| {
        if platform == "any" {
            return true;
        }
        let Some(mac) = platform.strip_prefix("macosx_") else {
            return false;
        };
        let mut fields = mac.splitn(3, '_');
        let (Some(major), Some(minor), Some(arch)) = (fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        let cpu = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86_64"
        };
        (arch == cpu || arch == "universal2")
            && matches!(
                compare(os, &format!("{major}.{minor}")),
                Some(Greater | Equal)
            )
    });
    platform_ok
        && versions.split('.').any(|v| {
            let cp = format!("cp{tag}");
            if v == "py3" || v == format!("py{tag}") {
                return abi == "none";
            }
            if v == cp {
                return abi == cp || abi == "abi3" || abi == "none";
            }
            abi == "abi3"
                && v.strip_prefix("cp3")
                    .and_then(|x| x.parse::<u32>().ok())
                    .zip(tag.strip_prefix('3').and_then(|x| x.parse::<u32>().ok()))
                    .is_some_and(|(minimum, actual)| minimum <= actual)
        })
}

fn best_release<'a>(response: &'a Value, interpreter: &str, os: &str) -> Option<&'a str> {
    let mut best = None;
    for (version, files) in response["releases"].as_object()? {
        let stable = version
            .split_once(".post")
            .map_or(version.as_str(), |(s, _)| s);
        if !stable.split('.').all(|part| part.parse::<u64>().is_ok())
            || best.is_some_and(|v| compare(version, v) != Some(Greater))
        {
            continue;
        }
        if files.as_array().is_some_and(|files| {
            files.iter().any(|file| {
                file["yanked"] != true
                    && supports(
                        interpreter,
                        file["requires_python"].as_str().unwrap_or_default(),
                    )
                    && file["filename"]
                        .as_str()
                        .is_some_and(|f| wheel_matches(f, interpreter, os))
            })
        }) {
            best = Some(version.as_str());
        }
    }
    best
}

fn check(pkg: &Package, release: Option<&Value>, url: &str, os: &str) -> Finding {
    let id = format!("python:{}:{}", pkg.environment, pkg.name);
    let target = release
        .and_then(|r| {
            // 已安装的源码包可能没有 wheel。若发行方的最新稳定版与本机相同，不必回退。
            if r["info"]["version"] == pkg.current && r["info"]["yanked"] != true {
                Some(pkg.current.as_str())
            } else {
                best_release(r, &pkg.interpreter, os)
                    .filter(|v| compare(&pkg.current, v) != Some(Greater))
            }
        })
        .unwrap_or_default();
    let provider = if pkg.environment == "uv tool" {
        "uv tool"
    } else {
        "Python 库"
    };
    let mut f = Finding::new(&id, &pkg.name, &pkg.current, target, provider).note(&pkg.environment);
    if !url.is_empty() {
        f = f.source(url);
    }
    if pkg.kind == Kind::Local {
        return f.status(Status::Unknown).note(&format!(
            "{} · 本地或指定来源，未向公共索引发送包名",
            pkg.environment
        ));
    }
    if target.is_empty() {
        return f
            .status(Status::Unknown)
            .note(&format!("{} · 公开来源或兼容发行包未核实", pkg.environment));
    }
    if compare(&pkg.current, target) != Some(Less) {
        return f;
    }
    match pkg.kind {
        Kind::Library => f.status(Status::Library).note(&format!(
            "{} · 仅核对兼容发行包，未验证依赖联动",
            pkg.environment
        )),
        Kind::Wheel => f
            .status(Status::Review)
            .note("从本地 wheel 安装，仅对照 PyPI"),
        Kind::Pin => f
            .status(Status::Review)
            .note("uv tool 限定版本范围，仅对照 PyPI"),
        _ => f,
    }
}

fn distributions(cx: &Context, home: &Path, tools: &Path) -> Vec<Finding> {
    if !cx.wants_prefix("python:") {
        return Vec::new();
    }
    let mut groups: BTreeMap<String, Vec<Package>> = BTreeMap::new();
    for pkg in inventory(home, tools) {
        if let Some(key) = public_key(&pkg.name) {
            groups.entry(key).or_default().push(pkg);
        }
    }
    if groups.is_empty() {
        return Vec::new();
    }
    let data = cx.json(PUBLIC_PROJECTS).unwrap_or_default();
    let public: HashSet<String> = data["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| public_key(p["project"].as_str()?))
        .collect();
    groups
        .into_par_iter()
        .flat_map_iter(|(key, packages)| {
            let query = !cx.stopped()
                && public.contains(&key)
                && packages.iter().any(|p| p.kind != Kind::Local);
            let url = if query {
                format!("https://pypi.org/pypi/{key}/json")
            } else {
                String::new()
            };
            let release = query.then(|| cx.json(&url)).flatten().filter(|v| {
                v["info"]["name"].as_str().and_then(public_key).as_deref() == Some(&key)
            });
            packages
                .iter()
                .map(|p| {
                    if p.kind == Kind::Local {
                        check(p, None, "", &cx.os_version)
                    } else {
                        check(p, release.as_ref(), &url, &cx.os_version)
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_unsupported_yanked_and_prerelease_wheels() {
        let doc = json!({"releases": {
            "1.0": [{"filename":"pkg-1.0-py3-none-any.whl"}],
            "2.0": [{"filename":"pkg-2.0-cp38-abi3-macosx_11_0_universal2.whl","requires_python":">=3.8,!=3.10.*"}],
            "3.0": [{"filename":"pkg-3.0-py3-none-any.whl","requires_python":">=3.10"}],
            "3.1": [{"filename":"pkg-3.1-py3-none-any.whl","yanked":true}],
            "4.0rc1": [{"filename":"pkg-4.0rc1-py3-none-any.whl"}],
            "4.0": [{"filename":"pkg-4.0-cp39-cp39-manylinux_x86_64.whl"}],
            "5.0": [{"filename":"pkg-5.0-cp39-cp39-macosx_99_0_universal2.whl"}]
        }});
        assert_eq!(best_release(&doc, "3.9.1", "26.4"), Some("2.0"));
        assert_eq!(best_release(&doc, "3.11.4", "26.4"), Some("3.0"));
        assert!(!supports("3.10.1", ">=3.8,!=3.10.*"));
    }

    #[test]
    fn local_packages_never_become_executable_updates() {
        assert!(public_key("../secret").is_none());
        assert_eq!(public_key("f_o.O").as_deref(), Some("f-o-o"));
        let doc = json!({"releases":{"1.1":[{"filename":"a-1.1-py3-none-any.whl"}]}});
        for (kind, status) in [
            (Kind::Library, Status::Library),
            (Kind::Wheel, Status::Review),
            (Kind::Pin, Status::Review),
            (Kind::Local, Status::Unknown),
            (Kind::Tool, Status::Available),
        ] {
            let pkg = Package {
                name: "a".into(),
                current: "1.0".into(),
                interpreter: "3.11".into(),
                environment: "uv tool".into(),
                kind,
            };
            assert_eq!(check(&pkg, Some(&doc), "", "26").status, status);
        }
    }

    #[test]
    fn python_patch_exclusions_do_not_reject_a_supported_patch() {
        let doc = json!({"releases": {
            "1.0": [{"filename":"pkg-1.0-py3-none-any.whl"}],
            "2.0": [{"filename":"pkg-2.0-cp39-abi3-macosx_11_0_universal2.whl",
                     "requires_python":"!=3.9.0,!=3.9.1,>=3.9"}]
        }});
        assert_eq!(best_release(&doc, "3.9.6", "26.4"), Some("2.0"));
        assert_eq!(best_release(&doc, "3.9.1", "26.4"), Some("1.0"));
    }
}
