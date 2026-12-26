//! Bounded GitHub HTTP exchanges through the shared process owner: fixed-host
//! GETs for observation and the three fixed-shape release writes.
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
    get_as(path, accept, None)
}

/// A GET under an explicit token. `None` inherits the caller's `gh` login.
pub(super) fn get_as(path: &str, accept: &str, token: Option<&str>) -> Result<Response, String> {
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
            &environment(token),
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

/// The fixed `gh` environment, with the transaction's own token when given.
/// `GH_TOKEN` takes precedence over every stored `gh` login.
fn environment(token: Option<&str>) -> Vec<(&'static str, &str)> {
    let mut envs = vec![("GH_PROMPT_DISABLED", "1"), ("GH_PAGER", "cat")];
    if let Some(token) = token {
        envs.push(("GH_TOKEN", token));
    }
    envs
}

pub(super) fn completed_response(output: &TimedBytesOutput) -> Result<Response, String> {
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
    if !(status.success() || status.code() == Some(1) && (400..=599).contains(&response.status)) {
        return Err("GitHub process failed; response completion is not established".into());
    }
    Ok(response)
}

/// The only write methods the transaction uses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Method {
    Post,
    Patch,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Self::Post => "POST",
            Self::Patch => "PATCH",
        }
    }
}

/// One bounded write. `url` must be an absolute URL on `api.github.com` or,
/// for an asset upload, `uploads.github.com`, under the repository API. The
/// body is passed on standard input, never through a file path or a shell.
/// `Err` means no complete HTTP answer was obtained: the write outcome is
/// unknown and the caller must read before deciding anything.
pub(super) fn send(
    method: Method,
    url: &str,
    (content_type, body): (&str, &[u8]),
    token: &str,
) -> Result<Response, String> {
    if token.is_empty() {
        return Err("the publication credential is empty".into());
    }
    let fixed_host = [
        "https://api.github.com/repos/",
        "https://uploads.github.com/repos/",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix));
    if !fixed_host
        || url.contains(['\r', '\n', '#', ' '])
        || !matches!(content_type, "application/json" | BYTES)
    {
        return Err("GitHub write URL or representation is outside the release API".into());
    }
    let args = vec![
        "api".to_string(),
        "--hostname".to_string(),
        "github.com".to_string(),
        "--method".to_string(),
        method.as_str().to_string(),
        "--include".to_string(),
        "-H".to_string(),
        format!("Accept: {JSON}"),
        "-H".to_string(),
        format!("Content-Type: {content_type}"),
        "-H".to_string(),
        "X-GitHub-Api-Version: 2026-03-10".to_string(),
        "--input".to_string(),
        "-".to_string(),
        url.to_string(),
    ];
    let output = capture_bytes_in_dir_with_input_env_budget(
        Path::new("gh"),
        &args,
        (Path::new("."), Some(body)),
        (
            &environment(Some(token)),
            &["GH_DEBUG", "GH_HOST", "GH_FORCE_TTY"],
        ),
        ByteCaptureBudget {
            // An upload of the largest admitted subject over a slow link.
            timeout: Duration::from_mins(20),
            stdout_bytes: JSON_RESPONSE_LIMIT,
            stderr_bytes: 64 * 1024,
        },
        "bounded GitHub release write",
    )
    .map_err(|_error| "GitHub write produced no complete bounded response".to_string())?;
    completed_response(&output)
}

#[cfg(all(test, unix))]
mod process_tests;
