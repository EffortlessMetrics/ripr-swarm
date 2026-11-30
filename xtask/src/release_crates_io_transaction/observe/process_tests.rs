//! Native no-network controls of the actual registry GET process consumer.

use super::*;
use std::fs;
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static NEXT: AtomicU64 = AtomicU64::new(0);
const URL: &str = "https://index.crates.io/ri/pr/ripr";
const SECRET: &str = "fixture-value-never-a-real-credential";

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Root {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "ripr-registry-get-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn transfer(&self, body: &str) -> Result<PathBuf, String> {
        let path = self.0.join("curl");
        fs::write(&path, format!("#!/bin/sh\n{body}\n"))
            .map_err(|error| error.to_string())?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        Ok(path)
    }
}

fn budget() -> ByteCaptureBudget {
    ByteCaptureBudget {
        timeout: Duration::from_secs(5),
        stdout_bytes: 4096,
        stderr_bytes: 4096,
    }
}

#[test]
fn actual_registry_get_clears_ambient_values_and_preserves_http_bytes() -> Result<(), String> {
    const MODE: &str = "RIPR_REGISTRY_GET_CHILD";
    if std::env::var(MODE).as_deref() == Ok("fixture") {
        // Read one byte through an unbuffered duplicate of the inherited pipe.
        // This proves the outer stimulus arrived while leaving its remaining
        // newline-terminated value available to a wrongly inheriting child.
        let input = std::io::stdin();
        let owned = input
            .as_fd()
            .try_clone_to_owned()
            .map_err(|error| error.to_string())?;
        let mut inherited = fs::File::from(owned);
        let mut prefix = [0];
        inherited
            .read_exact(&mut prefix)
            .map_err(|error| error.to_string())?;
        assert_eq!(prefix, *b"!");
        drop(inherited);
        // The actual public consumer resolves the fixture executable through
        // this child's PATH, then uses its normal cleared process boundary.
        let response = HttpsGet.get(URL)?;
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"retained public bytes");
        let argv = fs::read_to_string("argv.txt").map_err(|error| error.to_string())?;
        assert_eq!(
            argv.lines().collect::<Vec<_>>(),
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
                "120",
                "--user-agent",
                "ripr-xtask-release-crates-io-transaction-observe",
                "--write-out",
                "%{http_code}",
                "https://index.crates.io/ri/pr/ripr",
            ]
        );
        assert_eq!(fs::read("starts").map_err(|error| error.to_string())?, b"x");
        println!("actual-registry-get-child-executed");
        return Ok(());
    }

    let root = Root::new()?;
    root.transfer(
        "test -z \"${CARGO_REGISTRY_TOKEN+x}\" || exit 90\n\
         test -z \"${CURL_HOME+x}\" || exit 91\n\
         test -z \"${HTTPS_PROXY+x}\" || exit 92\n\
         test -z \"${RIPR_REGISTRY_GET_CHILD+x}\" || exit 93\n\
         if IFS= read -r value; then exit 94; fi\n\
         printf '%s\\n' \"$@\" > argv.txt\n\
         printf x >> starts\n\
         printf 'retained public bytes200'",
    )?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let path = root.0.to_str().ok_or("fixture path is not UTF-8")?;
    let args = [
        "--exact",
        "release_crates_io_transaction::observe::process_tests::actual_registry_get_clears_ambient_values_and_preserves_http_bytes",
        "--nocapture",
        "--test-threads=1",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    let output = run::capture_bytes_in_dir_with_input_env_budget(
        &executable,
        &args,
        (&root.0, Some(b"!fixture-stdin-that-must-not-reach-get\n")),
        (
            &[
                (MODE, "fixture"),
                ("PATH", path),
                ("CARGO_REGISTRY_TOKEN", SECRET),
                ("CURL_HOME", path),
                ("HTTPS_PROXY", SECRET),
            ],
            &[],
        ),
        ByteCaptureBudget {
            timeout: Duration::from_secs(20),
            ..budget()
        },
        "synthetic registry GET child",
    )?;
    assert!(!output.timed_out);
    assert!(output.status.is_some_and(|status| status.success()));
    let stdout = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    assert!(stdout.contains("actual-registry-get-child-executed"));
    assert!(!stdout.contains(SECRET));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(SECRET));
    Ok(())
}

#[test]
fn registry_get_refuses_unbounded_or_failed_process_observations() -> Result<(), String> {
    let root = Root::new()?;
    let program = root.transfer("printf x >> starts; printf 'not followed302'")?;
    let response = get_with(&program, &root.0, URL, budget())?;
    assert_eq!(response.status, 302);
    assert_eq!(response.body, b"not followed");
    assert_eq!(
        fs::read(root.0.join("starts")).map_err(|error| error.to_string())?,
        b"x"
    );
    assert!(
        get_with(&program, &root.0, "http://example.invalid/", budget()).is_err_and(|error| error
            == "registry GET endpoint is outside the fixed HTTPS registry paths")
    );
    assert_eq!(
        fs::read(root.0.join("starts")).map_err(|error| error.to_string())?,
        b"x",
        "refused URL launched a process"
    );

    for (script, limits) in [
        (format!("printf '%s' '{SECRET}' >&2; exit 7"), budget()),
        (format!("printf '%s' '{SECRET}000'"), budget()),
        (
            "printf 'too much output200'".into(),
            ByteCaptureBudget {
                stdout_bytes: 4,
                ..budget()
            },
        ),
        (
            "printf 'too much diagnostic' >&2; printf '{}200'".into(),
            ByteCaptureBudget {
                stderr_bytes: 4,
                ..budget()
            },
        ),
        (
            "while :; do :; done".into(),
            ByteCaptureBudget {
                timeout: Duration::from_millis(100),
                ..budget()
            },
        ),
    ] {
        root.transfer(&script)?;
        let started = Instant::now();
        let error = get_with(&program, &root.0, URL, limits)
            .err()
            .ok_or("incomplete transfer was accepted")?;
        assert_eq!(error, TRANSFER_ERROR);
        assert!(!error.contains(SECRET));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    root.transfer("printf 'restored public bytes200'")?;
    let restored = get_with(&program, &root.0, URL, budget())?;
    assert_eq!(restored.status, 200);
    assert_eq!(restored.body, b"restored public bytes");
    Ok(())
}
