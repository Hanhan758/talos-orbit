use crate::fs_guard::{create_exclusive_file, ensure_private_dir, secure_read};
use crate::{Result, SecurityError, canonical_json_bytes, constant_time_eq_hex, hmac_sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use talos_protocol::{ExecutionItemResult, ItemStatus};

pub struct ExecutionJournal {
    path: PathBuf,
    key: Vec<u8>,
    plan_id: String,
    previous: String,
    sequence: u64,
    file: File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalInspection {
    pub results: Vec<ExecutionItemResult>,
    pub unfinished: Vec<ExecutionItemResult>,
    pub incomplete: bool,
    pub replay_allowed: bool,
    pub sequence: u64,
}

impl ExecutionJournal {
    pub fn create(
        journals_dir: &Path,
        key: Vec<u8>,
        plan_id: &str,
        selected_ids: &[String],
        job_id: &str,
    ) -> Result<Self> {
        let dir = ensure_private_dir(journals_dir)?;
        let path = dir.join(format!("{plan_id}.jsonl"));
        let mut j = Self {
            path,
            key,
            plan_id: plan_id.into(),
            previous: String::new(),
            sequence: 0,
            file: create_exclusive_file(&dir.join(format!("{plan_id}.jsonl")))?,
        };
        j.append(
            "claimed",
            json!({ "selectedIds": selected_ids, "jobId": job_id }),
        )?;
        if let Ok(d) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&dir)
        {
            let _ = d.sync_all();
        }
        Ok(j)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&mut self, event: &str, extra: Value) -> Result<()> {
        let mut rec = serde_json::Map::new();
        rec.insert("event".into(), json!(event));
        rec.insert("planId".into(), json!(self.plan_id));
        rec.insert("sequence".into(), json!(self.sequence + 1));
        rec.insert("previous".into(), json!(self.previous));
        rec.insert(
            "recordedAt".into(),
            json!(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0)
            ),
        );
        if let Value::Object(m) = extra {
            rec.extend(m);
        }
        let rv = Value::Object(rec);
        let sig = hmac_sha256_hex(&self.key, &canonical_json_bytes(&rv)?);
        let mut enc = canonical_json_bytes(&json!({ "record": rv, "signature": sig }))?;
        enc.push(b'\n');
        self.file.write_all(&enc)?;
        self.file.sync_all()?;
        self.sequence += 1;
        self.previous = sig;
        Ok(())
    }

    pub fn intent(&mut self, id: &str, title: &str) -> Result<()> {
        self.append("intent", json!({ "id": id, "title": title }))
    }
    pub fn result(&mut self, res: &ExecutionItemResult) -> Result<()> {
        self.append("result", json!({ "result": res }))
    }
    pub fn cancelled(&mut self, results: &[ExecutionItemResult]) -> Result<()> {
        self.append("cancelled", json!({ "results": results }))
    }

    pub fn inspect(path: &Path, key: &[u8], plan_id: &str) -> Result<JournalInspection> {
        let raw = secure_read(path)?;
        let (mut incomplete, mut prev, mut seq, mut intents, mut results) = (
            !raw.ends_with(b"\n"),
            String::new(),
            0u64,
            BTreeMap::new(),
            Vec::new(),
        );
        for line in raw.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let Ok(w) = serde_json::from_slice::<Value>(line) else {
                incomplete = true;
                break;
            };
            let (Some(rec), Some(sig)) =
                (w.get("record"), w.get("signature").and_then(|s| s.as_str()))
            else {
                incomplete = true;
                break;
            };
            let exp = hmac_sha256_hex(key, &canonical_json_bytes(rec)?);
            if !constant_time_eq_hex(sig, &exp)
                || rec.get("planId").and_then(|s| s.as_str()) != Some(plan_id)
                || rec.get("sequence").and_then(|n| n.as_u64()) != Some(seq + 1)
                || rec.get("previous").and_then(|s| s.as_str()) != Some(prev.as_str())
            {
                return Err(SecurityError::InvalidJournal(
                    "执行审计日志被篡改或顺序损坏。".into(),
                ));
            }
            seq += 1;
            prev = sig.into();
            match rec.get("event").and_then(|s| s.as_str()) {
                Some("intent") => {
                    if let (Some(id), Some(t)) = (
                        rec.get("id").and_then(|s| s.as_str()),
                        rec.get("title").and_then(|s| s.as_str()),
                    ) {
                        intents.insert(id.to_string(), t.to_string());
                    }
                }
                Some("result") => {
                    if let Some(r) = rec
                        .get("result")
                        .and_then(|v| serde_json::from_value::<ExecutionItemResult>(v.clone()).ok())
                    {
                        intents.remove(&r.id);
                        results.push(r);
                    }
                }
                Some("cancelled") => {
                    for v in rec
                        .get("results")
                        .and_then(|v| v.as_array())
                        .into_iter()
                        .flatten()
                    {
                        if let Ok(r) = serde_json::from_value::<ExecutionItemResult>(v.clone()) {
                            intents.remove(&r.id);
                            results.push(r);
                        }
                    }
                }
                _ => {}
            }
        }
        let unfinished = intents
            .into_iter()
            .map(|(id, title)| ExecutionItemResult {
                id,
                title,
                status: ItemStatus::Partial,
                bytes: 0,
                message: "执行回执缺失；禁止自动重放。".into(),
            })
            .collect();
        Ok(JournalInspection {
            results,
            unfinished,
            incomplete,
            replay_allowed: false,
            sequence: seq,
        })
    }
}
