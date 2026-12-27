//! #16329: every `receipt_command` a Rust-route gap ledger prints writes a
//! document `ripr receipt check --ledger <that ledger>` accepts for that
//! ledger row.
//!
//! The Rust route used to print the agent packet's `ripr agent receipt ...`,
//! which writes the workflow document (no `kind`) that the canonical checker
//! refuses. This test builds a real Rust fixture repository with a gap,
//! derives the ledger the way `ripr reports gap-ledger --repo-exposure` does,
//! replays each printed command as argv (no shell), and checks the written
//! receipt against the ledger by `canonical_gap_id`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture_file(relative: &str) -> Result<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/boundary_gap/input")
        .join(relative);
    std::fs::read_to_string(&path).map_err(|error| format!("read {}: {error}", path.display()))
}

/// Temp git repo whose HEAD changes the boundary-gap predicate.
fn build_repo() -> Result<Fixture, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-receipt-ledger-round-trip-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    let fixture = Fixture(root.clone());
    for relative in ["Cargo.toml", "src/lib.rs", "tests/pricing.rs"] {
        std::fs::write(root.join(relative), fixture_file(relative)?)
            .map_err(|error| error.to_string())?;
    }
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    let commit = |message: &str| {
        fixture_git_ok(
            &root,
            &[
                "-c",
                "user.name=RIPR test",
                "-c",
                "user.email=ripr@example.invalid",
                "commit",
                "-m",
                message,
            ],
        )
    };
    fixture_git_ok(&root, &["init"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    commit("fixture")?;
    let source = root.join("src/lib.rs");
    let old = std::fs::read_to_string(&source).map_err(|error| error.to_string())?;
    let changed = old.replace(
        "amount >= discount_threshold",
        "amount > discount_threshold",
    );
    if changed == old {
        return Err("fixture change did not alter its predicate".to_string());
    }
    std::fs::write(&source, changed).map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    commit("change the boundary predicate")?;
    Ok(fixture)
}

fn run(root: &Path, program: &str, args: &[&str]) -> Result<Output, String> {
    Command::new(program)
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn {program} {args:?}: {error}"))
}

fn run_ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    run(root, env!("CARGO_BIN_EXE_ripr"), args)
}

fn diagnose(label: &str, output: &Output) -> String {
    format!(
        "{label} exited {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Split a printed command into argv. Accepts only bare words and
/// single-quoted words, the one quoting form `receipt_write_command` emits;
/// anything a shell would interpret (chains, redirects, expansions outside
/// quotes) is refused so the replay stays a faithful argv replay.
fn argv_of(command: &str) -> Result<Vec<String>, String> {
    let mut argv = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quoted = false;
    for ch in command.chars() {
        match (quoted, ch) {
            (true, '\'') => quoted = false,
            (true, _) => word.push(ch),
            (false, '\'') => {
                quoted = true;
                in_word = true;
            }
            (false, ' ') => {
                if in_word {
                    argv.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (false, ';' | '&' | '|' | '<' | '>' | '$' | '`' | '(' | ')' | '\\' | '"') => {
                return Err(format!("`{ch}` is shell syntax in `{command}`"));
            }
            (false, _) => {
                word.push(ch);
                in_word = true;
            }
        }
    }
    if quoted {
        return Err(format!("unterminated quote in `{command}`"));
    }
    if in_word {
        argv.push(word);
    }
    Ok(argv)
}

#[test]
fn rust_ledger_receipt_command_writes_a_receipt_the_ledger_check_accepts() -> Result<(), String> {
    let fixture = build_repo()?;
    let root = fixture.0.as_path();

    let output = run_ripr(
        root,
        &["check", "--root", ".", "--format", "repo-exposure-json"],
    )?;
    if !output.status.success() {
        return Err(diagnose("check --format repo-exposure-json", &output));
    }
    let exposure_text = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    std::fs::write(root.join("exposure.json"), exposure_text).map_err(|e| e.to_string())?;

    let ledger_run = run_ripr(
        root,
        &[
            "reports",
            "gap-ledger",
            "--root",
            ".",
            "--repo-exposure",
            "exposure.json",
            "--out",
            "ledger.json",
            "--out-md",
            "ledger.md",
        ],
    )?;
    if !ledger_run.status.success() {
        return Err(diagnose("reports gap-ledger", &ledger_run));
    }
    let ledger: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("ledger.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let records = ledger["records"]
        .as_array()
        .ok_or_else(|| format!("ledger has no records array: {ledger}"))?;

    let mut replayed = 0;
    for record in records {
        let Some(command) = record["receipt_command"].as_str() else {
            continue;
        };
        assert_eq!(record["language"], "rust", "{record}");
        let gap = record["canonical_gap_id"]
            .as_str()
            .ok_or_else(|| format!("record has no canonical_gap_id: {record}"))?;
        assert!(
            command.starts_with("ripr receipt write --gap "),
            "a ledger receipt_command must name the canonical writer: {command}"
        );
        assert!(!command.contains("--out"), "{command}");
        let argv = argv_of(command)?;
        assert_eq!(argv[0], "ripr", "{command}");
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        // The typed route names the same command as the printed string, and
        // declares the cwd-relative receipt path the command writes.
        let specs = record["command_specs"]["receipt"]
            .as_array()
            .ok_or_else(|| format!("record has no typed receipt route: {record}"))?;
        assert_eq!(specs.len(), 1, "{record}");
        let spec = &specs[0];
        assert_eq!(spec["command_id"], "ripr:receipt:write", "{spec}");
        assert_eq!(spec["role"], "receipt", "{spec}");
        assert_eq!(spec["program"], "ripr", "{spec}");
        assert_eq!(spec["human_display"], command, "{spec}");
        let typed_args: Vec<&str> = spec["args"]
            .as_array()
            .ok_or_else(|| format!("typed receipt route has no args: {spec}"))?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(typed_args, args, "{spec}");
        let expected_write = spec["expected_writes"][0]
            .as_str()
            .ok_or_else(|| format!("typed receipt route declares no write: {spec}"))?;
        let write = run_ripr(root, &typed_args)?;
        if !write.status.success() {
            return Err(diagnose(command, &write));
        }
        assert!(
            root.join(expected_write).is_file(),
            "the typed route's declared write `{expected_write}` must exist after replay"
        );
        let check = run_ripr(
            root,
            &["receipt", "check", "--ledger", "ledger.json", "--gap", gap],
        )?;
        if !check.status.success() {
            return Err(diagnose("receipt check --ledger", &check));
        }
        let stdout = String::from_utf8_lossy(&check.stdout);
        assert!(stdout.contains("receipt_ok"), "{stdout}");
        replayed += 1;
    }
    assert!(
        replayed >= 1,
        "the fixture must produce a repairable Rust row with a receipt_command: {ledger}"
    );
    Ok(())
}
