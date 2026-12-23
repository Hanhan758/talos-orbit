use super::*;

const OMP: &str = "@oh-my-pi/pi-coding-agent";
const PYROOT: &str = ".local/share/uv/python";
const STABLE: &str = "https://static.rust-lang.org/dist/channel-rust-stable.toml";

pub(super) fn handles(id: &str) -> bool {
    matches!(
        id,
        "cli:rustc"
            | "js:local:@earendil-works/pi-coding-agent"
            | "js:local:@google/gemini-cli"
            | "js:bun:@oh-my-pi/pi-coding-agent"
    ) || id.strip_prefix("uv-python:").is_some_and(numeric)
}

fn uv() -> Option<PathBuf> {
    ["/opt/homebrew/bin/uv", "/usr/local/bin/uv"]
        .iter()
        .find_map(|p| {
            let bin = fs::canonicalize(p).ok()?;
            (bin.starts_with("/opt/homebrew/Cellar/uv") || bin.starts_with("/usr/local/Cellar/uv"))
                .then_some(bin)
        })
}
fn py_root(home: &Path, v: &str) -> PathBuf {
    home.join(PYROOT)
        .join(format!("cpython-{v}-macos-{}-none", std::env::consts::ARCH))
}
fn python_is_active(home: &Path, v: &str) -> Option<Value> {
    let (series, _) = v.rsplit_once('.')?;
    let folder = py_root(home, v);
    if fs::canonicalize(py_root(home, series)).ok()? != folder || !writable(&home.join(PYROOT)) {
        return None;
    }
    let bin = folder.join(format!("bin/python{series}"));
    let header = read(&folder.join(format!("include/python{series}/patchlevel.h")))?;
    let version = header
        .lines()
        .find(|l| l.split_whitespace().nth(1) == Some("PY_VERSION"))?
        .split('"')
        .nth(1)?;
    if version != v {
        return None;
    }
    identity(&bin)
}

fn js_root(home: &Path, bun: bool) -> PathBuf {
    home.join(if bun {
        ".bun/install/global/node_modules"
    } else {
        ".local/lib/node_modules"
    })
}
fn js_name(id: &str) -> Option<&str> {
    if !handles(id) {
        return None;
    }
    id.strip_prefix("js:local:")
        .or_else(|| id.strip_prefix("js:bun:"))
}
fn js_names(home: &Path, name: &str) -> Option<Vec<String>> {
    let mut names = vec![name.to_owned()];
    if name == OMP {
        let root = home.join(".bun/install/global");
        if [
            home.join(".bunfig.toml"),
            home.join(".config/bun/bunfig.toml"),
            root.join("bunfig.toml"),
            root.join(".npmrc"),
            home.join(".npmrc"),
        ]
        .iter()
        .any(|p| p.exists())
        {
            return None;
        }
        let pkg = read_json(&root.join("package.json"))?;
        for key in pkg["dependencies"].as_object()?.keys() {
            let native = if cfg!(target_arch = "aarch64") {
                "@oh-my-pi/pi-natives-darwin-arm64"
            } else {
                "@oh-my-pi/pi-natives-darwin-x64"
            };
            if key == "@oh-my-pi/pi-natives" || key == native {
                names.push(key.clone());
            } else if key != name {
                // Bun 会重算整个全局清单。不能把另外安装的私有依赖发送给公共源。
                return None;
            }
        }
        pkg["dependencies"].get(name)?;
    }
    Some(names)
}
fn js_installed(cx: &Context, home: &Path, names: &[String], v: &str) -> Option<Vec<Value>> {
    let bun = names.first()? == OMP;
    let root = js_root(home, bun);
    let bin = home.join(if bun { ".bun/bin" } else { ".local/bin" });
    if !writable(&root) || !writable(&bin) {
        return None;
    }
    let mut files = Vec::new();
    for (idx, name) in names.iter().enumerate() {
        let path = root.join(name);
        let file = path.join("package.json");
        let pkg = read_json(&file)?;
        if !writable(path.parent()?)
            || !writable(&path)
            || pkg["name"] != *name
            || pkg["version"] != v
            || pkg["private"] == true
        {
            return None;
        }
        files.push(identity(&file)?);
        if idx == 0 {
            let cmd = match name.as_str() {
                OMP => "omp",
                "@google/gemini-cli" => "gemini",
                "@earendil-works/pi-coding-agent" => "pi",
                _ => return None,
            };
            let entry = fs::canonicalize(bin.join(cmd)).ok()?;
            if !entry.starts_with(&path)
                || entry != fs::canonicalize(path.join(pkg["bin"][cmd].as_str()?)).ok()?
            {
                return None;
            }
            // Bun 有时按发布包的原始模式安装 cli.js。这里只校验和替换数据，
            // 不启动该入口。真正运行的 Bun、npm 和 Node 仍执行严格权限检查。
            if bun {
                let m = fs::symlink_metadata(&entry).ok()?;
                if !m.is_file()
                    || m.uid() != current_uid()
                    || m.nlink() != 1
                    || m.mode() & 0o6000 != 0
                    || !checked_dir(entry.parent()?)
                    || m.len() > 128 * 1024 * 1024
                {
                    return None;
                }
                files.push(json!([m.dev(), m.ino(), m.mode(), digest(cx, &entry)?]));
            } else {
                files.push(identity(&entry)?);
            }
        }
    }
    Some(files)
}
fn npm_integrity(cx: &Context, name: &str, target: &str) -> Option<Value> {
    let release = cx.json(&format!(
        "https://registry.npmjs.org/{}/{}",
        name.replace('/', "%2f"),
        target
    ))?;
    let sri = release["dist"]["integrity"].as_str()?;
    let expected = format!(
        "https://registry.npmjs.org/{name}/-/{}-{target}.tgz",
        name.rsplit('/').next()?
    );
    (release["name"] == name
        && release["version"] == target
        && release["dist"]["tarball"] == expected
        && sri.starts_with("sha512-")
        && sri.len() == 95)
        .then(|| json!([name, sri]))
}

fn rustlib(home: &Path) -> PathBuf {
    home.join(format!(
        ".rustup/toolchains/stable-{}-apple-darwin/lib/rustlib",
        std::env::consts::ARCH
    ))
}
fn rust_files(components: &str, manifest: &str, target: &str) -> Option<Vec<Value>> {
    if !manifest
        .split_once("[pkg.rustc]")?
        .1
        .trim_start()
        .starts_with(&format!("version = \"{target} ("))
    {
        return None;
    }
    let mut files = vec![];
    for component in components.lines() {
        let (pkg, platform) = [
            "rust-std",
            "rustc",
            "cargo",
            "clippy-preview",
            "rustfmt-preview",
            "rust-docs",
            "llvm-tools-preview",
            "rust-analyzer-preview",
        ]
        .iter()
        .find_map(|n| Some((*n, component.strip_prefix(&format!("{n}-"))?)))?;
        if !platform
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        {
            return None;
        }
        let section = manifest
            .split_once(&format!("[pkg.{pkg}.target.{platform}]"))?
            .1
            .split('[')
            .next()?;
        let value = |key: &str| {
            section
                .lines()
                .find_map(|l| l.strip_prefix(key))?
                .strip_suffix('"')
        };
        let file = value("xz_url = \"")?.strip_prefix("https://static.rust-lang.org/dist/")?;
        let sha = value("xz_hash = \"")?;
        let (date, base) = file.split_once('/')?;
        if !date.bytes().all(|c| c.is_ascii_digit() || c == b'-')
            || date.len() != 10
            || !base.ends_with(".tar.xz")
            || !base
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
            || !artifacts::valid_hash(sha)
        {
            return None;
        }
        files.push(json!([file, sha]));
    }
    (!files.is_empty()).then_some(files)
}

pub(super) fn binding(
    cx: &Context,
    home: &Path,
    id: &str,
    current: &str,
    target: &str,
) -> Option<Value> {
    if let Some(old) = id.strip_prefix("uv-python:") {
        if old != current
            || old.rsplit_once('.')?.0 != target.rsplit_once('.')?.0
            || py_root(home, target).symlink_metadata().is_ok()
        {
            return None;
        }
        return Some(
            json!({"installed":python_is_active(home,current)?,"manager":identity(&uv()?)?,"target":target}),
        );
    }
    if id == "cli:rustc" {
        if cli::program_version(cx, home, "rustc")? != current
            || !writable(&home.join(".rustup/toolchains"))
        {
            return None;
        }
        let manifest = cx.get(STABLE)?;
        let files = rust_files(&read(&rustlib(home).join("components"))?, &manifest, target)?;
        return Some(
            json!({"installed":identity(&rustlib(home).join("multirust-channel-manifest.toml"))?,
            "manager":identity(&home.join(RUSTUP))?,"manifest":hex::encode(Sha256::digest(&manifest)),"files":files}),
        );
    }
    let name = js_name(id)?;
    let names = js_names(home, name)?;
    let files = js_installed(cx, home, &names, current)?;
    let manager = if name == OMP {
        json!([
            identity(&home.join(BUN))?,
            identity(&home.join(".bun/install/global/package.json"))?
        ])
    } else {
        json!([identity(Path::new(NODE))?, identity(Path::new(NPM))?])
    };
    let integrity: Option<Vec<Value>> =
        names.iter().map(|n| npm_integrity(cx, n, target)).collect();
    Some(json!({"installed":files,"manager":manager,"packages":integrity?}))
}

fn rust_apply(cx: &Context, home: &Path, target: &str, info: &Value) -> Step<()> {
    // 把本次签名清单中的日期和已安装组件固定在本机只读分发源，阻止 stable 在执行中漂移。
    let manifest = cx.get(STABLE).ok_or_else(interrupted)?;
    let hash = hex::encode(Sha256::digest(&manifest));
    check(info["manifest"] == hash)?;
    let stage = artifacts::stage()?;
    let dist = stage.join("dist");
    fs::create_dir(&dist).map_err(|_| interrupted())?;
    fs::write(dist.join("channel-rust-stable.toml"), manifest).map_err(|_| interrupted())?;
    fs::write(
        dist.join("channel-rust-stable.toml.sha256"),
        format!("{hash}  channel-rust-stable.toml\n"),
    )
    .map_err(|_| interrupted())?;
    for file in info["files"].as_array().ok_or_else(interrupted)? {
        let path = file[0].as_str().ok_or_else(interrupted)?;
        let dst = dist.join(path);
        fs::create_dir_all(dst.parent().ok_or_else(interrupted)?).map_err(|_| interrupted())?;
        super::super::desktop::download(
            cx,
            &format!("https://static.rust-lang.org/dist/{path}"),
            &dst,
        )?;
        check(digest(cx, &dst).is_some_and(|s| file[1] == s))?;
    }
    let rustup = home.join(RUSTUP);
    check(
        identity(&rustup).as_ref() == Some(&info["manager"])
            && identity(&rustlib(home).join("multirust-channel-manifest.toml")).as_ref()
                == Some(&info["installed"]),
    )?;
    let mut cmd = command(&rustup, home);
    cmd.env("RUSTUP_DIST_SERVER", format!("file://{}", stage.display()))
        .env("RUSTUP_HOME", home.join(".rustup"))
        .env("CARGO_HOME", home.join(".cargo"))
        .args(["update", "stable", "--no-self-update"]);
    run_action(cx, &mut cmd, 600)?;
    if cli::program_version(cx, home, "rustc").as_deref() != Some(target) {
        return Err(failed());
    }
    Ok(())
}

pub(super) fn apply(
    cx: &Context,
    home: &Path,
    id: &str,
    current: &str,
    target: &str,
    info: &Value,
) -> Step<()> {
    if id == "cli:rustc" {
        return rust_apply(cx, home, target, info);
    }
    if id.starts_with("uv-python:") {
        let mut cmd = command(&uv().ok_or_else(interrupted)?, home);
        cmd.args([
            "python",
            "install",
            "--no-config",
            "--no-progress",
            "--no-bin",
            "--install-dir",
        ])
        .arg(home.join(PYROOT))
        .arg(target);
        run_action(cx, &mut cmd, 420)?;
        if python_is_active(home, target).is_none() {
            return Err(failed());
        }
        return Ok(());
    }
    let name = js_name(id).ok_or_else(interrupted)?;
    let names = js_names(home, name).ok_or_else(interrupted)?;
    let bun = name == OMP;
    let mut cmd = if bun {
        let mut c = command(&home.join(BUN), home);
        c.env("BUN_INSTALL", home.join(".bun"))
            .args(["add", "--global", "--exact", "--no-cache"]);
        c
    } else {
        let mut c = command(Path::new(NODE), home);
        c.arg(NPM)
            .args([
                "install",
                "--global",
                "--userconfig=/dev/null",
                "--globalconfig=/private/var/empty/.npmrc",
                "--no-audit",
                "--no-fund",
                "--no-update-notifier",
                "--prefix",
            ])
            .arg(home.join(".local"));
        c
    };
    cmd.args(["--ignore-scripts", "--registry=https://registry.npmjs.org/"]);
    if bun {
        for n in &names {
            cmd.arg(format!("{n}@{target}"));
        }
    } else {
        let sri = info["packages"][0][1].as_str().ok_or_else(interrupted)?;
        let (archive, _) = super::super::npm_tarball(cx, name, target, sri)?;
        cmd.arg(archive);
    }
    check(js_installed(cx, home, &names, current).is_some_and(|v| info["installed"] == json!(v)))?;
    run_action(cx, &mut cmd, 420)?;
    if bun {
        // Bun 需保留按版本管理的依赖声明，不能写入临时文件路径。核验其落盘锁文件。
        let lock = read(&home.join(".bun/install/global/bun.lock")).ok_or_else(failed)?;
        for pkg in info["packages"].as_array().ok_or_else(failed)? {
            let name = pkg[0].as_str().ok_or_else(failed)?;
            let digest = pkg[1].as_str().ok_or_else(failed)?;
            if !lock.lines().any(|line| {
                line.trim_start()
                    .starts_with(&format!("\"{name}\": [\"{name}@{target}\""))
                    && line.contains(digest)
            }) {
                return Err(failed());
            }
        }
    }
    if js_installed(cx, home, &names, target).is_none() {
        return Err(failed());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_components_are_bound_to_an_exact_channel_and_host() {
        let data = format!(
            "[pkg.rustc]\nversion = \"1.2.3 (test)\"\n[pkg.rustc.target.aarch64-apple-darwin]\nxz_url = \"https://static.rust-lang.org/dist/2026-01-01/rustc-1.2.3-aarch64-apple-darwin.tar.xz\"\nxz_hash = \"{}\"",
            "1".repeat(64)
        );
        let list = "rustc-aarch64-apple-darwin";
        assert_eq!(rust_files(list, &data, "1.2.3").unwrap().len(), 1);
        assert!(rust_files(list, &data, "1.2.2").is_none());
        assert!(rust_files("rustc-x86_64-apple-darwin", &data, "1.2.3").is_none());
        assert!(
            rust_files(
                list,
                &data.replace("static.rust-lang.org", "other.invalid"),
                "1.2.3"
            )
            .is_none()
        );
        assert!(rust_files(list, &data.replace("rustc-1.2.3-", "../"), "1.2.3").is_none());
    }
}
