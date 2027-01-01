use super::report::{
    FRESH_REVIEW_SUMMARY_HEADLINE, NO_ANALYSIS_YET, non_advisory_receipt_reason,
    review_summary_before_analysis_artifact, review_summary_is_fresh_early_state,
    reviewer_summary_headline_markdown,
};
use super::types::AgentReviewSummaryReport;
use crate::output::markdown::{PowershellForm, command_shell_disclosure, powershell_form};

/// What a missing agent receipt means before any repair (#3906, N5).
///
/// A receipt is written only after a focused test edit, by the repair's
/// after phase (or a manual verify and receipt), so its absence before a
/// repair is the expected state, not a loop step to run now. The generated
/// CI summary prints the same text; it holds no single quote so the workflow
/// can carry it in a single-quoted shell string.
pub(crate) const NO_RECEIPT_BEFORE_REPAIR: &str = "No agent receipt yet. None is expected before a repair: the after-phase command the before phase prints writes it after the focused test edit.";

pub(crate) fn render_agent_review_summary_markdown(report: &AgentReviewSummaryReport) -> String {
    let mut rendered = String::new();
    rendered.push_str("# RIPR Agent Review Summary\n\n");
    rendered.push_str(&format!("Status: {}\n", report.status));
    match &report.target_seam {
        Some(seam) => rendered.push_str(&format!("Target seam: {}\n", seam.seam_id)),
        None => rendered.push_str("Target seam: unknown\n"),
    }
    let before_analysis =
        review_summary_before_analysis_artifact(&report.surfaces, report.analysis_outcome.as_ref());
    let fresh = review_summary_is_fresh_early_state(
        &report.surfaces,
        report.analysis_outcome.as_ref(),
        &report.static_movement,
    );
    if fresh {
        rendered.push_str("Movement: nothing to compare yet.\n");
    } else {
        rendered.push_str(&format!("Movement: {}\n", report.static_movement.state));
    }
    if report.static_movement.state == "missing_artifact"
        && report.static_movement.evidence_artifact.is_none()
    {
        if report
            .surfaces
            .iter()
            .any(|surface| surface.name == "agent_receipt" && surface.state == "missing")
        {
            rendered.push_str(&format!("Receipt: {NO_RECEIPT_BEFORE_REPAIR}\n"));
        } else {
            rendered.push_str("Receipt: unavailable or invalid.\n");
        }
    }
    if let Some(reason) = non_advisory_receipt_reason(&report.static_movement, &report.surfaces) {
        rendered.push_str(&format!(
            "Receipt: {reason}; the movement above is not review evidence.\n"
        ));
    }
    match &report.analysis_outcome {
        Some(outcome) => rendered.push_str(&format!(
            "Analysis outcome: {} ({})\n",
            outcome.kind.as_str(),
            if outcome.kind.is_complete() {
                "complete"
            } else {
                "incomplete"
            }
        )),
        None if fresh => {
            // The Reviewer Focus headline says what is missing (#20589).
            rendered.push_str("Analysis outcome: not available yet\n");
        }
        None if before_analysis => {
            rendered.push_str(&format!("Analysis outcome: {NO_ANALYSIS_YET}\n"));
        }
        None => {
            rendered.push_str("Analysis outcome: unavailable (incomplete)\n");
            // Carry the producer-artifact reason (for example a findings-bounded
            // check document and its RIPR_CHECK_FINDINGS_BYTES recovery) as
            // an escaped code span instead of dropping it (#9010).
            if let Some(surface) = report
                .surfaces
                .iter()
                .find(|surface| surface.name == "analysis_outcome")
            {
                rendered.push_str(&format!(
                    "Analysis outcome reason: {}\n",
                    crate::output::markdown::code_span(&surface.summary)
                ));
            }
        }
    }
    if let Some(before) = &report.static_movement.before_class {
        let after = report
            .static_movement
            .after_class
            .as_deref()
            .unwrap_or("unknown");
        rendered.push_str(&format!("Static class: {before} -> {after}\n"));
    }
    if let Some(statement) = &report.static_movement.scope_statement {
        // #23777: the movement above speaks for one file's comparison.
        rendered.push_str(&format!("Scope: {statement}\n"));
    }
    if let Some(artifact) = &report.static_movement.evidence_artifact {
        rendered.push_str(&format!("Evidence artifact: {artifact}\n"));
    }
    rendered.push('\n');
    rendered.push_str("## Reviewer Focus\n\n");
    let headline = reviewer_summary_headline_markdown(
        &report.status,
        report.target_seam.as_ref(),
        &report.static_movement,
        report.analysis_outcome.as_ref(),
        &report.surfaces,
    );
    rendered.push_str(&format!("{headline}\n\n"));
    let what_changed = if fresh {
        FRESH_REVIEW_SUMMARY_HEADLINE.to_string()
    } else if before_analysis {
        NO_ANALYSIS_YET.to_string()
    } else {
        report.reviewer_summary.what_changed.clone()
    };
    // #20589: with nothing to compare yet, the headline above is already the
    // whole answer.
    if what_changed != headline {
        rendered.push_str(&format!("What changed: {what_changed}\n"));
    }
    rendered.push_str(&format!("Evidence: {}\n", report.reviewer_summary.evidence));
    rendered.push_str(&format!(
        "Remaining: {}\n",
        report.reviewer_summary.remaining
    ));
    if !report.reviewer_summary.reviewer_should_inspect.is_empty() {
        rendered.push_str("\nInspect:\n");
        for item in &report.reviewer_summary.reviewer_should_inspect {
            rendered.push_str(&format!("- {item}\n"));
        }
    }
    if let Some(next_command) = &report.next_command {
        rendered.push_str("\nNext command:\n\n");
        if next_command.runs_after_test_edit() {
            rendered.push_str(&format!(
                "{}\n\n",
                crate::app::agent_status::AFTER_TEST_EDIT_NOTE
            ));
        }
        rendered.push_str(command_shell_disclosure());
        rendered.push_str("```bash\n");
        rendered.push_str(&next_command.command);
        rendered.push_str("\n```\n");
        match powershell_form(&next_command.command) {
            PowershellForm::Translated(line) => {
                rendered.push_str("\n```powershell\n");
                rendered.push_str(&line);
                rendered.push_str("\n```\n");
            }
            PowershellForm::SameAsBash => {}
            PowershellForm::Unavailable => rendered.push_str(&format!(
                "{}: `{}`\n",
                crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE,
                next_command.command
            )),
        }
    }
    rendered.push_str("\n## Limits\n\n");
    rendered.push_str("- Static artifact relationship only.\n");
    rendered.push_str("- No runtime mutation execution.\n");
    rendered.push_str("- No automatic source edits.\n");
    rendered.push_str("- No generated tests.\n");
    rendered
}
