//! TCP 监听视图。只读进程名、内核身份与监听元数据，不访问参数或环境。
//! 以短时 HMAC 绑定用户看到的进程实例和全部端点，执行前重新采样。
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use talos_security::{
    constant_time_eq_hex,
    fs_guard::current_uid,
    hmac_sha256_hex,
    supervisor::{SupervisedOutput, run_supervised},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevPortEntry {
    pub id: String,
    pub pid: u32,
    pub process_name: String,
    pub port: u16,
    pub address: String,
    pub family: String,
    pub category: String,
    pub memory_bytes: u64,
    pub cpu_percent: f32,
    pub manageable: bool,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopProcessResult {
    pub pid: u32,
    pub ok: bool,
    pub message: String,
}

const LIFETIME: u64 = 180;
const PROTECTED: &[&str] = &[
    "launchd",
    "WindowServer",
    "loginwindow",
    "Finder",
    "Dock",
    "SystemUIServer",
    "ControlCenter",
    "mDNSResponder",
    "rapportd",
    "sharingd",
    "TalosOrbit",
    "talos-orbit-engine",
    "TalosMacCare",
    "talos-care-engine",
    "sshd",
];

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
struct Instance {
    pid: u32,
    uid: u32,
    started: (u64, u64),
    exe: String,
    dev: u64,
    inode: u64,
    changed: (i64, i64),
}

impl Instance {
    fn name(&self) -> Option<&str> {
        Path::new(&self.exe)
            .file_name()?
            .to_str()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
    }
    fn permitted(&self, pid: u32, uid: u32, listeners: &Listeners) -> bool {
        let Some(name) = self.name() else {
            return false;
        };
        valid_pid(pid)
            && self.pid == pid
            && self.uid == uid
            && uid != 0
            && self.started.0 > 0
            && listeners.uid == Some(uid)
            && !listeners.incomplete
            && !listeners.endpoints.is_empty()
            && !PROTECTED
                .iter()
                .any(|p| name.eq_ignore_ascii_case(p) || listeners.name.eq_ignore_ascii_case(p))
            && Path::new(&self.exe).is_absolute()
            && ![
                "/System",
                "/usr/libexec",
                "/usr/sbin",
                "/usr/bin",
                "/bin",
                "/sbin",
                "/Library/Apple",
            ]
            .iter()
            .any(|p| Path::new(&self.exe).starts_with(p))
    }
}

fn valid_pid(pid: u32) -> bool {
    pid > 1 && pid <= i32::MAX as u32 && pid != std::process::id()
}

#[cfg(target_os = "macos")]
fn sample(pid: u32) -> Option<(Instance, u64)> {
    use std::mem::MaybeUninit;
    if !valid_pid(pid) {
        return None;
    }
    let info = || {
        let mut slot = MaybeUninit::<libc::proc_taskallinfo>::zeroed();
        let len = std::mem::size_of_val(&slot) as i32;
        // 只按固定长度读取内核结构，不请求 KERN_PROCARGS2。
        let read = unsafe {
            libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTASKALLINFO,
                0,
                slot.as_mut_ptr().cast(),
                len,
            )
        };
        if read != len {
            return None;
        }
        let result = unsafe { slot.assume_init() };
        let b = result.pbsd;
        if b.pbi_pid != pid
            || b.pbi_start_tvsec == 0
            || b.pbi_uid != b.pbi_ruid
            || b.pbi_uid != b.pbi_svuid
        {
            return None;
        }
        Some((
            (b.pbi_uid, (b.pbi_start_tvsec, b.pbi_start_tvusec)),
            result.ptinfo.pti_resident_size,
        ))
    };
    let (before, _) = info()?;
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    if n <= 0 || n as usize >= path.len() {
        return None;
    }
    let exe = std::str::from_utf8(&path[..n as usize])
        .ok()?
        .trim_end_matches('\0');
    if !Path::new(exe).is_absolute() {
        return None;
    }
    let real = std::fs::canonicalize(exe).ok()?;
    let meta = real.metadata().ok()?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return None;
    }
    let ((uid, started), memory) = info()?;
    if (uid, started) != before {
        return None;
    }
    Some((
        Instance {
            pid,
            uid,
            started,
            exe: real.to_str()?.to_owned(),
            dev: meta.dev(),
            inode: meta.ino(),
            changed: (meta.ctime(), meta.ctime_nsec()),
        },
        memory,
    ))
}

#[cfg(not(target_os = "macos"))]
fn sample(_pid: u32) -> Option<(Instance, u64)> {
    None
}

#[derive(Debug, Clone, Ord, PartialOrd, Eq, PartialEq, Serialize)]
struct Endpoint {
    port: u16,
    address: String,
    family: String,
}

#[derive(Debug, Default)]
struct Listeners {
    uid: Option<u32>,
    name: String,
    endpoints: BTreeSet<Endpoint>,
    incomplete: bool,
}

fn parse_endpoint(raw: &str, family: &str) -> Option<Endpoint> {
    let (address, tail) = raw.rsplit_once(':')?;
    let port: u16 = tail.parse().ok()?;
    if address.is_empty()
        || address.chars().any(char::is_control)
        || port == 0
        || !matches!(family, "IPv4" | "IPv6")
    {
        return None;
    }
    Some(Endpoint {
        port,
        address: address.into(),
        family: family.into(),
    })
}

fn parse_listeners(data: &[u8], complete: bool) -> BTreeMap<u32, Listeners> {
    let mut groups = BTreeMap::<u32, Listeners>::new();
    // lsof -F0 对进程及描述符分组使用换行边界，字段本身用 NUL 分隔。
    let mut current = None;
    for record in data.split(|&b| b == b'\n').filter(|s| !s.is_empty()) {
        let mut fields = record.split(|&b| b == 0).filter(|s| !s.is_empty());
        let Some(first) = fields.next() else { continue };
        if first[0] == b'p' {
            current = std::str::from_utf8(&first[1..])
                .ok()
                .and_then(|p| p.parse::<u32>().ok());
            if let Some(pid) = current {
                let group = groups.entry(pid).or_default();
                if group.uid.is_some() || !complete || !record.ends_with(&[0]) {
                    group.incomplete = true
                }
                for f in fields {
                    match f[0] {
                        b'u' => {
                            group.uid = std::str::from_utf8(&f[1..])
                                .ok()
                                .and_then(|v| v.parse().ok())
                        }
                        b'c' => group.name = String::from_utf8_lossy(&f[1..]).into_owned(),
                        _ => {}
                    }
                }
                if group.uid.is_none()
                    || group.name.is_empty()
                    || group.name.chars().any(char::is_control)
                {
                    group.incomplete = true
                }
            }
        } else if let Some(group) = current.and_then(|pid| groups.get_mut(&pid)) {
            let mut family = None;
            let mut addr = None;
            if first[0] != b'f' || !record.ends_with(&[0]) {
                group.incomplete = true
            }
            for f in fields {
                match f[0] {
                    b't' => family = std::str::from_utf8(&f[1..]).ok(),
                    b'n' => addr = std::str::from_utf8(&f[1..]).ok(),
                    _ => {}
                }
            }
            if let Some(endpoint) = family
                .zip(addr)
                .and_then(|(kind, raw)| parse_endpoint(raw, kind))
            {
                group.endpoints.insert(endpoint);
            } else {
                group.incomplete = true
            }
        }
    }
    groups
}
fn listeners() -> BTreeMap<u32, Listeners> {
    let mut cmd = Command::new("/usr/sbin/lsof");
    cmd.env_clear()
        .env("LC_ALL", "C")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F0pcunft"]);
    let Ok(SupervisedOutput::Finished(out)) =
        run_supervised(&mut cmd, Duration::from_secs(8), &AtomicBool::new(false))
    else {
        return BTreeMap::new();
    };
    parse_listeners(&out.stdout, out.status.success() && out.stderr.is_empty())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

fn sign(key: &[u8], issued: u64, process: &Instance, items: &Listeners) -> Option<String> {
    if key.len() < 32 || issued == 0 {
        return None;
    }
    let raw = serde_json::to_vec(&("orbit.stop.tcp.v1", issued, process, &items.endpoints)).ok()?;
    Some(format!("{issued}.{}", hmac_sha256_hex(key, &raw)))
}
fn valid_signature(
    key: &[u8],
    token: &str,
    stamp: u64,
    process: &Instance,
    items: &Listeners,
) -> bool {
    let Some((issued, sig)) = token.split_once('.') else {
        return false;
    };
    if issued.len() > 20 || sig.len() != 64 {
        return false;
    }
    let Ok(issued) = issued.parse::<u64>() else {
        return false;
    };
    if issued > stamp || stamp - issued > LIFETIME {
        return false;
    }
    sign(key, issued, process, items).is_some_and(|expected| constant_time_eq_hex(&expected, token))
}

pub fn list_listening_dev_ports_signed(key: &[u8]) -> Vec<DevPortEntry> {
    list(Some(key))
}
pub fn list_listening_dev_ports() -> Vec<DevPortEntry> {
    list(None)
}
fn list(key: Option<&[u8]>) -> Vec<DevPortEntry> {
    let uid = current_uid();
    let mut rows = vec![];
    for (pid, items) in listeners() {
        let (instance, memory) = sample(pid).map_or((None, 0), |(proc, m)| (Some(proc), m));
        let name = instance
            .as_ref()
            .and_then(Instance::name)
            .unwrap_or(&items.name);
        let safe = instance
            .as_ref()
            .filter(|proc| proc.permitted(pid, uid, &items));
        let token = key.and_then(|k| safe.and_then(|p| sign(k, now(), p, &items)));
        let manageable = safe.is_some() && (key.is_none() || token.is_some());
        let reason = if manageable {
            "已核对进程身份，停止前会再次检查全部监听地址。"
        } else if items.uid != Some(uid) {
            "非当前用户进程，禁止停止。"
        } else {
            "进程受保护或身份信息不完整。"
        };
        for e in &items.endpoints {
            rows.push(DevPortEntry {
                id: format!("port-{pid}-{}-{}-{}", e.port, e.family, e.address),
                pid,
                process_name: name.to_owned(),
                port: e.port,
                address: e.address.clone(),
                family: e.family.clone(),
                category: classify(name, e.port).into(),
                memory_bytes: memory,
                cpu_percent: 0.0,
                manageable,
                reason: reason.into(),
                stop_token: token.clone(),
            });
        }
    }
    rows.sort_by(|a, b| {
        b.manageable
            .cmp(&a.manageable)
            .then_with(|| a.port.cmp(&b.port))
            .then(a.pid.cmp(&b.pid))
    });
    rows
}

fn authorized(
    pid: u32,
    uid: u32,
    key: &[u8],
    token: &str,
    stamp: u64,
    process: Option<&Instance>,
    items: &Listeners,
) -> bool {
    process.is_some_and(|p| {
        p.permitted(pid, uid, items) && valid_signature(key, token, stamp, p, items)
    })
}

pub fn stop_dev_process_gracefully(pid: u32, token: &str, key: &[u8]) -> StopProcessResult {
    let refuse = || StopProcessResult {
        pid,
        ok: false,
        message: "进程身份、权限或监听地址已变化，或确认已过期。请刷新后重新核对。".into(),
    };
    if !valid_pid(pid) || token.is_empty() || token.len() > 85 {
        return refuse();
    }
    let Some((before, _)) = sample(pid) else {
        return refuse();
    };
    let Some(items) = listeners().remove(&pid) else {
        return refuse();
    };
    if !authorized(pid, current_uid(), key, token, now(), Some(&before), &items) {
        return refuse();
    }
    // 监听列表采集可能较慢，发送前再次检查同一内核实例，且绝不自动重试信号。
    if sample(pid).is_none_or(|(last, _)| last != before) {
        return refuse();
    }
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0 {
        StopProcessResult {
            pid,
            ok: true,
            message: format!(
                "已向 {} (PID {}) 发送 SIGTERM。",
                before.name().unwrap_or("进程"),
                pid
            ),
        }
    } else {
        StopProcessResult {
            pid,
            ok: false,
            message: format!("SIGTERM 失败：{}", std::io::Error::last_os_error()),
        }
    }
}
fn classify(name: &str, port: u16) -> &'static str {
    let l = name.to_lowercase();
    if l.contains("ollama") || port == 11434 || l.contains("vllm") || l.contains("llama") {
        "本地模型服务"
    } else if l.contains("mcp")
        || l.contains("antigravity")
        || l.contains("claude")
        || l.contains("codex")
    {
        "Agent / MCP"
    } else if l.contains("node")
        || l.contains("bun")
        || l.contains("vite")
        || l.contains("next")
        || l.contains("deno")
    {
        "Node / 前端服务"
    } else if l.contains("python") || l.contains("uvicorn") || l.contains("fastapi") {
        "Python 服务"
    } else if l.contains("cargo") || l.contains("rust") || l.contains("go") || l.contains("java") {
        "编译/后端服务"
    } else if l.contains("postgres")
        || l.contains("redis")
        || l.contains("mysql")
        || l.contains("mongo")
    {
        "本地数据库"
    } else {
        "本地监听服务"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &[u8] = &[3; 32];
    const STAMP: u64 = 1700000000;
    const EXAMPLE: &[u8] = b"p820728\0cnode\0u501\0\nf3\0tIPv4\0n127.0.0.1:6000\0\nf4\0tIPv6\0n[::1]:6000\0\nf5\0tIPv4\0n*:3000\0\n";
    fn example() -> (Instance, Listeners) {
        let identity = Instance {
            pid: 820728,
            uid: 501,
            started: (1666000000, 11),
            exe: "/opt/tools/node".into(),
            dev: 5,
            inode: 90,
            changed: (1000, 42),
        };
        let listeners = parse_listeners(EXAMPLE, true)
            .remove(&identity.pid)
            .unwrap();
        (identity, listeners)
    }
    #[test]
    fn endpoint_family_and_address_are_not_discarded() {
        let (_, listeners) = example();
        assert!(!listeners.incomplete);
        assert_eq!(listeners.endpoints.len(), 3);
        assert_eq!(
            listeners
                .endpoints
                .iter()
                .map(|e| e.port)
                .collect::<Vec<_>>(),
            [3000, 6000, 6000]
        );
        assert!(
            listeners
                .endpoints
                .contains(&parse_endpoint("[::1]:6000", "IPv6").unwrap())
        );
        assert_eq!(classify("ollama", 11434), "本地模型服务");
        assert_eq!(classify("node", 5173), "Node / 前端服务");
        assert!(parse_endpoint("127.0.0.1:0", "IPv4").is_none());
        assert!(parse_endpoint("127.0.0.1:5000", "").is_none());
    }
    #[test]
    fn incomplete_or_changed_listeners_fail_closed() {
        let (instance, mut listeners) = example();
        let token = sign(KEY, STAMP, &instance, &listeners).unwrap();
        assert!(authorized(
            instance.pid,
            501,
            KEY,
            &token,
            STAMP,
            Some(&instance),
            &listeners
        ));
        for bad in [
            parse_listeners(EXAMPLE, false)
                .remove(&instance.pid)
                .unwrap(),
            parse_listeners(&EXAMPLE[..EXAMPLE.len() - 2], true)
                .remove(&instance.pid)
                .unwrap(),
            parse_listeners(b"p820728\0cnode\0\nf3\0tIPv4\0n127.0.0.1:6000\0\n", true)
                .remove(&instance.pid)
                .unwrap(),
        ] {
            assert!(!instance.permitted(instance.pid, 501, &bad));
        }
        listeners.endpoints.pop_last();
        assert!(!authorized(
            instance.pid,
            501,
            KEY,
            &token,
            STAMP,
            Some(&instance),
            &listeners
        ));
        listeners
            .endpoints
            .insert(parse_endpoint("[::2]:6000", "IPv6").unwrap());
        assert!(!authorized(
            instance.pid,
            501,
            KEY,
            &token,
            STAMP,
            Some(&instance),
            &listeners
        ));
    }
    #[test]
    fn changed_identity_or_expired_approval_is_denied() {
        let (instance, items) = example();
        let token = sign(KEY, STAMP, &instance, &items).unwrap();
        let ok = |sample: Option<&Instance>, now: u64| {
            authorized(instance.pid, 501, KEY, &token, now, sample, &items)
        };
        assert!(!ok(None, STAMP));
        assert!(ok(Some(&instance), STAMP + LIFETIME));
        assert!(!ok(Some(&instance), STAMP + LIFETIME + 1));
        assert!(!ok(Some(&instance), STAMP - 1));
        for v in [
            Instance {
                started: (instance.started.0, instance.started.1 + 1),
                ..instance.clone()
            },
            Instance {
                uid: 502,
                ..instance.clone()
            },
            Instance {
                inode: 91,
                ..instance.clone()
            },
            Instance {
                exe: "/opt/other/node".into(),
                ..instance.clone()
            },
            Instance {
                changed: (111, 111),
                ..instance.clone()
            },
        ] {
            assert!(!ok(Some(&v), STAMP))
        }
        assert!(!authorized(
            instance.pid,
            501,
            &[2; 32],
            &token,
            STAMP,
            Some(&instance),
            &items
        ));
        assert!(!authorized(
            instance.pid,
            501,
            KEY,
            "",
            STAMP,
            Some(&instance),
            &items
        ));
        assert!(!authorized(
            instance.pid,
            502,
            KEY,
            &token,
            STAMP,
            Some(&instance),
            &items
        ));
    }
    #[test]
    fn rejects_system_and_unsafe_pids() {
        let (instance, mut group) = example();
        for pid in [0, 1, u32::MAX, std::process::id()] {
            assert!(!valid_pid(pid));
        }
        for path in [
            "/System/Applications/Safari.app/Contents/MacOS/Safari",
            "/usr/sbin/tool",
            "/usr/local/bin/TalosOrbit",
            "relative",
        ] {
            let p = Instance {
                exe: path.into(),
                ..instance.clone()
            };
            assert!(!p.permitted(instance.pid, 501, &group));
        }
        group.uid = Some(502);
        assert!(!instance.permitted(instance.pid, 501, &group));
    }
    #[test]
    fn port_json_never_includes_argv_or_executable_path() {
        let (instance, items) = example();
        let token = sign(KEY, STAMP, &instance, &items).unwrap();
        let entry = DevPortEntry {
            id: "p".into(),
            pid: instance.pid,
            process_name: "node".into(),
            port: 3000,
            address: "*".into(),
            family: "IPv4".into(),
            category: "local".into(),
            memory_bytes: 0,
            cpu_percent: 0.0,
            manageable: true,
            reason: String::new(),
            stop_token: Some(token),
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert!(json.get("commandLine").is_none() && json.get("args").is_none());
        assert!(json["stopToken"].is_string());
        assert!(!json.to_string().contains(&instance.exe));
    }
}
