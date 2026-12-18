//! 只读 MCP (Model Context Protocol) stdio 服务端（`orbit mcp`）。
//!
//! 严格安全边界：仅暴露 7 个只读体检与预览工具（`readOnlyHint: true`, `destructiveHint: false`），
//! 永不暴露任何删除、修改、停止进程或写配置工具；所有正式清理必须回到 TALOS Orbit 图形界面由用户二次确认。

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn run_stdio_server(cancel: &Arc<AtomicBool>) {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => {
                let err = jsonrpc_error(Value::Null, -32700, "Parse error: invalid JSON");
                if writeln!(stdout, "{err}").is_err() {
                    break;
                }
                let _ = stdout.flush();
                continue;
            }
        };
        if let Some(resp) = handle_request(&req, cancel) {
            if writeln!(stdout, "{resp}").is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }
}

pub fn handle_request(req: &Value, cancel: &Arc<AtomicBool>) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();

    // JSON-RPC 通知（无 id）不返回响应
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(jsonrpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "talos-orbit",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )),
        "ping" => Some(jsonrpc_ok(id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(id, json!({ "tools": tool_definitions() }))),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            Some(call_readonly_tool(id, tool_name, cancel))
        }
        _ => Some(jsonrpc_error(id, -32601, &format!("Method not found: {method}"))),
    }
}

fn tool_definitions() -> Value {
    let ro = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    });
    let empty_schema = json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    });
    json!([
        {
            "name": "orbit_status",
            "description": "只读获取本机 CPU、内存、磁盘可用空间、网络速率与电池健康摘要。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_ai_audit",
            "description": "只读全景扫描本机 64+ 主流 AI 桌面端、AI IDE、终端智能体、本地 Harness、模型引擎与隐形运行时（含未知 AI 启发式发现），区分可放心清缓存、可瘦身项与永久锁定资产。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_ai_depth",
            "description": "按需只读分析近期 Codex / Cursor 会话日志与快照中的图片、音频及重复编码占比，仅返回聚合统计，不读取或导出对话正文。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_clean_preview",
            "description": "只读预览可安全释放的 AI、开发者工具与系统缓存清单（等同 clean --dry-run，绝不删除任何文件）。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_orphans_preview",
            "description": "只读预览已卸载 macOS 应用的孤立残留文件清单（绝不删除任何文件）。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_ports",
            "description": "只读探测本机监听中的开发服务、AI Agent 与 MCP 端口及所属进程摘要。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_tools",
            "description": "只读探测本机已安装的主流编程工具版本与包管理器来源。",
            "inputSchema": empty_schema,
            "annotations": ro
        }
    ])
}

fn call_readonly_tool(id: Value, tool_name: &str, cancel: &Arc<AtomicBool>) -> Value {
    let mapped_op = match tool_name {
        "orbit_status" => "status",
        "orbit_ai_audit" => "ai-assets-audit",
        "orbit_ai_depth" => "ai-depth",
        "orbit_clean_preview" => "clean-plan",
        "orbit_orphans_preview" => "orphans-plan",
        "orbit_ports" => "dev-ports",
        "orbit_tools" => "dev-tools",
        _ => {
            return jsonrpc_error(
                id,
                -32602,
                &format!("Unknown or disallowed tool '{tool_name}'. TALOS Orbit MCP is strictly read-only."),
            );
        }
    };

    let empty = json!({});
    let resp = crate::dispatch(mapped_op, "mcp", &empty, cancel);
    let text = serde_json::to_string_pretty(&resp).unwrap_or_else(|_| "{}".into());
    jsonrpc_ok(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": !resp.ok
        }),
    )
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_tools_list_are_strictly_readonly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let init = handle_request(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"}), &cancel).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "talos-orbit");

        let list = handle_request(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}), &cancel).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 7);
        for t in tools {
            assert_eq!(t["annotations"]["readOnlyHint"], true);
            assert_eq!(t["annotations"]["destructiveHint"], false);
            let name = t["name"].as_str().unwrap();
            assert!(!name.contains("delete") && !name.contains("execute") && !name.contains("stop"));
        }
    }

    #[test]
    fn mcp_rejects_unknown_or_mutating_tools_and_ignores_notifications() {
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(handle_request(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &cancel).is_none());

        let denied = handle_request(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "execute"}}),
            &cancel,
        )
        .unwrap();
        assert_eq!(denied["error"]["code"], -32602);
    }
}
