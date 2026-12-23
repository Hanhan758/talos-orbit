//! 应用安装路径、签名身份和发行源均由内置规则确定。计划本身不指定可执行程序。
use super::*;
use std::ffi::CString;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use talos_security::fs_guard::{canonical_no_symlink, current_uid};

mod install;
mod package;
pub(super) use package::{download, download_with_fallback};

const EPIC: &str = "com.epicgames.EpicGamesLauncher";
const DOCKER: &str = "com.docker.docker";
const TAILSCALE: &str = "io.tailscale.ipn.macsys";
const UE: &str = "com.epicgames.UnrealEditor:";

struct App {
    id: &'static str,
    file: &'static str,
    team: &'static str,
}

fn product(id: &str) -> Option<App> {
    let (id, file, team) = match id {
        "com.openai.codex" => ("com.openai.codex", "ChatGPT.app", "2DC432GLL2"),
        "com.anthropic.claudefordesktop" => {
            ("com.anthropic.claudefordesktop", "Claude.app", "Q6L2SF6YDW")
        }
        "com.todesktop.230313mzl4w4u92" => {
            ("com.todesktop.230313mzl4w4u92", "Cursor.app", "VDXQ22DGB9")
        }
        "com.deepseek.dsh" => ("com.deepseek.dsh", "DeepSeek Harness.app", "NAN929V4UM"),
        DOCKER => (DOCKER, "Docker.app", "9BNSXJN65R"),
        EPIC => (EPIC, "Epic Games Launcher.app", "96DBZ92D3Y"),
        "com.google.GeminiMacOS" => ("com.google.GeminiMacOS", "Gemini.app", "EQHXZ8M8AV"),
        "com.google.Chrome" => ("com.google.Chrome", "Google Chrome.app", "EQHXZ8M8AV"),
        "com.anysphere.sand" => ("com.anysphere.sand", "Grok Bot.app", "DCNK4UB866"),
        "com.yetone.magpie" => ("com.yetone.magpie", "magpie.app", "LY7MVTUDZG"),
        TAILSCALE => (TAILSCALE, "Tailscale.app", "W5364U7YZB"),
        "so.stencil.tern" => ("so.stencil.tern", "Tern.app", "VTLHGQC72S"),
        "com.voicestudio.desktop" => ("com.voicestudio.desktop", "VoiceStudio.app", "CR8M2NTH2K"),
        _ if id.starts_with(UE) => return product(EPIC),
        _ => return None,
    };
    Some(App { id, file, team })
}

fn system(tool: &str) -> Command {
    let mut cmd = Command::new(tool);
    cmd.env_clear()
        .current_dir("/")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    cmd
}

fn running(path: &Path) -> bool {
    let paths = crate::running_executable_paths();
    paths.is_empty() || paths.iter().any(|p| Path::new(p).starts_with(path))
}

fn writable(path: &Path) -> bool {
    let Ok(c_path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: c_path 在只读 access 调用期间有效。
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

fn bundle(path: &Path, id: &str) -> Option<(String, plist::Dictionary)> {
    let file = canonical_no_symlink(path.join("Contents/Info.plist").to_str()?).ok()?;
    let dict = plist::Value::from_file(file).ok()?.into_dictionary()?;
    if dict.get("CFBundleIdentifier")?.as_string()? != id {
        return None;
    }
    let version = dict
        .get("CFBundleShortVersionString")?
        .as_string()?
        .trim()
        .to_owned();
    (!version.is_empty()).then_some((version, dict))
}

fn identity(path: &Path) -> Option<Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() || ![current_uid(), 0].contains(&meta.uid()) {
        return None;
    }
    // inode 比 JSON 的浮点精度范围大，跨 Swift / Rust 传递时使用十进制字符串。
    Some(json!({"device":meta.dev().to_string(),"inode":meta.ino().to_string()}))
}

fn signature_command(path: &Path, app: &App, strict: bool, deep: bool) -> Command {
    let req = format!(
        "=anchor apple generic and identifier \"{}\" and certificate leaf[subject.OU] = \"{}\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists",
        app.id, app.team
    );
    let mut cmd = system("/usr/bin/codesign");
    cmd.arg("--verify");
    if strict {
        cmd.arg("--strict");
    }
    if deep {
        cmd.arg("--deep");
    }
    cmd.arg("--requirement").arg(req).arg(path);
    cmd
}

fn valid_signature(cx: &Context, path: &Path, app: &App, strict: bool, deep: bool) -> bool {
    cx.run(
        &mut signature_command(path, app, strict, deep),
        if deep { 180 } else { 25 },
    )
    .is_some()
}

fn engine_path(home: &Path, id: &str, current: &str) -> Option<PathBuf> {
    let branch = id.strip_prefix(UE)?;
    let (major, minor) = branch.split_once('.')?;
    if format!(
        "{}.{}",
        major.parse::<u16>().ok()?,
        minor.parse::<u16>().ok()?
    ) != branch
        || !current.starts_with(&format!("{branch}."))
    {
        return None;
    }
    let path = home
        .parent()?
        .join("Shared/Epic Games")
        .join(format!("UE_{branch}/Engine/Binaries/Mac/UnrealEditor.app"));
    (bundle(&path, "com.epicgames.UnrealEditor")?.0 == current).then_some(path)
}

pub(super) fn prepare(cx: &Context, f: &Finding, home: &Path) -> Option<Route> {
    let app = product(&f.id)?;
    let path = Path::new("/Applications").join(app.file);
    let Some((version, _)) = bundle(&path, app.id) else {
        return Some(Route::blocked(
            "未找到路径与 Bundle ID 一致的正式应用副本。",
        ));
    };
    let engine = f.id.starts_with(UE);
    let mut binding = json!({"bundleId":f.id,"current":f.current,"target":f.target,
        "team":app.team,"path":path,"installed":identity(&path),"installedVersion":version});
    if binding["installed"].is_null() || (!engine && f.current != version) {
        return Some(Route::blocked("应用身份、所有者或已安装版本与清单不符。"));
    }
    let strict = valid_signature(cx, &path, &app, true, false);
    if !strict && !valid_signature(cx, &path, &app, false, false) {
        return Some(Route::blocked(
            "未能验证既有应用的 Developer ID、签名和团队。",
        ));
    }
    let note = if strict {
        ""
    } else {
        "既有应用开发者签名有效，严格检查未通过（可能含 Finder 扩展属性）。"
    };
    if engine {
        let Some(editor) = engine_path(home, &f.id, &f.current) else {
            return Some(Route::blocked("未找到对应分支的 Unreal Editor 安装。"));
        };
        binding["editor"] = identity(&editor)?;
        binding["route"] = json!("epic");
        return Some(
            Route::new(
                "desktop",
                &format!(
                    "{note}由 Epic Games Launcher 管理，请在虚幻引擎库中确认对应分支的热修复。"
                ),
                binding,
            )
            .interactive(),
        );
    }
    if app.id == TAILSCALE {
        binding["route"] = json!("tailscale");
        return Some(
            Route::new(
                "desktop",
                "交接 Tailscale 独立版官方更新器，请确认目标版本。更新可能中断连接或要求系统授权。",
                binding,
            )
            .interactive(),
        );
    }
    let Some(asset) = package::resolve(cx, &app, &f.target, &f.source, &f.current) else {
        return Some(Route::blocked(
            "未获得版本、平台和官方来源均匹配的安装包信息。",
        ));
    };
    let no_write = !writable(&path) || !writable(Path::new("/Applications"));
    let finder = app.id == DOCKER || no_write || asset.step.is_some();
    binding["route"] = json!(if finder { "finder" } else { "bundle" });
    binding["releaseFeed"] = json!(f.source);
    binding["url"] = json!(asset.url);
    binding["sha256"] = json!(asset.sha256);
    binding["sha512"] = json!(asset.sha512);
    binding["step"] = json!(asset.step);
    let mut conditions = vec![];
    if cx.running().is_empty() {
        conditions.push("未能读取进程状态，请刷新重试。");
    } else if cx.running().iter().any(|p| Path::new(p).starts_with(&path)) {
        conditions.push("须先退出应用及辅助进程。");
    }
    let route = if finder {
        let why = if app.id == DOCKER {
            "Docker Desktop 的系统组件由厂商管理。"
        } else if no_write {
            "当前没有应用管理写权限。"
        } else {
            ""
        };
        let step = asset
            .step
            .as_deref()
            .map(|v| format!("厂商当前提供 {v}，手动完成后请再次检查。"))
            .unwrap_or_default();
        let detail = format!(
            "{note}{why}{step}单项确认后下载并严格验证官方应用，仅在访达中显示候选，保留现有应用。"
        );
        Route::new("desktop", &detail, binding).interactive()
    } else {
        Route::new(
            "desktop",
            &format!(
                "{note}核验官方包签名、团队、版本及系统兼容性，同卷交换并在系统临时目录保留旧版。"
            ),
            binding,
        )
    };
    Some(if conditions.is_empty() {
        route
    } else {
        route.condition(&conditions.join(""))
    })
}

pub(super) fn execute(cx: &Context, item: &PlanItem, home: &Path) -> Outcome {
    let b = &item.metadata["binding"];
    let id = b["bundleId"].as_str().unwrap_or_default();
    let Some(app) = product(id) else {
        return Outcome::skip("应用更新身份无效。");
    };
    let path = Path::new("/Applications").join(app.file);
    let current = b["current"].as_str().unwrap_or_default();
    let target = b["target"].as_str().unwrap_or_default();
    if item.metadata["updateId"] != id
        || b["team"] != app.team
        || b["path"] != json!(path)
        || b["current"] != item.metadata["currentVersion"]
        || b["target"] != item.metadata["targetVersion"]
        || super::super::compare(current, target) != Some(std::cmp::Ordering::Less)
        || identity(&path).as_ref() != Some(&b["installed"])
        || !bundle(&path, app.id).is_some_and(|(v, _)| b["installedVersion"] == v)
        || !valid_signature(cx, &path, &app, false, false)
    {
        return Outcome::skip("应用签名、路径或版本已变化，未执行。");
    }
    if id.starts_with(UE) {
        if b["route"] != "epic"
            || engine_path(home, id, current)
                .and_then(|p| identity(&p))
                .as_ref()
                != Some(&b["editor"])
        {
            return Outcome::skip("Unreal Engine 实际安装分支已变化。");
        }
        return match run_action(cx, system("/usr/bin/open").arg(&path), 30) {
            Ok(()) => {
                Outcome::handoff("已交接 Epic Games Launcher，请在引擎库内更新对应分支并重新检查。")
            }
            Err(out) => out,
        };
    }
    if b["installedVersion"] != current {
        return Outcome::skip("应用当前版本不符。");
    }
    if app.id == TAILSCALE && b["route"] == "tailscale" {
        let mut cmd = system(
            path.join("Contents/MacOS/Tailscale")
                .to_str()
                .unwrap_or_default(),
        );
        // macOS 独立版由客户端处理 update 并唤起图形界面，不静默接受安装。
        if let Err(out) = run_action(cx, cmd.arg("update"), 600) {
            return out;
        }
        if bundle(&path, app.id).is_some_and(|(v, _)| v == target)
            && valid_signature(cx, &path, &app, true, true)
        {
            return Outcome::success("已核验 Tailscale 更新后的签名及目标版本。");
        }
        return Outcome::handoff(
            "已调用 Tailscale 更新器，尚未核验目标版本，请在客户端确认并复查。",
        );
    }
    let finder = b["route"] == "finder";
    if app.id == TAILSCALE
        || (finder && item.metadata["actionKind"] != "interactive")
        || (!finder
            && (b["route"] != "bundle"
                || app.id == DOCKER
                || !b["step"].is_null()
                || item.metadata["actionKind"] != "automatic"))
    {
        return Outcome::skip("更新渠道无效。");
    }
    install::replace(cx, &app, &path, b).unwrap_or_else(|out| out)
}
