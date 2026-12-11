//! #18584: one MCP refresh after one edit must not evaluate test-grip
//! evidence for every seam in the repository.
//!
//! The shape this guards is the #1887 one: a refresh that reran the evidence
//! pass over every seam in the repository cost 168-197 s per edit on tokio.
//! The work-count receipt the MCP process prints at exit carries both the
//! number of seams whose evidence was evaluated and the repository's own seam
//! total, so the bound is checked against the repository the run really saw
//! rather than against an assumed one.
//!
//! The fixture repository sits inside the widening band on purpose: more
//! seams than the built-in default cut, at most the repair ceiling. The band
//! premise is read from the receipt's own repo-seam fact, so the test proves
//! it is in the band instead of assuming it. The edited file holds one seam
//! and the repository's other seams live in files the change does not touch,
//! so a repository-wide pass is three orders of magnitude away from the
//! scoped one.

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The built-in default seam cut: a repository above it has its cut lifted
/// when every file was admitted, up to the repair ceiling.
const DEFAULT_SEAM_LIMIT: usize = 10_000;
/// The largest repository the widening rule covers.
const REPAIR_SEAM_CEILING: usize = 2 * DEFAULT_SEAM_LIMIT;
/// Filler files whose seams the change does not touch.
const FILLER_FILES: usize = 10;
/// Seams per filler file.
const SEAMS_PER_FILLER: usize = 1_005;
/// The evidence work one edit may cause. The floor is the changed file's own
/// seam; the ceiling leaves room for a small file's neighbours without
/// admitting a repository-wide pass.
const EVIDENCE_FLOOR: u64 = 1;
const EVIDENCE_CEILING: u64 = 16;

/// The receipt line the MCP process prints at exit.
const RECEIPT_PREFIX: &str = "ripr_work_counts ";

/// The file the change edits: one seam, and no callers.
const CHANGED_FILE: &str = "src/changed.rs";

/// Negative-control knob: with it set, the fixture's change touches every
/// file, so the scoped pass covers the whole repository and the ceiling must
/// fire. The default run leaves it unset and must stay green. The knob only
/// makes the guard stricter, never laxer: with it unset the change touches
/// one file, and with it set every file is in the change.
const EDIT_ALL_ENV: &str = "RIPR_TEST_MCP_REFRESH_EDIT_ALL";

fn fixture_root() -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-refresh-work-counts-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join(CHANGED_FILE),
        "pub fn edited(a: i32) -> i32 {\n    a + 0\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let mut lib = String::from("pub mod changed;\n");
    for file in 0..FILLER_FILES {
        let mut body = String::new();
        for index in 0..SEAMS_PER_FILLER {
            let seam = file * SEAMS_PER_FILLER + index;
            body.push_str(&format!(
                "pub fn seam_{seam}(a: i32) -> i32 {{\n    a + {seam}\n}}\n\n"
            ));
        }
        std::fs::write(root.join("src").join(format!("filler_{file}.rs")), body)
            .map_err(|error| error.to_string())?;
        lib.push_str(&format!("pub mod filler_{file};\n"));
    }
    std::fs::write(root.join("src").join("lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp-refresh-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
    )
    .map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    Ok(root)
}

/// One unstaged edit to a tracked file: the change the refresh reads. The
/// edited constant changes the function's result, so the change is a real
/// behavior change and not a no-impact diff. With [`EDIT_ALL_ENV`] set, every
/// file is edited too: that is the negative control, where the change covers
/// the whole repository.
fn edit_one_seam(root: &Path) -> Result<(), String> {
    let path = root.join(CHANGED_FILE);
    let body = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let edited = body.replace("a + 0\n", "a + 1\n");
    if edited == body {
        return Err("the fixture's edited seam was not found".to_string());
    }
    std::fs::write(&path, edited).map_err(|error| error.to_string())?;
    if std::env::var(EDIT_ALL_ENV).ok().as_deref() == Some("1") {
        // One changed constant per filler file: a behavior change, so the
        // change covers the whole repository and the scoped pass cannot
        // narrow itself to the edited file.
        for file in 0..FILLER_FILES {
            let filler = root.join("src").join(format!("filler_{file}.rs"));
            let text = std::fs::read_to_string(&filler).map_err(|error| error.to_string())?;
            let seam = file * SEAMS_PER_FILLER;
            let edited_text =
                text.replacen(&format!("a + {seam}\n"), &format!("a + {seam} + 1\n"), 1);
            if edited_text == text {
                return Err(format!("the filler {file}'s first seam was not found"));
            }
            std::fs::write(&filler, edited_text).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// Drive `ripr mcp --stdio` through one refresh and return the work-count
/// receipt it printed at exit.
fn refresh_receipt(root: &Path) -> Result<serde_json::Value, String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["mcp", "--stdio", "--root"])
        .arg(root)
        .env("RIPR_REPO_EXPOSURE_LATENCY_TRACE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr mcp: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("the server has no stdin")?;
    let stdout = child.stdout.take().ok_or("the server has no stdout")?;
    let stderr = child.stderr.take().ok_or("the server has no stderr")?;
    // Both streams are drained on their own threads: the trace lines and the
    // refresh answer must never wait on a full pipe.
    let stdout_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            text.push_str(&line);
            line.clear();
        }
        text
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            text.push_str(&line);
            line.clear();
        }
        text
    });
    let frames = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"work-counts-fixture","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ripr_refresh","arguments":{}}}"#,
    ];
    for frame in frames {
        writeln!(stdin, "{frame}").map_err(|error| format!("write a frame: {error}"))?;
    }
    stdin
        .flush()
        .map_err(|error| format!("flush the frames: {error}"))?;
    drop(stdin);
    let status = child
        .wait()
        .map_err(|error| format!("wait for the server: {error}"))?;
    let stdout_text = stdout_reader
        .join()
        .map_err(|_panic| "the stdout reader panicked".to_string())?;
    let stderr_text = stderr_reader
        .join()
        .map_err(|_panic| "the stderr reader panicked".to_string())?;
    if !status.success() {
        return Err(format!(
            "the server exited with {status}: {}",
            stderr_text.lines().last().unwrap_or_default()
        ));
    }
    if !stdout_text.contains("\"id\":2") {
        return Err(format!("the refresh answered nothing: {stdout_text}"));
    }
    let line = stderr_text
        .lines()
        .find(|line| line.starts_with(RECEIPT_PREFIX))
        .ok_or_else(|| {
            format!(
                "the server printed no work-count receipt: {}",
                stderr_text.lines().last().unwrap_or_default()
            )
        })?;
    serde_json::from_str(&line[RECEIPT_PREFIX.len()..])
        .map_err(|error| format!("the receipt is not JSON: {error}"))
}

#[test]
fn an_mcp_refresh_after_one_edit_evaluates_evidence_for_the_change_not_the_repository()
-> Result<(), String> {
    let root = fixture_root()?;
    edit_one_seam(&root)?;
    let outcome = refresh_receipt(&root);
    let _ = std::fs::remove_dir_all(&root);
    let receipt = outcome?;

    // The band premise comes from the producer: the repository the run saw
    // holds more seams than the default cut and at most the repair ceiling.
    let total = receipt["repo_seams_total"]
        .as_u64()
        .ok_or_else(|| format!("the receipt carries no repo seam total: {receipt}"))?;
    assert!(
        total > DEFAULT_SEAM_LIMIT as u64 && total <= REPAIR_SEAM_CEILING as u64,
        "the fixture is not inside the widening band: {total} seams"
    );
    assert_eq!(
        receipt["repo_seam_default_cut_lifted"], true,
        "the default cut was not lifted for a band repository: {receipt}"
    );

    // One edit evaluates the change's own seams, never the repository's.
    let evaluated = receipt["evidence_seams_evaluated"]
        .as_u64()
        .ok_or_else(|| format!("the receipt carries no evidence count: {receipt}"))?;
    assert!(
        evaluated >= EVIDENCE_FLOOR,
        "the refresh evaluated no seam at all: {receipt}"
    );
    assert!(
        evaluated <= EVIDENCE_CEILING,
        "the refresh evaluated {evaluated} seams of {total}: {receipt}"
    );
    Ok(())
}
