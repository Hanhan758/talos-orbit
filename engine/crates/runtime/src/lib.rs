//! 本地开发 / 智能体监听端口占用雷达 & 受控用户态 SIGTERM 停止

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use talos_security::fs_guard::current_uid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevPortEntry {
    pub id: String, pub pid: u32, pub process_name: String, pub port: u16,
    pub address: String, pub category: String, pub memory_bytes: u64, pub cpu_percent: f32,
    pub manageable: bool, pub reason: String,
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub command_line: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopProcessResult { pub pid: u32, pub ok: bool, pub message: String }

const PROTECTED: &[&str] = &[
    "launchd", "WindowServer", "loginwindow", "Finder", "Dock", "SystemUIServer",
    "ControlCenter", "mDNSResponder", "rapportd", "sharingd", "TalosOrbit", "talos-orbit-engine", "TalosMacCare", "talos-care-engine", "sshd",
];

pub fn list_listening_dev_ports() -> Vec<DevPortEntry> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory().with_cpu().with_exe(sysinfo::UpdateKind::OnlyIfNotSet).with_cmd(sysinfo::UpdateKind::OnlyIfNotSet));
    let (logical, my_uid, my_pid) = (sys.cpus().len().max(1) as f32, current_uid(), std::process::id());
    let Ok(out) = Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pcun"]).output() else { return Vec::new(); };

    let (mut pid_opt, mut cmd, mut uid_opt, mut dedup) = (None, String::new(), None, HashMap::<(u32, u16), DevPortEntry>::new());
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut ch = line.chars();
        let (Some(tag), rest) = (ch.next(), ch.as_str()) else { continue };
        match tag {
            'p' => { pid_opt = rest.parse().ok(); cmd.clear(); uid_opt = None; }
            'c' => cmd = rest.to_string(),
            'u' => uid_opt = rest.parse().ok(),
            'n' => {
                let (Some(pid), Some((addr, port))) = (pid_opt, parse_endpoint(rest)) else { continue };
                if dedup.contains_key(&(pid, port)) { continue; }
                let po = sys.process(Pid::from_u32(pid));
                let name = po.map(|p| p.name().to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| cmd.clone());
                let cmdline = po.map(|p| p.cmd().iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty());
                let is_owner = uid_opt == Some(my_uid);
                let is_sys = PROTECTED.iter().any(|&p| name.eq_ignore_ascii_case(p))
                    || po.and_then(|p| p.exe()).is_some_and(|e| { let s = e.to_string_lossy(); s.starts_with("/System/") || s.starts_with("/usr/libexec/") || s.starts_with("/usr/sbin/") });
                let started_at = po.map(|p| p.start_time()).filter(|&stamp| stamp > 0);
                let manageable = is_owner && pid != my_pid && !is_sys && started_at.is_some();
                let reason = if !is_owner { "非当前用户进程，禁止停止。".into() } else if is_sys { "系统关键守护进程，已保护。".into() } else if pid == my_pid { "当前工具自身进程。".into() } else if started_at.is_none() { "无法确认进程身份，请刷新。".into() } else { "用户态本地服务，可 SIGTERM 优雅停止。".into() };
                dedup.insert((pid, port), DevPortEntry {
                    id: format!("port-{pid}-{port}"), pid, port, address: addr,
                    category: classify(&name, cmdline.as_deref().unwrap_or(""), port).into(),
                    memory_bytes: po.map(|p| p.memory()).unwrap_or(0),
                    cpu_percent: po.map(|p| ((p.cpu_usage() / logical) * 10.0).round() / 10.0).unwrap_or(0.0),
                    manageable, reason, started_at, process_name: name, command_line: cmdline,
                });
            }
            _ => {}
        }
    }
    let mut list: Vec<_> = dedup.into_values().collect();
    list.sort_by(|a, b| b.manageable.cmp(&a.manageable).then_with(|| a.port.cmp(&b.port)));
    list
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopProcessConfirmation {
    pub pid: u32,
    pub process_name: String,
    pub started_at: u64,
    pub ports: Vec<u16>,
}

fn matches_confirmation(confirmed: &StopProcessConfirmation, listeners: &[DevPortEntry]) -> bool {
    if confirmed.pid == 0 || confirmed.pid > libc::pid_t::MAX as u32
        || confirmed.started_at == 0 || confirmed.ports.is_empty() {
        return false;
    }
    let mut current: Vec<_> = listeners.iter().filter(|entry| entry.pid == confirmed.pid).collect();
    current.sort_unstable_by_key(|entry| entry.port);
    current.iter().all(|entry| entry.manageable
        && entry.process_name == confirmed.process_name
        && entry.started_at == Some(confirmed.started_at))
        && current.iter().map(|entry| entry.port).eq(confirmed.ports.iter().copied())
}

pub fn stop_dev_process_gracefully(confirmed: &StopProcessConfirmation) -> StopProcessResult {
    let pid = confirmed.pid;
    let denied = || StopProcessResult { pid, ok: false, message: "进程身份、监听端口或管理权限已变化，请刷新后重新核对。".into() };
    if !matches_confirmation(confirmed, &list_listening_dev_ports()) {
        return denied();
    }
    // Refresh the process once more after collecting listeners, immediately before signaling.
    let target = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[target]), true, ProcessRefreshKind::nothing());
    if !sys.process(target).is_some_and(|process| process.start_time() == confirmed.started_at
        && process.name().to_string_lossy() == confirmed.process_name) {
        return denied();
    }
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0 {
        StopProcessResult { pid, ok: true, message: format!("已向 {} (PID {pid}) 发送 SIGTERM。", confirmed.process_name) }
    } else {
        StopProcessResult { pid, ok: false, message: format!("SIGTERM 失败：{}", std::io::Error::last_os_error()) }
    }
}

fn parse_endpoint(raw: &str) -> Option<(String, u16)> {
    let idx = raw.rfind(':')?;
    Some((raw[..idx].to_string(), raw[idx + 1..].parse().ok()?))
}

fn classify(name: &str, cmd: &str, port: u16) -> &'static str {
    let l = format!("{} {}", name.to_lowercase(), cmd.to_lowercase());
    if l.contains("ollama") || port == 11434 || l.contains("vllm") || l.contains("llama") { "本地模型服务" }
    else if l.contains("mcp") || l.contains("antigravity") || l.contains("claude") || l.contains("codex") { "Agent / MCP" }
    else if l.contains("node") || l.contains("bun") || l.contains("vite") || l.contains("next") || l.contains("deno") { "Node / 前端服务" }
    else if l.contains("python") || l.contains("uvicorn") || l.contains("fastapi") { "Python 服务" }
    else if l.contains("cargo") || l.contains("rust") || l.contains("go") || l.contains("java") { "编译/后端服务" }
    else if l.contains("postgres") || l.contains("redis") || l.contains("mysql") || l.contains("mongo") { "本地数据库" }
    else { "本地监听服务" }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_parser_and_classifier_work() {
        assert_eq!(parse_endpoint("127.0.0.1:5173"), Some(("127.0.0.1".into(), 5173)));
        assert_eq!(parse_endpoint("[::1]:11434"), Some(("[::1]".into(), 11434)));
        assert_eq!(classify("ollama", "ollama serve", 11434), "本地模型服务");
        assert_eq!(classify("node", "npx vite --port 5173", 5173), "Node / 前端服务");
    }
    #[test]
    fn confirmation_matches_current_process_and_all_listeners() {
        let confirmed = StopProcessConfirmation { pid: 42, process_name: "fixture".into(), started_at: 1_000, ports: vec![3000, 3001] };
        let row = |port| DevPortEntry {
            id: String::new(), pid: 42, process_name: "fixture".into(), port,
            address: String::new(), category: String::new(), memory_bytes: 0, cpu_percent: 0.0,
            manageable: true, reason: String::new(), started_at: Some(1_000), command_line: None,
        };
        let mut current = vec![row(3001), row(3000)];
        assert!(matches_confirmation(&confirmed, &current));
        current.pop();
        assert!(!matches_confirmation(&confirmed, &current));
        current.push(row(3000));
        current[0].started_at = None;
        assert!(!matches_confirmation(&confirmed, &current));
        current[0].started_at = Some(1_000);
        current[0].manageable = false;
        assert!(!matches_confirmation(&confirmed, &current));
    }
}
