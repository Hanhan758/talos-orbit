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
    if unsafe { libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr() as *mut libc::c_void, &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 { return None; }
    let s = std::str::from_utf8(&buf[..buf[..size].iter().position(|&b| b == 0).unwrap_or(size)]).ok()?.trim();
    (s.len() >= 16).then(|| s.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GateRecord { uid: u32, pid: u32, boot_uuid: Option<String>, plan_id: String, job_id: String, claimed_at: u64 }

pub struct MutationGate { gate_dir: PathBuf }

impl MutationGate {
    pub fn new(state_dir: impl Into<PathBuf>) -> Result<Self> { Ok(Self { gate_dir: ensure_private_dir(&state_dir.into())? }) }
    fn active_path(&self) -> PathBuf { self.gate_dir.join("active-mutation.json") }

    pub fn inspect(&self) -> Result<GateStatus> {
        let p = self.active_path();
        if !p.exists() { return Ok(GateStatus { locked: false, stale_from_previous_boot: false, plan_id: None, job_id: None, reason: None }); }
        let rec: GateRecord = serde_json::from_slice(&secure_read(&p)?)?;
        let stale = matches!((&rec.boot_uuid, &current_boot_uuid()), (Some(o), Some(c)) if o != c);
        Ok(GateStatus {
            locked: !stale, stale_from_previous_boot: stale, plan_id: Some(rec.plan_id), job_id: Some(rec.job_id),
            reason: Some(if stale { "检测到上次开机遗留占用，将在下次修改前自动归档。".into() } else { "存在未结算修改任务，同次开机期间暂不允许并发修改。".into() }),
        })
    }

    pub fn claim(&self, plan_id: &str, job_id: &str) -> Result<GateLease> {
        if plan_id.is_empty() || !plan_id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-') {
            return Err(SecurityError::InvalidPlan("修改标识无效。".into()));
        }
        let _guard=crate::fs_guard::state_lock(&self.gate_dir.join("claim.lock"),false)?;
        let (p, now_boot) = (self.active_path(), current_boot_uuid());
        if p.exists() {
            let old: GateRecord = serde_json::from_slice(&secure_read(&p)?)?;
            if matches!((&old.boot_uuid, &now_boot), (Some(o), Some(c)) if o != c) {
                fs::rename(&p, ensure_private_dir(&self.gate_dir.join("archived-gates"))?.join(format!("{}-{}.json", old.plan_id, old.claimed_at)))?;
            } else {
                return Err(SecurityError::MutationBlocked(format!("任务 {}（计划 {}）尚未结算。", old.job_id, old.plan_id)));
            }
        }
        let rec = GateRecord { uid: current_uid(), pid: std::process::id(), boot_uuid: now_boot, plan_id: plan_id.into(), job_id: job_id.into(), claimed_at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) };
        let encoded = serde_json::to_vec(&rec)?;
        let mut lock_file = match create_exclusive_file(&p) {
            Ok(f) => f,
            Err(SecurityError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(SecurityError::MutationBlocked("检测到并发修改竞争，已原子拦截。".into()));
            }
            Err(e) => return Err(e),
        };
        if let Err(e) = lock_file.write_all(&encoded).and_then(|_| lock_file.sync_all()) {
            let _ = fs::remove_file(&p);
            return Err(SecurityError::Io(e));
        }
        Ok(GateLease { path: p, plan_id: plan_id.into(), job_id: job_id.into(), released: false })
    }
}

pub struct GateLease { path: PathBuf, plan_id: String, job_id: String, released: bool }
impl GateLease {
    pub fn release(mut self) -> Result<()> {
        if !self.released {
            let rec: GateRecord = serde_json::from_slice(&secure_read(&self.path)?)?;
            if rec.plan_id != self.plan_id || rec.job_id != self.job_id || rec.uid!=current_uid() || rec.pid!=std::process::id() {
                return Err(SecurityError::MutationBlocked("修改锁归属发生变化，请核对。".into()));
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

    #[test] fn boot_uuid_is_available_on_macos() { assert!(current_boot_uuid().is_some()); }

    #[test]
    fn plan_store_sign_verify_and_tamper_detection() {
        let dir = tempdir().unwrap();
        let priv_dir = dir.path().join("private");
        let store = PlanStore::new(priv_dir.join("plans"), load_or_create_key(&priv_dir.join("hmac.key")).unwrap()).unwrap();
        let target = dir.path().join("cache.bin");
        fs::write(&target, b"hello").unwrap();
        let snap = capture_snapshot(&target).unwrap();
        assert!(verify_snapshot(&snap).unwrap());
        let item = PlanItem { id: "i1".into(), title: "测试".into(), category: "c".into(), group: None, path: Some(target.to_string_lossy().into_owned()), bytes: 5, protected: false, selected_by_default: true, requires_admin: false, reason: None, snapshot: Some(snap.clone()), metadata: json!({}) };
        let mut plan = store.save_new(PlanKind::Clean, PlanEffect::Trash, vec![item], json!({})).unwrap();
        assert_eq!(store.load_ready(&plan.id).unwrap().items.len(), 1);
        fs::write(&target, b"changed").unwrap();
        assert!(!verify_snapshot(&snap).unwrap());
        plan.state = PlanState::Running; store.write_plan(&plan).unwrap();
        assert!(store.load_ready(&plan.id).is_err());
    }

    #[test]
    fn journal_tracks_unfinished_intent_and_forbids_replay() {
        let dir = tempdir().unwrap();
        let priv_dir = dir.path().join("private");
        let key = load_or_create_key(&priv_dir.join("hmac.key")).unwrap();
        let pid = "0123456789abcdef0123456789abcdef";
        let mut j = ExecutionJournal::create(&priv_dir.join("journals"), key.clone(), pid, &["a".into(), "b".into()], "job-1").unwrap();
        j.intent("a", "A").unwrap();
        j.result(&ExecutionItemResult { id: "a".into(), title: "A".into(), status: ItemStatus::Success, bytes: 100, message: "ok".into() }).unwrap();
        j.intent("b", "B").unwrap();
        let rep = ExecutionJournal::inspect(j.path(), &key, pid).unwrap();
        assert!(!rep.replay_allowed && rep.results.len() == 1 && rep.unfinished.len() == 1 && rep.unfinished[0].status == ItemStatus::Partial);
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
        let store = PlanStore::new(priv_dir.join("plans"), load_or_create_key(&priv_dir.join("hmac.key")).unwrap()).unwrap();
        let mut plan = store.save_new(PlanKind::Clean, PlanEffect::Trash, vec![], json!({})).unwrap();
        plan.created_at_secs = plan.created_at_secs.saturating_add(3600);
        store.write_plan(&plan).unwrap();
        assert!(store.load_ready(&plan.id).is_err());
    }
}
