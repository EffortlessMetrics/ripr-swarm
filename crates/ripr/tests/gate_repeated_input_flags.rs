//! `ripr gate evaluate` and `ripr gate check` refuse a repeated input flag
//! with a different value instead of silently keeping the last one (#21621),
//! the rule `ripr check` follows (#17579). An identical repeat is absorbed.
//! A second `--exception-policy` used to replace the first, which turned a
//! final ledger's enforcement off. `--mode` keeps the last-wins override.
//! `review-comments` and `baseline create`, `diff` and `update` follow the
//! same rule (#21654).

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

fn ripr(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn gate(dir: &Path, args: &[&str]) -> Result<Output, String> {
    let mut all = vec!["gate"];
    all.extend_from_slice(args);
    ripr(dir, &all)
}

/// Asserts a conflicting repeat of `flag` is the usage refusal naming both.
fn refused(dir: &Path, command: &str, prefix: &[&str], flag: &str) -> Option<String> {
    refused_by(dir, &format!("gate {command}"), prefix, flag)
}

/// [`refused`] for any command, named by its words (`baseline diff`).
fn refused_by(dir: &Path, command: &str, prefix: &[&str], flag: &str) -> Option<String> {
    let mut args: Vec<&str> = command.split(' ').collect();
    args.extend_from_slice(prefix);
    args.extend_from_slice(&[flag, "first.value", flag, "second.value"]);
    let output = match ripr(dir, &args) {
        Ok(output) => output,
        Err(error) => return Some(error),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!(
        "ripr: {command} takes {flag} once (got 'first.value' and 'second.value'); pass one of them"
    );
    (output.status.code() != Some(2) || stderr.trim_end() != expected).then(|| {
        format!(
            "{command} {flag}: expected exit 2 and `{expected}`, got {:?}:\n{stderr}",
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

/// #21654: `review-comments --base nosuch --base main` analyzed `main..HEAD`
/// and a second `--out` moved the guidance with no word about the first.
#[test]
fn review_comments_refuses_a_conflicting_repeat_of_each_input_flag() -> Result<(), String> {
    let dir = scratch("review")?;
    let failures = [
        "--base",
        "--head",
        "--gap-ledger",
        "--check-output",
        "--suppression-policy",
        "--out",
    ]
    .into_iter()
    .filter_map(|flag| refused_by(&dir.0, "review-comments", &[], flag))
    .collect();
    joined(failures)
}

/// #21654: a second `--baseline` or `--current` chose the file compared.
#[test]
fn baseline_commands_refuse_a_conflicting_repeat_of_each_path_flag() -> Result<(), String> {
    let dir = scratch("baseline")?;
    let cases: [(&str, &[&str]); 3] = [
        (
            "baseline diff",
            &["--baseline", "--current", "--out", "--out-md"],
        ),
        ("baseline update", &["--baseline", "--current", "--out"]),
        ("baseline create", &["--out"]),
    ];
    let failures = cases
        .into_iter()
        .flat_map(|(command, flags)| {
            flags
                .iter()
                .filter_map(|flag| refused_by(&dir.0, command, &[], flag))
                .collect::<Vec<_>>()
        })
        .collect();
    joined(failures)
}

/// The refusal comes before any read or write, and the same path twice runs
/// exactly as the path once does. `baseline diff` writes its report even
/// when an input is unreadable (#15254), so a written report shows a run
/// that got past argument parsing.
#[test]
fn a_second_baseline_is_refused_and_the_same_baseline_twice_is_one_baseline() -> Result<(), String>
{
    let dir = scratch("baseline-diff")?;
    let out = dir.0.join("delta.json");
    let out_md = dir.0.join("delta.md");
    let out_arg = out.to_string_lossy().into_owned();
    let md_arg = out_md.to_string_lossy().into_owned();
    let run = |baselines: &[&str], repeat: usize| {
        let mut args = vec!["baseline", "diff"];
        for baseline in baselines {
            args.extend_from_slice(&["--baseline", baseline]);
        }
        for _ in 0..repeat {
            args.extend_from_slice(&["--current", "c.json", "--out", &out_arg]);
            args.extend_from_slice(&["--out-md", &md_arg]);
        }
        ripr(&dir.0, &args)
    };
    let remove_report =
        || std::fs::remove_file(&out).map_err(|error| format!("remove {}: {error}", out.display()));

    let once = run(&["a.json"], 1)?;
    if !out.exists() {
        return Err(format!(
            "control: one baseline wrote no report, exit {:?}:\n{}",
            once.status.code(),
            String::from_utf8_lossy(&once.stderr)
        ));
    }
    remove_report()?;
    let twice = run(&["a.json", "a.json"], 2)?;
    if once.status.code() != twice.status.code() || once.stderr != twice.stderr || !out.exists() {
        return Err(format!(
            "an identical repeat changed the run: {:?} then {:?}:\n{}\n---\n{}",
            once.status.code(),
            twice.status.code(),
            String::from_utf8_lossy(&once.stderr),
            String::from_utf8_lossy(&twice.stderr)
        ));
    }
    remove_report()?;
    let different = run(&["a.json", "b.json"], 1)?;
    let stderr = String::from_utf8_lossy(&different.stderr);
    if different.status.code() != Some(2)
        || !stderr.contains("baseline diff takes --baseline once (got 'a.json' and 'b.json')")
    {
        return Err(format!(
            "a second, different baseline exited {:?}:\n{stderr}",
            different.status.code()
        ));
    }
    if out.exists() {
        return Err("a refused baseline diff wrote its report".to_string());
    }
    Ok(())
}
