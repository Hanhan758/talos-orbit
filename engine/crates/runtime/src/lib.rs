//! TCP 监听视图。只读进程名、内核身份与监听元数据，不访问参数或环境。
//! 以短时 HMAC 绑定用户看到的进程实例和全部端点，执行前重新采样。
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentProcessHop {
    pub pid: u32,
    pub name: String,
}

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
    #[serde(default)]
    pub ppid: Option<u32>,
    #[serde(default)]
    pub parent_chain: Vec<ParentProcessHop>,
    #[serde(default)]
    pub host_label: Option<String>,
    #[serde(default)]
    pub is_orphan: bool,
    #[serde(default)]
    pub child_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopProcessResult {
    pub pid: u32,
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub stopped_children: usize,
}

const LIFETIME: u64 = 180;
const MAX_PARENT_HOPS: usize = 6;
const MAX_ANCESTRY_VERIFY_HOPS: usize = 32;
const SYSTEM_EXE_PREFIXES: &[&str] = &[
    "/System",
    "/usr/libexec",
    "/usr/sbin",
    "/usr/bin",
    "/bin",
    "/sbin",
    "/Library/Apple",
];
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

    fn permitted_binary_and_owner(&self, pid: u32, uid: u32) -> bool {
        let Some(name) = self.name() else {
            return false;
        };
        valid_pid(pid)
            && self.pid == pid
            && self.uid == uid
            && uid != 0
            && self.started.0 > 0
            && !PROTECTED.iter().any(|p| name.eq_ignore_ascii_case(p))
            && Path::new(&self.exe).is_absolute()
            && !SYSTEM_EXE_PREFIXES
                .iter()
                .any(|p| Path::new(&self.exe).starts_with(p))
    }

    fn permitted(&self, pid: u32, uid: u32, listeners: &Listeners) -> bool {
        self.permitted_binary_and_owner(pid, uid)
            && listeners.uid == Some(uid)
            && !listeners.incomplete
            && !listeners.endpoints.is_empty()
            && !PROTECTED
                .iter()
                .any(|p| listeners.name.eq_ignore_ascii_case(p))
    }
}

/// 仅保存脱敏后的进程拓扑摘要（绝不保留完整可执行路径、命令行参数或环境变量）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcNode {
    pid: u32,
    ppid: u32,
    uid: u32,
    name: String,
    app_bundle: Option<String>,
    is_normal_app_bundle: bool,
    is_system_exe: bool,
    is_protected: bool,
    is_dev_runtime_path: bool,
}

impl ProcNode {
    fn from_exe_and_meta(
        pid: u32,
        ppid: u32,
        uid: u32,
        fallback_comm: &str,
        exe_path: Option<&str>,
    ) -> Option<Self> {
        let raw_name = exe_path
            .and_then(|p| Path::new(p).file_name())
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty() && !s.contains('/') && !s.chars().any(char::is_control))
            .or_else(|| {
                let c = fallback_comm.trim();
                (!c.is_empty() && !c.contains('/') && !c.chars().any(char::is_control)).then_some(c)
            })?;

        let app_bundle = exe_path.and_then(extract_outer_app_bundle_name);
        let in_framework = exe_path.is_some_and(|p| p.contains(".framework/"));
        let is_normal_app_bundle = app_bundle
            .as_deref()
            .is_some_and(|app| !app.eq_ignore_ascii_case("Python") && !in_framework);
        let is_system_exe = exe_path.is_some_and(|p| {
            let path = Path::new(p);
            !path.is_absolute() || SYSTEM_EXE_PREFIXES.iter().any(|sys| path.starts_with(sys))
        });
        let is_protected = PROTECTED.iter().any(|p| raw_name.eq_ignore_ascii_case(p));
        let is_dev_runtime_path = exe_path.is_some_and(has_dev_or_runtime_path_marker);

        Some(Self {
            pid,
            ppid,
            uid,
            name: raw_name.to_owned(),
            app_bundle,
            is_normal_app_bundle,
            is_system_exe,
            is_protected,
            is_dev_runtime_path,
        })
    }

    fn is_reclaimable_descendant(&self, current_uid: u32) -> bool {
        valid_pid(self.pid)
            && current_uid != 0
            && self.uid == current_uid
            && !self.is_protected
            && !self.is_system_exe
    }
}

fn extract_outer_app_bundle_name(exe: &str) -> Option<String> {
    for comp in Path::new(exe).components() {
        let std::path::Component::Normal(os) = comp else {
            continue;
        };
        let Some(seg) = os.to_str() else {
            continue;
        };
        if seg.len() > 4 && seg[seg.len() - 4..].eq_ignore_ascii_case(".app") {
            let stem = &seg[..seg.len() - 4];
            if !stem.is_empty() && !stem.contains('/') && !stem.chars().any(char::is_control) {
                return Some(stem.to_owned());
            }
        }
    }
    None
}

fn has_dev_or_runtime_path_marker(exe: &str) -> bool {
    const MARKERS: &[&str] = &[
        "/opt/homebrew/",
        "/usr/local/",
        "/.cargo/",
        "/.rustup/",
        "/.nvm/",
        "/.fnm/",
        "/.volta/",
        "/.bun/",
        "/.pyenv/",
        "/.local/",
        "/target/debug/",
        "/target/release/",
        "/.build/",
        "/node_modules/",
        "Python.framework/",
    ];
    MARKERS.iter().any(|m| exe.contains(m))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ProcessLineage {
    ppid: Option<u32>,
    parent_chain: Vec<ParentProcessHop>,
    host_label: Option<String>,
    is_orphan: bool,
}

#[cfg(test)]
fn compute_lineage(
    target: &ProcNode,
    current_uid: u32,
    port: u16,
    lookup: impl FnMut(u32) -> Option<ProcNode>,
) -> ProcessLineage {
    compute_lineage_with_launchd(target, current_uid, port, None, lookup)
}

fn compute_lineage_with_launchd(
    target: &ProcNode,
    current_uid: u32,
    port: u16,
    launchd_label: Option<&str>,
    mut lookup: impl FnMut(u32) -> Option<ProcNode>,
) -> ProcessLineage {
    let ppid = (target.ppid > 0).then_some(target.ppid);
    let mut parent_chain = Vec::new();
    let mut ancestors = Vec::new();
    let mut visited = BTreeSet::new();
    visited.insert(target.pid);

    let mut cursor = target.ppid;
    while cursor > 1 && parent_chain.len() < MAX_PARENT_HOPS {
        if !visited.insert(cursor) {
            break;
        }
        let Some(parent) = lookup(cursor) else {
            break;
        };
        parent_chain.push(ParentProcessHop {
            pid: parent.pid,
            name: parent.name.clone(),
        });
        let next = parent.ppid;
        ancestors.push(parent);
        cursor = next;
    }

    let ancestor_host = ancestors
        .iter()
        .find_map(|node| classify_host_node(&node.name, node.app_bundle.as_deref()))
        .map(str::to_owned);

    if target.ppid == 1
        && let Some(label) = launchd_label.filter(|l| !l.trim().is_empty())
    {
        return ProcessLineage {
            ppid,
            parent_chain,
            host_label: Some(format!("LaunchAgent ({})", label.trim())),
            is_orphan: false,
        };
    }

    let is_orphan = is_orphan_dev_node(target, current_uid, port);
    let host_label = if is_orphan {
        Some("脱离宿主的孤儿节点".to_owned())
    } else {
        ancestor_host
    };

    ProcessLineage {
        ppid,
        parent_chain,
        host_label,
        is_orphan,
    }
}

fn parse_launchctl_managed_pids(stdout: &str) -> std::collections::HashMap<u32, String> {
    let mut out = std::collections::HashMap::new();
    for line in stdout.lines() {
        let mut cols = line.split_whitespace();
        let Some(pid_col) = cols.next() else {
            continue;
        };
        let Ok(pid) = pid_col.parse::<u32>() else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let Some(_status) = cols.next() else {
            continue;
        };
        let Some(label) = cols.next() else {
            continue;
        };
        // 排除普通 GUI 应用包装项与匿名项，保留 launchd 正式注册的守护服务与定时任务
        if label.starts_with("application.") || !label.contains('.') {
            continue;
        }
        out.insert(pid, label.to_owned());
    }
    out
}

fn collect_launchd_managed_pids() -> std::collections::HashMap<u32, String> {
    let Ok(output) = Command::new("/bin/launchctl").arg("list").output() else {
        return std::collections::HashMap::new();
    };
    if !output.status.success() {
        return std::collections::HashMap::new();
    }
    parse_launchctl_managed_pids(&String::from_utf8_lossy(&output.stdout))
}

fn classify_host_node(name: &str, app_bundle: Option<&str>) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let b = app_bundle.unwrap_or("").to_ascii_lowercase();

    if matches!(
        n.as_str(),
        "sh" | "bash"
            | "zsh"
            | "fish"
            | "nu"
            | "dash"
            | "ksh"
            | "tcsh"
            | "csh"
            | "login"
            | "env"
            | "nohup"
            | "xargs"
    ) {
        return None;
    }

    if n.contains("antigravity") || b.contains("antigravity") || n == "agy" {
        Some("Antigravity 宿主")
    } else if n.contains("cursor") || b.contains("cursor") {
        Some("Cursor 宿主")
    } else if n.contains("claude") || b.contains("claude") {
        Some("Claude 宿主")
    } else if n.contains("codex") || b.contains("codex") {
        Some("Codex 宿主")
    } else if n.contains("windsurf") || b.contains("windsurf") {
        Some("IDE 宿主 (Windsurf)")
    } else if b == "visual studio code"
        || b == "vscodium"
        || n == "code"
        || n == "codium"
        || n.starts_with("code helper")
        || n.starts_with("codium helper")
    {
        Some("IDE 宿主 (Code)")
    } else if n == "zed" || b == "zed" {
        Some("IDE 宿主 (Zed)")
    } else if n.contains("xcode") || b.contains("xcode") {
        Some("Xcode 宿主")
    } else if [
        "idea",
        "pycharm",
        "webstorm",
        "goland",
        "rustrover",
        "clion",
        "rubymine",
        "phpstorm",
    ]
    .iter()
    .any(|k| n.contains(k) || b.contains(k))
    {
        Some("IDE 宿主 (JetBrains)")
    } else if n.contains("ghostty") || b.contains("ghostty") {
        Some("终端会话 (Ghostty)")
    } else if n.contains("iterm") || b.contains("iterm") {
        Some("终端会话 (iTerm2)")
    } else if n == "terminal" || b == "terminal" {
        Some("终端会话 (Terminal)")
    } else if n == "warp" || b.contains("warp") {
        Some("终端会话 (Warp)")
    } else if n == "tmux" || n.starts_with("tmux:") {
        Some("终端会话 (tmux)")
    } else if n.contains("wezterm") || b.contains("wezterm") {
        Some("终端会话 (WezTerm)")
    } else if n.contains("alacritty") || b.contains("alacritty") {
        Some("终端会话 (Alacritty)")
    } else if n == "kitty" || b == "kitty" {
        Some("终端会话 (kitty)")
    } else {
        None
    }
}

fn is_orphan_dev_node(target: &ProcNode, current_uid: u32, port: u16) -> bool {
    if target.ppid != 1
        || current_uid == 0
        || target.uid != current_uid
        || target.is_protected
        || target.is_system_exe
        || target.is_normal_app_bundle
    {
        return false;
    }

    let lower = target.name.to_ascii_lowercase();
    // 排除常驻数据库、编译缓存守护、终端复用与网络/容器后台服务（通常自守护或由 launchd / brew services 正常托管）
    if [
        "postgres",
        "postmaster",
        "redis-server",
        "mysqld",
        "mariadbd",
        "mongod",
        "ssh-agent",
        "gpg-agent",
        "syncthing",
        "sccache",
        "kache",
        "tmux",
        "ollama",
        "tailscaled",
        "caddy",
        "nginx",
        "colima",
        "limactl",
    ]
    .iter()
    .any(|svc| lower == *svc)
    {
        return false;
    }

    is_dev_or_agent_runtime_name(&lower, port) || target.is_dev_runtime_path
}

fn is_dev_or_agent_runtime_name(lower: &str, port: u16) -> bool {
    const EXACT_OR_PREFIX: &[&str] = &[
        "node",
        "bun",
        "deno",
        "vite",
        "next",
        "esbuild",
        "workerd",
        "tsx",
        "ts-node",
        "npm",
        "npx",
        "pnpm",
        "yarn",
        "python",
        "uvicorn",
        "gunicorn",
        "fastapi",
        "flask",
        "uv",
        "uvx",
        "ruby",
        "puma",
        "rails",
        "php",
        "java",
        "gradle",
        "kotlin",
        "dotnet",
        "beam.smp",
        "erl",
        "elixir",
        "cargo",
        "rustc",
        "go",
        "air",
        "claude",
        "codex",
        "antigravity",
        "ollama",
        "vllm",
        "mlx",
    ];
    EXACT_OR_PREFIX
        .iter()
        .any(|k| lower == *k || lower.starts_with(&format!("{k}-")) || lower.starts_with("python3"))
        || lower.contains("mcp")
        || lower.contains("llama")
        || port == 11434
}

fn build_children_map(
    table: &BTreeMap<u32, ProcNode>,
    current_uid: u32,
) -> BTreeMap<u32, Vec<u32>> {
    let mut map: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    if current_uid == 0 {
        return map;
    }
    for node in table.values() {
        if node.uid == current_uid && node.pid > 1 && node.ppid > 1 && node.pid != node.ppid {
            map.entry(node.ppid).or_default().push(node.pid);
        }
    }
    map
}

/// 按 BFS 收集全部后代并反转为自底向上顺序（最深孙进程在前，直接子进程在后），内置环路防护。
fn collect_descendants_bottom_up(
    root_pid: u32,
    children_map: &BTreeMap<u32, Vec<u32>>,
) -> Vec<u32> {
    let mut visited = BTreeSet::new();
    visited.insert(root_pid);
    let mut queue = VecDeque::new();
    let mut ordered = Vec::new();

    if let Some(direct) = children_map.get(&root_pid) {
        for &child in direct {
            if visited.insert(child) {
                queue.push_back(child);
            }
        }
    }

    while let Some(pid) = queue.pop_front() {
        ordered.push(pid);
        if let Some(next_children) = children_map.get(&pid) {
            for &grand in next_children {
                if visited.insert(grand) {
                    queue.push_back(grand);
                }
            }
        }
    }

    ordered.reverse();
    ordered
}

fn count_reclaimable_descendants(
    root_pid: u32,
    table: &BTreeMap<u32, ProcNode>,
    children_map: &BTreeMap<u32, Vec<u32>>,
    current_uid: u32,
) -> usize {
    collect_descendants_bottom_up(root_pid, children_map)
        .into_iter()
        .filter(|pid| {
            table
                .get(pid)
                .is_some_and(|node| node.is_reclaimable_descendant(current_uid))
        })
        .count()
}

fn valid_pid(pid: u32) -> bool {
    pid > 1 && pid <= i32::MAX as u32 && pid != std::process::id()
}

#[cfg(target_os = "macos")]
fn c_char_slice_to_string(buf: &[libc::c_char]) -> String {
    // SAFETY: buf 来源于内核定长数组，按首个 NUL 截断后作为只读字节切片解码。
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len()) };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end])
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(target_os = "macos")]
fn inspect_proc_node(pid: u32) -> Option<ProcNode> {
    use std::mem::MaybeUninit;
    if pid <= 1 || pid > i32::MAX as u32 {
        return None;
    }
    let mut slot = MaybeUninit::<libc::proc_taskallinfo>::zeroed();
    let len = std::mem::size_of_val(&slot) as i32;
    // SAFETY: 仅按固定结构体长度调用 proc_pidinfo(PROC_PIDTASKALLINFO)，绝不请求 KERN_PROCARGS2。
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
    // SAFETY: read == len 已证明内核完整填充了 proc_taskallinfo。
    let result = unsafe { slot.assume_init() };
    let b = result.pbsd;
    if b.pbi_pid != pid
        || b.pbi_start_tvsec == 0
        || b.pbi_uid != b.pbi_ruid
        || b.pbi_uid != b.pbi_svuid
    {
        return None;
    }
    let comm_primary = c_char_slice_to_string(&b.pbi_name);
    let comm_fallback = if comm_primary.is_empty() {
        c_char_slice_to_string(&b.pbi_comm)
    } else {
        comm_primary
    };

    let mut path_buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: path_buf 为固定长度栈缓冲区，传入其真实字节上限。
    let n = unsafe {
        libc::proc_pidpath(
            pid as i32,
            path_buf.as_mut_ptr().cast(),
            path_buf.len() as u32,
        )
    };
    let resolved_exe = if n > 0 && (n as usize) < path_buf.len() {
        std::str::from_utf8(&path_buf[..n as usize])
            .ok()
            .map(|s| s.trim_end_matches('\0'))
            .filter(|s| Path::new(s).is_absolute())
            .map(|raw| {
                std::fs::canonicalize(raw)
                    .ok()
                    .and_then(|p| p.into_os_string().into_string().ok())
                    .unwrap_or_else(|| raw.to_owned())
            })
    } else {
        None
    };

    ProcNode::from_exe_and_meta(
        pid,
        b.pbi_ppid,
        b.pbi_uid,
        &comm_fallback,
        resolved_exe.as_deref(),
    )
}

#[cfg(not(target_os = "macos"))]
fn inspect_proc_node(_pid: u32) -> Option<ProcNode> {
    None
}

#[cfg(target_os = "macos")]
const PROC_ALL_PIDS: u32 = 1;

#[cfg(target_os = "macos")]
fn snapshot_process_table() -> BTreeMap<u32, ProcNode> {
    let mut table = BTreeMap::new();
    // SAFETY: 传入空指针和 0 字节向内核查询当前进程列表所需缓冲区字节数。
    let estimated = unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
    if estimated <= 0 {
        return table;
    }
    let elem = std::mem::size_of::<libc::pid_t>();
    let cap = (estimated as usize / elem).saturating_add(128).max(256);
    let mut pids = vec![0 as libc::pid_t; cap];
    let byte_len = (pids.len() * elem) as libc::c_int;
    // SAFETY: pids 拥有 byte_len 字节连续可写内存，返回值按字节数折算为元素个数并截断在 pids.len() 内。
    let filled =
        unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, pids.as_mut_ptr().cast(), byte_len) };
    if filled <= 0 {
        return table;
    }
    let count = ((filled as usize) / elem).min(pids.len());
    for &raw_pid in &pids[..count] {
        if raw_pid <= 1 {
            continue;
        }
        let pid = raw_pid as u32;
        if let Some(node) = inspect_proc_node(pid) {
            table.insert(pid, node);
        }
    }
    table
}

#[cfg(not(target_os = "macos"))]
fn snapshot_process_table() -> BTreeMap<u32, ProcNode> {
    BTreeMap::new()
}

#[cfg(target_os = "macos")]
fn live_belongs_to_ancestor(child_pid: u32, ancestor_pid: u32, current_uid: u32) -> bool {
    if !valid_pid(child_pid) || !valid_pid(ancestor_pid) || child_pid == ancestor_pid {
        return false;
    }
    let mut visited = BTreeSet::new();
    visited.insert(child_pid);
    let mut cursor = child_pid;
    for _ in 0..MAX_ANCESTRY_VERIFY_HOPS {
        let Some(node) = inspect_proc_node(cursor) else {
            return false;
        };
        if node.uid != current_uid || current_uid == 0 {
            return false;
        }
        if node.ppid == ancestor_pid {
            return true;
        }
        if node.ppid <= 1 || !visited.insert(node.ppid) {
            return false;
        }
        cursor = node.ppid;
    }
    false
}

#[cfg(not(target_os = "macos"))]
fn live_belongs_to_ancestor(_child_pid: u32, _ancestor_pid: u32, _current_uid: u32) -> bool {
    false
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
        // SAFETY: 只按固定长度读取内核结构，绝不请求 KERN_PROCARGS2。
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
        // SAFETY: read == len 保证内核已完整初始化 slot。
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
    // SAFETY: path 为固定大小缓冲区，长度上限匹配 PROC_PIDPATHINFO_MAXSIZE。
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
                    group.incomplete = true;
                }
                for f in fields {
                    match f[0] {
                        b'u' => {
                            group.uid = std::str::from_utf8(&f[1..])
                                .ok()
                                .and_then(|v| v.parse().ok());
                        }
                        b'c' => group.name = String::from_utf8_lossy(&f[1..]).into_owned(),
                        _ => {}
                    }
                }
                if group.uid.is_none()
                    || group.name.is_empty()
                    || group.name.chars().any(char::is_control)
                {
                    group.incomplete = true;
                }
            }
        } else if let Some(group) = current.and_then(|pid| groups.get_mut(&pid)) {
            let mut family = None;
            let mut addr = None;
            if first[0] != b'f' || !record.ends_with(&[0]) {
                group.incomplete = true;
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
                group.incomplete = true;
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
    let proc_table = snapshot_process_table();
    let children_map = build_children_map(&proc_table, uid);
    let launchd_pids = collect_launchd_managed_pids();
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

        let target_node = proc_table
            .get(&pid)
            .cloned()
            .or_else(|| inspect_proc_node(pid));
        let child_count = count_reclaimable_descendants(pid, &proc_table, &children_map, uid);
        let primary_port = items.endpoints.iter().next().map_or(0, |e| e.port);
        let launchd_label = launchd_pids.get(&pid).map(String::as_str);
        let lineage = target_node
            .as_ref()
            .map(|node| {
                compute_lineage_with_launchd(node, uid, primary_port, launchd_label, |anc_pid| {
                    proc_table
                        .get(&anc_pid)
                        .cloned()
                        .or_else(|| inspect_proc_node(anc_pid))
                })
            })
            .unwrap_or_default();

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
                ppid: lineage.ppid,
                parent_chain: lineage.parent_chain.clone(),
                host_label: lineage.host_label.clone(),
                is_orphan: lineage.is_orphan,
                child_count,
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
    stop_dev_process_with_options(pid, token, key, false)
}

pub fn stop_dev_process_with_options(
    pid: u32,
    token: &str,
    key: &[u8],
    include_children: bool,
) -> StopProcessResult {
    let refuse = || StopProcessResult {
        pid,
        ok: false,
        message: "进程身份、权限或监听地址已变化，或确认已过期。请刷新后重新核对。".into(),
        stopped_children: 0,
    };
    if !valid_pid(pid) || token.is_empty() || token.len() > 85 {
        return refuse();
    }
    let uid = current_uid();
    let Some((before, _)) = sample(pid) else {
        return refuse();
    };
    let Some(items) = listeners().remove(&pid) else {
        return refuse();
    };
    if !authorized(pid, uid, key, token, now(), Some(&before), &items) {
        return refuse();
    }
    // 监听列表采集可能较慢，发送前再次检查同一内核实例，且绝不自动重试信号或调用 killpg。
    if sample(pid).is_none_or(|(last, _)| last != before) {
        return refuse();
    }

    let mut stopped_children = 0usize;
    if include_children {
        let proc_table = snapshot_process_table();
        let children_map = build_children_map(&proc_table, uid);
        let descendants = collect_descendants_bottom_up(pid, &children_map);
        if sample(pid).is_none_or(|(last, _)| last != before) {
            return refuse();
        }
        for child_pid in descendants {
            if !valid_pid(child_pid) || child_pid == pid {
                continue;
            }
            let Some((child_inst, _)) = sample(child_pid) else {
                continue;
            };
            if !child_inst.permitted_binary_and_owner(child_pid, uid) {
                continue;
            }
            if !live_belongs_to_ancestor(child_pid, pid, uid) {
                continue;
            }
            if sample(pid).is_none_or(|(last, _)| last != before) {
                return refuse();
            }
            // SAFETY: child_pid 已经过 sample、当前用户 UID、非受保护、非系统二进制及实时父链归属多重核实。
            if unsafe { libc::kill(child_pid as libc::pid_t, libc::SIGTERM) } == 0 {
                stopped_children += 1;
            }
        }
    }

    match sample(pid) {
        Some((last, _)) if last != before => return refuse(),
        None if include_children && stopped_children > 0 => {
            return StopProcessResult {
                pid,
                ok: true,
                message: format!(
                    "已停止 {} 个从属子进程，{} (PID {}) 已随之退出。",
                    stopped_children,
                    before.name().unwrap_or("进程"),
                    pid
                ),
                stopped_children,
            };
        }
        None => return refuse(),
        Some(_) => {}
    }

    // SAFETY: 目标 pid 紧邻发送前已完成与签名样本 before 的一致性核验，仅单点发送 SIGTERM。
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0 {
        let proc_label = before.name().unwrap_or("进程");
        let message = if include_children && stopped_children > 0 {
            format!(
                "已向 {} (PID {}) 及 {} 个从属子进程发送 SIGTERM。",
                proc_label, pid, stopped_children
            )
        } else {
            format!("已向 {} (PID {}) 发送 SIGTERM。", proc_label, pid)
        };
        StopProcessResult {
            pid,
            ok: true,
            message,
            stopped_children,
        }
    } else {
        StopProcessResult {
            pid,
            ok: false,
            message: format!("SIGTERM 失败：{}", std::io::Error::last_os_error()),
            stopped_children,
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

    fn fake_node(pid: u32, ppid: u32, uid: u32, exe: &str) -> ProcNode {
        let fallback = Path::new(exe)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("proc");
        ProcNode::from_exe_and_meta(pid, ppid, uid, fallback, Some(exe)).unwrap()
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
            assert!(!ok(Some(&v), STAMP));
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
            ppid: Some(4100),
            parent_chain: vec![
                ParentProcessHop {
                    pid: 4100,
                    name: "zsh".into(),
                },
                ParentProcessHop {
                    pid: 4000,
                    name: "Cursor".into(),
                },
            ],
            host_label: Some("Cursor 宿主".into()),
            is_orphan: false,
            child_count: 2,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert!(
            json.get("commandLine").is_none()
                && json.get("args").is_none()
                && json.get("exe").is_none()
                && json.get("env").is_none()
        );
        assert!(json["stopToken"].is_string());
        assert_eq!(json["ppid"], 4100);
        assert_eq!(json["hostLabel"], "Cursor 宿主");
        assert_eq!(json["isOrphan"], false);
        assert_eq!(json["childCount"], 2);
        let serialized = json.to_string();
        assert!(!serialized.contains(&instance.exe));
        for hop in &entry.parent_chain {
            assert!(!hop.name.contains('/'));
        }
    }

    #[test]
    fn parent_chain_caps_at_six_hops_and_stops_on_cycles_or_pid_one() {
        let mut table = BTreeMap::new();
        // 8 层链路：900 -> 800 -> 700 -> 600 -> 500 -> 400 -> 300 -> 200 -> 1
        table.insert(900, fake_node(900, 800, 501, "/opt/homebrew/bin/node"));
        table.insert(800, fake_node(800, 700, 501, "/opt/homebrew/bin/npm"));
        table.insert(700, fake_node(700, 600, 501, "/bin/zsh"));
        table.insert(600, fake_node(600, 500, 501, "/opt/homebrew/bin/tmux"));
        table.insert(500, fake_node(500, 400, 501, "/bin/zsh"));
        table.insert(
            400,
            fake_node(
                400,
                300,
                501,
                "/Applications/Ghostty.app/Contents/MacOS/ghostty",
            ),
        );
        table.insert(300, fake_node(300, 200, 501, "/usr/local/bin/wrapper"));
        table.insert(200, fake_node(200, 1, 501, "/usr/local/bin/root-helper"));

        let target = table.get(&900).unwrap();
        let lineage = compute_lineage(target, 501, 5173, |pid| table.get(&pid).cloned());
        assert_eq!(lineage.ppid, Some(800));
        assert_eq!(lineage.parent_chain.len(), 6);
        assert_eq!(
            lineage
                .parent_chain
                .iter()
                .map(|h| h.pid)
                .collect::<Vec<_>>(),
            vec![800, 700, 600, 500, 400, 300]
        );
        assert_eq!(lineage.host_label.as_deref(), Some("终端会话 (tmux)"));
        assert!(!lineage.is_orphan);

        // 构造恶意环路：50 -> 40 -> 30 -> 50
        let mut cyclic = BTreeMap::new();
        cyclic.insert(50, fake_node(50, 40, 501, "/opt/homebrew/bin/node"));
        cyclic.insert(40, fake_node(40, 30, 501, "/bin/zsh"));
        cyclic.insert(30, fake_node(30, 50, 501, "/opt/homebrew/bin/codex"));
        let cyc_lineage = compute_lineage(cyclic.get(&50).unwrap(), 501, 3000, |pid| {
            cyclic.get(&pid).cloned()
        });
        assert_eq!(
            cyc_lineage
                .parent_chain
                .iter()
                .map(|h| h.pid)
                .collect::<Vec<_>>(),
            vec![40, 30]
        );
        assert_eq!(cyc_lineage.host_label.as_deref(), Some("Codex 宿主"));
    }

    #[test]
    fn host_classification_covers_ai_ides_agents_and_terminals() {
        let cases = [
            (
                "/Applications/Cursor.app/Contents/Frameworks/Cursor Helper (Plugin).app/Contents/MacOS/Electron",
                "Cursor 宿主",
            ),
            (
                "/Applications/Claude.app/Contents/MacOS/Claude",
                "Claude 宿主",
            ),
            ("/opt/homebrew/bin/codex", "Codex 宿主"),
            (
                "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
                "Antigravity 宿主",
            ),
            (
                "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper",
                "IDE 宿主 (Code)",
            ),
            ("/Applications/Xcode.app/Contents/MacOS/Xcode", "Xcode 宿主"),
            (
                "/Applications/Ghostty.app/Contents/MacOS/ghostty",
                "终端会话 (Ghostty)",
            ),
            (
                "/Applications/iTerm.app/Contents/MacOS/iTerm2",
                "终端会话 (iTerm2)",
            ),
            (
                "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
                "终端会话 (Terminal)",
            ),
            (
                "/Applications/Warp.app/Contents/MacOS/stable",
                "终端会话 (Warp)",
            ),
            ("/opt/homebrew/bin/tmux", "终端会话 (tmux)"),
        ];

        for (host_exe, expected) in cases {
            let mut table = BTreeMap::new();
            table.insert(100, fake_node(100, 1, 501, host_exe));
            table.insert(200, fake_node(200, 100, 501, "/bin/zsh"));
            table.insert(300, fake_node(300, 200, 501, "/opt/homebrew/bin/node"));
            let lineage = compute_lineage(table.get(&300).unwrap(), 501, 3000, |pid| {
                table.get(&pid).cloned()
            });
            assert_eq!(
                lineage.host_label.as_deref(),
                Some(expected),
                "unexpected host label for {host_exe}"
            );
            assert!(!lineage.is_orphan);
        }
    }

    #[test]
    fn orphan_detection_flags_detached_dev_runtimes_but_spares_gui_apps_and_daemons() {
        // 1. 脱离宿主的 node / Python.framework / MCP 二进制 (ppid == 1) -> 孤儿节点
        for orphan_exe in [
            "/opt/homebrew/bin/node",
            "/opt/homebrew/Cellar/python@3.12/3.12.7/Frameworks/Python.framework/Versions/3.12/Resources/Python.app/Contents/MacOS/Python",
            "/opt/workspace/demo/target/debug/mcp-server",
        ] {
            let node = fake_node(600, 1, 501, orphan_exe);
            let lineage = compute_lineage(&node, 501, 8080, |_| None);
            assert!(lineage.is_orphan, "should be orphan: {orphan_exe}");
            assert_eq!(
                lineage.host_label.as_deref(),
                Some("脱离宿主的孤儿节点"),
                "{orphan_exe}"
            );
            assert!(lineage.parent_chain.is_empty());
        }

        // 2. 正常桌面 .app 应用、系统守护进程、非当前用户进程、常驻数据库与编译缓存自守护服务 -> 非孤儿
        for normal in [
            fake_node(601, 1, 501, "/Applications/Figma.app/Contents/MacOS/Figma"),
            fake_node(
                602,
                1,
                501,
                "/Applications/Cursor.app/Contents/MacOS/Cursor",
            ),
            fake_node(603, 1, 501, "/usr/libexec/rapportd"),
            fake_node(604, 1, 0, "/opt/homebrew/bin/node"),
            fake_node(605, 1, 502, "/opt/homebrew/bin/node"),
            fake_node(606, 1, 501, "/opt/homebrew/opt/postgresql@16/bin/postgres"),
            fake_node(607, 1, 501, "/opt/homebrew/bin/sccache"),
            fake_node(608, 1, 501, "/opt/homebrew/bin/ollama"),
            fake_node(609, 1, 501, "/opt/homebrew/bin/tmux"),
        ] {
            let lineage = compute_lineage(&normal, 501, 5432, |_| None);
            assert!(!lineage.is_orphan, "must not flag as orphan: {normal:?}");
            assert_ne!(lineage.host_label.as_deref(), Some("脱离宿主的孤儿节点"));
        }
    }

    #[test]
    fn launchd_managed_dev_daemons_are_not_flagged_as_orphans() {
        let managed = fake_node(
            64814,
            1,
            501,
            "/opt/homebrew/Cellar/python@3.14/3.14.11/Frameworks/Python.framework/Versions/3.14/Resources/Python.app/Contents/MacOS/Python",
        );
        let lineage = compute_lineage_with_launchd(
            &managed,
            501,
            18080,
            Some("com.talos.dsh-local-model-gateway"),
            |_| None,
        );
        assert!(!lineage.is_orphan);
        assert_eq!(
            lineage.host_label.as_deref(),
            Some("LaunchAgent (com.talos.dsh-local-model-gateway)")
        );

        let parsed = parse_launchctl_managed_pids(
            "PID\tStatus\tLabel\n\
             -\t0\tcom.idle.agent\n\
             48965\t0\tapplication.com.google.Chrome.418007.142384473\n\
             603\t0\tcom.noos.web\n\
             64814\t0\tcom.talos.dsh-local-model-gateway\n",
        );
        assert_eq!(parsed.get(&603).map(String::as_str), Some("com.noos.web"));
        assert_eq!(
            parsed.get(&64814).map(String::as_str),
            Some("com.talos.dsh-local-model-gateway")
        );
        assert!(!parsed.contains_key(&48965));
    }

    #[test]
    fn descendant_discovery_is_bottom_up_and_excludes_system_or_other_uid_binaries() {
        let mut table = BTreeMap::new();
        // 1000 (node listener) -> 1001 (/bin/sh) -> 1002 (esbuild worker)
        //                      -> 1003 (vite child)
        //                      -> 1004 (other uid 502, excluded)
        //                      -> 1005 (TalosOrbit protected, excluded)
        table.insert(1000, fake_node(1000, 900, 501, "/opt/homebrew/bin/node"));
        table.insert(1001, fake_node(1001, 1000, 501, "/bin/sh"));
        table.insert(
            1002,
            fake_node(1002, 1001, 501, "/opt/project/node_modules/.bin/esbuild"),
        );
        table.insert(
            1003,
            fake_node(1003, 1000, 501, "/opt/project/node_modules/.bin/vite"),
        );
        table.insert(1004, fake_node(1004, 1000, 502, "/opt/homebrew/bin/node"));
        table.insert(
            1005,
            fake_node(
                1005,
                1000,
                501,
                "/Applications/TALOS Orbit.app/Contents/MacOS/TalosOrbit",
            ),
        );

        let children_map = build_children_map(&table, 501);
        let bottom_up = collect_descendants_bottom_up(1000, &children_map);
        // 1002 是孙进程，必须排在直接子进程 1001 之前
        let pos_1002 = bottom_up.iter().position(|&p| p == 1002).unwrap();
        let pos_1001 = bottom_up.iter().position(|&p| p == 1001).unwrap();
        assert!(pos_1002 < pos_1001);
        assert!(!bottom_up.contains(&1004));

        // 可安全回收子进程仅计入 1002 与 1003（排除 /bin/sh、其他 UID 与受保护的 TalosOrbit）
        assert_eq!(
            count_reclaimable_descendants(1000, &table, &children_map, 501),
            2
        );
    }
}
