#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;

fn require_same<T: std::fmt::Debug + PartialEq>(
    label: &str,
    actual: &T,
    expected: &T,
) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{label}: expected {expected:?}, got {actual:?}"))
    }
}

/// The public pr-summary commands must pass artifact-derived Git refs as
/// literal argv. These values are valid branch names, including Bash syntax.
#[cfg(unix)]
#[test]
fn generated_reproduction_commands_preserve_hostile_refs_in_bash() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let fixture = std::env::temp_dir().join(format!("ripr-pr-summary-bash-{}", std::process::id()));
    std::fs::create_dir(&fixture)
        .map_err(|err| format!("create Bash fixture {}: {err}", fixture.display()))?;
    let result = (|| {
        let ripr = fixture.join("ripr");
        let log = fixture.join("argv.bin");
        let script = fixture.join("reproduce.sh");
        std::fs::write(
            &ripr,
            b"#!/usr/bin/env bash\nprintf '__CALL__\\0' >> \"$RIPR_ARGV_LOG\"\nprintf '%s\\0' \"$@\" >> \"$RIPR_ARGV_LOG\"\nprintf '__END__\\0' >> \"$RIPR_ARGV_LOG\"\n",
        )
        .map_err(|err| format!("write argv recorder: {err}"))?;
        std::fs::set_permissions(&ripr, std::fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("make argv recorder executable: {err}"))?;

        let path = format!(
            "{}:{}",
            fixture.display(),
            std::env::var("PATH").map_err(|err| format!("read PATH: {err}"))?
        );
        for (base, head) in [
            ("topic/a$(printf${IFS}x)", "topic/a;true"),
            ("topic/it's", "topic/it's"),
        ] {
            let start_here = serde_json::json!({
                "selected": {
                    "state": "top_gap",
                    "repair_command": "ripr agent repair --phase before",
                    "verify_command": "cargo test boundary && cargo test nearby"
                }
            });
            let diff = serde_json::json!({"base": base, "head": head});
            let summary =
                build_pr_evidence_summary(Some(&start_here), None, None, Some(&diff), None, None);
            let commands = &summary.local_reproduction_commands;
            require_same("command denominator", &commands.len(), &4)?;
            require_same(
                "carried repair command",
                &commands.first().map(String::as_str),
                &Some("ripr agent repair --phase before"),
            )?;
            require_same(
                "carried verify command",
                &commands.get(3).map(String::as_str),
                &Some("cargo test boundary && cargo test nearby"),
            )?;

            let check = commands
                .get(1)
                .ok_or_else(|| "missing generated check command".to_string())?;
            let first_pr = commands
                .get(2)
                .ok_or_else(|| "missing generated first-pr command".to_string())?;

            std::fs::write(&log, b"").map_err(|err| format!("reset argv log: {err}"))?;
            std::fs::write(&script, format!("set -e\n{check}\n{first_pr}\n"))
                .map_err(|err| format!("write generated Bash script: {err}"))?;
            let output = std::process::Command::new("bash")
                .arg(&script)
                .env("PATH", &path)
                .env("RIPR_ARGV_LOG", &log)
                .output()
                .map_err(|err| format!("execute generated Bash commands: {err}"))?;
            if !output.status.success() {
                return Err(format!(
                    "generated Bash commands failed for {base:?}/{head:?}: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            let bytes =
                std::fs::read(&log).map_err(|err| format!("read Bash argv transcript: {err}"))?;
            let actual = bytes
                .split(|byte| *byte == 0)
                .filter(|part| !part.is_empty())
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect::<Vec<_>>();
            let expected = [
                "__CALL__", "check", "--base", base, "__END__", "__CALL__", "first-pr", "--root",
                ".", "--base", base, "--head", head, "__END__",
            ]
            .into_iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
            require_same("Bash argv transcript", &actual, &expected)?;
        }
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&fixture)
        .map_err(|err| format!("remove Bash fixture {}: {err}", fixture.display()));
    match (result, cleanup) {
        (Err(test_error), Err(cleanup_error)) => Err(format!("{test_error}; {cleanup_error}")),
        (Err(test_error), Ok(())) => Err(test_error),
        (Ok(()), Err(cleanup_error)) => Err(cleanup_error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

/// #4000: `ripr pr-summary --root <dir>` lists its own reproduction
/// commands for the repository it read, like the carried repair command,
/// so pasting the list from another directory analyzes one repository.
#[test]
fn root_bound_reproduction_commands_name_the_selected_repository() -> Result<(), String> {
    use crate::agent::loop_commands::bound_root;
    let diff = serde_json::json!({"base": "origin/main", "head": "HEAD"});
    let summary = build_pr_evidence_summary_for_root(
        std::path::Path::new("nested/my repo"),
        None,
        None,
        None,
        Some(&diff),
        None,
        None,
    );
    let resolved = bound_root("nested/my repo");
    if !std::path::Path::new(&resolved).is_absolute() {
        return Err(format!("bound root must be absolute: {resolved}"));
    }
    let root = shell_arg(&resolved);
    let expected = vec![
        format!("ripr check --root {root} --base origin/main"),
        format!("ripr first-pr --root {root} --base origin/main --head HEAD"),
    ];
    if summary.local_reproduction_commands != expected {
        return Err(format!(
            "reproduction commands left the selected root: {:?}",
            summary.local_reproduction_commands
        ));
    }
    Ok(())
}

#[test]
fn generated_reproduction_commands_keep_base_authority_and_carried_commands() -> Result<(), String>
{
    let start_here = serde_json::json!({
        "inputs": {"base": "fallback/branch"},
        "selected": {
            "state": "top_gap",
            "repair_command": "ripr agent repair --phase before",
            "verify_command": "cargo test boundary && cargo test nearby"
        }
    });
    let diff = serde_json::json!({"base": "origin/main", "head": "HEAD"});
    let selected =
        build_pr_evidence_summary(Some(&start_here), None, None, Some(&diff), None, None);
    let selected_expected = [
        "ripr agent repair --phase before",
        "ripr check --base origin/main",
        "ripr first-pr --root . --base origin/main --head HEAD",
        "cargo test boundary && cargo test nearby",
    ]
    .map(ToString::to_string)
    .to_vec();
    require_same(
        "diff-report base precedence and carried commands",
        &selected.local_reproduction_commands,
        &selected_expected,
    )?;

    let fallback = build_pr_evidence_summary(Some(&start_here), None, None, None, None, None);
    let fallback_actual = fallback
        .local_reproduction_commands
        .get(1..3)
        .ok_or_else(|| "missing fallback generated commands".to_string())?
        .to_vec();
    let fallback_expected = [
        "ripr check --base fallback/branch",
        "ripr first-pr --root . --base fallback/branch --head HEAD",
    ]
    .map(ToString::to_string)
    .to_vec();
    require_same(
        "start-here base fallback",
        &fallback_actual,
        &fallback_expected,
    )?;

    let absent = build_pr_evidence_summary(None, None, None, None, None, None);
    let absent_expected = ["ripr check", "ripr first-pr --root . --head HEAD"]
        .map(ToString::to_string)
        .to_vec();
    require_same(
        "absent base and default head",
        &absent.local_reproduction_commands,
        &absent_expected,
    )?;
    Ok(())
}

fn missing_all() -> PrEvidenceSummaryJson {
    build_pr_evidence_summary(None, None, None, None, None, None)
}

#[test]
fn missing_all_artifacts_yields_unknown_run_status() {
    let s = missing_all();
    assert_eq!(s.run_status, "unknown");
}

#[test]
fn missing_all_artifacts_changed_surfaces_not_available() {
    let s = missing_all();
    assert!(matches!(
        s.changed_surfaces,
        U64OrNotAvailable::NotAvailable
    ));
}

#[test]
fn missing_all_artifacts_gaps_are_not_available_or_null() {
    let s = missing_all();
    assert!(matches!(
        s.gaps.total_actionable,
        U64OrNotAvailable::NotAvailable
    ));
    assert!(matches!(
        s.gaps.total_static_limitation,
        U64OrNotAvailable::NotAvailable
    ));
    assert!(matches!(s.gaps.new_actionable, NullableU64::Null));
    assert!(matches!(s.gaps.resolved, NullableU64::Null));
    assert!(matches!(s.gaps.regressed, NullableU64::Null));
    assert!(s.gaps.gap_delta_note.is_some());
}

#[test]
fn missing_all_artifacts_top_repair_state_is_missing_artifact() {
    let s = missing_all();
    assert!(s.top_repair.is_none());
    assert_eq!(s.top_repair_state.as_deref(), Some("missing_artifact"));
}

#[test]
fn missing_all_artifacts_json_shows_explicit_not_available_not_zeros() {
    let s = missing_all();
    let json = render_pr_evidence_summary_json(&s);
    assert!(json.contains("\"run_status\": \"unknown\""), "{json}");
    assert!(
        json.contains("\"changed_surfaces\": \"not_available\""),
        "{json}"
    );
    assert!(
        json.contains("\"total_actionable\": \"not_available\""),
        "{json}"
    );
    assert!(json.contains("\"new_actionable\": null"), "{json}");
    assert!(json.contains("no baseline snapshot provided"), "{json}");
    assert!(json.contains("\"missing_artifact\""), "{json}");
}

#[test]
fn present_top_gap_populates_top_repair() -> Result<(), String> {
    let start_here = serde_json::json!({
        "status": "actionable",
        "selected": {
            "state": "top_gap",
            "canonical_gap_id": "gap:rust:pricing:discount:threshold-boundary",
            "language": "rust",
            "repair": {
                "route": "AddBoundaryAssertion",
                "target_file": "tests/pricing.rs"
            },
            "verify_command": "cargo xtask fixtures boundary_gap",
            "receipt_command": "ripr agent receipt --gap gap:pr:pricing",
            "receipt_state": "receipt_missing"
        }
    });
    let diff = serde_json::json!({
        "run_status": "diff_complete_full_repo_limited",
        "base": "origin/main",
        "head": "HEAD",
        "summary": {
            "changed_files": 3
        }
    });
    let s = build_pr_evidence_summary(Some(&start_here), None, None, Some(&diff), None, None);

    assert_eq!(s.run_status, "diff_complete_full_repo_limited");
    assert!(matches!(s.changed_surfaces, U64OrNotAvailable::Value(3)));
    let repair = match s.top_repair.as_ref() {
        Some(r) => r,
        None => return Err("top_repair must be present".to_string()),
    };
    assert_eq!(
        repair.canonical_gap_id,
        "gap:rust:pricing:discount:threshold-boundary"
    );
    assert_eq!(repair.language, "rust");
    assert_eq!(repair.repair_kind, "AddBoundaryAssertion");
    assert_eq!(repair.target, "tests/pricing.rs");
    assert_eq!(repair.verify_command, "cargo xtask fixtures boundary_gap");
    assert_eq!(
        repair.receipt_command,
        "ripr agent receipt --gap gap:pr:pricing"
    );
    assert_eq!(repair.receipt_state, "receipt_missing");
    assert!(s.top_repair_state.is_none());
    Ok(())
}

/// #3906: pr-summary carries start-here's `selected.repair_command`
/// unchanged into `top_repair` and leads the local reproduction commands
/// with it; a top gap without one keeps today's shape and order.
#[test]
fn start_here_repair_command_is_carried_into_top_repair() -> Result<(), String> {
    let command = "ripr agent repair --root crates/pricing --seam-id seam-b --phase before";
    let start_here = |repair_command: Option<&str>| {
        let mut value = serde_json::json!({
            "status": "actionable",
            "selected": {
                "state": "top_gap",
                "canonical_gap_id": "gap:seam-b",
                "seam_id": "seam-b",
                "language": "rust",
                "repair": {"route": "AgentRepairTransaction", "target_file": "tests/pricing.rs"},
                "verify_command": "ripr agent verify --root . --json",
                "receipt_command": "ripr agent receipt --root . --seam-id seam-b --json"
            }
        });
        if let Some(command) = repair_command {
            value["selected"]["repair_command"] = serde_json::json!(command);
        }
        value
    };

    let with = build_pr_evidence_summary(
        Some(&start_here(Some(command))),
        None,
        None,
        None,
        None,
        None,
    );
    let repair = with
        .top_repair
        .as_ref()
        .ok_or_else(|| "top_repair must be present".to_string())?;
    assert_eq!(repair.repair_command.as_deref(), Some(command));
    assert_eq!(
        with.local_reproduction_commands.first().map(String::as_str),
        Some(command)
    );
    let json: Value = serde_json::from_str(&render_pr_evidence_summary_json(&with))
        .map_err(|err| format!("parse summary json: {err}"))?;
    assert_eq!(json["top_repair"]["repair_command"], command);
    let md = crate::app::pr_summary::render_evidence_summary_md(&with);
    let start = md
        .find(&format!("- start repair: `{command}`\n"))
        .ok_or_else(|| format!("missing start repair line:\n{md}"))?;
    // #3906 (F60-14): the after phase follows the start, and verify and
    // receipt are the manual alternative, not peer steps.
    let after = md
        .find(&format!(
            "- {}: {}\n",
            crate::output::first_pr::REPAIR_AFTER_PHASE_LABEL.to_lowercase(),
            crate::output::first_pr::REPAIR_AFTER_PHASE_STEP
        ))
        .ok_or_else(|| format!("missing after-phase line:\n{md}"))?;
    let verify = md
        .find(&format!(
            "- {}: `",
            crate::output::first_pr::MANUAL_VERIFY_LABEL.to_lowercase()
        ))
        .ok_or_else(|| format!("missing manual verify line:\n{md}"))?;
    let receipt = md
        .find(&format!(
            "- {}: `",
            crate::output::first_pr::MANUAL_RECEIPT_LABEL.to_lowercase()
        ))
        .ok_or_else(|| format!("missing manual receipt line:\n{md}"))?;
    assert!(start < after && after < verify && verify < receipt, "{md}");
    assert!(!md.contains("- verify: `"), "{md}");
    assert!(!md.contains("- receipt: `"), "{md}");

    // Negative: a top gap without a carried start renders none, and
    // pr-summary does not rebuild one from `seam_id`.
    let without = build_pr_evidence_summary(Some(&start_here(None)), None, None, None, None, None);
    let repair = without
        .top_repair
        .as_ref()
        .ok_or_else(|| "top_repair must be present".to_string())?;
    assert_eq!(repair.repair_command, None);
    assert_eq!(
        without
            .local_reproduction_commands
            .first()
            .map(String::as_str),
        Some("ripr check")
    );
    let json = render_pr_evidence_summary_json(&without);
    assert!(!json.contains("repair_command"), "{json}");
    assert!(!json.contains("agent repair"), "{json}");
    let md = crate::app::pr_summary::render_evidence_summary_md(&without);
    assert!(!md.contains("start repair"), "{md}");
    assert!(!md.contains("without a repair attempt"), "{md}");
    assert!(
        md.contains(&format!(
            "- {}: `",
            crate::output::first_pr::VERIFY_AFTER_EDIT_LABEL.to_lowercase()
        )),
        "{md}"
    );
    Ok(())
}

/// Local Reproduction Commands must offer both shells (#2628): each
/// command is fenced `bash` (byte-identical command bytes) followed by its
/// `powershell` translation, and a redirect in the verify command becomes
/// the UTF-8 .NET write with the target as a quoted literal, guarded by
/// `$LASTEXITCODE` so a failed run cannot publish the artifact (PR #3625
/// review, codex P1).
#[test]
fn evidence_summary_md_local_reproduction_commands_have_powershell_variants() -> Result<(), String>
{
    let start_here = serde_json::json!({
        "selected": {
            "state": "top_gap",
            "verify_command": "cargo test boundary > evidence.txt"
        }
    });
    let s = build_pr_evidence_summary(Some(&start_here), None, None, None, None, None);
    let markdown = super::super::render_evidence_summary_md(&s);

    assert!(
        markdown.contains("## Local Reproduction Commands\n\n"),
        "section missing:\n{markdown}"
    );
    // Host-aware shell boundary (#7729): see the agent_status assertion.
    let boundary_disclosed = if cfg!(windows) {
        markdown.contains("cmd.exe")
    } else {
        markdown.contains("cmd.exe is not supported.")
    };
    assert!(
        boundary_disclosed,
        "command presentation must state the host shell boundary:\n{markdown}"
    );
    // A command that runs unchanged in PowerShell keeps its bash bytes and
    // gains no second, identical block (F60-12).
    assert!(
        markdown.contains("```bash\nripr check\n```\n\n"),
        "bash form drifted:\n{markdown}"
    );
    assert!(
        !markdown.contains("```powershell\nripr check\n```"),
        "an unchanged command must not repeat as a PowerShell block:\n{markdown}"
    );
    // A redirecting verify command round-trips through the shared
    // translation: bash bytes unchanged, PowerShell gets the guarded
    // .NET write.
    let bash_form = "```bash\ncargo test boundary > evidence.txt\n```\n\n";
    assert!(
        markdown.contains(bash_form),
        "bash verify command drifted:\n{markdown}"
    );
    let powershell_form = "```powershell\n$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((cargo test boundary) | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('evidence.txt'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }\n```\n\n";
    assert!(
        markdown.contains(powershell_form),
        "powershell verify command missing or drifted:\n{markdown}"
    );
    let bash_fence = markdown
        .find(bash_form)
        .ok_or_else(|| format!("bash fence must exist: {markdown}"))?;
    let powershell_fence = markdown
        .find(powershell_form)
        .ok_or_else(|| format!("powershell fence must exist: {markdown}"))?;
    assert!(
        bash_fence < powershell_fence,
        "bash form must be presented before the PowerShell variant"
    );
    Ok(())
}

/// A compound artifact-provided command must under-emit (PR #3625 review,
/// devin BUG): the bash fence stays, and the PowerShell fence is replaced
/// by the availability disclosure instead of an invalid translation.
#[test]
fn evidence_summary_md_compound_command_under_emits_to_disclosure() -> Result<(), String> {
    let start_here = serde_json::json!({
        "selected": {
            "state": "top_gap",
            "verify_command": "cargo test a && cargo test b"
        }
    });
    let s = build_pr_evidence_summary(Some(&start_here), None, None, None, None, None);
    let markdown = super::super::render_evidence_summary_md(&s);

    // Bash-only form is still offered, byte-identical.
    let bash_form = "```bash\ncargo test a && cargo test b\n```\n\n";
    assert!(
        markdown.contains(bash_form),
        "bash compound command drifted:\n{markdown}"
    );
    // The disclosure names the command; no powershell fence is emitted for
    // it.
    let disclosure = "PowerShell form unavailable for unsupported or compound commands: `cargo test a && cargo test b`\n\n";
    assert!(
        markdown.contains(disclosure),
        "compound disclosure missing:\n{markdown}"
    );
    assert!(
        !markdown.contains("```powershell\ncargo test a"),
        "compound command must not gain a powershell fence:\n{markdown}"
    );
    let bash_fence = markdown
        .find(bash_form)
        .ok_or_else(|| format!("bash fence must exist: {markdown}"))?;
    let disclosure_at = markdown
        .find(disclosure)
        .ok_or_else(|| format!("disclosure must exist: {markdown}"))?;
    assert!(
        bash_fence < disclosure_at,
        "bash form must be presented before the disclosure"
    );
    Ok(())
}

/// Bash input redirection `<` is a PowerShell parse error (no `<`
/// operator), so the command under-emits the same way as a compound form
/// (PR #3625 follow-up review): bash-only fence plus the availability
/// disclosure, no powershell fence.
#[test]
fn evidence_summary_md_input_redirect_command_under_emits_to_disclosure() -> Result<(), String> {
    let start_here = serde_json::json!({
        "selected": {
            "state": "top_gap",
            "verify_command": "cargo run --bin replay < input.json"
        }
    });
    let s = build_pr_evidence_summary(Some(&start_here), None, None, None, None, None);
    let markdown = super::super::render_evidence_summary_md(&s);

    // Bash-only form is still offered, byte-identical.
    let bash_form = "```bash\ncargo run --bin replay < input.json\n```\n\n";
    assert!(
        markdown.contains(bash_form),
        "bash input-redirect command drifted:\n{markdown}"
    );
    let disclosure = "PowerShell form unavailable for unsupported or compound commands: `cargo run --bin replay < input.json`\n\n";
    assert!(
        markdown.contains(disclosure),
        "input-redirect disclosure missing:\n{markdown}"
    );
    assert!(
        !markdown.contains("```powershell\ncargo run --bin replay"),
        "input-redirect command must not gain a powershell fence:\n{markdown}"
    );
    let bash_fence = markdown
        .find(bash_form)
        .ok_or_else(|| format!("bash fence must exist: {markdown}"))?;
    let disclosure_at = markdown
        .find(disclosure)
        .ok_or_else(|| format!("disclosure must exist: {markdown}"))?;
    assert!(
        bash_fence < disclosure_at,
        "bash form must be presented before the disclosure"
    );
    Ok(())
}

#[test]
fn bounded_findings_document_is_not_reported_complete_but_control_is() {
    // #9010: `analysis_complete` stays true in the producer envelope; the
    // additive `document_complete: false` must still fail the summary closed.
    let bounded = serde_json::json!({
        "run_status": "complete",
        "summary": {"changed_files": 2},
        "analysis_outcome": {
            "analysis_complete": true,
            "document_complete": false,
            "findings_rendered": 1,
            "findings_total": 3,
            "outcome": {"kind": "complete_with_findings"}
        }
    });
    let summary = build_pr_evidence_summary(None, None, None, Some(&bounded), None, None);
    assert_eq!(summary.run_status, "incomplete");
    assert_eq!(
        summary.analysis_complete,
        Some(true),
        "the producer's analysis verdict is preserved, not rewritten"
    );
    assert_eq!(
        summary
            .analysis_outcome
            .as_ref()
            .and_then(|value| value["document_complete"].as_bool()),
        Some(false),
        "the disclosure is propagated, not dropped"
    );
    let markdown = super::super::render_evidence_summary_md(&summary);
    assert!(
        markdown.contains("**Analysis Complete**: `true`"),
        "{markdown}"
    );
    assert!(
        markdown.contains("**Document Complete**: `false`"),
        "{markdown}"
    );
    assert!(markdown.contains("1 of 3"), "{markdown}");
    assert!(markdown.contains("RIPR_CHECK_FINDINGS_BYTES"), "{markdown}");

    // Legacy shape: run_limitations only, no document_complete member.
    let legacy = serde_json::json!({
        "run_status": "complete",
        "run_limitations": [{"category": "limited_findings_bound",
            "run_status": "limited_findings_bound"}],
        "analysis_outcome": {"analysis_complete": true,
            "outcome": {"kind": "complete_with_findings"}}
    });
    let legacy_summary = build_pr_evidence_summary(None, None, None, Some(&legacy), None, None);
    assert_eq!(legacy_summary.run_status, "incomplete");
    assert_eq!(legacy_summary.analysis_complete, Some(true));
    let legacy_md = super::super::render_evidence_summary_md(&legacy_summary);
    assert!(
        legacy_md.contains("**Analysis Complete**: `true`"),
        "{legacy_md}"
    );
    assert!(
        legacy_md.contains("**Document Complete**: `false`"),
        "{legacy_md}"
    );
    assert!(
        legacy_md.contains("finding counts unavailable"),
        "{legacy_md}"
    );
    assert!(!legacy_md.contains("0 of 0"), "{legacy_md}");
    assert!(
        legacy_md.contains("RIPR_CHECK_FINDINGS_BYTES"),
        "{legacy_md}"
    );

    let malformed = serde_json::json!({
        "run_status": "complete",
        "analysis_outcome": {
            "analysis_complete": true,
            "document_complete": "false",
            "outcome": {"kind": "complete_with_findings"}
        }
    });
    let summary = build_pr_evidence_summary(None, None, None, Some(&malformed), None, None);
    assert_eq!(summary.run_status, "incomplete");
    assert_eq!(summary.analysis_complete, Some(true));

    let control = serde_json::json!({
        "run_status": "complete",
        "summary": {"changed_files": 2},
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {"kind": "complete_with_findings"}
        }
    });
    let summary = build_pr_evidence_summary(None, None, None, Some(&control), None, None);
    assert_eq!(summary.run_status, "complete");
    assert_eq!(summary.analysis_complete, Some(true));
    let control_md = super::super::render_evidence_summary_md(&summary);
    assert!(!control_md.contains("Document Complete"), "{control_md}");
}

#[test]
fn typed_incomplete_diff_outcome_is_preserved_and_not_reported_complete() {
    let diff = serde_json::json!({
        "run_status": "complete",
        "summary": {"changed_files": 2},
        "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {
                "kind": "unsupported_input",
                "limitations": [{
                    "kind": "unresolved_conflict_markers",
                    "recovery": {"kind": "resolve_conflicts"}
                }]
            }
        }
    });

    let summary = build_pr_evidence_summary(None, None, None, Some(&diff), None, None);

    assert_eq!(summary.run_status, "incomplete");
    assert_eq!(summary.analysis_complete, Some(false));
    assert_eq!(
        summary
            .analysis_outcome
            .as_ref()
            .and_then(|value| value["outcome"]["kind"].as_str()),
        Some("unsupported_input")
    );

    let rendered = render_pr_evidence_summary_json(&summary);
    assert!(rendered.contains("\"run_status\": \"incomplete\""));
    assert!(rendered.contains("\"analysis_complete\": false"));
    assert!(rendered.contains("unsupported_input"));
    assert!(!rendered.contains("\"run_status\": \"complete\""));

    let markdown = super::super::render_evidence_summary_md(&summary);
    assert!(markdown.contains("**Run Status**: `incomplete`"));
    assert!(markdown.contains("**Analysis Complete**: `false`"));
    assert!(markdown.contains("**Analysis Outcome**: `unsupported_input`"));
    assert!(markdown.contains("unresolved_conflict_markers"));
    assert!(markdown.contains("recovery: `resolve_conflicts`"));
}

#[test]
fn present_top_gap_json_is_copyable() {
    let start_here = serde_json::json!({
        "selected": {
            "state": "top_gap",
            "canonical_gap_id": "gap:rust:src:fn:boundary",
            "language": "rust",
            "repair": {
                "route": "AddBoundaryAssertion",
                "target_file": "tests/lib.rs"
            },
            "verify_command": "cargo test boundary",
            "receipt_command": "ripr agent receipt --gap gap:pr:src:fn",
            "receipt_state": "receipt_missing"
        }
    });
    let s = build_pr_evidence_summary(Some(&start_here), None, None, None, None, None);
    let json = render_pr_evidence_summary_json(&s);
    assert!(
        json.contains("\"canonical_gap_id\": \"gap:rust:src:fn:boundary\""),
        "{json}"
    );
    assert!(
        json.contains("\"verify_command\": \"cargo test boundary\""),
        "{json}"
    );
    assert!(
        json.contains("\"receipt_state\": \"receipt_missing\""),
        "{json}"
    );
    // top_repair_state must be absent when top_repair is present.
    assert!(!json.contains("\"top_repair_state\""), "{json}");
}

#[test]
fn gap_ledger_counts_are_surfaced() {
    let ledger = serde_json::json!({
        "summary": {
            "repairable_total": 4,
            "static_limitation_total": 2,
            "receipt_improved_total": 1
        }
    });
    let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
    assert!(matches!(
        s.gaps.total_actionable,
        U64OrNotAvailable::Value(4)
    ));
    assert!(matches!(
        s.gaps.total_static_limitation,
        U64OrNotAvailable::Value(2)
    ));
    // missing_receipts = repairable_total - receipt_improved_total = 3
    assert!(matches!(s.missing_receipts, U64OrNotAvailable::Value(3)));
}

#[test]
fn repo_exposure_limitations_are_aggregated() -> Result<(), String> {
    let repo = serde_json::json!({
        "run_status": "seam_limit_applied",
        "limitations": [
            {
                "category": "repo_seam_limit_applied",
                "repair_route": "Set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0"
            }
        ]
    });
    let s = build_pr_evidence_summary(None, None, Some(&repo), None, None, None);
    assert_eq!(s.run_status, "unknown");
    assert_eq!(s.limitations.entries().len(), 1);
    assert_eq!(
        s.limitations.entries()[0].category,
        "repo_seam_limit_applied"
    );
    let top_lim = match s.top_limitation.as_ref() {
        Some(l) => l,
        None => return Err("top_limitation must be present".to_string()),
    };
    assert_eq!(top_lim.category, "repo_seam_limit_applied");
    assert!(
        top_lim.why_not_actionable.contains("capped"),
        "{}",
        top_lim.why_not_actionable
    );
    Ok(())
}

#[test]
fn pilot_budget_disclosure_is_preserved_in_pr_summary() -> Result<(), String> {
    let repo = json!({
        "run_status": "seam_limit_applied",
        "limitations": [{
            "category": "pilot_seam_budget_applied",
            "control": "RIPR_PILOT_SEAM_BUDGET",
            "repair_route": "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget."
        }]
    });
    let summary = build_pr_evidence_summary(None, None, Some(&repo), None, None, None);
    let rendered: Value = serde_json::from_str(&render_pr_evidence_summary_json(&summary))
        .map_err(|err| format!("parse pilot-cap summary failed: {err}"))?;
    assert_eq!(
        rendered["top_limitation"],
        json!({
            "category": "pilot_seam_budget_applied",
            "repair_route": "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget.",
            "why_not_actionable": "RIPR_PILOT_SEAM_BUDGET capped the pilot artifacts; not all seams were rendered in this run."
        })
    );
    let markdown = crate::app::pr_summary::render_evidence_summary_md(&summary);
    assert_eq!(
        markdown
            .lines()
            .find(|line| line.starts_with("- why not actionable:")),
        Some(
            "- why not actionable: RIPR_PILOT_SEAM_BUDGET capped the pilot artifacts; not all seams were rendered in this run."
        )
    );
    Ok(())
}

/// An absent repo-exposure artifact leaves limitations not established,
/// not established as none.
///
/// `docs/OUTPUT_SCHEMA.md` states the rule for this summary: "Failure to
/// load any artifact is fail-closed: the affected field is set to
/// `"not_available"` or `null`." Every other field already honours it, so
/// a run that read nothing rendered eleven `not_available` fields beside
/// `## Limitations` / `- none`, which reads as a finding.
#[test]
fn absent_repo_exposure_does_not_report_limitations_as_none() -> Result<(), String> {
    let summary = build_pr_evidence_summary(None, None, None, None, None, None);
    let json = render_pr_evidence_summary_json(&summary);
    let markdown = crate::app::pr_summary::render_evidence_summary_md(&summary);

    let mut failures: Vec<String> = Vec::new();
    if !matches!(summary.limitations, LimitationsOrNotAvailable::NotAvailable) {
        failures.push("limitations is not NotAvailable with no repo exposure".to_string());
    }
    if !json.contains("\"limitations\": \"not_available\"") {
        failures.push(format!(
            "json does not carry not_available limitations: {json}"
        ));
    }
    if !markdown.contains("## Limitations\n\n- not_available\n") {
        failures.push("markdown does not render limitations as not_available".to_string());
    }
    if markdown.contains("## Limitations\n\n- none\n") {
        failures.push("markdown still reports no limitations as a finding".to_string());
    }
    if !markdown.contains("## Top Limitation\n\n- not_available\n") {
        failures.push("markdown does not render the top limitation as not_available".to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// A repo-exposure artifact that was read and names no limitation still
/// reports `none`, and that is the only case that may.
///
/// `docs/OUTPUT_SCHEMA.md` documents repo-exposure's `limitations[]` as
/// "present when repo exposure has a named run limitation or guidance
/// disclosure", so the key being absent from a present artifact is the
/// producer saying there were none.
#[test]
fn read_repo_exposure_with_no_limitation_still_reports_none() -> Result<(), String> {
    let repo = serde_json::json!({ "run_status": "complete" });
    let summary = build_pr_evidence_summary(None, None, Some(&repo), None, None, None);
    let json = render_pr_evidence_summary_json(&summary);
    let markdown = crate::app::pr_summary::render_evidence_summary_md(&summary);

    let mut failures: Vec<String> = Vec::new();
    match &summary.limitations {
        LimitationsOrNotAvailable::Entries(entries) if entries.is_empty() => {}
        LimitationsOrNotAvailable::Entries(entries) => {
            failures.push(format!(
                "{} limitations from an artifact with none",
                entries.len()
            ));
        }
        LimitationsOrNotAvailable::NotAvailable => {
            failures.push("a read artifact with no limitations reported not_available".to_string());
        }
    }
    if !json.contains("\"limitations\": []") {
        failures.push(format!(
            "json does not carry an empty limitations array: {json}"
        ));
    }
    if !markdown.contains("## Limitations\n\n- none\n") {
        failures.push("markdown does not report none for a read artifact".to_string());
    }
    // Both sections answer from `empty_state_line`, so both are pinned in
    // both states: a single-site change is what used to be possible here.
    if !markdown.contains("## Top Limitation\n\n- none\n") {
        failures.push("top limitation does not report none for a read artifact".to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// A `limitations` key that is not an array is malformed input, so it is
/// fail-closed rather than read as an absent key.
#[test]
fn malformed_limitations_are_not_read_as_none() -> Result<(), String> {
    let repo = serde_json::json!({ "run_status": "complete", "limitations": {} });
    let summary = build_pr_evidence_summary(None, None, Some(&repo), None, None, None);
    if matches!(summary.limitations, LimitationsOrNotAvailable::NotAvailable) {
        Ok(())
    } else {
        Err("a non-array limitations value was read as a limitation list".to_string())
    }
}

#[test]
fn missing_diff_evidence_does_not_inherit_repo_exposure_completion() {
    let repo = serde_json::json!({
        "run_status": "complete",
        "limitations": []
    });
    let summary = build_pr_evidence_summary(None, None, Some(&repo), None, None, None);

    assert_eq!(summary.run_status, "unknown");
    assert_eq!(summary.analysis_complete, None);
    let rendered = render_pr_evidence_summary_json(&summary);
    assert!(rendered.contains("\"run_status\": \"unknown\""));
    assert!(!rendered.contains("\"run_status\": \"complete\""));
}

// ── receipt_status six-count tests ───────────────────────────────────────

/// Without any artifacts, receipt_status fields should be not_available —
/// never fake zeros.
#[test]
fn receipt_status_missing_all_artifacts_is_not_available() {
    let s = missing_all();
    assert!(
        matches!(
            s.receipt_status.receipts_present,
            U64OrNotAvailable::NotAvailable
        ),
        "receipts_present must be not_available when ledger is missing"
    );
    assert!(
        matches!(
            s.receipt_status.missing_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "receipt_status.missing_receipts must be not_available when ledger is missing"
    );
    // The four not-yet-derivable fields are always not_available.
    assert!(
        matches!(
            s.receipt_status.orphan_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "orphan_receipts must be not_available (not 0)"
    );
    assert!(
        matches!(
            s.receipt_status.stale_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "stale_receipts must be not_available (not 0)"
    );
    assert!(
        matches!(
            s.receipt_status.gap_mismatch_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "gap_mismatch_receipts must be not_available (not 0)"
    );
    assert!(
        matches!(
            s.receipt_status.verify_failed_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "verify_failed_receipts must be not_available (not 0)"
    );
}

/// JSON output must contain a receipt_status object with the four
/// not-yet-derivable fields set to "not_available", never "0".
/// All four stay not_available even when a ledger summary IS present,
/// because the gap-ledger build has no real producer for them
/// (see #1130 adversarial review — emitting 0 would be a fake zero).
#[test]
fn receipt_status_json_not_derivable_fields_are_not_available_not_zero() {
    let s = missing_all();
    let json = render_pr_evidence_summary_json(&s);
    assert!(
        json.contains("\"receipt_status\""),
        "receipt_status must be present in JSON: {json}"
    );
    assert!(
        json.contains("\"orphan_receipts\": \"not_available\""),
        "orphan_receipts must be not_available in JSON: {json}"
    );
    assert!(
        json.contains("\"stale_receipts\": \"not_available\""),
        "stale_receipts must be not_available in JSON: {json}"
    );
    assert!(
        json.contains("\"gap_mismatch_receipts\": \"not_available\""),
        "gap_mismatch_receipts must be not_available in JSON: {json}"
    );
    assert!(
        json.contains("\"verify_failed_receipts\": \"not_available\""),
        "verify_failed_receipts must be not_available in JSON: {json}"
    );
    // Confirm none of the four appear as a numeric 0.
    // (If they were 0, json would contain e.g. `"orphan_receipts": 0`.)
    assert!(
        !json.contains("\"orphan_receipts\": 0"),
        "orphan_receipts must NOT be 0: {json}"
    );
    assert!(
        !json.contains("\"stale_receipts\": 0"),
        "stale_receipts must NOT be 0: {json}"
    );
    assert!(
        !json.contains("\"gap_mismatch_receipts\": 0"),
        "gap_mismatch_receipts must NOT be 0: {json}"
    );
    assert!(
        !json.contains("\"verify_failed_receipts\": 0"),
        "verify_failed_receipts must NOT be 0: {json}"
    );
}

/// Regression guard for #1130: even when a gap-ledger summary IS present
/// (and even if it carries receipt_stale_total / receipt_verify_failed_total
/// keys), the three gap-ledger-path-only deferred fields stay not_available.
/// The gap-ledger build has no production producer for stale/orphan/mismatch,
/// so a numeric value here would be a fake zero / fabricated count.
///
/// verify_failed_receipts also stays not_available here because no attempt
/// ledger is supplied; it only becomes a real count when an attempt ledger
/// IS supplied (see `verify_failed_receipts_nonzero_when_attempt_ledger_has_real_failure`).
#[test]
fn receipt_status_deferred_fields_stay_not_available_even_with_ledger_summary() {
    let ledger = serde_json::json!({
        "summary": {
            "repairable_total": 3,
            "receipt_improved_total": 1,
            "receipt_unchanged_after_attempt_total": 0,
            // These keys could appear if a future producer wrote them, but
            // the gap-ledger build has no real stale/orphan/mismatch producer.
            "receipt_stale_total": 0,
            "receipt_verify_failed_total": 0
        }
    });
    // No attempt ledger supplied → verify_failed_receipts stays not_available.
    let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
    assert!(
        matches!(
            s.receipt_status.stale_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "stale_receipts must stay not_available (no real producer in gap-ledger build)"
    );
    assert!(
        matches!(
            s.receipt_status.verify_failed_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "verify_failed_receipts must stay not_available when no attempt ledger is supplied"
    );
    assert!(
        matches!(
            s.receipt_status.orphan_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "orphan_receipts must stay not_available"
    );
    assert!(
        matches!(
            s.receipt_status.gap_mismatch_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "gap_mismatch_receipts must stay not_available"
    );
}

/// receipts_present is derived as improved + unchanged_after_attempt.
#[test]
fn receipt_status_receipts_present_derived_from_ledger() {
    let ledger = serde_json::json!({
        "summary": {
            "repairable_total": 5,
            "receipt_improved_total": 2,
            "receipt_unchanged_after_attempt_total": 1
        }
    });
    let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
    // receipts_present = improved(2) + unchanged(1) = 3
    assert!(
        matches!(
            s.receipt_status.receipts_present,
            U64OrNotAvailable::Value(3)
        ),
        "receipts_present must be 3 (2+1)"
    );
    // missing_receipts mirrors top-level: repairable(5) - improved(2) = 3
    assert!(
        matches!(
            s.receipt_status.missing_receipts,
            U64OrNotAvailable::Value(3)
        ),
        "receipt_status.missing_receipts must be 3"
    );
}

#[test]
fn receipt_status_receipts_present_requires_real_counter_evidence() {
    for summary in [
        serde_json::json!({"repairable_total": 2}),
        serde_json::json!({"receipt_improved_total": 3}),
        serde_json::json!({"receipt_unchanged_after_attempt_total": 1}),
        serde_json::json!({"receipt_improved_total": "2", "receipt_unchanged_after_attempt_total": 1}),
        serde_json::json!({"receipt_improved_total": 3, "receipt_unchanged_after_attempt_total": null}),
        serde_json::json!({"receipt_improved_total": u64::MAX, "receipt_unchanged_after_attempt_total": 1}),
    ] {
        let ledger = serde_json::json!({"summary": summary});
        let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
        assert!(
            matches!(
                s.receipt_status.receipts_present,
                U64OrNotAvailable::NotAvailable
            ),
            "invalid receipt counters: {summary}"
        );
    }

    let explicit_zeroes = serde_json::json!({
        "summary": {
            "receipt_improved_total": 0,
            "receipt_unchanged_after_attempt_total": 0
        }
    });
    let s = build_pr_evidence_summary(None, Some(&explicit_zeroes), None, None, None, None);
    assert!(
        matches!(
            s.receipt_status.receipts_present,
            U64OrNotAvailable::Value(0)
        ),
        "explicit numeric zero counters are real zero evidence"
    );
}

#[test]
fn saved_receipt_movement_flows_from_ledger_writer_to_receipts_present() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };

    for (movement, rendered_movement, receipts, warns) in [
        ("unchanged", "unchanged", 1, false),
        ("unchanged_after_attempt", "unchanged", 1, false),
        ("unknown", "unknown", 0, false),
        ("worsened", "worsened", 0, false),
        ("unrecognized_movement", "unrecognized_movement", 0, true),
    ] {
        let records = serde_json::json!({"schema_version": "0.1", "kind": "gap_decision_ledger", "records": [{
            "gap_id": "gap:unchanged-receipt",
            "canonical_gap_id": "gap:unchanged-receipt",
            "kind": "MissingValueAssertion",
            "language": "rust",
            "language_status": "stable",
            "scope": "pr_local",
            "evidence_class": "return_value",
            "gap_state": "unchanged_after_attempt",
            "policy_state": "blocked",
            "repairability": "repairable",
            "repair_route": {"route_kind": "AddValueAssertion"},
            "verification_commands": ["cargo test invoice"],
            "source_currentness": "candidate_current",
            "receipt": {"state": "complete", "movement": movement}
        }]});
        let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::Records,
            records_path: "records.json".to_string(),
            records_json: Ok(records.to_string()),
        });
        let rendered = render_gap_decision_ledger_json(&report)
            .map_err(|error| format!("ledger writer must render: {error}"))?;
        let ledger: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|error| format!("ledger writer JSON must parse: {error}"))?;

        assert_eq!(
            ledger["records"][0]["receipt"]["movement"],
            rendered_movement
        );
        assert_eq!(ledger["records"][0]["gap_state"], "unchanged_after_attempt");
        assert_eq!(
            ledger["summary"]["receipt_unchanged_after_attempt_total"],
            receipts
        );
        let warnings = ledger["warnings"]
            .as_array()
            .ok_or("ledger warnings must be an array")?;
        let movement_warning =
            warnings
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|warning| {
                    warning.contains("unknown receipt movement") && warning.contains(movement)
                });
        assert_eq!(movement_warning, warns, "{movement}");
        let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
        assert!(
            matches!(s.receipt_status.receipts_present, U64OrNotAvailable::Value(n) if n == receipts),
            "{movement}"
        );
    }
    Ok(())
}

/// A repairable gap with no receipt evidence shows up as missing_receipts >= 1.
#[test]
fn claimed_repair_with_no_receipt_shows_in_missing_receipts() -> Result<(), String> {
    // One repairable gap, no receipt_improved_total => missing = 1.
    let ledger = serde_json::json!({
        "summary": {
            "repairable_total": 1,
            "receipt_improved_total": 0,
            "receipt_unchanged_after_attempt_total": 0
        }
    });
    let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
    match s.receipt_status.missing_receipts {
        U64OrNotAvailable::Value(n) => assert!(
            n >= 1,
            "missing_receipts must be >= 1 when repair claimed with no receipt"
        ),
        U64OrNotAvailable::NotAvailable => {
            return Err(
                "missing_receipts must be a concrete value when ledger is present".to_string(),
            );
        }
    }
    // Top-level missing_receipts must agree.
    match s.missing_receipts {
        U64OrNotAvailable::Value(n) => assert!(
            n >= 1,
            "top-level missing_receipts must be >= 1 when repair claimed with no receipt"
        ),
        U64OrNotAvailable::NotAvailable => {
            return Err(
                "top-level missing_receipts must be a concrete value when ledger is present"
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// JSON must contain receipt_status with receipts_present and
/// missing_receipts as computed integers when the gap ledger is present.
/// The three gap-ledger-path-only fields stay not_available because their
/// producers are not on this path (see #1130).
/// verify_failed_receipts stays not_available here because no attempt ledger
/// is supplied; when an attempt ledger IS supplied it becomes a real count
/// (see `verify_failed_receipts_nonzero_when_attempt_ledger_has_real_failure`).
#[test]
fn receipt_status_json_derived_fields_are_integers() {
    let ledger = serde_json::json!({
        "summary": {
            "repairable_total": 4,
            "receipt_improved_total": 1,
            "receipt_unchanged_after_attempt_total": 1
        }
    });
    // No attempt ledger → verify_failed_receipts stays not_available.
    let s = build_pr_evidence_summary(None, Some(&ledger), None, None, None, None);
    let json = render_pr_evidence_summary_json(&s);
    // receipts_present = 1+1 = 2
    assert!(
        json.contains("\"receipts_present\": 2"),
        "receipts_present must be 2 in JSON: {json}"
    );
    // missing_receipts in receipt_status = repairable(4) - improved(1) = 3
    // (Note: the JSON key appears twice — once at top level, once inside receipt_status.
    //  We cannot distinguish them by plain contains, so we just confirm the value 3 appears.)
    assert!(
        json.contains("\"missing_receipts\": 3"),
        "missing_receipts=3 must appear in JSON: {json}"
    );
    // The three gap-ledger-path-only deferred fields must still be not_available.
    assert!(
        json.contains("\"orphan_receipts\": \"not_available\""),
        "orphan_receipts must remain not_available even when ledger is present: {json}"
    );
    assert!(
        json.contains("\"stale_receipts\": \"not_available\""),
        "stale_receipts must remain not_available even when ledger is present: {json}"
    );
    assert!(
        json.contains("\"gap_mismatch_receipts\": \"not_available\""),
        "gap_mismatch_receipts must remain not_available even when ledger is present: {json}"
    );
    // verify_failed_receipts: not_available when no attempt ledger supplied.
    assert!(
        json.contains("\"verify_failed_receipts\": \"not_available\""),
        "verify_failed_receipts must be not_available without an attempt ledger: {json}"
    );
}

// ── verify_failed_receipts non-zero proof ────────────────────────────────

/// Build an attempt-ledger JSON that mirrors the real `swarm_ingest.rs:861`
/// fixture: `verify.status:"failed"`, `exit_code:1` → `attempt_outcome:
/// "receipt_present"` with `classification.state:"verify_failed"`.
///
/// When that entry flows through the attempt-ledger build (which reads
/// `verify_result` from outcomes, populating it as `"fail"` or the verbatim
/// status string), the resulting `attempts[].verify_result` is a failure
/// token. This helper synthesises that terminal ledger JSON exactly as the
/// real attempt-ledger JSON writer produces it — avoiding the full pipeline
/// while being traceable to the real producer.
fn attempt_ledger_with_one_failure() -> serde_json::Value {
    serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "swarm-attempt-ledger",
        "attempts": [
            {
                "packet_id": "packet:python:verify-fail",
                "canonical_gap_id": "gap:python:verify-fail",
                "attempt_id": "attempt:gap-python-verify-fail:receipt-present",
                "actor_kind": "codex",
                "verify_command": "pytest tests/test_verify.py",
                // "failed" is the verbatim value that swarm_ingest.rs records
                // when verify.status:"failed" (exit_code:1) — the same case as
                // swarm_ingest.rs:861 fail_closed_verify_failed_but_movement_claimed.
                "verify_result": "failed",
                "outcome": "receipt_present",
                "receipt_state": "receipt_present",
                "reason": "verify_failed guard fired before provenance check"
            }
        ]
    })
}

fn attempt_ledger_all_passed() -> serde_json::Value {
    serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "swarm-attempt-ledger",
        "attempts": [
            {
                "packet_id": "packet:rust:boundary",
                "canonical_gap_id": "gap:rust:boundary",
                "attempt_id": "attempt:gap-rust-boundary:evidence-improved",
                "actor_kind": "codex",
                "verify_command": "cargo test boundary",
                "verify_result": "pass",
                "outcome": "evidence_improved",
                "receipt_state": "receipt_present",
                "reason": "evidence improved after verify passed"
            }
        ]
    })
}

/// Non-zero proof (a): with a real-failure input, verify_failed_receipts == 1.
/// The `verify_result:"failed"` value mirrors the output of the real
/// swarm_ingest.rs pipeline for `verify.status:"failed"` (the
/// `fail_closed_verify_failed_but_movement_claimed` fixture at line 861).
#[test]
fn verify_failed_receipts_nonzero_when_attempt_ledger_has_real_failure() {
    let ledger = attempt_ledger_with_one_failure();
    let s = build_pr_evidence_summary(None, None, None, None, None, Some(&ledger));
    assert!(
        matches!(
            s.receipt_status.verify_failed_receipts,
            U64OrNotAvailable::Value(1)
        ),
        "verify_failed_receipts must be 1 when attempt ledger has one failed-verify entry"
    );
    // stale/orphan/gap_mismatch must remain not_available in all cases.
    assert!(
        matches!(
            s.receipt_status.stale_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "stale_receipts must stay not_available"
    );
    assert!(
        matches!(
            s.receipt_status.orphan_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "orphan_receipts must stay not_available"
    );
    assert!(
        matches!(
            s.receipt_status.gap_mismatch_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "gap_mismatch_receipts must stay not_available"
    );
    let json = render_pr_evidence_summary_json(&s);
    assert!(
        json.contains("\"verify_failed_receipts\": 1"),
        "JSON must show verify_failed_receipts: 1 — got: {json}"
    );
}

/// Non-zero proof (b): with an all-passed attempt ledger, verify_failed_receipts == 0.
/// This is an honest 0: we inspected the ledger and no failure was present.
#[test]
fn verify_failed_receipts_zero_when_attempt_ledger_all_passed() {
    let ledger = attempt_ledger_all_passed();
    let s = build_pr_evidence_summary(None, None, None, None, None, Some(&ledger));
    assert!(
        matches!(
            s.receipt_status.verify_failed_receipts,
            U64OrNotAvailable::Value(0)
        ),
        "verify_failed_receipts must be 0 (honest inspected zero) when all verifies passed"
    );
    let json = render_pr_evidence_summary_json(&s);
    assert!(
        json.contains("\"verify_failed_receipts\": 0"),
        "JSON must show verify_failed_receipts: 0 (honest zero) — got: {json}"
    );
    // stale/orphan/gap_mismatch must remain not_available.
    assert!(
        json.contains("\"stale_receipts\": \"not_available\""),
        "stale_receipts must stay not_available: {json}"
    );
    assert!(
        json.contains("\"orphan_receipts\": \"not_available\""),
        "orphan_receipts must stay not_available: {json}"
    );
    assert!(
        json.contains("\"gap_mismatch_receipts\": \"not_available\""),
        "gap_mismatch_receipts must stay not_available: {json}"
    );
}

/// Non-zero proof (c): with no attempt ledger, verify_failed_receipts == not_available.
#[test]
fn verify_failed_receipts_not_available_when_no_attempt_ledger() {
    let s = build_pr_evidence_summary(None, None, None, None, None, None);
    assert!(
        matches!(
            s.receipt_status.verify_failed_receipts,
            U64OrNotAvailable::NotAvailable
        ),
        "verify_failed_receipts must be not_available when no attempt ledger supplied"
    );
    let json = render_pr_evidence_summary_json(&s);
    assert!(
        json.contains("\"verify_failed_receipts\": \"not_available\""),
        "JSON must show verify_failed_receipts: not_available — got: {json}"
    );
}

/// is_verify_failure_result covers all expected failure tokens and rejects
/// non-failure tokens.
#[test]
fn is_verify_failure_result_matches_expected_tokens() {
    assert!(is_verify_failure_result("fail"));
    assert!(is_verify_failure_result("failed"));
    assert!(is_verify_failure_result("error"));
    assert!(!is_verify_failure_result("pass"));
    assert!(!is_verify_failure_result("passed"));
    assert!(!is_verify_failure_result("not_run"));
    assert!(!is_verify_failure_result("not_applicable"));
    assert!(!is_verify_failure_result(""));
    assert!(!is_verify_failure_result("unknown"));
}

/// #16512: the public library builder applies the same schema-version check
/// as `ripr pr-summary`, so an unsupported stamped ledger projects no counts.
#[test]
fn library_builder_projects_nothing_from_an_unsupported_ledger_version() {
    let ledger = |version: &str| {
        serde_json::json!({
            "schema_version": version,
            "kind": "gap_decision_ledger",
            "summary": {
                "repairable_total": 7,
                "static_limitation_total": 2,
                "receipt_improved_total": 1,
                "receipt_unchanged_after_attempt_total": 1
            },
            "records": []
        })
    };
    let supported = build_pr_evidence_summary(None, Some(&ledger("0.1")), None, None, None, None);
    assert!(
        matches!(supported.gaps.total_actionable, U64OrNotAvailable::Value(7)),
        "a supported 0.1 ledger projects its repairable count"
    );
    let future = build_pr_evidence_summary(None, Some(&ledger("0.2")), None, None, None, None);
    assert!(
        matches!(
            future.gaps.total_actionable,
            U64OrNotAvailable::NotAvailable
        ),
        "an unsupported 0.2 ledger projects no actionable count"
    );
    assert!(
        matches!(
            future.gaps.total_static_limitation,
            U64OrNotAvailable::NotAvailable
        ),
        "an unsupported 0.2 ledger projects no static-limitation count"
    );
    assert!(
        matches!(
            future.receipt_status.receipts_present,
            U64OrNotAvailable::NotAvailable
        ),
        "an unsupported 0.2 ledger projects no receipt count"
    );
    // A baseline does not turn the refused count into zero: no gap is
    // reported resolved or new against a count that was never read.
    let baseline = serde_json::json!({"gaps": {"total_actionable": 7}});
    let with_baseline = build_pr_evidence_summary(
        None,
        Some(&ledger("0.2")),
        None,
        None,
        Some(&baseline),
        None,
    );
    assert!(
        matches!(with_baseline.gaps.resolved, NullableU64::Null),
        "no resolved count against an unread current ledger"
    );
    assert!(
        matches!(with_baseline.gaps.new_actionable, NullableU64::Null),
        "no new count against an unread current ledger"
    );
    assert!(
        with_baseline.gaps.gap_delta_note.is_some(),
        "the missing comparison input is named"
    );
    let compared = build_pr_evidence_summary(
        None,
        Some(&ledger("0.1")),
        None,
        None,
        Some(&baseline),
        None,
    );
    assert!(
        matches!(compared.gaps.resolved, NullableU64::Value(0)),
        "a readable ledger still compares against the baseline"
    );
}

#[test]
fn baseline_without_a_numeric_actionable_count_projects_no_deltas() {
    // #19723: an unreadable baseline count is not zero; it would report every
    // current gap as new.
    let ledger = serde_json::json!({
        "schema_version": "0.1",
        "kind": "gap_decision_ledger",
        "summary": {"repairable_total": 7, "static_limitation_total": 0},
        "records": []
    });
    for baseline in [
        serde_json::json!({"gaps": {"total_actionable": "not_available"}}),
        serde_json::json!({"gaps": {}}),
        serde_json::json!({}),
    ] {
        let summary =
            build_pr_evidence_summary(None, Some(&ledger), None, None, Some(&baseline), None);
        assert!(
            matches!(summary.gaps.total_actionable, U64OrNotAvailable::Value(7)),
            "the current count is still projected for {baseline}"
        );
        assert!(
            matches!(summary.gaps.new_actionable, NullableU64::Null),
            "no new count against {baseline}"
        );
        assert!(
            matches!(summary.gaps.resolved, NullableU64::Null),
            "no resolved count against {baseline}"
        );
        assert!(
            matches!(summary.gaps.regressed, NullableU64::Null),
            "no regressed count against {baseline}"
        );
        assert!(
            summary
                .gaps
                .gap_delta_note
                .as_deref()
                .is_some_and(|note| note.contains("baseline has no actionable count")),
            "the missing baseline count is named for {baseline}"
        );
    }
    let numeric = serde_json::json!({"gaps": {"total_actionable": 5}});
    let compared =
        build_pr_evidence_summary(None, Some(&ledger), None, None, Some(&numeric), None);
    assert!(
        matches!(compared.gaps.new_actionable, NullableU64::Value(2)),
        "a numeric baseline still yields deltas"
    );
}
