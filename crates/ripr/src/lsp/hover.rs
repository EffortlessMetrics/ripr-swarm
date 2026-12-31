use super::HOVER_TEXT;
use super::actions::inspect_finding_quick_fix_offered;
use super::client_features::ClientFeatureProfile;
use super::position::line_span_range;
use super::state::{AnalysisAttemptState, AnalysisHealth, AnalysisSnapshot, format_duration};
use super::uri::{CappedArtifactRead, read_artifact_capped};
use crate::agent::loop_commands;
use crate::analysis::ClassifiedSeam;
use crate::config::LspDiagnosticProfile;
use crate::domain::{DiagnosticWitness, ExposureClass, Finding, StageEvidence, StageState};
use crate::output::agent_seam_packets::{
    allowed_edit_surface_for_gap_route, gap_record_packet_do_not_do,
    suggested_assertion_for_classified_seam, targeted_test_brief_outline_for_classified_seam,
};
use crate::output::first_useful_action::DEFAULT_FIRST_USEFUL_ACTION_OUT;
use crate::output::gap_decision_ledger::{GapRecord, preview_receipt_write_command};
use crate::output::human::{plain_observation_wording, plain_stop_condition};
use crate::output::markdown::{code_span, inline_prose_literal};
use crate::output::placeholder_assertion::fill_in_note_line;
use crate::output::preview_actionability::{
    PreviewActionability, is_preview_actionability_missing_summary, preview_actionability_for,
};
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use serde_json::Value;
use std::path::Path;
use tower_lsp_server::ls_types::{
    Diagnostic, Hover, HoverContents, MarkupContent, MarkupKind, NumberOrString, Position, Range,
};

/// Join configured language labels for prose: `Rust`, `Rust and Python`,
/// `Rust, Python, and TypeScript`.
pub(super) fn join_language_labels(labels: &[String]) -> String {
    match labels {
        [] => "Rust".to_string(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, rest @ ..] => {
            let mut text = first.clone();
            for (index, label) in rest.iter().enumerate() {
                if index + 1 == rest.len() {
                    text.push_str(", and ");
                } else {
                    text.push_str(", ");
                }
                text.push_str(label);
            }
            text
        }
    }
}

/// What the server knows when a hover has no evidence to show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum NoEvidenceState {
    /// No snapshot has committed and no analysis attempt is queued or running.
    NotAnalyzed,
    /// No snapshot has committed yet and an attempt is queued or running.
    Analyzing,
    /// A snapshot committed and its producer outcome is `no_changed_lines`:
    /// the diff against the base has no changed lines.
    AnalyzedNoChanges { base: Option<String> },
    /// A snapshot committed and its producer outcome is `no_scope` or
    /// `no_behavioral_candidates`: the last analysis analyzed nothing at all,
    /// which is not an all-clear for the change an agent believes it made
    /// (#12416). Carries the outcome kind (the default-base cause sentence
    /// differs per kind) and the requested base (`None` = the loader's
    /// default resolution).
    AnalyzedNoScope {
        kind: crate::analysis_outcome::AnalysisOutcomeKind,
        requested_base: Option<String>,
        /// The whole disclosure when the cause is known and a base retry
        /// cannot help: the saved diff only deleted files (#16992) or changed
        /// only test evidence (#20489), or untracked routed files are the
        /// unread input (#20388).
        definite_cause: Option<String>,
    },
    /// A snapshot committed; this position simply has no evidence.
    Analyzed,
}

/// What the server observed about a file quarantined as
/// `no_analyzed_saved_content` (#11452). Each variant states only a fact the
/// server read; anything it cannot distinguish falls to
/// [`UnanalyzedFileCause::NoCommittedAnalysis`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum UnanalyzedFileCause {
    /// The file is not on disk, so no analysis can read its saved content.
    NotOnDisk,
    /// An analysis attempt is queued or running.
    AttemptInProgress,
    /// A snapshot committed, yet it recorded no saved content for this file.
    SnapshotDidNotRecordFile,
    /// No snapshot committed and the latest attempt failed.
    LatestAttemptFailed,
    /// No snapshot has committed (no attempt observed, or it ended without one).
    NoCommittedAnalysis,
}

/// Classify an unanalyzed file from observed state. Order is fail-closed: a
/// route is only offered when the server observed the fact it rests on.
pub(super) fn classify_unanalyzed_file(
    file_on_disk: bool,
    state: AnalysisAttemptState,
    snapshot_committed: bool,
) -> UnanalyzedFileCause {
    if !file_on_disk {
        UnanalyzedFileCause::NotOnDisk
    } else if matches!(
        state,
        AnalysisAttemptState::Queued | AnalysisAttemptState::Running
    ) {
        UnanalyzedFileCause::AttemptInProgress
    } else if snapshot_committed {
        UnanalyzedFileCause::SnapshotDidNotRecordFile
    } else if state == AnalysisAttemptState::Failed {
        UnanalyzedFileCause::LatestAttemptFailed
    } else {
        UnanalyzedFileCause::NoCommittedAnalysis
    }
}

/// The hover sentence for an unanalyzed file: the observed cause and the
/// recovery that cause honors. Static-only; it claims no finding.
pub(super) fn unanalyzed_file_hover_route(cause: UnanalyzedFileCause) -> &'static str {
    match cause {
        UnanalyzedFileCause::NotOnDisk => {
            "this file is not on disk, so ripr has no saved content to analyze; save it, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)."
        }
        UnanalyzedFileCause::AttemptInProgress => {
            "an analysis attempt is already queued or running; whether it covers this file is not yet known."
        }
        UnanalyzedFileCause::SnapshotDidNotRecordFile => {
            "the latest committed analysis did not record this file's saved content; run `ripr: Refresh Full Analysis` (`ripr.refresh`) to ask again. ripr does not know why it was not recorded."
        }
        UnanalyzedFileCause::LatestAttemptFailed => {
            "the latest analysis attempt failed and no analysis has committed; resolve the reported failure, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)."
        }
        UnanalyzedFileCause::NoCommittedAnalysis => {
            "no analysis has committed for this workspace, so ripr has not analyzed this file's saved content; run `ripr: Refresh Full Analysis` (`ripr.refresh`)."
        }
    }
}

/// The no-evidence hover, aware of whether any analysis has committed or is
/// running, and which languages the workspace analyzes (#9604 finding 32).
/// Before the first successful analysis the generic "run the CLI" pointer
/// names the wrong recovery, and while an attempt is running no action is
/// needed at all (#11253). The language list comes from the session
/// configuration instead of a hardcoded `Rust`.
pub(super) fn hover_response_without_evidence(
    state: NoEvidenceState,
    languages: &[String],
) -> Hover {
    let language_text = join_language_labels(languages);
    let value = match state {
        // The analyzed, Rust-only workspace renders the exact legacy text so
        // the long-standing generic hover stays byte-identical.
        NoEvidenceState::Analyzed if languages.len() == 1 && languages[0] == "Rust" => {
            HOVER_TEXT.to_string()
        }
        NoEvidenceState::Analyzed => format!(
            "ripr estimates static RIPR exposure for changed {language_text} behavior. Run `ripr check --format json` for current findings."
        ),
        NoEvidenceState::AnalyzedNoChanges { base } => {
            let base_text = base.map_or_else(
                || "the base ref".to_string(),
                |base| format!("the base ref {}", code_span(&base.to_string())),
            );
            format!(
                "**ripr** found no changed lines against {base_text} at its last analysis, so there is nothing to grade. ripr estimates static RIPR exposure for changed {language_text} behavior; findings appear here after a change against the base is saved and analyzed."
            )
        }
        // #12416: the shared not-all-clear fact plus the editor set-a-base
        // recovery. The cause sentence is the same bytes MCP's
        // `empty_scope_hint` carries; only the surface wrapper differs, so a
        // no-scope session never dead-ends in the generic analyzed advice.
        NoEvidenceState::AnalyzedNoScope {
            definite_cause: Some(disclosure),
            ..
        } => format!("**ripr** {disclosure}"),
        NoEvidenceState::AnalyzedNoScope {
            kind,
            requested_base,
            definite_cause: None,
        } => {
            let cause = kind.empty_scope_cause_sentence(
                requested_base.as_deref(),
                crate::analysis_outcome::EmptyScopeDiffAuthority::SavedWorktree,
            );
            format!(
                "**ripr** {cause}. {}",
                super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE
            )
        }
        NoEvidenceState::Analyzing => format!(
            "**ripr** analysis is in progress. ripr estimates static RIPR exposure for changed {language_text} behavior, and the result will appear here when the analysis completes (the first analysis of a large repository can take a while). No action is needed."
        ),
        NoEvidenceState::NotAnalyzed => format!(
            "ripr estimates static RIPR exposure for changed {language_text} behavior, but has not analyzed this workspace yet. Run `ripr: Refresh Full Analysis` (`ripr.refresh`) (or `ripr check --format json`) to obtain findings."
        ),
    };
    markdown_hover(value)
}

pub(super) fn markdown_hover(value: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: None,
    }
}

pub(super) fn diagnostic_hover_response(diagnostic: &Diagnostic) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: diagnostic_hover_markdown(diagnostic),
        }),
        range: Some(hover_range(diagnostic)),
    }
}

#[cfg(test)]
pub(super) fn finding_hover_response(finding: &Finding, diagnostic: &Diagnostic) -> Hover {
    finding_hover_response_among(Path::new("/workspace"), finding, diagnostic, &[])
}

/// Hover for a finding whose diagnostic shares the cursor position with
/// other finding diagnostics (#15335). Every line of one removed run is
/// projected onto the same current-file position, so the hover of the first
/// finding would otherwise hide the rest: the other removed code is listed
/// under it with its old-file line.
///
/// `root` is the snapshot's workspace root, which copied commands name.
pub(super) fn finding_hover_response_among(
    root: &Path,
    finding: &Finding,
    diagnostic: &Diagnostic,
    others: &[&Finding],
) -> Hover {
    let mut value = finding_hover_markdown(root, diagnostic, finding);
    if let Some(note) = other_removed_code_note(others) {
        value.push_str("\n\n");
        value.push_str(&note);
    }
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(hover_range(diagnostic)),
    }
}

/// The removed findings among `others` that name an old-file line, as a
/// bounded list. `None` when there are none, so an ordinary hover is unchanged.
fn other_removed_code_note(others: &[&Finding]) -> Option<String> {
    let removed: Vec<(String, &Finding)> = others
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .filter_map(|finding| finding.old_line_text().map(|old| (old, *finding)))
        .collect();
    if removed.is_empty() {
        return None;
    }
    let mut lines = vec!["## Other removed code at this position".to_string()];
    for (old, finding) in removed.iter().take(MAX_LINE_HOVER_FINDINGS) {
        lines.push(format!(
            "- {old}: {} ({}, finding {})",
            code_span(&finding.probe.expression),
            code_span(finding.class.as_str()),
            code_span(&finding.id)
        ));
    }
    if removed.len() > MAX_LINE_HOVER_FINDINGS {
        lines.push(format!(
            "- {} more removed finding(s) at this position are not shown.",
            removed.len() - MAX_LINE_HOVER_FINDINGS
        ));
    }
    Some(lines.join("\n"))
}

/// Bound on findings rendered in one line hover; the rest are counted.
const MAX_LINE_HOVER_FINDINGS: usize = 5;

/// How many related tests a finding hover lists, as the seam hover does. A
/// changed line in a widely used function can have dozens, and the full list
/// pushed every other section out of view.
const HOVER_RELATED_TESTS: usize = 5;

/// Actionable-profile guidance for a line that has snapshot findings but no
/// published diagnostic. Names routes that exist for every LSP client: the
/// server key `diagnosticProfile` (initializationOptions or the pulled
/// `ripr` configuration section) and `diagnostic_profile` under the `lsp`
/// table in `ripr.toml`. `ripr.diagnosticProfile` is the VS Code settings-UI name.
const ACTIONABLE_PROFILE_UNPUBLISHED_FINDINGS_GUIDANCE: &str = "The `actionable` diagnostic profile publishes only current `weakly_exposed`, `reachable_unrevealed` or `no_static_path` findings with a producer-backed repair route (a named missing value or check and a fix site), so these are not diagnostics. Set `diagnosticProfile` to `full` (VS Code setting `ripr.diagnosticProfile`) or `[lsp] diagnostic_profile = \"full\"` in `ripr.toml` to publish them";

/// Tail of the guidance when this client is offered the Inspect finding quick
/// fix (#13440): the same negotiated decision that gates the code action.
const INSPECT_FINDING_OFFERED_TAIL: &str = " with their Inspect finding quick fix.";

/// Tail when this client is not offered the quick fix: no executable Inspect
/// finding quick fix is offered until the editor integration registers the
/// `ripr.copyContext` client command.
const INSPECT_FINDING_NOT_OFFERED_TAIL: &str = ". This client did not advertise the `ripr.copyContext` command, so no executable Inspect finding quick fix is offered; the quick fix needs an editor integration that registers that command.";

/// Hover for a position with no published diagnostic but with snapshot
/// findings on its line — the findings the code lens on that line summarizes.
/// Under the `actionable` profile these are route-less or exposed findings
/// the profile does not publish; describing them here keeps the editor
/// surfaces consistent instead of sending the reader to the CLI.
pub(super) fn line_findings_hover_response(
    findings: &[&Finding],
    profile: LspDiagnosticProfile,
    client_features: &ClientFeatureProfile,
) -> Hover {
    let mut lines = vec![
        "**ripr** no published diagnostic at this position".to_string(),
        String::new(),
        format!(
            "The current analysis snapshot has {} finding(s) on this line; the code lens on this line summarizes them (one lens per distinct title).",
            findings.len()
        ),
    ];
    if profile == LspDiagnosticProfile::Actionable {
        let tail = if inspect_finding_quick_fix_offered(client_features) {
            INSPECT_FINDING_OFFERED_TAIL
        } else {
            INSPECT_FINDING_NOT_OFFERED_TAIL
        };
        lines.push(format!(
            "{ACTIONABLE_PROFILE_UNPUBLISHED_FINDINGS_GUIDANCE}{tail}"
        ));
    } else {
        lines.push(
            "They have no published diagnostic under the current severity configuration."
                .to_string(),
        );
    }
    for finding in findings.iter().take(MAX_LINE_HOVER_FINDINGS) {
        lines.push(String::new());
        lines.push(format!(
            "### `{}` {} {}",
            finding.class.as_str(),
            finding.probe.family.as_str(),
            // #14420: a head-only arm names its result (`Size::Medium => 450`).
            code_span(&crate::output::flow_sink_line::with_arm_result(
                finding,
                &finding.probe.expression
            ))
        ));
        lines.push(format!("Finding: {}", code_span(&finding.id.to_string())));
        lines.extend([
            stage_line("reach", &finding.ripr.reach),
            stage_line("infection", &finding.ripr.infect),
            stage_line("propagation", &finding.ripr.propagate),
            stage_line("observation", &finding.ripr.reveal.observe),
            discriminator_stage_line(finding),
        ]);
    }
    if findings.len() > MAX_LINE_HOVER_FINDINGS {
        lines.push(String::new());
        lines.push(format!(
            "{} more finding(s) on this line are not shown.",
            findings.len() - MAX_LINE_HOVER_FINDINGS
        ));
    }
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: lines.join("\n"),
        }),
        range: None,
    }
}

/// Seam evidence hover for seam diagnostics. Renders the RIPR
/// evidence path that produced the seam's grip class plus related-test
/// citations and the next-step suggestion. Looks up the seam by
/// `diagnostic.data.seam_id` rather than parsing the diagnostic
/// message — the lookup contract from
/// `state::classified_seam_for_diagnostic`.
pub(super) fn classified_seam_hover_response(
    seam: &ClassifiedSeam,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: classified_seam_hover_markdown(seam, snapshot),
        }),
        range: Some(hover_range(diagnostic)),
    }
}

pub(super) fn hover_with_analysis_health(
    hover: Hover,
    snapshot: &AnalysisSnapshot,
    health: &AnalysisHealth,
) -> Hover {
    let mut hover = hover_with_snapshot_status(hover, snapshot);
    if !health.allows_current_repairs()
        && let HoverContents::Markup(content) = &mut hover.contents
    {
        let recovery = if matches!(
            health.state,
            AnalysisAttemptState::Queued | AnalysisAttemptState::Running
        ) {
            "Wait for saved-workspace analysis to complete."
        } else {
            "Resolve any reported analysis failure, then run `ripr: Refresh Full Analysis` (`ripr.refresh`) to obtain current saved-workspace evidence."
        };
        content.value = format!(
            "**ripr retained evidence is not current** (latest attempt: `{}`, run status: `{}`). \
             Inspect this snapshot only; do not use its repair or verification commands as current guidance. \
             {recovery}\n\n{}",
            health.state.as_str(),
            health.run_status(),
            content.value
        );
    }
    hover
}

pub(super) fn hover_with_snapshot_status(mut hover: Hover, snapshot: &AnalysisSnapshot) -> Hover {
    let HoverContents::Markup(content) = &mut hover.contents else {
        return hover;
    };
    content.value.push_str("\n\n---\n");
    content.value.push_str("Analysis snapshot: generated ");
    let age_duration = snapshot.refresh.age();
    let age = age_duration
        .map(format_duration)
        .unwrap_or_else(|| "at an unknown time".to_string());
    content.value.push_str(&age);
    if age_duration.is_some() {
        content.value.push_str(" ago");
    }
    if let Some(duration) = snapshot.refresh.duration {
        content.value.push_str("; last refresh took ");
        content.value.push_str(&format_duration(duration));
    }
    content.value.push('.');
    hover
}

pub(super) fn diagnostic_at_position<'a>(
    diagnostics: &'a [Diagnostic],
    position: &Position,
) -> Option<&'a Diagnostic> {
    // Prefer a column-precise diagnostic over a line-level one.
    let mut covering = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic_covers_position(diagnostic, position));
    let first = covering.next()?;
    if !is_line_level_diagnostic(first) {
        return Some(first);
    }
    covering
        .find(|diagnostic| !is_line_level_diagnostic(diagnostic))
        .or(Some(first))
}

/// Precision belongs to the diagnostic producer, not its numeric endpoints.
/// An empty range is line-level whatever its metadata says (a half-open
/// empty range could never be hovered); older diagnostics without metadata
/// keep that zero-width whole-line behavior, and a nonempty 0..120 span alone
/// never establishes coarse provenance.
pub(super) fn is_line_level_diagnostic(diagnostic: &Diagnostic) -> bool {
    diagnostic.range.start == diagnostic.range.end
        || diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("line_level"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// The range a hover highlights. A zero-width diagnostic is hoverable across
/// its whole line, so its hover highlights that line rather than an empty
/// span the cursor is never inside.
fn hover_range(diagnostic: &Diagnostic) -> Range {
    let range = diagnostic.range;
    if range.start == range.end {
        line_span_range(range.start.line)
    } else {
        precise_hover_extent(diagnostic)
    }
}

/// The range hover matches for a precise diagnostic: its range, with the end
/// moved to the producer's `data.hover_end_character` when the display range
/// was capped short of a longer expression (#6799). Only an end on the same
/// line and past the range end is honored, so the metadata can extend the
/// expression's own span but never shrink it or reach another line.
fn precise_hover_extent(diagnostic: &Diagnostic) -> Range {
    let mut range = diagnostic.range;
    let hover_end = diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("hover_end_character"))
        .and_then(Value::as_u64)
        .and_then(|end| u32::try_from(end).ok());
    if let Some(end) = hover_end
        && range.start.line == range.end.line
        && end > range.end.character
    {
        range.end.character = end;
    }
    range
}

/// True if `diagnostic`'s range covers `position`. Useful for callers
/// that need to scan all overlapping diagnostics (e.g., backend hover
/// preferring seam-bearing diagnostics over finding-bearing ones).
pub(super) fn diagnostic_covers_position(diagnostic: &Diagnostic, position: &Position) -> bool {
    if is_line_level_diagnostic(diagnostic) {
        return position.line == diagnostic.range.start.line;
    }
    position_in_range(position, &precise_hover_extent(diagnostic))
}

pub(super) fn is_gap_diagnostic(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("source"))
        .and_then(Value::as_str)
        == Some("gap_decision_ledger")
}

/// The governed exposure-classification tokens. Diagnostics whose code is one
/// of these are exposure findings and lead with the plain word (#9367).
const EXPOSURE_CLASSIFICATIONS: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// The hover header for a diagnostic. Exposure findings lead with the plain
/// word for the class, not the raw schema token (#9367): the token stays
/// available on `Diagnostic.code` for the Problems panel and LLM consumers,
/// while a human reading the hover meets governed vocabulary
/// (`ExposureClass::plain_label`). Diagnostics that are not exposure findings
/// (seam grips, gap decisions, scope or budget limitations) keep their stable
/// code in the header — calling a budget omission a "finding: unknown" would
/// misdescribe a delivery limitation as an unknown-class exposure.
fn hover_header(classification: &str) -> String {
    if EXPOSURE_CLASSIFICATIONS.contains(&classification) {
        format!("**ripr** finding: {}", class_header_label(classification))
    } else {
        format!("**ripr** {}", code_span(classification))
    }
}

fn class_header_label(classification: &str) -> &'static str {
    match classification {
        "exposed" => "exposed",
        "weakly_exposed" => "weak",
        "reachable_unrevealed" => "unrevealed",
        "no_static_path" => "no path",
        _ => "unknown",
    }
}

fn diagnostic_hover_markdown(diagnostic: &Diagnostic) -> String {
    if is_gap_diagnostic(diagnostic)
        && let Some(data) = &diagnostic.data
    {
        return gap_diagnostic_hover_markdown(diagnostic, data);
    }
    let classification = diagnostic
        .code
        .as_ref()
        .map(number_or_string_label)
        .unwrap_or_else(|| "static exposure".to_string());
    let mut lines = vec![
        hover_header(&classification),
        String::new(),
        super::diagnostics::message_in_hover(&diagnostic.message),
    ];
    if let Some(data) = &diagnostic.data {
        if let Some(finding_id) = data.get("finding_id").and_then(|value| value.as_str()) {
            lines.push(String::new());
            lines.push(format!("Finding: {}", code_span(finding_id)));
        }
        if let Some(probe_id) = data.get("probe_id").and_then(|value| value.as_str()) {
            lines.push(format!("Probe: {}", code_span(probe_id)));
        }
        if let Some(gap_id) = data
            .get("canonical_gap_id")
            .and_then(|value| value.as_str())
        {
            lines.push(format!("Canonical gap: {}", code_span(gap_id)));
        }
    }
    lines.join("\n")
}

fn gap_diagnostic_hover_markdown(diagnostic: &Diagnostic, data: &Value) -> String {
    gap_hover::render(diagnostic, data)
}

mod gap_hover {
    use super::{
        Diagnostic, Value, push_gap_evidence_boundary, push_gap_hover_limits,
        push_gap_repair_route, push_gap_verify_and_receipt, push_optional_data_line,
        push_optional_spoken_line,
    };

    pub(super) fn render(diagnostic: &Diagnostic, data: &Value) -> String {
        let mut lines = vec!["**ripr** test gap".to_string(), String::new()];
        push_gap_evidence_boundary(&mut lines, data);
        push_state_section(&mut lines, diagnostic, data);
        push_why_this_matters(&mut lines);
        push_gap_repair_route(&mut lines, data);
        push_gap_verify_and_receipt(&mut lines, data);
        push_gap_hover_limits(&mut lines);
        lines.join("\n")
    }

    fn push_state_section(lines: &mut Vec<String>, diagnostic: &Diagnostic, data: &Value) {
        lines.extend([
            diagnostic.message.clone(),
            String::new(),
            "## Gap".to_string(),
        ]);
        push_optional_data_line(lines, "gap ID (for scripts)", data, &["canonical_gap_id"]);
        push_optional_data_line(lines, "gap", data, &["gap_id"]);
        push_optional_spoken_line(lines, "kind", data, &["gap_kind"]);
        push_optional_data_line(lines, "state", data, &["gap_state"]);
        push_optional_data_line(lines, "policy", data, &["policy_state"]);
        push_optional_data_line(lines, "repairability", data, &["repairability"]);
        push_optional_data_line(lines, "authority", data, &["authority_boundary"]);
    }

    fn push_why_this_matters(lines: &mut Vec<String>) {
        lines.push(String::new());
        lines.push("## Why this matters".to_string());
        lines.push(
            "This diagnostic comes from a validated ripr gap record. Use the route below as local repair guidance; the editor only shows what ripr already found."
                .to_string(),
        );
    }
}

fn push_gap_evidence_boundary(lines: &mut Vec<String>, data: &Value) {
    lines.push("## Evidence boundary".to_string());
    push_optional_data_line(lines, "Language", data, &["language"]);
    push_optional_data_line(lines, "Status", data, &["language_status"]);
    if value_at(data, &["language_status"]).and_then(string_value) == Some("preview") {
        lines.push("Evidence: syntax-first".to_string());
    }
    for limit in gap_static_limit_lines(data) {
        lines.push(limit);
    }
    if value_at(data, &["language_status"]).and_then(string_value) == Some("preview") {
        lines.push("Action: advisory only".to_string());
    }
    lines.push(String::new());
}

fn gap_static_limit_lines(data: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(kind) = value_at(data, &["static_limit_kind"]).and_then(string_value) {
        lines.push(format!("Static limit: {kind}"));
    }
    if let Some(detail) = value_at(data, &["static_limit_detail"]).and_then(string_value) {
        lines.push(format!("Static limit detail: {detail}"));
    }
    if let Some(items) = value_at(data, &["static_limits"]).and_then(Value::as_array) {
        for item in items.iter().take(5) {
            match item {
                Value::String(text) if !text.trim().is_empty() => {
                    lines.push(format!("Static limit: {text}"));
                }
                Value::Object(_) => {
                    if let Some(kind) = item.get("static_limit_kind").and_then(string_value) {
                        lines.push(format!("Static limit: {kind}"));
                    }
                    if let Some(detail) = item.get("detail").and_then(string_value) {
                        lines.push(format!("Static limit detail: {detail}"));
                    }
                }
                _ => {}
            }
        }
    }
    lines
}

fn push_gap_repair_route(lines: &mut Vec<String>, data: &Value) {
    let Some(route) = value_at(data, &["repair_route"]) else {
        return;
    };
    lines.push(String::new());
    lines.push("## Repair route".to_string());
    push_optional_spoken_line(lines, "route", route, &["route_kind"]);
    push_optional_data_line(lines, "changed behavior", route, &["changed_behavior"]);
    if let Some(target) = value_at(route, &["target_file"]).and_then(string_value) {
        let mut target = target.to_string();
        if let Some(line) = value_at(route, &["target_line"]).and_then(Value::as_u64) {
            target.push(':');
            target.push_str(&line.to_string());
        }
        lines.push(format!("- target: {}", code_span(&target)));
    }
    push_optional_data_line(lines, "related test", route, &["related_test"]);
    push_optional_data_line(lines, "assertion shape", route, &["assertion_shape"]);
    if let Some(stop_conditions) = value_at(route, &["stop_conditions"]).and_then(Value::as_array) {
        let stops = stop_conditions
            .iter()
            .filter_map(string_value)
            .take(5)
            .collect::<Vec<_>>();
        if !stops.is_empty() {
            lines.push("- stop if:".to_string());
            for stop in stops {
                lines.push(format!("  - {}", plain_stop_condition(stop)));
            }
        }
    }
}

fn push_gap_verify_and_receipt(lines: &mut Vec<String>, data: &Value) {
    let verify_commands = value_at(data, &["verification_commands"])
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(string_value)
                .take(5)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let regeneration_commands = value_at(data, &["regeneration_commands"])
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(string_value)
                .take(5)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // FIX #1617 slice 2: producer-owned typed specs carry the execution
    // mode beside the legacy display strings, so the hover can say whether
    // a route is directly executable or needs a shell (redirect). Elements
    // missing either field render nothing rather than a guessed marker.
    let regeneration_specs = value_at(data, &["regeneration_command_specs"])
        .and_then(Value::as_array)
        .map(|items| items.iter().take(5).collect::<Vec<_>>())
        .unwrap_or_default();
    let regeneration_withheld =
        value_at(data, &["regeneration_commands_withheld"]).and_then(Value::as_bool) == Some(true);
    let receipt = value_at(data, &["receipt"]);
    if verify_commands.is_empty()
        && regeneration_commands.is_empty()
        && regeneration_specs.is_empty()
        && !regeneration_withheld
        && receipt.is_none()
    {
        return;
    }

    lines.push(String::new());
    lines.push("## Verify and receipt".to_string());
    for command in verify_commands {
        lines.push(format!("- verify: {}", code_span(command)));
    }
    for spec in &regeneration_specs {
        let Some(mode) = spec.get("execution_mode").and_then(string_value) else {
            continue;
        };
        let Some(display) = spec.get("human_display").and_then(string_value) else {
            continue;
        };
        lines.push(format!("- regenerate ({mode}): {}", code_span(display)));
    }
    for command in regeneration_commands {
        lines.push(format!("- regenerate: {}", code_span(command)));
    }
    if regeneration_withheld {
        lines.push(
            "- regenerate: not shown: the recorded command cannot be bound to this workspace root"
                .to_string(),
        );
    }
    if let Some(path) = receipt
        .and_then(|receipt| value_at(receipt, &["path"]))
        .and_then(string_value)
    {
        lines.push(format!("- receipt artifact: {}", code_span(path)));
    }
    if let Some(movement) = receipt
        .and_then(|receipt| value_at(receipt, &["movement"]))
        .and_then(string_value)
    {
        lines.push(format!("- receipt movement: {}", code_span(movement)));
    }
}

fn push_gap_hover_limits(lines: &mut Vec<String>) {
    lines.push(String::new());
    lines.push("## Limits".to_string());
    lines.push(
        "- Static projection only; this hover does not run analysis, mutation testing, providers, or policy gates."
            .to_string(),
    );
    lines.push("- The editor does not edit source or generate tests.".to_string());
}

fn push_optional_data_line(lines: &mut Vec<String>, label: &str, value: &Value, path: &[&str]) {
    if let Some(text) = value_at(value, path).and_then(string_value) {
        lines.push(format!("- {label}: {}", code_span(text)));
    }
}

/// Like `push_optional_data_line`, but a CamelCase machine name is spoken as
/// words (`AddBoundaryAssertion` -> `Add boundary assertion`); the raw name
/// stays in the diagnostic `data` (#10695).
fn push_optional_spoken_line(lines: &mut Vec<String>, label: &str, value: &Value, path: &[&str]) {
    if let Some(text) = value_at(value, path).and_then(string_value) {
        lines.push(format!(
            "- {label}: {}",
            code_span(&super::diagnostics::camel_case_words(text))
        ));
    }
}

fn value_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn finding_hover_markdown(root: &Path, diagnostic: &Diagnostic, finding: &Finding) -> String {
    let classification = diagnostic
        .code
        .as_ref()
        .map(number_or_string_label)
        .unwrap_or_else(|| "static exposure".to_string());
    let mut lines = vec![hover_header(&classification), String::new()];
    push_preview_boundary(&mut lines, finding);
    push_preview_actionability(&mut lines, root, finding);
    if let Some(disclosure) = finding.source_currentness_disclosure() {
        lines.push(format!("**Source:** {disclosure}"));
        lines.push(String::new());
    }
    lines.extend([
        super::diagnostics::message_in_hover(&diagnostic.message),
        String::new(),
        "## RIPR Evidence".to_string(),
        stage_line("reach", &finding.ripr.reach),
        stage_line("infection", &finding.ripr.infect),
        stage_line("propagation", &finding.ripr.propagate),
        stage_line("observation", &finding.ripr.reveal.observe),
        discriminator_stage_line(finding),
    ]);
    if let Some(gap) = &finding.canonical_gap {
        lines.push(String::new());
        lines.push("## Gap ID".to_string());
        lines.push(format!("ID: {}", code_span(&gap.id.to_string())));
    }
    if let Some(mut witness) = DiagnosticWitness::from_finding(finding) {
        // The diagnostic carries the session-bound drill-in (#3948); the
        // hover shows the same command rather than the portable domain one.
        if let Some(command) = diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("explain_command"))
            .and_then(Value::as_str)
        {
            witness.explain_command = command.to_string();
        }
        // #14420: a head-only arm names the result the flow model read on its
        // line (`Size::Medium => 450`), the value a test must pin. Hover text
        // only: the diagnostic's data and identity keep the head.
        if let std::borrow::Cow::Owned(joined) =
            crate::output::flow_sink_line::with_arm_result(finding, &witness.changed_expression)
        {
            witness.changed_expression = joined;
        }
        push_diagnostic_witness(
            &mut lines,
            &witness,
            super::diagnostics::FixSiteRole::of(finding, &witness),
        );
        let summary = crate::domain::FixInstructionSummary::from_witness(&witness);
        // A blank line ends the witness list; without it Markdown folds this
        // line into the last bullet (#14464).
        lines.push(String::new());
        lines.push(format!(
            "**Fix instruction:** {}",
            fix_instruction_label(&summary, finding)
        ));
    }

    if !finding.related_tests.is_empty() {
        lines.push(String::new());
        lines.push("## Related Tests".to_string());
        for test in finding.related_tests.iter().take(HOVER_RELATED_TESTS) {
            // #5344: a test that misses the change says why instead of
            // listing a `none` oracle grade.
            let why = crate::output::related_test_miss::related_test_miss_reason(
                test,
                &finding.probe.family,
            );
            // #5927: only an unmatched row uses the `misses/checked` form, as
            // in human output; a matched row keeps its oracle kind and
            // strength and adds the reason it still misses. A row with no
            // recorded oracle (for example `has no assertion`) shows only the
            // reason, so hover never grades an oracle that does not exist.
            let label = crate::output::related_test_miss::related_test_miss_label(test);
            let oracle_text = match (&why, &test.oracle) {
                (Some(why), Some(oracle)) if test.is_examined_only() => format!(
                    " {label}: {why}; checked {}",
                    code_span(&crate::output::related_test_miss::checked_assertion_text(
                        oracle
                    ))
                ),
                (Some(why), None) => format!(" {label}: {why}"),
                (why, Some(oracle)) => {
                    // The assertion is source text: as plain Markdown a
                    // wrapped call ends the list row, and `__name__` or `*args`
                    // loses its characters to emphasis.
                    let mut text = format!(
                        " \u{2014} {}: {}",
                        crate::output::related_test_miss::oracle_projection(
                            &test.oracle_strength,
                            &test.oracle_kind,
                            true,
                        ),
                        code_span(&crate::output::related_test_miss::checked_assertion_text(
                            oracle
                        ))
                    );
                    if let Some(why) = why {
                        text.push_str(&format!("; {label}: {why}"));
                    }
                    text
                }
                (None, None) => String::new(),
            };
            lines.push(format!(
                "- {} {}{}",
                code_span(&format!("{}:{}", test.file.display(), test.line)),
                code_span(&test.name.to_string()),
                oracle_text
            ));
        }
        // A Rust finding keeps only its first rows, so the matched total says
        // how many are left out and whether `explain` still has them.
        let total = finding.related_tests_total();
        let omitted = total.saturating_sub(HOVER_RELATED_TESTS);
        if omitted > 0 {
            let tests = if omitted == 1 { "test" } else { "tests" };
            lines.push(format!(
                "- {omitted} more related {tests}{}",
                if total == finding.related_tests.len() {
                    "; `ripr explain` lists them all"
                } else {
                    " not shown"
                }
            ));
        }
    }

    // The preview summary among them repeats the reason that "Preview
    // Actionability" gives above, and adds a to-do for ripr's own developers
    // (#20306).
    let weaknesses: Vec<&String> = finding
        .missing
        .iter()
        .filter(|item| !is_preview_actionability_missing_summary(item))
        .collect();
    if !weaknesses.is_empty() {
        lines.push(String::new());
        lines.push("## Weakness".to_string());
        for item in weaknesses {
            lines.push(format!("- {}", plain_observation_wording(item)));
        }
    }

    lines.join("\n")
}

fn fix_instruction_label(
    summary: &crate::domain::FixInstructionSummary,
    finding: &Finding,
) -> String {
    use crate::domain::FixInstructionState;
    match summary.state {
        // #17835: plain words. These lines are read by editor users, so they
        // say what to do, not which internal state produced the line.
        FixInstructionState::FixSiteReady => {
            "test location found — open the related test and check what it asserts"
        }
        // `from_witness` also files an unresolved missing discriminator under
        // this state, which keeps repair actions fail-closed. Only a finding
        // that names a static limit is one; calling the rest a limit of
        // static analysis contradicted the fix site and related tests the
        // same hover lists (#17414, a Python weakly_exposed finding). A
        // finding that is not a candidate edit target (base-side or
        // unresolved source) keeps the limitation label: pointing it at
        // related tests would offer a repair route the other surfaces
        // withhold (#11821).
        state if super::diagnostics::is_static_limit_instruction(state, finding) => {
            "none — this is a limit of static analysis, so ripr offers no repair step"
        }
        FixInstructionState::StaticLimitation if finding.related_tests.is_empty() => {
            "none — ripr could not work out exactly which check is missing"
        }
        FixInstructionState::StaticLimitation => {
            "none — ripr could not work out exactly which check is missing; \
             compare the related tests below with the changed behavior"
        }
        FixInstructionState::Stale => "out of date — refresh the analysis before acting",
        FixInstructionState::InspectOnly => "nothing to fix — this is for information only",
        FixInstructionState::Unavailable => "none — ripr has no evidence to base a fix on",
    }
    .to_string()
}

fn push_diagnostic_witness(
    lines: &mut Vec<String>,
    witness: &DiagnosticWitness,
    role: super::diagnostics::FixSiteRole,
) {
    lines.push(String::new());
    lines.push("## Missing check details".to_string());
    lines.push(format!("- kind: {}", code_span(&witness.kind)));
    lines.push(format!(
        "- probe family: {}",
        code_span(&witness.probe_family)
    ));
    // #17414: producers can carry source indentation (a leading tab) into
    // these fields; an inline code span shows it as stray whitespace.
    let changed = witness.changed_expression.trim();
    lines.push(format!("- changed expression: {}", code_span(changed)));
    if let Some(before) = &witness.before {
        lines.push(format!("- before: {}", code_span(before.trim())));
    }
    if let Some(condition) = &witness.before_condition {
        lines.push(format!("- old condition: {}", code_span(condition.trim())));
    }
    if let Some(after) = &witness.after {
        // #17414: with no old side to compare against, an `after` that only
        // repeats the changed expression reads as a second, different fact.
        let has_old_side = witness.before.is_some() || witness.before_condition.is_some();
        if has_old_side || after.trim() != changed {
            lines.push(format!("- after: {}", code_span(after.trim())));
        }
    }
    if let Some(expected_sink) = &witness.expected_sink {
        lines.push(format!("- expected sink: {}", code_span(expected_sink)));
    }
    for missing in &witness.missing_discriminators {
        lines.push(format!(
            "- missing value or check: {} — {}",
            code_span(&missing.value),
            plain_observation_wording(&missing.reason)
        ));
    }
    if let Some(fix_site) = &witness.fix_site {
        lines.push(format!(
            "- {}: {} {}",
            role.hover_label(),
            code_span(&format!("{}:{}", fix_site.file, fix_site.line)),
            code_span(&fix_site.test_name)
        ));
        if let Some(oracle) = &fix_site.current_oracle {
            lines.push(format!(
                "- current oracle: {} ({}/{})",
                code_span(oracle),
                fix_site.oracle_kind,
                fix_site.oracle_strength
            ));
        }
        if let Some(location) = &fix_site.oracle_location {
            lines.push(format!(
                "- oracle source: {}",
                code_span(&format!("{}:{}", location.file, location.line))
            ));
        }
    }
    if let Some(assertion) = &witness.suggested_assertion {
        lines.push(format!("- suggested assertion: {}", code_span(assertion)));
        if let Some(note) = fill_in_note_line("  ", assertion) {
            lines.push(note);
        }
    }
    lines.push(format!(
        "- explain: {}",
        code_span(&witness.explain_command)
    ));
    if let Some(value) = witness.confidence.value {
        lines.push(format!(
            "- confidence: {value:.2} ({})",
            witness.confidence.basis
        ));
    } else {
        lines.push(format!(
            "- confidence: unavailable ({})",
            witness.confidence.basis
        ));
    }
    for limitation in &witness.limitations {
        lines.push(format!(
            "- limitation: {} — {}",
            code_span(&limitation.kind),
            limitation.detail
        ));
    }
}

fn push_preview_boundary(lines: &mut Vec<String>, finding: &Finding) {
    if finding.language_status.is_none() && finding.static_limit_kind.is_none() {
        return;
    }
    lines.push("## Preview Boundary".to_string());
    if let Some(language) = &finding.language {
        lines.push(format!("Language: {}", language.as_str()));
    }
    if let Some(status) = &finding.language_status {
        lines.push(format!("Status: {}", status.as_str()));
    }
    if finding.language_status.is_some() {
        lines.push("Evidence: syntax-first".to_string());
    }
    if let Some(static_limit_kind) = &finding.static_limit_kind {
        lines.push(format!(
            "Static limit: {} \u{2014} {}",
            static_limit_kind.as_str(),
            static_limit_kind.describe_for_family(&finding.probe.family)
        ));
    }
    if finding.language_status.is_some() {
        lines.push("Action: advisory only".to_string());
    }
    lines.push(String::new());
}

fn push_preview_actionability(lines: &mut Vec<String>, root: &Path, finding: &Finding) {
    let Some(actionability) = preview_actionability_for(finding) else {
        return;
    };
    lines.push("## Preview Actionability".to_string());
    // The hover is read by a person at the code. A preview finding with no
    // complete repair packet gets one line on why, not the packet contract's
    // state, category, route, field list and promotion criteria: those are
    // machine fields that diagnostic `data`, check JSON and the context packet
    // still carry in full. "Advisory only" is already in Preview Boundary
    // (#14353).
    if !actionability.repair_packet_ready {
        lines.push(format!(
            "Repair instructions for an AI agent: not ready \u{2014} {}",
            actionability.why_not_actionable
        ));
        lines.push(String::new());
        return;
    }
    lines.push(format!("State: {}", actionability.gap_state));
    lines.push(format!(
        "Category: {}",
        actionability.actionability_category
    ));
    lines.push("Repair instructions for an AI agent: ready".to_string());
    // RIPR-SPEC-0088 §PR8: relabel for the actionable case so the hover does
    // not show blocked-case "Why not actionable" / "Evidence needed" lines that
    // contradict the complete packet.
    lines.push(format!(
        "Why actionable: {}",
        actionability.why_not_actionable
    ));
    lines.push(format!("Repair action: {}", actionability.repair_route));
    push_missing_actionability_fields(lines, &actionability);
    lines.push("Authority: preview advisory only".to_string());
    lines.push(String::new());

    // §PR8 (RIPR-SPEC-0088): a ready packet adds a "Repair packet" section
    // with the full work-packet from the shared GapRecord projection.
    push_ts_repair_packet_section(lines, root, finding);
}

/// Push a `## Repair instructions (TypeScript preview, advisory)` hover section for
/// an actionable TypeScript finding (RIPR-SPEC-0088 §PR8).
fn push_ts_repair_packet_section(lines: &mut Vec<String>, root: &Path, finding: &Finding) {
    let Some(record) = typescript_gap_record_for(finding) else {
        return;
    };
    lines.push("## Repair instructions (TypeScript preview, advisory)".to_string());
    let (verify, receipt) = ts_repair_packet_commands(root, &record);
    if let Some(verify) = verify {
        lines.push(format!("Verify: {}", verify.hover_text()));
    }
    if let Some(receipt) = receipt {
        lines.push(format!("Receipt: {}", receipt.hover_text()));
    }
    if let Some(route) = &record.repair_route {
        let edit_surface = allowed_edit_surface_for_gap_route(route);
        if !edit_surface.is_empty() {
            lines.push(format!("Edit surface: {}", edit_surface.join(", ")));
        }
    }
    let must_not = gap_record_packet_do_not_do(&record);
    lines.push(format!("Must not change: {} item(s)", must_not.len()));
    if !record.canonical_gap_id.trim().is_empty() {
        lines.push(format!(
            "Canonical gap: {}",
            code_span(&record.canonical_gap_id)
        ));
    }
    lines.push("Authority: preview advisory only".to_string());
    lines.push(String::new());
}

/// The record's verify and receipt commands as the hover may show them
/// (#4001): safe payloads bound to `root`, or withheld. The receipt records
/// that the verify command ran, so it is withheld with it.
/// They follow the rule for the first-useful-action report's commands. A
/// command without `--root` is workspace-relative by producer contract and is
/// shown as recorded.
fn ts_repair_packet_commands(
    root: &Path,
    record: &GapRecord,
) -> (Option<FirstActionCommand>, Option<FirstActionCommand>) {
    let nested = record
        .verify_cwd
        .as_deref()
        .filter(|cwd| !cwd.trim().is_empty());
    let verify = record.verification_commands.first().map(|recorded| {
        match (FirstActionCommand::bind(root, recorded), nested) {
            // #18019: a nested package's command runs from its package
            // directory, named under the workspace root. A directory that
            // does not resolve inside the workspace withholds the command.
            (FirstActionCommand::Bound(command), Some(cwd)) => {
                crate::output::markdown::verify_command_clipboard_for_record(
                    root,
                    &serde_json::json!({ "verify_cwd": cwd }),
                    &command,
                )
                .map_or(FirstActionCommand::Withheld, FirstActionCommand::Bound)
            }
            (command, _) => command,
        }
    });
    let receipt = record
        .receipt_command
        .as_ref()
        .map(|recorded| match &verify {
            Some(FirstActionCommand::Withheld) => FirstActionCommand::Withheld,
            // The receipt carries the verify command as one quoted argument, so
            // the payload check would refuse a quote or a wrapper `&&` inside it.
            // It names no root. ripr's own rendering of a verify command that
            // just passed the check is shown as recorded; any other receipt is
            // checked itself.
            Some(FirstActionCommand::Bound(_))
                if *recorded == preview_receipt_write_command(record) =>
            {
                FirstActionCommand::Bound(recorded.clone())
            }
            _ => FirstActionCommand::bind(root, recorded),
        });
    (verify, receipt)
}

fn push_missing_actionability_fields(
    lines: &mut Vec<String>,
    actionability: &PreviewActionability,
) {
    if actionability.missing_actionability_fields.is_empty() {
        return;
    }
    lines.push(format!(
        "Missing fields: {}",
        actionability.missing_actionability_fields.join(", ")
    ));
}

/// #9929: the hover is prose for a person, so the producer's machine marker
/// `observation_unverified` is spelled in words here; the structured stage
/// summary (JSON, diagnostic `data`) keeps the machine value.
fn stage_line(name: &str, stage: &StageEvidence) -> String {
    format!(
        "* {name} {}: {}",
        stage.state.as_str(),
        plain_hover_summary(&plain_observation_wording(&stage.summary))
    )
}

/// Producer summaries that append the user's own source text (a sink
/// expression, test names, a matched literal) after the first `": "`. The tail
/// of these is never rewritten. A colon elsewhere separates a label from
/// producer prose (`Discriminator unconfirmed: ...`) and is rewritten.
const SOURCE_TEXT_AFTER_COLON_PREFIXES: &[&str] = &[
    "Changed behavior appears to influence ",
    "Complete propagation witness reaches ",
    "No complete owner-bound propagation witness found for ",
    "Propagation witness is incomplete for ",
    "Related tests appear to reach ",
    "No test is seen calling ",
    "Related tests exercise the wrapper seam's converted callee", // user-text-exempt: matches producer text
    "Detected test input literal matching changed boundary",
];

/// Producer phrases whose "discriminator" or "seam" the hover may rewrite
/// (#12284). A word is rewritten only inside one of these phrases, so an
/// unlisted producer that appends source text without backticks is left
/// verbatim instead of being rewritten: the failure is a producer word shown
/// as-is, never a name the user's code does not contain. Every phrase has a
/// space, so no single identifier, test name or path can match one. A new
/// producer phrase that reaches a fixture stage summary fails
/// `every_fixture_stage_summary_vocabulary_word_is_rewritten` until listed.
const PRODUCER_VOCABULARY_PHRASES: &[&str] = &[
    "Discriminator unconfirmed",   // user-text-exempt: matches producer text
    "no strong discriminator",     // user-text-exempt: matches producer text
    "No strong discriminator",     // user-text-exempt: matches producer text
    "error variant discriminator", // user-text-exempt: matches producer text
    "safe Python discriminator claim", // user-text-exempt: matches producer text
    "Missing discriminator",       // user-text-exempt: matches producer text
    "missing discriminator",       // user-text-exempt: matches producer text
    "missing discriminators",      // user-text-exempt: matches producer text
    "without a discriminator",     // user-text-exempt: matches producer text
    "No equality-boundary discriminator", // user-text-exempt: matches producer text
    "concrete discriminator",      // user-text-exempt: matches producer text
    "the changed discriminator",   // user-text-exempt: matches producer text
    "confirm the discriminator",   // user-text-exempt: matches producer text
    "ArrayBuffer discriminator",   // user-text-exempt: matches producer text
    "ArrayBuffer discriminators",  // user-text-exempt: matches producer text
    "SharedArrayBuffer discriminator", // user-text-exempt: matches producer text
    "copy discriminator",          // user-text-exempt: matches producer text
    "stable-byte discriminators",  // user-text-exempt: matches producer text
    "TypeScript discriminators",   // user-text-exempt: matches producer text
    "has discriminators",          // user-text-exempt: matches producer text
    "wrapper seam's",              // user-text-exempt: matches producer text
    "the configured Rust seam",    // user-text-exempt: matches producer text
    "to the Rust seam",            // user-text-exempt: matches producer text
];

/// The rewritten vocabulary: a phrase word in this set is the one the hover
/// says in plain words.
fn is_vocabulary_word(word: &str) -> bool {
    matches!(
        word,
        "discriminator" // user-text-exempt: names the producer word
            | "Discriminator" // user-text-exempt: names the producer word
            | "discriminators" // user-text-exempt: names the producer word
            | "Discriminators" // user-text-exempt: names the producer word
            | "seam" // user-text-exempt: names the producer word
            | "Seam" // user-text-exempt: names the producer word
            | "seams" // user-text-exempt: names the producer word
            | "Seams" // user-text-exempt: names the producer word
    )
}

/// A hyphen joins an id such as `seam-happy`, so it does not end a phrase.
fn is_phrase_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Byte offsets of the vocabulary words that sit inside a whole-word match of
/// a [`PRODUCER_VOCABULARY_PHRASES`] entry.
fn producer_vocabulary_word_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    for phrase in PRODUCER_VOCABULARY_PHRASES {
        for (at, _) in text.match_indices(phrase) {
            let before = text[..at].chars().next_back();
            let after = text[at + phrase.len()..].chars().next();
            if before.is_some_and(is_phrase_word_char) || after.is_some_and(is_phrase_word_char) {
                continue;
            }
            let mut offset = 0;
            for word in phrase.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if is_vocabulary_word(word) {
                    starts.push(at + offset);
                }
                offset += word.len() + 1;
            }
        }
    }
    starts
}

/// A producer summary may close with the rule it follows, such as
/// ` (RIPR-SPEC-0027).`. The number says nothing to a reader of the hover
/// (#20306); JSON and the CLI keep it.
fn without_spec_number(text: &str) -> &str {
    // user-text-exempt: the spec suffix this function strips; never shown
    const OPEN: &str = " (RIPR-SPEC-";
    let Some((head, tail)) = text.rsplit_once(OPEN) else {
        return text;
    };
    let number = tail.trim_end_matches('.').strip_suffix(')');
    if number.is_some_and(|number| number.chars().all(|c| c.is_ascii_digit())) {
        head
    } else {
        text
    }
}

/// Hover-only glossary pass over a producer stage summary (#12213). The
/// summary strings are shared with JSON, SARIF and the CLI Evidence line (which
/// the glossary exempts), so they are not rewritten at the source; the editor
/// hover shows "check" where the producer wrote "discriminator". Whole words
/// only, so identifiers like `missing_discriminators` are never touched, and
/// only inside a known producer phrase (#12284).
///
/// Backticked spans, bracketed literal lists and the source-text tail of the known producer forms
/// above are never rewritten: a hover must not tell someone to look for a name
/// their code does not contain. An unbalanced backtick means source text may
/// hold a lone backtick, so the summary is then left verbatim.
fn plain_hover_summary(text: &str) -> String {
    let text = without_spec_number(text);
    if text.matches('`').count() % 2 == 1 {
        return text.to_string();
    }
    let tail_start = if SOURCE_TEXT_AFTER_COLON_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        text.find(": ").map_or(text.len(), |at| at + 2)
    } else {
        text.len()
    };
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let mut in_code = false;
    let mut bracket_depth = 0usize;
    let phrase_words = producer_vocabulary_word_starts(text);
    let flush = |word: &mut String, out: &mut String, verbatim: bool| {
        match word.as_str() {
            _ if verbatim => out.push_str(word),
            "discriminator" => out.push_str("check"), // user-text-exempt: rewrites the producer word
            "Discriminator" => out.push_str("Check"), // user-text-exempt: rewrites the producer word
            "discriminators" => out.push_str("checks"), // user-text-exempt: rewrites the producer word
            "Discriminators" => out.push_str("Checks"), // user-text-exempt: rewrites the producer word
            "seam" => out.push_str("spot"), // user-text-exempt: rewrites the producer word
            "Seam" => out.push_str("Spot"), // user-text-exempt: rewrites the producer word
            "seams" => out.push_str("spots"), // user-text-exempt: rewrites the producer word
            "Seams" => out.push_str("Spots"), // user-text-exempt: rewrites the producer word
            _ => out.push_str(word),
        }
        word.clear();
    };
    for (at, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        // `word` ended just before `at`, so the tail test uses its start.
        let word_start = at - word.len();
        flush(
            &mut word,
            &mut out,
            in_code
                || bracket_depth > 0
                || word_start >= tail_start
                || !phrase_words.contains(&word_start),
        );
        match c {
            '`' => in_code = !in_code,
            // The producer lists literals as `[a, b]`; they are source text.
            '[' if !in_code => bracket_depth += 1,
            ']' if !in_code => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        out.push(c);
    }
    let word_start = text.len() - word.len();
    flush(
        &mut word,
        &mut out,
        in_code
            || bracket_depth > 0
            || word_start >= tail_start
            || !phrase_words.contains(&word_start),
    );
    out
}

/// The producer's `discriminate` stage grades the strongest related oracle.
/// For a finding that is not `exposed`, a `yes` there reads as "a
/// discriminator exists" and contradicts the code lens ("no static
/// discriminator"). Keep the oracle grade, but lead with the missing
/// discriminating input the producer named (or say the discriminator is not
/// established) so hover and lens agree.
fn discriminator_stage_line(finding: &Finding) -> String {
    let stage = &finding.ripr.reveal.discriminate;
    if finding.class == ExposureClass::Exposed || stage.state != StageState::Yes {
        return stage_line("discriminator", stage); // user-text-exempt: glossed stage label kept by design
    }
    let missing = finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| code_span(&fact.value))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        format!(
            "* missing check not established ({}); related oracle: {}",
            finding.class.as_str(),
            plain_hover_summary(&plain_observation_wording(&stage.summary))
        )
    } else {
        format!(
            "* missing check: {}; related oracle: {}",
            missing.join(", "),
            plain_hover_summary(&plain_observation_wording(&stage.summary))
        )
    }
}

fn number_or_string_label(value: &NumberOrString) -> String {
    match value {
        NumberOrString::Number(number) => number.to_string(),
        NumberOrString::String(text) => text.clone(),
    }
}

fn position_in_range(position: &Position, range: &Range) -> bool {
    position_is_after_or_equal(position, &range.start) && position_is_before(position, &range.end)
}

fn position_is_after_or_equal(position: &Position, start: &Position) -> bool {
    position.line > start.line
        || (position.line == start.line && position.character >= start.character)
}

fn position_is_before(position: &Position, end: &Position) -> bool {
    position.line < end.line || (position.line == end.line && position.character < end.character)
}

fn classified_seam_hover_markdown(
    entry: &ClassifiedSeam,
    snapshot: Option<&AnalysisSnapshot>,
) -> String {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let next_step = seam_next_step_for(entry);
    let mut lines = vec![
        "**ripr** changed behavior".to_string(),
        String::new(),
        code_span(seam.expression()),
        String::new(),
        "## How well tests check this".to_string(),
        super::diagnostics::seam_class_phrase(entry.class).to_string(),
        String::new(),
        "## Why this diagnostic?".to_string(),
        seam_class_reason(entry).to_string(),
    ];
    push_classification_explanation(&mut lines, entry, &next_step);
    lines.extend([
        String::new(),
        "## Evidence".to_string(),
        seam_stage_line("reach", &evidence.reach),
        seam_stage_line("activation", &evidence.activate),
        seam_stage_line("propagation", &evidence.propagate),
        seam_stage_line("observation", &evidence.observe),
        seam_stage_line("discrimination", &evidence.discriminate),
    ]);

    if !evidence.observed_values.is_empty() {
        lines.push(String::new());
        lines.push("## Observed values".to_string());
        for value in evidence.observed_values.iter().take(5) {
            lines.push(format!("- {}", code_span(&value.value)));
        }
    }

    if !evidence.missing_discriminators.is_empty() {
        lines.push(String::new());
        lines.push("## Missing value or check".to_string());
        for missing in &evidence.missing_discriminators {
            lines.push(format!(
                "- {} — {}",
                code_span(&missing.value),
                plain_observation_wording(&missing.reason)
            ));
        }
    }

    if !evidence.related_tests.is_empty() {
        lines.push(String::new());
        lines.push("## Related tests".to_string());
        for grip in evidence.related_tests.iter().take(5) {
            // Terse trailing tag — `oracle_kind/oracle_strength · reason/confidence`.
            // Density chosen for hover; full per-field detail belongs
            // in repo exposure JSON or the agent packet.
            lines.push(format!(
                "- {} {} — {} / {} · {} / {}",
                code_span(&format!("{}:{}", display_hover_path(&grip.file), grip.line)),
                code_span(&grip.test_name),
                grip.oracle_kind.as_str(),
                grip.oracle_strength.as_str(),
                grip.relation_reason.as_str(),
                grip.relation_confidence.as_str()
            ));
        }
    }

    if let Some(first_action) = snapshot
        .and_then(|snapshot| first_useful_action_for_seam(&snapshot.root, entry.seam.id().as_str()))
    {
        push_first_useful_action(&mut lines, &first_action);
    }

    // The compact RepairCard summary (#4668, RIPR-SPEC-0198): identity,
    // instruction state, next-action presence, and detail availability only.
    // The complete card with its stable detail references rides behind the
    // "Agent handoff: copy repair card" action; a failed assembly omits the
    // section instead of weakening the card.
    if let Some(snapshot) = snapshot
        && let Some(card) = super::repair_card::seam_repair_card(entry, snapshot)
    {
        lines.extend(super::repair_card::repair_card_hover_lines(&card));
    }

    push_test_shape(&mut lines, entry);
    push_drafted_value_note(&mut lines, entry);
    push_editor_commands(&mut lines, entry, snapshot);
    push_static_limits(&mut lines);

    lines.push(String::new());
    lines.push("## Next step".to_string());
    lines.push(next_step);

    lines.join("\n")
}

/// The selected new-test proposal for one seam, from the same producer route
/// readiness the repair card and agent packet read. Admission supplies the
/// governed inline module only when it holds the very proposal readiness
/// selected; nothing here selects or invents a target.
fn selected_new_test_proposal(
    entry: &ClassifiedSeam,
) -> Option<crate::analysis::new_test_target::SelectedProposal> {
    use crate::analysis::new_test_target::SelectedProposal;
    use crate::analysis::repair_route::{RepairTargetSelection, repair_packet_eligibility};
    // Same gate as the agent packet's recommended test: a proposal the route
    // would withhold (not repair-ready, or past the repair-packet flip) is
    // never named here either.
    let eligibility = repair_packet_eligibility(entry);
    if !eligibility.eligible() || !eligibility.readiness.is_repair_ready() {
        return None;
    }
    let RepairTargetSelection::Proposed(proposal) = &eligibility.readiness.target_selection else {
        return None;
    };
    let admission = entry.evidence.new_test_target.as_ref();
    if let Some(admission) = admission
        && admission.proposal.as_ref() == Some(proposal)
        && let Some(selected) = SelectedProposal::from_admission(admission)
    {
        return Some(selected);
    }
    Some(SelectedProposal::from_proposal(proposal))
}

/// #20774: a drafted assertion without a placeholder names the value the code
/// returns today. Printed right under the suggested test shape.
fn push_drafted_value_note(lines: &mut Vec<String>, entry: &ClassifiedSeam) {
    let outline = targeted_test_brief_outline_for_classified_seam(entry);
    if outline.assertion_drafted
        && !crate::output::placeholder_assertion::has_placeholders(&outline.assertion_shape)
    {
        lines.push(format!(
            "  ({})",
            crate::output::placeholder_assertion::DRAFTED_ASSERTION_NOTE
        ));
    }
}

fn push_test_shape(lines: &mut Vec<String>, entry: &ClassifiedSeam) {
    let outline = targeted_test_brief_outline_for_classified_seam(entry);
    let mut shape = Vec::new();
    // #13204: the selected new-test proposal reads from the one shared
    // projection the repair card, agent packet and MCP also consume, so the
    // hover never names a different target than they do.
    if let Some(selected) = selected_new_test_proposal(entry) {
        shape.push(format!("- proposed new test: {}", selected.statement()));
    }
    let applicable = !outline.is_not_applicable();
    if applicable {
        shape.push(format!("- file: {}", code_span(&outline.suggested_file)));
        shape.push(format!("- name: {}", code_span(&outline.suggested_name)));
        if let Some(candidate) = &outline.candidate_value {
            shape.push(format!("- candidate value: {}", code_span(candidate)));
        }
        shape.push(format!("- assertion shape: {}", outline.assertion_shape));
        if let Some(note) = fill_in_note_line("  ", &outline.assertion_shape) {
            shape.push(note);
        }
    }
    // #9244 item 3: do not print a second "assertion template" line. That
    // label reads as unfilled template text; the outline already carries the
    // shape, and a distinct suggested assertion is still a shape, not a
    // paste-ready template.
    if let Some(assertion) = suggested_assertion_for_classified_seam(entry)
        && !(applicable && assertion == outline.assertion_shape)
    {
        shape.push(format!("- assertion shape: {}", code_span(&assertion)));
        if let Some(note) = fill_in_note_line("  ", &assertion) {
            shape.push(note);
        }
    }
    // With nothing to suggest, the next step already says why.
    if !shape.is_empty() {
        lines.push(String::new());
        lines.push("## Suggested test shape".to_string());
        lines.extend(shape);
    }
}

fn push_first_useful_action(lines: &mut Vec<String>, first_action: &FirstUsefulActionHover) {
    lines.push(String::new());
    lines.push("## First useful action".to_string());
    lines.push(format!("- status: {}", code_span(&first_action.status)));
    lines.push(format!(
        "- action: {}",
        code_span(&first_action.action_kind)
    ));
    // The title is free text from a report file in the analyzed repository.
    // It stays prose, but link, image and emphasis markers render literally
    // (#17514).
    lines.push(format!(
        "- title: {}",
        inline_prose_literal(&first_action.title)
    ));
    if let Some(location) = &first_action.selected_location {
        lines.push(format!("- location: {}", code_span(location)));
    }
    if let Some(missing) = &first_action.missing_discriminator {
        lines.push(format!("- missing value or check: {}", code_span(missing)));
    }
    if let Some(target) = &first_action.target {
        lines.push(format!("- target: {}", code_span(target)));
    }
    if let Some(related_test) = &first_action.related_test {
        lines.push(format!("- related test: {}", code_span(related_test)));
    }
    if let Some(verify) = &first_action.verify_command {
        lines.push(format!("- verify: {}", verify.hover_text()));
    }
    if let Some(receipt) = &first_action.receipt_command {
        lines.push(format!("- receipt: {}", receipt.hover_text()));
    }
}

fn push_editor_commands(
    lines: &mut Vec<String>,
    entry: &ClassifiedSeam,
    snapshot: Option<&AnalysisSnapshot>,
) {
    let seam_id = entry.seam.id().as_str();
    lines.push(String::new());
    lines.push("## Handoff, verify, and receipt commands".to_string());
    // #4001/#3999: the commands bind the snapshot's selected workspace root.
    // Without a snapshot there is no selected root, and the language-server
    // process working directory is never a substitute, so no command is
    // offered.
    let Some(snapshot) = snapshot else {
        lines.push(
            "- unavailable: no analysis snapshot selects a workspace root; refresh analysis first"
                .to_string(),
        );
        return;
    };
    let root = loop_commands::bound_root(&snapshot.root.to_string_lossy());
    // Only a seam `agent repair` would accept (the fail-closed repair-packet
    // flip, RIPR-SPEC-0087 §8, plus a test-surface target) names the repair
    // start; any other seam's hover stays as it was (#3906).
    if let Some(repair) = super::actions::seam_repair_start_command(entry, snapshot, &root) {
        // #13636: the start refuses a dirty production premise; name the
        // commit step first, as the inert "Start repair" action does.
        match super::actions::seam_start_step(&snapshot.root, &root, entry) {
            super::actions::SeamStartStep::Commit(commit) => {
                lines.push(format!(
                    "- commit first (the repair start refuses to begin while source files are uncommitted): {}",
                    code_span(&commit)
                ));
                lines.push(format!("- then repair: {}", code_span(&repair)));
            }
            // #16518: no path commit records the dirty files as they are.
            super::actions::SeamStartStep::UnsafeCommit(unsafe_commit) => lines.push(format!(
                "- repair: no start offered while no commit ripr can print records your files as they are: {}; inspect them with {}",
                unsafe_commit.reasons,
                code_span(&unsafe_commit.inspect)
            )),
            // #16381: a dirty file whose name breaks a line can be named in
            // no printed commit, and the start refuses until it is committed.
            super::actions::SeamStartStep::Withheld => lines.push(
                "- repair: no start offered while a dirty file whose name holds a line break is uncommitted"
                    .to_string(),
            ),
            super::actions::SeamStartStep::Unreadable => lines.push(
                "- repair: could not validate the prerequisites for the repair start".to_string(),
            ),
            super::actions::SeamStartStep::Runnable => {
                lines.push(format!("- repair (start here): {}", code_span(&repair)));
            }
        }
    }
    let commands = loop_commands::editor_agent_commands(&root, seam_id, snapshot.mode.as_str());
    lines.push(format!("- packet: {}", code_span(&commands.packet)));
    // Gate the brief handoff rather than reroute or annotate it: `ripr
    // agent brief --seam-id` already refuses static-limitation classes
    // (opaque and `*_unknown`) with an empty brief and a named omission
    // warning (#6775, #7126). Offering the command would advertise a
    // handoff the brief itself will not populate. The packet line stays:
    // packets still render `inspect_static_limitation` for those seams.
    if !entry.class.is_static_limitation() {
        lines.push(format!("- brief: {}", code_span(&commands.brief)));
    }
    lines.push(format!(
        "- before snapshot (run before adding the test): {}",
        code_span(&commands.before_snapshot)
    ));
    lines.push(format!(
        "- after snapshot: {}",
        code_span(&commands.after_snapshot)
    ));
    lines.push(format!("- verify: {}", code_span(&commands.verify)));
    lines.push(format!("- receipt: {}", code_span(&commands.receipt)));
}

fn push_static_limits(lines: &mut Vec<String>) {
    lines.push(String::new());
    lines.push("## Limits".to_string());
    lines.push(
        "- Static evidence only; this hover does not run mutation testing or prove runtime adequacy."
            .to_string(),
    );
    lines.push(
        "- Suggested assertions are work-order guidance, not generated tests or source edits."
            .to_string(),
    );
}

fn display_hover_path(path: &std::path::Path) -> String {
    // Display-only (not an identity key): lossy, `\` rewritten only on Windows.
    crate::output::path::path_display_lossy(path)
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct FirstUsefulActionHover {
    status: String,
    action_kind: String,
    title: String,
    selected_location: Option<String>,
    missing_discriminator: Option<String>,
    target: Option<String>,
    related_test: Option<String>,
    verify_command: Option<FirstActionCommand>,
    receipt_command: Option<FirstActionCommand>,
}

/// A command the first-useful-action report recorded, as the hover may show
/// it (#4001). The report is a repository file and records portable
/// `--root .` commands; a command copied from the editor runs wherever it is
/// pasted, so it is shown only once it names the selected workspace root.
#[derive(Debug, Clone, Eq, PartialEq)]
enum FirstActionCommand {
    /// Safe payload, bound to the selected workspace root.
    Bound(String),
    /// Recorded, but not a safe payload or not bindable to this root.
    Withheld,
}

impl FirstActionCommand {
    fn bind(root: &Path, recorded: &str) -> Self {
        super::gap_artifacts::command_payload_is_safe(root, recorded)
            .then(|| super::gap_artifacts::bind_portable_command(root, recorded))
            .flatten()
            .map_or(Self::Withheld, Self::Bound)
    }

    fn hover_text(&self) -> String {
        match self {
            Self::Bound(command) => code_span(command),
            Self::Withheld => {
                "not shown: the recorded command cannot be bound to this workspace root".to_string()
            }
        }
    }
}

fn first_useful_action_for_seam(root: &Path, seam_id: &str) -> Option<FirstUsefulActionHover> {
    let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    // A missing or unusable (oversize/unreadable) report degrades the same
    // way the previous `read_to_string(...).ok()?` did: no hover section.
    let raw = match read_artifact_capped(&report_path) {
        CappedArtifactRead::Contents(contents) => contents,
        _ => return None,
    };
    let report = serde_json::from_str::<Value>(&raw).ok()?;
    let object = report.as_object()?;
    if string_value(object.get("schema_version")?)? != "0.1" {
        return None;
    }
    if string_value(object.get("kind")?)? != "first_useful_action" {
        return None;
    }
    if !root_matches_report(root, object.get("root").and_then(string_value)) {
        return None;
    }
    let status = bounded_string(object.get("status"), FIRST_USEFUL_ACTION_STATUSES)?;
    let action_kind = bounded_string(object.get("action_kind"), FIRST_USEFUL_ACTION_ACTIONS)?;
    let title = string_value(object.get("title")?)?.to_string();
    bounded_string(object.get("audience"), FIRST_USEFUL_ACTION_AUDIENCES)?;
    let selected = object.get("selected")?.as_object()?;
    if string_value(selected.get("seam_id")?)? != seam_id {
        return None;
    }
    let target = object.get("target").and_then(Value::as_object);
    let commands = object.get("commands").and_then(Value::as_object);
    Some(FirstUsefulActionHover {
        status: status.to_string(),
        action_kind: action_kind.to_string(),
        title,
        selected_location: selected_location(selected),
        missing_discriminator: selected
            .get("missing_discriminator")
            .and_then(string_value)
            .map(ToOwned::to_owned),
        target: target
            .and_then(|target| target.get("file"))
            .and_then(string_value)
            .map(ToOwned::to_owned),
        related_test: target
            .and_then(|target| target.get("related_test"))
            .and_then(string_value)
            .map(ToOwned::to_owned),
        verify_command: commands
            .and_then(|commands| commands.get("verify"))
            .and_then(string_value)
            .map(|recorded| FirstActionCommand::bind(root, recorded)),
        receipt_command: commands
            .and_then(|commands| commands.get("receipt"))
            .and_then(string_value)
            .map(|recorded| FirstActionCommand::bind(root, recorded)),
    })
}

const FIRST_USEFUL_ACTION_STATUSES: &[&str] = &[
    "actionable",
    "stale",
    "missing_required_artifact",
    "baseline_only",
    "acknowledged",
    "waived",
    "suppressed",
    "no_actionable_seam",
    "already_improved",
    "unchanged_after_attempt",
];

const FIRST_USEFUL_ACTION_ACTIONS: &[&str] = &[
    "write_focused_test",
    "refresh_evidence",
    "generate_missing_artifact",
    "acknowledge_baseline",
    "inspect_proof_report",
    "revise_focused_test",
    "no_action",
];

const FIRST_USEFUL_ACTION_AUDIENCES: &[&str] = &["developer", "reviewer", "agent"];

fn bounded_string<'a>(value: Option<&'a Value>, allowed: &[&str]) -> Option<&'a str> {
    let text = value.and_then(string_value)?;
    allowed.contains(&text).then_some(text)
}

fn string_value(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

fn selected_location(selected: &serde_json::Map<String, Value>) -> Option<String> {
    let path = selected.get("path").and_then(string_value)?;
    let line = selected.get("line").and_then(Value::as_u64);
    Some(match line {
        Some(line) => format!("{path}:{line}"),
        None => path.to_string(),
    })
}

fn root_matches_report(root: &Path, report_root: Option<&str>) -> bool {
    let Some(report_root) = report_root else {
        return false;
    };
    if report_root == "." {
        return true;
    }
    let resolved = {
        let candidate = Path::new(report_root);
        if candidate.is_absolute() {
            normalize_path(candidate)
        } else {
            normalize_path(&root.join(candidate))
        }
    };
    resolved == normalize_path(root)
}

fn normalize_path(path: &Path) -> String {
    crate::output::path::path_identity_key(path)
}

fn seam_stage_line(name: &str, stage: &StageEvidence) -> String {
    stage_line(name, stage)
}

fn push_classification_explanation(
    lines: &mut Vec<String>,
    entry: &ClassifiedSeam,
    next_step: &str,
) {
    let evidence = &entry.evidence;
    let stages = [
        ("reach", &evidence.reach),
        ("activation", &evidence.activate),
        ("propagation", &evidence.propagate),
        ("observation", &evidence.observe),
        ("discrimination", &evidence.discriminate),
    ];

    lines.push(String::new());
    lines.push("Strong evidence:".to_string());
    let mut has_strong_evidence = false;
    for (name, stage) in stages {
        if stage.state == StageState::Yes {
            has_strong_evidence = true;
            lines.push(format!(
                "- {name} yes: {}",
                plain_observation_wording(&stage.summary)
            ));
        }
    }
    if !has_strong_evidence {
        lines.push("- no yes-stage evidence recorded in the current snapshot".to_string());
    }

    lines.push(String::new());
    lines.push("Weak / missing evidence:".to_string());
    let mut has_gap_evidence = false;
    for (name, stage) in stages {
        if stage.state != StageState::Yes {
            has_gap_evidence = true;
            lines.push(format!(
                "- {name} {}: {}",
                stage.state.as_str(),
                plain_observation_wording(&stage.summary)
            ));
        }
    }
    for missing in &evidence.missing_discriminators {
        has_gap_evidence = true;
        lines.push(format!(
            "- missing value or check {}: {}",
            code_span(&missing.value),
            plain_observation_wording(&missing.reason)
        ));
    }
    if !has_gap_evidence {
        lines.push("- no weak or missing stage evidence recorded".to_string());
    }

    lines.push(String::new());
    lines.push(format!("Recommended next move: {next_step}"));
}

fn seam_class_reason(entry: &ClassifiedSeam) -> &'static str {
    use crate::analysis::seams::SeamGripClass;
    match entry.class {
        SeamGripClass::StronglyGripped => {
            "every step from the changed code to a test check is established and no missing value or check is recorded."
        }
        SeamGripClass::WeaklyGripped => {
            "the tests found check this loosely, or a specific value or check is missing."
        }
        SeamGripClass::Ungripped => "no test path to this code was detected.",
        SeamGripClass::ReachableUnrevealed => {
            "tests appear to reach this code, but no check that would notice a change was found."
        }
        SeamGripClass::ActivationUnknown => {
            "ripr cannot tell whether a test runs this with a changed value."
        }
        SeamGripClass::PropagationUnknown => {
            "ripr cannot tell whether a change here reaches anything a test checks."
        }
        SeamGripClass::ObservationUnknown => {
            "ripr cannot tell whether a test observes the changed result."
        }
        SeamGripClass::DiscriminationUnknown => {
            "ripr cannot tell whether the test's check would notice the change."
        }
        SeamGripClass::Opaque => "ripr's static reading hit a limit it could not see past.",
        SeamGripClass::Intentional => "declared test intent marks this as intentionally light.",
        SeamGripClass::Suppressed => "a suppression marks this as intentionally hidden.",
    }
}

/// Best-effort plain-language next-step prompt derived from the seam
/// kind and class. Mirrors the shape of `agent_seam_packets`'
/// `missing_oracle_shape` so hover and packets stay in sync.
fn seam_next_step_for(entry: &ClassifiedSeam) -> String {
    use crate::analysis::seams::SeamKind;
    if entry.class.is_static_limitation() {
        return "Inspect the static limitation: helper, macro, or fixture that hides evidence."
            .to_string();
    }
    match entry.seam.kind() {
        SeamKind::PredicateBoundary => {
            "Add an exact-value assertion for the equality boundary.".to_string()
        }
        SeamKind::ErrorVariant => {
            "Assert the exact error variant via `matches!` or `assert_matches!`.".to_string()
        }
        SeamKind::ReturnValue => "Add an exact-value assertion on the returned value.".to_string(),
        // #11398: a field write in a method changes the value the method
        // was called on; there is no returned struct to compare.
        SeamKind::FieldConstruction if crate::analysis::is_field_write_seam(&entry.seam) => {
            use crate::analysis::FieldWriteRead;
            match crate::analysis::field_write_read(&entry.seam) {
                Some(FieldWriteRead::CallResult) => "Call the method, then assert the exact value of the changed field on the value the call returns (a by-value method writes a moved copy).".to_string(),
                Some(FieldWriteRead::Unspecified) => "Call the method, then assert the exact value of the changed field.".to_string(),
                _ => "Call the method, then assert the exact value of the changed field on the value it was called on.".to_string(),
            }
        }
        SeamKind::FieldConstruction => {
            "Assert on the specific field or use whole-object equality.".to_string()
        }
        SeamKind::SideEffect => {
            if crate::analysis::repair_route::seam_needs_collection_contents_guidance(
                &entry.seam,
                &entry.evidence,
            ) {
                crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_NEXT_STEP.to_string()
            } else {
                "Add a mock expectation, event observer, or persistence assertion.".to_string()
            }
        }
        SeamKind::MatchArm => {
            "Drive an input that selects this arm and assert the result.".to_string()
        }
        SeamKind::CallPresence => {
            "Add a mock or spy assertion that the expected call happens.".to_string()
        }
    }
}

#[cfg(test)]
mod seam_hover_tests;

/// Upper bound on one hover response's serialized JSON. Hover evidence
/// (classified seam repairs, diagnostic data) enters the same transport as
/// diagnostics but is not part of the diagnostic budget, so it needs its own
/// bound: a single pathological repair card or diagnostic payload must not
/// produce an unbounded `textDocument/hover` result.
pub(super) const MAX_HOVER_SERIALIZED_BYTES: usize = 16 * 1024;

const HOVER_TRUNCATION_DISCLOSURE: &str = "\n\n_ripr: hover detail was truncated at the LSP hover byte bound. Use `ripr explain` or the gap detail command for the complete evidence._";

fn serialized_hover_bytes(hover: &Hover) -> usize {
    serde_json::to_vec(hover).map_or(usize::MAX, |bytes| bytes.len())
}

/// Bound one hover response to `max_bytes` of serialized JSON, disclosing the
/// truncation instead of silently shortening evidence. Content under the bound
/// is returned byte-identical.
pub(super) fn bound_hover_response(hover: Hover, max_bytes: usize) -> Hover {
    if serialized_hover_bytes(&hover) <= max_bytes {
        return hover;
    }
    let HoverContents::Markup(markup) = &hover.contents else {
        return minimal_hover_response(hover.range, max_bytes);
    };
    let overhead = serialized_hover_bytes(&Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: markup.kind.clone(),
            value: String::new(),
        }),
        range: hover.range,
    });
    // The disclosure itself must fit, or nothing useful can be served.
    if overhead.saturating_add(HOVER_TRUNCATION_DISCLOSURE.len()) >= max_bytes {
        return minimal_hover_response(hover.range, max_bytes);
    }
    let mut limit = markup.value.len().min(max_bytes);
    for _ in 0..8 {
        let mut value = String::with_capacity(limit);
        for (index, character) in markup.value.char_indices() {
            if index >= limit {
                break;
            }
            value.push(character);
        }
        value.push_str(HOVER_TRUNCATION_DISCLOSURE);
        let candidate = Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: markup.kind.clone(),
                value,
            }),
            range: hover.range,
        };
        let bytes = serialized_hover_bytes(&candidate);
        if bytes <= max_bytes {
            return candidate;
        }
        // Serialization escaping can make the payload longer than the raw
        // text. Shrink by the measured excess rather than one character so a
        // large payload converges in a few iterations, not thousands.
        let excess = bytes - max_bytes;
        if limit <= excess {
            return minimal_hover_response(hover.range, max_bytes);
        }
        limit -= excess.max(1);
    }
    minimal_hover_response(hover.range, max_bytes)
}

/// The smallest honest hover: the truncation marker when it fits, otherwise
/// an empty Markdown body. A configured bound below the minimal Hover JSON
/// envelope cannot be represented as a Hover at all; the production constant
/// is many times that floor.
fn minimal_hover_response(range: Option<Range>, max_bytes: usize) -> Hover {
    let marker = Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: "_ripr: hover detail omitted — it exceeds the LSP hover byte bound._"
                .to_string(),
        }),
        range,
    };
    if serialized_hover_bytes(&marker) <= max_bytes {
        return marker;
    }
    let empty = Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: String::new(),
        }),
        range,
    };
    if serialized_hover_bytes(&empty) <= max_bytes {
        return empty;
    }
    // The range is the last optional member a Hover can drop. A bound below
    // the empty-body envelope itself cannot be represented as a Hover; the
    // production constant is far above that floor.
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: String::new(),
        }),
        range: None,
    }
}

#[cfg(test)]
mod hover_byte_bound_tests;

#[cfg(all(test, not(windows)))]
mod root_identity_tests;

#[cfg(test)]
mod unanalyzed_file_cause_tests;

/// #11821: the top limitation of one finding reads the same on every surface
/// the shared owner feeds — MCP `ripr_get_top_limitation`, the LSP hover and
/// the CLI explanation — and none renders a stronger claim than the MCP result.
#[cfg(test)]
mod top_limitation_parity_tests;

#[cfg(test)]
mod plain_hover_summary_tests;

#[cfg(test)]
mod witness_change_lines_tests;

#[cfg(test)]
mod typescript_repair_hover_tests;

#[cfg(test)]
mod related_test_row_tests;
