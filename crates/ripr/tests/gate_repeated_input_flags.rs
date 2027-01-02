//! `ripr gate evaluate` and `ripr gate check` refuse a repeated input flag
//! with a different value instead of silently keeping the last one (#21621),
//! the rule `ripr check` follows (#17579). An identical repeat is absorbed.
//! A second `--exception-policy` used to replace the first, which turned a
//! final ledger's enforcement off. `--mode` keeps the last-wins override.
//! `review-comments` and `baseline create`, `diff` and `update` follow the
//! same rule (#21654), and so does every other command's single-value flag
//! (#23746): the tables at the end of this file list them, and a catalog
//! check fails when a new value flag is in neither table.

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

/// #23746: the single-value flags of every other command. Each parser runs
/// the shared `refuse_conflicting_repeats` pre-pass with exactly these flags,
/// so a repeat with a different value is the usage refusal naming both.
const ONCE_FLAGS: &[(&str, &[&str])] = &[
    ("diff", &["--base", "--head"]),
    (
        "explain",
        &[
            "--base",
            "--diff",
            "--from",
            "--perl-facts",
            "--suppression-policy",
        ],
    ),
    (
        "context",
        &[
            "--base",
            "--diff",
            "--from",
            "--perl-facts",
            "--suppression-policy",
        ],
    ),
    ("pilot", &["--base", "--out"]),
    (
        "calibrate cargo-mutants",
        &["--mutants-json", "--repo-exposure-json", "--out"],
    ),
    ("outcome", &["--before", "--after", "--out"]),
    (
        "evidence-health",
        &["--out", "--out-md", "--mutation-calibration"],
    ),
    (
        "zero status",
        &[
            "--baseline",
            "--delta",
            "--gap-ledger",
            "--gate",
            "--pr-guidance",
            "--recommendation-calibration",
            "--out",
            "--out-md",
        ],
    ),
    (
        "coverage-grip frontier",
        &[
            "--coverage",
            "--ledger",
            "--baseline-delta",
            "--zero-status",
            "--out",
            "--out-md",
        ],
    ),
    (
        "policy readiness",
        &[
            "--gate-decision",
            "--baseline-delta",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--waiver-aging",
            "--suppression-health",
            "--repo-config",
            "--previous-readiness",
            "--out",
            "--out-md",
        ],
    ),
    (
        "policy operations",
        &[
            "--policy-readiness",
            "--waiver-aging",
            "--suppression-health",
            "--baseline-delta",
            "--gate-decision",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--preview-boundary",
            "--out",
            "--out-md",
        ],
    ),
    (
        "policy history",
        &[
            "--current",
            "--history",
            "--commit",
            "--pr-number",
            "--out",
            "--out-md",
            "--out-jsonl",
        ],
    ),
    (
        "policy promote",
        &["--operations", "--history", "--out", "--out-md", "--to"],
    ),
    (
        "policy preview-promote",
        &["--language", "--class", "--evidence", "--out", "--out-md"],
    ),
    (
        "policy waiver-aging",
        &["--ledger", "--history", "--out", "--out-md"],
    ),
    (
        "policy suppression-health",
        &["--manifest", "--out", "--out-md"],
    ),
    (
        "reports index",
        &[
            "--reports-dir",
            "--review-dir",
            "--receipts-dir",
            "--workflow-dir",
            "--agent-dir",
            "--pilot-dir",
            "--ci-dir",
            "--out",
            "--out-md",
        ],
    ),
    (
        "reports gap-ledger",
        &[
            "--records",
            "--repo-exposure",
            "--check-output",
            "--out",
            "--out-md",
        ],
    ),
    (
        "reports ts-limitations",
        &["--check-output", "--out", "--out-md"],
    ),
    (
        "reports ts-false-actionable",
        &["--corpus", "--out", "--out-md"],
    ),
    ("reports ci-summary", &["--base-ref", "--gate-baseline"]),
    (
        "assistant-loop proof",
        &[
            "--pr-guidance",
            "--agent-packet",
            "--before",
            "--after",
            "--receipt",
            "--ledger",
            "--coverage-frontier",
            "--gate-decision",
            "--out",
            "--out-md",
        ],
    ),
    ("assistant-loop health", &["--out", "--out-md"]),
    (
        "first-action",
        &[
            "--pr-guidance",
            "--assistant-proof",
            "--gap-base",
            "--gap-ledger",
            "--ledger",
            "--baseline-delta",
            "--receipt",
            "--gate-decision",
            "--coverage-frontier",
            "--editor-context",
            "--out",
            "--out-md",
        ],
    ),
    (
        "first-pr",
        &[
            "--base",
            "--head",
            "--check-output",
            "--gap-ledger",
            "--first-action",
            "--review-comments",
            "--agent-packet",
            "--gate-decision",
            "--receipts-dir",
            "--output-dir",
        ],
    ),
    (
        "start-here",
        &[
            "--base",
            "--head",
            "--check-output",
            "--gap-ledger",
            "--first-action",
            "--review-comments",
            "--agent-packet",
            "--gate-decision",
            "--receipts-dir",
            "--output-dir",
        ],
    ),
    (
        "pr-ledger record",
        &[
            "--pr-number",
            "--base",
            "--head",
            "--gate",
            "--baseline-delta",
            "--zero-status",
            "--pr-guidance",
            "--gap-ledger",
            "--recommendation-calibration",
            "--agent-receipt",
            "--coverage",
            "--history",
            "--out",
            "--out-md",
            "--out-jsonl",
        ],
    ),
    (
        "pr-comments plan",
        &[
            "--pr-guidance",
            "--existing-comments",
            "--pull-request",
            "--event-name",
            "--head-repo",
            "--base-repo",
            "--out",
            "--out-md",
        ],
    ),
    ("pr-comments existing", &["--raw", "--out"]),
    (
        "pr-comments requests",
        &["--plan", "--output-dir", "--pull-request", "--head-sha"],
    ),
    (
        "pr-comments summary",
        &[
            "--pr-guidance",
            "--raw",
            "--output-dir",
            "--pull-request",
            "--head-sha",
            "--run-url",
        ],
    ),
    (
        "pr-review front-panel",
        &[
            "--pr-guidance",
            "--first-action",
            "--assistant-proof",
            "--assistant-health",
            "--ledger",
            "--baseline-delta",
            "--zero-status",
            "--gate-decision",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--coverage-frontier",
            "--receipt",
            "--out",
            "--out-md",
        ],
    ),
    ("pr-summary", &["--baseline"]),
    ("pr-evidence", &["--base", "--head"]),
    ("impacted-evidence", &["--pr-evidence"]),
    ("plus", &["--gap-ledger", "--repo-exposure-summary"]),
    ("annotations", &["--comments", "--out"]),
    (
        "receipt write",
        &[
            "--gap",
            "--packet",
            "--verify-command",
            "--status",
            "--current-head",
            "--out",
        ],
    ),
    ("receipt check", &["--gap", "--path", "--ledger"]),
    (
        "feedback record",
        &[
            "--snapshot",
            "--item",
            "--route-digest",
            "--attempt",
            "--receipt",
            "--actor",
            "--review",
            "--review-actor",
            "--reason",
            "--judgment",
            "--note",
            "--idempotency-key",
        ],
    ),
    ("feedback export", &["--route-quality", "--out"]),
    ("rerun", &["--gap-ledger", "--out", "--before"]),
    ("repair", &["--base"]),
    ("continue", &["--attempt"]),
    ("status", &["--attempt"]),
    ("swarm ingest", &["--result"]),
    ("swarm queue", &["--gap-ledger", "--language"]),
];

/// Alternate spellings `(command, alternate, canonical)`: the two count as
/// one flag, and the refusal names the canonical one.
const ONCE_FLAG_ALIASES: &[(&str, &str, &str)] = &[
    (
        "calibrate cargo-mutants",
        "--cargo-mutants-json",
        "--mutants-json",
    ),
    ("calibrate cargo-mutants", "--input", "--mutants-json"),
    (
        "calibrate cargo-mutants",
        "--static-json",
        "--repo-exposure-json",
    ),
    ("first-pr", "--out-dir", "--output-dir"),
    ("start-here", "--out-dir", "--output-dir"),
    ("pr-comments requests", "--out-dir", "--output-dir"),
    ("pr-comments summary", "--out-dir", "--output-dir"),
];

/// Value flags of the commands above that are not in [`ONCE_FLAGS`] on
/// purpose: tuning flags that keep the last-wins override, flags that
/// accumulate, and flags the command refuses by a rule of its own.
const NOT_ONCE_FLAGS: &[(&str, &[&str])] = &[
    ("assistant-loop health", &["--proof"]),
    ("calibrate cargo-mutants", &["--format"]),
    (
        "context",
        &[
            "--at",
            "--exclude",
            "--finding",
            "--format",
            "--max-related-tests",
            "--mode",
            "--path",
        ],
    ),
    ("diff", &["--format", "--mode"]),
    (
        "explain",
        &["--at", "--exclude", "--format", "--mode", "--path"],
    ),
    ("feedback record", &["--file", "--line"]),
    ("impacted-evidence", &["--label", "--labels"]),
    ("outcome", &["--format"]),
    (
        "pilot",
        &["--format", "--max-seams", "--mode", "--timeout-ms"],
    ),
    ("pr-comments plan", &["--max-inline-comments", "--mode"]),
    ("pr-ledger record", &["--label"]),
    ("reports ci-summary", &["--comment-mode", "--upload-sarif"]),
    ("rerun", &["--changed-test", "--gap"]),
    ("swarm ingest", &["--format"]),
    ("swarm queue", &["--format", "--top"]),
];

/// Commands this table does not cover, so the catalog check below skips
/// them: the `agent` family refuses every repeat, `check` (#17579), `gate`,
/// `review-comments` and `baseline` (#21621, #21654) have their own tests,
/// and the rest refuse repeats by a rule of their own, accumulate
/// (`reports ci-packet --step`, `init --agents`) or, for `doctor --profile`,
/// keep the last value. A new value flag on one of these
/// is not caught here.
const DECIDED_ELSEWHERE: &[&str] = &[
    "agent brief",
    "agent card",
    "agent packet",
    "agent receipt",
    "agent repair",
    "agent review-summary",
    "agent start",
    "agent status",
    "agent stub",
    "agent verify",
    "agent verify-execute",
    "baseline create",
    "baseline diff",
    "baseline update",
    "cache clear",
    "cache export",
    "cache status",
    "capabilities",
    "check",
    "config show",
    "config validate",
    "doctor",
    "gate",
    "gate check",
    "gate evaluate",
    "init",
    "mcp",
    "reports ci-packet",
    "reports kani",
    "review-comments",
];

#[test]
fn every_other_command_refuses_a_conflicting_repeat_of_each_single_value_flag() -> Result<(), String>
{
    let dir = scratch("sweep")?;
    let failures = ONCE_FLAGS
        .iter()
        .flat_map(|(command, flags)| flags.iter().map(move |flag| (*command, *flag)))
        .filter_map(|(command, flag)| refused_by(&dir.0, command, &[], flag))
        .collect();
    joined(failures)
}

#[test]
fn an_alternate_spelling_conflicts_with_the_canonical_flag() -> Result<(), String> {
    let dir = scratch("alias")?;
    let mut failures = Vec::new();
    for (command, alternate, canonical) in ONCE_FLAG_ALIASES {
        let mut args: Vec<&str> = command.split(' ').collect();
        args.extend_from_slice(&[canonical, "first.value", alternate, "second.value"]);
        let output = ripr(&dir.0, &args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = format!(
            "ripr: {command} takes {canonical} once (got 'first.value' and 'second.value'); pass one of them"
        );
        if output.status.code() != Some(2) || stderr.trim_end() != expected {
            failures.push(format!(
                "{command} {canonical} then {alternate}: expected exit 2 and `{expected}`, got {:?}:\n{stderr}",
                output.status.code()
            ));
        }
    }
    joined(failures)
}

#[test]
fn the_same_value_twice_is_not_a_repeat_refusal() -> Result<(), String> {
    // Each command still stops at a missing required input, so nothing is
    // written; the point is that the stop is not the repeat refusal.
    let dir = scratch("same")?;
    let mut failures = Vec::new();
    let cases: [&[&str]; 3] = [
        &[
            "outcome",
            "--before",
            "same.value",
            "--before",
            "same.value",
        ],
        &[
            "zero",
            "status",
            "--out",
            "same.value",
            "--out",
            "same.value",
        ],
        &[
            "calibrate",
            "cargo-mutants",
            "--out",
            "same.value",
            "--out",
            "same.value",
        ],
    ];
    for args in cases {
        let output = ripr(&dir.0, args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() != Some(2) || !stderr.contains("requires --") {
            failures.push(format!(
                "{args:?}: expected the missing-input refusal, got {:?}:\n{stderr}",
                output.status.code()
            ));
        }
        if stderr.contains(" once (got ") {
            failures.push(format!(
                "{args:?}: an identical repeat was refused:\n{stderr}"
            ));
        }
    }
    joined(failures)
}

/// Drift guard for the commands in [`ONCE_FLAGS`] and for new commands: a
/// value flag that `ripr help --json` lists has to be in one of the two
/// tables, so someone decides whether a repeat is refused ([`ONCE_FLAGS`],
/// plus the parser's pre-pass list) or kept ([`NOT_ONCE_FLAGS`]). Hidden
/// alternate spellings are not in the catalog and are not checked.
#[test]
fn every_value_flag_in_the_help_catalog_is_classified() -> Result<(), String> {
    let dir = scratch("catalog")?;
    let output = ripr(&dir.0, &["help", "--json"])?;
    let catalog: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("help --json is not JSON: {error}"))?;
    let commands = catalog["commands"]
        .as_array()
        .ok_or("help --json has no commands array")?;
    let listed = |table: &[(&str, &[&str])], command: &str, flag: &str| {
        table
            .iter()
            .any(|(name, flags)| *name == command && flags.contains(&flag))
    };
    let mut failures = Vec::new();
    let mut seen_once = 0usize;
    for entry in commands {
        let command = entry["path"].as_str().ok_or("command without a path")?;
        let swept = ONCE_FLAGS.iter().any(|(name, _)| *name == command);
        for flag in entry["flags"].as_array().into_iter().flatten() {
            let name = flag["name"].as_str().ok_or("flag without a name")?;
            if flag["takes_value"].as_bool() != Some(true) || name == "--root" {
                continue;
            }
            if listed(ONCE_FLAGS, command, name) {
                seen_once += 1;
                if flag["repeatable"].as_bool() == Some(true) {
                    failures.push(format!(
                        "{command} {name} is refused when repeated, but help calls it repeatable"
                    ));
                }
            } else if !listed(NOT_ONCE_FLAGS, command, name)
                && (swept || !DECIDED_ELSEWHERE.contains(&command))
            {
                failures.push(format!(
                    "{command} {name} takes a value and is in neither ONCE_FLAGS nor NOT_ONCE_FLAGS"
                ));
            }
        }
    }
    for (command, flags) in NOT_ONCE_FLAGS {
        for flag in *flags {
            let known = commands.iter().any(|entry| {
                entry["path"].as_str() == Some(*command)
                    && entry["flags"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|listed| listed["name"].as_str() == Some(*flag))
            });
            if !known {
                failures.push(format!(
                    "NOT_ONCE_FLAGS names {command} {flag}, which help --json does not list"
                ));
            }
        }
    }
    // `start-here` shares the `first-pr` parser and has no flag list of its
    // own in the catalog; every other row has to be a real catalog flag.
    let expected: usize = ONCE_FLAGS
        .iter()
        .filter(|(command, _)| *command != "start-here")
        .map(|(_, flags)| flags.len())
        .sum();
    if seen_once != expected {
        failures.push(format!(
            "ONCE_FLAGS names {expected} flags outside start-here, but help --json lists {seen_once} of them"
        ));
    }
    joined(failures)
}

#[test]
fn a_help_request_still_prints_help_after_a_conflicting_repeat() -> Result<(), String> {
    let dir = scratch("help")?;
    let mut failures = Vec::new();
    let cases: [&[&str]; 3] = [
        &["explain", "--base", "a", "--base", "b", "--help"],
        &["context", "--help", "--base", "a", "--base", "b"],
        &["status", "--attempt", "a", "--attempt", "b", "-h"],
    ];
    for args in cases {
        let output = ripr(&dir.0, args)?;
        if output.status.code() != Some(0) || output.stdout.is_empty() {
            failures.push(format!(
                "{args:?}: expected help on stdout and exit 0, got {:?}:\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    joined(failures)
}
