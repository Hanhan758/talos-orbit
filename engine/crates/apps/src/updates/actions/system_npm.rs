//! 仅支持 Node 官方安装器创建的 root 管理前缀。
//! 不使用管理员权限执行用户目录中的 npm，不接收客户端命令、路径或注册表配置。
use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;

mod transaction;

const NODE: &str = "/usr/local/bin/node";
const MODULES: &str = "/usr/local/lib/node_modules";
const MANAGER: &str = "/usr/local/lib/node_modules/npm/bin/npm-cli.js";
fn package(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "js:system:npm" => Some(("npm", "npm")),
        "js:system:corepack" => Some(("corepack", "corepack")),
        "js:system:@open-dy/interest-card-cli" => {
            Some(("@open-dy/interest-card-cli", "interest-card-cli"))
        }
        _ => None,
    }
}

fn valid(v: &str) -> bool {
    v.len() < 48
        && v.split('.').count() == 3
        && v.split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}
fn safe_mode(mode: u32, directory: bool) -> bool {
    let required = if directory { 0o005 } else { 0o004 };
    mode & 0o6022 == 0 && mode & required == required
}
fn locked(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == 0 && (m.is_dir() || m.is_file()) && safe_mode(m.mode(), m.is_dir())
    })
}
fn locked_path(path: &Path) -> bool {
    path.is_absolute() && path.ancestors().all(locked)
}

// npm 自带的 .bin/ 命令是相对链接。只认可同一 node_modules 下的实际可执行文件。
fn internal_bin(path: &Path) -> Option<()> {
    let bin = path.parent()?;
    let modules = bin.parent()?;
    if !bin.ends_with(".bin")
        || !modules.ends_with("node_modules")
        || fs::symlink_metadata(path).ok()?.uid() != 0
    {
        return None;
    }
    let link = fs::read_link(path).ok()?;
    let leaf = link.strip_prefix("..").ok()?;
    if !leaf
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let target = modules.join(leaf);
    let entry = fs::symlink_metadata(&target).ok()?;
    (entry.is_file() && locked_path(&target) && entry.mode() & 0o001 != 0).then_some(())
}

fn trusted_manager(cx: &Context) -> Option<Value> {
    if !locked_path(Path::new(NODE)) || !locked_path(Path::new(MANAGER)) {
        return None;
    }
    // 任何可由普通用户注入的依赖路径都会使授权执行失效。
    for path in [
        "/node_modules",
        "/usr/node_modules",
        "/usr/local/node_modules",
        "/usr/local/lib/node_modules",
    ] {
        let p = Path::new(path);
        if p.exists() && !locked_path(p) {
            return None;
        }
    }
    let npm = Path::new(MODULES).join("npm");
    for entry in jwalk::WalkDir::new(&npm)
        .skip_hidden(false)
        .follow_links(false)
        .parallelism(jwalk::Parallelism::Serial)
    {
        let entry = entry.ok()?;
        if !locked(&entry.path()) && internal_bin(&entry.path()).is_none() {
            return None;
        }
    }
    let mut cmd = Command::new("/usr/bin/codesign");
    cmd.env_clear().args(["--verify","--strict","-R=anchor apple generic and identifier \"node\" and certificate leaf[subject.OU] = \"HX7739G8FX\"",NODE]);
    cx.run(&mut cmd, 10)?;
    let m = fs::metadata(NODE).ok()?;
    let cli = fs::read(MANAGER).ok()?;
    let meta = fs::read(npm.join("package.json")).ok()?;
    Some(
        json!({"dev":m.dev().to_string(),"ino":m.ino().to_string(),"nodeModified":m.mtime(),
        "npmCli":hex::encode(Sha256::digest(cli)),"npmMetadata":hex::encode(Sha256::digest(meta))}),
    )
}
fn installed(name: &str, bin: &str) -> Option<(String, Value)> {
    let dir = Path::new(MODULES).join(name);
    let path = dir.join("package.json");
    if !locked_path(&path) {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let meta: Value = serde_json::from_slice(&raw).ok()?;
    if meta["name"] != name || meta["private"] == true {
        return None;
    }
    for (cmd, relative) in transaction::bins(name)? {
        let entry = dir.join(relative);
        let link = Path::new("/usr/local/bin").join(cmd);
        let declared = meta["bin"][*cmd].as_str()?.trim_start_matches("./");
        let m = fs::symlink_metadata(&entry).ok()?;
        if declared != *relative
            || !m.is_file()
            || m.mode() & 1 == 0
            || !locked_path(&entry)
            || !locked_path(link.parent()?)
            || fs::symlink_metadata(&link).ok()?.uid() != 0
            || !link.is_symlink()
            || fs::canonicalize(&link).ok()? != entry
        {
            return None;
        }
    }
    meta["bin"].get(bin)?;
    let m = fs::metadata(dir).ok()?;
    Some((
        meta["version"].as_str()?.into(),
        json!({"dev":m.dev().to_string(),"ino":m.ino().to_string(),
        "package":hex::encode(Sha256::digest(raw))}),
    ))
}
fn binding(cx: &Context, id: &str, current: &str, target: &str) -> Option<Value> {
    let (name, bin) = package(id)?;
    if !valid(current)
        || !valid(target)
        || compare(current, target) != Some(std::cmp::Ordering::Less)
    {
        return None;
    }
    let (v, identity) = installed(name, bin)?;
    if v != current {
        return None;
    }
    let data = cx.json(&format!(
        "https://registry.npmjs.org/{}/{}",
        name.replace('/', "%2f"),
        target
    ))?;
    let integrity = data["dist"]["integrity"].as_str()?;
    let base = name.rsplit('/').next()?;
    let tarball = format!("https://registry.npmjs.org/{name}/-/{base}-{target}.tgz");
    if data["name"] != name
        || data["version"] != target
        || data["dist"]["tarball"] != tarball
        || !integrity.starts_with("sha512-")
        || integrity.len() != 95
    {
        return None;
    }
    let manager = trusted_manager(cx)?;
    Some(json!({"installed":identity,"manager":manager,"package":name,"integrity":integrity}))
}
pub(super) fn prepare(cx: &Context, f: &Finding) -> Option<Route> {
    package(&f.id)?;
    Some(match binding(cx,&f.id,&f.current,&f.target){
        Some(b)=>Route::new("系统 npm","先在独立前缀验证普通用户能运行所有主入口，随后由 macOS 请求单项授权。仅安装指定版本，保留旧包并禁用安装脚本。",b).interactive(),
        None=>Route::blocked("无法核实官方 Node 签名、系统 npm 目录所有权或发布摘要，禁止申请管理员授权。"),
    })
}

pub(super) fn execute(cx: &Context, item: &PlanItem) -> Outcome {
    if !cx.executing || cx.stopped() {
        return Outcome::skip("非执行阶段或操作已取消。");
    }
    let m = &item.metadata;
    let (Some(id), Some(current), Some(target)) = (
        m["updateId"].as_str(),
        m["currentVersion"].as_str(),
        m["targetVersion"].as_str(),
    ) else {
        return Outcome::skip("缺少系统包身份。");
    };
    let Some((name, bin)) = package(id) else {
        return Outcome::skip("不支持的系统包。");
    };
    if binding(cx, id, current, target).as_ref() != Some(&m["binding"]) {
        return Outcome::skip("管理员安装目录或来源已变化。");
    }
    let Some(sri) = m["binding"]["integrity"].as_str() else {
        return Outcome::skip("缺少已绑定的包摘要。");
    };
    let (archive, digest) = match super::npm_tarball(cx, name, target, sri) {
        Ok(b) => b,
        Err(e) => return e,
    };
    if installed(name, bin).is_none_or(|(v, i)| v != current || i != m["binding"]["installed"])
        || trusted_manager(cx).as_ref() != Some(&m["binding"]["manager"])
    {
        return Outcome::skip("等待下载期间安装记录已变化。");
    }
    transaction::install(cx, m, &archive, &digest)
}

#[test]
fn system_modules_must_remain_usable_by_unprivileged_accounts() {
    assert!(safe_mode(0o755, true));
    assert!(safe_mode(0o644, false));
    for mode in [0o700, 0o600, 0o640, 0o666, 0o775, 0o4755] {
        assert!(!safe_mode(mode, true));
        assert!(!safe_mode(mode, false));
    }
    assert!(!safe_mode(0o644, true));
}

#[cfg(test)]
mod installed_checks {
    use super::*;
    #[test]
    #[ignore = "需要本机官方安装器管理的三个已安装程序，仅只读核验"]
    fn check_real_prefix_and_current_bins() {
        let cx = Context::new(&Arc::new(AtomicBool::new(false)));
        assert!(trusted_manager(&cx).is_some());
        for name in ["npm", "corepack", "@open-dy/interest-card-cli"] {
            for &(cmd, _) in transaction::bins(name).unwrap() {
                let (version, _) = installed(name, cmd).unwrap();
                println!("{cmd} {version} verified");
            }
        }
    }
}
