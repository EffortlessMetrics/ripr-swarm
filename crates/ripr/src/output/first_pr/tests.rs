#![cfg(not(ripr_lib_test_skip = "output"))]
// Argv entry points live in the CLI adapter; these tests drive the same
// end-to-end path through it. The only output -> cli edge left is this
// cfg(test) wrapper plus `detect_languages` (tracked in #5193).
fn first_pr(args: &[String]) -> Result<(), String> {
    crate::cli::commands::first_pr::first_pr(args)
}

#[test]
fn a_verbatim_prefixed_root_is_the_same_root_as_its_plain_form() {
    use std::path::Path;
    // Drive-letter spellings are assembled so no literal local path
    // appears in the source (check-local-context).
    let drive = "D";
    let verbatim = format!(r"\\?\{drive}:\a\Repo\");
    let plain = format!("{}:/a/repo", drive.to_ascii_lowercase());
    assert_eq!(
        super::normalized_path(Path::new(&verbatim)),
        super::normalized_path(Path::new(&plain))
    );
    assert_eq!(
        super::normalized_path(Path::new(r"\\?\UNC\host\share\r")),
        super::normalized_path(Path::new(r"\\host\share\r"))
    );
    let other = format!(r"\\?\{drive}:\a\other");
    assert_ne!(
        super::normalized_path(Path::new(&other)),
        super::normalized_path(Path::new(&plain))
    );
}

#[test]
fn resolve_path_drops_the_roots_own_cur_dir() {
    // `--root .` used to render every emitted artifact as
    // `/repo/./target/...`. The rendered path is now the one a reader
    // would type, and names the same file.
    assert_eq!(
        resolve_path(Path::new("/repo/."), "target/ripr/reports/start-here.md"),
        PathBuf::from("/repo/target/ripr/reports/start-here.md")
    );
    // A leading `./` is kept: `Components` only drops interior `CurDir`,
    // so the existing relative rendering that other surfaces already emit
    // is untouched and this change stays confined to the joined case.
    assert_eq!(
        resolve_path(Path::new("."), "target/ripr/reports"),
        PathBuf::from("./target/ripr/reports")
    );
    // An absolute argument still wins over the root, unchanged.
    assert_eq!(
        resolve_path(Path::new("/repo/."), "/elsewhere/out"),
        PathBuf::from("/elsewhere/out")
    );
    // Discriminator: `..` is not a `.`. Dropping it would name a different
    // directory, so it survives.
    assert_eq!(
        resolve_path(Path::new("/repo/."), "../shared/out"),
        PathBuf::from("/repo/../shared/out")
    );
}

mod rust_stale_evidence;

use super::freshness::producing_ripr_version;
use super::git_support::{command_problem, fetch_base_command, git_rev_exists, run_git_within};
use super::*;
use crate::app::agent_status::pilot_select_command;
use crate::config::{detect_python_project, detect_typescript_project};
use crate::domain::LanguageId;
use crate::output::review_comments::{
    SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE, SUMMARY_REASON_NO_SAFE_PLACEMENT,
};
use crate::output::start_here_state::START_HERE_PREVIEW_LIMITED;
use serde_json::json;
use std::fs;
use std::time::Duration;

fn start_here_cli_summary(packet: &Value, json_path: &Path, markdown_path: &Path) -> String {
    super::start_here_cli_summary("first-pr", packet, json_path, markdown_path)
}
use std::time::{SystemTime, UNIX_EPOCH};

/// The selected root as first-pr binds it into generated commands (#4000).
fn bound_arg(root: &str) -> String {
    shell_arg(&crate::agent::loop_commands::bound_root(root))
}

#[test]
fn first_pr_check_missing_packet_error_explains_validate_only_mode() {
    let mut options = FirstPrOptions {
        check_output: Some("target/ripr/foo/check.json".to_string()),
        out_dir: "target/ripr/foo/reports".to_string(),
        ..FirstPrOptions::default()
    };
    options.check = true;
    let err = first_pr_missing_packet_recovery_error(
        Path::new("/repo/target/ripr/foo/reports/start-here.json"),
        Path::new("/repo/target/ripr/foo/reports/start-here.md"),
        &options,
        Path::new("/repo/target/ripr/foo/reports"),
        None,
    );

    assert!(err.contains("first-pr --check validates an existing start-here packet"));
    assert!(err.contains("it does not create one"));
    assert!(err.contains("Missing:\n  /repo/target/ripr/foo/reports/start-here.json"));
    assert!(err.contains("--check-output target/ripr/foo/check.json"));
    assert!(err.contains("--output-dir /repo/target/ripr/foo/reports"));
    assert!(!err.contains("--output-dir target/ripr/foo/reports"));
    assert!(!err.trim_end().ends_with(" --check"));
}

#[test]
fn first_pr_write_command_renders_only_an_explicit_base() {
    // #4285: an omitted base is resolved by the write run itself.
    let out = Path::new("target/ripr/reports");
    assert!(!first_pr_write_command(&FirstPrOptions::default(), out, false).contains("--base"));
    let explicit = FirstPrOptions {
        base: "upstream/trunk".to_string(),
        base_explicit: true,
        ..FirstPrOptions::default()
    };
    assert!(first_pr_write_command(&explicit, out, false).contains("--base upstream/trunk --head"));
    // Nothing resolves: the command demands a base instead of guessing one.
    assert!(
        first_pr_write_command(&FirstPrOptions::default(), out, true)
            .contains("--base <ref> --head")
    );
}

#[test]
fn fetch_base_command_with_empty_origin_branch_points_at_valid_rerun() {
    // #7368: `origin/` with an empty branch is an invalid ref that no
    // fetch spelling can make resolve; the recovery must point at a rerun
    // with a valid base instead of dead fetch-everything advice.
    let empty = FirstPrOptions {
        base: "origin/".to_string(),
        ..FirstPrOptions::default()
    };
    let command = fetch_base_command(&empty);
    assert!(
        command.contains("--base origin/main --head HEAD"),
        "{command}"
    );
    assert!(
        !command.contains('<'),
        "the recovery command must stay safe to copy into a shell: {command}"
    );
    assert!(!command.contains("fetch"), "{command}");

    let named = FirstPrOptions {
        base: "origin/trunk".to_string(),
        ..FirstPrOptions::default()
    };
    let command = fetch_base_command(&named);
    assert!(
        command.contains("+refs/heads/trunk:refs/remotes/origin/trunk"),
        "{command}"
    );
}

#[test]
fn first_pr_write_command_preserves_explicit_gap_ledger_only() {
    let implicit = FirstPrOptions::default();
    assert!(
        !first_pr_write_command(&implicit, Path::new("target/ripr/reports"), false)
            .contains("--gap-ledger")
    );

    let explicit = FirstPrOptions {
        gap_ledger: "target/custom/gaps.json".to_string(),
        gap_ledger_explicit: true,
        ..FirstPrOptions::default()
    };
    assert!(
        first_pr_write_command(&explicit, Path::new("target/ripr/reports"), false)
            .contains("--gap-ledger target/custom/gaps.json")
    );
}

#[test]
fn first_pr_write_command_renders_resolved_out_dir() {
    let options = FirstPrOptions::default();
    // Mixed-case anchored path: proves the resolved directory renders
    // verbatim (no CWD-relative fallback, no separator or case folding).
    let rendered = first_pr_write_command(&options, Path::new("/Repo/out/Reports"), false);
    assert!(rendered.contains("--output-dir /Repo/out/Reports"));
    assert!(!rendered.contains("--output-dir target/ripr/reports"));
}

#[test]
fn first_pr_help_pins_start_here_language() {
    let help = FIRST_PR_HELP;
    assert!(help.contains("ripr first-pr|start-here"));
    assert!(help.contains("--check-output <path>"));
    assert!(help.contains("Start-here language:"));
    assert!(help.contains("safe next action"));
    assert!(help.contains("missing artifact / stale evidence / wrong root / malformed artifact"));
    assert!(help.contains("no actionable gap"));
    assert!(help.contains("preview-limited evidence"));
    assert!(help.contains("verify command / receipt command / receipt path"));
}

#[test]
fn markdown_command_rendering_preserves_embedded_code_spans() {
    assert_eq!(markdown_code_or_text("git status"), "`git status`");
    assert_eq!(
        markdown_code_or_text(
            "Choose a head with changes or rerun after committing PR work: `ripr first-pr --root . --base origin/main --head HEAD`."
        ),
        "Choose a head with changes or rerun after committing PR work: `ripr first-pr --root . --base origin/main --head HEAD`."
    );
}

#[test]
fn start_here_markdown_keeps_backtick_assertion_inside_code_spans() -> Result<(), String> {
    let repo = temp_repo("first-pr-backtick-assertion")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut ledger_value = ledger_with_repairable_gap();
    let assertion = "Assert the owner result or effect at `years == 5` first. Optional pytest shape: assert result == 90";
    ledger_value["records"][0]["repair_route"]["assertion_shape"] = json!(assertion);
    write_json(&ledger, ledger_value)?;

    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    let intent = packet["selected"]["focused_proof_intent"]
        .as_str()
        .ok_or("missing focused proof intent")?;
    let safe_assertion = format!("``{assertion}``");
    assert!(
        intent.contains(&safe_assertion),
        "the JSON-carried intent keeps the embedded backtick inside a wider span: {intent}"
    );
    let markdown = render_start_here_markdown(&packet);
    assert!(
        markdown.contains(&format!("- Focused proof intent: {intent}")),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!("- Assertion: {safe_assertion}\n")),
        "the repair detail uses the same safe span: {markdown}"
    );
    cleanup(&repo)
}

#[test]
fn selects_repairable_rust_gap_from_ledger() -> Result<(), String> {
    let repo = temp_repo("first-pr-select")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    write_json(&ledger, ledger_with_repairable_gap())?;
    let options = FirstPrOptions::default();
    let packet = render_start_here_packet(&repo, &options);
    assert_eq!(packet["status"], "actionable");
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert_eq!(packet["selected"]["output_state"], "actionable_gap");
    assert_eq!(
        packet["selected"]["gap_id"],
        "gap:pr:pricing:threshold-boundary"
    );
    assert_eq!(
        packet["selected"]["repair"]["route"],
        "AddBoundaryAssertion"
    );
    assert_eq!(
        packet["selected"]["current_evidence_strength"],
        "Static evidence found related Rust test context, but the current proof is weak because the discriminator is missing."
    );
    assert_eq!(
        packet["selected"]["missing_discriminator"],
        "Equality-boundary assertion for the changed behavior."
    );
    assert_eq!(
        packet["selected"]["focused_proof_intent"],
        "Add a focused boundary assertion in `tests/pricing.rs`: `assert_eq!(discount(100, 100), 90)`."
    );
    assert_eq!(
        packet["selected"]["static_evidence_boundary"],
        STATIC_EVIDENCE_BOUNDARY
    );
    assert!(
        packet["commands"]["receipt"]
            .as_str()
            .is_some_and(|command| command.starts_with("ripr receipt write --gap "))
    );
    assert!(
        packet["commands"]["agent_packet"]
            .as_str()
            .is_some_and(|command| command.contains("--gap-id gap:pr:pricing:threshold-boundary"))
    );
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains("Top actionable gap: missing boundary assertion"));
    assert!(summary.contains("Changed behavior: `amount >= threshold`"));
    assert!(
        summary
            .contains("Current evidence strength: Static evidence found related Rust test context")
    );
    assert!(
        summary.contains("Missing check: Equality-boundary assertion for the changed behavior.")
    );
    assert!(
        summary.contains("Test to add: Add a focused boundary assertion in `tests/pricing.rs`")
    );
    assert!(summary.contains(
        "Why this matters: A related Rust test reaches this change, but no equality-boundary assertion was found for the changed behavior."
    ));
    let markdown = render_start_here_markdown(&packet);
    assert!(markdown.contains(
        "- Why this matters: A related Rust test reaches this change, but no equality-boundary assertion was found for the changed behavior."
    ));
    cleanup(&repo)
}

/// A receipt command printed as the step after verify records
/// `--status not_run`; the line after it says which value carries the
/// verify outcome, on the CLI summary and in the start-here markdown.
#[test]
fn receipt_after_verify_names_the_status_that_carries_the_verify_outcome() {
    let command = "ripr receipt write --gap 'gap:python:p.py:f' --verify-command 'python -m pytest tests/test_p.py::test_f' --status not_run --out target/ripr/receipts/g.json";
    let packet = json!({
        "status": "actionable",
        "selected": {
            "state": "top_gap",
            "kind": "MissingBoundaryAssertion",
            "verify_command": "python -m pytest tests/test_p.py::test_f",
            "receipt_command": command,
            "receipt_path": "target/ripr/receipts/g.json",
        },
    });
    let step = format!("{RECEIPT_STATUS_LABEL}: {RECEIPT_STATUS_STEP}\n");
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(
        summary.contains(&format!("Receipt after verify: `{command}`\n{step}")),
        "{summary}"
    );
    let markdown = render_start_here_markdown(&packet);
    assert!(
        markdown.contains(&format!("- Receipt after verify: `{command}`\n- {step}")),
        "{markdown}"
    );
    assert!(RECEIPT_STATUS_STEP.contains("`--status passed`"));
    assert!(RECEIPT_STATUS_STEP.contains("`--status failed`"));

    for other in [
        "ripr outcome --before b.json --after a.json --format json --out o.json",
        "ripr receipt write --gap g --verify-command x --status passed",
        "ripr receipt write --gap 'x --status not_run' --verify-command x --status failed",
        // Quoted text is a value, not the flag (Devin review on #4485).
        "ripr receipt write --gap 'x --status not_run ' --verify-command x --status failed",
        "ripr receipt write --gap \"a --status not_run b\" --status passed",
    ] {
        assert_eq!(receipt_status_step(other), None, "{other}");
    }
}

/// The start-here markdown must present the receipt command for both
/// shells: the bash form stays byte-identical, and the PowerShell form
/// round-trips an embedded quote through PowerShell's doubled-quote idiom
/// via the shared `powershell_command` translation (#2628).
#[test]
fn start_here_markdown_offers_receipt_command_powershell_variant() -> Result<(), String> {
    let packet = json!({
        "status": "actionable",
        "selected": {
            "state": "top_gap",
            "kind": "MissingBoundaryAssertion",
            "receipt_command": "ripr receipt write --gap 'it'\\''s' --verify-command 'cargo test' --status not_run",
        },
    });
    let markdown = render_start_here_markdown(&packet);

    let bash_form = "Receipt after verify:\n`ripr receipt write --gap 'it'\\''s' --verify-command 'cargo test' --status not_run`\n\n";
    assert!(
        markdown.contains(bash_form),
        "bash receipt command drifted:\n{markdown}"
    );
    let powershell_form = "Receipt after verify (PowerShell):\n`ripr receipt write --gap 'it''s' --verify-command 'cargo test' --status not_run`";
    assert!(
        markdown.contains(powershell_form),
        "powershell receipt command missing or drifted:\n{markdown}"
    );
    let bash_label = markdown
        .find("Receipt after verify:\n")
        .ok_or_else(|| format!("bash receipt label must exist: {markdown}"))?;
    let powershell_label = markdown
        .find("Receipt after verify (PowerShell):\n")
        .ok_or_else(|| format!("powershell receipt label must exist: {markdown}"))?;
    assert!(
        bash_label < powershell_label,
        "bash form must be presented before the PowerShell variant"
    );
    // Host-aware (#7729): the translated-form claim names the shells the
    // printed form actually parses in on this host.
    let claim = if cfg!(windows) {
        markdown.contains("double-quote quoting")
    } else {
        markdown.contains("The first form is written for Bash; cmd.exe is not supported.")
    };
    assert!(
        claim,
        "receipt presentation must state the host shell boundary:\n{markdown}"
    );
    Ok(())
}

/// The start-here markdown must present the verify and agent packet
/// commands for both shells (#2628): the bash forms stay byte-identical,
/// the PowerShell forms round-trip an embedded quote (verify) and the
/// packet redirect (agent packet) through the shared `powershell_command`
/// translation, and each block states the cmd.exe boundary.
#[test]
fn start_here_markdown_offers_verify_and_agent_packet_powershell_variants() -> Result<(), String> {
    let packet = json!({
        "status": "actionable",
        "selected": {
            "state": "top_gap",
            "kind": "MissingBoundaryAssertion",
            "verify_command": "cargo test 'it'\\''s'",
            "agent_packet_command": "ripr agent packet --root 'repo root' --gap-id gap:pr:pricing --json > target/ripr/workflow/agent-packet.json",
        },
    });
    let markdown = render_start_here_markdown(&packet);

    let bash_verify = "Verify after the test edit:\n`cargo test 'it'\\''s'`\n\n";
    assert!(
        markdown.contains(bash_verify),
        "bash verify command drifted:\n{markdown}"
    );
    let powershell_verify = "Verify after the test edit (PowerShell):\n`cargo test 'it''s'`";
    assert!(
        markdown.contains(powershell_verify),
        "powershell verify command missing or drifted:\n{markdown}"
    );
    let bash_packet = "Agent packet command:\n`ripr agent packet --root 'repo root' --gap-id gap:pr:pricing --json > target/ripr/workflow/agent-packet.json`\n\n";
    assert!(
        markdown.contains(bash_packet),
        "bash agent packet command drifted:\n{markdown}"
    );
    let powershell_packet = "Agent packet command (PowerShell):\n`$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr agent packet --root 'repo root' --gap-id gap:pr:pricing --json) | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('target/ripr/workflow/agent-packet.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }`";
    assert!(
        markdown.contains(powershell_packet),
        "powershell agent packet command missing or drifted:\n{markdown}"
    );
    let bash_verify_at = markdown
        .find(bash_verify)
        .ok_or_else(|| format!("bash verify label must exist: {markdown}"))?;
    let powershell_verify_at = markdown
        .find(powershell_verify)
        .ok_or_else(|| format!("powershell verify label must exist: {markdown}"))?;
    let bash_packet_at = markdown
        .find(bash_packet)
        .ok_or_else(|| format!("bash agent packet label must exist: {markdown}"))?;
    let powershell_packet_at = markdown
        .find(powershell_packet)
        .ok_or_else(|| format!("powershell agent packet label must exist: {markdown}"))?;
    assert!(
        bash_verify_at < powershell_verify_at && bash_packet_at < powershell_packet_at,
        "bash form must be presented before the PowerShell variant:\n{markdown}"
    );
    // Host-aware (#7729): each presented block states the host shell
    // boundary — the bash/cmd claim off Windows, the Windows-console
    // claim on it.
    let claim_count = if cfg!(windows) {
        markdown.matches("double-quote quoting").count()
    } else {
        markdown
            .matches("The first form is written for Bash; cmd.exe is not supported.")
            .count()
    };
    assert_eq!(
        claim_count, 2,
        "each presented block must state the host shell boundary:\n{markdown}"
    );
    Ok(())
}

#[test]
fn top_gap_contract_requires_changed_behavior() {
    let selected = json!({
        "state": "top_gap",
        "output_state": "actionable_gap",
        "kind": "MissingBoundaryAssertion",
        "why": "A related Rust test reaches this change.",
        "current_evidence_strength": "Static evidence found related Rust test context.",
        "missing_discriminator": "Equality-boundary assertion.",
        "focused_proof_intent": "Add one focused boundary assertion.",
        "verify_command": "cargo xtask fixtures boundary_gap",
        "receipt_path": "target/ripr/receipts/gap.json",
        "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
    });
    let mut violations = Vec::new();
    validate_selected_state("actionable", &selected, &mut violations);

    assert_eq!(
        violations,
        vec!["selected top_gap must name changed behavior"]
    );
}

/// #5264: a check-output ledger that parsed cleanly but projected zero
/// records (the route projects Python/TypeScript/Perl only) recovers
/// through the same blocked-artifact regeneration compound; the same
/// `no_records` status from repo-exposure is a genuine empty result and
/// must not trigger this projection-miss recovery.
#[test]
fn no_records_check_output_ledger_recovers_through_regeneration_compound() -> Result<(), String> {
    let root = temp_repo("first-pr-no-records-recovery")?;
    let ledger_value = |status: &str, source_kind: &str| {
        serde_json::json!({
            "status": status,
            "inputs": {"source_kind": source_kind},
            "input_root": root,
            "records": [],
            "warnings": ["check output contained 3 findings, but the --check-output route projects presentation/output-text and Python/TypeScript/Perl findings only; no gap records were derived from them. For Rust findings, use `ripr check` to read them and `ripr repair` to start a repair"]
        })
    };
    let options = FirstPrOptions::default();

    let selection =
        select_from_gap_ledger(&ledger_value("no_records", "check_output"), &root, &options);
    match &selection {
        Selection::Blocked {
            state,
            next_command,
            message,
            ..
        } => {
            assert_eq!(state, "blocked_artifact");
            assert!(
                message.contains("ripr check") && message.contains("ripr repair"),
                "the projection-miss message must point Rust findings to the working commands: {message}"
            );
            let command = next_command
                .as_deref()
                .ok_or("the projection-miss recovery must carry a next command")?;
            assert!(
                command.contains("repo-exposure"),
                "the Rust-root recovery compound regenerates repo-exposure evidence: {command}"
            );
        }
        other => return Err(format!("expected a blocked recovery, got {other:?}")),
    }

    // A valid check output with zero findings yields `no_records` with no
    // warning; the fallback must not claim Rust findings went unprojected.
    let no_warning = select_from_gap_ledger(
        &serde_json::json!({
            "status": "no_records",
            "inputs": {"source_kind": "check_output"},
            "input_root": root,
            "records": [],
            "warnings": []
        }),
        &root,
        &options,
    );
    match &no_warning {
        Selection::Blocked { message, .. } => {
            assert!(
                message.contains("if this PR changes Rust behavior")
                    && !message.contains("Rust-only predicate findings are not projected"),
                "the no-warning fallback must stay conditional: {message}"
            );
        }
        other => return Err(format!("expected a blocked recovery, got {other:?}")),
    }

    let genuine_empty = select_from_gap_ledger(
        &ledger_value("no_records", "repo_exposure"),
        &root,
        &options,
    );
    if let Selection::Blocked { state, .. } = &genuine_empty {
        return Err(format!(
            "a repo-exposure no_records ledger is a genuine empty result, not a recoverable projection miss; got blocked {state}"
        ));
    }

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn missing_repo_exposure_blocks_before_gap_ledger() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-repo-exposure")?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert_eq!(packet["selected"]["artifact"]["id"], "repo_exposure");
    assert_eq!(
        packet["selected"]["artifact"]["path"],
        DEFAULT_REPO_EXPOSURE
    );
    // Issue #3872: the redirect target anchors at the resolved --root, so
    // the expectation builds the same anchored path instead of pinning a
    // machine directory.
    let expected_regeneration = format!(
        "ripr check --root {} --mode instant --format repo-exposure-json > {}",
        shell_arg(&crate::agent::loop_commands::bound_root(".")),
        shell_arg(&anchored_redirect_target(".", DEFAULT_REPO_EXPOSURE))
    );
    assert!(
        packet["selected"]["regeneration_command"]
            .as_str()
            .is_some_and(|command| command == expected_regeneration)
    );
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(
        "Missing artifact: Repo exposure report at `target/ripr/reports/repo-exposure.json`"
    ));
    assert!(summary.contains(&format!(
        "Regeneration command (Bash): `ripr check --root {} --mode instant",
        shell_arg(&crate::agent::loop_commands::bound_root("."))
    )));
    assert_eq!(packet["selected"]["also_missing"][0]["id"], "gap_ledger");
    assert_eq!(
        packet["selected"]["also_missing"][0]["path"],
        DEFAULT_GAP_LEDGER
    );
    assert!(
        packet["selected"]["also_missing"][0]["regeneration_command"]
            .as_str()
            .is_some_and(|command| command.contains("ripr reports gap-ledger"))
    );
    // #11298: the human output carries one command; the later chain steps
    // are named without commands, in dependency order, and the packet
    // JSON keeps the full chain with literal commands.
    assert!(!summary.contains("Also missing:"), "{summary}");
    assert!(!summary.contains("Then run:"), "{summary}");
    assert!(!summary.contains("ripr reports gap-ledger"), "{summary}");
    assert!(!summary.contains("ripr review-comments"), "{summary}");
    assert_eq!(
        packet["selected"]["also_missing"][1]["id"],
        "review_comments"
    );
    assert_eq!(
        packet["selected"]["also_missing"][1]["path"],
        DEFAULT_REVIEW_COMMENTS
    );
    assert!(
        packet["selected"]["also_missing"][1]["regeneration_command"]
            .as_str()
            .is_some_and(|command| command.contains("ripr review-comments"))
    );
    assert_eq!(
        packet["selected"]["also_missing"].as_array().map(Vec::len),
        Some(2)
    );
    let later_line = summary
        .lines()
        .find(|line| line.starts_with("Later steps"))
        .ok_or_else(|| summary.clone())?;
    let ledger_at = later_line
        .find("Gap decision ledger")
        .ok_or_else(|| later_line.to_string())?;
    let cards_at = later_line
        .find("PR repair cards (needed when the gap ledger names no repair start)")
        .ok_or_else(|| later_line.to_string())?;
    assert!(ledger_at < cards_at, "ledger precedes cards: {later_line}");
    let regen_at = summary
        .find("Regeneration command (Bash):")
        .ok_or_else(|| summary.clone())?;
    let later_at = summary.find("Later steps").ok_or_else(|| summary.clone())?;
    assert!(regen_at < later_at, "{summary}");
    let markdown = render_start_here_markdown(&packet);
    assert!(markdown.contains("- Later steps (rerun `ripr first-pr`"));
    assert!(!markdown.contains("Also missing"), "{markdown}");
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn missing_repo_exposure_uses_bounded_latency_report_when_available() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-repo-exposure-latency")?;
    fs::create_dir_all(repo.join("xtask/src")).map_err(|err| format!("mkdir xtask src: {err}"))?;
    fs::write(
        repo.join("xtask/src/command.rs"),
        "\"repo-exposure-latency-report\"",
    )
    .map_err(|err| format!("write xtask command catalog: {err}"))?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Repo exposure report is missing"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        REPO_EXPOSURE_LATENCY_REPORT_COMMAND
    );
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains("Recovery reason: Repo exposure report is missing"));
    assert!(summary.contains("Next command: `cargo xtask repo-exposure-latency-report`"));
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn missing_repo_exposure_ignores_latency_report_when_xtask_command_is_unavailable()
-> Result<(), String> {
    let repo = temp_repo("first-pr-existing-latency-without-xtask")?;
    write_json(
        &repo.join(DEFAULT_REPO_EXPOSURE_LATENCY_JSON),
        json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "report": "repo-exposure-latency",
            "status": "warn",
            "runs": [
                {
                    "format": "repo-exposure-json",
                    "status": "timeout",
                    "duration_ms": 30000
                }
            ]
        }),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert_eq!(packet["selected"]["artifact"]["id"], "repo_exposure");
    let expected_regeneration = format!(
        "ripr check --root {} --mode instant --format repo-exposure-json > {}",
        shell_arg(&crate::agent::loop_commands::bound_root(".")),
        shell_arg(&anchored_redirect_target(".", DEFAULT_REPO_EXPOSURE))
    );
    assert!(
        packet["selected"]["regeneration_command"]
            .as_str()
            .is_some_and(|command| command == expected_regeneration)
    );
    cleanup(&repo)
}

#[test]
fn latency_report_schema_readability_accepts_only_zero_dot_n() {
    for ok in ["0.1", "0.5", "0.12"] {
        assert!(latency_report_schema_is_readable(Some(ok)), "{ok}");
    }
    for rejected in [Some("1.0"), Some("0.x"), Some("0.1.2"), Some(""), None] {
        assert!(!latency_report_schema_is_readable(rejected), "{rejected:?}");
    }
}

#[test]
fn missing_repo_exposure_uses_existing_latency_report_before_rerun() -> Result<(), String> {
    // 0.2 is what `repo-exposure-latency-report` wrote since #3864, 0.3
    // since #5213, 0.4 since #9503 and 0.5 since #9633; 0.1 predates all. This consumer reads only status
    // and trace fields, so it must accept every version rather than one.
    for schema_version in ["0.1", "0.2", "0.3", "0.4", "0.5"] {
        existing_latency_timeout_report_is_used(schema_version)?;
    }
    Ok(())
}

fn existing_latency_timeout_report_is_used(schema_version: &str) -> Result<(), String> {
    let repo = temp_repo(&format!(
        "first-pr-existing-latency-timeout-{schema_version}"
    ))?;
    fs::create_dir_all(repo.join("xtask/src")).map_err(|err| format!("mkdir xtask src: {err}"))?;
    fs::write(
        repo.join("xtask/src/command.rs"),
        "\"repo-exposure-latency-report\"",
    )
    .map_err(|err| format!("write xtask command catalog: {err}"))?;
    write_json(
        &repo.join(DEFAULT_REPO_EXPOSURE_LATENCY_JSON),
        json!({
            "schema_version": schema_version,
            "tool": "ripr",
            "report": "repo-exposure-latency",
            "status": "warn",
            "runs": [
                {
                    "format": "repo-exposure-json",
                    "status": "timeout",
                    "duration_ms": 30000,
                    "trace": [
                        {
                            "phase": "evidence_for_seams",
                            "status": "start_seams_40692",
                            "duration_ms": 0
                        },
                        {
                            "phase": "evidence_for_seams_progress",
                            "status": "processed_2500_of_40692",
                            "duration_ms": 24056
                        }
                    ]
                }
            ]
        }),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "timeout");
    assert_eq!(packet["selected"]["output_state"], "timeout_partial");
    let message = packet["selected"]["message"]
        .as_str()
        .ok_or_else(|| "selected message missing".to_string())?;
    assert!(message.contains(DEFAULT_REPO_EXPOSURE_LATENCY_REPORT));
    assert!(message.contains("repo-exposure-json"));
    assert!(message.contains("timeout"));
    assert!(message.contains("evidence_for_seams_progress"));
    assert!(message.contains("processed_2500_of_40692"));
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains("Recovery reason: Repo exposure report is missing"));
    assert!(summary.contains("evidence_for_seams_progress"));
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn missing_repo_exposure_keeps_failed_latency_report_blocked_not_timeout() -> Result<(), String> {
    let repo = temp_repo("first-pr-existing-latency-fail")?;
    fs::create_dir_all(repo.join("xtask/src")).map_err(|err| format!("mkdir xtask src: {err}"))?;
    fs::write(
        repo.join("xtask/src/command.rs"),
        "\"repo-exposure-latency-report\"",
    )
    .map_err(|err| format!("write xtask command catalog: {err}"))?;
    write_json(
        &repo.join(DEFAULT_REPO_EXPOSURE_LATENCY_JSON),
        json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "report": "repo-exposure-latency",
            "status": "fail",
            "runs": [
                {
                    "format": "repo-exposure-json",
                    "status": "fail",
                    "duration_ms": 1200,
                    "exit_code": 101,
                    "trace": []
                }
            ]
        }),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    let message = packet["selected"]["message"]
        .as_str()
        .ok_or_else(|| "selected message missing".to_string())?;
    assert!(message.contains(DEFAULT_REPO_EXPOSURE_LATENCY_JSON));
    assert!(message.contains(DEFAULT_REPO_EXPOSURE_LATENCY_REPORT));
    assert!(message.contains("fail"));
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn missing_repo_exposure_ignores_wrong_identity_latency_report() -> Result<(), String> {
    let repo = temp_repo("first-pr-existing-latency-wrong-identity")?;
    fs::create_dir_all(repo.join("xtask/src")).map_err(|err| format!("mkdir xtask src: {err}"))?;
    fs::write(
        repo.join("xtask/src/command.rs"),
        "\"repo-exposure-latency-report\"",
    )
    .map_err(|err| format!("write xtask command catalog: {err}"))?;
    write_json(
        &repo.join(DEFAULT_REPO_EXPOSURE_LATENCY_JSON),
        json!({
            "schema_version": "0.1",
            "tool": "other-tool",
            "report": "other-report",
            "runs": [
                {
                    "format": "repo-exposure-json",
                    "status": "timeout",
                    "duration_ms": 30000,
                    "trace": [
                        {
                            "phase": "untrusted_phase",
                            "status": "untrusted_status",
                            "duration_ms": 1
                        }
                    ]
                }
            ]
        }),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    let message = packet["selected"]["message"]
        .as_str()
        .ok_or_else(|| "selected message missing".to_string())?;
    assert!(message.contains("run the bounded repo-exposure latency report"));
    assert!(!message.contains("untrusted_phase"));
    assert!(!message.contains("untrusted_status"));
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn missing_repo_exposure_roots_bounded_latency_report_for_custom_root() -> Result<(), String> {
    let invocation_root = temp_repo("first-pr-invocation-root")?;
    let repo = temp_repo("first-pr custom-root latency")?;
    fs::create_dir_all(repo.join("xtask/src")).map_err(|err| format!("mkdir xtask src: {err}"))?;
    fs::write(
        repo.join("xtask/src/command.rs"),
        "\"repo-exposure-latency-report\"",
    )
    .map_err(|err| format!("write xtask command catalog: {err}"))?;
    let root_arg = display_path(&repo);
    let options = FirstPrOptions {
        root: root_arg,
        ..FirstPrOptions::default()
    };
    write_first_pr(&invocation_root, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let manifest_path = display_path(&repo.join("Cargo.toml"));
    assert_eq!(
        packet["selected"]["next_command"],
        format!(
            "cargo run --manifest-path {} -p xtask -- repo-exposure-latency-report",
            shell_arg(&manifest_path)
        )
    );
    check_blocked_packet_is_current(&invocation_root, &options)?;
    cleanup(&repo)?;
    cleanup(&invocation_root)
}

#[test]
fn missing_gap_ledger_writes_recovery_packet_after_repo_exposure_exists() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-gap-ledger")?;
    fs::create_dir_all(repo.join("target/ripr/reports"))
        .map_err(|err| format!("mkdir reports dir: {err}"))?;
    fs::write(repo.join(DEFAULT_REPO_EXPOSURE), "{}")
        .map_err(|err| format!("write repo exposure: {err}"))?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert_eq!(packet["selected"]["artifact"]["id"], "gap_ledger");
    assert_eq!(
        packet["selected"]["also_missing"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        packet["selected"]["also_missing"][0]["id"],
        "review_comments"
    );
    assert!(
        packet["selected"]["regeneration_command"]
            .as_str()
            .is_some_and(|command| command.contains("ripr reports gap-ledger"))
    );
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(
        "Missing artifact: Gap decision ledger at `target/ripr/reports/gap-decision-ledger.json`"
    ));
    assert!(summary.contains("Regeneration command: `ripr reports gap-ledger"));
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

/// A pilot report with the producer identity pilot stamps on a complete run,
/// recorded for `head`.
fn pilot_report_for(head: &str) -> String {
    json!({"artifact": {"kind": "repo_exposure", "repository": {"head": head}}}).to_string()
}

/// A pilot report written for the repository's current `HEAD`.
fn pilot_report(repo: &Path) -> Result<String, String> {
    let head = run_git(repo, &git_args(&["rev-parse", "HEAD"]))?;
    Ok(pilot_report_for(head.stdout.trim()))
}

/// #3905: `ripr pilot` writes its own repo-exposure report, so the
/// `pilot` then `first-pr` route must not call that input missing. The
/// only missing artifact is the ledger, built from the pilot's report.
#[test]
fn pilot_repo_exposure_satisfies_first_pr_repo_exposure_input() -> Result<(), String> {
    let repo = temp_repo("first-pr-pilot-repo-exposure")?;
    fs::create_dir_all(repo.join("target/ripr/pilot"))
        .map_err(|err| format!("mkdir pilot dir: {err}"))?;
    fs::write(repo.join(PILOT_REPO_EXPOSURE), pilot_report(&repo)?)
        .map_err(|err| format!("write pilot repo exposure: {err}"))?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["artifact"]["id"], "gap_ledger");
    // Only the dependent review cards follow the ledger; the repo
    // exposure input is satisfied by the pilot's report.
    let also_missing: Vec<&str> = packet["selected"]["also_missing"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|row| row["id"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(also_missing, ["review_comments"]);
    let command = packet["selected"]["regeneration_command"]
        .as_str()
        .ok_or_else(|| "regeneration command missing".to_string())?;
    let pilot_arg = shell_arg(&anchored_redirect_target(".", PILOT_REPO_EXPOSURE));
    assert!(
        command.contains(&format!("--repo-exposure {pilot_arg}")),
        "ledger command must read the pilot report: {command}"
    );
    assert!(
        !command.contains("repo-exposure-json"),
        "no repo-exposure regeneration is needed after pilot: {command}"
    );
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

/// #3905: the default report stays the preferred input when both exist,
/// and a ledger that already exists (here stale) never switches to the
/// pilot snapshot, since regenerating from it would reproduce the state.
#[test]
fn default_repo_exposure_wins_and_existing_ledger_keeps_default() -> Result<(), String> {
    let repo = temp_repo("first-pr-default-over-pilot")?;
    let options = FirstPrOptions::default();
    assert_eq!(available_repo_exposure(&repo, &options), None);
    let report = pilot_report(&repo)?;
    let write = |path: &str| -> Result<(), String> {
        let file = repo.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("mkdir {path}: {err}"))?;
        }
        fs::write(&file, &report).map_err(|err| format!("write {path}: {err}"))
    };
    // A truncated pilot run writes no identity: that snapshot stays missing.
    fs::create_dir_all(repo.join("target/ripr/pilot")).map_err(|err| format!("mkdir: {err}"))?;
    fs::write(repo.join(PILOT_REPO_EXPOSURE), "{}").map_err(|err| format!("write: {err}"))?;
    assert_eq!(available_repo_exposure(&repo, &options), None);
    write(PILOT_REPO_EXPOSURE)?;
    assert_eq!(
        available_repo_exposure(&repo, &options),
        Some(PILOT_REPO_EXPOSURE)
    );
    // An existing ledger: the pilot fallback is off and the command names
    // the default report again.
    write(DEFAULT_GAP_LEDGER)?;
    assert_eq!(available_repo_exposure(&repo, &options), None);
    let stale = regenerate_gap_ledger_command(&repo, &options);
    let default_arg = shell_arg(&anchored_redirect_target(".", DEFAULT_REPO_EXPOSURE));
    assert!(
        stale.contains(&format!("--repo-exposure {default_arg}")),
        "existing ledger must keep the default report: {stale}"
    );
    // Both reports and no ledger: the default report wins.
    fs::remove_file(repo.join(DEFAULT_GAP_LEDGER)).map_err(|err| format!("rm: {err}"))?;
    write(DEFAULT_REPO_EXPOSURE)?;
    assert_eq!(
        available_repo_exposure(&repo, &options),
        Some(DEFAULT_REPO_EXPOSURE)
    );
    let command = regenerate_gap_ledger_command(&repo, &options);
    assert!(
        command.contains(&format!("--repo-exposure {default_arg}"))
            && !command.contains("pilot/repo-exposure.json"),
        "default report must win: {command}"
    );
    cleanup(&repo)
}

/// #17727: pilot's report describes the commit pilot analyzed. Once `HEAD`
/// moves (a repair test is committed), that report still lists the repaired
/// gap as open, so first-pr stops naming it as the ledger input and asks for
/// a fresh repo-exposure report instead. A report with no recorded commit is
/// not reused either.
#[test]
fn pilot_repo_exposure_from_an_earlier_commit_is_not_reused() -> Result<(), String> {
    let repo = temp_repo("first-pr-stale-pilot-repo-exposure")?;
    let options = FirstPrOptions::default();
    fs::create_dir_all(repo.join("target/ripr/pilot"))
        .map_err(|err| format!("mkdir pilot dir: {err}"))?;
    let write = |report: String| {
        fs::write(repo.join(PILOT_REPO_EXPOSURE), report)
            .map_err(|err| format!("write pilot repo exposure: {err}"))
    };
    // Control: the report for the current commit is the reused input.
    write(pilot_report(&repo)?)?;
    assert_eq!(
        available_repo_exposure(&repo, &options),
        Some(PILOT_REPO_EXPOSURE)
    );
    // A report that records no commit cannot be tied to this tree.
    write(json!({"artifact": {"kind": "repo_exposure"}}).to_string())?;
    assert_eq!(available_repo_exposure(&repo, &options), None);
    // The same report after a commit moves HEAD.
    write(pilot_report(&repo)?)?;
    fs::write(repo.join("repair.txt"), "repair\n").map_err(|err| format!("write: {err}"))?;
    run_git_setup(&repo, &["add", "repair.txt"])?;
    run_git_setup(&repo, &["commit", "-m", "repair test"])?;
    assert_eq!(available_repo_exposure(&repo, &options), None);

    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["artifact"]["id"], "repo_exposure");
    let command = packet["selected"]["regeneration_command"]
        .as_str()
        .ok_or_else(|| "regeneration command missing".to_string())?;
    assert!(
        command.contains("repo-exposure-json") && !command.contains("pilot/repo-exposure.json"),
        "a stale pilot report must not be the named input: {command}"
    );
    cleanup(&repo)
}

#[test]
fn missing_python_gap_ledger_uses_check_output_bridge() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-missing-gap-ledger")?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;

    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert_eq!(packet["selected"]["artifact"]["id"], "gap_ledger");
    assert_eq!(packet["selected"]["artifact"]["path"], DEFAULT_GAP_LEDGER);
    let command = packet["selected"]["regeneration_command"]
        .as_str()
        .ok_or_else(|| "selected regeneration command missing".to_string())?;
    // Issue #3872: both the redirect target and the paired --check-output
    // read name the same anchored file.
    let bound = bound_arg(".");
    let anchored_check = shell_arg(&anchored_redirect_target(".", DEFAULT_CHECK_OUTPUT));
    assert!(command.contains(&format!(
        "ripr check --root {bound} --base origin/main --json > {anchored_check}"
    )));
    // #4287: the ledger outputs anchor at --root as well.
    assert!(command.contains(&format!(
        "ripr reports gap-ledger --check-output {anchored_check} --root {bound} --out {} --out-md {}",
        shell_arg(&anchored_redirect_target(".", DEFAULT_GAP_LEDGER)),
        shell_arg(&anchored_redirect_target(
            ".",
            &with_extension(DEFAULT_GAP_LEDGER, "md")
        ))
    )));
    assert!(!command.contains("--repo-exposure"));
    assert_eq!(packet["commands"]["regenerate_gap_ledger"], command);
    assert_eq!(packet["artifacts"][0]["regeneration_command"], command);
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

/// FIX #1617 slice 2: a missing-artifact selection carries the typed
/// regeneration spec beside the legacy string only when the display is
/// a simple canonical route; the compound `&&` route stays
/// legacy-string-only, and the `commands` map stays string-only.
#[test]
fn missing_gap_ledger_selection_carries_typed_spec_only_for_simple_routes() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-ledger-spec-recovery")?;

    let simple_options = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    let simple = missing_gap_ledger_selection(&repo, &simple_options);
    let simple_json = simple.to_json();
    let command = simple_json["regeneration_command"]
        .as_str()
        .ok_or("missing-artifact selection must keep the legacy regeneration command")?;
    assert!(
        command.starts_with("ripr reports gap-ledger --check-output"),
        "unexpected simple bridge command: {command}"
    );
    let spec = simple_json
        .get("regeneration_command_spec")
        .ok_or("a simple route display must carry a typed regeneration spec")?;
    assert_eq!(spec["command_id"], "ripr:reports:gap-ledger");
    assert_eq!(spec["role"], "regeneration");
    assert_eq!(spec["execution_mode"], "direct");
    assert_eq!(spec["expected_writes"][0], DEFAULT_GAP_LEDGER);
    let commands = simple.commands_json(&repo, &simple_options);
    assert!(
        commands["next"].is_string(),
        "the commands map must stay legacy-string-only"
    );

    let compound = missing_gap_ledger_selection(&repo, &FirstPrOptions::default());
    let compound_json = compound.to_json();
    assert!(
        compound_json.get("regeneration_command_spec").is_none(),
        "a compound && route must stay legacy-string-only"
    );
    assert!(
        compound_json["regeneration_command"]
            .as_str()
            .is_some_and(|command| command.contains(" && ")),
        "expected the compound default bridge command"
    );

    let repo_exposure = missing_repo_exposure_selection(&repo, &FirstPrOptions::default());
    let repo_exposure_json = repo_exposure.to_json();
    let spec = repo_exposure_json
        .get("regeneration_command_spec")
        .ok_or("the repo-exposure route display must carry a typed spec")?;
    assert_eq!(spec["command_id"], "ripr:check:repo-exposure");
    assert_eq!(spec["execution_mode"], "shell_required");
    assert_eq!(
        spec["expected_writes"][0],
        "target/ripr/reports/repo-exposure.json"
    );

    cleanup(&repo)
}

#[test]
fn missing_root_writes_recovery_packet_without_creating_root() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-root")?;
    let options = FirstPrOptions {
        root: "missing-workspace".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "wrong_root");
    assert_eq!(packet["selected"]["output_state"], "wrong_root");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("is not a directory"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!("ripr doctor --root {}", bound_arg("missing-workspace"))
    );
    assert!(
        !repo.join("missing-workspace").exists(),
        "first-pr must not create a typo root while writing a recovery packet"
    );
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn unsupported_language_root_is_no_action_not_wrong_root() -> Result<(), String> {
    // A Go repository is the right root: sending it to `--root` and
    // doctor was a loop with no exit.
    let repo = temp_repo("first-pr-go-root")?;
    let go_root = repo.join("go-service");
    fs::create_dir_all(go_root.join("pkg"))
        .map_err(|err| format!("mkdir {}: {err}", go_root.display()))?;
    fs::write(go_root.join("go.mod"), "module example.com/svc\n")
        .map_err(|err| format!("write go.mod: {err}"))?;
    fs::write(go_root.join("pkg/calc.go"), "package pkg\n")
        .map_err(|err| format!("write calc.go: {err}"))?;
    let options = FirstPrOptions {
        root: "go-service".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "no_action", "{packet}");
    assert_eq!(
        packet["selected"]["output_state"], "no_actionable_gap",
        "{packet}"
    );
    let text = packet.to_string();
    assert!(text.contains("Go (1 file(s))"), "{text}");
    assert!(!text.contains("Pass the repository root"), "{text}");
    check_first_pr(&repo, &options)?;

    // A nested Cargo crate below the Go root means `--root` should point
    // at that crate, so the recovery stays `wrong_root`.
    let nested = go_root.join("rust-core");
    fs::create_dir_all(nested.join("src"))
        .map_err(|err| format!("mkdir {}: {err}", nested.display()))?;
    fs::write(
        nested.join("Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write nested Cargo.toml: {err}"))?;
    fs::write(nested.join("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")
        .map_err(|err| format!("write nested lib.rs: {err}"))?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked", "{packet}");
    assert_eq!(packet["selected"]["state"], "wrong_root", "{packet}");
    cleanup(&repo)
}

/// #13618: a nested Python package under a TypeScript root must not turn
/// the missing-marker refusal into `wrong_root`.
#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_root_with_nested_python_package_still_names_the_missing_marker() -> Result<(), String>
{
    let repo = write_temp_root(&env::temp_dir(), "first-pr-ts-nested-python")?;
    fs::write(repo.join("package.json"), r#"{"devDependencies":{}}"#)
        .map_err(|err| format!("write package.json: {err}"))?;
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("create app: {err}"))?;
    fs::write(repo.join("app/pricing.ts"), "export const p = 1;\n")
        .map_err(|err| format!("write pricing.ts: {err}"))?;
    fs::create_dir_all(repo.join("tools/py")).map_err(|err| format!("create py: {err}"))?;
    fs::write(
        repo.join("tools/py/pyproject.toml"),
        "[project]\nname='t'\n",
    )
    .map_err(|err| format!("write pyproject: {err}"))?;
    init_git_repo_with_initial_files(
        &repo,
        &["package.json", "app/pricing.ts", "tools/py/pyproject.toml"],
    )?;
    let doctor_languages = crate::config::language_detection::detect_languages(&repo);
    assert!(
        !doctor_languages.contains(&LanguageId::Python),
        "nested package under a TS root is not Python: {doctor_languages:?}"
    );
    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(
        packet["selected"]["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    cleanup(&repo)
}

/// #10713: `doctor` detects a `package.json` + `.ts` repository as
/// TypeScript, so first-pr must not call it a wrong root or send the
/// reader back to `doctor`; it names the marker the config rules need.
#[cfg(feature = "lang-typescript")]
#[test]
fn package_json_only_typescript_root_names_the_missing_marker_not_wrong_root() -> Result<(), String>
{
    let repo = write_temp_root(&env::temp_dir(), "first-pr-package-json-only-ts")?;
    fs::write(
        repo.join("package.json"),
        r#"{"devDependencies":{"jest":"^30"}}"#,
    )
    .map_err(|err| format!("write package.json: {err}"))?;
    // Source below an undetected directory (`app/`): root-level or
    // `src/`/`test/` source with a `package.json` is detected since
    // #11336, so this is the manifest-without-marker shape that remains.
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("create app: {err}"))?;
    fs::write(
        repo.join("app/pricing.ts"),
        "export const p = (x: number) => x;\n",
    )
    .map_err(|err| format!("write pricing.ts: {err}"))?;
    fs::write(repo.join("app/pricing.test.ts"), "test('p', () => {});\n")
        .map_err(|err| format!("write pricing.test.ts: {err}"))?;
    init_git_repo_with_initial_files(
        &repo,
        &["package.json", "app/pricing.ts", "app/pricing.test.ts"],
    )?;
    let doctor_languages = crate::config::language_detection::detect_languages(&repo);
    assert!(
        doctor_languages.contains(&LanguageId::TypeScript),
        "fixture must be TypeScript to doctor: {doctor_languages:?}"
    );
    assert!(
        !detect_typescript_project(&repo),
        "package.json is not a marker"
    );

    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let selected = &packet["selected"];
    assert_eq!(packet["status"], "blocked", "{packet}");
    assert_ne!(selected["state"], "wrong_root", "{packet}");
    assert_eq!(
        selected["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    let message = selected["message"].as_str().ok_or("missing message")?;
    assert!(message.contains("add a `tsconfig.json`"), "{message}");
    // #15649: the markers the message says the root needs are every one
    // no-config detection accepts, the Deno ones included.
    assert!(
        message.contains(
            "needs a `tsconfig.json` or `jsconfig.json` or `deno.json` or `deno.jsonc` at the root"
        ),
        "{message}"
    );
    assert!(!message.contains("project marker"), "{message}");
    assert!(!message.contains("Pass the repository root"), "{message}");
    assert!(
        selected["next_command"].is_null(),
        "no doctor loop: {packet}"
    );

    // The named marker resolves it: the same root now takes the
    // TypeScript route instead of the marker refusal.
    fs::write(repo.join("tsconfig.json"), "{}\n")
        .map_err(|err| format!("write tsconfig.json: {err}"))?;
    // Pin the exact post-marker state reachable by reading the code: the
    // marker makes `detect_typescript_project` true, so the root
    // preflight recovers nothing and hands the root on to the
    // TypeScript route. (Not compiled or run in the authoring sandbox.)
    assert!(
        detect_typescript_project(&repo),
        "tsconfig.json is a marker"
    );
    assert!(
        root_preflight_recovery(&repo, &options).is_none(),
        "marker present: no root-level refusal"
    );
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_ne!(
        packet["selected"]["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    assert_ne!(packet["selected"]["state"], "wrong_root", "{packet}");
    cleanup(&repo)
}

/// #15654: the missing-marker refusal needs a root that no-config detection
/// does not select. TypeScript source below `src/` selects it with no marker
/// and no `package.json`, so first-pr hands that root to the TypeScript
/// route and never names the missing marker.
#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_source_under_src_root_is_accepted_without_a_marker() -> Result<(), String> {
    let repo = write_temp_root(&env::temp_dir(), "first-pr-ts-src-only")?;
    fs::create_dir_all(repo.join("src")).map_err(|err| format!("create src: {err}"))?;
    fs::write(
        repo.join("src/main.ts"),
        "export const p = (x: number) => x;\n",
    )
    .map_err(|err| format!("write main.ts: {err}"))?;
    init_git_repo_with_initial_files(&repo, &["src/main.ts"])?;
    let doctor_languages = crate::config::language_detection::detect_languages(&repo);
    assert!(
        doctor_languages.contains(&LanguageId::TypeScript),
        "fixture must be TypeScript to doctor: {doctor_languages:?}"
    );
    assert!(
        detect_typescript_project(&repo),
        "TypeScript source below src selects the adapter"
    );
    let options = FirstPrOptions::default();
    assert!(
        root_preflight_recovery(&repo, &options).is_none(),
        "no-config detection selects the root: no root-level refusal"
    );
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_ne!(
        packet["selected"]["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    assert_ne!(packet["selected"]["state"], "wrong_root", "{packet}");
    cleanup(&repo)
}

/// #10713: a JavaScript-only root (no `package.json`, no TypeScript) is
/// told to add `jsconfig.json`, not `tsconfig.json`.
#[cfg(feature = "lang-typescript")]
#[test]
fn javascript_only_root_names_jsconfig_marker() -> Result<(), String> {
    let repo = write_temp_root(&env::temp_dir(), "first-pr-js-only")?;
    fs::write(repo.join("index.js"), "module.exports = (x) => x;\n")
        .map_err(|err| format!("write index.js: {err}"))?;
    init_git_repo_with_initial_files(&repo, &["index.js"])?;
    let doctor_languages = crate::config::language_detection::detect_languages(&repo);
    assert!(
        doctor_languages.contains(&LanguageId::JavaScript),
        "fixture must be JavaScript to doctor: {doctor_languages:?}"
    );
    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let selected = &packet["selected"];
    assert_eq!(
        selected["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    let message = selected["message"].as_str().ok_or("missing message")?;
    assert!(message.contains("add a `jsconfig.json`"), "{message}");
    cleanup(&repo)
}

/// #10713: a root `doctor` also detects as Python keeps `wrong_root`
/// even with a `package.json` (likely tooling), not the TypeScript hint.
#[cfg(feature = "lang-typescript")]
#[test]
fn python_root_with_package_json_keeps_wrong_root() -> Result<(), String> {
    let repo = write_temp_root(&env::temp_dir(), "first-pr-python-package-json")?;
    fs::write(repo.join("package.json"), "{}")
        .map_err(|err| format!("write package.json: {err}"))?;
    fs::create_dir_all(repo.join("scripts")).map_err(|err| format!("mkdir scripts: {err}"))?;
    fs::write(repo.join("scripts/app.py"), "def f():\n    return 1\n")
        .map_err(|err| format!("write app.py: {err}"))?;
    init_git_repo_with_initial_files(&repo, &["package.json", "scripts/app.py"])?;
    let doctor_languages = crate::config::language_detection::detect_languages(&repo);
    assert!(
        doctor_languages.contains(&LanguageId::Python),
        "fixture must be Python to doctor: {doctor_languages:?}"
    );
    assert!(!detect_python_project(&repo), "shallow Python only");
    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "wrong_root", "{packet}");
    assert_ne!(
        packet["selected"]["reason_code"], "typescript_project_marker_missing",
        "{packet}"
    );
    cleanup(&repo)
}

#[test]
fn non_cargo_root_writes_workspace_recovery_packet_to_invocation_root() -> Result<(), String> {
    let repo = temp_repo("first-pr-not-cargo-root")?;
    let non_workspace = repo.join("not-workspace");
    fs::create_dir_all(&non_workspace)
        .map_err(|err| format!("mkdir {}: {err}", non_workspace.display()))?;
    let options = FirstPrOptions {
        root: "not-workspace".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "wrong_root");
    assert_eq!(packet["selected"]["output_state"], "wrong_root");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Cargo.toml is missing"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!("ripr doctor --root {}", bound_arg("not-workspace"))
    );
    assert!(
        !non_workspace.join(DEFAULT_OUT_DIR).exists(),
        "first-pr must not write recovery artifacts under a non-Cargo root"
    );
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn non_git_root_writes_recovery_packet() -> Result<(), String> {
    let repo = temp_cargo_root_outside_repo("first-pr-not-git")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let ceiling = repo.parent().map(Path::to_path_buf);
    let options = FirstPrOptions {
        git_ceiling: ceiling,
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("not a git worktree"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!("ripr doctor --root {}", bound_arg("."))
    );
    cleanup(&repo)
}

#[test]
fn missing_git_base_writes_recovery_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-base")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions {
        base: "origin/missing-base".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("origin/missing-base"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!(
            "git -C {} fetch origin -- {}",
            bound_arg("."),
            shell_arg("+refs/heads/missing-base:refs/remotes/origin/missing-base")
        )
    );
    cleanup(&repo)
}

#[test]
fn check_first_pr_rejects_stale_git_preflight_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-check-stale-git-preflight")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    run_git_setup(&repo, &["update-ref", "-d", "refs/remotes/origin/main"])?;
    let err = match check_first_pr(&repo, &options) {
        Ok(()) => return Err("check mode accepted stale git preflight state".to_string()),
        Err(err) => err,
    };
    assert!(
        err.contains("stale for current root/git preflight"),
        "unexpected check error: {err}"
    );
    cleanup(&repo)
}

#[test]
fn write_first_pr_records_producing_ripr_version() -> Result<(), String> {
    let repo = temp_repo("first-pr-records-version")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["ripr_version"], producing_ripr_version());
    check_first_pr(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn first_pr_check_refuses_relocated_context_with_old_root_decoy() -> Result<(), String> {
    let parent = write_temp_root(&env::temp_dir(), "first-pr-relocation")?;
    let original = write_temp_cargo_root(&parent, "original café's root")?;
    init_git_repo(&original)?;
    let moved = parent.join("moved café's root");
    let mut ledger = ledger_with_repairable_gap();
    ledger["records"][0]["verification_commands"] = json!(["git rev-parse --show-toplevel"]);
    ledger["records"][0]["receipt_command"] = json!("git status --porcelain");
    write_json(&original.join(DEFAULT_GAP_LEDGER), ledger)?;
    let mut args = first_pr_args(&crate::output::path::human_path(&original), "proof packet");
    // The public consumer runs from the test runner's foreign CWD, without
    // changing process-global CWD or rewriting carried commands in a helper.
    first_pr(&args)?;
    args.push("--check".to_string());
    first_pr(&args)?;
    let json = original.join("proof packet").join(START_HERE_JSON);
    let markdown = original.join("proof packet").join(START_HERE_MD);
    let before_json = fs::read(&json).map_err(|error| error.to_string())?;
    let before_markdown = fs::read(&markdown).map_err(|error| error.to_string())?;
    let before_packet = read_packet(&json)?;
    assert_eq!(before_packet["selected"]["state"], "top_gap");
    assert!(before_packet["selected"]["command_context"]["verify"]["bash"].is_string());

    fs::rename(&original, &moved).map_err(|error| format!("move selected root: {error}"))?;
    fs::create_dir_all(&original).map_err(|error| error.to_string())?;
    fs::write(
        original.join("Cargo.toml"),
        "[package]\nname = \"decoy\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    init_git_repo(&original)?;
    assert_ne!(
        original.canonicalize().map_err(|error| error.to_string())?,
        moved.canonicalize().map_err(|error| error.to_string())?
    );
    args[1] = crate::output::path::human_path(&moved);
    let error = first_pr(&args)
        .err()
        .ok_or("check accepted relocated context")?;
    assert!(
        error.contains("command context is stale or unavailable"),
        "{error}"
    );
    assert!(error.contains("different repository directory"), "{error}");
    // The command names the folder's full path, also when the caller gave a
    // Windows short name such as `RUNNER~1`.
    let named_root =
        crate::output::path::human_path(&moved.canonicalize().map_err(|error| error.to_string())?);
    assert!(
        error.contains(&format!("--root {}", shell_arg(&named_root))),
        "{error}"
    );
    assert!(
        error.contains(&shell_arg(&crate::output::path::human_path(
            &moved.join("proof packet")
        ))),
        "{error}"
    );
    let moved_json = moved.join("proof packet").join(START_HERE_JSON);
    assert_eq!(
        fs::read(&moved_json).map_err(|error| error.to_string())?,
        before_json
    );
    assert_eq!(
        fs::read(moved.join("proof packet").join(START_HERE_MD))
            .map_err(|error| error.to_string())?,
        before_markdown
    );
    assert!(
        !original.join("proof packet").exists(),
        "check wrote into old-root decoy"
    );

    args.pop();
    first_pr(&args)?;
    args.push("--check".to_string());
    first_pr(&args)?;
    let refreshed = read_packet(&moved_json)?;
    assert_eq!(
        refreshed["selected"]["verify_command"],
        before_packet["selected"]["verify_command"]
    );
    assert_eq!(
        refreshed["selected"]["receipt_command"],
        before_packet["selected"]["receipt_command"]
    );
    assert_eq!(
        refreshed["selected"]["gap_id"],
        before_packet["selected"]["gap_id"]
    );
    assert_ne!(
        refreshed["selected"]["command_context"]["cwd"],
        before_packet["selected"]["command_context"]["cwd"]
    );
    cleanup(&parent)
}

#[cfg(unix)]
#[test]
fn first_pr_refresh_preserves_symlink_parent_selected_root() -> Result<(), String> {
    let parent = write_temp_root(&env::temp_dir(), "first-pr-refresh-alias")?;
    let selected = write_temp_cargo_root(&parent, "selected")?;
    let decoy = write_temp_cargo_root(&parent, "decoy")?;
    init_git_repo(&selected)?;
    init_git_repo(&decoy)?;
    fs::create_dir(selected.join("child")).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(selected.join("child"), decoy.join("alias"))
        .map_err(|error| error.to_string())?;
    let alias = decoy.join("alias/..");
    let physical = selected.canonicalize().map_err(|error| error.to_string())?;
    assert_eq!(
        alias.canonicalize().map_err(|error| error.to_string())?,
        physical
    );
    assert_ne!(
        decoy.canonicalize().map_err(|error| error.to_string())?,
        physical
    );
    write_json(
        &selected.join(DEFAULT_GAP_LEDGER),
        ledger_with_repairable_gap(),
    )?;
    fs::write(decoy.join("sentinel"), b"decoy must remain unchanged")
        .map_err(|error| error.to_string())?;
    let mut args = first_pr_args(&crate::output::path::human_path(&alias), "proof packet");
    first_pr(&args)?;
    let path = selected.join("proof packet").join(START_HERE_JSON);
    let markdown = selected.join("proof packet").join(START_HERE_MD);
    let mut stale = read_packet(&path)?;
    stale["selected"]["command_context"]["cwd"] = json!(crate::output::path::human_path(&decoy));
    write_json(&path, stale)?;
    let before = fs::read(&path).map_err(|error| error.to_string())?;
    let before_md = fs::read(&markdown).map_err(|error| error.to_string())?;
    args.push("--check".into());
    let error = first_pr(&args)
        .err()
        .ok_or("accepted stale decoy context")?;
    assert!(error.contains("different repository directory"), "{error}");
    let expected_root = crate::output::path::human_path(&physical);
    let alias_options = FirstPrOptions {
        root: crate::output::path::human_path(&alias),
        ..FirstPrOptions::default()
    };
    assert_eq!(
        alias_options.anchored_arg("artifact.json"),
        shell_arg(&crate::output::path::human_path(
            &physical.join("artifact.json")
        ))
    );
    let generated = check_output_gap_ledger_command(&alias_options, true, true);
    assert!(
        generated.contains(&format!("--root {}", shell_arg(&expected_root))),
        "{generated}"
    );
    for artifact in [DEFAULT_CHECK_OUTPUT, DEFAULT_GAP_LEDGER] {
        assert!(
            generated.contains(&shell_arg(&crate::output::path::human_path(
                &physical.join(artifact)
            ))),
            "{generated}"
        );
    }
    assert!(
        !generated.contains(&crate::output::path::human_path(&decoy)),
        "{generated}"
    );
    assert_eq!(
        alias_options.anchored_arg(&expected_root),
        shell_arg(&expected_root)
    );
    let refresh = first_pr_write_command(
        &FirstPrOptions {
            root: expected_root.clone(),
            base: "HEAD".into(),
            base_explicit: true,
            ..FirstPrOptions::default()
        },
        &alias.join("proof packet"),
        false,
    );
    assert!(error.contains(&format!("rerun `{refresh}`")), "{error}");
    assert_eq!(fs::read(&path).map_err(|error| error.to_string())?, before);
    assert_eq!(
        fs::read(&markdown).map_err(|error| error.to_string())?,
        before_md
    );
    // Exercise the public write/check consumer with the exact emitted root
    // and output arguments; this is not a shell replay of the recovery text.
    args = first_pr_args(
        &expected_root,
        &crate::output::path::human_path(&alias.join("proof packet")),
    );
    first_pr(&args)?;
    args.push("--check".into());
    first_pr(&args)?;
    assert_eq!(
        read_packet(&path)?["selected"]["command_context"]["cwd"],
        json!(expected_root)
    );
    assert_eq!(
        fs::read(decoy.join("sentinel")).map_err(|error| error.to_string())?,
        b"decoy must remain unchanged"
    );
    assert!(!decoy.join("proof packet").exists());
    cleanup(&parent)
}

#[cfg(unix)]
#[test]
fn first_pr_check_accepts_existing_newline_root_with_withheld_forms() -> Result<(), String> {
    let parent = write_temp_root(&env::temp_dir(), "first-pr-newline")?;
    let repo = write_temp_cargo_root(&parent, "selected\nroot")?;
    init_git_repo(&repo)?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let mut args = first_pr_args(&crate::output::path::human_path(&repo), "proof packet");
    first_pr(&args)?;
    let path = repo.join("proof packet").join(START_HERE_JSON);
    let packet = read_packet(&path)?;
    let context = &packet["selected"]["command_context"];
    assert!(context["cwd"].as_str().ok_or("missing cwd")?.contains('\n'));
    for step in ["verify", "receipt"] {
        assert!(context[step]["bash"].is_null());
        assert!(context[step]["powershell"].is_null());
        assert!(
            context[step]["recovery"]
                .as_str()
                .ok_or("missing recovery")?
                .contains("multiline")
        );
    }
    args.push("--check".into());
    first_pr(&args)?;
    assert_eq!(read_packet(&path)?, packet);
    let mut invalid = packet.clone();
    invalid["selected"]["command_context"]["verify"]["bash"] = json!("git status");
    write_json(&path, invalid.clone())?;
    let error = first_pr(&args)
        .err()
        .ok_or("accepted multiline root with shell form")?;
    assert!(error.contains("requires withheld shell forms"), "{error}");
    assert_eq!(read_packet(&path)?, invalid);
    cleanup(&parent)
}

#[test]
fn first_pr_check_refuses_invalid_context_and_preserves_legacy() -> Result<(), String> {
    let repo = temp_repo("first-pr-context-legacy")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let mut args = first_pr_args(&crate::output::path::human_path(&repo), "proof packet");
    first_pr(&args)?;
    args.push("--check".to_string());
    let path = repo.join("proof packet").join(START_HERE_JSON);
    let packet = read_packet(&path)?;
    for (field, invalid, reason) in [
        ("cwd", Value::Null, "no available repository directory"),
        ("cwd", json!("."), "not a bounded absolute path"),
        (
            "cwd",
            json!(format!("{}\n", crate::output::path::human_path(&repo))),
            "multiline directory requires withheld shell forms",
        ),
        (
            "cwd",
            json!(crate::output::path::human_path(&repo.join("missing-root"))),
            "context directory is unavailable",
        ),
        (
            "authority",
            json!("execution_allowed"),
            "missing or invalid display authority",
        ),
    ] {
        // Change only the named predicate. Valid producer form objects
        // must not let shape refusal mask a missing cwd/authority guard.
        let mut altered = packet.clone();
        altered["selected"]["command_context"][field] = invalid;
        write_json(&path, altered)?;
        let before = fs::read(&path).map_err(|error| error.to_string())?;
        let error = first_pr(&args)
            .err()
            .ok_or("check accepted invalid context")?;
        assert!(error.contains(reason), "{field}: {error}");
        assert_eq!(
            fs::read(&path).map_err(|error| error.to_string())?,
            before,
            "check rewrote refused context"
        );
    }
    for step in ["verify", "receipt"] {
        for invalid in [
            None,
            Some(Value::Null),
            Some(json!("not an object")),
            Some(json!({})),
            Some(json!({"bash": 7, "powershell": null, "recovery": null})),
        ] {
            let mut altered = packet.clone();
            let context = altered["selected"]["command_context"]
                .as_object_mut()
                .ok_or("context missing")?;
            if let Some(invalid) = invalid {
                context.insert(step.to_string(), invalid);
            } else {
                context.remove(step);
            }
            write_json(&path, altered)?;
            let error = first_pr(&args)
                .err()
                .ok_or("check accepted malformed command forms")?;
            assert!(error.contains(&format!("context {step}")), "{error}");
        }
    }
    let mut unavailable = packet.clone();
    for step in ["verify", "receipt"] {
        unavailable["selected"]["command_context"][step] =
            json!({"bash": null, "powershell": null, "recovery": "form unavailable"});
    }
    write_json(&path, unavailable.clone())?;
    first_pr(&args)?;
    assert_eq!(read_packet(&path)?, unavailable, "check rewrote null forms");
    let mut legacy = packet;
    legacy["selected"]
        .as_object_mut()
        .ok_or("selected object missing")?
        .remove("command_context");
    write_json(&path, legacy.clone())?;
    first_pr(&args)?;
    assert_eq!(read_packet(&path)?, legacy, "check rewrote legacy packet");
    cleanup(&repo)
}

#[cfg(unix)]
#[test]
fn first_pr_check_accepts_context_for_same_physical_root_alias() -> Result<(), String> {
    let parent = write_temp_root(&env::temp_dir(), "first-pr-context-alias")?;
    let repo = write_temp_cargo_root(&parent, "physical")?;
    init_git_repo(&repo)?;
    let alias = parent.join("alias");
    std::os::unix::fs::symlink(&repo, &alias).map_err(|error| error.to_string())?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let mut args = first_pr_args(&crate::output::path::human_path(&repo), "proof packet");
    first_pr(&args)?;
    args[1] = crate::output::path::human_path(&alias);
    args.push("--check".to_string());
    first_pr(&args)?;
    let path = repo.join("proof packet").join(START_HERE_JSON);
    let mut packet = read_packet(&path)?;
    packet["selected"]["command_context"]["cwd"] = json!(crate::output::path::human_path(&alias));
    write_json(&path, packet.clone())?;
    first_pr(&args)?;
    assert_eq!(read_packet(&path)?, packet);
    cleanup(&parent)
}

#[test]
fn check_first_pr_rejects_missing_ripr_version() -> Result<(), String> {
    let repo = temp_repo("first-pr-check-missing-version")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let json_path = repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON);
    let mut packet = read_packet(&json_path)?;
    packet
        .as_object_mut()
        .ok_or_else(|| "packet is not an object".to_string())?
        .remove("ripr_version");
    write_json(&json_path, packet)?;
    let err = match check_first_pr(&repo, &options) {
        Ok(()) => {
            return Err("check mode accepted a packet with no ripr_version".to_string());
        }
        Err(err) => err,
    };
    assert!(
        err.contains("stale_evidence") && err.contains("missing ripr_version"),
        "unexpected check error: {err}"
    );
    assert!(
        err.contains("ripr first-pr") && err.contains("before relying on it"),
        "refresh command missing: {err}"
    );
    cleanup(&repo)
}

#[test]
fn check_first_pr_rejects_other_ripr_version() -> Result<(), String> {
    let repo = temp_repo("first-pr-check-other-version")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let json_path = repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON);
    let mut packet = read_packet(&json_path)?;
    let recorded = if producing_ripr_version() == "0.10.0" {
        "0.9.0"
    } else {
        "0.10.0"
    };
    packet["ripr_version"] = json!(recorded);
    write_json(&json_path, packet)?;
    let err = match check_first_pr(&repo, &options) {
        Ok(()) => {
            return Err("check mode accepted a packet from another ripr".to_string());
        }
        Err(err) => err,
    };
    assert!(
        err.contains("stale_evidence")
            && err.contains(recorded)
            && err.contains(producing_ripr_version()),
        "unexpected check error: {err}"
    );
    assert!(
        err.contains("ripr first-pr") && err.contains("before relying on it"),
        "refresh command missing: {err}"
    );
    cleanup(&repo)
}

#[test]
fn missing_plain_git_base_writes_fetch_all_recovery_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-plain-base")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions {
        base: "missing-base".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("missing-base"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!("git -C {} fetch --all --prune", bound_arg("."))
    );
    cleanup(&repo)
}

#[test]
fn shallow_range_without_merge_base_points_at_unshallow() -> Result<(), String> {
    // #4538: a PR-style shallow fetch has both tips but no merge base.
    // The next command must be the unshallow repair, not the same
    // failing `git diff`.
    let origin = temp_repo("first-pr-shallow-origin")?;
    run_git_setup(&origin, &["checkout", "-q", "-b", "feature"])?;
    run_git_setup(&origin, &["commit", "-q", "--allow-empty", "-m", "feature"])?;
    run_git_setup(&origin, &["checkout", "-q", "-"])?;
    run_git_setup(
        &origin,
        &["commit", "-q", "--allow-empty", "-m", "main moves"],
    )?;
    let shallow = write_temp_root(&env::temp_dir(), "first-pr-shallow-clone")?;
    // `file://` keeps `--depth` honored (a plain path uses the local
    // transport); a Windows drive path needs the third slash.
    let origin_path = origin.display().to_string().replace('\\', "/");
    let url = if origin_path.starts_with('/') {
        format!("file://{origin_path}")
    } else {
        format!("file:///{origin_path}")
    };
    run_git_setup(&shallow, &["init", "-q"])?;
    run_git_setup(&shallow, &["remote", "add", "origin", &url])?;
    run_git_setup(
        &shallow,
        &[
            "fetch",
            "-q",
            "--depth=1",
            "origin",
            "+refs/heads/feature:refs/remotes/origin/feature",
            "+HEAD:refs/remotes/origin/main",
        ],
    )?;
    run_git_setup(&shallow, &["checkout", "-q", "--detach", "origin/feature"])?;
    write_json(
        &shallow.join(DEFAULT_GAP_LEDGER),
        ledger_with_repairable_gap(),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&shallow, &options)?;
    let packet = read_packet(&shallow.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    let message = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("no merge base")
            && message.contains("shallow clone")
            && message.contains("fetch-depth: 0"),
        "unexpected message: {message}"
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!("git -C {} fetch --unshallow", bound_arg("."))
    );
    cleanup(&shallow)?;
    cleanup(&origin)
}

#[test]
fn shallow_checkout_without_the_base_branch_points_at_fetch_depth() -> Result<(), String> {
    // A default `actions/checkout` (fetch-depth 1) fetches only the head
    // commit, so `origin/main` does not exist at all. A one-branch fetch
    // is not the repair; the checkout setting and a deep fetch of the
    // base branch are. The full-clone twin above keeps the plain fetch advice.
    let origin = temp_repo("first-pr-shallow-nobase-origin")?;
    run_git_setup(&origin, &["branch", "-M", "main"])?;
    run_git_setup(&origin, &["checkout", "-q", "-b", "feature"])?;
    run_git_setup(&origin, &["commit", "-q", "--allow-empty", "-m", "feature"])?;
    let shallow = write_temp_root(&env::temp_dir(), "first-pr-shallow-nobase-clone")?;
    let origin_path = origin.display().to_string().replace('\\', "/");
    let url = if origin_path.starts_with('/') {
        format!("file://{origin_path}")
    } else {
        format!("file:///{origin_path}")
    };
    run_git_setup(&shallow, &["init", "-q"])?;
    run_git_setup(&shallow, &["remote", "add", "origin", &url])?;
    run_git_setup(
        &shallow,
        &[
            "fetch",
            "-q",
            "--depth=1",
            "origin",
            "+refs/heads/feature:refs/remotes/origin/feature",
        ],
    )?;
    run_git_setup(&shallow, &["checkout", "-q", "--detach", "origin/feature"])?;
    write_json(
        &shallow.join(DEFAULT_GAP_LEDGER),
        ledger_with_repairable_gap(),
    )?;
    let options = FirstPrOptions {
        base: "origin/main".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&shallow, &options)?;
    let packet = read_packet(&shallow.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    let message = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("does not resolve to a commit")
            && message.contains("shallow clone")
            && message.contains("fetch-depth: 0")
            && message.contains("usually means")
            && message.contains("spelling")
            && !message.contains("was never fetched"),
        "unexpected message: {message}"
    );
    let refspec = "+refs/heads/main:refs/remotes/origin/main";
    assert_eq!(
        packet["selected"]["next_command"],
        format!(
            "git -C {} fetch --unshallow origin -- {}",
            bound_arg("."),
            shell_arg(refspec)
        )
    );
    // Precondition, then the advertised repair on this very single-branch
    // depth-1 clone.
    if git_rev_exists(&shallow, "origin/main")? {
        return Err("fixture must start without origin/main".to_string());
    }
    run_git_setup(&shallow, &["fetch", "-q", "--unshallow", "origin", refspec])?;
    if !git_rev_exists(&shallow, "origin/main")? {
        return Err("the advertised fetch did not create origin/main".to_string());
    }
    cleanup(&shallow)?;
    cleanup(&origin)
}

#[test]
fn missing_git_head_writes_recovery_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-head")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    let options = FirstPrOptions {
        head: "missing-head".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("missing-head"))
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!(
            "git -C {} rev-parse --verify {}",
            bound_arg("."),
            shell_arg("missing-head^{commit}")
        )
    );
    cleanup(&repo)
}

#[test]
fn unrelated_git_range_writes_recovery_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-unrelated-range")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    run_git_setup(&repo, &["checkout", "--orphan", "unrelated"])?;
    run_git_setup(&repo, &["commit", "--allow-empty", "-m", "unrelated"])?;
    let options = FirstPrOptions {
        head: "unrelated".to_string(),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(
        packet["selected"]["message"].as_str().is_some_and(
            |message| message.contains("origin/main...unrelated")
                // #4538: the cause is named, and a full clone is not
                // diagnosed as shallow.
                && message.contains("unrelated histories")
                && !message.contains("shallow clone")
        )
    );
    assert_eq!(
        packet["selected"]["next_command"],
        format!(
            "git -C {} diff --name-only --no-ext-diff origin/main...unrelated",
            bound_arg(".")
        )
    );
    cleanup(&repo)
}

#[test]
fn malformed_gap_ledger_writes_blocked_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-malformed")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let parent = ledger
        .parent()
        .ok_or_else(|| "ledger path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
    fs::write(&ledger, "{not-json").map_err(|err| format!("write {}: {err}", ledger.display()))?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "malformed_artifact");
    assert_eq!(packet["selected"]["output_state"], "malformed_artifact");
    cleanup(&repo)
}

#[test]
fn stale_gap_ledger_suppresses_repair_selection() -> Result<(), String> {
    let repo = temp_repo("first-pr-stale")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut value = ledger_with_repairable_gap();
    value["status"] = json!("stale");
    write_json(&ledger, value)?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "stale_artifact");
    assert_eq!(packet["selected"]["output_state"], "stale_evidence");
    assert!(
        packet["selected"]["next_command"]
            .as_str()
            .is_some_and(|command| command.contains("ripr reports gap-ledger"))
    );
    cleanup(&repo)
}

#[test]
fn wrong_root_gap_ledger_suppresses_repair_selection() -> Result<(), String> {
    let repo = temp_repo("first-pr-wrong-root")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut value = ledger_with_repairable_gap();
    value["root"] = json!("other-workspace");
    write_json(&ledger, value)?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "wrong_root");
    assert_eq!(packet["selected"]["output_state"], "wrong_root");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("other-workspace"))
    );
    cleanup(&repo)
}

#[test]
fn timeout_gap_ledger_writes_retry_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-timeout")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut value = ledger_with_repairable_gap();
    value["status"] = json!("timeout");
    write_json(&ledger, value)?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "timeout");
    assert_eq!(packet["selected"]["output_state"], "timeout_partial");
    assert!(
        packet["selected"]["next_command"]
            .as_str()
            .is_some_and(|command| command.contains("ripr reports gap-ledger"))
    );
    cleanup(&repo)
}

#[test]
fn blocked_gap_ledger_writes_retry_packet() -> Result<(), String> {
    let repo = temp_repo("first-pr-blocked-ledger")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    write_json(
        &ledger,
        json!({
            "schema_version": "0.1",
            "kind": "gap_decision_ledger",
            "status": "blocked",
            "warnings": ["read missing.json failed: not found"],
            "summary": {"records_total": 0},
            "records": []
        }),
    )?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert_eq!(packet["selected"]["output_state"], "missing_artifacts");
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("read missing.json failed"))
    );
    // The ledger could not use its input, so the retry regenerates that
    // input first; rerunning the ledger alone reproduced the blocked state
    // (onboarding re-walk 4, an empty repo-exposure file).
    let next = packet["selected"]["next_command"]
        .as_str()
        .unwrap_or_default();
    let (input, ledger) = next.split_once(" && ").unwrap_or_default();
    // #4287: both halves bind the same root, so `--root` never stays
    // `.` beside anchored paths.
    let exposure = anchored_redirect_target(".", DEFAULT_REPO_EXPOSURE);
    let bound = bound_arg(".");
    assert!(
        input
            == format!(
                "ripr check --root {bound} --mode instant --format repo-exposure-json > {exposure}"
            ),
        "{next}"
    );
    // The ledger half reads the file the first half wrote and writes where
    // first-pr resolves the ledger, both anchored at --root.
    assert!(
        ledger
            == format!(
                "ripr reports gap-ledger --root {bound} --repo-exposure {exposure} --out {} --out-md {}",
                anchored_redirect_target(".", DEFAULT_GAP_LEDGER),
                anchored_redirect_target(".", &with_extension(DEFAULT_GAP_LEDGER, "md"))
            ),
        "{next}"
    );
    cleanup(&repo)
}

#[test]
fn empty_diff_gap_ledger_is_schema_valid_no_action() -> Result<(), String> {
    let repo = temp_repo("first-pr-empty-diff")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    write_json(
        &ledger,
        json!({
            "schema_version": "0.1",
            "kind": "gap_decision_ledger",
            "status": "empty_diff",
            "inputs": {"source_kind": "repo_exposure"},
            "summary": {"records_total": 0},
            "records": []
        }),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let markdown = fs::read_to_string(repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD))
        .map_err(|err| format!("read start-here markdown: {err}"))?;
    assert_eq!(packet["status"], "no_action");
    assert_eq!(packet["selected"]["state"], "empty_diff");
    assert_eq!(packet["selected"]["output_state"], "clean");
    assert_eq!(packet["selected"]["records_total"], 0);
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(
        summary.contains("Reason: The PR diff is empty, so no repairable Rust gap was selected.")
    );
    assert!(!summary.contains("not_applicable"));
    assert!(markdown.contains("## Start Here"));
    assert!(markdown.contains("- State: `empty_diff`"));
    // Default options run with preflight off, so no preflight gate
    // applies and the plain stop line renders unchanged.
    assert!(markdown.contains("- Safe next action: stop on no-action"));
    assert!(!markdown.contains("## Blocked"));
    cleanup(&repo)
}

/// #7372: the no-action/empty-diff headline must not declare "stop on
/// no-action" while the packet's own preflight reports needs_attention
/// (the empty-`base..head` local-checkout case); with a ready preflight
/// the stop language is unchanged.
#[test]
fn no_action_headline_defers_to_needs_attention_preflight() -> Result<(), String> {
    let packet_for = |preflight_status: &str| {
        json!({
            "status": "no_action",
            "selected": {
                "state": "no_action",
                "output_state": "no_actionable_gap",
                "reason": "No repairable PR-local Rust gap was selected."
            },
            "preflight": {"status": preflight_status, "mode": "write", "checks": []}
        })
    };
    let watched = render_start_here_markdown(&packet_for("needs_attention"));
    assert!(
        watched.contains("preflight below reports `needs_attention`"),
        "{watched}"
    );
    assert!(
        !watched.contains("- Safe next action: stop on no-action"),
        "{watched}"
    );
    let summary = start_here_cli_summary(
        &packet_for("needs_attention"),
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(
        summary.contains("resolve the preflight needs-attention items"),
        "{summary}"
    );

    let ready = render_start_here_markdown(&packet_for("ready"));
    assert!(
        ready.contains("- Safe next action: stop on no-action"),
        "{ready}"
    );
    let ready_summary = start_here_cli_summary(
        &packet_for("ready"),
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(
        ready_summary.contains("no repair action selected; inspect supporting evidence"),
        "{ready_summary}"
    );
    Ok(())
}

#[test]
fn no_repairable_gap_is_advisory_no_action() -> Result<(), String> {
    let repo = temp_repo("first-pr-no-action")?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    write_json(
        &ledger,
        json!({
            "schema_version": "0.1",
            "inputs": {"source_kind": "repo_exposure"},
            "records": [
                {
                    "gap_id": "gap:report-only",
                    "language": "rust",
                    "language_status": "stable",
                    "scope": "pr_local",
                    "gap_state": "report_only",
                    "policy_state": "not_policy_targeted",
                    "repairability": "analyzer_limitation"
                }
            ]
        }),
    )?;
    // Current review cards were read and none carries a repair start, so
    // no-action is a verdict on evidence first-pr actually saw.
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "no_action");
    assert_eq!(packet["selected"]["state"], "no_action");
    assert_eq!(packet["selected"]["output_state"], "no_actionable_gap");
    // #16230: no-action names the changed-line route instead of reading as
    // "the change is tested".
    let reason = packet["selected"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("This is not a statement that the change is tested: `ripr check --root ")
            && reason.contains("can still list changed-line findings that have no repair start"),
        "{packet}"
    );
    cleanup(&repo)
}

#[test]
fn no_action_check_binds_the_consumed_ledger_bytes() -> Result<(), String> {
    let repo = temp_repo("first-pr-no-action-ledger-binding")?;
    let ledger_path = repo.join(DEFAULT_GAP_LEDGER);
    let ledger = json!({
        "schema_version": "0.1",
        "inputs": {"source_kind": "repo_exposure"},
        "records": [{"gap_id": "gap:report-only", "language": "rust", "language_status": "stable", "scope": "pr_local", "gap_state": "report_only", "policy_state": "not_policy_targeted", "repairability": "analyzer_limitation"}]
    });
    write_json(&ledger_path, ledger.clone())?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "no_action", "{packet}");
    assert!(
        packet["inputs"]["gap_ledger_sha256"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:"))
    );
    check_first_pr(&repo, &options)?;
    let mut replacement = ledger;
    replacement["replacement"] = json!(true);
    write_json(&ledger_path, replacement)?;
    let error = match check_first_pr(&repo, &options) {
        Ok(()) => {
            return Err("replacement must not validate an older no-action packet".to_string());
        }
        Err(error) => error,
    };
    assert!(error.contains("stale_evidence"), "{error}");
    cleanup(&repo)
}

#[test]
fn check_output_no_action_keeps_unavailable_and_source_identity_explicit() -> Result<(), String> {
    let root = temp_repo("first-pr-check-no-action-subject")?;
    let other = temp_repo("first-pr-check-no-action-other")?;
    let options = FirstPrOptions {
        root: root.to_string_lossy().into_owned(),
        check_output: Some(other.join("foreign.json").to_string_lossy().into_owned()),
        ..FirstPrOptions::default()
    };
    let input = json!({
        "inputs": {"source_kind": "check_output", "records": options.check_output.clone()},
        "input_root": other.to_string_lossy(),
        "source_subject_unavailable": "input_source_subject_incomplete",
        "records": []
    });
    let wrong = unbound_no_action_limit(&input, &root, &options)
        .ok_or("check output needs admission")?
        .to_json();
    assert_eq!(wrong["output_state"], "wrong_root", "{wrong}");
    assert_eq!(wrong["reason_code"], "check_output_wrong_root");
    let command = wrong["next_command"].as_str().ok_or("missing recovery")?;
    assert!(command.contains("--worktree"), "{command}");
    assert!(command.contains("--format human-full"), "{command}");
    assert!(
        !command.contains('>'),
        "inspection must not redirect: {command}"
    );
    assert!(
        !command.contains("foreign.json"),
        "foreign input must not be overwritten: {command}"
    );

    // #17618: a `.` producer root (a check run without `--root`) stays
    // refused, under its own reason, with a JSON recovery that writes a fresh
    // check into first-pr's output directory and passes it back. It never
    // names the supplied input, and it is not the human-full inspection,
    // which cannot be passed to `--check-output`.
    let mut dotted = input.clone();
    dotted["input_root"] = json!(".");
    let selected = unbound_no_action_limit(&dotted, &root, &options)
        .ok_or("check output needs admission")?
        .to_json();
    assert_eq!(selected["state"], "blocked_artifact", "{selected}");
    assert_eq!(selected["reason_code"], "check_output_relative_root");
    let message = selected["message"].as_str().ok_or("missing message")?;
    assert!(message.contains("records its root as `.`"), "{message}");
    let command = selected["next_command"]
        .as_str()
        .ok_or("missing recovery")?;
    assert!(
        command.starts_with("ripr check --root ")
            && command.contains(" --json > ")
            && command.contains("/target/ripr/reports/check.json && ripr first-pr --root ")
            && command.ends_with("/target/ripr/reports/check.json"),
        "{command}"
    );
    assert!(!command.contains("human-full"), "{command}");
    assert!(!command.contains("foreign.json"), "{command}");
    // When the supplied input already is that slot, the recovery writes a
    // sibling so it never overwrites the file it refuses.
    let in_slot = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..options.clone()
    };
    let command = unbound_no_action_limit(&dotted, &root, &in_slot)
        .ok_or("check output needs admission")?
        .to_json()["next_command"]
        .as_str()
        .ok_or("missing recovery")?
        .to_string();
    assert!(command.contains("check-rooted.json"), "{command}");
    assert!(!command.contains("reports/check.json"), "{command}");
    // The slot is compared as a file, not as a spelling: `..`, a symlink
    // and a case variant of the supplied input all keep the redirect off it.
    let reports = root.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("target/ripr/other")).map_err(|e| e.to_string())?;
    fs::write(reports.join("check.json"), b"{}").map_err(|e| e.to_string())?;
    let spellings = vec![
        "target/ripr/other/../reports/check.json".to_string(),
        "target/ripr/reports/CHECK.json".to_string(),
    ];
    // A symlink is a Unix-only spelling of the same file; the two spellings
    // above are the whole set Windows can produce.
    #[cfg(unix)]
    let spellings = {
        std::os::unix::fs::symlink(reports.join("check.json"), root.join("alias.json"))
            .map_err(|e| e.to_string())?;
        spellings
            .into_iter()
            .chain(["alias.json".to_string()])
            .collect::<Vec<_>>()
    };
    for spelling in spellings {
        let respelled = FirstPrOptions {
            check_output: Some(spelling.clone()),
            ..options.clone()
        };
        let command = unbound_no_action_limit(&dotted, &root, &respelled)
            .ok_or("check output needs admission")?
            .to_json()["next_command"]
            .as_str()
            .ok_or("missing recovery")?
            .to_string();
        assert!(
            command.contains("check-rooted.json"),
            "{spelling}: {command}"
        );
        assert!(
            !command.contains("reports/check.json"),
            "{spelling}: {command}"
        );
    }
    // Control: a different file in the same directory keeps the default slot.
    fs::write(reports.join("mine.json"), b"{}").map_err(|e| e.to_string())?;
    let elsewhere = FirstPrOptions {
        check_output: Some("target/ripr/reports/mine.json".to_string()),
        first_action: "custom/first-action.json".to_string(),
        receipts_dir: "custom/receipts".to_string(),
        ..options.clone()
    };
    let command = unbound_no_action_limit(&dotted, &root, &elsewhere)
        .ok_or("check output needs admission")?
        .to_json()["next_command"]
        .as_str()
        .ok_or("missing recovery")?
        .to_string();
    assert!(
        command.ends_with("/target/ripr/reports/check.json"),
        "{command}"
    );
    // The rerun replays the caller's own report locations.
    assert!(
        command.contains(" --first-action ")
            && command.contains("custom/first-action.json")
            && command.contains(" --receipts-dir ")
            && command.contains("custom/receipts"),
        "{command}"
    );
    assert!(!command.contains("--review-comments"), "{command}");

    for legacy in [json!(null), json!(root.to_string_lossy())] {
        let mut same = input.clone();
        same["input_root"] = legacy;
        let selected = unbound_no_action_limit(&same, &root, &options)
            .ok_or("check output needs admission")?
            .to_json();
        assert_eq!(selected["state"], "blocked_artifact", "{selected}");
        assert_eq!(selected["reason_code"], "source_currentness_unavailable");
        let message = selected["message"].as_str().ok_or("missing limitation")?;
        assert!(
            message.contains("input_source_subject_incomplete"),
            "{message}"
        );
        assert!(message.contains("limitation remains"), "{message}");
        assert!(
            message.contains("Do not treat the fresh check alone as proof"),
            "{message}"
        );
    }
    let mut old_records = input.clone();
    old_records["inputs"]["source_kind"] = json!("records");
    old_records
        .as_object_mut()
        .ok_or("ledger object")?
        .remove("input_root");
    old_records["records"] = json!([{"language": "python", "language_status": "preview"}]);
    assert!(
        unbound_no_action_limit(&old_records, &root, &options).is_some(),
        "legacy preview rewrap must remain limited"
    );
    old_records["records"] =
        json!([{"language": "rust", "language_status": "stable", "evidence_class": "predicate"}]);
    assert!(
        unbound_no_action_limit(&old_records, &root, &options).is_none(),
        "stable Rust records retain their existing route"
    );
    old_records["records"] = json!([{"language": "rust", "language_status": "stable", "evidence_class": "presentation_text"}]);
    assert!(
        unbound_no_action_limit(&old_records, &root, &options).is_some(),
        "old check-output presentation-text rewrap must remain limited"
    );
    old_records["records"] = json!([{"language_status": "stable"}]);
    assert!(
        unbound_no_action_limit(&old_records, &root, &options).is_some(),
        "unknown language cannot acquire currentness"
    );

    fs::write(root.join("next.txt"), "next").map_err(|e| e.to_string())?;
    run_git_setup(&root, &["add", "next.txt"])?;
    run_git_setup(&root, &["commit", "-m", "next"])?;
    let mut historical = options.clone();
    historical.head = "HEAD~1".to_string();
    let selected = unbound_no_action_limit(&input, &root, &historical)
        .ok_or("historical input needs admission")?
        .to_json();
    assert!(
        selected["next_command"].is_null(),
        "historical head must not offer a live-worktree check: {selected}"
    );
    assert!(
        selected["message"]
            .as_str()
            .unwrap_or_default()
            .contains("selected head")
    );
    #[cfg(unix)]
    {
        let alias = root.with_extension("alias");
        std::os::unix::fs::symlink(&root, &alias).map_err(|e| e.to_string())?;
        let mut same = input.clone();
        same["input_root"] = json!(alias.to_string_lossy());
        let selected = unbound_no_action_limit(&same, &root, &options)
            .ok_or("check output needs admission")?
            .to_json();
        assert_eq!(
            selected["reason_code"], "source_currentness_unavailable",
            "alias must not be treated as a different root: {selected}"
        );
        fs::remove_file(alias).map_err(|e| e.to_string())?;
    }
    cleanup(&root)?;
    cleanup(&other)
}

#[test]
fn root_relative_check_output_keeps_anchored_regeneration_under_unbound_limit() -> Result<(), String>
{
    let root = temp_repo("first-pr-root-bound-check-output")?;
    write_json(&root.join(DEFAULT_CHECK_OUTPUT), json!({"root": "."}))?;
    let options = FirstPrOptions {
        root: root.to_string_lossy().into_owned(),
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    let limited = || {
        Selection::blocked_with_reason(
            "blocked_artifact",
            "source_currentness_unavailable",
            "limited".to_string(),
            None,
        )
    };
    let packet =
        render_start_here_packet_with_selection(&root, &options, limited(), Vec::new(), None);
    let artifact = |packet: &Value, id: &str| {
        packet["artifacts"]
            .as_array()
            .and_then(|artifacts| artifacts.iter().find(|artifact| artifact["id"] == id))
            .cloned()
    };
    let check_output = artifact(&packet, "check_output").ok_or("check_output artifact")?;
    let command = check_output["regeneration_command"]
        .as_str()
        .ok_or("root-bound check output keeps its regeneration command")?;
    assert!(
        command.contains(&options.command_root()) && command.contains(DEFAULT_CHECK_OUTPUT),
        "{command}"
    );
    let gap_ledger = artifact(&packet, "gap_ledger").ok_or("gap ledger artifact")?;
    assert!(
        gap_ledger["regeneration_command"].is_null(),
        "unbound ledger regeneration stays withheld: {gap_ledger}"
    );

    // An absolute supplied file stays withheld under the same limit.
    let other = temp_repo("first-pr-root-bound-check-output-other")?;
    let foreign = other.join("foreign.json");
    write_json(&foreign, json!({"root": "."}))?;
    let foreign_options = FirstPrOptions {
        check_output: Some(foreign.to_string_lossy().into_owned()),
        ..options.clone()
    };
    let packet = render_start_here_packet_with_selection(
        &root,
        &foreign_options,
        limited(),
        Vec::new(),
        None,
    );
    let check_output = artifact(&packet, "check_output").ok_or("check_output artifact")?;
    assert!(
        check_output["regeneration_command"].is_null(),
        "absolute supplied input must not be overwritten: {check_output}"
    );

    // A zero-record projection miss on the root-bound artifact falls
    // through to its blocked repo-exposure recovery, not the unbound
    // limit, and still claims no actionable or no-action conclusion.
    let ledger = json!({
        "status": "no_records",
        "inputs": {"source_kind": "check_output"},
        "input_root": ".",
        "records": [],
        "warnings": ["check output contained 1 finding, but the --check-output route projects presentation/output-text and Python/TypeScript/Perl findings only; no gap records were derived from them. For Rust findings, use `ripr check` to read them and `ripr repair` to start a repair"]
    });
    let selected = select_from_gap_ledger(&ledger, &root, &options).to_json();
    assert_eq!(selected["state"], "blocked_artifact", "{selected}");
    assert!(
        selected.get("reason_code").is_none(),
        "projection miss keeps its own blocked route: {selected}"
    );
    let next = selected["next_command"].as_str().ok_or("recovery")?;
    assert!(next.contains("repo-exposure"), "{next}");
    cleanup(&root)?;
    cleanup(&other)
}

#[test]
fn legacy_rust_presentation_check_rewrap_cannot_become_current_no_action() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let root = temp_repo("first-pr-legacy-presentation")?;
    let input = json!({"root": root.to_string_lossy(), "finding_alignment": {"items": [{
        "evidence_class": "presentation_text", "gap_state": "already_observed",
        "actionability": "none", "canonical_gap_id": "pt::HELP",
        "raw_findings": [{"file": "src/lib.rs", "line": 1}],
        "presentation_text": {"constant_name": "HELP", "text_literal": "hello"}
    }]}});
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: root.to_string_lossy().into_owned(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok(input.to_string()),
    });
    let mut legacy: Value = serde_json::from_str(&render_gap_decision_ledger_json(&report)?)
        .map_err(|e| e.to_string())?;
    assert_eq!(legacy["records"].as_array().map(Vec::len), Some(1));
    assert_eq!(legacy["records"][0]["language"], "rust");
    assert_eq!(legacy["records"][0]["evidence_class"], "presentation_text");
    assert_eq!(legacy["records"][0]["gap_state"], "already_observed");
    legacy["inputs"]["source_kind"] = json!("records");
    legacy
        .as_object_mut()
        .ok_or("ledger object")?
        .remove("check_output_provenance");
    legacy
        .as_object_mut()
        .ok_or("ledger object")?
        .remove("input_root");
    write_json(
        &root.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let selected = select_from_gap_ledger(&legacy, &root, &FirstPrOptions::default()).to_json();
    assert_eq!(
        selected["reason_code"], "source_currentness_unavailable",
        "{selected}"
    );
    cleanup(&root)
}

/// #4224: a TypeScript finding whose repair packet failed closed used to
/// leave the ledger empty (`blocked`), and first-pr looped on "refresh
/// the first-run evidence". The ledger built from real check output now
/// carries a non-delegatable static-limitation record, and first-pr names
/// that limitation and target shape even when currentness is unavailable.
#[test]
fn fail_closed_typescript_packet_names_limitation_instead_of_blocked() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok(include_str!(
            "../../../../../fixtures/ts_repair_packet_boundary_unreachable/expected/check.json"
        )
        .to_string()),
    });
    let ledger_json = render_gap_decision_ledger_json(&report)?;
    let repo = temp_repo("first-pr-ts-fail-closed")?;
    let ledger_value: Value =
        serde_json::from_str(&ledger_json).map_err(|err| format!("parse ledger: {err}"))?;
    assert_eq!(ledger_value["status"], "advisory", "{ledger_value}");
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_value)?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked", "{packet}");
    // The fixture check JSON records a relative root (#17618).
    assert_eq!(
        packet["selected"]["reason_code"],
        "check_output_relative_root"
    );
    let reason = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        reason.contains(
            "Static limitation `typescript_repair_packet_not_delegatable` at `src/auth.ts:2`"
        ),
        "{reason}"
    );
    assert!(
        reason.contains("does not reach the missing check `user.length == 3`"),
        "{reason}"
    );
    assert!(
        reason.contains(
            "Target shape (not delegatable): Add an exact boundary assertion for `user.length == 3`."
        ),
        "{reason}"
    );
    assert!(
        !reason.contains("refresh the first-run evidence"),
        "{reason}"
    );
    assert!(packet["commands"].get("agent_packet").is_none(), "{packet}");
    cleanup(&repo)
}

/// #4216: a weakly exposed Python finding without a repair card used to
/// leave first-pr at a bare generic "no actionable gap". The ledger now
/// carries a non-delegatable static-limitation record, and first-pr names
/// why no card exists and the manual step, even when currentness is unavailable.
#[test]
fn python_finding_without_repair_card_names_limitation_and_manual_step() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok(include_str!(
            "../../../../../fixtures/python_rebound_constant_boundary_limit/expected/check.json"
        )
        .to_string()),
    });
    let ledger_json = render_gap_decision_ledger_json(&report)?;
    let repo = temp_repo("first-pr-python-no-card")?;
    let ledger_value: Value =
        serde_json::from_str(&ledger_json).map_err(|err| format!("parse ledger: {err}"))?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_value)?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "blocked", "{packet}");
    // The fixture check JSON records a relative root (#17618).
    assert_eq!(
        packet["selected"]["reason_code"],
        "check_output_relative_root"
    );
    let reason = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        reason.contains(
            "Static limitation `python_repair_card_unavailable` at `src/pricing.py:10`: this Python preview finding has no repair card (static evidence cannot bind `DISCOUNT_THRESHOLD` to a test input, so the boundary equality cannot become a repair target)"
        ),
        "{reason}"
    );
    assert!(
        reason.contains(
            "inspect the related test inputs and run the focused test, then rerun `ripr check`"
        ),
        "{reason}"
    );
    assert!(packet["commands"].get("agent_packet").is_none(), "{packet}");
    cleanup(&repo)
}

/// A carried repair start that no producer builds from the card's seam
/// id: the non-default `--root` makes any rebuilt command differ.
const CARD_REPAIR_COMMAND: &str =
    "ripr agent repair --root crates/pricing --seam-id seam-b --phase before";

/// How human surfaces show [`CARD_REPAIR_COMMAND`]: the public `ripr repair`
/// spelling `ripr check` prints (#17620).
const CARD_REPAIR_DISPLAY: &str = "ripr repair seam-b --root crates/pricing";

/// A ledger whose only actionable record is repo-scoped, as generated CI
/// builds it from repo-exposure: first-pr selects no top gap from it.
fn ledger_with_repo_scoped_gap_only() -> Value {
    json!({
        "schema_version": "0.1",
        "kind": "gap_decision_ledger",
        "inputs": {"source_kind": "repo_exposure"},
        "records": [
            {
                "gap_id": "gap:repo:pricing",
                "language": "rust",
                "language_status": "stable",
                "scope": "repo_scoped",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "repair_route": {"route_kind": "AddBoundaryAssertion"},
                "verification_commands": ["cargo test -p pricing"]
            }
        ]
    })
}

/// One working-set review card; `repair_command: None` models a card
/// that failed the repair-packet flip (the producer omits the field).
fn review_card(seam: &str, repair_command: Option<&str>) -> Value {
    let mut guidance = json!({
        "command": format!("ripr agent brief --root . --seam-id {seam} --json"),
        "prompt": "Write one focused Rust test.",
        "verify_command": format!("ripr agent verify --root . --seam {seam} --json"),
    });
    if let Some(command) = repair_command {
        guidance["repair_command"] = json!(command);
    }
    json!({
        "id": format!("ripr-review-{seam}"),
        "canonical_gap_id": format!("gap:{seam}"),
        "seam_id": seam,
        "gap_state": "actionable",
        "kind": "predicate_boundary",
        "grip_class": "weakly_gripped",
        "oracle_kind": "exact_value",
        "oracle_strength": "strong",
        "owner": format!("pricing::{seam}"),
        "dedupe_key": format!("ripr:{seam}:src/pricing.rs:88"),
        "placement": {"path": "src/pricing.rs", "line": 88, "mode": "exact_seam_line"},
        "missing_discriminator": format!("{seam} == threshold"),
        "reason": format!("Static evidence names missing discriminator `{seam} == threshold`."),
        "receipt_command": format!("ripr agent receipt --root . --seam-id {seam} --json"),
        "seam": {"expression": format!("{seam} >= threshold"), "file": "src/pricing.rs", "line": 88},
        "suggested_test": {
            "assertion_shape": format!("assert_eq!(discounted_total({seam}), 90)"),
            "recommended_file": "tests/pricing.rs",
            "related_test": {"file": "tests/pricing.rs", "line": 12, "name": "above_threshold_gets_discount"}
        },
        "llm_guidance": guidance
    })
}

fn review_comments_report(comments: Vec<Value>) -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "status": "advisory",
        "root": ".",
        "base": "origin/main",
        "head": "HEAD",
        "comments": comments,
        "summary_only": [],
        "suppressed": []
    })
}

#[test]
fn review_card_selection_carries_optional_outcome_without_inventing_it() -> Result<(), String> {
    let options = FirstPrOptions::default();
    let command = "ripr check --root . --mode draft --format json > target/ripr/workflow/analysis-outcome.json";
    for supplied in [None, Some(command)] {
        let mut card = review_card(
            "seam-a",
            Some("ripr agent repair --root . --seam-id seam-a --phase before"),
        );
        if let Some(command) = supplied {
            card["llm_guidance"]["analysis_outcome_command"] = json!(command);
        }
        let top_gap = top_gap_from_review_card(&card, &options)
            .ok_or("old and new cards must retain top-gap selection")?;
        let selected = top_gap.to_json();
        let commands = Selection::TopGap(Box::new(top_gap)).commands_json(Path::new("."), &options);
        let markdown = render_start_here_markdown(&json!({"selected": selected}));
        match supplied {
            Some(command)
                if selected
                    .get("analysis_outcome_command")
                    .and_then(Value::as_str)
                    == Some(command)
                    && commands.get("analysis_outcome").is_none()
                    && markdown.contains(command) => {}
            None if selected.get("analysis_outcome_command").is_none()
                && commands.get("analysis_outcome").is_none()
                && !markdown.contains(command) => {}
            _ => {
                return Err(format!(
                    "optional outcome was lost or invented: {selected}, {commands}"
                ));
            }
        }
    }
    Ok(())
}

/// Preconditions shared by the review-card tests: the ledger really
/// yields no top gap, so any selection must come from the cards.
fn write_no_top_gap_ledger(repo: &Path) -> Result<(), String> {
    let ledger = ledger_with_repo_scoped_gap_only();
    if gap_records(&ledger)
        .into_iter()
        .any(|record| is_first_run_repairable_gap(&record))
    {
        return Err("fixture ledger must not yield a top gap".to_string());
    }
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger)
}

fn packet_for_repo(repo: &Path) -> Result<Value, String> {
    write_first_pr(repo, &FirstPrOptions::default())?;
    read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))
}

/// #11720: `--run-chain` runs the review cards only when the ordinary
/// selection would ask for them (the packet's `needed_when`).
#[test]
fn run_chain_gates_the_review_cards_on_the_ledger_naming_no_repair_start() -> Result<(), String> {
    let options = FirstPrOptions::default();
    let planned_cards = |repo: &Path| -> Result<bool, String> {
        match run_chain::plan_chain(repo, &options)? {
            run_chain::ChainPlan::Steps(steps) => Ok(steps
                .iter()
                .any(|step| step.label == "review cards" && step.only_when_cards_needed)),
            run_chain::ChainPlan::NotApplicable(reason) => Err(reason),
        }
    };

    // A ledger that names a repair start: cards are missing but not needed.
    let repair = temp_repo("first-pr-run-chain-gate-repair")?;
    write_json(
        &repair.join(DEFAULT_GAP_LEDGER),
        ledger_with_repairable_gap(),
    )?;
    assert!(
        planned_cards(&repair)?,
        "the step is planned, conditionally"
    );
    assert!(!run_chain::review_cards_needed(&repair, &options));
    cleanup(&repair)?;

    // A ledger with no repair start: first-pr would ask for the cards.
    let none = temp_repo("first-pr-run-chain-gate-none")?;
    write_json(
        &none.join(DEFAULT_GAP_LEDGER),
        ledger_with_repo_scoped_gap_only(),
    )?;
    assert!(run_chain::review_cards_needed(&none, &options));
    cleanup(&none)?;

    // No ledger at all: nothing to decide from, so not needed.
    let absent = temp_repo("first-pr-run-chain-gate-absent")?;
    assert!(!run_chain::review_cards_needed(&absent, &options));
    cleanup(&absent)
}

/// #3905 negative (a): the `status == "missing"` filter. Repo exposure
/// is present and the ledger is missing, while a valid cards file already
/// exists, so the present cards must not be listed as also missing.
#[test]
fn present_review_cards_are_not_listed_as_also_missing() -> Result<(), String> {
    let repo = temp_repo("first-pr-chain-cards-present")?;
    write_json(&repo.join(DEFAULT_REPO_EXPOSURE), json!({}))?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let packet = packet_for_repo(&repo)?;
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["artifact"]["id"], "gap_ledger");
    assert!(packet["selected"].get("also_missing").is_none());
    cleanup(&repo)
}

/// #3905 negative (b): the chain starts only at repo exposure or the
/// gap ledger. With the ledger present and only the cards missing, the
/// cards are the single selected recovery step and nothing is also missing.
#[test]
fn single_missing_review_cards_lists_no_also_missing() -> Result<(), String> {
    let repo = temp_repo("first-pr-single-missing-cards")?;
    write_no_top_gap_ledger(&repo)?;
    let packet = packet_for_repo(&repo)?;
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    assert_eq!(packet["selected"]["artifact"]["id"], "review_comments");
    assert!(packet["selected"].get("also_missing").is_none());
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(!summary.contains("Also missing"), "{summary}");
    cleanup(&repo)
}

/// #3905 negative (c): ledger and cards both present means no missing
/// artifact selection and no chain.
#[test]
fn ledger_and_cards_present_lists_no_also_missing() -> Result<(), String> {
    let repo = temp_repo("first-pr-chain-all-present")?;
    write_no_top_gap_ledger(&repo)?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(Vec::new()),
    )?;
    let packet = packet_for_repo(&repo)?;
    assert_ne!(packet["selected"]["state"], "missing_artifact");
    assert!(packet["selected"].get("also_missing").is_none());
    cleanup(&repo)
}

/// #3905 negative: the `uses_check_output_gap_ledger` guard. A Python
/// root without a ledger selects the ledger itself and must not grow a
/// Rust-only repo-exposure/cards chain.
#[test]
fn check_output_root_suppresses_also_missing_chain() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-chain-python-root")?;
    let packet = packet_for_repo(&repo)?;
    assert_eq!(packet["selected"]["artifact"]["id"], "gap_ledger");
    assert!(packet["selected"].get("also_missing").is_none());
    cleanup(&repo)
}

fn position(haystack: &str, needle: &str) -> Result<usize, String> {
    haystack
        .find(needle)
        .ok_or_else(|| format!("missing {needle:?} in:\n{haystack}"))
}

/// #3906: with no ledger top gap, the first card carrying a repair start
/// becomes the selection. Its command is carried byte-for-byte into
/// start-here and on into pr-summary, every field comes from that card
/// (not the earlier card without a start), and it leads the proof path.
/// Onboarding re-walk 4: after the PR's own gap was repaired, first-pr
/// promoted a summary-only card for an unchanged function (`with_shipping`,
/// outside every hunk) to "Top actionable gap" with "Changed behavior".
/// A card with no safe changed-line placement is a repository repair, so
/// it never becomes the PR's top gap; a summary-only card that is on a
/// changed line (inline cap reached) still does.
#[test]
fn review_card_outside_the_diff_is_not_the_pr_top_gap() -> Result<(), String> {
    use crate::output::review_comments::SUMMARY_REASON_INLINE_CAP_REACHED;
    let summary_only_card = |reason: &str| {
        let mut card = review_card("seam-b", Some(CARD_REPAIR_COMMAND));
        card["summary_reason"] = json!(reason);
        card
    };
    let packet_for = |card: Value| -> Result<Value, String> {
        let repo = temp_repo("first-pr-card-outside-diff")?;
        write_no_top_gap_ledger(&repo)?;
        let mut report = review_comments_report(Vec::new());
        report["summary_only"] = json!([card]);
        write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
        let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
        cleanup(&repo)?;
        Ok(packet)
    };

    let outside = packet_for(summary_only_card(SUMMARY_REASON_NO_SAFE_PLACEMENT))?;
    assert_eq!(outside["status"], "no_action", "{outside}");
    assert_eq!(outside["selected"]["output_state"], "no_actionable_gap");
    assert!(
        outside["selected"].get("repair_command").is_none(),
        "{outside}"
    );
    let reason = outside["selected"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains(&format!("1 review card(s) in `target/ripr/review/comments.json` carry a repair start for code outside this PR's changed lines; `{}` ranks repository-wide repairs.", pilot_select_command("."))),
        "{reason}"
    );

    for mode in ["owner_function_changed_line", "same_file_changed_line"] {
        let mut anchored = summary_only_card(SUMMARY_REASON_INLINE_CAP_REACHED);
        anchored["placement"]["mode"] = json!(mode);
        anchored["placement"]["line"] = json!(90);
        assert_eq!(packet_for(anchored)?["status"], "no_action");
    }
    let capped = packet_for(summary_only_card(SUMMARY_REASON_INLINE_CAP_REACHED))?;
    assert_eq!(capped["status"], "actionable", "{capped}");
    assert_eq!(capped["selected"]["repair_command"], CARD_REPAIR_COMMAND);
    Ok(())
}

#[test]
fn review_card_repair_start_is_carried_when_the_ledger_selects_nothing() -> Result<(), String> {
    let repo = temp_repo("first-pr-card-repair-start")?;
    write_no_top_gap_ledger(&repo)?;
    let without = review_card("seam-a", None);
    let with = review_card("seam-b", Some(CARD_REPAIR_COMMAND));
    if without.pointer("/llm_guidance/repair_command").is_some()
        || with.pointer("/llm_guidance/repair_command") != Some(&json!(CARD_REPAIR_COMMAND))
    {
        return Err("fixture cards must differ only in the carried start".to_string());
    }
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(vec![without, with]),
    )?;

    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let markdown = fs::read_to_string(repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD))
        .map_err(|err| format!("read start-here markdown: {err}"))?;
    cleanup(&repo)?;

    let selected = &packet["selected"];
    assert_eq!(packet["status"], "actionable");
    assert_eq!(selected["state"], "top_gap");
    assert_eq!(selected["output_state"], "actionable_gap");
    assert_eq!(selected["repair_command"], CARD_REPAIR_COMMAND);
    assert_eq!(selected["source_artifact"], DEFAULT_REVIEW_COMMENTS);
    assert_eq!(selected["canonical_gap_id"], "gap:seam-b");
    assert_eq!(selected["changed_behavior"], "seam-b >= threshold");
    assert_eq!(selected["missing_discriminator"], "seam-b == threshold");
    assert_eq!(
        selected["verify_command"],
        "ripr agent verify --root . --seam seam-b --json"
    );
    assert_eq!(
        selected["receipt_command"],
        "ripr agent receipt --root . --seam-id seam-b --json"
    );
    assert_eq!(selected["anchor"]["owner"], "pricing::seam-b");
    // The card is not a ledger gap: no `agent packet --gap-id`, and the
    // start stays off the editor-allowlisted `commands` map.
    assert!(selected["agent_packet_command"].is_null());
    assert!(packet["commands"].get("agent_packet").is_none());
    assert!(packet["commands"].get("repair").is_none());
    assert_eq!(
        packet["commands"]["verify"],
        "ripr agent verify --root . --seam seam-b --json"
    );

    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    // #3906 (F60-14): the start leads, the after phase follows it as
    // the next step, and the low-level verify and receipt render as the
    // manual alternative, not as peer steps of the transaction.
    let after_phase = format!("{REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n");
    let start = position(
        &summary,
        &format!("Start repair: `{CARD_REPAIR_DISPLAY}`\n{after_phase}"),
    )?;
    assert!(start < position(&summary, &format!("{MANUAL_VERIFY_LABEL}: `"))?);
    assert!(start < position(&summary, &format!("{MANUAL_RECEIPT_LABEL}: `"))?);
    assert!(!summary.contains("Verify command:"), "{summary}");
    assert!(!summary.contains("Receipt command:"), "{summary}");
    let bullet = position(
        &markdown,
        &format!("- Start repair: `{CARD_REPAIR_DISPLAY}`\n- {after_phase}"),
    )?;
    assert!(bullet < position(&markdown, &format!("- {MANUAL_VERIFY_LABEL}: `"))?);
    let block = position(
        &markdown,
        &format!("Start repair:\n`{CARD_REPAIR_DISPLAY}`\n"),
    )?;
    let block_after_phase = position(&markdown, &format!("\n{after_phase}\n"))?;
    assert!(block < block_after_phase);
    assert!(block_after_phase < position(&markdown, &format!("{MANUAL_VERIFY_LABEL}:\n`"))?);
    assert!(block_after_phase < position(&markdown, &format!("{MANUAL_RECEIPT_LABEL}:\n`"))?);
    assert!(!markdown.contains("Verify command"), "{markdown}");
    assert!(!markdown.contains("Receipt command"), "{markdown}");

    // pr-summary carries start-here's command unchanged and leads the
    // local reproduction commands with it.
    let pr_summary = crate::app::pr_summary::build_pr_evidence_summary(
        Some(&packet),
        None,
        None,
        None,
        None,
        None,
    );
    let summary_json: Value = serde_json::from_str(
        &crate::app::pr_summary::render_pr_evidence_summary_json(&pr_summary),
    )
    .map_err(|err| format!("parse pr-summary json: {err}"))?;
    assert_eq!(
        summary_json["top_repair"]["repair_command"],
        CARD_REPAIR_COMMAND
    );
    assert_eq!(
        summary_json["local_reproduction_commands"][0],
        CARD_REPAIR_COMMAND
    );
    let summary_md = crate::app::pr_summary::render_evidence_summary_md(&pr_summary);
    let line = position(
        &summary_md,
        &format!("- start repair: `{CARD_REPAIR_COMMAND}`\n"),
    )?;
    assert!(
        line < position(
            &summary_md,
            &format!("- {}: `", MANUAL_VERIFY_LABEL.to_lowercase())
        )?
    );
    assert!(!summary_md.contains("- verify: `"), "{summary_md}");
    Ok(())
}

/// #3906 negative: a card without a repair start (it failed the flip)
/// under-emits. First-pr never builds `agent repair` from its seam id;
/// the no-action reason names why.
#[test]
fn review_card_without_repair_start_stays_no_action() -> Result<(), String> {
    let repo = temp_repo("first-pr-card-no-start")?;
    write_no_top_gap_ledger(&repo)?;
    let card = review_card("seam-a", None);
    if card["seam_id"] != "seam-a" || card["gap_state"] != "actionable" {
        return Err("fixture card must be actionable with a known seam id".to_string());
    }
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(vec![card]),
    )?;
    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let markdown = fs::read_to_string(repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD))
        .map_err(|err| format!("read start-here markdown: {err}"))?;
    cleanup(&repo)?;

    assert_eq!(packet["status"], "no_action");
    assert_eq!(packet["selected"]["state"], "no_action");
    assert!(
        packet["selected"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(
                "No review card in `target/ripr/review/comments.json` carries a repair start"
            ))
    );
    let text = packet.to_string();
    assert!(!text.contains("agent repair"), "{text}");
    assert!(!markdown.contains("Start repair"), "{markdown}");
    Ok(())
}

/// A weak changed-line finding that is a static limitation (no machine
/// repair start) must not read as an all-clear: first-pr hands over the
/// one diff-aware `ripr check` command that names the by-hand route. The
/// same card in gap-ledger-scoped cards, or an ordinary actionable card
/// with no start, keeps the established no-action behavior.
#[test]
fn limited_changed_line_card_hands_over_the_check_command() -> Result<(), String> {
    let limited_card = || {
        let mut card = review_card("seam-a", None);
        card["gap_state"] = json!("static_limitation");
        card["placement"] =
            json!({"path": "src/pricing.rs", "line": 88, "mode": "exact_seam_line"});
        card
    };
    let repo = temp_repo("first-pr-limited-card")?;
    write_no_top_gap_ledger(&repo)?;
    let mut second = limited_card();
    second["placement"]["line"] = json!(90);
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(vec![limited_card(), second]),
    )?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    let mut ledger_scoped = review_comments_report(vec![limited_card()]);
    ledger_scoped["analysis_scope"] = json!({"scope": "gap_ledger_artifact"});
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), ledger_scoped)?;
    let scoped_packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    cleanup(&repo)?;

    assert_eq!(packet["status"], "manual_review", "{packet}");
    assert_eq!(packet["selected"]["state"], "manual_review", "{packet}");
    assert_eq!(
        packet["selected"]["output_state"], "manual_review_needed",
        "{packet}"
    );
    assert_eq!(
        packet["selected"]["reason_code"], "changed_gaps_without_repair_start",
        "{packet}"
    );
    let message = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("2 weak or unrevealed changed-line finding(s) at `src/pricing.rs:88`, `src/pricing.rs:90`"),
        "{message}"
    );
    let next = packet["selected"]["next_command"]
        .as_str()
        .unwrap_or_default();
    assert!(
        next.starts_with("ripr check --root ")
            && next.ends_with("--base origin/main --format human-full"),
        "{next}"
    );
    assert_eq!(scoped_packet["status"], "no_action", "{scoped_packet}");

    // Discriminating negative controls: each must keep the established
    // no-action result, so dropping any one condition turns this red.
    let no_action_for =
        |name: &str, card: Value, options: &FirstPrOptions| -> Result<Value, String> {
            let repo = temp_repo(name)?;
            write_no_top_gap_ledger(&repo)?;
            write_json(
                &repo.join(DEFAULT_REVIEW_COMMENTS),
                review_comments_report(vec![card]),
            )?;
            let packet = render_start_here_packet(&repo, options);
            cleanup(&repo)?;
            Ok(packet)
        };
    let mut strong = limited_card();
    strong["grip_class"] = json!("strongly_gripped");
    let mut settled = limited_card();
    settled["gap_state"] = json!("already_observed");
    let mut unplaced = limited_card();
    unplaced["placement"] = Value::Null;
    // The native navigation-only producer explicitly omits the placement.
    let mut navigation_only = limited_card();
    navigation_only["placement"] = Value::Null;
    navigation_only["summary_reason"] = json!(SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE);
    for (name, card, options) in [
        (
            "first-pr-limited-unplaced",
            unplaced,
            FirstPrOptions::default(),
        ),
        (
            "first-pr-limited-navigation",
            navigation_only,
            FirstPrOptions::default(),
        ),
        ("first-pr-limited-strong", strong, FirstPrOptions::default()),
        (
            "first-pr-limited-settled",
            settled,
            FirstPrOptions::default(),
        ),
        (
            "first-pr-limited-offhead",
            limited_card(),
            FirstPrOptions {
                head: "feature-tip".to_string(),
                ..FirstPrOptions::default()
            },
        ),
    ] {
        let control = no_action_for(name, card, &options)?;
        if name == "first-pr-limited-navigation" {
            assert_eq!(control["status"], "no_action");
        } else if name == "first-pr-limited-unplaced" {
            assert_eq!(control["status"], "blocked");
        }
        assert_ne!(
            control["selected"]["reason_code"], "changed_gaps_without_repair_start",
            "{name}: {control}"
        );
    }
    Ok(())
}

#[test]
fn manual_review_only_selection_passes_first_pr_check() -> Result<(), String> {
    let repo = temp_repo("first-pr-manual-review-check")?;
    write_no_top_gap_ledger(&repo)?;
    let mut report = review_comments_report(vec![]);
    report["suppressed"] = json!([{"reason": "static_limitation", "on_changed_line": true,
        "file": "src/lib.rs", "line": 5, "message": "No static path reaches `discount`."}]);
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "manual_review", "{packet}");
    assert_eq!(packet["selected"]["state"], "manual_review", "{packet}");
    assert_eq!(
        packet["selected"]["output_state"], "manual_review_needed",
        "{packet}"
    );
    let message = packet["selected"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("reaches `discount`. Inspect the changed behavior"),
        "reason sentence boundary: {message}"
    );
    let mut check_options = options;
    check_options.check = true;
    check_first_pr(&repo, &check_options)?;
    cleanup(&repo)
}

#[test]
fn missing_artifact_packet_still_fails_first_pr_check() -> Result<(), String> {
    let repo = temp_repo("first-pr-missing-still-blocked")?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let mut check_options = options;
    check_options.check = true;
    check_blocked_packet_is_current(&repo, &check_options)?;
    cleanup(&repo)
}

#[test]
fn check_output_source_currentness_unavailable_still_fails_first_pr_check() -> Result<(), String> {
    let repo = temp_repo("first-pr-check-output-still-blocked")?;
    write_json(&repo.join(DEFAULT_CHECK_OUTPUT), json!({"root": "."}))?;
    let options = FirstPrOptions {
        root: repo.to_string_lossy().into_owned(),
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    let selection = Selection::blocked_with_reason(
        "blocked_artifact",
        "source_currentness_unavailable",
        "preview corpus currentness is unavailable".to_string(),
        None,
    );
    let packet =
        render_start_here_packet_with_selection(&repo, &options, selection, Vec::new(), None);
    write_json(
        &repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON),
        packet.clone(),
    )?;
    fs::write(
        repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD),
        render_start_here_markdown(&packet),
    )
    .map_err(|err| err.to_string())?;
    let mut check_options = options;
    check_options.check = true;
    check_blocked_packet_is_current(&repo, &check_options)?;
    assert_eq!(
        packet["selected"]["output_state"], "missing_artifacts",
        "{packet}"
    );
    cleanup(&repo)
}

#[test]
fn first_pr_reads_changed_line_limitations_without_promoting_context() -> Result<(), String> {
    let repo = temp_repo("first-pr-withheld-line")?;
    write_no_top_gap_ledger(&repo)?;
    let mut report = review_comments_report(vec![]);
    report["suppressed"] = json!([{"reason":"static_limitation","on_changed_line":true,
        "file":"src/pricing.rs", "line":88, "message":"no_static_path for discount"}]);
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report.clone())?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(packet["status"], "manual_review");
    assert_eq!(packet["selected"]["state"], "manual_review");
    assert_eq!(packet["selected"]["output_state"], "manual_review_needed");
    assert_eq!(
        packet["selected"]["reason_code"],
        "changed_gaps_without_repair_start"
    );
    assert!(
        packet["selected"]["message"]
            .as_str()
            .is_some_and(|s| s.contains("no_static_path for discount. Inspect the changed"))
    );
    assert!(
        packet["selected"]["next_command"]
            .as_str()
            .is_some_and(|s| s.contains("--base origin/main --format human-full"))
    );
    // A row message that already ends its sentence gets no second full stop.
    report["suppressed"][0]["message"] = json!("no_static_path for discount.");
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report.clone())?;
    let sentence = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(
        sentence["selected"]["message"], packet["selected"]["message"],
        "{sentence}"
    );
    report["suppressed"][0]
        .as_object_mut()
        .ok_or("expected suppression")?
        .remove("on_changed_line");
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report.clone())?;
    let legacy = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(legacy["selected"]["state"], "blocked_artifact");
    assert!(
        legacy["selected"]["next_command"]
            .as_str()
            .is_some_and(|cmd| cmd.contains("review-comments"))
    );
    report["suppressed"][0]["on_changed_line"] = json!(false);
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
    let context = render_start_here_packet(&repo, &FirstPrOptions::default());
    assert_eq!(context["status"], "no_action");
    for partial in [
        json!({"summary": {"summary_only": 2}}),
        json!({"analysis_outcome": {"analysis_complete": false}}),
        json!({"analysis_scope": {"cap_omitted_seams": 1}}),
    ] {
        let mut report = review_comments_report(vec![]);
        report.as_object_mut().ok_or("expected report")?.extend(
            partial
                .as_object()
                .ok_or("expected partial fields")?
                .clone(),
        );
        write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
        let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
        assert_eq!(packet["status"], "blocked");
        assert!(packet["selected"]["next_command"].is_string());
    }
    cleanup(&repo)
}

/// #7374: when the review cards were rendered from an empty `base..head`
/// diff (the work committed on the base branch itself) while the gap
/// ledger still carries repo-scoped rows, a bare "no actionable gap" is
/// vacuous; the reason must name the empty diff, the repo-scope design,
/// and the one flag that repairs it.
#[test]
fn empty_diff_cards_with_repo_scoped_ledger_rows_name_the_real_base() -> Result<(), String> {
    let repo = temp_repo("first-pr-empty-diff-cards")?;
    write_no_top_gap_ledger(&repo)?;
    let mut report = review_comments_report(Vec::new());
    report["analysis_scope"] = json!({
        "scope": "diff_scoped_changed_files",
        "run_status": "limited_diff_scope",
        "changed_files": []
    });
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    cleanup(&repo)?;

    assert_eq!(packet["status"], "no_action", "{packet}");
    let reason = packet["selected"]["reason"].as_str().unwrap_or_default();
    for needle in [
        "empty `origin/main..HEAD` diff",
        "repo-scoped",
        "--base HEAD~1",
    ] {
        if !reason.contains(needle) {
            return Err(format!("reason must name {needle:?}, got:\n{reason}"));
        }
    }
    Ok(())
}

/// #3906 negative: a ledger top gap keeps its verify/receipt/agent-packet
/// route and carries no repair start, even when an eligible card exists.
#[test]
fn ledger_top_gap_keeps_its_route_beside_an_eligible_card() -> Result<(), String> {
    let repo = temp_repo("first-pr-ledger-beside-card")?;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger_with_repairable_gap())?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(vec![review_card("seam-b", Some(CARD_REPAIR_COMMAND))]),
    )?;
    write_first_pr(&repo, &FirstPrOptions::default())?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let markdown = fs::read_to_string(repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD))
        .map_err(|err| format!("read start-here markdown: {err}"))?;
    cleanup(&repo)?;

    let selected = &packet["selected"];
    assert_eq!(selected["state"], "top_gap");
    assert_eq!(selected["gap_id"], "gap:pr:pricing:threshold-boundary");
    assert_eq!(selected["source_artifact"], DEFAULT_GAP_LEDGER);
    assert!(selected.get("repair_command").is_none());
    assert!(
        packet["commands"]["agent_packet"]
            .as_str()
            .is_some_and(|command| command.contains("--gap-id gap:pr:pricing:threshold-boundary"))
    );
    assert!(!packet.to_string().contains("agent repair"));
    assert!(!markdown.contains("Start repair"), "{markdown}");

    let pr_summary = crate::app::pr_summary::build_pr_evidence_summary(
        Some(&packet),
        None,
        None,
        None,
        None,
        None,
    );
    let summary_json: Value = serde_json::from_str(
        &crate::app::pr_summary::render_pr_evidence_summary_json(&pr_summary),
    )
    .map_err(|err| format!("parse pr-summary json: {err}"))?;
    assert!(summary_json["top_repair"].get("repair_command").is_none());
    assert_eq!(
        summary_json["local_reproduction_commands"][0], "ripr check --base origin/main",
        "pr-summary replays the base the start-here packet recorded"
    );
    Ok(())
}

/// #3906: a card from another range, root, or an incomplete report must
/// not become this PR's repair start. F60-10: nor may first-pr call the
/// PR "no actionable gap" on cards it could not use; it stops on the
/// review-card input with the seam-level command that regenerates it.
#[test]
fn review_card_repair_start_fails_closed_on_stale_or_missing_reports() -> Result<(), String> {
    let eligible = || review_card("seam-b", Some(CARD_REPAIR_COMMAND));
    let mut other_base = review_comments_report(vec![eligible()]);
    other_base["base"] = json!("origin/release");
    let mut incomplete = review_comments_report(vec![eligible()]);
    incomplete["status"] = json!("incomplete");
    let mut other_root = review_comments_report(vec![eligible()]);
    other_root["root"] = json!("crates/other");
    let mut other_head = review_comments_report(vec![eligible()]);
    other_head["head"] = json!("feature-tip");
    // The malformed branches: another tool's report, and reports that
    // do not record their status, root, or head.
    let mut other_tool = review_comments_report(vec![eligible()]);
    other_tool["tool"] = json!("not-ripr");
    let unrecorded = |field: &str| {
        let mut report = review_comments_report(vec![eligible()]);
        if let Some(object) = report.as_object_mut() {
            object.remove(field);
        }
        report
    };
    let seam_route = format!(
        "ripr review-comments --root {} --base origin/main --head HEAD --out {}",
        bound_arg("."),
        shell_arg(&anchored_redirect_target(".", DEFAULT_REVIEW_COMMENTS))
    );
    for (name, report, state, needle) in [
        (
            "base",
            Some(other_base),
            "stale_artifact",
            "generated for base `origin/release`, not `origin/main`",
        ),
        (
            "status",
            Some(incomplete),
            "blocked_artifact",
            "the report status is `incomplete`",
        ),
        (
            "root",
            Some(other_root),
            "wrong_root",
            "generated for root `crates/other`, not `.`",
        ),
        (
            "head",
            Some(other_head),
            "stale_artifact",
            "generated for head `feature-tip`, not `HEAD`",
        ),
        (
            "tool",
            Some(other_tool),
            "malformed_artifact",
            "the file is not a RIPR review-comments report",
        ),
        (
            "unrecorded status",
            Some(unrecorded("status")),
            "malformed_artifact",
            "the report does not record a status",
        ),
        (
            "unrecorded root",
            Some(unrecorded("root")),
            "malformed_artifact",
            "the report does not record its root",
        ),
        (
            "unrecorded head",
            Some(unrecorded("head")),
            "malformed_artifact",
            "the report does not record its head",
        ),
        (
            "missing",
            None,
            "missing_artifact",
            "PR repair cards is missing: target/ripr/review/comments.json",
        ),
    ] {
        let repo = temp_repo(&format!("first-pr-card-{name}"))?;
        write_no_top_gap_ledger(&repo)?;
        if let Some(report) = report {
            write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), report)?;
        }
        let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
        cleanup(&repo)?;
        assert_eq!(packet["status"], "blocked", "{name}: {packet}");
        assert_eq!(packet["selected"]["state"], state, "{name}");
        assert_eq!(packet["commands"]["next"], seam_route, "{name}");
        assert!(
            packet.to_string().contains(needle),
            "{name}: {needle} not in {packet}"
        );
        assert!(!packet.to_string().contains("agent repair"), "{name}");
    }

    // Cards rendered from the gap ledger were read and are current; they
    // cannot carry a repair start, so this stays no-action and names the
    // seam-level route.
    let mut gap_ledger_scoped = review_comments_report(vec![review_card("seam-a", None)]);
    gap_ledger_scoped["analysis_scope"] = json!({"scope": "gap_ledger_artifact"});
    let repo = temp_repo("first-pr-card-scope")?;
    write_no_top_gap_ledger(&repo)?;
    write_json(&repo.join(DEFAULT_REVIEW_COMMENTS), gap_ledger_scoped)?;
    let packet = render_start_here_packet(&repo, &FirstPrOptions::default());
    cleanup(&repo)?;
    assert_eq!(packet["status"], "no_action", "{packet}");
    let reason = packet["selected"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains(&format!(
            "rendered from the gap ledger; for a seam-level repair start, run `{seam_route}`"
        )),
        "{reason}"
    );
    Ok(())
}

/// The emitted human command, rather than a test-only rooted rewrite,
/// must keep the selected repository when pasted beside a real decoy.
#[cfg(unix)]
#[test]
fn ledger_command_context_runs_from_foreign_cwd() -> Result<(), String> {
    let repo = temp_python_repo("selected café's project")?;
    let foreign = temp_python_repo("foreign decoy")?;
    let mut ledger = ledger_with_python_repairable_gap();
    ledger["records"][0]["verification_commands"] = json!(["git rev-parse --show-toplevel"]);
    let selected = top_gap_from_record(
        &ledger["records"][0],
        &ledger,
        &repo,
        &FirstPrOptions::default(),
    );
    let packet = json!({"status": "actionable", "selected": selected.to_json()});
    let summary = start_here_cli_summary(
        &packet,
        Path::new("start-here.json"),
        Path::new("start-here.md"),
    );
    let prefix = format!("{VERIFY_AFTER_EDIT_LABEL}: `");
    let command = summary
        .lines()
        .find_map(|line| {
            line.strip_prefix(&prefix)
                .and_then(|line| line.strip_suffix('`'))
        })
        .ok_or_else(|| format!("missing displayed verification command: {summary}"))?;
    let output = std::process::Command::new("bash")
        .args(["--noprofile", "--norc", "-c", command])
        .current_dir(&foreign)
        .output()
        .map_err(|error| format!("replay displayed command: {error}"))?;
    let expected = repo.canonicalize().map_err(|error| error.to_string())?;
    let observed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    cleanup(&repo)?;
    cleanup(&foreign)?;
    if !output.status.success() || observed != expected.to_string_lossy() {
        return Err(format!(
            "displayed verification selected wrong CWD: expected {}, observed {observed}, status {}, command {command}",
            expected.display(),
            output.status
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn ledger_command_context_preserves_receipt_identity_status_and_caller() -> Result<(), String> {
    let repo = temp_python_repo("receipt café's selected")?;
    let foreign = temp_python_repo("receipt decoy")?;
    let mut ledger = ledger_with_python_repairable_gap();
    let verify = "git rev-parse --verify refs/heads/does-not-exist";
    let receipt = "git config --local ripr.context selected";
    ledger["records"][0]["verification_commands"] = json!([verify]);
    ledger["records"][0]["receipt_command"] = json!(receipt);
    let selected = top_gap_from_record(
        &ledger["records"][0],
        &ledger,
        &repo,
        &FirstPrOptions::default(),
    )
    .to_json();
    assert_eq!(selected["verify_command"], verify);
    assert_eq!(selected["receipt_command"], receipt);
    assert_eq!(
        selected["receipt_command_source"],
        "gap_ledger.receipt_command"
    );
    assert_eq!(
        selected["command_context"]["authority"],
        "advisory_display_only"
    );
    let packet = json!({"status": "actionable", "selected": selected});
    let summary = start_here_cli_summary(&packet, Path::new("packet.json"), Path::new("packet.md"));
    let markdown = render_start_here_markdown(&packet);
    for (step, label) in [
        ("verify", VERIFY_AFTER_EDIT_LABEL),
        ("receipt", RECEIPT_AFTER_VERIFY_LABEL),
    ] {
        let prefix = format!("{label}: ");
        let command = summary
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .and_then(crate::output::markdown::code_span_content)
            .ok_or_else(|| format!("missing displayed {step}: {summary}"))?;
        assert!(markdown.contains(&crate::output::markdown::code_span(&command)));
        // Print the native result and caller directory after the literal
        // displayed command. Wrapping must preserve both, even on failure.
        let replay = format!("{command}\nstatus=$?\nprintf '%s\\n' \"$status\"\npwd -P");
        let output = std::process::Command::new("bash")
            .args(["--noprofile", "--norc", "-c", &replay])
            .current_dir(&foreign)
            .output()
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&output.stdout);
        let expected_status = if step == "verify" { "128" } else { "0" };
        assert_eq!(text.lines().next(), Some(expected_status), "{text}");
        assert_eq!(
            text.lines().nth(1),
            foreign.to_str(),
            "caller CWD changed: {text}"
        );
    }
    let value = std::process::Command::new("git")
        .args(["config", "--local", "--get", "ripr.context"])
        .current_dir(&repo)
        .output()
        .map_err(|error| error.to_string())?;
    assert!(value.status.success());
    assert_eq!(String::from_utf8_lossy(&value.stdout).trim(), "selected");
    let decoy = std::process::Command::new("git")
        .args(["config", "--local", "--get", "ripr.context"])
        .current_dir(&foreign)
        .output()
        .map_err(|error| error.to_string())?;
    assert_eq!(decoy.status.code(), Some(1), "receipt wrote in the decoy");
    cleanup(&repo)?;
    cleanup(&foreign)
}

#[cfg(unix)]
#[test]
fn ledger_command_context_follows_physical_root_and_refuses_missing_root() -> Result<(), String> {
    let physical = temp_python_repo("physical")?;
    let decoy = temp_python_repo("lexical decoy")?;
    fs::create_dir(physical.join("child")).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(physical.join("child"), decoy.join("alias"))
        .map_err(|error| error.to_string())?;
    let selected_root = decoy.join("alias/..");
    let mut ledger = ledger_with_python_repairable_gap();
    ledger["records"][0]["verification_commands"] = json!(["git rev-parse --show-toplevel"]);
    let make = |root: &Path| {
        top_gap_from_record(
            &ledger["records"][0],
            &ledger,
            root,
            &FirstPrOptions::default(),
        )
        .to_json()
    };
    let selected = make(&selected_root);
    assert_eq!(
        selected["command_context"]["cwd"].as_str(),
        physical.to_str()
    );
    let command = selected["command_context"]["verify"]["bash"]
        .as_str()
        .ok_or("missing Bash")?;
    let run = |command: &str| {
        std::process::Command::new("bash")
            .args(["--noprofile", "--norc", "-c", command])
            .current_dir(&decoy)
            .output()
            .map_err(|error| error.to_string())
    };
    let output = run(command)?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        physical.to_string_lossy()
    );
    // A directory disappearing after generation also fails closed: the
    // printed command cannot fall through and run in the decoy.
    cleanup(&physical)?;
    let output = run(command)?;
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let unavailable = make(&selected_root);
    assert!(unavailable["command_context"]["cwd"].is_null());
    assert!(unavailable["command_context"]["verify"]["bash"].is_null());
    assert!(unavailable["command_context"]["receipt"]["bash"].is_null());
    let packet = json!({"status": "actionable", "selected": unavailable});
    let summary = start_here_cli_summary(&packet, Path::new("packet.json"), Path::new("packet.md"));
    assert!(summary.contains("Verify after the test edit unavailable:"));
    assert!(!summary.contains("`git rev-parse --show-toplevel`"));
    cleanup(&decoy)
}

// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn ledger_command_context_preserves_non_utf8_alias_parent_traversal() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;
    let original = temp_python_repo("non-utf8 physical")?;
    let mut bytes = original.as_os_str().as_encoded_bytes().to_vec();
    bytes.push(0xff);
    let physical = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    fs::rename(&original, &physical).map_err(|error| error.to_string())?;
    let decoy = temp_python_repo("non-utf8 alias decoy")?;
    run_git_setup(
        &physical,
        &["config", "--local", "ripr.context", "physical"],
    )?;
    run_git_setup(&decoy, &["config", "--local", "ripr.context", "decoy"])?;
    fs::create_dir(physical.join("child")).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(physical.join("child"), decoy.join("alias"))
        .map_err(|error| error.to_string())?;
    let root = decoy.join("alias/..");
    assert_eq!(
        root.canonicalize().map_err(|error| error.to_string())?,
        physical
    );
    let alias_options = FirstPrOptions {
        root: root.to_str().ok_or("alias is not UTF-8")?.to_string(),
        ..FirstPrOptions::default()
    };
    assert_eq!(
        alias_options.command_root(),
        crate::output::path::human_path(&root)
    );
    assert_eq!(
        alias_options.anchored_arg("artifact.json"),
        shell_arg(&crate::output::path::human_path(
            &root.join("artifact.json")
        ))
    );
    let mut ledger = ledger_with_python_repairable_gap();
    ledger["records"][0]["verification_commands"] =
        json!(["git config --local --get ripr.context"]);
    let selected = top_gap_from_record(
        &ledger["records"][0],
        &ledger,
        &root,
        &FirstPrOptions::default(),
    )
    .to_json();
    assert_eq!(
        selected["command_context"]["cwd"].as_str(),
        root.to_str(),
        "the lossless alias fallback must be reached"
    );
    let packet = json!({"status": "actionable", "selected": selected});
    let summary = start_here_cli_summary(&packet, Path::new("packet.json"), Path::new("packet.md"));
    let prefix = format!("{VERIFY_AFTER_EDIT_LABEL}: ");
    let command = summary
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(crate::output::markdown::code_span_content)
        .ok_or("missing displayed verification")?;
    let output = std::process::Command::new("bash")
        .args(["--noprofile", "--norc", "-c", &command])
        .current_dir(&decoy)
        .output()
        .map_err(|error| error.to_string())?;
    cleanup(&physical)?;
    cleanup(&decoy)?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "physical",
        "logical cd selected the alias parent instead of its physical target"
    );
    Ok(())
}

#[test]
fn ledger_command_context_underemits_unsupported_forms_without_rewriting_raw_commands()
-> Result<(), String> {
    let root = temp_python_repo("unsupported context")?;
    for command in [
        "cargo test && cargo test nearby",
        "cargo test > log",
        "cargo test $FILTER",
        "cargo test '*.rs'\ncargo test",
        "cargo test --filter $(whoami)",
        "cargo test \\",
    ] {
        let mut ledger = ledger_with_python_repairable_gap();
        ledger["records"][0]["verification_commands"] = json!([command]);
        let selected = top_gap_from_record(
            &ledger["records"][0],
            &ledger,
            &root,
            &FirstPrOptions::default(),
        )
        .to_json();
        assert_eq!(selected["verify_command"], command);
        assert!(
            selected["command_context"]["verify"]["bash"].is_null(),
            "{command}"
        );
        assert!(
            selected["command_context"]["verify"]["powershell"].is_null(),
            "{command}"
        );
        assert!(selected["command_context"]["verify"]["recovery"].is_string());
    }
    cleanup(&root)
}
#[test]
fn python_preview_gap_ledger_is_selected_for_start_here() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-preview")?;
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("mkdir app: {err}"))?;
    fs::write(
        repo.join("app/pricing.py"),
        "def calculate_discount(amount, threshold):\n    return amount >= threshold\n",
    )
    .map_err(|err| format!("write app/pricing.py: {err}"))?;
    run_git_setup(&repo, &["add", "app/pricing.py"])?;
    run_git_setup(&repo, &["commit", "-m", "change pricing"])?;
    write_json(
        &repo.join(DEFAULT_GAP_LEDGER),
        ledger_with_python_repairable_gap(),
    )?;

    let options = FirstPrOptions {
        preflight: true,
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "actionable");
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert_eq!(
        packet["selected"]["output_state"],
        START_HERE_PREVIEW_LIMITED
    );
    assert_eq!(packet["selected"]["language"], "python");
    assert_eq!(packet["selected"]["language_status"], "preview");
    assert_eq!(
        packet["selected"]["missing_discriminator"],
        "amount == threshold"
    );
    assert_eq!(
        packet["selected"]["verify_command"],
        "pytest tests/test_pricing.py::test_calculate_discount_smoke"
    );
    assert_eq!(
        packet["selected"]["receipt_command_source"],
        "gap_ledger.receipt_command"
    );
    // The receipt path is the file the printed receipt command writes.
    assert_eq!(
        packet["selected"]["receipt_path"],
        ".ripr/receipts/python-threshold.json"
    );
    let python_project = preflight_check(&packet, "python_project")?;
    assert_eq!(python_project["status"], "ok");
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains("Safe next action: repair one named gap `gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold`"));
    let bash = packet["selected"]["command_context"]["verify"]["bash"]
        .as_str()
        .ok_or("missing Python context")?;
    assert!(summary.contains(&format!(
        "Verify after the test edit: {}",
        crate::output::markdown::code_span(bash)
    )));
    assert!(bash.ends_with(" && pytest tests/test_pricing.py::test_calculate_discount_smoke)"));
    check_first_pr(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn python_ledger_older_than_the_named_test_edit_is_stale() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-stale-ledger")?;
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("mkdir app: {err}"))?;
    fs::create_dir_all(repo.join("tests")).map_err(|err| format!("mkdir tests: {err}"))?;
    fs::write(
        repo.join("app/pricing.py"),
        "def calculate_discount(amount, threshold):\n    return amount >= threshold\n",
    )
    .map_err(|err| format!("write app/pricing.py: {err}"))?;
    let test_file = repo.join("tests/test_pricing.py");
    fs::write(
        &test_file,
        "def test_calculate_discount_smoke():\n    pass\n",
    )
    .map_err(|err| format!("write tests/test_pricing.py: {err}"))?;
    run_git_setup(&repo, &["add", "app/pricing.py", "tests/test_pricing.py"])?;
    run_git_setup(&repo, &["commit", "-m", "change pricing"])?;
    let ledger_path = repo.join(DEFAULT_GAP_LEDGER);
    write_json(&ledger_path, ledger_with_python_repairable_gap())?;
    let ledger_written = fs::metadata(&ledger_path)
        .and_then(|metadata| metadata.modified())
        .map_err(|err| format!("ledger mtime: {err}"))?;
    let set_mtime = |path: &Path, at: std::time::SystemTime| -> Result<(), String> {
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(at))
            .map_err(|err| format!("set mtime {}: {err}", path.display()))
    };
    let options = FirstPrOptions::default();

    // The named test predates the ledger: the repair is still selected.
    set_mtime(
        &test_file,
        ledger_written - std::time::Duration::from_mins(1),
    )?;
    set_mtime(
        &repo.join("app/pricing.py"),
        ledger_written - std::time::Duration::from_mins(1),
    )?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "top_gap");

    // The operator edits the named test after the ledger: first-pr stops
    // repeating the old repair and routes to the refresh command.
    set_mtime(
        &test_file,
        ledger_written + std::time::Duration::from_mins(1),
    )?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "stale_artifact");
    let message = packet["selected"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("predates the last edit to `tests/test_pricing.py`"),
        "stale message must name the edited test: {message}"
    );
    let next = packet["selected"]["next_command"].as_str().unwrap_or("");
    assert!(
        next.starts_with("ripr check --root ") && next.contains("ripr reports gap-ledger"),
        "stale selection must route to the check-output refresh: {next}"
    );
    // The edit that made the evidence stale is usually uncommitted; a
    // refresh that reads HEAD selects the gap it just closed again.
    assert!(
        next.contains(" --base origin/main --worktree --json > "),
        "stale refresh must read the working tree: {next}"
    );
    assert!(packet["selected"].get("verify_command").is_none());
    check_blocked_packet_is_current(&repo, &options)?;
    cleanup(&repo)
}

/// Devin on #4429: with a supplied `--check-output`, the stale recovery
/// must rewrite that file, because the freshness check reads its
/// timestamp; a ledger-only command would block again on the next run.
#[test]
fn stale_recovery_rewrites_a_supplied_check_output() {
    let options = FirstPrOptions {
        check_output: Some("saved/check.json".to_string()),
        ..FirstPrOptions::default()
    };
    let ledger_only = regenerate_check_output_gap_ledger_command(&options);
    assert!(
        ledger_only.starts_with("ripr reports gap-ledger"),
        "{ledger_only}"
    );
    let rerun = rerun_check_output_gap_ledger_command(&options);
    let (check, ledger) = rerun.split_once(" && ").unwrap_or((rerun.as_str(), ""));
    assert!(check.starts_with("ripr check --root "), "{rerun}");
    assert!(check.ends_with("saved/check.json"), "{rerun}");
    assert!(check.contains(" --worktree --json > "), "{rerun}");
    assert_eq!(ledger, ledger_only);
}

/// The stale branch itself must route a supplied `--check-output` to the
/// rewriting command, not the ledger-only one.
#[test]
fn stale_supplied_check_output_routes_to_a_check_rerun() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-stale-check-output")?;
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("mkdir app: {err}"))?;
    let source = repo.join("app/pricing.py");
    fs::write(
        &source,
        "def calculate_discount(amount, threshold):\n    return amount >= threshold\n",
    )
    .map_err(|err| format!("write app/pricing.py: {err}"))?;
    run_git_setup(&repo, &["add", "app/pricing.py"])?;
    run_git_setup(&repo, &["commit", "-m", "change pricing"])?;
    let check_output = repo.join(DEFAULT_CHECK_OUTPUT);
    write_json(
        &check_output,
        current_check_output_with_python_repair_card(&repo)?,
    )?;
    let written = fs::metadata(&check_output)
        .and_then(|metadata| metadata.modified())
        .map_err(|err| format!("check output mtime: {err}"))?;
    fs::write(
        &source,
        "def calculate_discount(amount, threshold):\n    return amount > threshold\n",
    )
    .map_err(|err| format!("edit app/pricing.py: {err}"))?;
    fs::File::options()
        .write(true)
        .open(&source)
        .and_then(|file| file.set_modified(written + std::time::Duration::from_mins(1)))
        .map_err(|err| format!("set mtime: {err}"))?;

    let options = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "stale_artifact");
    let next = packet["selected"]["next_command"].as_str().unwrap_or("");
    let (check, _) = next.split_once(" && ").unwrap_or((next, ""));
    assert!(
        check.starts_with("ripr check --root ") && check.ends_with(DEFAULT_CHECK_OUTPUT),
        "stale recovery must rewrite the supplied check output: {next}"
    );
    cleanup(&repo)
}

/// MCP agent walk (2026-09-29): on the Python route the printed
/// receipt records only the verify status it is given, and nothing on
/// the route showed whether the gap moved after the test edit. With the
/// check report the gap came from on disk, first-pr names the static
/// re-check: check over the working tree, then `ripr outcome` against
/// that report. Without the report there is nothing to compare, so no
/// re-check is offered.
#[test]
fn python_top_gap_names_the_static_recheck_after_verify() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-static-recheck")?;
    let check = boundary_check_output(&repo)?;
    let options = FirstPrOptions::default();
    let check_path = repo.join(DEFAULT_CHECK_OUTPUT);
    write_json(&check_path, check.clone())?;
    materialize_check_output_gap_ledger(
        &repo,
        &FirstPrOptions {
            root: repo.to_str().ok_or("non-UTF8 fixture root")?.to_string(),
            check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
            ..FirstPrOptions::default()
        },
        None,
    )?;
    let ledger = read_packet(&repo.join(DEFAULT_GAP_LEDGER))?;
    fs::remove_file(&check_path).map_err(|err| format!("remove check: {err}"))?;

    // No check report on disk: nothing to compare against.
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert!(
        packet["selected"].get("static_recheck_command").is_none(),
        "{packet}"
    );

    // A `ripr outcome` receipt compares snapshots itself: no re-check.
    write_json(&check_path, check.clone())?;
    let mut outcome_ledger = ledger.clone();
    outcome_ledger["records"][0]["receipt_command"] =
        json!("ripr outcome --before .ripr/before.json --after .ripr/after.json --format json");
    write_json(&repo.join(DEFAULT_GAP_LEDGER), outcome_ledger)?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert!(
        packet["selected"].get("static_recheck_command").is_none(),
        "{packet}"
    );

    // A `receipt write` receipt with the check report on disk.
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger.clone())?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "top_gap");
    let before = options.anchored_arg(DEFAULT_CHECK_OUTPUT);
    let after = options.anchored_arg("target/ripr/reports/check.after.json");
    let expected = format!(
        "ripr check --root {} --base origin/main --worktree --json > {after} && ripr outcome --before {before} --after {after}",
        bound_arg(".")
    );
    assert_eq!(packet["selected"]["static_recheck_command"], expected);
    assert!(
        before.ends_with("target/ripr/reports/check.json"),
        "{before}"
    );
    assert!(
        after.ends_with("target/ripr/reports/check.after.json"),
        "{after}"
    );

    let summary = start_here_cli_summary(
        &packet,
        Path::new("start-here.json"),
        Path::new("start-here.md"),
    );
    let status_line = format!("{RECEIPT_STATUS_LABEL}: {RECEIPT_STATUS_STEP}\n");
    let recheck_line = format!("{STATIC_RECHECK_LABEL} (Bash): `{expected}`\n");
    let boundary_line = format!("{RECEIPT_BOUNDARY_LABEL}: {RECEIPT_BOUNDARY_STEP}\n");
    let status_at = summary.find(&status_line).ok_or(summary.clone())?;
    let recheck_at = summary.find(&recheck_line).ok_or(summary.clone())?;
    let boundary_at = summary.find(&boundary_line).ok_or(summary.clone())?;
    assert!(
        status_at < recheck_at && recheck_at < boundary_at,
        "{summary}"
    );
    assert!(
        summary.contains(&format!("{STATIC_RECHECK_LABEL} (PowerShell 2/2): `ripr outcome --before {before} --after {after}`")),
        "{summary}"
    );
    assert!(
        RECEIPT_BOUNDARY_STEP.contains("does not re-check the gap")
            && RECEIPT_BOUNDARY_STEP.contains("not a runtime or mutation result"),
        "{RECEIPT_BOUNDARY_STEP}"
    );
    let markdown = render_start_here_markdown(&packet);
    assert!(
        markdown.contains(&format!("- {STATIC_RECHECK_LABEL} (Bash): `{expected}`\n"))
            && markdown.contains(&format!(
                "- {RECEIPT_BOUNDARY_LABEL}: {RECEIPT_BOUNDARY_STEP}\n"
            )),
        "{markdown}"
    );
    check_first_pr(&repo, &options)?;

    let mut unstamped = ledger.clone();
    unstamped["check_output_provenance"]["source_subject"] = Value::Null;
    write_json(&repo.join(DEFAULT_GAP_LEDGER), unstamped)?;
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    assert!(packet["commands"]["verify"].is_null());
    check_blocked_packet_is_current(&repo, &options)?;

    // Provenance: the before report is the one the ledger was built from,
    // never the default path merely because it exists.
    let recheck_for = |ledger: &Value, options: &FirstPrOptions| -> Result<Value, String> {
        write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger.clone())?;
        write_first_pr(&repo, options)?;
        let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
        assert_eq!(packet["selected"]["state"], "top_gap", "{packet}");
        Ok(packet["selected"]["static_recheck_command"].clone())
    };
    let mut unnamed = ledger.clone();
    let fields = unnamed.as_object_mut().ok_or("ledger object")?;
    fields.remove("check_output_provenance");
    fields.remove("inputs");
    assert_eq!(recheck_for(&unnamed, &options)?, Value::Null);
    unnamed["inputs"] = json!({"source_kind": "records", "records": DEFAULT_CHECK_OUTPUT});
    assert_eq!(recheck_for(&unnamed, &options)?, Value::Null);
    let mut saved = ledger.clone();
    saved["inputs"]["records"] = json!("saved/check.json");
    assert_eq!(
        recheck_for(&saved, &options)?,
        Value::Null,
        "an absent named report must not fall back to the default check.json"
    );
    write_json(&repo.join("saved/check.json"), check)?;
    let saved_before = options.anchored_arg("saved/check.json");
    let saved_after = options.anchored_arg("saved/check.after.json");
    assert_eq!(
        recheck_for(&saved, &options)?,
        json!(format!(
            "ripr check --root {} --base origin/main --worktree --json > {saved_after} && ripr outcome --before {saved_before} --after {saved_after}",
            bound_arg(".")
        ))
    );
    cleanup(&repo)
}

#[test]
fn python_check_output_materializes_gap_ledger_for_start_here() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-check-output")?;
    fs::create_dir_all(repo.join("app")).map_err(|err| format!("mkdir app: {err}"))?;
    fs::write(
        repo.join("app/pricing.py"),
        "def calculate_discount(amount, threshold):\n    return amount >= threshold\n",
    )
    .map_err(|err| format!("write app/pricing.py: {err}"))?;
    run_git_setup(&repo, &["add", "app/pricing.py"])?;
    run_git_setup(&repo, &["commit", "-m", "change pricing"])?;
    write_json(
        &repo.join(DEFAULT_CHECK_OUTPUT),
        current_check_output_with_python_repair_card(&repo)?,
    )?;

    let options = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        preflight: true,
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;

    let ledger = read_packet(&repo.join(DEFAULT_GAP_LEDGER))?;
    assert_eq!(ledger["inputs"]["source_kind"], "check_output");
    assert_eq!(ledger["inputs"]["records"], DEFAULT_CHECK_OUTPUT);
    assert_eq!(
        ledger["records"][0]["projection_eligibility"]["agent_packet"]["eligible"],
        true
    );
    let ledger_receipt_cmd = ledger["records"][0]["receipt_command"]
        .as_str()
        .unwrap_or("");
    assert!(
        ledger_receipt_cmd.starts_with("ripr receipt write --gap "),
        "ledger receipt_command must be canonical ripr receipt write, got: {ledger_receipt_cmd}"
    );
    assert!(
        !ledger_receipt_cmd.contains("ripr outcome"),
        "ledger receipt_command must not contain ripr outcome, got: {ledger_receipt_cmd}"
    );

    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "actionable");
    assert_eq!(packet["inputs"]["check_output"], DEFAULT_CHECK_OUTPUT);
    assert_eq!(packet["selected"]["source_artifact"], DEFAULT_GAP_LEDGER);
    assert_eq!(
        packet["selected"]["receipt_command_source"],
        "gap_ledger.receipt_command"
    );
    let packet_receipt_cmd = packet["selected"]["receipt_command"].as_str().unwrap_or("");
    assert!(
        packet_receipt_cmd.starts_with("ripr receipt write --gap "),
        "packet receipt_command must be canonical ripr receipt write, got: {packet_receipt_cmd}"
    );
    assert!(
        !packet_receipt_cmd.contains("ripr outcome"),
        "packet receipt_command must not contain ripr outcome, got: {packet_receipt_cmd}"
    );
    // The gap id carries shell metacharacters (`>=`), so both presented
    // forms must quote it: unquoted, bash truncates the argument at `>`
    // and redirects to a file literally named `=threshold` (PR #3625
    // review round 3, coderabbit).
    // Issue #3872: the packet redirect anchors at the resolved --root.
    let quoted_id = shell_arg(
        "gap:pr:gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
    );
    assert_eq!(
        packet["selected"]["agent_packet_command"],
        format!(
            "ripr agent packet --root {} --gap-ledger {} --gap-id {quoted_id} --json > {}",
            bound_arg("."),
            shell_arg(&anchored_redirect_target(".", DEFAULT_GAP_LEDGER)),
            shell_arg(&anchored_redirect_target(
                ".",
                "target/ripr/workflow/agent-packet.json"
            ))
        )
    );
    let quoted_id =
        "gap:pr:gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold";
    let markdown = render_start_here_markdown(&packet);
    assert!(
        markdown.contains(&format!("--gap-id {} --json >", shell_arg(quoted_id))),
        "rendered command form must quote the gap id:\n{markdown}"
    );
    if cfg!(windows) {
        // The redirect command still earns a translated PowerShell form
        // (guarded BOM-free write); the double-quoted gap id passes
        // through it verbatim (#7729).
        assert!(
            markdown.contains(&format!(
                "--gap-id {} --json) | Out-String",
                shell_arg(quoted_id)
            )),
            "rendered powershell form must quote the gap id:\n{markdown}"
        );
    } else {
        assert!(
            markdown.contains(&format!("--gap-id '{quoted_id}' --json) | Out-String")),
            "rendered powershell form must quote the gap id:\n{markdown}"
        );
    }
    let packet_artifact = packet["artifacts"]
        .as_array()
        .and_then(|artifacts| {
            artifacts
                .iter()
                .find(|artifact| artifact["id"] == "agent_packet")
        })
        .ok_or_else(|| "agent-packet artifact missing".to_string())?;
    assert_eq!(
        packet_artifact["regeneration_command"],
        packet["selected"]["agent_packet_command"]
    );
    assert!(repo.join(DEFAULT_GAP_LEDGER).is_file());
    assert!(
        repo.join(with_extension(DEFAULT_GAP_LEDGER, "md"))
            .is_file()
    );
    check_first_pr(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn python_wrong_owner_check_output_is_not_selected_for_start_here() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-wrong-owner")?;
    write_json(
        &repo.join(DEFAULT_CHECK_OUTPUT),
        serde_json::from_str(include_str!(
            "../../../../../fixtures/python_adversarial_same_method_other_class/expected/check.json"
        ))
        .map_err(|error| format!("parse wrong-owner Python fixture: {error}"))?,
    )?;

    let options = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;

    let ledger = read_packet(&repo.join(DEFAULT_GAP_LEDGER))?;
    assert_eq!(ledger["records"].as_array().map(Vec::len), Some(1));
    assert_eq!(ledger["records"][0]["language"], "python");
    assert_eq!(ledger["records"][0]["language_status"], "preview");
    assert_eq!(
        ledger["records"][0]["projection_eligibility"]["agent_packet"]["eligible"],
        false
    );
    assert!(ledger["records"][0]["receipt_command"].is_null());
    assert_eq!(ledger["summary"]["projection_agent_packet_eligible"], 0);

    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "blocked");
    assert_eq!(packet["selected"]["state"], "blocked_artifact");
    // The fixture check JSON records a relative root (#17618).
    assert_eq!(
        packet["selected"]["reason_code"],
        "check_output_relative_root"
    );
    assert!(packet["selected"]["gap_id"].is_null());
    assert!(packet["selected"]["receipt_command"].is_null());
    assert!(packet["selected"]["agent_packet_command"].is_null());
    let packet_artifact = packet["artifacts"]
        .as_array()
        .and_then(|artifacts| {
            artifacts
                .iter()
                .find(|artifact| artifact["id"] == "agent_packet")
        })
        .ok_or_else(|| "agent-packet artifact missing".to_string())?;
    assert!(packet_artifact["regeneration_command"].is_null());
    assert!(packet["commands"]["agent_packet"].is_null());
    assert!(packet["commands"]["verify"].is_null());
    assert!(packet["commands"]["receipt"].is_null());
    let markdown = fs::read_to_string(repo.join(DEFAULT_OUT_DIR).join(START_HERE_MD))
        .map_err(|error| format!("read wrong-owner start-here Markdown: {error}"))?;
    assert!(!markdown.contains("ripr agent packet"));
    assert!(!markdown.contains("ripr receipt write"));
    cleanup(&repo)
}

#[test]
fn python_no_strong_oracle_check_output_is_selected_for_start_here() -> Result<(), String> {
    let repo = temp_python_repo("first-pr-python-no-strong-oracle")?;
    write_json(
        &repo.join(DEFAULT_CHECK_OUTPUT),
        boundary_check_output(&repo)?,
    )?;
    let options = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;

    let ledger = read_packet(&repo.join(DEFAULT_GAP_LEDGER))?;
    if ledger["records"][0]["projection_eligibility"]["agent_packet"]["eligible"] != true
        || ledger["summary"]["projection_agent_packet_eligible"] != 1
        || ledger["records"][0]["receipt_command"].is_null()
    {
        return Err(
            "boundary fixture did not materialize eligible receipt-backed ledger record"
                .to_string(),
        );
    }
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    if packet["status"] != "actionable"
        || packet["selected"]["state"] != "top_gap"
        || packet["commands"]["agent_packet"].is_null()
        || packet["commands"]["verify"].is_null()
        || packet["commands"]["receipt"].is_null()
    {
        return Err(
            "boundary fixture did not produce a concrete first-PR packet route".to_string(),
        );
    }
    cleanup(&repo)
}

#[test]
fn python_preview_projection_eligibility_fails_closed() {
    let mut record = ledger_with_python_repairable_gap()["records"][0].clone();
    let record_ref = &record;
    assert!(is_first_run_repairable_gap(&record_ref));

    record["projection_eligibility"]["agent_packet"]["eligible"] = json!(false);
    let record_ref = &record;
    assert!(!is_first_run_repairable_gap(&record_ref));

    if let Some(object) = record.as_object_mut() {
        object.remove("projection_eligibility");
    }
    let record_ref = &record;
    assert!(!is_first_run_repairable_gap(&record_ref));

    record["projection_eligibility"] = json!("malformed");
    let record_ref = &record;
    assert!(!is_first_run_repairable_gap(&record_ref));
}

#[cfg(feature = "lang-typescript")]
#[test]
fn nested_typescript_package_command_context_uses_package_root() -> Result<(), String> {
    let repo = temp_typescript_repo("first-pr-ts-nested-package")?;
    let package_root = repo.join("packages/auth");
    fs::create_dir_all(package_root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
    fs::create_dir_all(package_root.join("tests")).map_err(|err| format!("mkdir: {err}"))?;
    fs::write(
        package_root.join("package.json"),
        r#"{"name":"auth","devDependencies":{"jest":">=0"}}"#,
    )
    .map_err(|err| format!("write package.json: {err}"))?;
    fs::write(
        package_root.join("src/token.ts"),
        "export function createToken(userId: string) { return `tok-${userId}`; }\n",
    )
    .map_err(|err| format!("write token.ts: {err}"))?;
    run_git_setup(&repo, &["add", "packages/auth"])?;
    run_git_setup(&repo, &["commit", "-m", "nested auth package"])?;
    let mut ledger = ledger_with_typescript_repairable_gap();
    ledger["records"][0]["typescript_package_root"] = json!("packages/auth");
    ledger["records"][0]["verification_commands"] = json!(["pnpm exec jest tests/token.test.ts"]);
    ledger["records"][0]["anchor"]["file"] = json!("packages/auth/src/token.ts");
    write_json(&repo.join(DEFAULT_GAP_LEDGER), ledger.clone())?;
    let options = FirstPrOptions::default();
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    let cwd = packet["selected"]["command_context"]["cwd"]
        .as_str()
        .ok_or("missing command_context.cwd")?;
    assert!(
        cwd.replace('\\', "/").ends_with("packages/auth"),
        "expected package-root cwd, got {cwd}"
    );
    let bash = packet["selected"]["command_context"]["verify"]["bash"]
        .as_str()
        .ok_or("missing verify bash form")?;
    assert!(
        bash.contains("pnpm exec jest tests/token.test.ts"),
        "{bash}"
    );
    assert!(
        bash.contains("packages/auth"),
        "markdown verify form must name the package directory: {bash}"
    );
    let receipt_bash = packet["selected"]["command_context"]["receipt"]["bash"]
        .as_str()
        .ok_or("missing receipt bash form")?;
    assert!(
        !receipt_bash.contains("packages/auth"),
        "receipt form must stay workspace-rooted: {receipt_bash}"
    );
    assert!(
        receipt_bash.contains("target/ripr/receipts"),
        "receipt form must name the workspace receipt path: {receipt_bash}"
    );
    check_first_pr(&repo, &options)?;
    cleanup(&repo)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_preview_gap_ledger_is_selected_for_start_here() -> Result<(), String> {
    let repo = temp_typescript_repo("first-pr-typescript-preview")?;
    fs::create_dir_all(repo.join("src")).map_err(|err| format!("mkdir src: {err}"))?;
    fs::write(
        repo.join("src/discount.ts"),
        "export function applyDiscount(amount: number, threshold: number) { return amount >= threshold ? 50 : 0; }\n",
    )
    .map_err(|err| format!("write src/discount.ts: {err}"))?;
    run_git_setup(&repo, &["add", "src/discount.ts"])?;
    run_git_setup(&repo, &["commit", "-m", "change discount"])?;
    write_json(
        &repo.join(DEFAULT_GAP_LEDGER),
        ledger_with_typescript_repairable_gap(),
    )?;

    let options = FirstPrOptions {
        preflight: true,
        ..FirstPrOptions::default()
    };
    write_first_pr(&repo, &options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    assert_eq!(packet["status"], "actionable");
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert_eq!(
        packet["selected"]["output_state"],
        START_HERE_PREVIEW_LIMITED
    );
    assert_eq!(packet["selected"]["language"], "typescript");
    assert_eq!(packet["selected"]["language_status"], "preview");
    assert_eq!(
        packet["selected"]["missing_discriminator"],
        "amount == threshold"
    );
    assert_eq!(
        packet["selected"]["verify_command"],
        "jest tests/discount.test.ts"
    );
    let typescript_project = preflight_check(&packet, "typescript_project")?;
    assert_eq!(typescript_project["status"], "ok");
    let summary = start_here_cli_summary(
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(
        "Safe next action: repair one named gap `gap:typescript:typescript_preview:2396aec1`"
    ));
    let bash = packet["selected"]["command_context"]["verify"]["bash"]
        .as_str()
        .ok_or("missing TypeScript context")?;
    assert!(summary.contains(&format!(
        "Verify after the test edit: {}",
        crate::output::markdown::code_span(bash)
    )));
    assert!(bash.ends_with(" && jest tests/discount.test.ts)"));
    check_first_pr(&repo, &options)?;
    cleanup(&repo)
}

#[test]
fn preflight_recovery_commands_pair_shell_forms_for_apostrophe_root_and_refs() -> Result<(), String>
{
    let repo = temp_repo("first-pr-owner's repo")?;
    let hostile = "topic's;touch marker";
    for (base, head, check_id, count) in [
        ("HEAD", hostile, "git_head", 1),
        (hostile, "HEAD", "git_base", 1),
        ("origin/topic's;touch marker", "HEAD", "git_base", 2),
        ("HEAD", "HEAD", "git_diff", 1),
    ] {
        let options = FirstPrOptions {
            root: repo.display().to_string(),
            base: base.to_string(),
            head: head.to_string(),
            preflight: true,
            ..FirstPrOptions::default()
        };
        let packet = render_start_here_packet(&repo, &options);
        let check = preflight_check(&packet, check_id)?;
        let commands = check["recovery_commands"]
            .as_array()
            .ok_or("preflight did not carry executable recovery commands")?;
        assert_eq!(commands.len(), count, "{check_id}: {packet}");
        assert_eq!(
            packet["preflight"]["recovery_commands"],
            check["recovery_commands"]
        );
        assert_eq!(
            packet["preflight"]["recovery_guidance"],
            check["recovery_guidance"]
        );
        let markdown = render_start_here_markdown(&packet);
        if check_id == "git_diff" {
            assert!(
                markdown.contains("pass the commit before the work (for example `--base HEAD~1`"),
                "{markdown}"
            );
            assert!(markdown.contains("--base HEAD~1"), "{markdown}");
            let next = check["next_command"]
                .as_str()
                .ok_or("git_diff next_command missing")?;
            let suggested_base = shell_arg(&format!("{head}~1"));
            assert!(
                next.contains(&format!("--base {suggested_base}")),
                "no-diff next_command must shell_arg <head>~1, got {next}"
            );
            assert!(
                next.contains(&format!("--head {}", shell_arg(head))),
                "no-diff next_command must shell_arg --head, got {next}"
            );
        }
        for (index, command) in commands.iter().enumerate() {
            let bash = command.as_str().ok_or("recovery command is not a string")?;
            assert!(bash.contains(&shell_arg(&options.command_root())), "{bash}");
            let powershell = crate::output::markdown::powershell_command(bash)
                .ok_or_else(|| format!("recovery cannot be translated: {bash}"))?;
            if cfg!(windows) {
                // The Windows double-quote form is already
                // PowerShell-parseable, so the render states it runs
                // unchanged instead of repeating an identical second
                // form (#7729).
                assert!(
                    markdown.contains("It runs unchanged in cmd.exe, PowerShell, and Git Bash."),
                    "{markdown}"
                );
            } else {
                assert!(
                    markdown.contains(&format!("Recovery step {} (PowerShell):", index + 1)),
                    "{markdown}"
                );
                assert!(
                    markdown.contains(&crate::output::markdown::code_span(&powershell)),
                    "{markdown}"
                );
            }
        }
        if count == 2 {
            assert!(
                commands[0]
                    .as_str()
                    .is_some_and(|command| command.contains(" fetch origin -- "))
            );
            // The fetch names its destination, so it works in a
            // single-branch checkout too.
            assert!(
                commands[0]
                    .as_str()
                    .is_some_and(|command| command.contains("refs/remotes/origin/topic")
                        && command.contains("+refs/heads/")),
                "{commands:?}"
            );
        }
        assert_eq!(render_start_here_markdown(&packet), markdown);
    }
    cleanup(&repo)
}

#[test]
fn preflight_diff_failure_carries_the_same_shell_recovery_steps() -> Result<(), String> {
    let repo = temp_cargo_root("first-pr-diff-error-owner's repo")?;
    run_git_setup(&repo, &["init", "--object-format=sha1", "--template="])?;
    run_git_setup(&repo, &["config", "gc.auto", "0"])?;
    run_git_setup(&repo, &["config", "commit.gpgsign", "false"])?;
    init_git_repo(&repo)?;
    fs::write(repo.join("changed.txt"), "changed\n")
        .map_err(|error| format!("write diff-error fixture: {error}"))?;
    run_git_setup(&repo, &["add", "changed.txt"])?;
    run_git_setup(&repo, &["commit", "-m", "change fixture"])?;
    let tree = run_git(&repo, &git_args(&["rev-parse", "HEAD^{tree}"]))?;
    let tree = tree.stdout.trim();
    if tree.len() != 40 || !tree.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("fixture did not produce a SHA-1 tree: {tree:?}"));
    }
    // Only the fixture's loose tree is removed. Both commit refs still
    // resolve, but diff must inspect a missing tree and fail after that.
    let object = repo.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
    fs::remove_file(&object)
        .map_err(|error| format!("remove fixture tree {}: {error}", object.display()))?;
    let options = FirstPrOptions {
        root: repo.display().to_string(),
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        preflight: true,
        ..FirstPrOptions::default()
    };
    let packet = render_start_here_packet(&repo, &options);
    assert_eq!(preflight_check(&packet, "git_base")?["status"], "ok");
    assert_eq!(preflight_check(&packet, "git_head")?["status"], "ok");
    let diff = preflight_check(&packet, "git_diff")?;
    assert_eq!(diff["status"], "needs_attention", "{packet}");
    assert!(
        diff["message"]
            .as_str()
            .is_some_and(|message| message.contains("Could not inspect diff range")),
        "{packet}"
    );
    assert_eq!(diff["recovery_commands"].as_array().map(Vec::len), Some(1));
    let markdown = render_start_here_markdown(&packet);
    if cfg!(windows) {
        // The Windows double-quote form is already PowerShell-parseable,
        // so the render states it runs unchanged instead of a second,
        // identical form (#7729).
        assert!(
            markdown.contains("It runs unchanged in cmd.exe, PowerShell, and Git Bash."),
            "{markdown}"
        );
    } else {
        assert!(
            markdown.contains("Recovery step 1 (PowerShell):"),
            "{markdown}"
        );
    }
    cleanup(&repo)
}

#[test]
fn preflight_reports_missing_git_base_and_config_defaults() -> Result<(), String> {
    let repo = temp_repo("first-pr-preflight-missing-base")?;
    fs::write(repo.join("Cargo.toml"), "[workspace]\n")
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
    run_git_ok(&repo, &["init"])?;
    let options = FirstPrOptions {
        base: "origin/missing-base".to_string(),
        preflight: true,
        ..FirstPrOptions::default()
    };
    let packet = render_start_here_packet(&repo, &options);
    assert_eq!(packet["preflight"]["status"], "needs_attention");
    assert_eq!(packet["preflight"]["mode"], "write");
    let base = preflight_check(&packet, "git_base")?;
    assert_eq!(base["status"], "needs_attention");
    assert!(
        base["next_command"]
            .as_str()
            .is_some_and(|command| command.contains(&format!(
                "git fetch origin -- {}",
                shell_arg("+refs/heads/missing-base:refs/remotes/origin/missing-base")
            )))
    );
    let config = preflight_check(&packet, "ripr_config")?;
    assert_eq!(config["status"], "defaulted");
    assert!(
        config["message"]
            .as_str()
            .is_some_and(|message| message.contains("built-in advisory defaults"))
    );
    cleanup(&repo)
}

#[test]
fn preflight_reports_output_path_that_is_not_a_directory() -> Result<(), String> {
    let repo = temp_repo("first-pr-preflight-output-file")?;
    fs::write(repo.join("Cargo.toml"), "[workspace]\n")
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
    fs::write(repo.join("start-here.out"), "not a directory")
        .map_err(|err| format!("write output placeholder: {err}"))?;
    let options = FirstPrOptions {
        out_dir: "start-here.out".to_string(),
        preflight: true,
        ..FirstPrOptions::default()
    };
    let packet = render_start_here_packet(&repo, &options);
    let output = preflight_check(&packet, "output_dir")?;
    assert_eq!(output["status"], "needs_attention");
    assert!(
        output["message"]
            .as_str()
            .is_some_and(|message| message.contains("is not a directory"))
    );
    cleanup(&repo)
}

/// The checked-in fixtures pin Linux-rendered bytes: bash single-quote
/// quoting and the bash shell disclosure. Since #7729 the packet renders
/// host quoting and a host shell claim, so a byte comparison against the
/// Linux fixtures is host-dependent by design. The hosted Linux gate keeps
/// full corpus coverage; Windows packet coverage stays with the
/// host-aware packet tests above.
#[cfg(not(windows))]
#[test]
fn first_successful_pr_fixture_corpus_matches_expected_outputs() -> Result<(), String> {
    let corpus = fixture_repo_root()?.join("fixtures/first_successful_pr");
    let manifest = read_packet(&corpus.join("corpus.json"))?;
    let cases = manifest
        .get("cases")
        .and_then(Value::as_array)
        .ok_or_else(|| "first_successful_pr corpus is missing cases".to_string())?;
    for case in cases {
        let case_id = string_path(case, &["id"])
            .ok_or_else(|| "first_successful_pr case is missing id".to_string())?;
        // Without `lang-typescript` first-use detection is inert (same
        // as `ripr check`), so the TypeScript route does not apply.
        if cfg!(not(feature = "lang-typescript")) && case_id.starts_with("typescript-") {
            continue;
        }
        let ledger = corpus
            .join(&case_id)
            .join("inputs/reports/gap-decision-ledger.json");
        let before = checked_in_stamp(&ledger)?;
        assert_first_successful_pr_case(&corpus, &case_id)?;
        // #19398: the gap ledger tests embed a corpus ledger, so a touched
        // checkout makes the next library test build start over.
        assert_eq!(
            checked_in_stamp(&ledger)?,
            before,
            "{case_id}: the corpus run must leave the checked-in ledger untouched"
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn checked_in_stamp(path: &Path) -> Result<(SystemTime, Vec<u8>), String> {
    let modified = fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_err(|err| format!("stat {}: {err}", path.display()))?;
    let bytes = fs::read(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    Ok((modified, bytes))
}

fn ledger_with_repairable_gap() -> Value {
    json!({
        "schema_version": "0.1",
        "kind": "gap_decision_ledger",
        "records": [
            {
                "gap_id": "gap:pr:pricing:threshold-boundary",
                "canonical_gap_id": "gap:rust:pricing:discount:threshold-boundary",
                "kind": "MissingBoundaryAssertion",
                "language": "rust",
                "language_status": "stable",
                "scope": "pr_local",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "changed_behavior": "amount >= threshold",
                "anchor": {
                    "file": "src/pricing.rs",
                    "line": 42,
                    "owner": "pricing::discount",
                    "dedupe_fingerprint": "gap:rust:pricing:discount:threshold-boundary"
                },
                "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/pricing.rs",
                    "assertion_shape": "assert_eq!(discount(100, 100), 90)"
                },
                "verification_commands": [
                    "cargo xtask fixtures boundary_gap",
                    "cargo xtask goldens check"
                ]
            }
        ]
    })
}

fn ledger_with_typescript_repairable_gap() -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "records": [
            {
                "gap_id": "gap:pr:gap:typescript:typescript_preview:2396aec1",
                "canonical_gap_id": "gap:typescript:typescript_preview:2396aec1",
                "kind": "MissingBoundaryAssertion",
                "language": "typescript",
                "language_status": "preview",
                "scope": "pr_local",
                "current_evidence_strength": "weakly_exposed",
                "changed_behavior": "amount == threshold",
                "missing_discriminator": "amount == threshold",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "static_limit_kind": "typescript_preview",
                "static_limit_detail": "TypeScript repair packets are preview advisory evidence.",
                "anchor": {
                    "file": "src/discount.ts",
                    "line": 2,
                    "owner": "applyDiscount",
                    "dedupe_fingerprint": "gap:typescript:typescript_preview:2396aec1"
                },
                "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/discount.test.ts",
                    "related_test": "tests/discount.test.ts::applyDiscount applies discount when amount meets threshold",
                    "assertion_shape": "expect(result).toBe(50)",
                    "missing_discriminator": "amount == threshold",
                    "changed_behavior": "amount == threshold",
                    "stop_conditions": [
                        "Stop if the TypeScript preview packet loses repair_packet_ready=true.",
                        "Stop if the verification command cannot run from this workspace.",
                        "Stop if the repair appears to require a production-code edit."
                    ]
                },
                "verification_commands": [
                    "jest tests/discount.test.ts"
                ],
                "receipt_command": "ripr receipt write --gap gap:typescript:typescript_preview:2396aec1 --verify-cmd 'jest tests/discount.test.ts' --out target/ripr/receipts/gap-typescript-typescript-preview-2396aec1.targeted-test-outcome.json"
            }
        ]
    })
}

/// #10709: the recommended gap-bound start is derived only from a record
/// the shared agent-packet validator accepts, so a record it refuses (or
/// another language, or a non-actionable gap) recommends nothing.
#[cfg(feature = "lang-typescript")]
#[test]
fn recommended_repair_command_follows_the_shared_validator_and_fails_closed() -> Result<(), String>
{
    let mut record = ledger_with_typescript_repairable_gap()["records"][0].clone();
    record["projection_eligibility"] = json!({
        "agent_packet": {"eligible": true, "reason": "bounded_repair_route"}
    });
    // The shared projection check also requires a current candidate.
    record["source_currentness"] = json!("candidate_current");
    let options = FirstPrOptions {
        base: "HEAD~1".to_string(),
        ..FirstPrOptions::default()
    };
    let ledger = json!({
        "analysis_outcome": {"analysis_complete": true},
        "records": [record.clone()]
    });
    let command = recommended_gap_repair_command(&record, &ledger, &options)
        .ok_or("validator-accepted TypeScript record must recommend the start")?;
    let base = crate::agent::loop_commands::shell_arg("HEAD~1");
    #[cfg(unix)]
    assert_eq!(base, "'HEAD~1'");
    assert!(
        command.starts_with(&format!(
            "ripr agent repair --gap-id gap:typescript:typescript_preview:2396aec1 --base {base} --root "
        )),
        "{command}"
    );
    assert!(command.ends_with(" --phase before"), "{command}");

    // Negative: the ledger's analysis outcome missing, incomplete or
    // bounded withholds the recommendation, as `check` withholds the start.
    let mut missing_outcome = ledger.clone();
    if let Some(object) = missing_outcome.as_object_mut() {
        object.remove("analysis_outcome");
    }
    assert_eq!(
        recommended_gap_repair_command(&record, &missing_outcome, &options),
        None
    );
    let mut incomplete = ledger.clone();
    incomplete["analysis_outcome"]["analysis_complete"] = json!(false);
    assert_eq!(
        recommended_gap_repair_command(&record, &incomplete, &options),
        None
    );
    let mut bounded = ledger.clone();
    bounded["run_limitations"] = json!([{"kind": "bounded"}]);
    assert_eq!(
        recommended_gap_repair_command(&record, &bounded, &options),
        None
    );
    // Negative: a canonical gap id shared by two records is ambiguous.
    let mut shared = ledger.clone();
    shared["records"] = json!([record.clone(), record.clone()]);
    assert_eq!(
        recommended_gap_repair_command(&record, &shared, &options),
        None
    );

    let mut ineligible = record.clone();
    ineligible["projection_eligibility"]["agent_packet"]["eligible"] = json!(false);
    assert_eq!(
        recommended_gap_repair_command(&ineligible, &ledger, &options),
        None
    );

    let mut no_projection = record.clone();
    if let Some(object) = no_projection.as_object_mut() {
        object.remove("projection_eligibility");
    }
    assert_eq!(
        recommended_gap_repair_command(&no_projection, &ledger, &options),
        None
    );

    let mut no_receipt = record.clone();
    no_receipt["receipt_command"] = json!("  ");
    assert_eq!(
        recommended_gap_repair_command(&no_receipt, &ledger, &options),
        None
    );

    let mut rust = record.clone();
    rust["language"] = json!("rust");
    assert_eq!(
        recommended_gap_repair_command(&rust, &ledger, &options),
        None
    );

    let mut not_actionable = record.clone();
    not_actionable["gap_state"] = json!("no_action");
    assert_eq!(
        recommended_gap_repair_command(&not_actionable, &ledger, &options),
        None
    );

    let mut no_canonical = record;
    if let Some(object) = no_canonical.as_object_mut() {
        object.remove("canonical_gap_id");
    }
    assert_eq!(
        recommended_gap_repair_command(&no_canonical, &ledger, &options),
        None
    );
    Ok(())
}

/// #10709: end to end from the saved TypeScript check output through the
/// real ledger producer, `first-pr` recommends the gap-bound start only
/// when the producer-emitted record is candidate-current and the recorded
/// analysis outcome is complete. Every other state recommends nothing.
#[cfg(feature = "lang-typescript")]
#[test]
fn producer_made_typescript_ledger_recommends_only_when_current_and_complete() -> Result<(), String>
{
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let check: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/before-check.json"
    ))
    .map_err(|error| format!("parse TypeScript check fixture: {error}"))?;
    let options = FirstPrOptions {
        base: "HEAD~1".to_string(),
        ..FirstPrOptions::default()
    };
    let recommend = |mutate: &dyn Fn(&mut Value)| -> Result<Option<String>, String> {
        let mut check = check.clone();
        mutate(&mut check);
        let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "check.json".to_string(),
            records_json: Ok(check.to_string()),
        });
        let ledger: Value = serde_json::from_str(&render_gap_decision_ledger_json(&report)?)
            .map_err(|error| error.to_string())?;
        let Some(record) = ledger["records"].get(0) else {
            return Ok(None);
        };
        Ok(recommended_gap_repair_command(record, &ledger, &options))
    };

    let command = recommend(&|_| {})?
        .ok_or("a current, complete, producer-made TypeScript record must recommend")?;
    assert!(
        command.starts_with(&format!(
            "ripr agent repair --gap-id gap:typescript:typescript_preview:2396aec1 --base {} --root ",
            shell_arg("HEAD~1")
        )) && command.ends_with(" --phase before"),
        "{command}"
    );

    // Missing and non-current source currentness: no recommendation.
    assert_eq!(
        recommend(&|check| {
            if let Some(finding) = check["findings"][0].as_object_mut() {
                finding.remove("source_currentness");
            }
        })?,
        None
    );
    assert_eq!(
        recommend(&|check| check["findings"][0]["source_currentness"] = json!("unknown"))?,
        None
    );
    assert_eq!(
        recommend(&|check| check["findings"][0]["source_currentness"] = json!("moved_or_renamed"))?,
        None
    );
    // Missing, incomplete or bounded analysis outcome: no recommendation.
    assert_eq!(
        recommend(&|check| {
            if let Some(object) = check.as_object_mut() {
                object.remove("analysis_outcome");
            }
        })?,
        None
    );
    assert_eq!(
        recommend(&|check| check["analysis_outcome"]["analysis_complete"] = json!(false))?,
        None
    );
    assert_eq!(
        recommend(&|check| check["analysis_outcome"]["document_complete"] = json!(false))?,
        None
    );
    Ok(())
}

#[test]
fn receipt_path_is_the_out_path_the_printed_receipt_command_writes() {
    // The shape the gap ledger prints for a Python preview gap: the gap
    // id is single-quoted because it carries `>=` and `/`.
    let command = "ripr receipt write --gap 'gap:python:pricing/__init__.py:discounted_total:predicate_boundary:predicate:amount>=discount_threshold' --verify-command 'python -m pytest tests/test_pricing.py::test_discount_far_above_threshold' --status not_run --out target/ripr/receipts/gap-python-pricing-__init__.py-discounted_total-predicate_boundary-predicate-amount-discount_threshold.json";
    assert_eq!(
        receipt_command_out_path(command).as_deref(),
        Some(
            "target/ripr/receipts/gap-python-pricing-__init__.py-discounted_total-predicate_boundary-predicate-amount-discount_threshold.json"
        )
    );
    assert_eq!(
        receipt_command_out_path(
            "ripr receipt write --gap g --out 'target/my receipts/o'\\''k.json'"
        )
        .as_deref(),
        Some("target/my receipts/o'k.json")
    );
    // A quoted `--out` is the gap's value, not the flag: the command
    // writes the default for that gap id.
    assert_eq!(
        receipt_command_out_path("ripr receipt write --gap '--out' --verify-command x"),
        Some(
            crate::app::receipt::receipt_default_path("--out")
                .to_string_lossy()
                .replace('\\', "/")
        )
    );
    // Without `--out`, the command writes the receipt writer's default
    // for its gap (Devin review on #4485).
    assert_eq!(
        receipt_command_out_path(
            "ripr receipt write --gap gap:test:aabbccdd --verify-command x --status not_run"
        )
        .as_deref(),
        Some(
            crate::app::receipt::receipt_default_path("gap:test:aabbccdd")
                .to_string_lossy()
                .replace('\\', "/")
                .as_str()
        )
    );
    assert!(
        receipt_command_out_path("ripr receipt write --gap gap:test:aabbccdd")
            .is_some_and(|path| path.starts_with("target/ripr/receipts/"))
    );
    for command in [
        "ripr receipt write --verify-command x --status not_run",
        "ripr outcome --gap g --format json",
        "ripr receipt write --gap g --out",
        "ripr receipt write --gap g --out ''",
        "ripr outcome --json > target/o.json --out other.json",
        "ripr receipt write --gap 'unterminated --out x.json",
        "cargo test --out x.json",
    ] {
        assert_eq!(receipt_command_out_path(command), None, "{command}");
    }
}

#[test]
fn printed_receipt_command_out_wins_over_a_recorded_receipt_path() {
    let record = json!({"receipt_path": "target/ripr/receipts/recorded.json"});
    let command = "ripr receipt write --gap g --verify-command x --status not_run --out target/ripr/receipts/written.json";
    assert_eq!(
        selected_receipt_path(&record, Some(command)).as_deref(),
        Some("target/ripr/receipts/written.json"),
        "the path shown must be the file the shown command writes"
    );
    assert_eq!(
        selected_receipt_path(&record, Some("ripr receipt write --gap g")),
        receipt_command_out_path("ripr receipt write --gap g"),
        "a command without --out writes the writer's default for its gap, not the recorded path"
    );
    assert_eq!(
        selected_receipt_path(&record, Some("ripr outcome --json")).as_deref(),
        Some("target/ripr/receipts/recorded.json"),
        "a command that names no receipt file falls back to the recorded path"
    );
    let nested = json!({"receipt": {"path": "target/ripr/receipts/nested.json"}});
    assert_eq!(
        selected_receipt_path(&nested, None).as_deref(),
        Some("target/ripr/receipts/nested.json")
    );
    assert_eq!(selected_receipt_path(&json!({}), None), None);
}

fn ledger_with_python_repairable_gap() -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "records": [
            {
                "gap_id": "gap:pr:gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                "source_currentness": "candidate_current",
                "canonical_gap_id": "gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                "kind": "MissingBoundaryAssertion",
                "language": "python",
                "language_status": "preview",
                "scope": "pr_local",
                "current_evidence_strength": "weakly_exposed",
                "changed_behavior": "if amount >= threshold:",
                "missing_discriminator": "amount == threshold",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "static_limit_kind": "python_preview",
                "static_limit_detail": "Python repair cards are preview advisory evidence.",
                "projection_eligibility": {
                    "agent_packet": {
                        "eligible": true,
                        "reason": "direct Python oracle alignment is eligible for preview packet projection"
                    }
                },
                "anchor": {
                    "file": "app/pricing.py",
                    "line": 2,
                    "owner": "python:app/pricing.py::calculate_discount",
                    "dedupe_fingerprint": "gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold"
                },
                "repair_route": {
                    "route_kind": "StrengthenExistingTest",
                    "target_file": "tests/test_pricing.py",
                    "related_test": "test_calculate_discount_smoke",
                    "assertion_shape": "assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                    "missing_discriminator": "amount == threshold",
                    "changed_behavior": "if amount >= threshold:",
                    "stop_conditions": [
                        "import cannot be resolved",
                        "expected value is ambiguous",
                        "production code edit appears necessary"
                    ]
                },
                "verification_commands": [
                    "pytest tests/test_pricing.py::test_calculate_discount_smoke"
                ],
                "receipt_command": "ripr outcome --before .ripr/before.json --after .ripr/after.json --format json --out .ripr/receipts/python-threshold.json"
            }
        ]
    })
}

/// Keep the boundary report's producer-stamped files together and bind the
/// saved revisions to this fixture's checkout.
fn boundary_check_output(repo: &Path) -> Result<Value, String> {
    let input = fixture_repo_root()?.join("fixtures/python_boundary_gap/input");
    for path in ["src/discount.py", "tests/test_discount.py"] {
        let dest = repo.join(path);
        fs::create_dir_all(dest.parent().ok_or("fixture parent")?)
            .map_err(|err| err.to_string())?;
        fs::copy(input.join(path), dest).map_err(|err| format!("copy {path}: {err}"))?;
    }
    run_git_setup(repo, &["add", "src/discount.py", "tests/test_discount.py"])?;
    run_git_setup(repo, &["commit", "-m", "change discount"])?;
    let mut check: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/python_boundary_gap/expected/check.json"
    ))
    .map_err(|error| format!("parse boundary Python fixture: {error}"))?;
    check["root"] = json!(repo);
    let revisions = check_output_revisions(repo);
    for key in ["base", "base_commit", "head"] {
        check[key] = revisions[key].clone();
    }
    Ok(check)
}

/// Commit id for `rev` in the fixture repo, read with the plain repository
/// git runner so the fixture does not borrow the production resolver it is
/// checked against.
fn fixture_commit(root: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    crate::git::run_git(root, &["rev-parse", "--verify", "--quiet", &spec])
        .ok()
        .filter(|commit| !commit.is_empty())
}

/// The base/head identity a live `ripr check --json` run records
/// (`output::json::report::analyzed_revisions_json`). A saved Python repair is
/// only current when this provenance matches the requested range.
fn check_output_revisions(root: &Path) -> Value {
    json!({
        "base": "origin/main",
        "base_commit": fixture_commit(root, "origin/main"),
        "head": {"source": "commit", "commit": fixture_commit(root, "HEAD")},
    })
}

/// A check report `first-pr --check` can confirm: live base/head identity
/// plus a source stamp over the changed file and its named test, as a live
/// `ripr check --json` run records them.
fn current_check_output_with_python_repair_card(root: &Path) -> Result<Value, String> {
    fs::create_dir_all(root.join("tests")).map_err(|err| format!("mkdir tests: {err}"))?;
    fs::write(
        root.join("tests/test_pricing.py"),
        "from app.pricing import calculate_discount\n\n\ndef test_calculate_discount():\n    assert calculate_discount(10, 5)\n",
    )
    .map_err(|err| format!("write tests/test_pricing.py: {err}"))?;
    let paths = ["app/pricing.py", "tests/test_pricing.py"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let stamp = crate::output::gap_source_subject::stamp_source_subject(root, &paths)?;
    let mut check = check_output_with_python_repair_card(root);
    check["source_subject"] =
        serde_json::to_value(stamp).map_err(|err| format!("source stamp: {err}"))?;
    Ok(check)
}

fn check_output_with_python_repair_card(root: &Path) -> Value {
    let revisions = check_output_revisions(root);
    json!({
        "root": root,
        "base": revisions["base"],
        "base_commit": revisions["base_commit"],
        "head": revisions["head"],
        "schema_version": "0.1",
        "tool": "ripr",
        "findings": [
            {
                "id": "probe:app_pricing.py:2:python_preview",
                "source_currentness": "candidate_current",
                "classification": "weakly_exposed",
                "source_currentness": "candidate_current",
                "oracle_alignment": "direct",
                "alignment_reason": "strong_oracle_observes_owner_name",
                "probe": {
                    "file": "app/pricing.py",
                    "line": 2,
                    "family": "predicate_boundary"
                },
                "canonical_gap": {
                    "id": "gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                    "file": "app/pricing.py",
                    "owner": "python:app/pricing.py::calculate_discount",
                    "behavior_kind": "predicate_boundary"
                },
                "related_tests": [
                    {
                        "file": "tests/test_pricing.py",
                        "line": 4,
                        "name": "test_calculate_discount"
                    }
                ],
                "python_repair_card": {
                    "language": "python",
                    "language_status": "preview",
                    "canonical_gap_id": "gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                    "changed_owner": "python:app/pricing.py::calculate_discount",
                    "changed_behavior": "if amount >= threshold:",
                    "current_test_evidence": [
                        "tests/test_pricing.py reaches calculate_discount",
                        "existing test asserts broad success"
                    ],
                    "missing_discriminator": "amount == threshold",
                    "repair_action": "strengthen_existing_test",
                    "test_shape": "pytest exact boundary assertion",
                    "suggested_assertion": "assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                    "suggested_location": {
                        "source_file": "app/pricing.py",
                        "test_file": "tests/test_pricing.py",
                        "test_name": "test_calculate_discount_smoke"
                    },
                    "verify": {
                        "command": "pytest tests/test_pricing.py::test_calculate_discount_smoke",
                        "confidence": "high"
                    },
                    "receipt": {
                        "status": "unavailable_until_saved_check_output"
                    },
                    "stop_conditions": [
                        "Stop if imports, fixtures, or test setup cannot call the changed owner.",
                        "Stop if the expected value for the missing discriminator is ambiguous.",
                        "Stop if adding the test appears to require a production-code edit."
                    ],
                    "limits": [
                        "static advisory evidence only"
                    ],
                    "authority_boundary": "preview_advisory_only"
                }
            }
        ]
    })
}

fn write_json(path: &Path, value: Value) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent", path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
    let text =
        serde_json::to_string_pretty(&value).map_err(|err| format!("serialize json: {err}"))?;
    fs::write(path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

fn read_packet(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    serde_json::from_str(&text).map_err(|err| format!("parse {}: {err}", path.display()))
}

#[cfg(not(windows))]
fn assert_first_successful_pr_case(corpus: &Path, case_id: &str) -> Result<(), String> {
    let copy = write_temp_root(&env::temp_dir(), &format!("first-pr-corpus-{case_id}"))?;
    let result = assert_first_successful_pr_case_copy(&corpus.join(case_id), &copy, case_id);
    cleanup(&copy)?;
    result
}

/// Renders one corpus case from a private copy (#19398). The checked-in
/// ledger stands for evidence generated just now, but a checkout writes
/// files in no fixed order, so a test file can look newer than the ledger
/// and trip the stale-evidence guard. Refreshing the copy's ledger models
/// fresh evidence without touching the checkout: the gap ledger tests embed
/// one of these ledgers with `include_str!`, and a newer timestamp on it
/// makes Cargo rebuild the whole library test executable.
#[cfg(not(windows))]
fn assert_first_successful_pr_case_copy(
    fixture: &Path,
    case: &Path,
    case_id: &str,
) -> Result<(), String> {
    copy_fixture_tree(fixture, case)?;
    let options = FirstPrOptions {
        root: format!("fixtures/first_successful_pr/{case_id}"),
        gap_ledger: "inputs/reports/gap-decision-ledger.json".to_string(),
        ..FirstPrOptions::default()
    };
    let ledger = case.join(&options.gap_ledger);
    fs::File::options()
        .write(true)
        .open(&ledger)
        .and_then(|file| file.set_modified(SystemTime::now()))
        .map_err(|err| format!("refresh ledger mtime {}: {err}", ledger.display()))?;
    let mut actual_json = render_start_here_packet(case, &options);
    if case_id == "typescript-preview-gap" {
        // This historical, portable ledger does not record its producer
        // root. It must be limited as-is. Bind a separate in-memory test
        // instance to this fixture's physical root to retain the existing
        // actionable projection control; this is not producer evidence.
        assert_eq!(
            actual_json["selected"]["reason_code"], "source_currentness_unavailable",
            "rootless fixture must not claim same-root authority: {actual_json}"
        );
        let mut bound_ledger = read_packet(&ledger)?;
        bound_ledger["input_root"] = json!(case.canonicalize().map_err(|e| e.to_string())?);
        let selection = select_from_gap_ledger(&bound_ledger, case, &options);
        let warnings = selection.warning().into_iter().collect();
        actual_json =
            render_start_here_packet_with_selection(case, &options, selection, warnings, None);
    }
    // The new context names the physical selected fixture root, which
    // can differ from the renderer CWD used by historical output paths.
    // Normalize only that advisory context before rendering; raw command
    // identity and the existing projection remain unchanged.
    if let Some(context) = actual_json.pointer_mut("/selected/command_context") {
        let text = serde_json::to_string(context).map_err(|error| error.to_string())?;
        *context = serde_json::from_str(&project_root_text(&text, case))
            .map_err(|error| error.to_string())?;
    }
    let actual_md = render_start_here_markdown(&actual_json);
    // Issue #3872: funnel redirect targets anchor at the resolved --root,
    // so the machine prefix projects to `<cwd>/` before comparing against
    // the checked-in expectation (placeholder rule: loop_commands).
    let mut normalized_json = actual_json;
    project_renderer_cwd(&mut normalized_json);
    let recorded = normalized_json
        .get("ripr_version")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{case_id} packet missing ripr_version"))?;
    assert_eq!(
        recorded,
        producing_ripr_version(),
        "start-here JSON ripr_version in {case_id}"
    );
    normalized_json["ripr_version"] = json!("<ripr_version>");
    let normalized_md = project_cwd_text(&actual_md);
    let expected_json = read_packet(&case.join("expected/start-here.json"))?;
    assert_eq!(
        normalized_json, expected_json,
        "start-here JSON drift in {case_id}"
    );

    let expected_md = fs::read_to_string(case.join("expected/start-here.md"))
        .map_err(|err| format!("read expected start-here markdown for {case_id}: {err}"))?;
    assert_eq!(
        normalized_md.replace("\r\n", "\n"),
        expected_md.replace("\r\n", "\n"),
        "start-here Markdown drift in {case_id}"
    );
    Ok(())
}

#[cfg(not(windows))]
fn copy_fixture_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|err| format!("mkdir {}: {err}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|err| format!("read {}: {err}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("read {}: {err}", from.display()))?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            copy_fixture_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target)
                .map_err(|err| format!("copy {}: {err}", source.display()))?;
        }
    }
    Ok(())
}

fn temp_repo(name: &str) -> Result<PathBuf, String> {
    let path = temp_cargo_root(name)?;
    init_git_repo(&path)?;
    Ok(path)
}

fn temp_python_repo(name: &str) -> Result<PathBuf, String> {
    let path = write_temp_root(&env::temp_dir(), name)?;
    fs::write(
        path.join("pyproject.toml"),
        "[project]\nname = \"first-pr-python-test\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|err| format!("write temp pyproject.toml: {err}"))?;
    init_git_repo_with_initial_files(&path, &["pyproject.toml"])?;
    Ok(path)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn first_use_typescript_detection_follows_the_config_rules() -> Result<(), String> {
    let root = write_temp_root(&env::temp_dir(), "first-pr-ts-detection")?;
    fs::write(root.join("package.json"), "{}\n").map_err(|err| format!("package.json: {err}"))?;
    assert!(
        !uses_check_output_gap_ledger(&root, &FirstPrOptions::default()),
        "package.json alone is not a TypeScript project"
    );
    fs::write(root.join("tsconfig.json"), "{}\n").map_err(|err| format!("tsconfig.json: {err}"))?;
    assert!(
        uses_check_output_gap_ledger(&root, &FirstPrOptions::default()),
        "tsconfig.json marker"
    );
    fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[cfg(feature = "lang-typescript")]
fn temp_typescript_repo(name: &str) -> Result<PathBuf, String> {
    let path = write_temp_root(&env::temp_dir(), name)?;
    fs::write(
        path.join("package.json"),
        r#"{"name":"first-pr-typescript-test","private":true,"devDependencies":{"jest":"^30.0.0","typescript":"^5.8.0"}}"#,
    )
    .map_err(|err| format!("write temp package.json: {err}"))?;
    // First-use detection follows the config rules: `package.json` alone
    // does not select TypeScript, a root `tsconfig.json` does.
    fs::write(path.join("tsconfig.json"), "{}\n")
        .map_err(|err| format!("write temp tsconfig.json: {err}"))?;
    init_git_repo_with_initial_files(&path, &["package.json", "tsconfig.json"])?;
    Ok(path)
}

fn temp_cargo_root_outside_repo(name: &str) -> Result<PathBuf, String> {
    let repo_root = fixture_repo_root()?;
    let parent = repo_root
        .parent()
        .ok_or_else(|| format!("{} has no parent", repo_root.display()))?;
    write_temp_cargo_root(parent, name)
}

fn temp_cargo_root(name: &str) -> Result<PathBuf, String> {
    write_temp_cargo_root(&env::temp_dir(), name)
}

fn write_temp_cargo_root(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let path = write_temp_root(parent, name)?;
    fs::write(
        path.join("Cargo.toml"),
        "[package]\nname = \"first-pr-test\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write temp Cargo.toml: {err}"))?;
    Ok(path)
}

fn write_temp_root(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock error: {err}"))?
        .as_nanos();
    let path = parent.join(format!("ripr-{name}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&path).map_err(|err| format!("mkdir {}: {err}", path.display()))?;
    Ok(path)
}

fn init_git_repo(path: &Path) -> Result<(), String> {
    init_git_repo_with_initial_files(path, &["Cargo.toml"])
}

#[test]
fn run_git_forwards_its_deadline_to_git() -> Result<(), String> {
    // #4363: a zero deadline is refused before spawn with the named
    // timeout error; dropping the deadline would resolve the root.
    let root = std::env::temp_dir();
    let args = git_args(&["--version"]);
    run_git_within(&root, &args, Duration::from_mins(1))
        .map_err(|err| format!("control: {err}"))?;
    match run_git_within(&root, &args, Duration::ZERO) {
        Err(err) if err.starts_with("git_invocation_timeout:") => Ok(()),
        other => Err(format!("zero deadline must be refused, got {other:?}")),
    }
}

fn init_git_repo_with_initial_files(path: &Path, files: &[&str]) -> Result<(), String> {
    run_git_setup(path, &["init"])?;
    run_git_setup(path, &["config", "user.email", "ripr@example.invalid"])?;
    run_git_setup(path, &["config", "user.name", "RIPR Test"])?;
    for file in files {
        run_git_setup(path, &["add", file])?;
    }
    run_git_setup(path, &["commit", "-m", "init"])?;
    run_git_setup(path, &["update-ref", "refs/remotes/origin/main", "HEAD"])
}

fn run_git_setup(path: &Path, args: &[&str]) -> Result<(), String> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(path)
        .output()
        .map_err(|err| format!("failed to run git {args:?}: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

fn cleanup(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_dir_all(path).map_err(|err| format!("cleanup {}: {err}", path.display()))?;
    }
    Ok(())
}

fn run_git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = run_git(root, &git_args(args))?;
    if output.success() {
        Ok(())
    } else {
        Err(command_problem(
            "git test command failed.",
            &output,
            "git command failed",
        ))
    }
}

fn preflight_check<'a>(packet: &'a Value, id: &str) -> Result<&'a Value, String> {
    let checks = packet
        .get("preflight")
        .and_then(|value| value.get("checks"))
        .and_then(Value::as_array)
        .ok_or_else(|| "packet is missing preflight checks".to_string())?;
    checks
        .iter()
        .find(|check| string_path(check, &["id"]).is_some_and(|value| value == id))
        .ok_or_else(|| format!("missing preflight check {id}"))
}

fn fixture_repo_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "failed to resolve fixture repo root".to_string())
}

/// `--check` validates a recovery packet as current and then fails the gate
/// because it records a blocked state (#7373). Currentness is what these
/// tests pin; the gate result is asserted once in cli_smoke.
fn check_blocked_packet_is_current(repo: &Path, options: &FirstPrOptions) -> Result<(), String> {
    match check_first_pr(repo, options) {
        Err(error) if error.contains("records the blocked state") => Ok(()),
        Err(error) => Err(error),
        Ok(()) => Err("a blocked packet must fail the --check gate".to_string()),
    }
}

fn first_pr_args(root: &str, out: &str) -> Vec<String> {
    vec![
        "--root".to_string(),
        root.to_string(),
        "--base".to_string(),
        "HEAD".to_string(),
        "--output-dir".to_string(),
        out.to_string(),
    ]
}

#[cfg(unix)]
#[test]
fn unwritable_out_dir_names_out_dir_not_out() -> Result<(), String> {
    use crate::testing::unwritable_output::OutputDirFixture;

    let env = OutputDirFixture::unwritable("first-pr-ro", "reports")?;
    if crate::testing::access_denial::skip_unless_denied(
        "unwritable_out_dir_names_out_dir_not_out",
        env.denies_creation()?,
    ) {
        return Ok(());
    }
    let root = OutputDirFixture::path_arg(&env.root)?;
    let out = OutputDirFixture::path_arg(&env.target)?;
    let error = match first_pr(&first_pr_args(root, out)) {
        Err(error) => error,
        Ok(()) => {
            return Err(
                "unwritable --output-dir must fail while creating the output directory".to_string(),
            );
        }
    };
    assert!(error.contains(&format!("create {out} failed:")), "{error}");
    assert!(
        error.contains("write elsewhere with --output-dir PATH"),
        "first-pr must name --output-dir PATH, got {error}"
    );
    assert!(
        !error.contains("write elsewhere with --out PATH"),
        "first-pr must not name pilot's flag, got {error}"
    );
    Ok(())
}

#[test]
fn occupying_file_out_dir_does_not_name_the_relocate_flag() -> Result<(), String> {
    use crate::testing::unwritable_output::OutputDirFixture;

    let env = OutputDirFixture::occupying_file("first-pr-file", "reports")?;
    let root = OutputDirFixture::path_arg(&env.root)?;
    let out = OutputDirFixture::path_arg(&env.target)?;
    let error = match first_pr(&first_pr_args(root, out)) {
        Err(error) => error,
        Ok(()) => return Err("file occupying --output-dir must fail".to_string()),
    };
    // The product renders the path through `human_path` (forward slashes
    // and no verbatim prefix on Windows).
    let shown = crate::output::path::human_path(&env.target);
    assert!(
        error.contains(&format!(
            "--output-dir {shown} is an existing file, but --output-dir names the directory"
        )),
        "a file occupying the output directory names the flag and the fix: {error}"
    );
    assert!(!error.contains("os error"), "{error}");
    assert!(
        !error.contains("write elsewhere"),
        "a file occupying --output-dir is not a not-writable tree: {error}"
    );
    Ok(())
}

/// #16581: a JavaScript gap record is selected by first-pr exactly like its
/// TypeScript sibling (the old language collapse made it selectable), and its
/// wording names JavaScript rather than TypeScript.
#[test]
fn javascript_gap_record_is_selected_with_javascript_wording() -> Result<(), String> {
    let repo = std::env::temp_dir();
    for (language, label, word) in [
        ("typescript", "preview TypeScript gap", "TypeScript"),
        ("javascript", "preview JavaScript gap", "JavaScript"),
    ] {
        let mut ledger = ledger_with_typescript_repairable_gap();
        ledger["records"][0]["language"] = json!(language);
        let record = &ledger["records"][0];
        assert!(first_pr_language_is_supported(record), "{language}");
        let selected =
            top_gap_from_record(record, &ledger, &repo, &FirstPrOptions::default()).to_json();
        assert_eq!(selected["language"], language, "{selected}");
        assert_eq!(rendering::top_gap_language_label(&selected), label);
        let why = selected["why"].as_str().unwrap_or_default();
        let strength = selected["current_evidence_strength"]
            .as_str()
            .unwrap_or_default();
        assert!(why.contains(word), "{language}: {why}");
        assert!(strength.contains(word), "{language}: {strength}");
        let other = if language == "javascript" {
            "TypeScript"
        } else {
            "JavaScript"
        };
        assert!(!why.contains(other) && !strength.contains(other));
    }
    Ok(())
}

#[test]
fn a_selected_saved_ledger_is_recorded_with_stable_slashes_on_windows() {
    let pushed = r"target/ripr/reports\first-run-gap-decision-ledger.json";
    assert_eq!(
        super::recorded_locator(pushed, true),
        "target/ripr/reports/first-run-gap-decision-ledger.json"
    );
    // A Unix backslash is a literal file byte, not a separator.
    assert_eq!(super::recorded_locator(pushed, false), pushed);
}

/// #22585: the next command ripr prints passes absolute paths, and VS Code
/// refuses a packet that records one.
#[test]
fn packet_paths_inside_the_root_are_recorded_relative_to_it() -> Result<(), String> {
    let root = temp_repo("first-pr-packet-paths")?;
    let other = temp_repo("first-pr-packet-paths-other")?;
    let at = |base: &Path, path: &str| base.join(path).to_string_lossy().into_owned();
    let options = |base: &Path| FirstPrOptions {
        root: root.to_string_lossy().into_owned(),
        check_output: Some(at(base, DEFAULT_CHECK_OUTPUT)),
        gap_ledger: at(base, DEFAULT_GAP_LEDGER),
        first_action: at(base, DEFAULT_FIRST_ACTION),
        review_comments: at(base, DEFAULT_REVIEW_COMMENTS),
        agent_packet: at(base, DEFAULT_AGENT_PACKET),
        gate_decision: at(base, DEFAULT_GATE_DECISION),
        receipts_dir: at(base, DEFAULT_RECEIPTS_DIR),
        ..FirstPrOptions::default()
    };
    let paths = |root: &Path, options: &FirstPrOptions| {
        let packet = render_start_here_packet(root, options);
        let mut paths: Vec<String> = packet["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|artifact| &artifact["path"])
            .chain(packet.pointer("/selected/artifact/path"))
            .chain(
                [
                    "check_output",
                    "gap_ledger",
                    "first_action",
                    "review_comments",
                    "agent_packet",
                    "gate_decision",
                    "receipts_dir",
                ]
                .map(|input| &packet["inputs"][input]),
            )
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        paths.sort();
        paths
    };

    let defaults = FirstPrOptions {
        check_output: Some(DEFAULT_CHECK_OUTPUT.to_string()),
        root: root.to_string_lossy().into_owned(),
        ..FirstPrOptions::default()
    };
    let relative = paths(&root, &defaults);
    assert!(relative.len() >= 13, "{relative:?}");
    assert_eq!(paths(&root, &options(&root)), relative);
    // The command names the resolved root, whatever the caller typed.
    let resolved = root.canonicalize().map_err(|error| error.to_string())?;
    assert_eq!(paths(&root, &options(&resolved)), relative);

    // Outside the root, or through a `..`, the path keeps its spelling.
    for outside in [other.clone(), root.join("../elsewhere")] {
        let prefix = outside.to_string_lossy().into_owned();
        for path in paths(&root, &options(&outside)) {
            assert!(
                path.starts_with(&prefix) || relative.contains(&path),
                "{path}"
            );
        }
        let packet = render_start_here_packet(&root, &options(&outside));
        assert_eq!(
            packet["inputs"]["check_output"],
            json!(at(&outside, DEFAULT_CHECK_OUTPUT))
        );
    }
    Ok(())
}
