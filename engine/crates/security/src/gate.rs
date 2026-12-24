use crate::fs_guard::{create_exclusive_file, current_uid, ensure_private_dir, secure_read};
use crate::{Result, SecurityError};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use talos_protocol::GateStatus;

pub fn current_boot_uuid() -> Option<String> {
    let name = CString::new("kern.bootsessionuuid").ok()?;
    let (mut buf, mut size) = ([0u8; 256], 256 as libc::size_t);
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }
    let s = std::str::from_utf8(&buf[..buf[..size].iter().position(|&b| b == 0).unwrap_or(size)])
        .ok()?
        .trim();
    (s.len() >= 16).then(|| s.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GateRecord {
    uid: u32,
    pid: u32,
    boot_uuid: Option<String>,
    plan_id: String,
    job_id: String,
    claimed_at: u64,
    /// 记录持锁进程启动时间（微秒），用于防御 PID 复用；旧锁记录缺失时按 None 兼容反序列化。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process_start_usec: Option<u64>,
}

enum ProcessProbe {
    Alive(Option<u64>),
    Dead,
    Unknown,
}

#[cfg(target_os = "macos")]
fn probe_process(pid: u32) -> ProcessProbe {
    let Ok(raw_pid) = libc::c_int::try_from(pid) else {
        return ProcessProbe::Unknown;
    };
    if raw_pid <= 0 {
        return ProcessProbe::Unknown;
    }
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let expected = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let ret = unsafe {
        libc::proc_pidinfo(
            raw_pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr() as *mut libc::c_void,
            expected,
        )
    };
    if ret == expected {
        let info = unsafe { info.assume_init() };
        let start_usec = info
            .pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec);
        return ProcessProbe::Alive(Some(start_usec));
    }
    let err = std::io::Error::last_os_error().raw_os_error();
    if err == Some(libc::ESRCH) {
        return ProcessProbe::Dead;
    }
    // 无权读取 proc_bsdinfo（如 EPERM）时退化为 kill(pid, 0) 检查存在性。
    if unsafe { libc::kill(raw_pid as libc::pid_t, 0) } == -1
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    {
        return ProcessProbe::Dead;
    }
    ProcessProbe::Unknown
}

#[cfg(not(target_os = "macos"))]
fn probe_process(pid: u32) -> ProcessProbe {
    let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
        return ProcessProbe::Unknown;
    };
    if raw_pid <= 0 {
        return ProcessProbe::Unknown;
    }
    if unsafe { libc::kill(raw_pid, 0) } == -1 {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return ProcessProbe::Dead;
        }
        return ProcessProbe::Unknown;
    }
    ProcessProbe::Alive(None)
}

/// 返回 (是否遗留可归档, 是否明确为上次开机遗留)。
fn assess_staleness(rec: &GateRecord, now_boot: &Option<String>) -> (bool, bool) {
    if matches!((&rec.boot_uuid, now_boot), (Some(o), Some(c)) if o != c) {
        return (true, true);
    }
    if rec.pid == 0 || i32::try_from(rec.pid).is_err() {
        return (false, false);
    }
    match probe_process(rec.pid) {
        ProcessProbe::Dead => (true, false),
        ProcessProbe::Alive(Some(actual)) => match rec.process_start_usec {
            Some(recorded) if actual != recorded => (true, false),
            _ => (false, false),
        },
        ProcessProbe::Alive(None) | ProcessProbe::Unknown => (false, false),
    }
}

fn sanitize_plan_id(plan_id: &str) -> &str {
    if !plan_id.is_empty()
        && plan_id.len() <= 64
        && plan_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        plan_id
    } else {
        "invalid-plan"
    }
}

pub struct MutationGate {
    gate_dir: PathBuf,
}

impl MutationGate {
    pub fn new(state_dir: impl Into<PathBuf>) -> Result<Self> {
        Ok(Self {
            gate_dir: ensure_private_dir(&state_dir.into())?,
        })
    }
    fn active_path(&self) -> PathBuf {
        self.gate_dir.join("active-mutation.json")
    }

    fn build_archive_path(&self, old: &GateRecord) -> Result<PathBuf> {
        let dir = ensure_private_dir(&self.gate_dir.join("archived-gates"))?;
        let safe_id = sanitize_plan_id(&old.plan_id);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut rand_bytes = [0u8; 4];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut rand_bytes);
        let target = dir.join(format!(
            "{safe_id}-{}-{nanos}-{}.json",
            old.claimed_at,
            hex::encode(rand_bytes)
        ));
        if target.parent() != Some(dir.as_path()) {
            return Err(SecurityError::InvalidPath("归档路径超出锁目录。".into()));
        }
        Ok(target)
    }

    pub fn inspect(&self) -> Result<GateStatus> {
        let p = self.active_path();
        if !p.exists() {
            return Ok(GateStatus {
                locked: false,
                stale_from_previous_boot: false,
                plan_id: None,
                job_id: None,
                reason: None,
            });
        }
        let rec: GateRecord = serde_json::from_slice(&secure_read(&p)?)?;
        let (stale, from_prev_boot) = assess_staleness(&rec, &current_boot_uuid());
        let reason = if from_prev_boot {
            "检测到上次开机遗留占用，将在下次修改前自动归档。"
        } else if stale {
            "检测到持锁进程已退出，将在下次修改前自动归档。"
        } else {
            "存在未结算修改任务，同次开机期间暂不允许并发修改。"
        };
        Ok(GateStatus {
            locked: !stale,
            stale_from_previous_boot: from_prev_boot,
            plan_id: Some(rec.plan_id),
            job_id: Some(rec.job_id),
            reason: Some(reason.into()),
        })
    }

    pub fn claim(&self, plan_id: &str, job_id: &str) -> Result<GateLease> {
        if plan_id.is_empty()
            || !plan_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(SecurityError::InvalidPlan("修改标识无效。".into()));
        }
        let _guard = crate::fs_guard::state_lock(&self.gate_dir.join("claim.lock"), false)?;
        let (p, now_boot) = (self.active_path(), current_boot_uuid());
        if p.exists() {
            let old: GateRecord = serde_json::from_slice(&secure_read(&p)?)?;
            let (stale, _) = assess_staleness(&old, &now_boot);
            if stale {
                fs::rename(&p, self.build_archive_path(&old)?)?;
            } else {
                return Err(SecurityError::MutationBlocked(format!(
                    "任务 {}（计划 {}）尚未结算。",
                    old.job_id, old.plan_id
                )));
            }
        }
        let process_start_usec = match probe_process(std::process::id()) {
            ProcessProbe::Alive(t) => t,
            _ => None,
        };
        let rec = GateRecord {
            uid: current_uid(),
            pid: std::process::id(),
            boot_uuid: now_boot,
            plan_id: plan_id.into(),
            job_id: job_id.into(),
            claimed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            process_start_usec,
        };
        let encoded = serde_json::to_vec(&rec)?;
        let mut lock_file = match create_exclusive_file(&p) {
            Ok(f) => f,
            Err(SecurityError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(SecurityError::MutationBlocked(
                    "检测到并发修改竞争，已原子拦截。".into(),
                ));
            }
            Err(e) => return Err(e),
        };
        if let Err(e) = lock_file
            .write_all(&encoded)
            .and_then(|_| lock_file.sync_all())
        {
            let _ = fs::remove_file(&p);
            return Err(SecurityError::Io(e));
        }
        Ok(GateLease {
            path: p,
            plan_id: plan_id.into(),
            job_id: job_id.into(),
            released: false,
        })
    }
}

pub struct GateLease {
    path: PathBuf,
    plan_id: String,
    job_id: String,
    released: bool,
}
impl GateLease {
    pub fn release(mut self) -> Result<()> {
        if !self.released {
            let rec: GateRecord = serde_json::from_slice(&secure_read(&self.path)?)?;
            if rec.plan_id != self.plan_id
                || rec.job_id != self.job_id
                || rec.uid != current_uid()
                || rec.pid != std::process::id()
            {
                return Err(SecurityError::MutationBlocked(
                    "修改锁归属发生变化，请核对。".into(),
                ));
            }
            fs::remove_file(&self.path)?;
        }
        self.released = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_guard::{capture_snapshot, load_or_create_key, verify_snapshot};
    use crate::journal::ExecutionJournal;
    use crate::plan_store::{PlanState, PlanStore};
    use serde_json::json;
    use talos_protocol::{ExecutionItemResult, ItemStatus, PlanEffect, PlanItem, PlanKind};
    use tempfile::tempdir;

    #[test]
    fn boot_uuid_is_available_on_macos() {
        assert!(current_boot_uuid().is_some());
    }

    #[test]
    fn plan_store_sign_verify_and_tamper_detection() {
        let dir = tempdir().unwrap();
        let priv_dir = dir.path().join("private");
        let store = PlanStore::new(
            priv_dir.join("plans"),
            load_or_create_key(&priv_dir.join("hmac.key")).unwrap(),
        )
        .unwrap();
        let target = dir.path().join("cache.bin");
        fs::write(&target, b"hello").unwrap();
        let snap = capture_snapshot(&target).unwrap();
        assert!(verify_snapshot(&snap).unwrap());
        let item = PlanItem {
            id: "i1".into(),
            title: "测试".into(),
            category: "c".into(),
            group: None,
            path: Some(target.to_string_lossy().into_owned()),
            bytes: 5,
            protected: false,
            selected_by_default: true,
            requires_admin: false,
            reason: None,
            snapshot: Some(snap.clone()),
            metadata: json!({}),
        };
        let mut plan = store
            .save_new(PlanKind::Clean, PlanEffect::Trash, vec![item], json!({}))
            .unwrap();
        assert_eq!(store.load_ready(&plan.id).unwrap().items.len(), 1);
        fs::write(&target, b"changed").unwrap();
        assert!(!verify_snapshot(&snap).unwrap());
        plan.state = PlanState::Running;
        store.write_plan(&plan).unwrap();
        assert!(store.load_ready(&plan.id).is_err());
    }

    #[test]
    fn journal_tracks_unfinished_intent_and_forbids_replay() {
        let dir = tempdir().unwrap();
        let priv_dir = dir.path().join("private");
        let key = load_or_create_key(&priv_dir.join("hmac.key")).unwrap();
        let pid = "0123456789abcdef0123456789abcdef";
        let mut j = ExecutionJournal::create(
            &priv_dir.join("journals"),
            key.clone(),
            pid,
            &["a".into(), "b".into()],
            "job-1",
        )
        .unwrap();
        j.intent("a", "A").unwrap();
        j.result(&ExecutionItemResult {
            id: "a".into(),
            title: "A".into(),
            status: ItemStatus::Success,
            bytes: 100,
            message: "ok".into(),
        })
        .unwrap();
        j.intent("b", "B").unwrap();
        let rep = ExecutionJournal::inspect(j.path(), &key, pid).unwrap();
        assert!(
            !rep.replay_allowed
                && rep.results.len() == 1
                && rep.unfinished.len() == 1
                && rep.unfinished[0].status == ItemStatus::Partial
        );
    }

    #[test]
    fn mutation_gate_blocks_concurrent_and_unsettled_mutations() {
        let dir = tempdir().unwrap();
        let gate = MutationGate::new(dir.path().join("gate")).unwrap();
        assert!(!gate.inspect().unwrap().locked);
        let lease = gate.claim("p1", "j1").unwrap();
        assert!(gate.inspect().unwrap().locked && gate.claim("p2", "j2").is_err());
        lease.release().unwrap();
        assert!(!gate.inspect().unwrap().locked);
    }

    #[test]
    fn stale_gate_archives_dead_pid_and_pid_reuse_with_safe_unique_names() {
        let dir = tempdir().unwrap();
        let gate_dir = dir.path().join("gate");
        let gate = MutationGate::new(&gate_dir).unwrap();
        let active = gate.active_path();

        let write_private = |bytes: &[u8]| {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&active, bytes).unwrap();
            fs::set_permissions(&active, fs::Permissions::from_mode(0o600)).unwrap();
        };

        // 1. 旧格式锁记录（无 processStartUsec）且同次 bootUuid，但 PID 已不存在
        let old_dead = serde_json::json!({
            "uid": current_uid(),
            "pid": 99999999,
            "bootUuid": current_boot_uuid(),
            "planId": "../escape",
            "jobId": "old-job",
            "claimedAt": 1700000000u64,
        });
        write_private(&serde_json::to_vec(&old_dead).unwrap());
        let st = gate.inspect().unwrap();
        assert!(!st.locked && !st.stale_from_previous_boot);
        let lease = gate.claim("port-stop", "j-new-1").unwrap();
        let archived_dir = gate_dir.join("archived-gates");
        let entries: Vec<_> = fs::read_dir(&archived_dir).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
        let fname = entries[0].file_name().to_string_lossy().into_owned();
        assert!(
            fname.starts_with("invalid-plan-1700000000-"),
            "unexpected archive name: {fname}"
        );
        lease.release().unwrap();

        // 2. PID 存活但 processStartUsec 不匹配（模拟 PID 复用），连续两次归档 port-stop 不覆盖
        for idx in 0..2 {
            let reused = GateRecord {
                uid: current_uid(),
                pid: std::process::id(),
                boot_uuid: current_boot_uuid(),
                plan_id: "port-stop".into(),
                job_id: format!("old-reuse-{idx}"),
                claimed_at: 1700000001,
                process_start_usec: Some(1),
            };
            write_private(&serde_json::to_vec(&reused).unwrap());
            assert!(!gate.inspect().unwrap().locked);
            let lease = gate.claim("port-stop", &format!("j-reuse-{idx}")).unwrap();
            lease.release().unwrap();
        }
        let all_archived: Vec<_> = fs::read_dir(&archived_dir).unwrap().flatten().collect();
        assert_eq!(all_archived.len(), 3);
    }

    #[test]
    fn canonical_no_symlink_rejects_intermediate_symlink_and_future_plan() {
        use crate::fs_guard::canonical_no_symlink;
        let dir = tempdir().unwrap();
        let real_sub = dir.path().join("real");
        fs::create_dir(&real_sub).unwrap();
        let nested = real_sub.join("child.txt");
        fs::write(&nested, b"ok").unwrap();
        let link_dir = dir.path().join("evil_link");
        std::os::unix::fs::symlink(&real_sub, &link_dir).unwrap();
        let via_link = link_dir.join("child.txt");
        assert!(canonical_no_symlink(via_link.to_str().unwrap()).is_err());

        let priv_dir = dir.path().join("private");
        let store = PlanStore::new(
            priv_dir.join("plans"),
            load_or_create_key(&priv_dir.join("hmac.key")).unwrap(),
        )
        .unwrap();
        let mut plan = store
            .save_new(PlanKind::Clean, PlanEffect::Trash, vec![], json!({}))
            .unwrap();
        plan.created_at_secs = plan.created_at_secs.saturating_add(3600);
        store.write_plan(&plan).unwrap();
        assert!(store.load_ready(&plan.id).is_err());
    }
}
