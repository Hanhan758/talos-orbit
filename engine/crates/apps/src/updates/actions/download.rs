//! 同一次任务内的有限重试。只续传本任务新建的文件，跨源/不支持 Range 时从零开始。
//! 传输失败发生在安装前，不把同批其他程序误判为已被修改。
use super::*;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::time::Instant;
use talos_security::fs_guard::{canonical_no_symlink, current_uid};

const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const ATTEMPTS: u8 = 3;

fn url_allowed(url: &str) -> bool {
    let Some((host, path)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else {
        return false;
    };
    if url.len() > 2048
        || path.is_empty()
        || url.contains(['\\', '#', '?', '%'])
        || !url.bytes().all(|b| b.is_ascii_graphic())
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return false;
    }
    if host == "registry.npmjs.org" {
        let Some((name, file)) = path.split_once("/-/") else {
            return false;
        };
        let Some(base) = name.rsplit('/').next() else {
            return false;
        };
        return matches!(
            name,
            "npm"
                | "corepack"
                | "@open-dy/interest-card-cli"
                | "@google/gemini-cli"
                | "@earendil-works/pi-coding-agent"
        ) && file
            .strip_prefix(&format!("{base}-"))
            .and_then(|f| f.strip_suffix(".tgz"))
            .is_some_and(|v| {
                v.split('.').count() == 3
                    && v.split('.')
                        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            });
    }
    !url.contains('@')
        && matches!(
            host,
            "github.com"
                | "downloads.claude.ai"
                | "persistent.oaistatic.com"
                | "downloads.cursor.com"
                | "epicgames-download1.akamaized.net"
                | "dl.google.com"
                | "download.deepseek.com"
                | "creator.douyin.com"
                | "lf-douyin-game-fe.douyinstatic.com"
                | "releases.herdr.dev"
                | "code.kimi.com"
                | "nodejs.org"
                | "static.rust-lang.org"
                | "build.stencil.so"
                | "public-cdn.cloud.unity3d.com"
                | "desktop.docker.com"
        )
}

fn safe_parent(file: &Path) -> Option<bool> {
    let parent = canonical_no_symlink(file.parent()?.to_str()?).ok()?;
    let temp = fs::canonicalize(std::env::temp_dir()).ok()?;
    let mut current = temp.clone();
    for (index, component) in parent.strip_prefix(&temp).ok()?.components().enumerate() {
        current.push(component);
        let m = fs::symlink_metadata(&current).ok()?;
        if !m.is_dir()
            || m.uid() != current_uid()
            || m.mode() & (if index == 0 { 0o077 } else { 0o022 }) != 0
        {
            return None;
        }
    }
    Some(current != temp)
}

fn failure(msg: &str) -> Outcome {
    Outcome::of(ItemStatus::Failed, msg)
}
fn interrupted(settled: bool) -> Outcome {
    if settled {
        Outcome::of(ItemStatus::Cancelled, "下载已取消，未启动安装。")
    } else {
        Outcome {
            settled: false,
            ..Outcome::partial("下载进程尚未退出，已停止后续步骤。")
        }
    }
}
#[derive(Debug, PartialEq)]
enum Decision {
    Done,
    Retry,
    Restart,
    Alternate,
    Fail,
}
fn decision(exit: i32, status: u16, offset: u64, length: u64, range: Option<&str>) -> Decision {
    if length > LIMIT || length < offset {
        return Decision::Fail;
    }
    if matches!(status, 404 | 410) {
        return Decision::Alternate;
    }
    if offset > 0 && (matches!(status, 200 | 416) || exit == 33) {
        return Decision::Restart;
    }
    if exit == 0 && status == 200 && offset == 0 && length > 0 {
        return Decision::Done;
    }
    if status == 206 {
        let parsed = range
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|s| s.split_once('/'))
            .and_then(|(part, total)| {
                let (a, b) = part.split_once('-')?;
                Some((
                    a.parse::<u64>().ok()?,
                    b.parse::<u64>().ok()?,
                    total.parse::<u64>().ok()?,
                ))
            });
        let Some((start, end, total)) = parsed else {
            return Decision::Restart;
        };
        if start != offset || total > LIMIT || end >= total || length > end + 1 || end < start {
            return Decision::Restart;
        }
        if exit == 0 && length == total && end + 1 == total {
            return Decision::Done;
        }
        if exit == 0 && length > offset && length < total {
            return Decision::Retry;
        }
    }
    if matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
        || matches!(exit, 5 | 6 | 7 | 16 | 18 | 28 | 52 | 55 | 56 | 92)
    {
        Decision::Retry
    } else {
        Decision::Fail
    }
}

fn new_target(path: &Path) -> Result<(u64, u64), Outcome> {
    let f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| failure("暂存文件已存在或无法建立，未覆盖已有内容。"))?;
    let m = f.metadata().map_err(|_| failure("无法核实下载文件。"))?;
    Ok((m.dev(), m.ino()))
}
fn length(path: &Path, id: (u64, u64)) -> Result<u64, Outcome> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| {
            m.is_file()
                && m.nlink() == 1
                && m.uid() == current_uid()
                && (m.dev(), m.ino()) == id
                && m.len() <= LIMIT
        })
        .map(|m| m.len())
        .ok_or_else(|| failure("暂存文件已变化或超出大小限制，未安装。"))
}
fn preserve_partial(path: &Path, id: (u64, u64)) -> Result<(u64, u64), Outcome> {
    length(path, id)?;
    let dir = tempfile::Builder::new()
        .prefix("partial-")
        .tempdir_in(path.parent().ok_or_else(|| failure("暂存路径无效。"))?)
        .map_err(|_| failure("无法隔离未完成的下载。"))?
        .keep();
    fs::rename(path, dir.join("partial")).map_err(|_| failure("无法保留未完成的文件。"))?;
    new_target(path)
}

pub(super) fn download(cx: &Context, url: &str, path: &Path) -> Result<(), Outcome> {
    download_with_fallback(cx, url, None, path)
}
pub(super) fn download_with_fallback(
    cx: &Context,
    url: &str,
    fallback: Option<&str>,
    path: &Path,
) -> Result<(), Outcome> {
    if !cx.executing
        || !url_allowed(url)
        || fallback.is_some_and(|u| !url_allowed(u))
        || safe_parent(path) != Some(true)
    {
        return Err(failure("下载来源或私有暂存目录未通过核验。"));
    }
    if cx.stopped() {
        return Err(interrupted(true));
    }
    transfer(cx, url, fallback, path, new_target(path)?)
}

fn transfer(
    cx: &Context,
    url: &str,
    fallback: Option<&str>,
    path: &Path,
    mut id: (u64, u64),
) -> Result<(), Outcome> {
    let deadline = Instant::now() + cx.remaining().min(Duration::from_secs(900));
    let mut attempts = 0;
    let mut last = (0, 0);
    let mut if_range = None::<String>;
    for (source, link) in std::iter::once(url).chain(fallback).enumerate() {
        if source != 0 {
            if length(path, id)? > 0 {
                id = preserve_partial(path, id)?;
            }
            if_range = None;
        }
        for n in 0..ATTEMPTS {
            if cx.stopped() {
                return Err(interrupted(true));
            }
            if n > 0 {
                for _ in 0..(5 * n) {
                    if cx.stopped() {
                        return Err(interrupted(true));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            let budget = deadline.saturating_duration_since(Instant::now());
            if budget < Duration::from_secs(1) {
                return Err(failure("下载达到总时限，尚未修改软件。"));
            }
            let offset = length(path, id)?;
            let mut cmd = Command::new("/usr/bin/curl");
            cmd.env_clear().current_dir("/").args([
                "-q",
                "--silent",
                "--fail",
                "--globoff",
                "--location",
                "--max-redirs",
                "5",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--speed-limit",
                "1024",
                "--speed-time",
                "45",
                "--dump-header",
                "-",
                "--write-out",
                "\n%{http_code}",
                "--max-filesize",
                &(LIMIT - offset).to_string(),
                "--max-time",
                &budget.as_secs().to_string(),
            ]);
            if offset > 0 {
                cmd.args(["--continue-at", &offset.to_string()]);
                if let Some(tag) = &if_range {
                    cmd.args(["--header", &format!("If-Range: {tag}")]);
                }
            }
            cmd.arg("--output").arg(path).args(["--url", link]);
            attempts += 1;
            let out = match run_supervised(&mut cmd, budget, &cx.cancel) {
                Ok(SupervisedOutput::Finished(out)) => out,
                Ok(SupervisedOutput::Cancelled { settled }) => return Err(interrupted(settled)),
                Ok(SupervisedOutput::TimedOut { settled: true }) => {
                    return Err(failure("下载超时，未安装。"));
                }
                Ok(SupervisedOutput::TimedOut { settled: false }) | Err(_) => {
                    return Err(interrupted(false));
                }
            };
            let headers = String::from_utf8_lossy(&out.stdout);
            let http = headers
                .lines()
                .next_back()
                .and_then(|l| l.trim().parse().ok())
                .unwrap_or(0);
            let field = |key: &str| {
                headers
                    .lines()
                    .rev()
                    .take_while(|l| !l.starts_with("HTTP/"))
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case(key).then(|| v.trim())
                    })
            };
            let etag = field("etag").filter(|t| {
                t.starts_with('"')
                    && t.ends_with('"')
                    && t.len() <= 128
                    && t.bytes().all(|b| b.is_ascii_graphic())
            });
            let changed = offset > 0 && if_range.as_deref().zip(etag).is_some_and(|(a, b)| a != b);
            if offset == 0 {
                if_range = etag.map(str::to_owned);
            }
            let len = length(path, id)?;
            last = (out.status.code().unwrap_or(-1), http);
            let next = if changed {
                Decision::Restart
            } else {
                decision(last.0, http, offset, len, field("content-range"))
            };
            if cx.stopped() {
                return Err(interrupted(true));
            }
            match next {
                Decision::Done => return Ok(()),
                Decision::Fail => {
                    return Err(failure(&format!(
                        "下载失败（HTTP {http}，curl {}）。未进入安装，原程序未改动。",
                        last.0
                    )));
                }
                Decision::Alternate => break,
                Decision::Restart => {
                    id = preserve_partial(path, id)?;
                    if_range = None;
                }
                Decision::Retry => {}
            }
        }
    }
    Err(failure(&format!(
        "下载未完成（共 {attempts} 次，HTTP {}，curl {}）。已保留暂存文件，未安装。",
        last.1, last.0
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_names_are_allowed_only_on_the_public_registry() {
        for name in [
            "@open-dy/interest-card-cli",
            "@earendil-works/pi-coding-agent",
            "@google/gemini-cli",
            "npm",
            "corepack",
        ] {
            let base = name.rsplit('/').next().unwrap();
            assert!(url_allowed(&format!(
                "https://registry.npmjs.org/{name}/-/{base}-1.2.3.tgz"
            )));
        }
        for bad in [
            "https://registry.npmjs.org@bad.test/npm/-/npm-1.2.3.tgz",
            "https://user@github.com/file",
            "https://github.com/../other",
            "https://registry.npmjs.org/@open-dy/a/-/a-1.2.3.tgz",
            "http://github.com/file",
            "https://github.com/a@b",
        ] {
            assert!(!url_allowed(bad));
        }
    }
    #[test]
    fn bounded_resume_and_http_classification() {
        assert_eq!(decision(18, 200, 0, 40, None), Decision::Retry);
        assert_eq!(
            decision(0, 206, 40, 100, Some("bytes 40-99/100")),
            Decision::Done
        );
        assert_eq!(
            decision(0, 206, 40, 100, Some("bytes 30-99/100")),
            Decision::Restart
        );
        assert_eq!(decision(33, 200, 40, 40, None), Decision::Restart);
        assert_eq!(decision(22, 404, 0, 0, None), Decision::Alternate);
        assert_eq!(decision(22, 403, 0, 0, None), Decision::Fail);
        assert_eq!(decision(60, 0, 0, 0, None), Decision::Fail);
        assert_eq!(failure("network").status, ItemStatus::Failed);
        assert_eq!(interrupted(true).status, ItemStatus::Cancelled);
        assert!(!interrupted(false).settled);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    #[ignore = "需显式指定已保留的安装介质和原始清单，仅下载到系统临时目录"]
    fn verified_resume_and_scoped_npm() {
        let base = PathBuf::from(std::env::var_os("ORBIT_QA_UPGRADE").unwrap());
        let partial = PathBuf::from(std::env::var_os("ORBIT_QA_PARTIAL").unwrap());
        let manifest: Value =
            serde_json::from_slice(&fs::read(base.join("first.json")).unwrap()).unwrap();
        let by_id = |id: &str| {
            &manifest["data"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["metadata"]["updateId"] == id)
                .unwrap()["metadata"]
        };
        let dir = tempfile::Builder::new()
            .prefix("orbit-resume-test-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap()
            .keep()
            .canonicalize()
            .unwrap();
        let dest = dir.join("resume.dmg");
        let id = new_target(&dest).unwrap_or_else(|e| panic!("{}", e.message));
        let mut output = fs::OpenOptions::new().append(true).open(&dest).unwrap();
        let n = std::io::copy(&mut fs::File::open(partial).unwrap(), &mut output).unwrap();
        output.flush().unwrap();
        drop(output);
        let cx = Context::execution(&Arc::new(AtomicBool::new(false)));
        let url = by_id("com.epicgames.EpicGamesLauncher")["binding"]["url"]
            .as_str()
            .unwrap();
        assert!(url.starts_with(
            "https://epicgames-download1.akamaized.net/Builds/UnrealEngineLauncher/Installers/Mac/"
        ));
        transfer(&cx, url, None, &dest, id).unwrap_or_else(|e| panic!("{}", e.message));
        let total = fs::metadata(&dest).unwrap().len();
        let reference = base.join(dest_url_name(url));
        assert!(n > 0 && n < total);
        let hash = |p: &Path| {
            let mut digest = Sha256::new();
            std::io::copy(&mut fs::File::open(p).unwrap(), &mut digest).unwrap();
            hex::encode(digest.finalize())
        };
        assert_eq!(hash(&dest), hash(&reference));
        println!(
            "Epic: {n} -> {total}, resumed on same inode: {}, sha256 {}. {}",
            fs::metadata(&dest).unwrap().ino() == id.1,
            hash(&dest),
            dir.display()
        );
        for name in [
            "@google/gemini-cli",
            "@earendil-works/pi-coding-agent",
            "@open-dy/interest-card-cli",
        ] {
            let prefix = if name.starts_with("@open-dy") {
                "js:system:"
            } else {
                "js:local:"
            };
            let m = by_id(&format!("{prefix}{name}"));
            let b = &m["binding"];
            let sri = b["integrity"]
                .as_str()
                .or_else(|| b["packages"][0][1].as_str())
                .unwrap();
            let target = m["targetVersion"].as_str().unwrap();
            let (p, _) = super::super::npm_tarball(&cx, name, target, sri)
                .unwrap_or_else(|e| panic!("{}", e.message));
            println!(
                "{name} {target} SRI verified, {} bytes",
                fs::metadata(p).unwrap().len()
            );
        }
    }
    fn dest_url_name(url: &str) -> &str {
        let file = url.rsplit('/').next().unwrap();
        assert!(file.starts_with("EpicInstaller-") && file.ends_with(".dmg"));
        file
    }
}
