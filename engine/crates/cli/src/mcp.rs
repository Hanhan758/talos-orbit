//! 只读 MCP (Model Context Protocol) stdio 服务端（`orbit mcp`）。
//!
//! 严格安全边界：仅暴露 7 个零落盘只读体检与预览工具（`readOnlyHint: true`, `destructiveHint: false`），
//! 永不暴露任何删除、修改、停止进程或写配置工具，也不生成可执行 `planId`、`stopToken` 或私钥；
//! 所有正式清理必须回到 TALOS Orbit 图形界面由用户二次确认。

use crate::{BoundedLine, MAX_REQUEST_LINE_BYTES, read_bounded_line};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn run_stdio_server(cancel: &Arc<AtomicBool>) {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout();
    while !cancel.load(Ordering::SeqCst) {
        let line = match read_bounded_line(&mut reader, MAX_REQUEST_LINE_BYTES) {
            BoundedLine::Eof => break,
            BoundedLine::TooLong => {
                let err = jsonrpc_error(
                    Value::Null,
                    -32600,
                    "Invalid Request: line exceeds size limit",
                );
                if writeln!(stdout, "{err}").is_err() || stdout.flush().is_err() {
                    break;
                }
                continue;
            }
            BoundedLine::InvalidUtf8 => {
                let err = jsonrpc_error(Value::Null, -32700, "Parse error: invalid UTF-8");
                if writeln!(stdout, "{err}").is_err() || stdout.flush().is_err() {
                    break;
                }
                continue;
            }
            BoundedLine::Line(s) => s,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => {
                let err = jsonrpc_error(Value::Null, -32700, "Parse error: invalid JSON");
                if writeln!(stdout, "{err}").is_err() || stdout.flush().is_err() {
                    break;
                }
                continue;
            }
        };
        if let Some(resp) = handle_request(&req, cancel)
            && (writeln!(stdout, "{resp}").is_err() || stdout.flush().is_err())
        {
            break;
        }
    }
}

pub fn handle_request(req: &Value, cancel: &Arc<AtomicBool>) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: expected a single JSON-RPC 2.0 object",
        ));
    };
    let id = obj.get("id").cloned();
    if let Some(ref id_val) = id
        && !matches!(id_val, Value::String(_) | Value::Number(_) | Value::Null)
    {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: id must be a string, number, or null",
        ));
    }
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(jsonrpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: jsonrpc must be \"2.0\"",
        ));
    }
    let Some(method) = obj
        .get("method")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    else {
        return Some(jsonrpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: method must be a non-empty string",
        ));
    };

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
            let Some(params) = obj.get("params").and_then(Value::as_object) else {
                return Some(jsonrpc_error(id, -32602, "Invalid params: expected object"));
            };
            let Some(tool_name) = params
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: missing tool name",
                ));
            };
            if let Some(args) = params.get("arguments")
                && !args.as_object().is_some_and(|m| m.is_empty())
            {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: tools accept no arguments (additionalProperties=false)",
                ));
            }
            Some(call_readonly_tool(id, tool_name, cancel))
        }
        _ => Some(jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {method}"),
        )),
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
            "description": "按需只读分析近期 Codex / Cursor 会话日志与快照中的图片、音频及重复编码占比，仅返回聚合统计，不导出对话正文。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_clean_preview",
            "description": "零落盘只读预览可安全释放的 AI、开发者工具与系统缓存清单（绝不生成可执行计划或删除任何文件）。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_orphans_preview",
            "description": "零落盘只读预览已卸载 macOS 应用的孤立残留文件清单（绝不生成可执行计划或删除任何文件）。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_ports",
            "description": "零落盘只读探测本机监听中的开发服务、AI Agent 与 MCP 端口及所属进程摘要（含父进程宿主链与孤儿节点归因，不签发停止凭证）。",
            "inputSchema": empty_schema,
            "annotations": ro
        },
        {
            "name": "orbit_tools",
            "description": "只读探测本机已安装的主流编程工具版本与包管理器来源（会调用本机工具的 --version）。",
            "inputSchema": empty_schema,
            "annotations": json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            })
        }
    ])
}

fn call_readonly_tool(id: Value, tool_name: &str, cancel: &Arc<AtomicBool>) -> Value {
    let mapped_op = match tool_name {
        "orbit_status" => "status",
        "orbit_ai_audit" => "ai-assets-audit",
        "orbit_ai_depth" => "ai-depth",
        "orbit_clean_preview" => "clean-preview",
        "orbit_orphans_preview" => "orphans-preview",
        "orbit_ports" => "dev-ports",
        "orbit_tools" => "dev-tools",
        _ => {
            return jsonrpc_error(
                id,
                -32602,
                &format!(
                    "Unknown or disallowed tool '{tool_name}'. TALOS Orbit MCP is strictly read-only."
                ),
            );
        }
    };

    let resp = crate::dispatch_readonly(mapped_op, "mcp", cancel);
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
    use std::io::Cursor;

    #[test]
    fn mcp_initialize_and_tools_list_are_strictly_readonly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let init = handle_request(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"}),
            &cancel,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "talos-orbit");

        let list = handle_request(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            &cancel,
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 7);
        for t in tools {
            assert_eq!(t["annotations"]["readOnlyHint"], true);
            assert_eq!(t["annotations"]["destructiveHint"], false);
            let name = t["name"].as_str().unwrap();
            assert!(
                !name.contains("delete") && !name.contains("execute") && !name.contains("stop")
            );
            if name == "orbit_tools" {
                assert_eq!(t["annotations"]["openWorldHint"], true);
                assert!(t["description"].as_str().unwrap().contains("--version"));
            } else {
                assert_eq!(t["annotations"]["openWorldHint"], false);
            }
            if name == "orbit_ai_depth" {
                assert!(
                    t["description"]
                        .as_str()
                        .unwrap()
                        .contains("不导出对话正文")
                );
                assert!(!t["description"].as_str().unwrap().contains("不读取"));
            }
        }
    }

    #[test]
    fn mcp_rejects_unknown_mutating_invalid_version_extra_args_and_batch() {
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(
            handle_request(
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                &cancel
            )
            .is_none()
        );

        let denied = handle_request(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "execute"}}),
            &cancel,
        )
        .unwrap();
        assert_eq!(denied["error"]["code"], -32602);

        let extra_arg = handle_request(
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "orbit_status", "arguments": {"unexpected": 1}}}),
            &cancel,
        )
        .unwrap();
        assert_eq!(extra_arg["error"]["code"], -32602);

        let bad_ver = handle_request(
            &json!({"jsonrpc": "1.0", "id": 5, "method": "ping"}),
            &cancel,
        )
        .unwrap();
        assert_eq!(bad_ver["error"]["code"], -32600);

        let batch = handle_request(
            &json!([{"jsonrpc": "2.0", "id": 6, "method": "ping"}]),
            &cancel,
        )
        .unwrap();
        assert_eq!(batch["error"]["code"], -32600);

        for bad_id in [json!(true), json!([1]), json!({"a": 1})] {
            let r = handle_request(
                &json!({"jsonrpc": "2.0", "id": bad_id, "method": "ping"}),
                &cancel,
            )
            .unwrap();
            assert_eq!(r["error"]["code"], -32600);
            assert_eq!(r["id"], Value::Null);
        }
    }

    #[test]
    fn bounded_line_distinguishes_invalid_utf8_from_too_long() {
        let mut cursor = Cursor::new(b"\xff\xfe\nok\n");
        assert!(matches!(
            read_bounded_line(&mut cursor, 16),
            BoundedLine::InvalidUtf8
        ));
        match read_bounded_line(&mut cursor, 16) {
            BoundedLine::Line(s) => assert_eq!(s, "ok"),
            _ => panic!("expected next line after invalid utf-8 line"),
        }
    }

    #[test]
    fn bounded_line_rejects_oversized_input_and_resumes_next_line() {
        let mut cursor = Cursor::new(b"abcdefghij\nok\n");
        assert!(matches!(
            read_bounded_line(&mut cursor, 5),
            BoundedLine::TooLong
        ));
        match read_bounded_line(&mut cursor, 5) {
            BoundedLine::Line(s) => assert_eq!(s, "ok"),
            _ => panic!("expected next line after draining oversized line"),
        }
        assert!(matches!(
            read_bounded_line(&mut cursor, 5),
            BoundedLine::Eof
        ));
    }
}
