//! NDJSON 通信协议与强类型领域模型

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub job_id: String,
    pub sequence: u64,
    pub phase: String,
    pub completed: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineResponse<T = Value> {
    pub ok: bool,
    pub protocol_version: u32,
    pub operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    pub generated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<EngineErrorBody>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

impl<T: Serialize> EngineResponse<T> {
    pub fn success(operation: impl Into<String>, job_id: Option<String>, data: T) -> Self {
        Self {
            ok: true,
            protocol_version: PROTOCOL_VERSION,
            operation: operation.into(),
            job_id,
            generated_at: now_iso8601(),
            data: Some(data),
            error: None,
        }
    }
}

impl EngineResponse<Value> {
    pub fn failure(
        operation: impl Into<String>,
        job_id: Option<String>,
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            ok: false,
            protocol_version: PROTOCOL_VERSION,
            operation: operation.into(),
            job_id,
            generated_at: now_iso8601(),
            data: None,
            error: Some(EngineErrorBody {
                code: code.into(),
                message: message.into(),
                retryable,
            }),
        }
    }
}

pub fn now_iso8601() -> String {
    let utc = time::OffsetDateTime::now_utc();
    utc.format(time::macros::format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    ))
    .expect("valid UTC clock")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanKind {
    Deduplicate,
    Clean,
    BuildArtifacts,
    Uninstall,
    Orphans,
    DiskTrash,
    AppUpdate,
    StartupEnable,
    StartupDisable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanEffect {
    Deduplicate,
    Trash,
    Maintenance,
    Update,
    EnableStartup,
    DisableStartup,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub id: String,
    pub title: String,
    pub category: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    pub bytes: u64,
    pub protected: bool,
    pub selected_by_default: bool,
    #[serde(default)]
    pub requires_admin: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub snapshot: Option<FileSnapshot>,
    #[serde(default)]
    pub metadata: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSnapshot {
    pub path: String,
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: i64,
    pub file_type: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Success,
    Skipped,
    Failed,
    Cancelled,
    Partial,
    Handoff,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionItemResult {
    pub id: String,
    pub title: String,
    pub status: ItemStatus,
    pub bytes: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPayload {
    pub plan_id: String,
    pub kind: PlanKind,
    pub effect: PlanEffect,
    pub expires_in_secs: u64,
    pub items: Vec<PlanItem>,
    pub total_bytes: u64,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionSummary {
    pub plan_id: String,
    pub kind: PlanKind,
    pub results: Vec<ExecutionItemResult>,
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub partial: usize,
    pub reclaimed_bytes: u64,
    pub journal_path: String,
    pub replay_allowed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateStatus {
    pub locked: bool,
    pub stale_from_previous_boot: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn response_roundtrip_preserves_camel_case() {
        let json = serde_json::to_string(&EngineResponse::success(
            "ping",
            Some("job-1".into()),
            serde_json::json!({"ok": true}),
        ))
        .unwrap();
        assert!(json.contains("\"protocolVersion\":2") && json.contains("\"jobId\":\"job-1\""));
        let decoded: EngineResponse = serde_json::from_str(&json).unwrap();
        assert!(decoded.ok && decoded.operation == "ping");
    }
}
