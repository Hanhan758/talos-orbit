//! 通过实际 NDJSON 入口测试，无真实用户目录或系统修改。
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn invoke(home: &Path, op: &str, input: &[u8]) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
        .args([op, "--json"])
        .env("HOME", home)
        .env("TALOS_ORBIT_HOME_OVERRIDE", home)
        .env("TALOS_ORBIT_STATE_DIR", home.join("test-state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}
fn request(h: &Path, op: &str, p: Value) -> Value {
    invoke(h, op, &serde_json::to_vec(&p).unwrap())
}
#[test]
fn default_audit_uses_fixed_roots_without_a_folder() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    fs::create_dir(h.join("Backups")).unwrap();
    fs::write(h.join("Backups/archive.zip"), b"placeholder").unwrap();
    let r = request(
        h,
        "backup-audit",
        json!({"standardLocations":true,"verifyHashes":false}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert!(
        r["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["title"] == "archive.zip")
    );
    let r = request(
        h,
        "backup-audit",
        json!({"standardLocations":true,"path":h}),
    );
    assert_eq!(r["ok"], false);
    let r = request(
        h,
        "backup-audit",
        json!({"standardLocations":true,"verifyHashes":true}),
    );
    assert_eq!(r["ok"], false);
}
#[test]
fn malformed_updates_leave_protection_intact() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let target = home.join("work ");
    fs::create_dir(&target).unwrap();
    let good = request(
        home,
        "settings-save",
        json!({"customProtectedPaths":[target]}),
    );
    assert_eq!(good["ok"], true, "{good}");
    for bad in [
        b"{}".as_slice(),
        b"{",
        br#"{"customProtectedPaths":[]}"#,
        br#"{"customProtectedPaths":["/"]}"#,
        br#"{"customProtectedPaths":[null]}"#,
    ] {
        let r = invoke(home, "settings-save", bad);
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(
            request(home, "settings-get", json!({}))["data"],
            good["data"]
        );
    }
    assert_eq!(
        request(
            home,
            "settings-save",
            json!({"customProtectedPaths":[],"confirmEmpty":true})
        )["ok"],
        true
    );
}
/// CLI 友好别名（llms.txt / SKILL.md 宣称只读）必须走零落盘通道：不建密钥、不写计划、不返回 planId / stopToken。
#[test]
fn cli_preview_aliases_are_strictly_read_only() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let state = home.join("test-state");
    for args in [
        ["clean", "--dry-run", "--json"].as_slice(),
        &["orphans", "--dry-run", "--json"],
        &["clean", "--json"],
        &["ports", "--json"],
        &["ai-audit", "--json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
            .args(args)
            .env("HOME", home)
            .env("TALOS_ORBIT_HOME_OVERRIDE", home)
            .env("TALOS_ORBIT_STATE_DIR", &state)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["ok"], true, "{args:?}: {r}");
        let text = r.to_string();
        assert!(
            !text.contains("planId") && !text.contains("stopToken"),
            "{args:?}: {r}"
        );
        assert!(!state.join("hmac.key").exists(), "{args:?} 创建了密钥");
        assert!(!state.join("plans").exists(), "{args:?} 写入了计划");
    }
}
#[test]
fn stop_requires_valid_bound_identity_before_dispatch() {
    let t = tempfile::tempdir().unwrap();
    for body in [
        json!({"pid":1}),
        json!({"pid":123}),
        json!({"pid":4294967296u64,"stopToken":"not-signed"}),
    ] {
        let r = request(t.path(), "stop-dev-process", body);
        assert_eq!(r["error"]["code"], "STOP_DENIED");
    }
}

/// serve / mcp 在空闲阻塞读 stdin 时收到 SIGTERM 应在 2 秒内退出（sigaction 不带 SA_RESTART）。
#[test]
fn serve_and_mcp_exit_promptly_on_sigterm() {
    use std::time::{Duration, Instant};
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    for op in ["serve", "mcp"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
            .arg(op)
            .env("HOME", home)
            .env("TALOS_ORBIT_HOME_OVERRIDE", home)
            .env("TALOS_ORBIT_STATE_DIR", home.join("test-state"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // 保持 stdin 打开并等待子进程进入阻塞读
        let _stdin_keepalive = child.stdin.take().unwrap();
        std::thread::sleep(Duration::from_millis(120));
        unsafe {
            libc::kill(child.id() as i32, libc::SIGTERM);
        }
        let start = Instant::now();
        let exited = loop {
            if child.try_wait().unwrap().is_some() {
                break true;
            }
            if start.elapsed() > Duration::from_secs(2) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(exited, "{op} 收到 SIGTERM 后未在 2 秒内退出");
    }
}

/// 非法 UTF-8 输入在 mcp 中应返回 JSON-RPC -32700 解析错误而非 -32600 超长错误。
#[test]
fn mcp_reports_parse_error_for_invalid_utf8() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let mut child = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
        .arg("mcp")
        .env("HOME", home)
        .env("TALOS_ORBIT_HOME_OVERRIDE", home)
        .env("TALOS_ORBIT_STATE_DIR", home.join("test-state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"\xff\xfe\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let resp: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(resp["error"]["code"], -32700, "{resp}");
}

/// 不需要 payload 的只读别名/status 在 stdin 管道保持打开时也必须立即返回。
#[test]
fn readonly_aliases_exit_even_when_stdin_stays_open() {
    use std::io::Read;
    use std::time::{Duration, Instant};
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let state = home.join("test-state");
    for args in [
        ["status", "--json"].as_slice(),
        &["clean", "--json"],
        &["orphans", "--json"],
        &["ai-audit", "--json"],
        &["ports", "--json"],
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
            .args(args)
            .env("HOME", home)
            .env("TALOS_ORBIT_HOME_OVERRIDE", home)
            .env("TALOS_ORBIT_STATE_DIR", &state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let _stdin_keepalive = child.stdin.take().unwrap();
        let start = Instant::now();
        let ok = loop {
            if child.try_wait().unwrap().is_some() {
                break true;
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(ok, "{args:?} 在 stdin 保持打开时挂住");
        let mut buf = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut buf).unwrap();
        let resp: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(resp["ok"], true, "{args:?}: {resp}");
    }
}

/// user-settings.json 损坏时，human 模式的 status / ports 仍应回退默认设置正常运行。
#[test]
fn human_status_and_ports_fallback_when_settings_damaged() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let state = home.join("test-state");
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("user-settings.json"), b"{damaged").unwrap();
    for args in [["status", "--human"].as_slice(), &["ports", "--human"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_talos-orbit-engine"))
            .args(args)
            .env("HOME", home)
            .env("TALOS_ORBIT_HOME_OVERRIDE", home)
            .env("TALOS_ORBIT_STATE_DIR", &state)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("TALOS Orbit"), "{args:?}: {stdout}");
    }
}
