//! 磁盘地图、清理、构建、残留和卸载共用的保护规则。仅访问元数据，不跟随目录内链接。
use crate::fs_guard::canonical_no_symlink;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use talos_protocol::PlanItem;

const CUSTOM: &str = "目标属于或包含用户保护目录。";
const UNREADABLE: &str = "无法完整核实目录内容，已保护。";
const CHILD: &str = "内部含受保护的文件或目录，不能整体清理。";
const ROOT: &str = "系统或用户核心目录受保护。";
const ASSET: &str = "AI 会话、模型、配置或凭据受保护。";
const DATA: &str = "数据库、备份或交付资产受保护。";
const SOURCE: &str = "源码与项目资料受保护。";

pub fn current_home() -> PathBuf {
    [
        "TALOS_ORBIT_HOME_OVERRIDE",
        "TALOS_CARE_HOME_OVERRIDE",
        "HOME",
    ]
    .iter()
    .find_map(std::env::var_os)
    .map(PathBuf::from)
    .unwrap_or_else(|| PathBuf::from("/"))
}

fn lower(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// 保护父子两个方向，使用组件边界，避免误伤同名开头的相邻目录。
pub fn custom_matches(path: &Path, custom: &[String]) -> bool {
    if custom.is_empty() {
        return false;
    }
    let plain = lower(path);
    let canonical = fs::canonicalize(path).ok().map(|p| lower(&p));
    custom.iter().any(|raw| {
        let p = Path::new(raw.trim());
        if !p.is_absolute() {
            return false;
        }
        let matches =
            |p: &Path| overlaps(&plain, p) || canonical.as_ref().is_some_and(|c| overlaps(c, p));
        matches(&lower(p)) || fs::canonicalize(p).is_ok_and(|c| matches(&lower(&c)))
    })
}

fn entry_reason(path: &Path) -> Option<&'static str> {
    if path.file_name().is_some_and(no_scan_name) {
        return Some("私密目录不参与扫描或清理。");
    }
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let n = name.as_str();
    let parent_is = |want: &str| {
        path.parent()
            .and_then(Path::file_name)
            .is_some_and(|s| s.eq_ignore_ascii_case(want))
    };
    let in_cli_tmp = {
        let mut saw_tmp = false;
        path.ancestors().skip(1).any(|a| {
            let Some(an) = a.file_name().and_then(|s| s.to_str()) else {
                return false;
            };
            if an.eq_ignore_ascii_case("tmp") {
                saw_tmp = true;
                false
            } else {
                saw_tmp && (an.eq_ignore_ascii_case(".gemini") || an.eq_ignore_ascii_case(".qwen"))
            }
        })
    };
    if in_cli_tmp
        && (matches!(n, "logs.json" | "chats")
            || (n.starts_with("checkpoint-") && n.ends_with(".json")))
    {
        return Some(ASSET);
    }
    if matches!(
        n,
        "noos"
            | "sanctum"
            | "memory"
            | "brain"
            | "conversations"
            | "transcripts"
            | "skills"
            | "rules"
            | "mcp"
            | "keychains"
            | ".ssh"
            | ".gnupg"
            | ".aws"
            | ".kube"
            | ".codex"
            | ".claude"
            | ".cursor"
            | ".grok"
            | ".agents"
            | ".talos-private"
            | "com.apple.tcc"
            | "com.apple.bird"
            | "cloudkit"
            | "auth.json"
            | "id_rsa"
            | "id_ed25519"
            | ".env"
            | ".npmrc"
            | ".netrc"
            | "account.json"
            | "credentials"
            | "agentstores"
            | "sessions"
            | "archived_sessions"
    ) || n.contains("confidential")
        || n.starts_with("sanctum.")
        || n.starts_with(".env.")
        || n.ends_with(".jsonl.zst")
        || n.ends_with(".jsonl.gz")
        || n.ends_with(".jsonl")
        || n.contains("settings.json")
        || n.contains("credentials")
        || n.contains("token")
        || (n == "models"
            && [".ollama", "ollama", ".lmstudio", "lm-studio"]
                .iter()
                .any(|p| parent_is(p)))
        || (n == "hub" && parent_is("huggingface"))
        || (matches!(
            n,
            "user" | "snapshots" | "molten" | "workspacestorage" | "globalstorage"
        ) && (parent_is("cursor") || parent_is("grok build")))
        || (matches!(n, "cursor" | "grok build" | "talos orbit")
            && parent_is("application support"))
    {
        return Some(ASSET);
    }
    if matches!(
        n,
        "obsidian"
            | "obsidian-archives"
            | ".obsidian"
            | "超级大脑"
            | "外脑玩家"
            | "talosbrain"
            | "indexeddb"
            | "leveldb"
            | "unified-data"
            | "备份"
            | "backups"
            | "backup"
            | "dream-quarantine"
            | "task-backups"
            | "部署资产"
            | "交付资产"
            | "交付物"
            | "发布包"
            | "deliverables"
            | "delivery"
            | "releases"
            | "03-archive-sources"
            | "application archives"
            | "交付"
            | "deployment-assets"
            | "archive-sources"
            | "release-assets"
            | "artifactdb"
            | "sourceassetdb"
            | "catalog.db"
            | "keychain"
            | "login data"
            | "cookies"
            | "history"
    ) || n.starts_with("talos-asset-")
        || n.starts_with("talos-dep-")
        || n.starts_with("unified-data-restore")
        || n.ends_with(".leveldb")
        || n.ends_with(".indexeddb.blob")
        || n.split('.').skip(1).any(|e| {
            matches!(
                e.split('-').next(),
                Some("db" | "db3" | "sqlite" | "sqlite3" | "duckdb" | "mdb" | "lmdb" | "realm")
            )
        })
    {
        return Some(DATA);
    }
    if matches!(
        n,
        ".git"
            | ".svn"
            | ".hg"
            | "cargo.toml"
            | "cargo.lock"
            | "pyproject.toml"
            | "package.json"
            | "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "makefile"
            | "dockerfile"
            | "go.mod"
            | "go.sum"
            | "cmakelists.txt"
            | "agents.md"
            | "claude.md"
    ) {
        return Some(SOURCE);
    }
    match n.rsplit_once('.').map(|(_, ext)| ext)? {
        "gguf" | "safetensors" | "ckpt" | "pt" | "pth" | "onnx" | "env" | "pem" | "key" | "p12"
        | "p8" | "pfx" | "keychain-db" | "kdbx" => Some(ASSET),
        "ontos" | "sql" | "ldb" | "dbm" | "rdb" | "db2" | "sqlite2" | "sqlite4" | "sqlitedb"
        | "db-wal" | "wal" | "shm" | "sqlite-wal" | "bak" | "backup" | "xcarchive" | "ipa"
        | "pkg" | "dmg" | "app" | "bundle" | "aea" => Some(DATA),
        "py" | "pyi" | "rs" | "swift" | "go" | "c" | "cpp" | "cc" | "m" | "mm" | "h" | "hpp"
        | "java" | "kt" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "rb" | "cs" | "vue"
        | "svelte" | "dart" | "php" | "scala" | "lua" | "r" | "sh" | "zsh" | "bash"
        | "xcworkspace" | "xcodeproj" | "ps1" | "sol" | "ipynb" | "zig" | "ex" | "exs" => {
            Some(SOURCE)
        }
        _ => None,
    }
}

/// 用于已经在进行的目录遍历。先对遍历根调用 reason，再检查每个下级条目。
/// 这些根目录不仅禁止清理，也不进入或返回其路径。普通只读保护项仍能统计容量。
pub fn no_scan_name(name: &std::ffi::OsStr) -> bool {
    let s = name.to_string_lossy().to_lowercase();
    matches!(
        s.as_str(),
        ".ssh"
            | ".aws"
            | ".gnupg"
            | "keychains"
            | ".talos-private"
            | "customers"
            | "sanctum"
            | "mail"
            | "messages"
            | "cloudstorage"
            | "mobile documents"
            | "credentials"
            | "secrets"
            | "private-vault"
            | "个人档案"
            | "客户"
    ) || s.contains("confidential")
        || s.contains("sanctum.ontos")
        || s.starts_with("sanctum.")
}
pub fn no_scan(path: &Path) -> bool {
    path.components().any(|c| no_scan_name(c.as_os_str()))
}
pub fn is_protected_entry(path: &Path) -> bool {
    entry_reason(path).is_some()
}

fn builtin(path: &Path, home: &Path, app_bundle: bool) -> Option<&'static str> {
    let p = lower(path);
    let h = lower(home);
    if h.starts_with(&p)
        || matches!(
            p.to_str(),
            Some(
                "/" | "/users"
                    | "/applications"
                    | "/library"
                    | "/volumes"
                    | "/private"
                    | "/usr"
                    | "/opt"
                    | "/tmp"
                    | "/var"
                    | "/private/var"
                    | "/private/tmp"
            )
        )
        || p.starts_with("/system")
        || p.starts_with("/bin")
        || p.starts_with("/sbin")
        || p.starts_with("/usr/bin")
        || p.starts_with("/usr/sbin")
        || p.starts_with("/usr/local")
        || p.starts_with("/opt/homebrew")
        || p.starts_with("/private/etc")
        || p.starts_with("/etc")
        || p.strip_prefix(&h).is_ok_and(|r| {
            matches!(
                r.to_str(),
                Some(
                    "desktop"
                        | "documents"
                        | "downloads"
                        | "movies"
                        | "music"
                        | "pictures"
                        | "library"
                        | "applications"
                        | "public"
                        | "library/application support"
                        | "library/caches"
                        | "library/logs"
                        | "library/containers"
                        | "library/group containers"
                        | ".trash"
                )
            )
        })
    {
        return Some(ROOT);
    }
    for anc in p.ancestors() {
        let Some(name) = anc.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let tail = p.strip_prefix(anc).ok()?;
        if app_bundle && anc == p && name.ends_with(".app") {
            continue;
        }
        if (name == ".codex" && tail.starts_with("log"))
            || (name == ".claude" && tail.starts_with("debug"))
            || (matches!(name, "cursor" | "grok build")
                && ["cache", "cacheddata", "logs", "code cache", "gpucache"]
                    .iter()
                    .any(|s| tail.starts_with(s)))
        {
            continue;
        }
        if let Some(msg) = entry_reason(anc) {
            return Some(msg);
        }
    }
    None
}

pub fn builtin_matches(path: &Path, home: &Path) -> bool {
    builtin(path, home, false).is_some()
}

pub fn reason(path: &Path, home: &Path, custom: &[String]) -> Option<String> {
    path_reason(path, home, custom, false)
}

fn path_reason(path: &Path, home: &Path, custom: &[String], app: bool) -> Option<String> {
    if custom_matches(path, custom) {
        return Some(CUSTOM.into());
    }
    if let Some(msg) = builtin(path, home, app) {
        return Some(msg.into());
    }
    let Some(s) = path.to_str() else {
        return Some(UNREADABLE.into());
    };
    if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Some(UNREADABLE.into());
    }
    let Ok(canon) = canonical_no_symlink(s) else {
        return Some(UNREADABLE.into());
    };
    if canon != path {
        let real_home = fs::canonicalize(home).unwrap_or_else(|_| home.to_owned());
        if let Some(msg) = builtin(&canon, &real_home, app) {
            return Some(msg.into());
        }
    }
    None
}

pub fn tree_reason(
    path: &Path,
    home: &Path,
    custom: &[String],
    cancel: &AtomicBool,
) -> Option<String> {
    inspect_tree(path, home, custom, cancel, false, |_, _| {})
}

/// 显式卸载时允许移走已注册的 .app 本体及其捆绑代码，用户数据目录按普通清理检查。
pub fn uninstall_reason(
    path: &Path,
    home: &Path,
    custom: &[String],
    app_bundle: bool,
) -> Option<String> {
    inspect_tree(
        path,
        home,
        custom,
        &AtomicBool::new(false),
        app_bundle,
        |_, _| {},
    )
}

/// 仅扫描当前候选，在同一遍目录枚举中完成保护判断和独占空间统计。
pub fn cleanable_bytes(
    path: &Path,
    home: &Path,
    custom: &[String],
    cancel: &AtomicBool,
) -> Result<u64, String> {
    let mut bytes = 0u64;
    let denied = inspect_tree(path, home, custom, cancel, false, |p, m| {
        let size =
            crate::space::exclusive_bytes(p, m).unwrap_or_else(|| m.blocks().saturating_mul(512));
        bytes = bytes.saturating_add(size);
    });
    match denied {
        Some(message) => Err(message),
        None => Ok(bytes),
    }
}

fn is_hard_credential_or_db_or_private(entry: &Path) -> bool {
    if entry.file_name().is_some_and(no_scan_name) {
        return true;
    }
    let Some(name) = entry.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
        return false;
    };
    let n = name.as_str();
    if matches!(
        n,
        ".env"
            | "auth.json"
            | "account.json"
            | "id_rsa"
            | "id_ed25519"
            | ".npmrc"
            | ".netrc"
            | "credentials"
            | "keychain"
            | "keychains"
    ) || n.starts_with(".env.")
        || n.starts_with("sanctum.")
        || n.contains("confidential")
    {
        return true;
    }
    if n.split('.').skip(1).any(|e| {
        matches!(
            e.split('-').next(),
            Some("db" | "db3" | "sqlite" | "sqlite3" | "duckdb" | "mdb" | "lmdb" | "realm")
        )
    }) {
        return true;
    }
    matches!(
        n.rsplit_once('.').map(|(_, e)| e),
        Some(
            "env"
                | "p12"
                | "p8"
                | "pfx"
                | "keychain-db"
                | "kdbx"
                | "ontos"
                | "sqlitedb"
                | "db-wal"
                | "sqlite-wal"
        )
    )
}

fn cache_scope_exemption(root: &Path, home: &Path, entry: &Path, msg: &str, is_dir: bool) -> bool {
    let root_l = lower(root);
    let home_l = lower(home);
    let Ok(rel) = root_l.strip_prefix(&home_l) else {
        return false;
    };
    let rel_str = rel.to_string_lossy();
    let name = entry
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    // 1. macOS Library/Caches/<app>/ 下的标准 NSURLCache HTTP 响应缓存文件（仅精确匹配三文件名）
    if rel_str.starts_with("library/caches/")
        && msg == DATA
        && matches!(name.as_str(), "cache.db" | "cache.db-wal" | "cache.db-shm")
    {
        return true;
    }

    let in_uv_cache = rel_str == ".cache/uv"
        || rel_str.starts_with(".cache/uv/")
        || rel_str == "library/caches/uv"
        || rel_str.starts_with("library/caches/uv/");

    // uv archive-v0 解压的第三方 Python 包（如 google-genai、jedi/django-stubs、docker stubs）
    // 可能包含名为 `credentials/`、`mail/`、`messages/`、`customers/`、`secrets/` 的源码模块目录；
    // 仅放行这类目录本身以便继续逐项核查其内部文件，严禁放行同名文件或目录内任何凭据/数据库。
    if in_uv_cache
        && is_dir
        && matches!(
            name.as_str(),
            "credentials" | "mail" | "messages" | "customers" | "secrets"
        )
        && entry
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("archive-v0"))
    {
        return true;
    }

    if is_hard_credential_or_db_or_private(entry) {
        return false;
    }

    // 2. Homebrew 缓存根目录：放行包管理器下载缓存中的 .dmg/.pkg/.rb/bottle 文件，严守数据库与凭据红线
    if rel_str == "library/caches/homebrew" || rel_str.starts_with("library/caches/homebrew/") {
        return !matches!(
            name.rsplit_once('.').map(|(_, e)| e),
            Some("pem" | "key")
        );
    }

    // 3. uv 包管理器缓存根目录：放行第三方 wheel/sdist 解压缓存中的源码、.pth、包内 CA/测试文件，
    //    但严格拦截数据库（如 build.db）与用户凭据（.env / auth.json / id_rsa 等）。
    in_uv_cache
}

fn inspect_tree(
    path: &Path,
    home: &Path,
    custom: &[String],
    cancel: &AtomicBool,
    app: bool,
    mut visit: impl FnMut(&Path, &fs::Metadata),
) -> Option<String> {
    if let Some(why) = path_reason(path, home, custom, app) {
        return Some(why);
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Some(UNREADABLE.into());
    };
    if !meta.is_dir() {
        return if meta.is_file() {
            visit(path, &meta);
            None
        } else {
            Some(UNREADABLE.into())
        };
    }
    let dev = meta.dev();
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(dir) else {
            return Some(UNREADABLE.into());
        };
        for child in rd {
            if cancel.load(Ordering::Relaxed) {
                return Some("已取消检查。".into());
            }
            let Ok(e) = child else {
                return Some(UNREADABLE.into());
            };
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                return Some(UNREADABLE.into());
            };
            if m.dev() != dev {
                return Some(UNREADABLE.into());
            }
            if let Some(msg) = entry_reason(&p) {
                let packaged = app
                    && (msg == SOURCE
                        || matches!(
                            p.extension().and_then(|s| s.to_str()),
                            Some("app" | "bundle")
                        ));
                if !packaged && !cache_scope_exemption(path, home, &p, msg, m.is_dir()) {
                    return Some(CHILD.into());
                }
            }
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                visit(&p, &m);
            } else if !m.is_symlink() {
                return Some(UNREADABLE.into());
            }
        }
    }
    None
}

pub fn protect_items(items: &mut [PlanItem], home: &Path, custom: &[String], cancel: &AtomicBool) {
    for item in items.iter_mut().filter(|i| !i.protected) {
        let Some(p) = item.path.as_deref() else {
            continue;
        };
        if let Some(msg) = tree_reason(Path::new(p), home, custom, cancel) {
            item.protected = true;
            item.selected_by_default = false;
            item.reason = Some(msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn protects_core_roots_assets_and_sensitive_extensions() {
        let home = Path::new("/sandbox/example-home");
        for name in [
            "",
            "Desktop",
            "Library",
            "Documents",
            "Downloads",
            ".Codex/sessions/record",
            ".claude/projects/p",
            "Library/Application Support/Cursor/snapshots/pack",
            "Library/Application Support/Cursor/User",
            "other/model.gguf",
            "other/env/.ENV.local",
            "data/store.sqlite3-shm",
            "cache/build.db",
            "cache/data.db-wal",
            "db.SQLITE",
            "other/session.jsonl.zst",
            "cache/repos/src/lib.rs",
            "work/helper.app/Contents",
            "documents/部署资产/x/clip.mp4",
            "private/keys/private.pem",
            ".local/share/noos/world.ontos",
            "Documents/obsidian/TalosBrain/index.bin",
        ] {
            assert!(builtin_matches(&home.join(name), home), "missed {name}");
        }
        for name in [
            "Documents/Rust/target",
            "Library/Application Support/Cursor/Cache",
            ".claude/debug/test.log",
            ".codex/log/example.log",
        ] {
            assert!(
                !builtin_matches(&home.join(name), home),
                "overprotected {name}"
            );
        }
        for abs in [
            "/usr/local/bin/node",
            "/usr/local/lib/foo",
            "/opt/homebrew/Cellar/git",
            "/opt/homebrew/bin/brew",
        ] {
            assert!(builtin_matches(Path::new(abs), home), "missed {abs}");
        }
        for abs in ["/usr/localfoo/bar", "/opt/homebrew-other/bin"] {
            assert!(
                !builtin_matches(Path::new(abs), home),
                "overprotected {abs}"
            );
        }
        for name in [
            ".gemini/tmp/proj/logs.json",
            ".gemini/tmp/proj/checkpoint-demo.json",
            ".gemini/tmp/proj/chats",
            ".gemini/tmp/proj/chats/session.json",
            ".qwen/tmp/proj/logs.json",
            ".qwen/tmp/proj/checkpoint-demo.json",
            ".qwen/tmp/proj/chats",
        ] {
            assert!(builtin_matches(&home.join(name), home), "missed {name}");
        }
    }

    #[test]
    fn ancestor_guard_resolves_aliases_and_respects_boundaries() {
        let home = tempdir().unwrap();
        let parent = home.path().join("Cache");
        let child = parent.join("important");
        let sibling = parent.join("importantFree");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let alias = home.path().join("alias");
        std::os::unix::fs::symlink(&child, &alias).unwrap();
        let custom = [alias.to_string_lossy().into_owned()];
        assert!(custom_matches(&parent, &custom));
        assert!(custom_matches(
            &child.join("x"),
            &[child.to_string_lossy().to_uppercase()]
        ));
        assert!(!custom_matches(&sibling, &custom));
        assert!(reason(&alias, home.path(), &[]).is_some());
        assert!(reason(&sibling, home.path(), &custom).is_none());
    }

    #[test]
    fn cache_scope_exemption_unlocks_managed_caches_without_weakening_global_guards() {
        let home = tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        // 1. Homebrew 下载缓存中的 .dmg 可清理，但若夹杂 .env 仍强制拦截
        let brew = home.path().join("Library/Caches/Homebrew/downloads");
        fs::create_dir_all(&brew).unwrap();
        fs::write(brew.join("pkg-1.0.dmg"), vec![1u8; 4096]).unwrap();
        assert!(
            cleanable_bytes(
                &home.path().join("Library/Caches/Homebrew"),
                home.path(),
                &[],
                &cancel
            )
            .is_ok()
        );
        fs::write(brew.join(".env"), b"SECRET=1").unwrap();
        assert!(
            cleanable_bytes(
                &home.path().join("Library/Caches/Homebrew"),
                home.path(),
                &[],
                &cancel
            )
            .is_err()
        );

        // 2. ~/.cache/uv 解压 wheel 中的 .py 与第三方包 credentials/mail/messages 子模块目录可清理，
        //    但同名凭据文件、目录内 .env、sanctum 与全局源码目录仍严格拦截
        let uv_dir = home
            .path()
            .join(".cache/uv/archive-v0/pkg/google/genai/credentials");
        let uv_mail = home
            .path()
            .join(".cache/uv/archive-v0/pkg/django-stubs/core/mail");
        let uv_msgs = home
            .path()
            .join(".cache/uv/archive-v0/pkg/django-stubs/contrib/messages");
        for d in [&uv_dir, &uv_mail, &uv_msgs] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("__init__.py"), vec![1u8; 4096]).unwrap();
        }
        assert!(
            cleanable_bytes(
                &home.path().join(".cache/uv/archive-v0"),
                home.path(),
                &[],
                &cancel
            )
            .is_ok()
        );
        fs::write(uv_dir.join(".env"), b"SECRET=1").unwrap();
        assert!(
            cleanable_bytes(
                &home.path().join(".cache/uv/archive-v0"),
                home.path(),
                &[],
                &cancel
            )
            .is_err()
        );
        fs::remove_file(uv_dir.join(".env")).unwrap();
        let uv_cred_file = home.path().join(".cache/uv/archive-v0/pkg/credentials");
        fs::write(&uv_cred_file, b"aws_secret=1").unwrap();
        assert!(
            cleanable_bytes(
                &home.path().join(".cache/uv/archive-v0"),
                home.path(),
                &[],
                &cancel
            )
            .is_err()
        );
        let src_dir = home.path().join("workspace/demo");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("mod.py"), b"print(1)").unwrap();
        assert!(cleanable_bytes(&src_dir, home.path(), &[], &cancel).is_err());

        // 3. Library/Caches/<app>/Cache.db 放行，但业务 user.sqlite 仍拦截
        let app_cache = home.path().join("Library/Caches/com.example.demo");
        fs::create_dir_all(&app_cache).unwrap();
        fs::write(app_cache.join("Cache.db"), vec![2u8; 4096]).unwrap();
        fs::write(app_cache.join("Cache.db-wal"), vec![2u8; 1024]).unwrap();
        assert!(cleanable_bytes(&app_cache, home.path(), &[], &cancel).is_ok());
        fs::write(app_cache.join("user.sqlite"), vec![2u8; 1024]).unwrap();
        assert!(cleanable_bytes(&app_cache, home.path(), &[], &cancel).is_err());
    }
}
