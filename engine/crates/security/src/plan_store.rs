use crate::fs_guard::{current_uid, ensure_private_dir, secure_read, secure_write};
use crate::{Result, SecurityError, canonical_json_bytes, constant_time_eq_hex, hmac_sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use talos_protocol::{ExecutionItemResult, PlanEffect, PlanItem, PlanKind};

pub const PLAN_TTL_SECS: u64 = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanState {
    Ready,
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPlan {
    pub version: u32,
    pub id: String,
    pub uid: u32,
    pub kind: PlanKind,
    pub effect: PlanEffect,
    pub created_at_secs: u64,
    pub state: PlanState,
    pub items: Vec<PlanItem>,
    #[serde(default)]
    pub context: Value,
    #[serde(default)]
    pub results: Vec<ExecutionItemResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SignedPlanWrapper {
    payload: StoredPlan,
    signature: String,
}

pub struct PlanStore {
    plans_dir: PathBuf,
    key: Vec<u8>,
}

impl PlanStore {
    pub fn new(plans_dir: impl Into<PathBuf>, key: Vec<u8>) -> Result<Self> {
        let dir = ensure_private_dir(&plans_dir.into())?;
        Ok(Self {
            plans_dir: dir,
            key,
        })
    }

    fn plan_path(&self, plan_id: &str) -> Result<PathBuf> {
        if plan_id.len() != 32
            || !plan_id
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(SecurityError::InvalidPlan("计划编号不合法。".into()));
        }
        Ok(self.plans_dir.join(format!("{plan_id}.json")))
    }

    pub fn save_new(
        &self,
        kind: PlanKind,
        effect: PlanEffect,
        items: Vec<PlanItem>,
        context: Value,
    ) -> Result<StoredPlan> {
        let mut id_bytes = [0u8; 16];
        for b in &mut id_bytes {
            *b = rand::random();
        }
        let plan = StoredPlan {
            version: 2,
            id: hex::encode(id_bytes),
            uid: current_uid(),
            kind,
            effect,
            created_at_secs: now_unix_secs(),
            state: PlanState::Ready,
            items,
            context,
            results: Vec::new(),
        };
        self.write_plan(&plan)?;
        Ok(plan)
    }

    pub fn write_plan(&self, plan: &StoredPlan) -> Result<()> {
        let path = self.plan_path(&plan.id)?;
        let val = serde_json::to_value(plan)?;
        let canonical = canonical_json_bytes(&val)?;
        let signature = hmac_sha256_hex(&self.key, &canonical);
        let wrapper = SignedPlanWrapper {
            payload: plan.clone(),
            signature,
        };
        let encoded = serde_json::to_vec(&wrapper)?;
        secure_write(&path, &encoded)
    }

    /// 加载并严格校验处于 Ready 且未过期（<= 1800s）的签名计划
    pub fn load_ready(&self, plan_id: &str) -> Result<StoredPlan> {
        let path = self.plan_path(plan_id)?;
        let raw = secure_read(&path)?;
        let wrapper: SignedPlanWrapper = serde_json::from_slice(&raw)?;
        let val = serde_json::to_value(&wrapper.payload)?;
        let canonical = canonical_json_bytes(&val)?;
        let expected = hmac_sha256_hex(&self.key, &canonical);
        if !constant_time_eq_hex(&wrapper.signature, &expected) {
            return Err(SecurityError::InvalidPlan(
                "计划签名不匹配，可能已被修改；请重新扫描。".into(),
            ));
        }
        if wrapper.payload.uid != current_uid() {
            return Err(SecurityError::InvalidPlan("计划归属用户不匹配。".into()));
        }
        if wrapper.payload.state != PlanState::Ready {
            return Err(SecurityError::InvalidPlan(
                "计划已执行或曾被中断，禁止重放；请重新扫描。".into(),
            ));
        }
        let now = now_unix_secs();
        if wrapper.payload.created_at_secs > now.saturating_add(60) {
            return Err(SecurityError::InvalidPlan(
                "计划签发时间异常超前，已拒绝执行；请重新扫描。".into(),
            ));
        }
        if now.saturating_sub(wrapper.payload.created_at_secs) > PLAN_TTL_SECS {
            return Err(SecurityError::InvalidPlan(
                "计划已超过 30 分钟有效期；请重新扫描。".into(),
            ));
        }
        Ok(wrapper.payload)
    }

    pub fn plans_dir(&self) -> &Path {
        &self.plans_dir
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
