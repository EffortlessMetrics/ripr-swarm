//! The one crates.io write: PUT one exact framed payload (ripr#1649).
//!
//! The payload is the captured metadata-and-archive frame, written to the
//! child's stdin. The credential reaches the child only through its cleared
//! environment and curl's `--variable`/`--expand-header`, never argv or a
//! file. Only HTTP 200 is a reported success; every other answer, and no
//! answer, leaves the outcome unknown and is never retried here.

use super::super::observe::{split_status, transfer_program};
use crate::run::{self, ByteCaptureBudget};
use std::path::Path;
use std::time::Duration;

pub(super) const PUBLISH_URL: &str = "https://crates.io/api/v1/crates/new";
const TOKEN_VARIABLE: &str = "RIPR_CRATES_IO_PUBLISH_TOKEN";
const USER_AGENT: &str = "ripr-xtask-release-crates-io-transaction-publish";
const UNKNOWN: &str = "the upload produced no complete HTTP answer; its outcome is unknown";
const BUDGET: ByteCaptureBudget = ByteCaptureBudget {
    timeout: Duration::from_secs(305),
    stdout_bytes: 1024 * 1024,
    stderr_bytes: 16 * 1024,
};

pub(crate) trait Upload {
    /// Send one payload once. `Ok` only for an HTTP 200 answer.
    fn put(&mut self, payload: &[u8]) -> Result<(), String>;
}

/// The production upload. Constructed only by the live crates.io entry.
pub(crate) struct CurlPut {
    token: String,
}

impl CurlPut {
    pub(crate) fn new(token: String) -> Result<Self, String> {
        if token.is_empty() || token.bytes().any(|byte| !byte.is_ascii_graphic()) {
            return Err("the publication credential is empty or malformed".into());
        }
        Ok(Self { token })
    }
}

impl Upload for CurlPut {
    fn put(&mut self, payload: &[u8]) -> Result<(), String> {
        let program = transfer_program().map_err(|_error| UNKNOWN)?;
        let cwd = std::env::current_dir().map_err(|_error| UNKNOWN)?;
        put_with(&program, &cwd, &self.token, payload, BUDGET)
    }
}

pub(super) fn put_args() -> Vec<String> {
    // Config is disabled before every other flag. No redirect, proxy, retry,
    // netrc or URL glob; the body is exactly stdin.
    [
        "--disable",
        "--silent",
        "--show-error",
        "--globoff",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "0",
        "--proxy",
        "",
        "--noproxy",
        "*",
        "--connect-timeout",
        "20",
        "--max-time",
        "300",
        "--user-agent",
        USER_AGENT,
        "--variable",
        "%RIPR_CRATES_IO_PUBLISH_TOKEN",
        "--expand-header",
        "Authorization: {{RIPR_CRATES_IO_PUBLISH_TOKEN}}",
        "--request",
        "PUT",
        "--data-binary",
        "@-",
        "--write-out",
        "%{http_code}",
        PUBLISH_URL,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

pub(super) fn put_with(
    program: &Path,
    cwd: &Path,
    token: &str,
    payload: &[u8],
    budget: ByteCaptureBudget,
) -> Result<(), String> {
    let os_paths: Vec<(&str, String)> = {
        #[cfg(windows)]
        {
            ["SystemRoot", "WINDIR"]
                .into_iter()
                .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
                .collect()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    };
    let envs: Vec<(&str, &str)> = std::iter::once((TOKEN_VARIABLE, token))
        .chain(os_paths.iter().map(|(name, value)| (*name, value.as_str())))
        .collect();
    let output = run::capture_bytes_in_dir_with_input_clean_env_budget(
        program,
        &put_args(),
        (cwd, Some(payload)),
        &envs,
        budget,
        "crates.io upload",
    )
    .map_err(|_error| UNKNOWN)?;
    if output.timed_out || !output.status.is_some_and(|status| status.success()) {
        return Err(UNKNOWN.into());
    }
    let response = split_status(&output.stdout).ok_or(UNKNOWN)?;
    if response.status == 200 {
        return Ok(());
    }
    // The registry's own error detail is useful; the rest of the body and
    // child stderr never become diagnostics.
    let detail = serde_json::from_slice::<serde_json::Value>(&response.body)
        .ok()
        .and_then(|body| body["errors"][0]["detail"].as_str().map(str::to_string))
        .map(|detail| detail.chars().take(300).collect::<String>())
        .unwrap_or_default();
    Err(format!(
        "crates.io answered HTTP {}{}{detail}; the outcome is unknown until a fresh read",
        response.status,
        if detail.is_empty() { "" } else { ": " }
    ))
}

#[cfg(all(test, unix))]
mod process_tests;
