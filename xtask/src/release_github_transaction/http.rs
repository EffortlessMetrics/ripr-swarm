//! Bounded, read-only GitHub HTTP observations through the shared process owner.
//! A successful HTTP prefix is not a response when the native process failed.

use super::observe::{Response, parse_included};
use crate::run::{ByteCaptureBudget, TimedBytesOutput, capture_bytes_in_dir_with_input_env_budget};
use std::path::Path;
use std::time::Duration;

const JSON: &str = "application/vnd.github+json";
const BYTES: &str = "application/octet-stream";
const JSON_RESPONSE_LIMIT: usize = 16 * 1024 * 1024;
const ASSET_RESPONSE_LIMIT: usize = 512 * 1024 * 1024;

pub(super) fn get(path: &str, accept: &str) -> Result<Response, String> {
    if !path.starts_with("repos/")
        || path.contains(['\r', '\n', '#'])
        || !matches!(accept, JSON | BYTES)
    {
        return Err("GitHub read path or representation is outside the repository API".into());
    }
    let limit = if accept == BYTES {
        ASSET_RESPONSE_LIMIT
    } else {
        JSON_RESPONSE_LIMIT
    };
    let args = vec![
        "api".to_string(),
        "--hostname".to_string(),
        "github.com".to_string(),
        "--method".to_string(),
        "GET".to_string(),
        "--include".to_string(),
        "-H".to_string(),
        format!("Accept: {accept}"),
        "-H".to_string(),
        "X-GitHub-Api-Version: 2026-03-10".to_string(),
        format!("https://api.github.com/{path}"),
    ];
    let output = capture_bytes_in_dir_with_input_env_budget(
        Path::new("gh"),
        &args,
        (Path::new("."), None),
        (
            &[("GH_PROMPT_DISABLED", "1"), ("GH_PAGER", "cat")],
            &["GH_DEBUG", "GH_HOST", "GH_FORCE_TTY"],
        ),
        ByteCaptureBudget {
            timeout: Duration::from_mins(2),
            stdout_bytes: limit,
            stderr_bytes: 64 * 1024,
        },
        "bounded GitHub transaction observation",
    )
    .map_err(|_error| "GitHub request produced no complete bounded response".to_string())?;
    completed_response(&output)
}

fn completed_response(output: &TimedBytesOutput) -> Result<Response, String> {
    if output.timed_out {
        return Err("GitHub request timed out; outcome is not established".to_string());
    }
    let response = parse_included(&output.stdout)
        .ok_or_else(|| "GitHub request produced no complete HTTP response".to_string())?;
    let status = output
        .status
        .ok_or("GitHub process completion is unavailable")?;
    // gh reports an HTTP error with exit 1. Preserve those observed error
    // statuses for the existing observer's 404/visibility classification.
    // A successful prefix followed by a process/stream failure is not a
    // completed response, even when that prefix is valid JSON or exact bytes.
    if !status.success() && !(status.code() == Some(1) && (400..=599).contains(&response.status)) {
        return Err("GitHub process failed; response completion is not established".into());
    }
    Ok(response)
}

#[cfg(all(test, unix))]
mod process_tests;
