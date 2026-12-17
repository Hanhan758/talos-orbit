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
