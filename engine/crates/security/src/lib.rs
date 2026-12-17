//! TALOS Orbit 安全与事务底座
//!
//! 职责：
//! - 私有目录与文件安全读写（O_NOFOLLOW / 0700 / 0600 / fsync / 原子替换）
//! - HMAC-SHA256 签名计划与 1800 秒时效校验
//! - 执行前文件快照采集与一致性重验
//! - 链式哈希审计日志（ExecutionJournal），禁止异常后自动重放
//! - 基于 kern.bootsessionuuid 的持久化修改占用锁（MutationGate）
//! - 独立会话子进程监督与有界取消结算

pub mod fs_guard;
pub mod gate;
pub mod journal;
pub mod plan_store;
pub mod protection;
pub mod space;
pub mod supervisor;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("路径不合法：{0}")]
    InvalidPath(String),
    #[error("权限或所有者校验失败：{0}")]
    PermissionViolation(String),
    #[error("计划校验失败：{0}")]
    InvalidPlan(String),
    #[error("审计日志校验失败：{0}")]
    InvalidJournal(String),
    #[error("修改通道被占用：{0}")]
    MutationBlocked(String),
    #[error("IO 错误：{0}")]
    Io(#[from] std::io::Error),
    #[error("序列化错误：{0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, SecurityError>;

/// 将任意 JSON Value 转为按 key 递归排序的紧凑确定性字节串，供 HMAC 签名使用
pub fn canonical_json_bytes(value: &serde_json::Value) -> Result<Vec<u8>> {
    let sorted = sort_json_value(value);
    Ok(serde_json::to_vec(&sorted)?)
}

fn sort_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(a, _)| *a);
            let mut out = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                out.insert(k.clone(), sort_json_value(v));
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(sort_json_value).collect())
        }
        other => other.clone(),
    }
}

/// 计算 HMAC-SHA256 十六进制摘要
pub fn hmac_sha256_hex(key: &[u8], payload: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC 接受任意长度密钥");
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

/// 常量时间比对十六进制签名
pub fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
