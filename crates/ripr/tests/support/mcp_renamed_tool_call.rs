//! #20567: a malformed `tools/call` reaches the server under a private
//! method name set by the transport. A client cannot use that name itself.

use super::{current_meta, line, response_lines, run_mcp, workspace_root};
use serde_json::{Value, json};

#[test]
fn a_client_sent_private_malformed_call_method_is_an_unknown_method() -> Result<(), String> {
    let root = workspace_root()?;
    let method = "ripr/malformed-tools-call";
    let mut requests = line(json!({
        "jsonrpc": "2.0", "id": "setup", "method": "server/discover",
        "params": {"_meta": current_meta()}
    }))?;
    requests.extend(line(json!({
        "jsonrpc": "2.0", "id": "private", "method": method,
        "params": {"_meta": current_meta(), "name": "ripr_workspace_status", "arguments": null}
    }))?);
    // The same params under the real method keep the server's own refusal.
    requests.extend(line(json!({
        "jsonrpc": "2.0", "id": "real", "method": "tools/call",
        "params": {"_meta": current_meta(), "name": "ripr_workspace_status", "arguments": null}
    }))?);
    requests.extend(line(json!({
        "jsonrpc": "2.0", "id": "no-name", "method": "tools/call",
        "params": {"_meta": current_meta(), "arguments": {}}
    }))?);
    let output = run_mcp(&root, &[&requests])?;
    let replies = response_lines(&output)?;
    if replies.len() != 4 || replies[0].get("result").is_none() {
        return Err(format!("fixture did not initialize: {replies:?}"));
    }
    let private = &replies[1];
    if private.get("id") != Some(&json!("private"))
        || private.pointer("/error/code") != Some(&json!(-32601))
        || private.pointer("/error/message") != Some(&json!(format!("Method not found: {method}")))
    {
        return Err(format!(
            "the private method name must not be served to a client: {private}"
        ));
    }
    for (reply, id) in replies[2..].iter().zip(["real", "no-name"]) {
        let message = reply
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if reply.get("id") != Some(&json!(id))
            || reply.pointer("/error/code") != Some(&json!(-32602))
            || reply.pointer("/error/data/method") != Some(&json!("tools/call"))
            || !message.contains("`name` (string) is required")
            || message.contains(method)
        {
            return Err(format!(
                "{id}: a malformed tools/call must keep the server's refusal: {reply}"
            ));
        }
    }
    Ok(())
}
