//! 先让当前普通用户实测独立前缀。管理员进程仅接受固定代码和受限参数，
//! 不运行用户暂存目录里的脚本；重新构建并比对内容后才发布。
use super::*;

const STAGE: &str = include_str!("stage.js");
const AUTHORIZE: &str = r#"on run argv
    do shell script ("/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME=/var/root /bin/sh -c " & quoted form of (item 1 of argv) & " orbit " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv)) with administrator privileges
end run"#;
const LAUNCH: &str = r#"set -eu
umask 077
/usr/bin/codesign --verify --strict -R'=anchor apple generic and identifier "node" and certificate leaf[subject.OU] = "HX7739G8FX"' /usr/local/bin/node
exec /usr/local/bin/node --no-addons --no-global-search-paths -e "$1" -- "$2"
"#;

pub(super) fn bins(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match name {
        "npm" => &[("npm", "bin/npm-cli.js"), ("npx", "bin/npx-cli.js")],
        "corepack" => &[("corepack", "dist/corepack.js")],
        "@open-dy/interest-card-cli" => &[("interest-card-cli", "dist/bin/interest-card-cli.js")],
        _ => return None,
    })
}

fn payload(m: &Value, archive: &Path, digest: &str) -> Option<Value> {
    let (name, _) = package(m["updateId"].as_str()?)?;
    let target = m["targetVersion"].as_str()?;
    let current = m["currentVersion"].as_str()?;
    let binding = &m["binding"];
    if !valid(target)
        || !valid(current)
        || compare(current, target) != Some(std::cmp::Ordering::Less)
        || binding["package"] != name
        || !binary_hash(digest, 128)
        || !archive.is_absolute()
        || !archive.ends_with("package.tgz")
        || fs::canonicalize(archive).ok()? != archive
        || !archive.starts_with(fs::canonicalize(std::env::temp_dir()).ok()?)
    {
        return None;
    }
    let nonce = hex::encode(Sha256::digest(archive.as_os_str().as_encoded_bytes()));
    Some(
        json!({"name":name,"current":current,"target":target,"archive":archive,
        "digest":digest,"uid":talos_security::fs_guard::current_uid(),
        "installed":binding["installed"],"manager":binding["manager"],"nonce":&nonce[..24]}),
    )
}
fn binary_hash(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn probe(cx: &Context, data: &Value, mode: &str) -> Option<String> {
    if !cx.executing || cx.stopped() || !matches!(mode, "preview" | "verify") {
        return None;
    }
    let mut cmd = Command::new(NODE);
    cmd.env_clear()
        .current_dir("/")
        .args(["--no-addons", "--no-global-search-paths", "-e"])
        .arg(format!("const mode = '{mode}';\n{STAGE}"))
        .arg("--")
        .arg(data.to_string());
    let proof = String::from_utf8(cx.run(&mut cmd, 420)?.stdout).ok()?;
    binary_hash(&proof, 64).then_some(proof)
}

fn installer(data: &Value) -> Option<Command> {
    bins(data["name"].as_str()?)?;
    if !valid(data["target"].as_str()?) || !binary_hash(data["proof"].as_str()?, 64) {
        return None;
    }
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.env_clear()
        .current_dir("/")
        .args(["-e", AUTHORIZE, LAUNCH])
        .arg(format!("const mode = 'publish';\n{STAGE}"))
        .arg(data.to_string());
    Some(cmd)
}

pub(super) fn install(cx: &Context, m: &Value, archive: &Path, digest: &str) -> Outcome {
    let Some(mut data) = payload(m, archive, digest) else {
        return Outcome::skip("暂存包、版本或摘要格式异常。");
    };
    let Some(proof) = probe(cx, &data, "preview") else {
        return Outcome::skip("普通用户暂存安装或命令入口验证失败，未申请授权，系统安装未变更。");
    };
    data["proof"] = json!(proof);
    let Some(mut cmd) = installer(&data) else {
        return Outcome::skip("无法生成固定安装参数。");
    };
    let backup = format!(
        "/private/tmp/orbit-npm-admin-{}/previous",
        data["nonce"].as_str().unwrap_or_default()
    );
    if let Err(mut e) = run_action(cx, &mut cmd, 600) {
        e.message
            .push_str(&format!("如已切换安装，可核对原件 {backup}。"));
        return e;
    }
    if trusted_manager(cx).is_some() && probe(cx, &data, "verify").as_deref() == Some(&proof) {
        Outcome::success(&format!(
            "已用普通用户复核版本、文件与命令入口。原件保留在 {backup}。"
        ))
    } else {
        Outcome::partial(&format!(
            "未能以普通用户复核安装结果，停止后续操作。请核对原件 {backup}。"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_installer_rejects_untrusted_arguments() {
        let mut input = json!({"name":"npm","target":"12.2.3","proof":"a".repeat(64)});
        let command = installer(&input).unwrap();
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(command.get_program(), "/usr/bin/osascript");
        assert_eq!(args[1], AUTHORIZE);
        assert_eq!(args[2], LAUNCH);
        assert!(STAGE.contains("--ignore-scripts"));
        input["name"] = json!("other");
        assert!(installer(&input).is_none());
        input["name"] = json!("npm");
        input["target"] = json!("1.2.3;ls");
        assert!(installer(&input).is_none());
    }
    #[test]
    fn fixed_bin_mappings() {
        assert_eq!(bins("npm").unwrap()[1], ("npx", "bin/npx-cli.js"));
        assert_eq!(
            bins("corepack").unwrap(),
            &[("corepack", "dist/corepack.js")]
        );
        assert_eq!(
            bins("@open-dy/interest-card-cli").unwrap(),
            &[("interest-card-cli", "dist/bin/interest-card-cli.js")]
        );
        assert!(bins("js:system:npm").is_none());
    }
}
