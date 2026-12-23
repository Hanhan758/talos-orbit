//! 仅在执行态工作。所有候选在系统私有临时目录中准备，原子交换后旧包仍在同一位置。
use super::*;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

fn private_stage() -> Result<PathBuf, Outcome> {
    let dir = tempfile::Builder::new()
        .prefix("orbit-app-")
        .permissions(fs::Permissions::from_mode(0o700))
        .disable_cleanup(true)
        .tempdir()
        .map_err(|_| Outcome::skip("无法创建私有应用暂存目录。"))?
        .keep();
    fs::canonicalize(dir).map_err(|_| Outcome::skip("无法核验暂存目录。"))
}

// 根目录必须只含一个真实应用目录。拒绝链接、指向包外的 plist、重名和读取错误。
// 厂商可以更改分发文件名，不能据此推断身份或决定最终写入路径。
fn only_app(root: &Path) -> Result<PathBuf, Outcome> {
    let invalid = || Outcome::of(ItemStatus::Failed, "安装介质必须包含唯一的顶层应用目录。");
    let mut found = None;
    for entry in fs::read_dir(root).map_err(|_| invalid())? {
        let entry = entry.map_err(|_| invalid())?;
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("app"))
        {
            continue;
        }
        if found.is_some() || !entry.file_type().is_ok_and(|m| m.is_dir()) {
            return Err(invalid());
        }
        found = Some(path);
    }
    found.ok_or_else(invalid)
}

fn verify_bundle(
    cx: &Context,
    path: &Path,
    app: &App,
    target: &str,
    strict: bool,
) -> Result<(), Outcome> {
    let reject = || {
        Outcome::of(
            ItemStatus::Failed,
            "Bundle ID、目标版本、系统要求或可执行文件不匹配，未安装。",
        )
    };
    let (version, info) = bundle(path, app.id).ok_or_else(reject)?;
    if version != target
        || info.get("LSMinimumSystemVersion").is_some_and(|min| {
            !matches!(
                min.as_string().and_then(|s| compare(&cx.os_version, s)),
                Some(std::cmp::Ordering::Equal | std::cmp::Ordering::Greater)
            )
        })
    {
        return Err(reject());
    }
    let executable = info
        .get("CFBundleExecutable")
        .and_then(|v| v.as_string())
        .filter(|name| !name.contains('/') && !matches!(*name, "" | "." | ".."))
        .ok_or_else(reject)?;
    let bin = path.join("Contents/MacOS").join(executable);
    let bin = canonical_no_symlink(bin.to_str().ok_or_else(reject)?).map_err(|_| reject())?;
    if !bin.is_file() {
        return Err(reject());
    }
    stage_action(
        cx,
        system("/usr/bin/lipo")
            .arg(&bin)
            .args(["-verify_arch", "arm64"]),
        30,
        "安装包缺少 Apple 芯片架构",
    )?;
    stage_action(
        cx,
        &mut signature_command(path, app, strict, true),
        180,
        "应用签名、团队或嵌套代码校验失败",
    )?;
    let mut assess = system("/usr/sbin/spctl");
    assess
        .args(["--assess", "--type", "execute", "--verbose=4"])
        .arg(path);
    if !cx.executing || cx.stopped() {
        return Err(Outcome::partial("已取消或超时，未变更原应用。"));
    }
    let check = run_supervised(
        &mut assess,
        Duration::from_secs(90).min(cx.remaining()),
        &cx.cancel,
    );
    match check {
        Ok(SupervisedOutput::Finished(o))
            if o.status.success()
                && String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .any(|s| s.trim() == "source=Notarized Developer ID") =>
        {
            Ok(())
        }
        Ok(SupervisedOutput::Cancelled { settled } | SupervisedOutput::TimedOut { settled }) => {
            Err(staging_error(
                cx,
                Outcome {
                    settled,
                    ..Outcome::partial("公证核验已取消或超时。")
                },
                "公证核验超时",
            ))
        }
        Ok(SupervisedOutput::Finished(_)) => Err(Outcome::of(
            ItemStatus::Failed,
            "未能核实 Gatekeeper 接受的开发者公证。",
        )),
        Err(_) => Err(Outcome {
            settled: false,
            ..Outcome::partial("无法确认公证检查进程已退出。")
        }),
    }
}

fn copy_candidate(
    cx: &Context,
    source: &Path,
    stage: &Path,
    app: &App,
) -> Result<PathBuf, Outcome> {
    let candidate = stage.join(app.file);
    if !fs::symlink_metadata(&candidate).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Err(Outcome::skip("暂存目标已存在或不可检查。"));
    }
    // 不改动原件或清理属性。映像可带 Finder 布局信息，复制代码时显式保留隔离信息。
    stage_action(
        cx,
        system("/usr/bin/ditto")
            .args(["--norsrc", "--qtn"])
            .arg(source)
            .arg(&candidate),
        240,
        "复制已签名的应用失败",
    )?;
    Ok(candidate)
}

fn unpack_dmg(
    cx: &Context,
    file: &Path,
    stage: &Path,
    app: &App,
    target: &str,
) -> Result<PathBuf, Outcome> {
    let mount = stage.join("image");
    fs::create_dir(&mount).map_err(|_| Outcome::skip("无法创建挂载目录。"))?;
    let mut attach = system("/usr/bin/hdiutil");
    attach
        .args([
            "attach",
            "-readonly",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(file);
    let mounted = stage_action(cx, &mut attach, 120, "只读挂载失败");
    let present = fs::metadata(&mount)
        .ok()
        .zip(fs::metadata(stage).ok())
        .is_some_and(|(a, b)| a.dev() != b.dev());
    if !present {
        mounted?;
        return Err(Outcome::skip("未检测到预期的只读磁盘映像。"));
    }
    let copied = mounted.and_then(|()| {
        let source = only_app(&mount)?;
        // 原件先核验完整签名链、团队、身份、版本与公证；暂存副本另做严格模式校验。
        verify_bundle(cx, &source, app, target, false)?;
        copy_candidate(cx, &source, stage, app)
    });
    // 即使用户取消，也只正常推出本次私有目录中的挂载，不使用强制卸载。
    let cleanup = Context::execution(&Arc::new(AtomicBool::new(false)));
    if let Err(out) = run_action(
        &cleanup,
        system("/usr/bin/hdiutil").arg("detach").arg(&mount),
        45,
    ) {
        let settled = out.settled && copied.as_ref().err().is_none_or(|e| e.settled);
        let msg = format!("未能卸载本次临时只读映像 {}", mount.display());
        return Err(staging_error(
            cx,
            Outcome {
                settled,
                message: msg.clone(),
                ..out
            },
            &msg,
        ));
    }
    copied
}

fn stage_bundle(
    cx: &Context,
    stage: &Path,
    file: &Path,
    app: &App,
    target: &str,
) -> Result<PathBuf, Outcome> {
    if !cx.executing || cx.stopped() {
        return Err(Outcome::skip("当前无法准备安装介质。"));
    }
    let candidate = match file.extension().and_then(|v| v.to_str()) {
        Some("dmg") => unpack_dmg(cx, file, stage, app, target)?,
        Some("zip") => {
            let dest = stage.join("unpacked");
            fs::create_dir(&dest).map_err(|_| Outcome::skip("无法创建解包目录。"))?;
            // bsdtar 默认防止路径穿越，-k 禁止覆盖已有文件。
            stage_action(
                cx,
                system("/usr/bin/tar")
                    .arg("-xkf")
                    .arg(file)
                    .arg("-C")
                    .arg(&dest)
                    .args(["--no-same-owner", "--no-same-permissions"]),
                240,
                "官方压缩包解包失败",
            )?;
            let source = only_app(&dest)?;
            if source.file_name().is_some_and(|n| n == app.file) {
                source
            } else {
                verify_bundle(cx, &source, app, target, true)?;
                copy_candidate(cx, &source, stage, app)?
            }
        }
        _ => return Err(Outcome::skip("未识别的应用安装介质。")),
    };
    verify_bundle(cx, &candidate, app, target, true)?;
    Ok(candidate)
}

#[cfg(target_os = "macos")]
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    fn parent(p: &Path) -> std::io::Result<(fs::File, CString)> {
        let Some((dir, leaf)) = p.parent().zip(p.file_name()) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        let parent = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(dir)?;
        Ok((parent, CString::new(leaf.as_encoded_bytes())?))
    }
    let (ad, an) = parent(a)?;
    let (bd, bn) = parent(b)?;
    // SAFETY: 两个父目录的 fd 和以 NUL 结尾的叶名称在系统调用返回前均保持有效。
    let rc = unsafe {
        libc::renameatx_np(
            ad.as_raw_fd(),
            an.as_ptr(),
            bd.as_raw_fd(),
            bn.as_ptr(),
            libc::RENAME_SWAP,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn exchange(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn ready(path: &Path, expected: &Value, finder: bool) -> bool {
    identity(path).as_ref() == Some(expected)
        && !running(path)
        && (finder || (writable(path) && path.parent().is_some_and(writable)))
}

fn matching_pair(path: &Path, candidate: &Path, live: &Value, stage: &Value) -> bool {
    identity(path).as_ref() == Some(live) && identity(candidate).as_ref() == Some(stage)
}

fn restore(path: &Path, candidate: &Path, old: &Value, new: &Value) -> bool {
    !running(path)
        && matching_pair(path, candidate, new, old)
        && exchange(path, candidate).is_ok()
        && matching_pair(path, candidate, old, new)
}

pub(super) fn replace(cx: &Context, app: &App, path: &Path, b: &Value) -> Result<Outcome, Outcome> {
    let finder = b["route"] == "finder";
    if !cx.executing || cx.stopped() || !ready(path, &b["installed"], finder) {
        return Err(Outcome::skip("请先退出应用，确认应用管理权限并重新检查。"));
    }
    let target = b["target"].as_str().unwrap_or_default();
    let Some(asset) = package::resolve(
        cx,
        app,
        target,
        b["releaseFeed"].as_str().unwrap_or_default(),
        b["current"].as_str().unwrap_or_default(),
    ) else {
        return Err(Outcome::skip("未能再次确认官方安装包。"));
    };
    if b["url"] != asset.url
        || b["sha256"] != json!(asset.sha256)
        || b["sha512"] != json!(asset.sha512)
        || b["step"] != json!(asset.step)
        || (!finder && (asset.step.is_some() || app.id == DOCKER))
    {
        return Err(Outcome::skip(
            "安装包地址、摘要或厂商过渡版本已变化，请刷新。",
        ));
    }
    let expected = asset.step.as_deref().unwrap_or(target);
    if compare(b["current"].as_str().unwrap_or_default(), expected)
        != Some(std::cmp::Ordering::Less)
        || !matches!(
            compare(expected, target),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        )
    {
        return Err(Outcome::skip("厂商分步安装版本不适用于当前应用。"));
    }
    let stage = private_stage()?;
    let dev = |p: &Path| fs::symlink_metadata(p).ok().map(|m| m.dev());
    if !finder && dev(path) != dev(&stage) {
        return Err(Outcome::skip("应用与系统暂存目录不在同一卷，未下载。"));
    }
    let file = stage.join(match asset.url.split('?').next().unwrap_or_default() {
        s if s.ends_with(".dmg") => "release.dmg",
        s if s.ends_with(".zip") => "release.zip",
        _ => return Err(Outcome::skip("安装介质不是已支持的 ZIP 或 DMG。")),
    });
    download(cx, &asset.url, &file)?;
    if !package::verify_file(&file, &asset) {
        return Err(Outcome::skip("官方包摘要不匹配，未变更应用。"));
    }
    let candidate = stage_bundle(cx, &stage, &file, app, expected)?;
    let next = identity(&candidate).ok_or_else(|| Outcome::skip("暂存应用身份无效。"))?;
    if !valid_signature(cx, path, app, false, false)
        || !bundle(path, app.id).is_some_and(|(v, _)| b["current"] == v)
        || !ready(path, &b["installed"], finder)
        || identity(&candidate).as_ref() != Some(&next)
        || cx.stopped()
    {
        return Err(Outcome::skip(
            "执行前应用状态变化或检查已取消，没有替换应用。",
        ));
    }
    if finder {
        stage_action(
            cx,
            system("/usr/bin/open").arg("-R").arg(&candidate),
            30,
            "无法在访达中显示已验证的候选应用",
        )?;
        return Ok(Outcome::handoff(&format!(
            "已在访达显示核验通过的 {expected} 版，原件保持不变。请手动完成后再次检查。候选路径为 {}",
            candidate.display()
        )));
    }
    exchange(path, &candidate)
        .map_err(|_| Outcome::skip("系统拒绝同卷原子交换，原应用保持不变。"))?;
    if matching_pair(path, &candidate, &next, &b["installed"])
        && bundle(path, app.id).is_some_and(|(v, _)| v == target)
        && valid_signature(cx, path, app, true, true)
    {
        return Ok(Outcome::success(&format!(
            "已核验目标版本及签名。旧版暂存于 {}。",
            candidate.display()
        )));
    }
    if restore(path, &candidate, &b["installed"], &next) {
        if !cx.stopped()
            && bundle(path, app.id).is_some_and(|(v, _)| v == b["current"])
            && valid_signature(cx, path, app, false, false)
        {
            return Err(Outcome::of(
                ItemStatus::Failed,
                "替换后复核未通过，已原子换回旧版并复核版本和签名。",
            ));
        }
        return Err(Outcome::partial("替换后复核未通过，已原子换回旧版。"));
    }
    Err(Outcome::partial(&format!(
        "替换后无法确认应用状态，请核对应用和备份 {}。",
        candidate.display()
    )))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn candidates_must_be_unique_top_level_directories() {
        let root = private_stage().ok().unwrap();
        assert!(only_app(&root).is_err());
        let renamed = root.join("Renamed.app");
        fs::create_dir(&renamed).unwrap();
        fs::create_dir(renamed.join("Nested.app")).unwrap();
        assert_eq!(only_app(&root).ok().as_ref(), Some(&renamed));
        fs::create_dir(root.join("Other.APP")).unwrap();
        assert!(only_app(&root).is_err());
        let linked = private_stage().ok().unwrap();
        std::os::unix::fs::symlink(&renamed, linked.join("App.app")).unwrap();
        assert!(only_app(&linked).is_err());
    }

    #[test]
    fn settled_failure_before_install_does_not_interrupt_other_updates() {
        let cancel = Arc::new(AtomicBool::new(false));
        let cx = Context::execution(&cancel);
        let error = || Outcome::partial("解包失败");
        assert_eq!(
            staging_error(&cx, error(), "解包失败").status,
            ItemStatus::Failed
        );
        let pending = staging_error(
            &cx,
            Outcome {
                settled: false,
                ..error()
            },
            "未确认进程状态",
        );
        assert!(!pending.settled && pending.status == ItemStatus::Partial);
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            staging_error(&cx, error(), "取消").status,
            ItemStatus::Partial
        );
    }

    // 需要本机已有的厂商签名介质与 Gatekeeper。只进入暂存阶段，绝不替换、交接或启动应用。
    #[test]
    #[ignore = "需要指定 ORBIT_TEST_MEDIA、ORBIT_TEST_BUNDLE 和 ORBIT_TEST_VERSION"]
    fn replay_signed_media_without_installing() {
        let media = PathBuf::from(std::env::var_os("ORBIT_TEST_MEDIA").unwrap());
        let id = std::env::var("ORBIT_TEST_BUNDLE").unwrap();
        let target = std::env::var("ORBIT_TEST_VERSION").unwrap();
        let app = product(&id).unwrap();
        let stage = private_stage().ok().unwrap();
        let cx = Context::execution(&Arc::new(AtomicBool::new(false)));
        let staged = stage_bundle(&cx, &stage, &media, &app, &target)
            .unwrap_or_else(|e| panic!("{}: {}", stage.display(), e.message));
        assert_eq!(staged.file_name().unwrap(), app.file);
        assert!(staged.starts_with(&stage));
        assert_eq!(bundle(&staged, &id).unwrap().0, target);
        assert!(identity(&staged).is_some());
        if stage.join("image").exists() {
            assert_eq!(
                fs::metadata(stage.join("image")).unwrap().dev(),
                fs::metadata(&stage).unwrap().dev()
            );
        }
        println!("{} {} {}", id, target, staged.display());
    }

    #[test]
    fn exchange_preserves_both_directories_and_can_reverse() {
        let base = private_stage().ok().unwrap();
        let old = base.join("old.app");
        let new = base.join("new.app");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        let (a, b) = (identity(&old), identity(&new));
        assert_ne!(a, b);
        exchange(&old, &new).unwrap();
        assert_eq!(identity(&old), b);
        assert_eq!(identity(&new), a);
        assert!(!restore(&old, &new, &Value::Null, b.as_ref().unwrap()));
        assert!(restore(
            &old,
            &new,
            a.as_ref().unwrap(),
            b.as_ref().unwrap()
        ));
        assert_eq!(identity(&old), a);
        assert_eq!(identity(&new), b);
        assert!(exchange(&old, &base.join("absent")).is_err());
        assert_eq!(identity(&old), a);
    }
}
