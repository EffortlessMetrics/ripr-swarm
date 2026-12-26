//! Native exit status distinguishes a complete HTTP response from a valid
//! success prefix followed by a failed stream. No service or credential is used.

use super::*;

#[test]
fn native_http_failure_cannot_promote_a_success_prefix() -> Result<(), String> {
    for (http, exit, accepted) in [
        (200, 0, true),
        (201, 1, false),
        (200, 1, false),
        (404, 1, true),
        (422, 1, true),
        (502, 1, true),
        (200, 2, false),
        (200, 0, true),
    ] {
        let script = format!(
            "printf 'HTTP/2 {http} fixture\\r\\nContent-Type: application/json\\r\\n\\r\\n{{}}'; printf 'private-fixture-diagnostic' >&2; exit {exit}"
        );
        let output = capture_bytes_in_dir_with_input_env_budget(
            Path::new("sh"),
            &["-c".into(), script],
            (Path::new("."), None),
            (&[], &["GH_TOKEN", "GITHUB_TOKEN"]),
            ByteCaptureBudget {
                timeout: Duration::from_secs(10),
                stdout_bytes: 1024,
                stderr_bytes: 1024,
            },
            "GitHub HTTP completion fixture",
        )?;
        let result = completed_response(&output);
        assert_eq!(result.is_ok(), accepted, "HTTP {http}, native exit {exit}");
        match result {
            Ok(response) => {
                assert_eq!(response.status, http);
                assert_eq!(response.body.as_slice(), b"{}");
            }
            Err(reason) => assert_eq!(
                reason,
                "GitHub process failed; response completion is not established"
            ),
        }
    }
    Ok(())
}
