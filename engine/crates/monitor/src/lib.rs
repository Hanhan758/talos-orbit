//! macOS 实时系统状态采集核心（并行 IOKit + 轻量增量 sysinfo）

use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System, UpdateKind,
};
use talos_protocol::now_iso8601;
use talos_security::supervisor::{SupervisedOutput, run_supervised};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatusSnapshot {
    pub sampled_at: String,
    pub host_name: String,
    pub os_version: String,
    pub cpu: CpuMetric,
    pub gpu: GpuMetric,
    pub memory: MemoryMetric,
    pub battery: BatteryMetric,
    pub disk: DiskMetric,
    pub network: NetworkMetric,
    pub thermal: ThermalMetric,
    pub top_cpu_processes: Vec<ProcessEntry>,
    pub top_memory_processes: Vec<ProcessEntry>,
    pub high_cpu_alert: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuMetric {
    pub brand: String,
    pub usage_percent: f32,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub load_avg_1m: f64,
    pub load_avg_5m: f64,
    pub load_avg_15m: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMetric {
    pub model: Option<String>,
    pub utilization_percent: Option<f32>,
    pub renderer_percent: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryMetric {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub usage_percent: f32,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryMetric {
    pub present: bool,
    pub level_percent: Option<f32>,
    pub is_charging: Option<bool>,
    pub external_connected: Option<bool>,
    pub cycle_count: Option<u32>,
    pub health_percent: Option<f32>,
    pub design_capacity_mah: Option<u32>,
    pub max_capacity_mah: Option<u32>,
    pub temperature_celsius: Option<f32>,
    pub time_remaining_mins: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskMetric {
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub usage_percent: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMetric {
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
    pub active_interface: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalMetric {
    pub cpu_temp_celsius: Option<f32>,
    pub battery_temp_celsius: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exe_path: Option<String>,
}

pub struct StatusSampler {
    sys: System,
    networks: Networks,
    disks: Disks,
    last_sample_at: Instant,
    high_cpu_streak: u32,
    host_name: String,
    os_version: String,
    cached_battery: Option<(Instant, BatteryMetric)>,
}

impl Default for StatusSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusSampler {
    pub fn new() -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        let proc_kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet);
        // sysinfo 0.33 macOS 后端首次 create_new_process 仅记录内存、不初始化 old_utime/old_stime；
        // 紧接着补做一次轻量刷新以建立进程 CPU 时间基线，确保随后首个 sample(true) 能算出真实差值。
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, proc_kind);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu());
        Self {
            sys,
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            last_sample_at: Instant::now(),
            high_cpu_streak: 0,
            host_name: System::host_name().unwrap_or_else(|| "Mac".into()),
            os_version: System::long_os_version().unwrap_or_else(|| "macOS".into()),
            cached_battery: None,
        }
    }

    pub fn sample(&mut self, ensure_delta_window: bool) -> SystemStatusSnapshot {
        // 电池健康/循环/电量变化极慢，20 秒内复用缓存减少 ioreg fork；GPU 每次并行刷新
        let fresh_battery = self
            .cached_battery
            .as_ref()
            .and_then(|(t, b)| (t.elapsed() < Duration::from_secs(20)).then(|| b.clone()));
        let mut warnings = Vec::new();
        let (battery, battery_ok, gpu) = std::thread::scope(|s| {
            let b = fresh_battery
                .is_none()
                .then(|| s.spawn(sample_macos_battery));
            let g = s.spawn(sample_macos_gpu);
            if ensure_delta_window {
                // macOS sysinfo 仅在超过 MINIMUM_CPU_UPDATE_INTERVAL (200ms) 后更新进程 CPU 时间片；
                // 预留 20ms 裕量，避免单次 CLI/MCP status 采样中所有进程 cpuPercent 退化为 0.0。
                let min_gap = sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(20);
                if let Some(remaining) = min_gap.checked_sub(self.last_sample_at.elapsed()) {
                    std::thread::sleep(remaining);
                }
            }
            let (bat, bat_ok) = match b {
                Some(handle) => match handle.join() {
                    Ok(v) => (v, true),
                    Err(_) => {
                        warnings.push("电池状态采集线程异常，已回退为空值。".into());
                        (empty_battery(), false)
                    }
                },
                None => (fresh_battery.unwrap_or_else(empty_battery), true),
            };
            let gpu = match g.join() {
                Ok(v) => v,
                Err(_) => {
                    warnings.push("GPU 状态采集线程异常，已回退为空值。".into());
                    empty_gpu()
                }
            };
            (bat, bat_ok, gpu)
        });
        if battery_ok
            && self
                .cached_battery
                .as_ref()
                .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(20))
        {
            self.cached_battery = Some((Instant::now(), battery.clone()));
        }

        let elapsed_secs = self.last_sample_at.elapsed().as_secs_f64().max(0.05);
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        self.networks.refresh(true);
        self.disks.refresh(true);
        self.last_sample_at = Instant::now();

        let cpu_usage = self.sys.global_cpu_usage();
        self.high_cpu_streak = if cpu_usage >= 85.0 {
            self.high_cpu_streak.saturating_add(1)
        } else {
            0
        };
        let load = System::load_average();
        let cpu = CpuMetric {
            brand: self
                .sys
                .cpus()
                .first()
                .map(|c| c.brand().trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Apple Silicon".into()),
            usage_percent: r1(cpu_usage),
            logical_cores: self.sys.cpus().len(),
            physical_cores: self.sys.physical_core_count(),
            load_avg_1m: (load.one * 100.0).round() / 100.0,
            load_avg_5m: (load.five * 100.0).round() / 100.0,
            load_avg_15m: (load.fifteen * 100.0).round() / 100.0,
        };

        let (tm, um) = (self.sys.total_memory(), self.sys.used_memory());
        let memory = MemoryMetric {
            total_bytes: tm,
            used_bytes: um,
            available_bytes: self.sys.available_memory(),
            usage_percent: r1(if tm > 0 {
                (um as f64 / tm as f64 * 100.0) as f32
            } else {
                0.0
            }),
            swap_total_bytes: self.sys.total_swap(),
            swap_used_bytes: self.sys.used_swap(),
        };

        let disk = self
            .disks
            .list()
            .iter()
            .find(|d| d.mount_point() == std::path::Path::new("/"))
            .or_else(|| self.disks.list().first())
            .map(|d| {
                let (t, a) = (d.total_space(), d.available_space());
                let u = t.saturating_sub(a);
                DiskMetric {
                    mount_point: d.mount_point().to_string_lossy().into_owned(),
                    total_bytes: t,
                    available_bytes: a,
                    used_bytes: u,
                    usage_percent: r1(if t > 0 {
                        (u as f64 / t as f64 * 100.0) as f32
                    } else {
                        0.0
                    }),
                }
            })
            .unwrap_or(DiskMetric {
                mount_point: "/".into(),
                total_bytes: 0,
                available_bytes: 0,
                used_bytes: 0,
                usage_percent: 0.0,
            });

        let (mut rx, mut tx, mut best): (u64, u64, Option<(String, u64)>) = (0, 0, None);
        for (name, data) in &self.networks {
            if name.starts_with("lo") {
                continue;
            }
            rx = rx.saturating_add(data.received());
            tx = tx.saturating_add(data.transmitted());
            let sum = data.received().saturating_add(data.transmitted());
            if best.as_ref().is_none_or(|(_, v)| sum > *v) {
                best = Some((name.clone(), sum));
            }
        }
        let network = NetworkMetric {
            rx_bytes_per_sec: (rx as f64 / elapsed_secs) as u64,
            tx_bytes_per_sec: (tx as f64 / elapsed_secs) as u64,
            active_interface: best.map(|(n, _)| n),
        };

        let thermal = ThermalMetric {
            cpu_temp_celsius: None,
            battery_temp_celsius: battery.temperature_celsius,
            fan_rpm: None,
            note: Some("只读硬件遥测边界，不接入风扇写控制。".into()),
        };

        let logical = self.sys.cpus().len().max(1) as f32;
        let mut procs: Vec<ProcessEntry> = self
            .sys
            .processes()
            .values()
            .map(|p| ProcessEntry {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                cpu_percent: r1(p.cpu_usage() / logical),
                memory_bytes: p.memory(),
                exe_path: p.exe().map(|e| e.to_string_lossy().into_owned()),
            })
            .collect();
        let top_cpu_processes = top_k(&mut procs, 10, |a, b| {
            b.cpu_percent
                .total_cmp(&a.cpu_percent)
                .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
        });
        let top_memory_processes =
            top_k(&mut procs, 10, |a, b| b.memory_bytes.cmp(&a.memory_bytes));

        SystemStatusSnapshot {
            sampled_at: now_iso8601(),
            host_name: self.host_name.clone(),
            os_version: self.os_version.clone(),
            cpu,
            gpu,
            memory,
            battery,
            disk,
            network,
            thermal,
            top_cpu_processes,
            top_memory_processes,
            high_cpu_alert: self.high_cpu_streak >= 2 || cpu_usage >= 90.0,
            warnings,
        }
    }
}

fn top_k<F>(procs: &mut [ProcessEntry], k: usize, mut cmp: F) -> Vec<ProcessEntry>
where
    F: FnMut(&ProcessEntry, &ProcessEntry) -> std::cmp::Ordering,
{
    if procs.len() > k {
        procs.select_nth_unstable_by(k, &mut cmp);
    }
    let count = procs.len().min(k);
    procs[..count].sort_by(&mut cmp);
    procs[..count].to_vec()
}

fn r1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn empty_battery() -> BatteryMetric {
    BatteryMetric {
        present: false,
        level_percent: None,
        is_charging: None,
        external_connected: None,
        cycle_count: None,
        health_percent: None,
        design_capacity_mah: None,
        max_capacity_mah: None,
        temperature_celsius: None,
        time_remaining_mins: None,
    }
}

fn empty_gpu() -> GpuMetric {
    GpuMetric {
        model: None,
        utilization_percent: None,
        renderer_percent: None,
    }
}

// 为 ioreg 增加有界超时与进程组结算，避免硬件枚举异常拖死采集循环。
fn run_ioreg(args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new("/usr/sbin/ioreg");
    cmd.args(args);
    let cancel = AtomicBool::new(false);
    match run_supervised(&mut cmd, timeout, &cancel) {
        Ok(SupervisedOutput::Finished(out)) if out.status.success() => {
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        _ => None,
    }
}

fn sample_macos_battery() -> BatteryMetric {
    let empty = empty_battery();
    let Some(t) = run_ioreg(&["-rn", "AppleSmartBattery"], Duration::from_secs(3)) else {
        return empty;
    };
    if !t.contains("AppleSmartBattery") {
        return empty;
    }
    let (cur, maxp, rawm, des) = (
        kv_u64(&t, "\"CurrentCapacity\" ="),
        kv_u64(&t, "\"MaxCapacity\" ="),
        kv_u64(&t, "\"AppleRawMaxCapacity\" ="),
        kv_u64(&t, "\"DesignCapacity\" ="),
    );
    let temp = kv_u64(&t, "\"Temperature\" =").and_then(|v| {
        let c = if v > 20000 {
            v as f32 / 100.0 - 273.15
        } else {
            v as f32 / 100.0
        };
        (c > 0.0 && c < 95.0).then(|| r1(c))
    });
    BatteryMetric {
        present: true,
        level_percent: match (cur, maxp) {
            (Some(c), Some(m)) if m > 0 && m <= 100 => {
                Some(r1((c as f32 / m as f32 * 100.0).min(100.0)))
            }
            (Some(c), _) if c <= 100 => Some(c as f32),
            _ => None,
        },
        is_charging: kv_bool(&t, "\"IsCharging\" ="),
        external_connected: kv_bool(&t, "\"ExternalConnected\" ="),
        cycle_count: kv_u64(&t, "\"CycleCount\" =").map(|v| v as u32),
        health_percent: match (rawm, des) {
            (Some(r), Some(d)) if d > 0 => Some(r1((r as f32 / d as f32 * 100.0).min(105.0))),
            _ => None,
        },
        design_capacity_mah: des.map(|v| v as u32),
        max_capacity_mah: rawm.map(|v| v as u32),
        temperature_celsius: temp,
        time_remaining_mins: kv_u64(&t, "\"TimeRemaining\" =")
            .filter(|&v| v < 6000)
            .map(|v| v as u32),
    }
}

fn sample_macos_gpu() -> GpuMetric {
    let Some(t) = run_ioreg(
        &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
        Duration::from_secs(3),
    ) else {
        return empty_gpu();
    };
    GpuMetric {
        model: t.lines().find_map(|l| {
            l.trim()
                .strip_prefix("\"model\" =")
                .map(|r| r.trim().trim_matches('"').to_string())
        }),
        utilization_percent: inline_u64(&t, "\"Device Utilization %\"=").map(|v| v as f32),
        renderer_percent: inline_u64(&t, "\"Renderer Utilization %\"=").map(|v| v as f32),
    }
}

fn kv_u64(t: &str, k: &str) -> Option<u64> {
    t.lines().find_map(|l| {
        l.trim()
            .strip_prefix(k)?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}
fn kv_bool(t: &str, k: &str) -> Option<bool> {
    t.lines().find_map(|l| {
        let v = l.trim().strip_prefix(k)?.trim();
        if v.starts_with("Yes") || v.starts_with("true") {
            Some(true)
        } else if v.starts_with("No") || v.starts_with("false") {
            Some(false)
        } else {
            None
        }
    })
}
fn inline_u64(t: &str, k: &str) -> Option<u64> {
    let r = &t[t.find(k)? + k.len()..];
    r.chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampler_collects_real_macos_metrics_and_top_processes() {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let worker_stop = std::sync::Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            let mut acc = 0u64;
            while !worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                acc = acc.wrapping_add(1);
                std::hint::black_box(acc);
            }
        });
        let snap = StatusSampler::new().sample(true);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = worker.join();
        assert!(
            snap.cpu.logical_cores >= 1 && snap.memory.total_bytes > 0 && snap.disk.total_bytes > 0
        );
        assert!(!snap.top_memory_processes.is_empty() && !snap.top_cpu_processes.is_empty());
        assert!(
            snap.top_cpu_processes.iter().any(|p| p.cpu_percent > 0.0),
            "expected non-zero per-process cpu_percent in one-shot sample, got {:?}",
            snap.top_cpu_processes
        );
        assert!(
            snap.top_memory_processes
                .iter()
                .chain(&snap.top_cpu_processes)
                .any(|p| p.exe_path.is_some()),
            "expected at least one process with exe_path populated"
        );
    }
}
