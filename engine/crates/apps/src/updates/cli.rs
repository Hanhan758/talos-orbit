//! 读取独立安装记录。部分 CLI 连 version 都会自更新，扫描器不运行它们。
use super::*;
use std::io::Read;

mod node;
mod python;

pub(super) fn scan(cx: &Context, home: &Path) -> Vec<Finding> {
    let (mut tools, (js, py)) = rayon::join(
        || standalone(cx, home),
        || rayon::join(|| node::scan(cx, home), || python::scan(cx, home)),
    );
    tools.extend(js);
    tools.extend(py);
    tools
}

fn children(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
}

fn metadata(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn valid_version(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_digit())
        && s.contains('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
}

const DY_RELEASE: &str = "false\0\0\0";
const AGY_BUILD: &str = "styletitledata-jpeg;webp;file:data:-----false";
const UNITY_PACKAGE: &str = "\"@unity/hub-cli\"";
const RECORD_LIMIT: usize = 8192;

// 旧安装器内嵌格式化的 package.json，新版仅保留紧凑的 name / version 字段。
// 限定为相邻的同一条产品记录，避免把其他库或内部测试版本误识别为 CLI。
fn unity_record(before: &str, after: &str) -> Option<String> {
    let key = before.trim_end().strip_suffix(':')?.trim_end();
    if !key.ends_with("\"name\"") {
        return None;
    }
    let version = after
        .trim_start()
        .strip_prefix(',')?
        .trim_start()
        .strip_prefix("\"version\"")?
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?
        .split_once('"')?
        .0;
    (valid_version(version) && compare(version, version).is_some()).then(|| version.to_owned())
}

fn version_after(text: &str, marker: &str) -> Option<String> {
    text.match_indices(marker).find_map(|(pos, _)| {
        let rest = &text[pos + marker.len()..];
        if marker == UNITY_PACKAGE {
            return unity_record(&text[..pos], &rest[..rest.floor_char_boundary(192)]);
        }
        let v = rest
            .split(|c: char| !c.is_ascii_alphanumeric() && !".+-_".contains(c))
            .next()?;
        if !valid_version(v) {
            return None;
        }
        // 两个 Go 程序的构建标签不是通用版本字符串。仅接受对应的发布记录，
        // 若链接器布局改变，退回“未核实”，不猜测二进制中碰巧出现的版本。
        if marker == DY_RELEASE || marker == AGY_BUILD {
            if v.split('.').count() != 3 || !v.split('.').all(|s| s.parse::<u32>().is_ok()) {
                return None;
            }
            let tail = &rest[v.len()..];
            if marker == DY_RELEASE {
                let record = &tail[..tail.floor_char_boundary(RECORD_LIMIT)];
                if !record.starts_with('\0')
                    || !record.contains("\0release\0go")
                    || !record
                        .contains("https://creator.douyin.com/doubridge/interact_bridge_cli\0")
                {
                    return None;
                }
            } else if !tail.starts_with("\n\0") {
                return None;
            }
        }
        Some(v.to_owned())
    })
}

// 仅在固定的可执行文件中查安装器写入的版本标记，不将整个二进制载入内存。
fn embedded(cx: &Context, path: &Path, marker: &str) -> Option<String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut file = fs::File::open(path).ok()?.take(512 * 1024 * 1024);
    let mut buf = vec![0u8; 256 * 1024];
    let mut carry = 0;
    while !cx.stopped() {
        let n = file.read(&mut buf[carry..]).ok()?;
        let end = carry + n;
        let value = String::from_utf8_lossy(&buf[..end]);
        if let Some(v) = version_after(&value, marker) {
            // 版本可能刚好跨越下一个读取块，保留完整的标记和版本再读一次。
            if n == 0 || !value.ends_with(&format!("{marker}{v}")) {
                return Some(v);
            }
        }
        if n == 0 {
            break;
        }
        carry = end.min(match marker {
            DY_RELEASE => marker.len() + 65 + RECORD_LIMIT,
            UNITY_PACKAGE => 256,
            _ => marker.len() + 67,
        });
        buf.copy_within(end - carry..end, 0);
    }
    None
}

fn rust_version(toml: &str) -> Option<String> {
    let package = toml.split_once("[pkg.rustc]")?.1.split('[').next()?;
    version_after(package, "version = \"")
}

enum Installed {
    Embedded(&'static str),
    Link,
    Rust,
}

enum Source {
    Json(&'static str),
    Text(&'static str),
    Rust,
    Plain,
}

fn target(cx: &Context, url: &str, source: Source) -> Option<String> {
    let v = match source {
        Source::Json(key) => cx.json(url)?.pointer(key)?.as_str()?.to_owned(),
        Source::Text(marker) => version_after(&cx.get(url)?, marker)?,
        Source::Rust => rust_version(&cx.get(url)?)?,
        Source::Plain => cx.get(url)?.trim().to_owned(),
    };
    valid_version(&v).then_some(v)
}

fn rust_manifest() -> String {
    format!(
        ".rustup/toolchains/stable-{}-apple-darwin/lib/rustlib/multirust-channel-manifest.toml",
        std::env::consts::ARCH
    )
}

fn definitions(rust: &str) -> [ToolSpec<'_>; 12] {
    use Installed::{Embedded, Link};
    use Source::{Json, Plain, Text};
    // CLI 的公开发布渠道固定。配置、缓存或本地命令输出不能指定请求地址。
    [
        (
            "bun",
            "Bun",
            ".bun/bin/bun",
            Embedded("github.com/oven-sh/bun/releases/download/bun-v"),
            "https://registry.npmjs.org/bun/latest",
            Json("/version"),
        ),
        (
            "rustup",
            "rustup",
            ".cargo/bin/rustup",
            Embedded("rustup/"),
            "https://static.rust-lang.org/rustup/release-stable.toml",
            Text("version = '"),
        ),
        (
            "rustc",
            "Rust stable（rustup）",
            rust,
            Installed::Rust,
            "https://static.rust-lang.org/dist/channel-rust-stable.toml",
            Source::Rust,
        ),
        (
            "codex",
            "Codex CLI",
            ".codex/packages/standalone/current",
            Link,
            "https://registry.npmjs.org/@openai%2fcodex/latest",
            Json("/version"),
        ),
        (
            "claude",
            "Claude Code",
            ".local/bin/claude",
            Link,
            "https://downloads.claude.ai/claude-code-releases/stable",
            Plain,
        ),
        (
            "kimi",
            "Kimi CLI",
            ".kimi-code/bin/kimi",
            Embedded("version: optionalBuildString(\""),
            "https://code.kimi.com/kimi-code/latest",
            Plain,
        ),
        (
            "opencode",
            "OpenCode",
            ".opencode/bin/opencode",
            Embedded("--user-agent=opencode/latest/"),
            "https://opencode.ai/update/api/latest/cli/npm",
            Json("/version"),
        ),
        (
            "unity",
            "Unity CLI",
            ".unity/bin/unity",
            Embedded(UNITY_PACKAGE),
            "https://public-cdn.cloud.unity3d.com/hub/prod/cli/latest.json",
            Json("/version"),
        ),
        (
            "herdr-core",
            "Herdr Core",
            ".local/bin/herdr-core",
            Embedded("Copy this hc ("),
            "https://releases.herdr.dev/core/latest.json",
            Json("/version"),
        ),
        (
            "douyin-interact-bridge-cli",
            "douyin-interact-bridge-cli",
            ".local/bin/douyin-interact-bridge-cli",
            Embedded(DY_RELEASE),
            "https://creator.douyin.com/doubridge/interact_bridge_cli/latest/manifest.json",
            Json("/version"),
        ),
        (
            "douyin-open-cli",
            "douyin-open-cli",
            ".local/bin/douyin-open-cli",
            Embedded("mod\tcode.byted.org/open/douyin-open-cli\tv"),
            "https://open.douyin.com/api/douyin/v1/cli/version/",
            Json("/data/latest_version"),
        ),
        (
            "agy",
            "Antigravity CLI",
            ".local/bin/agy",
            Embedded(AGY_BUILD),
            "https://raw.githubusercontent.com/google-antigravity/antigravity-cli/refs/heads/main/CHANGELOG.md",
            Text("\n## "),
        ),
    ]
}

pub(super) fn program_version(cx: &Context, home: &Path, tool: &str) -> Option<String> {
    let rust = rust_manifest();
    let (_, _, relative, method, _, _) = definitions(&rust).into_iter().find(|s| s.0 == tool)?;
    local_version(cx, &home.join(relative), method)
}

/// 对暂存的单文件程序使用与本机扫描相同的静态版本规则，绝不启动候选文件。
pub(super) fn embedded_program_version(cx: &Context, path: &Path, tool: &str) -> Option<String> {
    let rust = rust_manifest();
    let (_, _, _, Installed::Embedded(marker), _, _) =
        definitions(&rust).into_iter().find(|s| s.0 == tool)?
    else {
        return None;
    };
    embedded(cx, path, marker)
}

fn standalone(cx: &Context, home: &Path) -> Vec<Finding> {
    definitions(&rust_manifest())
        .into_par_iter()
        .filter_map(|spec| inspect(cx, home, spec))
        .collect()
}

type ToolSpec<'a> = (&'a str, &'a str, &'a str, Installed, &'a str, Source);

fn local_version(cx: &Context, path: &Path, method: Installed) -> Option<String> {
    use Installed::{Embedded, Link};
    match method {
        Embedded(marker) => embedded(cx, path, marker),
        Link => fs::read_link(path).ok().and_then(|dest| {
            let file = dest.file_name()?.to_str()?;
            let v = file.split("-aarch64-").next()?.split("-x86_64-").next()?;
            valid_version(v).then(|| v.to_owned())
        }),
        Installed::Rust => metadata(path).and_then(|data| rust_version(&data)),
    }
}

fn inspect(cx: &Context, home: &Path, spec: ToolSpec<'_>) -> Option<Finding> {
    let (tool, name, relative, method, url, source) = spec;
    let path = home.join(relative);
    if !path.exists() || !cx.wants(&format!("cli:{tool}")) {
        return None;
    }
    let installed = local_version(cx, &path, method);
    let current = installed.as_deref().unwrap_or_default();
    let latest = target(cx, url, source).unwrap_or_default();
    let f = Finding::new(&format!("cli:{tool}"), name, current, &latest, "CLI")
        .tool(tool)
        .source(url);
    Some(if current.is_empty() {
        f.status(Status::Unknown)
            .note("无法从安装记录中读取版本，未启动该程序")
    } else if tool == "claude" {
        f.note("按 stable 通道比较")
    } else {
        f
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_reads_the_product_record_across_layouts() {
        for (text, expected) in [
            (
                "{\"name\": \"@unity/hub-cli\",\n  \"version\": \"1.0.0-beta.5\",",
                "1.0.0-beta.5",
            ),
            (
                "\0\"name\": \"@unity/hub-cli\", \"version\": \"1.4.0\"OTHER",
                "1.4.0",
            ),
            (
                "\"name\" :\"@unity/hub-cli\",\r\n\"version\":\"2.3.4\"",
                "2.3.4",
            ),
        ] {
            assert_eq!(
                version_after(text, UNITY_PACKAGE).as_deref(),
                Some(expected)
            );
        }
        for text in [
            "UNITY_CLI_INTERNAL_TEST_VERSION3.4.5",
            "\"other\":\"@unity/hub-cli\",\"version\":\"2.3.4\"",
            "\"name\":\"@unity/hub-cli\",\"id\":\"other\",\"version\":\"2.3.4\"",
            "\"name\":\"@unity/hub-cli\",\"version\":\"2.3.",
        ] {
            assert!(version_after(text, UNITY_PACKAGE).is_none());
        }
    }

    #[test]
    fn native_kimi_uses_the_standalone_channel() {
        let (_, _, path, _, source, _) =
            definitions("").into_iter().find(|d| d.0 == "kimi").unwrap();
        assert_eq!(path, ".kimi-code/bin/kimi");
        assert_eq!(source, "https://code.kimi.com/kimi-code/latest");
    }

    #[test]
    fn toolchain_version_is_not_the_cargo_version() {
        let text = "[pkg.cargo]\nversion = \"1.9.1\"\n[pkg.rustc]\nversion = \"1.10.2 (build)\"";
        assert_eq!(rust_version(text).as_deref(), Some("1.10.2"));
        assert_eq!(
            rust_version("[pkg.rustc]\n[pkg.rustdoc]\nversion = \"1.1\""),
            None
        );
    }

    #[test]
    fn versions_are_bound_to_the_installed_product() {
        let text = "v8.1.2 --user-agent=opencode/latest/2.4.1/cli --flag";
        assert_eq!(
            version_after(text, "--user-agent=opencode/latest/").as_deref(),
            Some("2.4.1")
        );
        assert_eq!(version_after("false\0\0\0test", "false\0\0\0"), None);
        assert!(!valid_version("2.3.4\nhttps://localhost"));
    }

    #[test]
    fn unrelated_go_strings_do_not_become_release_versions() {
        let lookalike = format!("{DY_RELEASE}1.4.7\0");
        assert_eq!(version_after(&lookalike, DY_RELEASE), None);
        let actual = format!(
            "{lookalike}\0release\0go1.26\0https://creator.douyin.com/doubridge/interact_bridge_cli\0"
        );
        assert_eq!(version_after(&actual, DY_RELEASE).as_deref(), Some("1.4.7"));
        assert_eq!(version_after("-----false3.2.1\n\0", AGY_BUILD), None);
        assert_eq!(
            version_after(&format!("{AGY_BUILD}1.2.3\n\0"), AGY_BUILD).as_deref(),
            Some("1.2.3")
        );
    }

    #[test]
    fn cancellation_preserves_discovered_programs_as_unknown() {
        let cx = Context::new(&Arc::new(AtomicBool::new(true)));
        let home = Path::new(env!("CARGO_MANIFEST_DIR"));
        let row = inspect(
            &cx,
            home,
            (
                "example",
                "Example",
                "Cargo.toml",
                Installed::Embedded("version"),
                "https://example.org/",
                Source::Plain,
            ),
        )
        .unwrap();
        assert_eq!(row.status, Status::Unknown);
        assert!(row.target.is_empty());
    }
}
