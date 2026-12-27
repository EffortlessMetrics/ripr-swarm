//! Bounded retry for staging the pinned `uv` bootstrap client (#22165).
//!
//! pip's own `--retries` covers a connection that fails to open, not a wheel
//! download cut off mid-transfer (`ConnectionResetError` / `IncompleteRead`).
//! A dropped download retries a bounded number of times and keeps the last
//! error; a real install or spawn failure fails on the first attempt.

use std::process::Output;

pub(crate) const UV_STAGE_MAX_ATTEMPTS: usize = 3;

const TRANSIENT_DROP_SIGNATURES: [&str; 11] = [
    "ConnectionResetError",
    "ConnectionAbortedError",
    "Connection reset by peer",
    "RemoteDisconnected",
    "IncompleteRead",
    "ChunkedEncodingError",
    "urllib3.exceptions.ProtocolError",
    "ReadTimeoutError",
    "ConnectTimeoutError",
    "Temporary failure in name resolution",
    "Network is unreachable",
];

pub(crate) fn transient_download_drop(stderr: &str, stdout: &str) -> bool {
    TRANSIENT_DROP_SIGNATURES
        .iter()
        .any(|signature| stderr.contains(signature) || stdout.contains(signature))
}

pub(crate) fn stage_uv_bootstrap_with_retry<F>(
    what: &str,
    max_attempts: usize,
    mut attempt: F,
) -> Result<(), String>
where
    F: FnMut() -> Result<Output, String>,
{
    let max_attempts = max_attempts.max(1);
    for current in 1..=max_attempts {
        let output = attempt()?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let last_error = format!(
            "{what} failed with status {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status.code()
        );
        if current < max_attempts && transient_download_drop(&stderr, &stdout) {
            continue;
        }
        if current > 1 {
            return Err(format!(
                "{last_error}\n(staging retried on dropped downloads; {current} attempts ran, last error kept)"
            ));
        }
        return Err(last_error);
    }
    Err(format!("{what} did not run"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitStatus;

    #[cfg(windows)]
    fn exit_status(code: i32) -> ExitStatus {
        std::os::windows::process::ExitStatusExt::from_raw(code.cast_unsigned())
    }

    #[cfg(unix)]
    fn exit_status(code: i32) -> ExitStatus {
        std::os::unix::process::ExitStatusExt::from_raw(code << 8)
    }

    fn failed_output(code: i32, stderr: &str) -> Output {
        Output {
            status: exit_status(code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    fn ok_output() -> Output {
        Output {
            status: exit_status(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }

    #[test]
    fn dropped_download_retries_then_succeeds() -> Result<(), String> {
        let mut calls = 0;
        stage_uv_bootstrap_with_retry("stage uv", UV_STAGE_MAX_ATTEMPTS, || {
            calls += 1;
            if calls == 1 {
                return Ok(failed_output(
                    2,
                    "Downloading uv.whl\nERROR: Exception: ... ConnectionResetError(104, 'Connection reset by peer')",
                ));
            }
            Ok(ok_output())
        })?;
        if calls != 2 {
            return Err(format!("expected 2 attempts, got {calls}"));
        }
        Ok(())
    }

    #[test]
    fn persistent_dropped_download_stops_bounded_and_keeps_last_error() -> Result<(), String> {
        let mut calls = 0;
        let err = match stage_uv_bootstrap_with_retry("stage uv", UV_STAGE_MAX_ATTEMPTS, || {
            calls += 1;
            Ok(failed_output(
                2,
                &format!("attempt-{calls} ConnectionResetError(104, 'Connection reset by peer')"),
            ))
        }) {
            Ok(()) => return Err("persistent drop unexpectedly succeeded".to_string()),
            Err(err) => err,
        };
        if calls != UV_STAGE_MAX_ATTEMPTS {
            return Err(format!(
                "expected {UV_STAGE_MAX_ATTEMPTS} attempts, got {calls}"
            ));
        }
        if !err.contains(&format!("attempt-{}", UV_STAGE_MAX_ATTEMPTS))
            || !err.contains("status Some(2)")
        {
            return Err(format!("last error not preserved: {err}"));
        }
        Ok(())
    }

    #[test]
    fn real_install_failure_is_not_retried() -> Result<(), String> {
        let mut calls = 0;
        let err = match stage_uv_bootstrap_with_retry("stage uv", UV_STAGE_MAX_ATTEMPTS, || {
            calls += 1;
            Ok(failed_output(
                1,
                "ERROR: No matching distribution found for uv==0.0.0-nonexistent",
            ))
        }) {
            Ok(()) => return Err("resolver failure unexpectedly succeeded".to_string()),
            Err(err) => err,
        };
        if calls != 1 {
            return Err(format!("real install failure retried {calls} times"));
        }
        if !err.contains("No matching distribution found") || !err.contains("status Some(1)") {
            return Err(format!("install failure detail lost: {err}"));
        }
        Ok(())
    }

    #[test]
    fn spawn_error_is_not_retried_and_success_never_retries() -> Result<(), String> {
        let mut calls = 0;
        let err = match stage_uv_bootstrap_with_retry("stage uv", UV_STAGE_MAX_ATTEMPTS, || {
            calls += 1;
            Err("spawn failed: missing python".to_string())
        }) {
            Ok(()) => return Err("spawn failure unexpectedly succeeded".to_string()),
            Err(err) => err,
        };
        if calls != 1 || !err.contains("missing python") {
            return Err(format!(
                "unexpected spawn error handling: calls={calls} err={err}"
            ));
        }
        if !transient_download_drop("ConnectionResetError", "") {
            return Err("expected ConnectionResetError to be recognized".to_string());
        }
        let mut ok_calls = 0;
        stage_uv_bootstrap_with_retry("stage uv", UV_STAGE_MAX_ATTEMPTS, || {
            ok_calls += 1;
            let mut output = ok_output();
            output.stderr = b"warning mentions ConnectionResetError".to_vec();
            Ok(output)
        })?;
        if ok_calls != 1 {
            return Err("successful output with token was retried".to_string());
        }
        Ok(())
    }
}
