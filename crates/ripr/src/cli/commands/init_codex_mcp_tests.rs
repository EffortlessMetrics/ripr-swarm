#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_config(name: &str, existing: Option<&str>) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-init-codex-{name}-{}-{nanos}",
        std::process::id()
    ));
    let path = root.join(CODEX_MCP_FILE);
    if let Some(text) = existing {
        let parent = path.parent().ok_or("config path has no parent")?;
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        std::fs::write(&path, text).map_err(|err| err.to_string())?;
    }
    Ok(path)
}

fn ripr_entry(body: &str) -> Result<toml::Table, String> {
    let document = body.parse::<toml::Table>().map_err(|err| err.to_string())?;
    document
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .and_then(|servers| servers.get("ripr"))
        .and_then(toml::Value::as_table)
        .cloned()
        .ok_or_else(|| format!("no [mcp_servers.ripr] in:\n{body}"))
}

#[test]
fn missing_file_is_created_with_the_read_only_stdio_server() -> Result<(), String> {
    let path = temp_config("create", None)?;
    let target = plan_codex_mcp_target(path)?;
    assert_eq!(target.action, InitAction::Create);
    let entry = ripr_entry(&target.body)?;
    assert_eq!(
        entry.get("command").and_then(toml::Value::as_str),
        Some("ripr")
    );
    let args: Vec<&str> = entry
        .get("args")
        .and_then(toml::Value::as_array)
        .ok_or("args missing")?
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(args, ["mcp", "--stdio"]);
    let slim = entry
        .get("env")
        .and_then(toml::Value::as_table)
        .and_then(|env| env.get("RIPR_MCP_TOOLS_LIST"))
        .and_then(toml::Value::as_str);
    assert_eq!(slim, Some("slim"));
    Ok(())
}

#[test]
fn existing_config_keeps_every_byte_and_gains_the_ripr_table() -> Result<(), String> {
    let user = "# my codex settings\nmodel = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"docs-mcp\"";
    let path = temp_config("append", Some(user))?;
    let target = plan_codex_mcp_target(path)?;
    assert_eq!(target.action, InitAction::Update);
    assert!(
        target.body.starts_with(&format!("{user}\n")),
        "user text must be kept verbatim:\n{}",
        target.body
    );
    let document = target
        .body
        .parse::<toml::Table>()
        .map_err(|err| err.to_string())?;
    assert_eq!(
        document.get("model").and_then(toml::Value::as_str),
        Some("o3")
    );
    let servers = document
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .ok_or("mcp_servers missing")?;
    assert!(servers.contains_key("docs"), "user's server was dropped");
    assert!(servers.contains_key("ripr"), "ripr server was not added");
    Ok(())
}

#[test]
fn existing_ripr_server_is_left_alone_and_rerun_is_a_no_op() -> Result<(), String> {
    let user =
        "[mcp_servers.ripr]\ncommand = \"/opt/ripr/bin/ripr\"\nargs = [\"mcp\", \"--stdio\"]\n";
    let path = temp_config("keep", Some(user))?;
    let target = plan_codex_mcp_target(path)?;
    assert_eq!(target.action, InitAction::LeaveUnchanged);
    assert_eq!(target.body, user);
    Ok(())
}

#[test]
fn inline_mcp_servers_value_is_refused_not_rewritten() -> Result<(), String> {
    let user = "mcp_servers = { docs = { command = \"docs-mcp\" } }\n";
    let path = temp_config("inline", Some(user))?;
    let err = match plan_codex_mcp_target(path) {
        Ok(target) => return Err(format!("expected a refusal, got {:?}", target.action)),
        Err(err) => err,
    };
    assert!(err.contains("add this table by hand"), "{err}");
    assert!(err.contains("[mcp_servers.ripr]"), "{err}");
    Ok(())
}

#[test]
fn invalid_toml_is_refused() -> Result<(), String> {
    let path = temp_config("invalid", Some("model = \n"))?;
    let err = match plan_codex_mcp_target(path) {
        Ok(target) => return Err(format!("expected a refusal, got {:?}", target.action)),
        Err(err) => err,
    };
    assert!(err.contains("is not valid TOML"), "{err}");
    assert!(err.contains("nothing was written"), "{err}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_config_is_refused() -> Result<(), String> {
    let real = temp_config("symlink-real", Some("model = \"o3\"\n"))?;
    let link = temp_config("symlink-link", None)?;
    let parent = link.parent().ok_or("link has no parent")?;
    std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&real, &link).map_err(|err| err.to_string())?;
    let err = match plan_codex_mcp_target(link) {
        Ok(target) => return Err(format!("expected a refusal, got {:?}", target.action)),
        Err(err) => err,
    };
    assert!(err.contains("is a symlink"), "{err}");
    Ok(())
}
