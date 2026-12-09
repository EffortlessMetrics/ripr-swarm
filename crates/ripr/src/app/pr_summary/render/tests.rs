#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::output::first_pr::{
    MANUAL_RECEIPT_LABEL, MANUAL_VERIFY_LABEL, RECEIPT_AFTER_VERIFY_LABEL, VERIFY_AFTER_EDIT_LABEL,
};

#[test]
fn verification_collision_preserves_reproduction_roles() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let repair_start = "ripr agent start --root .";
    for verify in [
        "ripr check",
        repair_start,
        "cargo test boundary",
        "not_available",
    ] {
        let context = crate::output::markdown::selected_command_context(
            &root,
            verify,
            "ripr receipt write --gap example --status not_run",
        );
        let packet = serde_json::json!({"status": "actionable", "selected": {
            "state": "top_gap", "verify_command": verify,
            "repair_command": repair_start, "command_context": context,
        }});
        let summary = super::super::json::build_pr_evidence_summary(
            Some(&packet),
            None,
            None,
            None,
            None,
            None,
        );
        let markdown = render_evidence_summary_md(&summary);
        let local = markdown
            .split("## Local Reproduction Commands\n\n")
            .nth(1)
            .ok_or("local reproduction section missing")?;
        assert_eq!(
            local.matches("```bash\nripr check\n```").count(),
            1,
            "{local}"
        );
        assert_eq!(
            local
                .matches(&format!("```bash\n{repair_start}\n```"))
                .count(),
            1,
            "{local}"
        );
        assert!(
            local.contains("```bash\nripr first-pr --root . --head HEAD\n```"),
            "{local}"
        );
        let expected_verify_count = usize::from(verify != "not_available");
        assert_eq!(
            local.matches("Verify after the test edit:").count(),
            expected_verify_count,
            "{local}"
        );
        if expected_verify_count == 1 {
            let rooted = context["verify"]["bash"]
                .as_str()
                .ok_or("verify context missing")?;
            assert_eq!(local.matches(&code_span(rooted)).count(), 1, "{local}");
            assert_eq!(
                summary
                    .local_reproduction_commands
                    .last()
                    .map(String::as_str),
                Some(verify)
            );
        }
    }
    Ok(())
}

#[test]
fn selected_context_is_shared_by_summary_surfaces_without_changing_raw_json() -> Result<(), String>
{
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    for verify in [
        "python -m pytest tests/test_pricing.py",
        "cargo test a && cargo test b",
    ] {
        let receipt = "ripr receipt write --gap example --verify-command 'python -m pytest tests/test_pricing.py' --status not_run";
        let context = crate::output::markdown::selected_command_context(&root, verify, receipt);
        let packet = serde_json::json!({"status": "actionable", "selected": {
            "state": "top_gap", "verify_command": verify, "receipt_command": receipt,
            "command_context": context,
        }});
        let mut legacy_summary = String::new();
        render_start_here_top_gap(&mut legacy_summary, Some(&packet));
        let summary = super::super::json::build_pr_evidence_summary(
            Some(&packet),
            None,
            None,
            None,
            None,
            None,
        );
        let markdown = render_evidence_summary_md(&summary);
        let start_here = crate::output::first_pr::first_pr_start_here_markdown(&packet);
        let json: Value = serde_json::from_str(
            &super::super::json::render_pr_evidence_summary_json(&summary),
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(json["top_repair"]["verify_command"], verify);
        assert_eq!(json["top_repair"]["receipt_command"], receipt);
        assert_eq!(json["top_repair"]["command_context"], context);
        assert!(
            summary
                .local_reproduction_commands
                .iter()
                .any(|command| command == verify)
        );
        for output in [&legacy_summary, &markdown, &start_here] {
            assert!(
                !output.contains(&format!("`{verify}`")),
                "unrooted displayed command: {output}"
            );
            if let Some(bash) = context["verify"]["bash"].as_str() {
                assert!(output.contains(&code_span(bash)), "{output}");
            } else {
                assert!(output.contains("unavailable:"), "{output}");
            }
            let receipt_bash = context["receipt"]["bash"]
                .as_str()
                .ok_or("receipt context absent")?;
            assert!(output.contains(&code_span(receipt_bash)), "{output}");
        }
    }
    Ok(())
}

/// #3906: the legacy start-here section shows the carried repair start
/// before verify, and nothing when start-here carries none.
#[test]
fn start_here_top_gap_leads_with_the_carried_repair_start() -> Result<(), String> {
    let command = "ripr agent repair --root crates/pricing --seam-id seam-b --phase before";
    let mut start_here = serde_json::json!({
        "selected": {
            "state": "top_gap",
            "seam_id": "seam-b",
            "verify_command": "ripr agent verify --root . --json",
            "repair_command": command
        }
    });
    let mut with = String::new();
    render_start_here_top_gap(&mut with, Some(&start_here));
    let start = with
        .find(&format!("- start repair: `{command}`\n"))
        .ok_or_else(|| format!("missing start repair line:\n{with}"))?;
    // #3906 (F60-14): the after phase follows the start, then the
    // manual verify and receipt, under the shared labels.
    let after = with
        .find(&format!(
            "- {}: {REPAIR_AFTER_PHASE_STEP}\n",
            REPAIR_AFTER_PHASE_LABEL.to_lowercase()
        ))
        .ok_or_else(|| format!("missing after-phase line:\n{with}"))?;
    let verify = with
        .find(&format!("- {}: `", MANUAL_VERIFY_LABEL.to_lowercase()))
        .ok_or_else(|| format!("missing manual verify line:\n{with}"))?;
    let receipt = with
        .find(&format!("- {}: `", MANUAL_RECEIPT_LABEL.to_lowercase()))
        .ok_or_else(|| format!("missing manual receipt line:\n{with}"))?;
    if !(start < after && after < verify && verify < receipt) {
        return Err(format!(
            "the repair transaction must read in order:\n{with}"
        ));
    }
    if with.contains("- verify: `") || with.contains("- receipt: `") {
        return Err(format!(
            "verify and receipt must not be peer steps:\n{with}"
        ));
    }

    if let Some(selected) = start_here
        .get_mut("selected")
        .and_then(Value::as_object_mut)
    {
        selected.remove("repair_command");
    }
    let mut without = String::new();
    render_start_here_top_gap(&mut without, Some(&start_here));
    if without.contains("start repair") || without.contains("agent repair") {
        return Err(format!("no repair start without the field:\n{without}"));
    }
    if without.contains(&format!("- {}: ", REPAIR_AFTER_PHASE_LABEL.to_lowercase()))
        || without.contains("without a repair attempt")
        || !without.contains(&format!("- {}: `", VERIFY_AFTER_EDIT_LABEL.to_lowercase()))
        || !without.contains(&format!(
            "- {}: `",
            RECEIPT_AFTER_VERIFY_LABEL.to_lowercase()
        ))
    {
        return Err(format!(
            "without a start, verify and receipt run after the test edit:\n{without}"
        ));
    }
    Ok(())
}

/// The redirect command from #4950's reproduction: a `>` redirect whose
/// bash form writes UTF-16 under Windows PowerShell 5.1, so the twin is
/// the guarded BOM-free UTF-8 write.
const REDIRECT_COMMAND: &str = "ripr check --root . --mode instant --format repo-exposure-json > target/ripr/reports/repo-exposure.json";

fn missing_artifact_start_here(command: &str) -> Value {
    serde_json::json!({
        "selected": {
            "state": "missing_artifact",
            "artifact": {"path": "target/ripr/reports/repo-exposure.json"},
            "regeneration_command": command
        }
    })
}

fn blocked_start_here(command: &str) -> Value {
    serde_json::json!({
        "selected": {
            "state": "blocked_artifact",
            "message": "first-run packet is blocked by unavailable evidence",
            "next_command": command
        }
    })
}

fn assert_redirect_pair(out: &str) -> Result<(), String> {
    let bash = out
        .find(&format!("- next command: `{REDIRECT_COMMAND}`\n"))
        .ok_or_else(|| format!("bash next command drifted:\n{out}"))?;
    let twin = out
        .find("- next command (PowerShell): `")
        .ok_or_else(|| format!("powershell twin missing:\n{out}"))?;
    if !out.contains("WriteAllText") {
        return Err(format!("twin must be the guarded UTF-8 write:\n{out}"));
    }
    if bash > twin {
        return Err(format!("bash form must come before the twin:\n{out}"));
    }
    Ok(())
}

/// #4950: the missing-artifact Start Here next command pairs its bash
/// form with the shared PowerShell translation, like first-pr's pairing
/// of the same `regeneration_command` field.
#[test]
fn start_here_missing_next_command_pairs_redirect_with_powershell_twin() -> Result<(), String> {
    let mut out = String::new();
    render_start_here_missing(
        &mut out,
        Some(&missing_artifact_start_here(REDIRECT_COMMAND)),
    );
    assert_redirect_pair(&out)
}

/// #4950: the blocked Start Here next command pairs the same way for the
/// same `next_command` field first-pr pairs.
#[test]
fn start_here_blocked_next_command_pairs_redirect_with_powershell_twin() -> Result<(), String> {
    let mut out = String::new();
    render_start_here_blocked(&mut out, Some(&blocked_start_here(REDIRECT_COMMAND)));
    assert_redirect_pair(&out)
}

/// #4950: for the same packet, pr-summary's Start Here carries exactly
/// the PowerShell pairing first-pr renders for the same JSON fields —
/// counted, so the surfaces cannot drift apart silently in either
/// direction.
#[test]
fn start_here_next_command_powershell_count_matches_first_pr_pairing() -> Result<(), String> {
    for packet in [
        missing_artifact_start_here(REDIRECT_COMMAND),
        blocked_start_here(REDIRECT_COMMAND),
    ] {
        let mut summary = String::new();
        match packet.pointer("/selected/state").and_then(Value::as_str) {
            Some("missing_artifact") => {
                render_start_here_missing(&mut summary, Some(&packet));
            }
            _ => render_start_here_blocked(&mut summary, Some(&packet)),
        }
        let first_pr = crate::output::first_pr::first_pr_start_here_markdown(&packet);
        let count = |text: &str| text.matches("(PowerShell)").count();
        if count(&summary) != count(&first_pr) {
            return Err(format!(
                "PowerShell pairing count must match first-pr for the same packet:\n\
                     pr-summary:\n{summary}\nfirst-pr:\n{first_pr}"
            ));
        }
        if count(&summary) != 1 {
            return Err(format!(
                "a redirect command pairs exactly one PowerShell twin:\n\
                     pr-summary:\n{summary}\nfirst-pr:\n{first_pr}"
            ));
        }
    }
    Ok(())
}

/// #4950 negative control: a command PowerShell runs unchanged gains no
/// twin — the bash bytes stay the only command form — and the
/// runs-unchanged note is the only added line.
#[test]
fn start_here_plain_next_command_gains_no_powershell_twin() -> Result<(), String> {
    let bash = "ripr check --root . --mode instant --format repo-exposure-json";
    let mut out = String::new();
    render_start_here_missing(&mut out, Some(&missing_artifact_start_here(bash)));
    if !out.contains(&format!("- next command: `{bash}`\n")) {
        return Err(format!("bash next command drifted:\n{out}"));
    }
    if out.contains("- next command (PowerShell)") {
        return Err(format!(
            "an unchanged command must not gain a PowerShell twin:\n{out}"
        ));
    }
    // Host-aware (#7729): on Windows the unchanged-claim names cmd.exe
    // as a supported console.
    let unchanged_note = if cfg!(windows) {
        "- next command runs unchanged in cmd.exe, PowerShell, and Git Bash.\n"
    } else {
        "- next command runs unchanged in Bash and PowerShell; cmd.exe is not supported.\n"
    };
    if !out.contains(unchanged_note) {
        return Err(format!("unchanged note missing:\n{out}"));
    }
    Ok(())
}

/// #4950 negative control: a compound command under-emits to the shared
/// availability disclosure instead of an invalid or invented translation.
#[test]
fn start_here_compound_next_command_discloses_unavailable_form() -> Result<(), String> {
    let bash =
        "ripr check --root . --json > check.json && ripr reports gap-ledger --out ledger.json";
    let mut out = String::new();
    render_start_here_blocked(&mut out, Some(&blocked_start_here(bash)));
    if !out.contains(&format!("- next command: `{bash}`\n")) {
        return Err(format!("bash next command drifted:\n{out}"));
    }
    let disclosure = format!(
        "- {}: `{bash}`\n",
        crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE
    );
    if !out.contains(&disclosure) {
        return Err(format!("compound disclosure missing:\n{out}"));
    }
    if out.contains("- next command (PowerShell)") {
        return Err(format!(
            "a compound command must not gain a PowerShell twin:\n{out}"
        ));
    }
    Ok(())
}

/// #4950 negative control: a missing or empty command keeps its existing
/// `not_available` line and gains no shell outcome at all.
#[test]
fn start_here_absent_next_command_keeps_not_available_without_powershell() -> Result<(), String> {
    for render in [
        render_start_here_missing as fn(&mut String, Option<&Value>),
        render_start_here_blocked,
    ] {
        let mut out = String::new();
        render(
            &mut out,
            Some(&serde_json::json!({
                "selected": {"state": "missing_artifact"}
            })),
        );
        if !out.contains("- next command: `not_available`\n") {
            return Err(format!("absent field must keep its state line:\n{out}"));
        }
        if out.contains("PowerShell") {
            return Err(format!(
                "absent command must gain no PowerShell lines:\n{out}"
            ));
        }
    }
    Ok(())
}
