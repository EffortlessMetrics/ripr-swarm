//! Bounded, read-only origin access through the existing owned process runner.
//!
//! The endpoint and media type come from the closed retained-source reader.
//! This adapter exposes GET only; it cannot create a ref, release or asset.

use super::observe::{GitHubRead, Response, parse_included};
use crate::run::{ByteCaptureBudget, capture_bytes_in_dir_with_env_budget};
use std::path::Path;
use std::time::Duration;

const JSON_LIMIT: usize = 16 * 1024 * 1024;
const BYTE_LIMIT: usize = 512 * 1024 * 1024;
const HEADER_ALLOWANCE: usize = 64 * 1024;

pub(super) struct OriginRead;

impl GitHubRead for OriginRead {
    fn get(&mut self, path: &str, accept: &str) -> Result<Response, String> {
        read_with_program(Path::new("gh"), path, accept)
    }
}

fn read_with_program(program: &Path, path: &str, accept: &str) -> Result<Response, String> {
    let (args, limit) = request(path, accept)?;
    let output = capture_bytes_in_dir_with_env_budget(
        program,
        &args,
        Path::new("."),
        (
            &[("GH_PROMPT_DISABLED", "1"), ("GH_PAGER", "cat")],
            &["GH_DEBUG", "GH_HOST", "GH_FORCE_TTY"],
        ),
        ByteCaptureBudget {
            timeout: Duration::from_mins(2),
            stdout_bytes: limit + HEADER_ALLOWANCE,
            stderr_bytes: 64 * 1024,
        },
        "retained origin GET",
    )
    .map_err(|_error| "retained origin GET produced no complete bounded response".to_string())?;
    if output.timed_out {
        return Err("retained origin GET timed out".into());
    }
    if output.status.is_none_or(|status| !status.success()) {
        return Err("retained origin GET did not complete successfully".into());
    }
    // A valid-looking HTTP prefix cannot turn a failed transfer into complete
    // metadata. No diagnostic stderr or credential material is retained.
    let response = parse_included(&output.stdout)
        .ok_or("retained origin GET produced no complete HTTP response")?;
    if response.body.len() > limit {
        return Err("retained origin GET exceeds its response byte bound".into());
    }
    Ok(response)
}

fn request(path: &str, accept: &str) -> Result<(Vec<String>, usize), String> {
    if !path.starts_with("repos/")
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-'))
    {
        return Err("retained origin GET is outside the fixed repository API".into());
    }
    let limit = match accept {
        "application/vnd.github+json" => JSON_LIMIT,
        "application/vnd.github.raw+json" | "application/octet-stream" => BYTE_LIMIT,
        _ => return Err("retained origin GET has an unsupported response media type".into()),
    };
    let args = vec![
        "api".into(),
        "--hostname".into(),
        "github.com".into(),
        "--method".into(),
        "GET".into(),
        "--include".into(),
        "-H".into(),
        format!("Accept: {accept}"),
        "-H".into(),
        "X-GitHub-Api-Version: 2026-03-10".into(),
        format!("https://api.github.com/{path}"),
    ];
    Ok((args, limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_origin_requests_are_fixed_host_gets_with_closed_bounds() -> Result<(), String> {
        for (accept, limit) in [
            ("application/vnd.github+json", JSON_LIMIT),
            ("application/vnd.github.raw+json", BYTE_LIMIT),
            ("application/octet-stream", BYTE_LIMIT),
        ] {
            let (args, observed_limit) =
                request("repos/owner/source/actions/artifacts/23/zip", accept)?;
            assert_eq!(observed_limit, limit);
            assert_eq!(
                args,
                [
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    "--include",
                    "-H",
                    &format!("Accept: {accept}"),
                    "-H",
                    "X-GitHub-Api-Version: 2026-03-10",
                    "https://api.github.com/repos/owner/source/actions/artifacts/23/zip",
                ]
            );
        }
        for path in [
            "https://other.invalid/repos/owner/source",
            "repos/owner/source/../other",
            "repos/owner/source?method=POST",
            "repos/owner/source#fragment",
            "repos/owner/source\r\nX-Header: value",
            "repos//source",
        ] {
            let error = request(path, "application/vnd.github+json")
                .err()
                .ok_or("foreign retained origin path was admitted")?;
            assert_eq!(
                error,
                "retained origin GET is outside the fixed repository API"
            );
        }
        let error = request("repos/owner/source", "text/other")
            .err()
            .ok_or("foreign retained origin media type was admitted")?;
        assert_eq!(
            error,
            "retained origin GET has an unsupported response media type"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn retained_origin_refuses_complete_http_from_failed_process() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;

        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = Fixture(crate::tests::temp_dir("retained-origin-process-status"));
        let program = root.0.join("gh-fixture");
        let body = r#"{"id":17,"full_name":"fixture/source"}"#;
        // The body and headers are identical in every case. Only the native
        // exit status changes, so malformed output cannot satisfy the refusal.
        for exit in [0, 7, 0] {
            let script = format!(
                "#!/bin/sh\nprintf 'HTTP/1.1 200 OK\\r\\nContent-Length: {}\\r\\n\\r\\n%s' '{}'\nexit {exit}\n",
                body.len(),
                body,
            );
            std::fs::write(&program, script).map_err(|error| error.to_string())?;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
                .map_err(|error| error.to_string())?;
            let result = read_with_program(
                &program,
                "repos/fixture/source",
                "application/vnd.github+json",
            );
            if exit == 0 {
                let response = result?;
                assert_eq!(response.status, 200);
                assert_eq!(response.body, body.as_bytes());
            } else {
                let error = result
                    .err()
                    .ok_or("failed process admitted its valid HTTP response")?;
                assert_eq!(error, "retained origin GET did not complete successfully");
            }
        }
        Ok(())
    }
}
