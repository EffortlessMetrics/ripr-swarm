//! `ripr gate evaluate` and `ripr gate check` refuse a repeated input flag
//! with a different value instead of silently keeping the last one (#21621),
//! the rule `ripr check` follows (#17579). An identical repeat is absorbed.
//! A second `--exception-policy` used to replace the first, which turned a
//! final ledger's enforcement off. `--mode` keeps the last-wins override.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(label: &str) -> Result<Scratch, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-gate-repeat-{label}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(Scratch(dir))
}

fn gate(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        .arg("gate")
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr gate {args:?}: {error}"))
}

/// Asserts a conflicting repeat of `flag` is the usage refusal naming both.
fn refused(dir: &Path, command: &str, prefix: &[&str], flag: &str) -> Option<String> {
    let mut args = vec![command];
    args.extend_from_slice(prefix);
    args.extend_from_slice(&[flag, "first.value", flag, "second.value"]);
    let output = match gate(dir, &args) {
        Ok(output) => output,
        Err(error) => return Some(error),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!(
        "ripr: gate {command} takes {flag} once (got 'first.value' and 'second.value'); pass one of them"
    );
    (output.status.code() != Some(2) || stderr.trim_end() != expected).then(|| {
        format!(
            "gate {command} {flag}: expected exit 2 and `{expected}`, got {:?}:\n{stderr}",
            output.status.code()
        )
    })
}

fn joined(failures: Vec<String>) -> Result<(), String> {
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n---\n"))
    }
}

#[test]
fn gate_evaluate_refuses_a_conflicting_repeat_of_each_input_flag() -> Result<(), String> {
    let dir = scratch("evaluate")?;
    let failures = [
        "--pr-guidance",
        "--gap-ledger",
        "--repo-exposure",
        "--sarif-policy",
        "--labels-json",
        "--agent-verify",
        "--agent-receipt",
        "--recommendation-calibration",
        "--mutation-calibration",
        "--baseline",
        "--exception-policy",
        "--acknowledgements",
        "--out",
        "--out-md",
    ]
    .into_iter()
    .filter_map(|flag| refused(&dir.0, "evaluate", &[], flag))
    .collect();
    joined(failures)
}

#[test]
fn gate_check_refuses_a_conflicting_repeat_of_each_input_flag() -> Result<(), String> {
    let dir = scratch("check")?;
    let mut failures: Vec<String> = [
        "--head",
        "--guidance-out",
        "--suppression-policy",
        "--labels-json",
        "--baseline",
        "--exception-policy",
        "--acknowledgements",
        "--out",
        "--out-md",
    ]
    .into_iter()
    .filter_map(|flag| refused(&dir.0, "check", &["--base", "main"], flag))
    .collect();
    failures.extend(refused(&dir.0, "check", &[], "--base"));
    joined(failures)
}

/// The issue's case: a final exception ledger blocks, and naming a second
/// ledger after it no longer switches that off. The same file twice is fine.
#[test]
fn a_second_exception_policy_does_not_replace_a_final_ledger() -> Result<(), String> {
    let dir = scratch("exception")?;
    let write = |name: &str, text: &str| {
        std::fs::write(dir.0.join(name), text).map_err(|error| format!("write {name}: {error}"))
    };
    write(
        "g.json",
        r#"{"schema_version":"0.1","tool":"ripr","status":"advisory","summary":{"unchanged_tests":true},"comments":[],"summary_only":[],"suppressed":[]}"#,
    )?;
    write(
        "final.toml",
        "schema_version = 1\npolicy = \"quality-gate-exceptions\"\nstatus = \"final\"\n\n[[exception]]\nid = \"a\"\nkind = \"k\"\nscope = \"s\"\nowner = \"o\"\nreason = \"r\"\nfinal_target = \"f\"\nevidence = \"e\"\nremoval_criteria = \"c\"\ncreated = \"2026-01-01\"\nreview_after = \"2099-01-01\"\nexpires = \"2099-01-01\"\n",
    )?;
    write(
        "empty.toml",
        "schema_version = 1\npolicy = \"quality-gate-exceptions\"\n",
    )?;
    let base = ["evaluate", "--pr-guidance", "g.json", "--out", "d.json"];
    let run = |policies: &[&str]| {
        let mut args = base.to_vec();
        for policy in policies {
            args.extend_from_slice(&["--exception-policy", policy]);
        }
        gate(&dir.0, &args)
    };
    let describe = |label: &str, output: &Output| {
        format!(
            "{label} exited {:?}:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        )
    };

    let control = run(&["final.toml"])?;
    if control.status.code() != Some(3) {
        return Err(describe("control: the final ledger alone", &control));
    }
    let same = run(&["final.toml", "final.toml"])?;
    if same.status.code() != Some(3) {
        return Err(describe("the same ledger twice", &same));
    }
    std::fs::remove_file(dir.0.join("d.json"))
        .map_err(|error| format!("remove d.json: {error}"))?;
    let replaced = run(&["final.toml", "empty.toml"])?;
    let stderr = String::from_utf8_lossy(&replaced.stderr);
    if replaced.status.code() != Some(2)
        || !stderr.contains("takes --exception-policy once (got 'final.toml' and 'empty.toml')")
    {
        return Err(describe("a second, different ledger", &replaced));
    }
    if dir.0.join("d.json").exists() {
        return Err("the refused run wrote a decision".to_string());
    }
    Ok(())
}

/// `--mode` is a tuning flag: the last one wins, as in `ripr check`.
#[test]
fn a_repeated_mode_keeps_the_last_value() -> Result<(), String> {
    let dir = scratch("mode")?;
    std::fs::write(
        dir.0.join("g.json"),
        r#"{"schema_version":"0.1","tool":"ripr","status":"advisory","summary":{"unchanged_tests":true},"comments":[],"summary_only":[],"suppressed":[]}"#,
    )
    .map_err(|error| format!("write g.json: {error}"))?;
    let output = gate(
        &dir.0,
        &[
            "evaluate",
            "--pr-guidance",
            "g.json",
            "--mode",
            "calibrated-gate",
            "--mode",
            "visible-only",
            "--out",
            "d.json",
        ],
    )?;
    let decision = std::fs::read_to_string(dir.0.join("d.json")).unwrap_or_default();
    if output.status.code() != Some(0) || !decision.contains("\"visible-only\"") {
        return Err(format!(
            "repeated --mode exited {:?}:\n{}\n{decision}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}
