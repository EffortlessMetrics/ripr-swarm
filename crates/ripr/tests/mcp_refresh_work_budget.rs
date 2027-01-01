//! Per-change guard on MCP `ripr_refresh` evidence work (#18584).
//!
//! #17051 stopped `ripr_refresh` from running a repo-wide reclassification per
//! edit (tokio: 170 s to 5 s). The removed rerun fired when the default seam
//! cut was lifted for a repository between the default limit and the repair
//! ceiling (10,000 < seams <= 20,000): it classified every seam again and threw
//! the result away. Nothing guarded that end to end, and wall time cannot be
//! judged per change on a shared runner, so this counts the work instead.
//!
//! The subject is a temporary git repository whose `src/unrelated.rs` holds
//! thousands of generated comparisons, which puts the repository in that band,
//! beside a small `src/pricing.rs` with its tests. Only `src/pricing.rs` is
//! edited in the worktree. `ripr mcp --stdio` serves one `ripr_refresh` with
//! `source: worktree`, then exits; the process's `ripr_work_counts` stderr line
//! reports `evidence_seams_evaluated`, the seams handed to test-grip evidence
//! passes, and `compact_evidence_seams_evaluated`, the seams the compact
//! (badge/count) path classifies without a pass; the ceiling bounds both. A
//! diff-scoped refresh evaluates a handful; a repo-wide pass through either
//! path would evaluate about the repository's whole seam total. A counter that stopped
//! counting falls under the floor. The same line's `repo_seam_cuts_lifted` and
//! `repo_seam_total_max`, set by the producer's seam-limit fact, must show the
//! limit judged on the edit's own seams (#23758): no lifted cut and a total
//! within the ceiling, where a count of the repository would be 10,406.
//!
//! Measured 2026-12-08 on Linux x86_64 (dev profile, cold cache, one rayon
//! thread), identical in every run: `evidence_seams_evaluated` is 6 (the
//! three `pricing` functions' two seams each) and
//! `compact_evidence_seams_evaluated` is 0, for a repository of 10,406 seams;
//! the process makes 82 Rust file parses. Floor 3, ceiling 100.
//!
//! With the pre-#17051 rerun restored, the same test failed with evaluated
//! equal to 10,412 (the whole repository, 150 s instead of 2 s). Since #23758
//! the refresh no longer counts the repository's seams at all. A deliberate cost raises the ceiling in the same
//! change and says why. Run with `--nocapture` to print the
//! `mcp-refresh-work-budget` line.
//!
//! Not covered: time inside one pass, other MCP tools, and repositories
//! whose change is itself past the seam limit.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROTOCOL_VERSION: &str = "2025-11-25";
const TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";
const CACHE_ENV: &str = "RIPR_CACHE_DIR";
const SEAM_LIMIT_ENV: &str = "RIPR_REPO_EXPOSURE_SEAM_LIMIT";
const TOKEN_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN";
const LINE_PREFIX: &str = "ripr_work_counts ";
const FIELD: &str = "evidence_seams_evaluated";
const COMPACT_FIELD: &str = "compact_evidence_seams_evaluated";
const REPLY_TIMEOUT: Duration = Duration::from_mins(3);
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Generated one-comparison functions in `src/unrelated.rs` (two seams each,
/// measured 10,406 seams in all).
const BULK_FUNCTIONS: usize = 5_200;

/// The built-in default seam limit, which the repository's seam total is over.
const DEFAULT_SEAM_LIMIT: u64 = 10_000;

/// Bounds on evaluated seams: `(floor, ceiling)`.
const BOUNDS: (u64, u64) = (3, 100);

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PRICING_BASE: &str = "pub fn is_adult(age: i32) -> bool {\n    age > 18\n}\n\n\
pub fn free_shipping(total: i32) -> bool {\n    total > 100\n}\n\n\
pub fn is_long(len: usize) -> bool {\n    len > 5\n}\n\n\
#[cfg(test)]\nmod tests {\n    use super::*;\n\n\
    #[test]\n    fn adult() {\n        assert!(is_adult(30));\n    }\n\n\
    #[test]\n    fn ships_free() {\n        assert!(free_shipping(500));\n    }\n\n\
    #[test]\n    fn long_name() {\n        assert!(is_long(9));\n    }\n}\n";

fn unrelated_source() -> String {
    let mut text = String::new();
    for n in 0..BULK_FUNCTIONS {
        text.push_str(&format!("pub fn bulk_{n}(v: i32) -> bool {{ v > {n} }}\n"));
    }
    text
}

/// A committed repository with an uncommitted edit to `src/pricing.rs` only.
fn edited_repo() -> TestResult<(PathBuf, Scratch)> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-refresh-work-budget-{}-{stamp}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let cleanup = Scratch(root.clone());
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp-refresh-budget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(root.join(".gitignore"), "ripr-cache/\n")?;
    std::fs::write(root.join("src/lib.rs"), "mod pricing;\nmod unrelated;\n")?;
    std::fs::write(root.join("src/pricing.rs"), PRICING_BASE)?;
    std::fs::write(root.join("src/unrelated.rs"), unrelated_source())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "base"])?;
    assert!(PRICING_BASE.contains("age > 18"), "edit premise");
    std::fs::write(
        root.join("src/pricing.rs"),
        PRICING_BASE.replacen("age > 18", "age >= 18", 1),
    )?;
    Ok((root, cleanup))
}

/// What one served `ripr_refresh` left behind.
struct Served {
    refresh: Value,
    stderr: String,
}

fn send(stdin: &mut std::process::ChildStdin, request: &Value) -> TestResult {
    let mut encoded = serde_json::to_vec(request)?;
    encoded.push(b'\n');
    stdin.write_all(&encoded)?;
    stdin.flush()?;
    Ok(())
}

/// Serve one `ripr_refresh` over `mcp --stdio`, then close stdin and reap.
fn serve_refresh(root: &Path) -> TestResult<Served> {
    let cache_dir = root.join("ripr-cache");
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    // No inherited RIPR_* knob (seam limits, fast paths, cache caps, receipt
    // token) may change the counted work; the test sets the ones it needs.
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RIPR_") {
            command.env_remove(&key);
        }
    }
    let mut child = command
        .args(["mcp", "--stdio", "--root"])
        .arg(root)
        .env(TRACE_ENV, "1")
        .env("RAYON_NUM_THREADS", "1")
        // A cold cache inside the fresh repository: an inherited, warm
        // RIPR_CACHE_DIR would skip the work being counted.
        .env(CACHE_ENV, &cache_dir)
        // The built-in default limit is the one the subject is measured under.
        .env_remove(SEAM_LIMIT_ENV)
        // An inherited receipt token would change the line's prefix.
        .env_remove(TOKEN_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("MCP child exposed no stdin")?;
    let stdout = child.stdout.take().ok_or("MCP child exposed no stdout")?;
    let mut stderr_pipe = child.stderr.take().ok_or("MCP child exposed no stderr")?;
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stderr_pipe, &mut buffer);
        buffer
    });
    let (lines, inbox) = mpsc::channel();
    let stdout_reader = std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if lines.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let outcome = (|| -> TestResult<Value> {
        send(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0", "id": "init", "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "mcp-refresh-work-budget", "version": "1" }
                }
            }),
        )?;
        await_reply(&inbox, "init")?;
        send(
            &mut stdin,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )?;
        send(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0", "id": "refresh", "method": "tools/call",
                "params": { "name": "ripr_refresh", "arguments": { "source": "worktree" } }
            }),
        )?;
        await_reply(&inbox, "refresh")
    })();

    // Close stdin so the server exits and prints its end-of-run receipt.
    drop(stdin);
    let deadline = Instant::now() + EXIT_TIMEOUT;
    let exited = loop {
        if child.try_wait()?.is_some() {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = stdout_reader.join();
    let stderr = String::from_utf8_lossy(
        &stderr_reader
            .join()
            .map_err(|panic| format!("stderr reader panicked: {panic:?}"))?,
    )
    .into_owned();
    let reply = outcome.map_err(|error| format!("{error}; stderr: {stderr}"))?;
    if !exited {
        return Err(format!("ripr mcp did not exit after stdin closed; stderr: {stderr}").into());
    }
    let result = reply
        .pointer("/result")
        .ok_or_else(|| format!("refresh reply has no result: {reply}"))?;
    if result.pointer("/isError").and_then(Value::as_bool) == Some(true) {
        return Err(format!("ripr_refresh failed: {reply}").into());
    }
    let refresh = result
        .pointer("/structuredContent")
        .cloned()
        .ok_or_else(|| format!("refresh reply has no structuredContent: {reply}"))?;
    Ok(Served { refresh, stderr })
}

fn await_reply(inbox: &mpsc::Receiver<String>, id: &str) -> TestResult<Value> {
    let deadline = Instant::now() + REPLY_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let line = inbox
            .recv_timeout(remaining)
            .map_err(|error| format!("waiting for MCP reply {id:?}: {error}"))?;
        let value: Value = serde_json::from_str(&line)?;
        if value.get("id").and_then(Value::as_str) == Some(id) {
            return Ok(value);
        }
    }
}

/// The counts this guard reads from one `ripr_work_counts` line.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    evaluated: u64,
    compact_evaluated: u64,
    cuts_lifted: u64,
    seam_total: u64,
}

/// [`Counts`] from the single `ripr_work_counts` line on `stderr`. A missing,
/// repeated or malformed line is an error: a count that was not reported is
/// never read as zero. Other fields are ignored.
fn counts_from_stderr(stderr: &str) -> Result<Counts, String> {
    let mut lines = stderr
        .lines()
        .filter_map(|line| line.strip_prefix(LINE_PREFIX));
    let body = lines
        .next()
        .ok_or_else(|| "no ripr_work_counts line on stderr".to_string())?;
    if lines.next().is_some() {
        return Err("more than one ripr_work_counts line on stderr".to_string());
    }
    let row: Value = serde_json::from_str(body)
        .map_err(|error| format!("work-count line is not JSON: {error}: {body}"))?;
    let read = |field: &str| {
        row[field]
            .as_u64()
            .ok_or_else(|| format!("work-count line has no unsigned `{field}`: {body}"))
    };
    Ok(Counts {
        evaluated: read(FIELD)?,
        compact_evaluated: read(COMPACT_FIELD)?,
        cuts_lifted: read("repo_seam_cuts_lifted")?,
        seam_total: read("repo_seam_total_max")?,
    })
}

/// The subject's premise, from the producer (#23758): the seam limit was
/// judged on the seams the edit can bind, not on the repository. The
/// repository holds more seams than the default limit (`BULK_FUNCTIONS`), so a
/// limit fact judged on the repository again would report a total over that
/// limit, and one that lifted a cut would report it. A walk that counts the
/// repository without recording a limit fact is outside this check.
fn subject_in_band(counts: &Counts) -> Result<(), String> {
    if counts.cuts_lifted != 0 || counts.seam_total == 0 || counts.seam_total > BOUNDS.1 {
        return Err(format!(
            "the seam limit was not judged on the edit's own seams ({} lifted cuts, a total of \
             {} seams); the refresh counted the repository or judged no limit at all",
            counts.cuts_lifted, counts.seam_total
        ));
    }
    Ok(())
}

/// The verdict for one run. The only place the bounds are applied. The floor
/// reads the full evidence pass, which a diff-scoped refresh runs for the
/// edit; the ceiling reads both evidence paths, so a repo-wide pass through
/// the compact (badge/count) path breaks the budget as well.
fn judge(counts: &Counts, (floor, ceiling): (u64, u64)) -> Result<(), String> {
    let evaluated = counts.evaluated;
    let total = evaluated.saturating_add(counts.compact_evaluated);
    if evaluated < floor {
        return Err(format!(
            "{FIELD} is {evaluated}, below its {floor} floor; the counter is not counting this \
             run or the refresh stopped analyzing the edit"
        ));
    }
    if total > ceiling {
        return Err(format!(
            "{FIELD} + {COMPACT_FIELD} grew to {total} ({evaluated} + {}), over its {ceiling} \
             budget; a refresh after one edit must not classify the repository's seams again",
            counts.compact_evaluated
        ));
    }
    Ok(())
}

#[test]
fn refresh_after_one_edit_stays_inside_its_evidence_budget() -> TestResult {
    let (root, _cleanup) = edited_repo()?;
    let served = serve_refresh(&root)?;
    // The subject's premise: the edit produced findings to analyze.
    let findings = served.refresh["snapshot"]["finding_count"].as_u64();
    assert!(
        findings.is_some_and(|count| count > 0),
        "refresh found nothing to analyze: {}",
        served.refresh
    );
    let counts = counts_from_stderr(&served.stderr)?;
    eprintln!("mcp-refresh-work-budget: {counts:?}");
    // The budget first: a repo-wide pass is the regression this names.
    judge(&counts, BOUNDS)?;
    subject_in_band(&counts)?;
    Ok(())
}

#[test]
fn band_premise_refuses_a_repository_count_or_a_lifted_cut() {
    let counts = |cuts_lifted, seam_total| Counts {
        evaluated: 6,
        compact_evaluated: 0,
        cuts_lifted,
        seam_total,
    };
    assert_eq!(subject_in_band(&counts(0, 6)), Ok(()));
    assert_eq!(subject_in_band(&counts(0, BOUNDS.1)), Ok(()));
    for (lifted, total) in [(0, 10_406), (1, 6), (0, BOUNDS.1 + 1), (0, 0)] {
        assert!(
            subject_in_band(&counts(lifted, total)).is_err(),
            "{lifted} lifted, {total} seams read as in band"
        );
    }
}

#[test]
fn work_count_reader_refuses_a_missing_repeated_or_malformed_line() -> TestResult {
    let line = |body: &str| format!("{LINE_PREFIX}{body}\n");
    let full = "{\"schema_version\":\"0.2\",\"rust_file_parses\":2,\"evidence_seams_evaluated\":7,\
\"compact_evidence_seams_evaluated\":2,\"repo_seam_cuts_lifted\":1,\"repo_seam_total_max\":10406}";
    let stderr = format!(
        "ripr progress\n{}ripr_resource_cost_receipt {{}}\n",
        line(full)
    );
    assert_eq!(
        counts_from_stderr(&stderr)?,
        Counts {
            evaluated: 7,
            compact_evaluated: 2,
            cuts_lifted: 1,
            seam_total: 10_406
        }
    );
    let refusals = [
        ("no trace here\n".to_string(), "no ripr_work_counts line"),
        (format!("{}{}", line(full), line(full)), "more than one"),
        (line("{"), "not JSON"),
        (line("{\"rust_file_parses\":1}"), "no unsigned"),
        (line("{\"evidence_seams_evaluated\":-1}"), "no unsigned"),
        (
            line("{\"evidence_seams_evaluated\":6,\"repo_seam_cuts_lifted\":1}"),
            "no unsigned `compact_evidence_seams_evaluated`",
        ),
        (
            line(
                "{\"evidence_seams_evaluated\":6,\"compact_evidence_seams_evaluated\":0,\
\"repo_seam_total_max\":9}",
            ),
            "no unsigned `repo_seam_cuts_lifted`",
        ),
    ];
    for (stderr, expected) in refusals {
        match counts_from_stderr(&stderr) {
            Ok(counts) => return Err(format!("{stderr:?} read as {counts:?}").into()),
            Err(reason) => assert!(reason.contains(expected), "{reason}"),
        }
    }
    Ok(())
}

#[test]
fn work_judge_fails_below_the_floor_and_over_the_ceiling() -> TestResult {
    let (floor, ceiling) = BOUNDS;
    let counts = |evaluated, compact_evaluated| Counts {
        evaluated,
        compact_evaluated,
        cuts_lifted: 0,
        seam_total: 6,
    };
    assert_eq!(judge(&counts(floor, 0), BOUNDS), Ok(()));
    assert_eq!(judge(&counts(ceiling, 0), BOUNDS), Ok(()));
    assert_eq!(judge(&counts(floor, ceiling - floor), BOUNDS), Ok(()));
    let failures = [
        (0, 0, "below its"),
        (floor - 1, 0, "below its"),
        (floor - 1, ceiling, "below its"),
        (ceiling + 1, 0, "over its"),
        (DEFAULT_SEAM_LIMIT.max(ceiling + 1), 0, "over its"),
        // A repo-wide pass through the compact path alone.
        (floor, DEFAULT_SEAM_LIMIT, "over its"),
        (floor, ceiling - floor + 1, "over its"),
    ];
    for (evaluated, compact, expected) in failures {
        match judge(&counts(evaluated, compact), BOUNDS) {
            Ok(()) => {
                return Err(
                    format!("{evaluated} + {compact} passed, expected `{expected}`").into(),
                );
            }
            Err(reason) => assert!(reason.contains(expected), "{evaluated}: {reason}"),
        }
    }
    Ok(())
}
