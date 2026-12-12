//! Project-scoped Codex MCP config for `ripr init --agents codex --mcp` (#17573).
//!
//! Codex reads `.codex/config.toml` from a project it trusts, so the repo can
//! carry the same read-only `ripr mcp --stdio` server that `.mcp.json` gives
//! Claude Code and `.cursor/mcp.json` gives Cursor. Trust stays Codex's
//! decision; init writes no trust setting.
//!
//! The crate has no format-preserving TOML editor, so an existing file is only
//! ever appended to: ripr adds its own `[mcp_servers.ripr]` table after the
//! user's text and re-parses the result. An existing `ripr` entry is kept,
//! even under `--force`; an inline `mcp_servers` value it cannot append to is
//! refused with a hand-edit instruction rather than rewritten.

use std::path::{Path, PathBuf};

use super::init::{InitAction, InitTarget, path_is_occupied};
use crate::output;

/// Project config Codex reads in a trusted project.
pub(super) const CODEX_MCP_FILE: &str = ".codex/config.toml";

const SERVER_NAME: &str = "ripr";

/// The table ripr writes. `RIPR_MCP_TOOLS_LIST = "slim"` mirrors the JSON
/// entry so an older ripr binary also serves the slim `tools/list`.
fn server_table() -> &'static str {
    "[mcp_servers.ripr]\ncommand = \"ripr\"\nargs = [\"mcp\", \"--stdio\"]\nenv = { RIPR_MCP_TOOLS_LIST = \"slim\" }\n"
}

fn parse(text: &str, shown: &str, what: &str) -> Result<toml::Table, String> {
    text.parse::<toml::Table>().map_err(|err| {
        let reason = err.message().trim().to_string();
        format!(
            "{what} {shown} is not valid TOML ({reason}); fix it or remove it, nothing was written"
        )
    })
}

fn has_ripr_server(document: &toml::Table) -> bool {
    document
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .is_some_and(|servers| servers.contains_key(SERVER_NAME))
}

/// Plan the `.codex/config.toml` write: create it, append ripr's table to the
/// user's file, or leave an existing `ripr` server alone. `--force` keeps an
/// existing entry too: replacing it would mean reformatting the user's file,
/// and refusing would block the `--agents ... --force` block refresh.
pub(super) fn plan_codex_mcp_target(path: PathBuf) -> Result<InitTarget, String> {
    let shown = output::path::human_path(&path);
    if !path_is_occupied(&path)? {
        return Ok(InitTarget {
            path,
            action: InitAction::Create,
            body: server_table().to_string(),
        });
    }
    refuse_symlink(&path, &shown)?;
    // A FIFO (or other special file) passes the symlink check and would block
    // `open` forever (#19017); refuse it by name like the agent files do.
    if !path.is_file() {
        return Err(format!(
            "existing {shown} is not a regular file; remove it or pass another --root, nothing was written"
        ));
    }
    let text = std::fs::read_to_string(&path).map_err(|err| {
        format!("cannot read existing {shown}: {err}; check you can read that file, then rerun")
    })?;
    let document = parse(&text, &shown, "existing")?;
    if has_ripr_server(&document) {
        return Ok(InitTarget {
            path,
            action: InitAction::LeaveUnchanged,
            body: text,
        });
    }
    let mut body = text;
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    if !body.is_empty() {
        body.push('\n');
    }
    body.push_str(server_table());
    // An inline `mcp_servers = { ... }` (or a non-table value) cannot take an
    // appended `[mcp_servers.ripr]` table; the re-parse catches it.
    let merged = body.parse::<toml::Table>().ok();
    if !merged.as_ref().is_some_and(has_ripr_server) {
        return Err(format!(
            "cannot add the `ripr` server to existing {shown} without rewriting it; add this table by hand, nothing was written:\n{}",
            server_table().trim_end()
        ));
    }
    Ok(InitTarget {
        path,
        action: InitAction::Update,
        body,
    })
}

/// The atomic write replaces the directory entry, so a symlinked config would
/// be swapped for a plain copy and its real target never updated.
fn refuse_symlink(path: &Path, shown: &str) -> Result<(), String> {
    let is_symlink = std::fs::symlink_metadata(path)
        .map_err(|err| {
            format!("cannot inspect {shown}: {err}; check permissions on that path, then rerun")
        })?
        .file_type()
        .is_symlink();
    if is_symlink {
        return Err(format!(
            "existing {shown} is a symlink; add the `ripr` server to its target by hand, nothing was written"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "init_codex_mcp_tests.rs"]
mod tests;
