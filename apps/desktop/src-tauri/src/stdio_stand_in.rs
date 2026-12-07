//! **アプリに繋がらないときの、代わりの返事**（2026-12-07・複数の席から）。
//!
//! 前は、アプリに繋がらないと中継が最初の `initialize` に失敗を返していました。
//! Claude Code にはそれが「接続に失敗（failed to connect）」としか出ず、
//! **sshboard の口がまるごと消え、理由がエージェントに届きませんでした**
//! —— アプリが動いていないのか、一度も起動していないのかが分からず、
//! 人に何を頼めばよいかを言えませんでした。
//!
//! そこで、繋がらないときは**中継が自分で MCP の相手をし、理由を返す口を 1 本だけ**出します。
//! アプリが立ったら、`/mcp` で繋ぎ直せば元の口に戻ります。

use serde_json::{json, Value};

/// 理由を返す口の名前。
pub const OFFLINE_TOOL: &str = "why_sshboard_is_offline";

/// 相手が使う MCP の版に合わせて返す。分からなければこれ。
const FALLBACK_PROTOCOL: &str = "2025-03-26";

/// 理由に必ず添える、元へ戻す手順。
const HOW_TO_RECOVER: &str =
    "アプリが立ったら、MCP を繋ぎ直してください（Claude Code なら `/mcp`）。\
     繋ぎ直すまで、sshboard の口はこの 1 本だけです。";

/// 1 行に返す。**通知（`id` の無い行）には返しません。**
pub fn reply(line: &str, reason: &str) -> Option<String> {
    let message: Value = serde_json::from_str(line).ok()?;
    let id = message.get("id").filter(|id| !id.is_null())?.clone();
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => initialize(&message, reason),
        "tools/list" => json!({ "tools": [offline_tool()] }),
        "tools/call" => call(&message, reason),
        "ping" => json!({}),
        _ => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32000, "message": full(reason) },
                })
                .to_string(),
            )
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}

fn full(reason: &str) -> String {
    format!("{reason} {HOW_TO_RECOVER}")
}

fn initialize(message: &Value, reason: &str) -> Value {
    let protocol = message["params"]["protocolVersion"]
        .as_str()
        .unwrap_or(FALLBACK_PROTOCOL);
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "sshboard", "version": env!("CARGO_PKG_VERSION") },
        "instructions": format!(
            "sshboard のアプリに繋がっていません。{} 理由は {OFFLINE_TOOL} で読めます。",
            full(reason)
        ),
    })
}

fn offline_tool() -> Value {
    json!({
        "name": OFFLINE_TOOL,
        "description": "sshboard's app could not be reached, so its tools are missing. \
                        Call this to read why (not running, never started, or the window \
                        refused) and what to ask the person to do. Touches nothing.",
        "inputSchema": { "type": "object", "properties": {} },
    })
}

fn call(message: &Value, reason: &str) -> Value {
    let named = message["params"]["name"].as_str().unwrap_or_default();
    let text = if named == OFFLINE_TOOL {
        full(reason)
    } else {
        format!("{named} は使えません。{}", full(reason))
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": named != OFFLINE_TOOL,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHY: &str = "sshboard のアプリが動いていません。";

    fn answer(line: &str) -> Value {
        serde_json::from_str(&reply(line, WHY).expect("返事が無い")).expect("JSON でない")
    }

    #[test]
    fn initialize_succeeds_and_says_why_instead_of_failing_the_connection() {
        let got = answer(
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        );
        assert_eq!(got["id"], 0);
        assert!(got.get("error").is_none(), "接続ごと失敗させている: {got}");
        assert_eq!(got["result"]["protocolVersion"], "2025-06-18");
        let said = got["result"]["instructions"].as_str().unwrap_or_default();
        assert!(said.contains(WHY) && said.contains("/mcp"), "{said}");
    }

    #[test]
    fn the_only_tool_is_the_one_that_explains() {
        let got = answer(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
        let tools = got["result"]["tools"].as_array().expect("一覧が無い");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], OFFLINE_TOOL);
    }

    #[test]
    fn calling_it_returns_the_reason_and_how_to_recover() {
        let got = answer(&format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"{OFFLINE_TOOL}"}}}}"#
        ));
        let text = got["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(text.contains(WHY) && text.contains("/mcp"), "{text}");
        assert_eq!(got["result"]["isError"], false);
    }

    #[test]
    fn calling_a_real_tool_says_why_it_is_missing() {
        let got = answer(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_operation"}}"#,
        );
        let text = got["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(
            text.contains("run_operation") && text.contains(WHY),
            "{text}"
        );
        assert_eq!(got["result"]["isError"], true);
    }

    #[test]
    fn notifications_get_no_reply() {
        assert!(reply(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            WHY
        )
        .is_none());
    }

    #[test]
    fn anything_else_is_an_error_that_still_says_why() {
        let got = answer(r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#);
        let said = got["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains(WHY), "{said}");
    }
}
