use super::*;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::Component;

const HOST: &str = std::env::consts::ARCH;
const PLATFORM: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};
const VENDOR: &str = if cfg!(target_arch = "aarch64") {
    "aarch64-apple-darwin"
} else {
    "x86_64-apple-darwin"
};
const CODEX: &str = ".codex/packages/standalone";
const CLAUDE: &str = ".local/share/claude/versions";
const DY: &str = "https://creator.douyin.com/doubridge/interact_bridge_cli";
const DY_CDN: &str =
    "https://lf-douyin-game-fe.douyinstatic.com/obj/venus/douyin_interact_bridge_cli/release/";
const DY_PLATFORM: &str = if cfg!(target_arch = "aarch64") {
    "darwin_arm64"
} else {
    "darwin_amd64"
};
const DY_ID: &str = "cli:douyin-interact-bridge-cli";

pub(super) fn valid_hash(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit())
}
fn asset(url: String, sha: &str) -> Option<Value> {
    valid_hash(sha).then(|| json!({"url":url,"sha256":sha.to_ascii_lowercase()}))
}
fn github(cx: &Context, repo: &str, tag: &str, name: &str) -> Option<Value> {
    let j = cx.json(&format!(
        "https://api.github.com/repos/{repo}/releases/tags/{tag}"
    ))?;
    let a = j["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{name}");
    if j["tag_name"] != tag
        || a["browser_download_url"] != url
        || j["draft"] == true
        || j["prerelease"] == true
    {
        return None;
    }
    asset(url, a["digest"].as_str()?.strip_prefix("sha256:")?)
}

// 主站和 CDN 的路径前缀均固定，两个端点绑定同一个 release 清单、架构、大小和 SHA-256。
fn bridge_asset(meta: &Value, v: &str) -> Option<Value> {
    let file = &meta["binaries"][DY_PLATFORM];
    let relative = format!("releases/{v}/douyin-interact-bridge-cli_{DY_PLATFORM}");
    let size = file["size"].as_u64()?;
    if !numeric(v)
        || meta["name"] != "douyin-interact-bridge-cli"
        || meta["channel"] != "release"
        || meta["version"] != v
        || file["url"] != relative
        || !(1..=512 * 1024 * 1024).contains(&size)
    {
        return None;
    }
    let mut result = asset(format!("{DY}/{relative}"), file["sha256"].as_str()?)?;
    result["fallback"] = json!(format!("{DY_CDN}{relative}"));
    result["size"] = json!(size);
    Some(result)
}
fn release(cx: &Context, id: &str, v: &str) -> Option<Value> {
    if !numeric(v) {
        return None;
    }
    match id {
        "cli:node" => {
            let base = format!("https://nodejs.org/dist/v{v}");
            let file = format!("node-v{v}.pkg");
            let sums = cx.get(&format!("{base}/SHASUMS256.txt"))?;
            let line = sums
                .lines()
                .find(|l| l.split_whitespace().nth(1) == Some(&file))?;
            asset(format!("{base}/{file}"), line.split_whitespace().next()?)
        }
        "cli:rustup" => {
            let url =
                format!("https://static.rust-lang.org/rustup/archive/{v}/{VENDOR}/rustup-init");
            let sha = cx.get(&format!("{url}.sha256"))?;
            asset(url, sha.split_whitespace().next()?)
        }
        "cli:bun" => github(
            cx,
            "oven-sh/bun",
            &format!("bun-v{v}"),
            &format!("bun-darwin-{HOST}.zip"),
        ),
        "cli:codex" => github(
            cx,
            "openai/codex",
            &format!("rust-v{v}"),
            &format!("codex-package-{VENDOR}.tar.gz"),
        ),
        "cli:opencode" => github(
            cx,
            "anomalyco/opencode",
            &format!("v{v}"),
            &format!("opencode-darwin-{PLATFORM}.zip"),
        ),
        "cli:claude" | "cli:kimi" => {
            let claude = id == "cli:claude";
            let prefix = if claude {
                "https://downloads.claude.ai/claude-code-releases"
            } else {
                "https://code.kimi.com/kimi-code/binaries"
            };
            let meta = cx.json(&format!("{prefix}/{v}/manifest.json"))?;
            if meta["version"] != v {
                return None;
            }
            let platform = format!("darwin-{PLATFORM}");
            let file = &meta["platforms"][&platform];
            let name = if claude {
                if file["binary"] != "claude" {
                    return None;
                }
                format!("{platform}/claude")
            } else {
                let expected = format!("kimi-code-{platform}");
                if file["filename"] != expected {
                    return None;
                }
                expected
            };
            asset(format!("{prefix}/{v}/{name}"), file["checksum"].as_str()?)
        }
        "cli:unity" => {
            let prefix = "https://public-cdn.cloud.unity3d.com/hub/prod/cli";
            let meta = cx.json(&format!("{prefix}/latest.json"))?;
            let platform = format!("darwin-{PLATFORM}");
            let file = &meta["binaries"][&platform];
            let name = format!("unity-{platform}");
            if meta["version"] != v || file["filename"] != name {
                return None;
            }
            asset(format!("{prefix}/{v}/{name}"), file["sha256"].as_str()?)
        }
        "cli:herdr-core" => {
            let meta = cx.json("https://releases.herdr.dev/core/latest.json")?;
            let key = format!("macos-{HOST}");
            let file = &meta["targets"][&key];
            let url = format!("https://releases.herdr.dev/core/{v}/herdr-core-{key}.tar.gz");
            if meta["version"] != v || file["url"] != url {
                return None;
            }
            asset(url, file["sha256"].as_str()?)
        }
        DY_ID => bridge_asset(&cx.json(&format!("{DY}/latest/manifest.json"))?, v),
        _ => None,
    }
}

fn destination(home: &Path, id: &str) -> Option<PathBuf> {
    Some(home.join(match id {
        "cli:node" => NODE,
        "cli:rustup" => RUSTUP,
        "cli:bun" => BUN,
        "cli:codex" => ".codex/packages/standalone/current",
        "cli:claude" => ".local/bin/claude",
        "cli:kimi" => ".kimi-code/bin/kimi",
        "cli:opencode" => ".opencode/bin/opencode",
        "cli:unity" => ".unity/bin/unity",
        "cli:herdr-core" => ".local/bin/herdr-core",
        "cli:douyin-interact-bridge-cli" => ".local/bin/douyin-interact-bridge-cli",
        _ => return None,
    }))
}
fn version_path(home: &Path, id: &str, v: &str) -> Option<PathBuf> {
    if !numeric(v) {
        return None;
    }
    match id {
        "cli:codex" => Some(home.join(CODEX).join(format!("releases/{v}-{VENDOR}"))),
        "cli:claude" => Some(home.join(CLAUDE).join(v)),
        _ => None,
    }
}
fn actual(home: &Path, id: &str, v: &str) -> Option<PathBuf> {
    let path = destination(home, id)?;
    let Some(expected) = version_path(home, id, v) else {
        return Some(path);
    };
    if fs::canonicalize(path).ok()? != expected {
        return None;
    }
    if id == "cli:codex" {
        let manifest = read_json(&expected.join("codex-package.json"))?;
        if manifest["version"] != v
            || manifest["target"] != VENDOR
            || manifest["entrypoint"] != "bin/codex"
        {
            return None;
        }
        Some(expected.join("bin/codex"))
    } else {
        Some(expected)
    }
}
fn local(home: &Path, id: &str, current: &str) -> Option<Value> {
    let dest = destination(home, id)?;
    let path = actual(home, id, current)?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.mode() & 0o111 == 0 {
        return None;
    }
    if id != "cli:node"
        && (!writable(dest.parent()?)
            || !writable(path.parent()?)
            || meta.uid() != current_uid()
            || meta.nlink() != 1)
    {
        return None;
    }
    if id == "cli:node" && meta.uid() != 0 {
        return None;
    }
    identity(&path)
}
fn installed_version(cx: &Context, home: &Path, id: &str) -> Option<String> {
    if id == "cli:node" {
        let header = read(Path::new("/usr/local/include/node/node_version.h"))?;
        let version: Option<Vec<_>> = ["MAJOR", "MINOR", "PATCH"]
            .iter()
            .map(|k| {
                let line = header
                    .lines()
                    .find(|l| l.starts_with(&format!("#define NODE_{k}_VERSION ")))?;
                line.split_whitespace().nth(2)
            })
            .collect();
        return Some(version?.join("."));
    }
    cli::program_version(cx, home, id.strip_prefix("cli:")?)
}
pub(super) fn binding(
    cx: &Context,
    home: &Path,
    id: &str,
    current: &str,
    target: &str,
) -> Option<Value> {
    let local = local(home, id, current)?;
    if installed_version(cx, home, id)? != current {
        return None;
    }
    if let Some(p) = version_path(home, id, target)
        && (p.symlink_metadata().is_ok() || !writable(p.parent()?))
    {
        return None;
    }
    if id == "cli:node" && current.split('.').next() != target.split('.').next() {
        return None;
    }
    mac_identity(cx, home, &actual(home, id, current)?, id).ok()?;
    let entry = if version_path(home, id, target).is_some() {
        link_id(&destination(home, id)?)?
    } else {
        Value::Null
    };
    let file = release(cx, id, target)?;
    Some(json!({"installed":local,"file":file,"entry":entry}))
}

pub(super) fn stage() -> Step<PathBuf> {
    let dir = tempfile::Builder::new()
        .prefix("orbit-program-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| interrupted())?
        .keep();
    fs::canonicalize(dir).map_err(|_| interrupted())
}
fn signature_requirement(id: &str) -> Option<String> {
    if id == "cli:unity" {
        // Unity 的旧安装器和按平台命名的新二进制使用不同标识，但共享同一签名团队。
        return Some(format!(
            "=anchor apple generic and (identifier \"unity\" or identifier \"unity-darwin-{PLATFORM}\") and certificate leaf[subject.OU] = \"9QW8UQUTAA\""
        ));
    }
    let (product, team) = match id {
        "cli:node" => ("node", "HX7739G8FX"),
        "cli:bun" => ("bun", "7FRXF46ZSN"),
        "cli:claude" => ("com.anthropic.claude-code", "Q6L2SF6YDW"),
        "cli:codex" => ("codex", "2DC432GLL2"),
        "cli:kimi" => ("kimi", "2J9472RW75"),
        "cli:opencode" => ("opencode", "5NZ4Q7NXJ4"),
        _ => return None,
    };
    // codesign 把没有等号前缀的要求当作文件名。
    Some(format!(
        "=anchor apple generic and identifier \"{product}\" and certificate leaf[subject.OU] = \"{team}\""
    ))
}
fn mac_identity(cx: &Context, home: &Path, path: &Path, id: &str) -> Step<()> {
    let Some(requirement) = signature_requirement(id) else {
        return Ok(());
    };
    let mut cmd = command(Path::new("/usr/bin/codesign"), home);
    cmd.args(["--verify", "--strict", "-R", &requirement])
        .arg(path);
    if cx.run(&mut cmd, 20).is_none() {
        return Err(Outcome::skip("安装文件未通过原发布方代码签名校验。"));
    }
    Ok(())
}
fn installer(cx: &Context, home: &Path, pkg: &Path) -> Step<()> {
    let mut verify = command(Path::new("/usr/sbin/pkgutil"), home);
    verify.arg("--check-signature").arg(pkg);
    let output = cx.run(&mut verify, 30).ok_or_else(interrupted)?;
    let signer = String::from_utf8_lossy(&output.stdout);
    check(
        signer.lines().any(|l| {
            l.contains("Developer ID Installer:") && l.trim_end().ends_with("(HX7739G8FX)")
        }),
    )?;
    let mut assess = command(Path::new("/usr/sbin/spctl"), home);
    assess.args(["--assess", "--type", "install"]).arg(pkg);
    check(cx.run(&mut assess, 30).is_some())?;
    let mut open = command(Path::new("/usr/bin/open"), home);
    open.args(["-b", "com.apple.installer"]).arg(pkg);
    run_action(cx, &mut open, 25)?;
    Err(Outcome::handoff(
        "Node.js 官方安装包已交给 macOS 安装器。完成系统确认后，请重新扫描 Node.js 和 npm。",
    ))
}

fn safe_entry(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}
fn unpack(cx: &Context, home: &Path, archive: &Path, root: &Path) -> Step<()> {
    // 禁止路径穿越、符号链接、硬链接及设备节点。仅处理官方摘要验证通过的归档。
    for mode in ["-tf", "-tvf"] {
        let mut list = command(Path::new("/usr/bin/tar"), home);
        list.arg(mode).arg(archive);
        let output = cx.run(&mut list, 30).ok_or_else(interrupted)?;
        let lines = std::str::from_utf8(&output.stdout).map_err(|_| interrupted())?;
        check(
            !lines.is_empty()
                && lines.lines().all(|l| {
                    if mode == "-tf" {
                        safe_entry(l)
                    } else {
                        l.starts_with(['-', 'd'])
                    }
                }),
        )?;
    }
    fs::create_dir(root).map_err(|_| interrupted())?;
    let mut cmd = command(Path::new("/usr/bin/tar"), home);
    cmd.arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(root)
        .args(["--no-same-owner", "--no-same-permissions"]);
    stage_action(cx, &mut cmd, 180, "工具安装包解压失败")
}
fn stage_program(
    cx: &Context,
    home: &Path,
    id: &str,
    archive: &Path,
    root: &Path,
    target: &str,
) -> Step<PathBuf> {
    let folder = root.join("unpacked");
    let member = match id {
        "cli:bun" => Some(format!("bun-darwin-{HOST}/bun")),
        "cli:codex" => Some("bin/codex".into()),
        "cli:herdr-core" => Some("herdr-core".into()),
        "cli:opencode" => Some("opencode".into()),
        _ => None,
    };
    let file = if let Some(member) = member {
        unpack(cx, home, archive, &folder)?;
        if id == "cli:codex" {
            let data = fs::read(folder.join("codex-package.json")).map_err(|_| interrupted())?;
            let meta: Value = serde_json::from_slice(&data).map_err(|_| interrupted())?;
            check(
                meta["version"] == target
                    && meta["target"] == VENDOR
                    && meta["entrypoint"] == "bin/codex"
                    && meta["variant"] == "codex",
            )?;
            for path in [
                "bin/codex-code-mode-host",
                "codex-path/rg",
                "bin/codex-exec-server",
            ] {
                if path == "bin/codex-exec-server" && meta["execServer"].is_null() {
                    continue;
                }
                check(
                    fs::symlink_metadata(folder.join(path))
                        .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0),
                )?;
            }
            symlink("bin/codex", folder.join("codex")).map_err(|_| interrupted())?;
        }
        folder.join(member)
    } else {
        let path = root.join("candidate");
        let mut from = fs::File::open(archive).map_err(|_| interrupted())?;
        // 已安装的抖音 CLI 通常只允许所有者读取，不能把新副本扩展为所有用户可读。
        let mode = if id == DY_ID {
            let original = destination(home, id).ok_or_else(interrupted)?;
            fs::symlink_metadata(original)
                .map_err(|_| interrupted())?
                .mode()
                & 0o755
        } else {
            0o755
        };
        let mut to = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)
            .map_err(|_| interrupted())?;
        std::io::copy(&mut from, &mut to).map_err(|_| interrupted())?;
        to.sync_all().map_err(|_| interrupted())?;
        path
    };
    check(fs::symlink_metadata(&file).is_ok_and(|m| {
        m.is_file() && m.nlink() == 1 && m.mode() & 0o111 != 0 && m.mode() & 0o6002 == 0
    }))?;
    mac_identity(cx, home, &file, id)?;
    if matches!(id, "cli:unity" | DY_ID) {
        let tool = id.strip_prefix("cli:").ok_or_else(interrupted)?;
        if cli::embedded_program_version(cx, &file, tool).as_deref() != Some(target) {
            return Err(Outcome::skip(
                "候选程序的静态版本与发布清单不符，已保留原程序。",
            ));
        }
    }
    Ok(file)
}

fn link_id(path: &Path) -> Option<Value> {
    let m = fs::symlink_metadata(path).ok()?;
    (m.is_symlink() && m.uid() == current_uid() && m.nlink() == 1)
        .then(|| json!([m.dev(), m.ino(), m.uid(), m.mode()]))
}

#[cfg(target_os = "macos")]
fn move_entry(from: &Path, to: &Path, swap: bool) -> std::io::Result<()> {
    use std::{ffi::CString, os::fd::AsRawFd};
    fn open_parent(path: &Path) -> std::io::Result<(fs::File, CString)> {
        let Some((dir, leaf)) = path.parent().zip(path.file_name()) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        let fd = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir)?;
        Ok((fd, CString::new(leaf.as_encoded_bytes())?))
    }
    let (src, old) = open_parent(from)?;
    let (dst, new) = open_parent(to)?;
    let flags = if swap {
        libc::RENAME_SWAP
    } else {
        libc::RENAME_EXCL
    };
    // SAFETY: 只传入保持打开的父目录描述符和以 NUL 结尾的单个文件名。
    let rc = unsafe {
        libc::renameatx_np(
            src.as_raw_fd(),
            old.as_ptr(),
            dst.as_raw_fd(),
            new.as_ptr(),
            flags,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
#[cfg(not(target_os = "macos"))]
fn move_entry(_: &Path, _: &Path, _: bool) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

// 先在私有目录准备链接，再以不覆盖语义发布完整版本。交换链接后原 inode 留在
// 暂存目录，失败时可原子换回，既不重建旧链接，也不修改它的权限。
fn publish_version(
    source: &Path,
    version: &Path,
    dest: &Path,
    next: &Path,
    original: &Value,
    ready: impl Fn() -> bool,
    verify: impl FnOnce() -> bool,
) -> Step<()> {
    let file_id = |p: &Path| fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let staged = file_id(source).ok_or_else(interrupted)?;
    symlink(version, next).map_err(|_| interrupted())?;
    let candidate = link_id(next).ok_or_else(interrupted)?;
    let intact =
        || link_id(dest).as_ref() == Some(original) && link_id(next).as_ref() == Some(&candidate);
    let switched =
        || link_id(dest).as_ref() == Some(&candidate) && link_id(next).as_ref() == Some(original);
    let incomplete = || {
        Outcome::partial(&format!(
            "未能安全回退，已停止写入。请核对入口 {}、保留的版本 {} 和暂存链接 {}。",
            dest.display(),
            version.display(),
            next.display()
        ))
    };
    check(ready() && intact())?;
    move_entry(source, version, false).map_err(|_| interrupted())?;
    if ready()
        && intact()
        && file_id(version) == Some(staged)
        && move_entry(next, dest, true).is_ok()
    {
        if switched() && verify() && switched() {
            return Ok(());
        }
        if !switched() || move_entry(next, dest, true).is_err() {
            return Err(incomplete());
        }
    }
    // 取消和回验失败均走这里。回退时不覆盖并发创建的目录或替换后的入口。
    if !intact() || file_id(version) != Some(staged) || move_entry(version, source, false).is_err()
    {
        return Err(incomplete());
    }
    Err(Outcome::skip(&format!(
        "更新已中止，原入口未变。候选版本保留在 {}。",
        source.display()
    )))
}

fn download_verified(cx: &Context, id: &str, file: &Value, output: &Path) -> Step<()> {
    let url = file["url"].as_str().ok_or_else(interrupted)?;
    let fallback = if id == DY_ID {
        Some(file["fallback"].as_str().ok_or_else(interrupted)?)
    } else {
        None
    };
    super::super::desktop::download_with_fallback(cx, url, fallback, output)?;
    if id == DY_ID
        && !fs::symlink_metadata(output).is_ok_and(|m| m.is_file() && file["size"] == m.len())
    {
        return Err(Outcome::of(
            ItemStatus::Failed,
            "程序包大小与官方清单不符，未安装。",
        ));
    }
    let sum = digest(cx, output).ok_or_else(interrupted)?;
    if file["sha256"] != sum {
        return Err(Outcome::of(
            ItemStatus::Failed,
            "程序包 SHA-256 与官方清单不符，未安装。",
        ));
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
    let root = stage()?;
    let output = root.join(if id == "cli:node" {
        "Node.pkg"
    } else {
        "package"
    });
    let file = &info["file"];
    download_verified(cx, id, file, &output)?;
    check(local(home, id, current).as_ref() == Some(&info["installed"]) && !cx.stopped())?;
    if id == "cli:node" {
        return installer(cx, home, &output);
    }
    let staged = stage_program(cx, home, id, &output, &root, target)?;
    let sum = digest(cx, &staged).ok_or_else(interrupted)?;
    if matches!(id, "cli:unity" | DY_ID) {
        check(file["sha256"] == sum)?;
    }
    let dest = destination(home, id).ok_or_else(interrupted)?;
    let verified = || {
        actual(home, id, target)
            .and_then(|path| digest(cx, &path))
            .as_deref()
            == Some(&sum)
            && installed_version(cx, home, id).as_deref() == Some(target)
            && !cx.stopped()
    };
    if let Some(version) = version_path(home, id, target) {
        let version_parent = version.parent().ok_or_else(interrupted)?;
        check(!version.exists() && !version.is_symlink() && writable(version_parent))?;
        let source = if id == "cli:codex" {
            root.join("unpacked")
        } else {
            staged
        };
        return publish_version(
            &source,
            &version,
            &dest,
            &root.join("current"),
            &info["entry"],
            || {
                !cx.stopped()
                    && local(home, id, current).as_ref() == Some(&info["installed"])
                    && writable(version_parent)
            },
            verified,
        );
    }
    {
        // 保留原文件的一份独立副本，取消时不会改变原入口的硬链接数量。
        let mut original = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&dest)
            .map_err(|_| interrupted())?;
        let mut backup = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o700)
            .open(root.join("previous"))
            .map_err(|_| interrupted())?;
        std::io::copy(&mut original, &mut backup).map_err(|_| interrupted())?;
        backup.sync_all().map_err(|_| interrupted())?;
    }
    check(
        !cx.stopped()
            && actual(home, id, current)
                .and_then(|p| identity(&p))
                .as_ref()
                == Some(&info["installed"]),
    )?;
    fs::rename(staged, &dest).map_err(|_| interrupted())?;
    if !verified() {
        return Err(failed());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codesign_uses_an_inline_requirement_for_every_signed_tool() {
        for id in [
            "cli:bun",
            "cli:claude",
            "cli:codex",
            "cli:kimi",
            "cli:unity",
            "cli:opencode",
            "cli:node",
        ] {
            let rule = signature_requirement(id).unwrap();
            assert!(rule.starts_with("=anchor apple generic and "));
            assert!(rule.contains("identifier \""));
            assert!(rule.contains("certificate leaf[subject.OU] = \""));
        }
    }

    #[test]
    fn bridge_release_has_two_exact_urls_and_one_checksum() {
        let v = "2.3.4";
        let rel = format!("releases/{v}/douyin-interact-bridge-cli_{DY_PLATFORM}");
        let mut m = json!({"name":"douyin-interact-bridge-cli","channel":"release","version":v,
            "binaries":{(DY_PLATFORM):{"url":rel,"size":5000,"sha256":"1".repeat(64)}}});
        let a = bridge_asset(&m, v).unwrap();
        assert_eq!(a["url"], format!("{DY}/{rel}"));
        assert_eq!(a["fallback"], format!("{DY_CDN}{rel}"));
        assert_eq!(a["sha256"], "1".repeat(64));
        assert_eq!(a["size"], 5000);
        assert!(bridge_asset(&m, "2.3.5").is_none());
        for path in [
            "../other",
            "https://other.invalid/malware",
            "releases/2.3.4/other",
        ] {
            m["binaries"][DY_PLATFORM]["url"] = json!(path);
            assert!(bridge_asset(&m, v).is_none());
        }
        m["binaries"][DY_PLATFORM]["url"] = json!(rel);
        m["binaries"][DY_PLATFORM]["sha256"] = json!("invalid");
        assert!(bridge_asset(&m, v).is_none());
    }

    #[cfg(target_os = "macos")]
    fn fixture() -> (PathBuf, PathBuf, PathBuf, PathBuf, Value) {
        let dir = stage().ok().unwrap();
        let (source, version, dest, next) = (
            dir.join("candidate"),
            dir.join("version"),
            dir.join("current"),
            dir.join("next"),
        );
        fs::write(&source, b"new").unwrap();
        fs::write(dir.join("old"), b"old").unwrap();
        symlink("old", &dest).unwrap();
        let old = link_id(&dest).unwrap();
        (source, version, dest, next, old)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_concurrent_release_is_never_overwritten() {
        let (source, version, dest, next, old) = fixture();
        fs::write(&version, b"concurrent").unwrap();
        assert!(publish_version(&source, &version, &dest, &next, &old, || true, || true).is_err());
        assert_eq!(fs::read(&version).unwrap(), b"concurrent");
        assert_eq!(link_id(&dest).as_ref(), Some(&old));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cancellation_or_failed_verification_frees_the_version_slot() {
        for cancel in [true, false] {
            let (source, version, dest, next, old) = fixture();
            let ready = || !cancel || !version.exists();
            let result = publish_version(&source, &version, &dest, &next, &old, ready, || {
                assert!(!cancel);
                assert_eq!(fs::read(&dest).unwrap(), b"new");
                false
            });
            assert!(matches!(
                result,
                Err(Outcome {
                    status: ItemStatus::Skipped,
                    ..
                })
            ));
            assert_eq!(fs::read(&source).unwrap(), b"new");
            assert!(!version.exists());
            assert_eq!(link_id(&dest).as_ref(), Some(&old));
            assert_eq!(fs::read_link(&dest).unwrap(), Path::new("old"));
            assert_eq!(fs::read(&dest).unwrap(), b"old");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rollback_does_not_clobber_a_reused_staging_name() {
        let (source, version, dest, next, old) = fixture();
        let result = publish_version(
            &source,
            &version,
            &dest,
            &next,
            &old,
            || true,
            || {
                fs::write(&source, b"concurrent").unwrap();
                false
            },
        );
        let Err(outcome) = result else {
            panic!("回退失败必须明确报告")
        };
        assert_eq!(outcome.status, ItemStatus::Partial);
        assert!(outcome.message.contains(version.to_str().unwrap()));
        assert_eq!(fs::read(&source).unwrap(), b"concurrent");
        assert_eq!(fs::read(&version).unwrap(), b"new");
        assert_eq!(link_id(&dest).as_ref(), Some(&old));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn publishing_a_directory_preserves_the_original_link_inode() {
        let (file, version, dest, next, old) = fixture();
        let source = file.with_extension("dir");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("payload"), b"new").unwrap();
        assert!(
            publish_version(
                &source,
                &version,
                &dest,
                &next,
                &old,
                || true,
                || dest.join("payload").is_file()
            )
            .is_ok()
        );
        assert_eq!(link_id(&next).as_ref(), Some(&old));
        assert_eq!(fs::read_link(&dest).unwrap(), version);
    }

    #[test]
    fn download_paths_and_hashes_are_constrained() {
        assert!(!safe_entry("/etc/X"));
        assert!(!safe_entry("app/../../attack"));
        assert!(safe_entry("./bin/tool"));
        assert!(valid_hash(&"a".repeat(64)));
        assert!(!valid_hash(&"z".repeat(64)));
        assert!(destination(Path::new("/home"), "cli:../bad").is_none());
        assert!(version_path(Path::new("/home"), "cli:codex", "../x").is_none());
    }
}
