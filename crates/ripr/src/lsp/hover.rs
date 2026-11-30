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
use crate::output::human::{plain_observation_wording, plain_stop_condition};
use crate::output::placeholder_assertion::fill_in_note_line;
use crate::output::preview_actionability::{PreviewActionability, preview_actionability_for};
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
            "this file is not on disk, so ripr has no saved content to analyze; save it, then refresh (`ripr.refresh`)."
        }
        UnanalyzedFileCause::AttemptInProgress => {
            "an analysis attempt is already queued or running; whether it covers this file is not yet known."
        }
        UnanalyzedFileCause::SnapshotDidNotRecordFile => {
            "the latest committed analysis did not record this file's saved content; refresh (`ripr.refresh`) to ask again. ripr does not know why it was not recorded."
        }
        UnanalyzedFileCause::LatestAttemptFailed => {
            "the latest analysis attempt failed and no analysis has committed; resolve the reported failure, then refresh (`ripr.refresh`)."
        }
        UnanalyzedFileCause::NoCommittedAnalysis => {
            "no analysis has committed for this workspace, so ripr has not analyzed this file's saved content; refresh (`ripr.refresh`)."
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
                |base| format!("the base ref `{base}`"),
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
            kind,
            requested_base,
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
            "ripr estimates static RIPR exposure for changed {language_text} behavior, but has not analyzed this workspace yet. Run the `ripr.refresh` editor command (or `ripr check --format json`) to obtain findings."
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
        range: Some(hover_range(diagnostic.range)),
    }
}

#[cfg(test)]
pub(super) fn finding_hover_response(finding: &Finding, diagnostic: &Diagnostic) -> Hover {
    finding_hover_response_among(finding, diagnostic, &[])
}

/// Hover for a finding whose diagnostic shares the cursor position with
/// other finding diagnostics (#15335). Every line of one removed run is
/// projected onto the same current-file position, so the hover of the first
/// finding would otherwise hide the rest: the other removed code is listed
/// under it with its old-file line.
pub(super) fn finding_hover_response_among(
    finding: &Finding,
    diagnostic: &Diagnostic,
    others: &[&Finding],
) -> Hover {
    let mut value = finding_hover_markdown(diagnostic, finding);
    if let Some(note) = other_removed_code_note(others) {
        value.push_str("\n\n");
        value.push_str(&note);
    }
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(hover_range(diagnostic.range)),
    }
}

/// The removed findings among `others` that name an old-file line, as a
/// bounded list. `None` when there are none, so an ordinary hover is unchanged.
fn other_removed_code_note(others: &[&Finding]) -> Option<String> {
    let removed: Vec<(usize, &Finding)> = others
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .filter_map(|finding| finding.base_line.map(|line| (line, *finding)))
        .collect();
    if removed.is_empty() {
        return None;
    }
    let mut lines = vec!["## Other removed code at this position".to_string()];
    for (line, finding) in removed.iter().take(MAX_LINE_HOVER_FINDINGS) {
        lines.push(format!(
            "- old line {line}: `{}` (`{}`, finding `{}`)",
            finding.probe.expression,
            finding.class.as_str(),
            finding.id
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
            "### `{}` {} `{}`",
            finding.class.as_str(),
            finding.probe.family.as_str(),
            // #14420: a head-only arm names its result (`Size::Medium => 450`).
            crate::output::flow_sink_line::with_arm_result(finding, &finding.probe.expression)
        ));
        lines.push(format!("Finding: `{}`", finding.id));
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
        range: Some(hover_range(diagnostic.range)),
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
            "Resolve any reported analysis failure, then run `ripr.refresh` to obtain current saved-workspace evidence."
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
        .filter(|diagnostic| position_in_range(position, &diagnostic.range));
    let first = covering.next()?;
    if !is_line_level_range(&first.range) {
        return Some(first);
    }
    covering
        .find(|diagnostic| !is_line_level_range(&diagnostic.range))
        .or(Some(first))
}

/// A line-level range carries no column evidence: it is either zero-width
/// (a coarse origin published verbatim) or the projected full-line span
/// that coarse origins, seams and gaps use (`line_span_range`). Hover must
/// not let one shadow a column-precise diagnostic the cursor is on.
pub(super) fn is_line_level_range(range: &Range) -> bool {
    range.start == range.end || *range == line_span_range(range.start.line)
}

/// The range a hover highlights. A zero-width diagnostic is hoverable across
/// its whole line, so its hover highlights that line rather than an empty
/// span the cursor is never inside.
fn hover_range(range: Range) -> Range {
    if range.start == range.end {
        line_span_range(range.start.line)
    } else {
        range
    }
}

/// True if `diagnostic`'s range covers `position`. Useful for callers
/// that need to scan all overlapping diagnostics (e.g., backend hover
/// preferring seam-bearing diagnostics over finding-bearing ones).
pub(super) fn diagnostic_covers_position(diagnostic: &Diagnostic, position: &Position) -> bool {
    position_in_range(position, &diagnostic.range)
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
        format!("**ripr** `{classification}`")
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
        diagnostic.message.clone(),
    ];
    if let Some(data) = &diagnostic.data {
        if let Some(finding_id) = data.get("finding_id").and_then(|value| value.as_str()) {
            lines.push(String::new());
            lines.push(format!("Finding: `{finding_id}`"));
        }
        if let Some(probe_id) = data.get("probe_id").and_then(|value| value.as_str()) {
            lines.push(format!("Probe: `{probe_id}`"));
        }
        if let Some(gap_id) = data
            .get("canonical_gap_id")
            .and_then(|value| value.as_str())
        {
            lines.push(format!("Canonical gap: `{gap_id}`"));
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
        lines.push(format!("- target: `{target}`"));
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
    let receipt = value_at(data, &["receipt"]);
    if verify_commands.is_empty()
        && regeneration_commands.is_empty()
        && regeneration_specs.is_empty()
        && receipt.is_none()
    {
        return;
    }

    lines.push(String::new());
    lines.push("## Verify and receipt".to_string());
    for command in verify_commands {
        lines.push(format!("- verify: `{command}`"));
    }
    for spec in &regeneration_specs {
        let Some(mode) = spec.get("execution_mode").and_then(string_value) else {
            continue;
        };
        let Some(display) = spec.get("human_display").and_then(string_value) else {
            continue;
        };
        lines.push(format!("- regenerate ({mode}): `{display}`"));
    }
    for command in regeneration_commands {
        lines.push(format!("- regenerate: `{command}`"));
    }
    if let Some(path) = receipt
        .and_then(|receipt| value_at(receipt, &["path"]))
        .and_then(string_value)
    {
        lines.push(format!("- receipt artifact: `{path}`"));
    }
    if let Some(movement) = receipt
        .and_then(|receipt| value_at(receipt, &["movement"]))
        .and_then(string_value)
    {
        lines.push(format!("- receipt movement: `{movement}`"));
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
        lines.push(format!("- {label}: `{text}`"));
    }
}

/// Like `push_optional_data_line`, but a CamelCase machine name is spoken as
/// words (`AddBoundaryAssertion` -> `Add boundary assertion`); the raw name
/// stays in the diagnostic `data` (#10695).
fn push_optional_spoken_line(lines: &mut Vec<String>, label: &str, value: &Value, path: &[&str]) {
    if let Some(text) = value_at(value, path).and_then(string_value) {
        lines.push(format!(
            "- {label}: `{}`",
            super::diagnostics::camel_case_words(text)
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

fn finding_hover_markdown(diagnostic: &Diagnostic, finding: &Finding) -> String {
    let classification = diagnostic
        .code
        .as_ref()
        .map(number_or_string_label)
        .unwrap_or_else(|| "static exposure".to_string());
    let mut lines = vec![hover_header(&classification), String::new()];
    push_preview_boundary(&mut lines, finding);
    push_preview_actionability(&mut lines, finding);
    if let Some(disclosure) = finding.source_currentness_disclosure() {
        lines.push(format!("**Source:** {disclosure}"));
        lines.push(String::new());
    }
    lines.extend([
        diagnostic.message.clone(),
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
        lines.push(format!("ID: `{}`", gap.id));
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
        push_diagnostic_witness(&mut lines, &witness);
        let summary = crate::domain::FixInstructionSummary::from_witness(&witness);
        // A blank line ends the witness list; without it Markdown folds this
        // line into the last bullet (#14464).
        lines.push(String::new());
        lines.push(format!(
            "**Fix instruction:** {}",
            fix_instruction_label(&summary)
        ));
    }

    if !finding.related_tests.is_empty() {
        lines.push(String::new());
        lines.push("## Related Tests".to_string());
        for test in &finding.related_tests {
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
                    " {label}: {why}; checked `{}`",
                    crate::output::related_test_miss::checked_assertion_text(oracle)
                ),
                (Some(why), None) => format!(" {label}: {why}"),
                (why, Some(oracle)) => {
                    let mut text = format!(
                        " \u{2014} {}: {}",
                        crate::output::related_test_miss::oracle_projection(
                            &test.oracle_strength,
                            &test.oracle_kind,
                            true,
                        ),
                        oracle
                    );
                    if let Some(why) = why {
                        text.truncate(text.trim_end_matches(';').len());
                        text.push_str(&format!("; {label}: {why}"));
                    }
                    text
                }
                (None, None) => String::new(),
            };
            lines.push(format!(
                "- `{}:{}` `{}`{}",
                test.file.display(),
                test.line,
                test.name,
                oracle_text
            ));
        }
    }

    if !finding.missing.is_empty() {
        lines.push(String::new());
        lines.push("## Weakness".to_string());
        for item in &finding.missing {
            lines.push(format!("- {}", plain_observation_wording(item)));
        }
    }

    lines.join("\n")
}

fn fix_instruction_label(summary: &crate::domain::FixInstructionSummary) -> String {
    use crate::domain::FixInstructionState;
    match summary.state {
        FixInstructionState::FixSiteReady => {
            "fix site ready — navigate to the test and inspect the oracle"
        }
        FixInstructionState::StaticLimitation => {
            "static limitation — no bounded repair instruction available"
        }
        FixInstructionState::Stale => "stale — refresh analysis before acting",
        FixInstructionState::InspectOnly => "inspect only — informational, nothing to fix",
        FixInstructionState::Unavailable => "unavailable — no producer-owned witness",
    }
    .to_string()
}

fn push_diagnostic_witness(lines: &mut Vec<String>, witness: &DiagnosticWitness) {
    lines.push(String::new());
    lines.push("## Missing check details".to_string());
    lines.push(format!("- kind: `{}`", witness.kind));
    lines.push(format!("- probe family: `{}`", witness.probe_family));
    lines.push(format!(
        "- changed expression: `{}`",
        witness.changed_expression
    ));
    if let Some(before) = &witness.before {
        lines.push(format!("- before: `{before}`"));
    }
    if let Some(condition) = &witness.before_condition {
        lines.push(format!("- old condition: `{condition}`"));
    }
    if let Some(after) = &witness.after {
        lines.push(format!("- after: `{after}`"));
    }
    if let Some(expected_sink) = &witness.expected_sink {
        lines.push(format!("- expected sink: `{expected_sink}`"));
    }
    for missing in &witness.missing_discriminators {
        lines.push(format!(
            "- missing value or check: `{}` — {}",
            missing.value,
            plain_observation_wording(&missing.reason)
        ));
    }
    if let Some(fix_site) = &witness.fix_site {
        lines.push(format!(
            "- fix site: `{}:{}` `{}`",
            fix_site.file, fix_site.line, fix_site.test_name
        ));
        if let Some(oracle) = &fix_site.current_oracle {
            lines.push(format!(
                "- current oracle: `{oracle}` ({}/{})",
                fix_site.oracle_kind, fix_site.oracle_strength
            ));
        }
        if let Some(location) = &fix_site.oracle_location {
            lines.push(format!(
                "- oracle source: `{}:{}`",
                location.file, location.line
            ));
        }
    }
    if let Some(assertion) = &witness.suggested_assertion {
        lines.push(format!("- suggested assertion: `{assertion}`"));
        if let Some(note) = fill_in_note_line("  ", assertion) {
            lines.push(note);
        }
    }
    lines.push(format!("- explain: `{}`", witness.explain_command));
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
            "- limitation: `{}` — {}",
            limitation.kind, limitation.detail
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

fn push_preview_actionability(lines: &mut Vec<String>, finding: &Finding) {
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
    push_ts_repair_packet_section(lines, finding);
}

/// Push a `## Repair instructions (TypeScript preview, advisory)` hover section for
/// an actionable TypeScript finding (RIPR-SPEC-0088 §PR8).
fn push_ts_repair_packet_section(lines: &mut Vec<String>, finding: &Finding) {
    let Some(record) = typescript_gap_record_for(finding) else {
        return;
    };
    lines.push("## Repair instructions (TypeScript preview, advisory)".to_string());
    if let Some(verify) = record.verification_commands.first() {
        lines.push(format!("Verify: `{verify}`"));
    }
    if let Some(receipt) = &record.receipt_command {
        lines.push(format!("Receipt: `{receipt}`"));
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
        lines.push(format!("Canonical gap: `{}`", record.canonical_gap_id));
    }
    lines.push("Authority: preview advisory only".to_string());
    lines.push(String::new());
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

/// Hover-only glossary pass over a producer stage summary (#12213). The
/// summary strings are shared with JSON, SARIF and the CLI Evidence line (which
/// the glossary exempts), so they are not rewritten at the source; the editor
/// hover shows "check" where the producer wrote "discriminator". Whole words
/// only, so identifiers like `missing_discriminators` are never touched.
///
/// Backticked spans, bracketed literal lists and the source-text tail of the known producer forms
/// above are never rewritten: a hover must not tell someone to look for a name
/// their code does not contain. An unbalanced backtick means source text may
/// hold a lone backtick, so the summary is then left verbatim.
fn plain_hover_summary(text: &str) -> String {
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
            in_code || bracket_depth > 0 || word_start >= tail_start,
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
        in_code || bracket_depth > 0 || word_start >= tail_start,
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
        .map(|fact| format!("`{}`", fact.value))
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
    // A zero-width range is a coarse line-level origin: the producer refused
    // column precision (`OriginKind::CoarseZeroWidth`: stale currentness, no
    // parser span, lexical fallback) or the input was missing.
    // Editors render it on that line, so the whole line must reach its hover;
    // a half-open check would make it unhoverable at every position. The
    // projected full-line span (`line_span_range`, 0..120) is the same
    // line-level claim, so columns past its fixed width also reach it.
    if is_line_level_range(range) {
        return position.line == range.start.line;
    }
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
        format!("`{}`", seam.expression()),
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
            lines.push(format!("- `{}`", value.value));
        }
    }

    if !evidence.missing_discriminators.is_empty() {
        lines.push(String::new());
        lines.push("## Missing value or check".to_string());
        for missing in &evidence.missing_discriminators {
            lines.push(format!(
                "- `{}` — {}",
                missing.value,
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
                "- `{}:{}` `{}` — {} / {} · {} / {}",
                display_hover_path(&grip.file),
                grip.line,
                grip.test_name,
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

fn push_test_shape(lines: &mut Vec<String>, entry: &ClassifiedSeam) {
    let outline = targeted_test_brief_outline_for_classified_seam(entry);
    lines.push(String::new());
    lines.push("## Suggested test shape".to_string());
    // #13204: the selected new-test proposal reads from the one shared
    // projection the repair card, agent packet and MCP also consume, so the
    // hover never names a different target than they do.
    if let Some(selected) = selected_new_test_proposal(entry) {
        lines.push(format!("- proposed new test: {}", selected.statement()));
    }
    lines.push(format!("- file: `{}`", outline.suggested_file));
    lines.push(format!("- name: `{}`", outline.suggested_name));
    if let Some(candidate) = outline.candidate_value {
        lines.push(format!("- candidate value: `{candidate}`"));
    }
    lines.push(format!("- assertion shape: {}", outline.assertion_shape));
    if let Some(note) = fill_in_note_line("  ", &outline.assertion_shape) {
        lines.push(note);
    }
    // #9244 item 3: do not print a second "assertion template" line. That
    // label reads as unfilled template text; the outline already carries the
    // shape, and a distinct suggested assertion is still a shape, not a
    // paste-ready template.
    if let Some(assertion) = suggested_assertion_for_classified_seam(entry)
        && assertion != outline.assertion_shape
    {
        lines.push(format!("- assertion shape: `{assertion}`"));
        if let Some(note) = fill_in_note_line("  ", &assertion) {
            lines.push(note);
        }
    }
}

fn push_first_useful_action(lines: &mut Vec<String>, first_action: &FirstUsefulActionHover) {
    lines.push(String::new());
    lines.push("## First useful action".to_string());
    lines.push(format!("- status: `{}`", first_action.status));
    lines.push(format!("- action: `{}`", first_action.action_kind));
    lines.push(format!("- title: {}", first_action.title));
    if let Some(location) = &first_action.selected_location {
        lines.push(format!("- location: `{location}`"));
    }
    if let Some(missing) = &first_action.missing_discriminator {
        lines.push(format!("- missing value or check: `{missing}`"));
    }
    if let Some(target) = &first_action.target {
        lines.push(format!("- target: `{target}`"));
    }
    if let Some(related_test) = &first_action.related_test {
        lines.push(format!("- related test: `{related_test}`"));
    }
    if let Some(verify) = &first_action.verify_command {
        lines.push(format!("- verify: `{verify}`"));
    }
    if let Some(receipt) = &first_action.receipt_command {
        lines.push(format!("- receipt: `{receipt}`"));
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
    let mode = snapshot.mode.as_str();
    let base = snapshot.base.as_deref();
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
                    "- commit first (the repair start refuses to begin while source files are uncommitted): `{commit}`"
                ));
                lines.push(format!("- then repair: `{repair}`"));
            }
            // #16518: no path commit records the dirty files as they are.
            super::actions::SeamStartStep::UnsafeCommit(unsafe_commit) => lines.push(format!(
                "- repair: no start offered while no commit ripr can print records your files as they are: {}; inspect them with `{}`",
                unsafe_commit.reasons, unsafe_commit.inspect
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
                lines.push(format!("- repair (start here): `{repair}`"));
            }
        }
    }
    lines.push(format!(
        "- packet: `{}`",
        loop_commands::agent_packet_command(
            &root,
            seam_id,
            loop_commands::EDITOR_AGENT_PACKET_ARTIFACT,
        )
    ));
    // Gate the brief handoff rather than reroute or annotate it: `ripr
    // agent brief --seam-id` already refuses static-limitation classes
    // (opaque and `*_unknown`) with an empty brief and a named omission
    // warning (#6775, #7126). Offering the command would advertise a
    // handoff the brief itself will not populate. The packet line stays:
    // packets still render `inspect_static_limitation` for those seams.
    if !entry.class.is_static_limitation() {
        lines.push(format!(
            "- brief: `{}`",
            loop_commands::agent_brief_command(
                &root,
                seam_id,
                loop_commands::EDITOR_AGENT_BRIEF_ARTIFACT,
            )
        ));
    }
    lines.push(format!(
        "- after snapshot: `{}`",
        loop_commands::check_repo_exposure_command_with_base(
            &root,
            base,
            mode,
            loop_commands::PILOT_AFTER_SNAPSHOT_ARTIFACT,
        )
    ));
    lines.push(format!(
        "- verify: `{}`",
        loop_commands::agent_verify_command(
            &root,
            loop_commands::PILOT_BEFORE_SNAPSHOT_ARTIFACT,
            loop_commands::PILOT_AFTER_SNAPSHOT_ARTIFACT,
            Some(loop_commands::EDITOR_AGENT_VERIFY_ARTIFACT),
        )
    ));
    lines.push(format!(
        "- receipt: `{}`",
        loop_commands::agent_receipt_command(
            &root,
            loop_commands::EDITOR_AGENT_VERIFY_ARTIFACT,
            seam_id,
            Some(loop_commands::EDITOR_AGENT_RECEIPT_ARTIFACT),
        )
    ));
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
    verify_command: Option<String>,
    receipt_command: Option<String>,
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
            .map(ToOwned::to_owned),
        receipt_command: commands
            .and_then(|commands| commands.get("receipt"))
            .and_then(string_value)
            .map(ToOwned::to_owned),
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
            "- missing value or check `{}`: {}",
            missing.value,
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
mod seam_hover_tests {
    use super::*;
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    use crate::analysis::test_grip_evidence::{RelatedTestGrip, TestGripEvidence};
    use crate::app::Mode;
    use crate::domain::DiscriminatorShape;
    use crate::domain::{
        Confidence, MissingDiscriminatorFact, OracleKind, OracleStrength, StageEvidence,
        StageState, ValueContext, ValueFact,
    };
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tower_lsp_server::ls_types::{NumberOrString, Position, Range};

    fn stage(state: StageState, summary: &str) -> StageEvidence {
        StageEvidence::new(state, Confidence::Medium, summary)
    }

    fn weakly_gripped_classified() -> ClassifiedSeam {
        let seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            SeamKind::PredicateBoundary,
            42,
            88,
            "amount >= discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount >= discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        )
        .with_owner_call(crate::analysis::seams::OwnerCallShape::Free);
        let evidence = TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "below_threshold_has_no_discount".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 12,
                test_target: Some(
                    crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                        "below_threshold_has_no_discount",
                        std::path::Path::new("tests/pricing.rs"),
                        12,
                    ),
                ),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "exact value assertion".to_string(),
                relation_reason:
                    crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
                relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
            })],
            reach: stage(StageState::Yes, "Related tests reach discounted_total"),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes, "Observed amount = 50, amount = 10000"),
            propagate: stage(StageState::Yes, "Seam flows to return_value"),
            observe: stage(StageState::Yes, "Exact value assertion exists"),
            discriminate: stage(StageState::Weak, "Equality boundary missing"),
            observed_values: vec![
                ValueFact {
                    line: 12,
                    text: "discounted_total(50, 100)".to_string(),
                    value: "50".to_string(),
                    context: ValueContext::FunctionArgument,
                }
                .into(),
            ],
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "discount_threshold (equality boundary)".to_string(),
                reason: "observed values do not include the equality-boundary case".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
        };
        ClassifiedSeam {
            seam,
            evidence,
            class: SeamGripClass::WeaklyGripped,
        }
    }

    /// #12061: the hover words a field write by the receiver mode the seam
    /// records: a borrowed receiver is read on the value it was called on, a
    /// by-value receiver (a moved copy) on the value the call returns, and an
    /// unrecorded mode names neither.
    #[test]
    fn field_write_next_step_follows_the_receiver_mode() {
        let step = |borrows: Option<bool>| {
            let mut entry = weakly_gripped_classified();
            entry.seam = RepoSeam::new(
                "src/req.rs",
                "req::Req::timeout",
                SeamKind::FieldConstruction,
                10,
                11,
                "self.timeout = t * 2",
                RequiredDiscriminator::FieldValue {
                    field: "self.timeout = t * 2".to_string(),
                },
                ExpectedSink::ReturnValue,
            )
            .with_owner_borrows_receiver(borrows);
            seam_next_step_for(&entry)
        };
        let borrowed = step(Some(true));
        assert!(
            borrowed.contains("on the value it was called on"),
            "{borrowed}"
        );
        let by_value = step(Some(false));
        assert!(
            by_value.contains("on the value the call returns") && !by_value.contains("called on"),
            "{by_value}"
        );
        let unrecorded = step(None);
        assert!(
            !unrecorded.contains("called on") && !unrecorded.contains("call returns"),
            "{unrecorded}"
        );
    }

    #[test]
    fn localized_collection_push_side_effect_hover_names_contents_check_not_mock() {
        use crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_NEXT_STEP;

        let seam = RepoSeam::new(
            "src/lib.rs",
            "log_line",
            SeamKind::SideEffect,
            5,
            6,
            "buf.push(msg.to_string())",
            RequiredDiscriminator::Effect {
                sink: "buf.push(msg.to_string())".to_string(),
            },
            ExpectedSink::SideEffect,
        );
        let evidence = TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes, "test reaches owner"),
            activate: stage(StageState::Yes, "test activates change"),
            propagate: stage(
                StageState::Yes,
                &format!(
                    "Static propagation to `side_effect` sink is yes; {}",
                    crate::analysis::test_grip_evidence::PUSHED_COLLECTION_COUNT_PINNED
                ),
            ),
            observe: stage(StageState::Yes, "count read observes"),
            discriminate: stage(StageState::Weak, "count read is weak"),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            unresolved_reach_limit: None,
        };
        let entry = ClassifiedSeam {
            seam,
            evidence,
            class: SeamGripClass::WeaklyGripped,
        };
        let step = seam_next_step_for(&entry);
        assert_eq!(step, COLLECTION_CONTENTS_CHECK_NEXT_STEP);
        assert!(!step.contains("mock"), "{step}");

        // Stage states and the push shape alone are not the repair route's
        // precondition (#12456): without the count-pinned marker (aliased,
        // conditional or unfollowed receiver) the mock wording stays.
        let mut unmarked = entry;
        unmarked.evidence.propagate = stage(StageState::Yes, "push follows to local");
        assert_eq!(
            seam_next_step_for(&unmarked),
            "Add a mock expectation, event observer, or persistence assertion."
        );
    }

    fn sample_diagnostic() -> Diagnostic {
        Diagnostic {
            range: Range {
                start: Position {
                    line: 87,
                    character: 0,
                },
                end: Position {
                    line: 87,
                    character: 120,
                },
            },
            severity: None,
            code: Some(NumberOrString::String(
                "ripr-seam-weakly-gripped".to_string(),
            )),
            code_description: None,
            source: Some("ripr".to_string()),
            message: "Tests only loosely check this".to_string(),
            related_information: None,
            tags: None,
            data: Some(serde_json::json!({"seam_id": "f3c9e4d21a0b7c88"})),
        }
    }

    fn sample_gap_diagnostic() -> Diagnostic {
        Diagnostic {
            range: Range {
                start: Position {
                    line: 41,
                    character: 0,
                },
                end: Position {
                    line: 41,
                    character: 120,
                },
            },
            severity: None,
            code: Some(NumberOrString::String(
                "ripr-gap-MissingBoundaryAssertion".to_string(),
            )),
            code_description: None,
            source: Some("ripr".to_string()),
            message: "ripr gap: MissingBoundaryAssertion; repair route: AddBoundaryAssertion; changed behavior: amount >= threshold; suggested check: assert_eq!(price(threshold), expected); preview advisory evidence".to_string(),
            related_information: None,
            tags: None,
            data: Some(serde_json::json!({
                "schema_version": "0.1",
                "source": "gap_decision_ledger",
                "gap_ledger": "target/ripr/reports/gap-decision-ledger.json",
                "gap_id": "gap:py:pricing:threshold",
                "canonical_gap_id": "gap:py:pricing:threshold",
                "gap_kind": "MissingBoundaryAssertion",
                "language": "python",
                "language_status": "preview",
                "scope": "pr_local",
                "evidence_class": "predicate_boundary",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "static_limit_kind": "missing_import_graph",
                "static_limit_detail": "Imported owner targets were not resolved in preview mode.",
                "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/test_pricing.py",
                    "target_line": 33,
                    "related_test": "tests/test_pricing.py::test_discount_boundary",
                    "assertion_shape": "assert price(threshold) == expected",
                    "changed_behavior": "amount >= threshold",
                    "stop_conditions": ["Stop if the target owner moved."]
                },
                "anchor": {
                    "file": "src/pricing.py",
                    "line": 42,
                    "owner": "pricing.discounted_total"
                },
                "verification_commands": ["ripr agent verify --root . --json"],
                "regeneration_commands": ["cargo xtask ripr-pr --check"],
                "receipt": {
                    "path": "target/ripr/agent/agent-receipt.json",
                    "movement": "improved"
                },
                "authority_boundary": "advisory"
            })),
        }
    }

    fn sample_snapshot(mode: Mode) -> AnalysisSnapshot {
        AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: None,
            mode,
            refresh: super::super::state::RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: crate::config::LspDiagnosticProfile::Full,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: super::super::state::HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: BTreeMap::new().into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: super::super::state::UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        }
    }

    #[test]
    fn gap_diagnostic_hover_renders_the_python_stop_condition_in_plain_words() -> Result<(), String>
    {
        // The real producer sentence (pinned against the producer in
        // `python_repair_card`'s drift test), rendered through the hover.
        let mut diagnostic = sample_gap_diagnostic();
        if let Some(data) = diagnostic.data.as_mut() {
            data["repair_route"]["stop_conditions"] = serde_json::json!([
                "Stop if the expected value for the missing discriminator is ambiguous."
            ]);
        }
        let hover = diagnostic_hover_response(&diagnostic);
        let md = extract_markup(&hover)?;
        if !md.contains("Stop if the expected value for the missing check is ambiguous.") {
            return Err(format!("plain stop condition missing from hover:\n{md}"));
        }
        if md.contains("missing discriminator") {
            return Err(format!("jargon stop condition reached the hover:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn gap_diagnostic_hover_projects_repair_route_with_preview_limits_first() -> Result<(), String>
    {
        let hover = diagnostic_hover_response(&sample_gap_diagnostic());
        let md = extract_markup(&hover)?;
        for needle in [
            "**ripr** test gap",
            "## Evidence boundary",
            "- Language: `python`",
            "- Status: `preview`",
            "Evidence: syntax-first",
            "Static limit: missing_import_graph",
            "Static limit detail: Imported owner targets were not resolved in preview mode.",
            "Action: advisory only",
            "## Gap",
            "- gap ID (for scripts): `gap:py:pricing:threshold`",
            "- state: `actionable`",
            "- authority: `advisory`",
            "## Why this matters",
            "validated ripr gap record",
            "## Repair route",
            "- route: `Add boundary assertion`",
            "- changed behavior: `amount >= threshold`",
            "- target: `tests/test_pricing.py:33`",
            "- related test: `tests/test_pricing.py::test_discount_boundary`",
            "- assertion shape: `assert price(threshold) == expected`",
            "- stop if:",
            "## Verify and receipt",
            "- verify: `ripr agent verify --root . --json`",
            "- regenerate: `cargo xtask ripr-pr --check`",
            "- receipt artifact: `target/ripr/agent/agent-receipt.json`",
            "- receipt movement: `improved`",
            "## Limits",
            "does not run analysis, mutation testing, providers, or policy gates",
            "does not edit source or generate tests",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        let static_limit_index = md
            .find("Static limit: missing_import_graph")
            .ok_or_else(|| format!("missing static limit in:\n{md}"))?;
        let action_index = md
            .find("Action: advisory only")
            .ok_or_else(|| format!("missing advisory action in:\n{md}"))?;
        let route_index = md
            .find("## Repair route")
            .ok_or_else(|| format!("missing repair route in:\n{md}"))?;
        if !(static_limit_index < action_index && action_index < route_index) {
            return Err(format!(
                "preview limit must appear before action and repair route in:\n{md}"
            ));
        }
        Ok(())
    }

    #[test]
    fn generic_diagnostic_hover_still_renders_non_gap_diagnostic_data() -> Result<(), String> {
        let hover = diagnostic_hover_response(&sample_diagnostic());
        let md = extract_markup(&hover)?;
        if md.contains("## Repair route") || md.contains("test gap") {
            return Err(format!(
                "non-gap diagnostic should not render gap hover:\n{md}"
            ));
        }
        if !md.contains("Probe:") && !md.contains("**ripr**") {
            return Err(format!("expected generic diagnostic hover in:\n{md}"));
        }
        Ok(())
    }

    /// A scope or budget limitation is not an exposure finding: its hover must
    /// keep the stable diagnostic code in the header instead of claiming an
    /// `unknown`-class finding (#9367 review).
    #[test]
    fn limitation_diagnostic_hover_keeps_its_code_instead_of_finding_unknown() -> Result<(), String>
    {
        let mut diagnostic = sample_diagnostic();
        diagnostic.code = Some(NumberOrString::String(
            "ripr-diagnostic-budget-omitted".to_string(),
        ));
        diagnostic.message =
            "Some current diagnostics were omitted; re-run with --verbose.".to_string();
        let hover = diagnostic_hover_response(&diagnostic);
        let md = extract_markup(&hover)?;
        if md.contains("finding: unknown") || md.contains("finding:") {
            return Err(format!(
                "limitation diagnostic must not masquerade as a finding:\n{md}"
            ));
        }
        if !md.contains("`ripr-diagnostic-budget-omitted`") {
            return Err(format!(
                "limitation diagnostic hover must keep its stable code:\n{md}"
            ));
        }
        Ok(())
    }

    /// FIX #1617 slice 2: typed regeneration specs render an execution-mode
    /// marker before the legacy display strings, and the legacy lines stay
    /// for human parity.
    #[test]
    fn gap_diagnostic_hover_renders_typed_regeneration_spec_modes() -> Result<(), String> {
        let mut diagnostic = sample_gap_diagnostic();
        let data = diagnostic
            .data
            .as_mut()
            .ok_or("gap diagnostic must carry data")?;
        let object = data
            .as_object_mut()
            .ok_or("gap diagnostic data must be an object")?;
        object.insert(
            "regeneration_command_specs".to_string(),
            serde_json::json!([
                {
                    "command_id": "ripr:reports:gap-ledger",
                    "role": "regeneration",
                    "execution_mode": "direct",
                    "human_display": "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
                },
                {
                    "command_id": "ripr:check:repo-exposure",
                    "role": "regeneration",
                    "execution_mode": "shell_required",
                    "human_display": "ripr check --root . --mode instant --format repo-exposure-json > repo.json"
                }
            ]),
        );

        let hover = diagnostic_hover_response(&diagnostic);
        let md = extract_markup(&hover)?;
        let direct = "- regenerate (direct): `ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md`";
        let shell_required = "- regenerate (shell_required): `ripr check --root . --mode instant --format repo-exposure-json > repo.json`";
        let legacy = "- regenerate: `cargo xtask ripr-pr --check`";
        for needle in [direct, shell_required, legacy] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        let direct_index = md
            .find(direct)
            .ok_or_else(|| format!("missing direct marker in:\n{md}"))?;
        let shell_index = md
            .find(shell_required)
            .ok_or_else(|| format!("missing shell_required marker in:\n{md}"))?;
        let legacy_index = md
            .find(legacy)
            .ok_or_else(|| format!("missing legacy regenerate line in:\n{md}"))?;
        if direct_index > legacy_index || shell_index > legacy_index {
            return Err(format!(
                "typed spec markers must precede the legacy lines in:\n{md}"
            ));
        }
        Ok(())
    }

    /// FIX (round-1 review): the marker contract must hold for a real
    /// serialized `CommandSpec`, not only hand-built JSON — the hover reads
    /// the serde field names (`human_display`, `execution_mode`) exactly as
    /// the domain type serializes them.
    #[test]
    fn gap_diagnostic_hover_recognizes_serialized_command_spec() -> Result<(), String> {
        let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md", std::path::Path::new(".")
        )
        .ok_or("canonical gap-ledger route was not recoverable")?;
        let serialized = serde_json::to_value(&spec)
            .map_err(|error| format!("serialize command spec failed: {error}"))?;
        if serialized.get("human_display").and_then(string_value) != Some(spec.display.as_str()) {
            return Err(format!(
                "serialized spec must expose the display as `human_display`: {serialized}"
            ));
        }
        if serialized.get("execution_mode").and_then(string_value) != Some("direct") {
            return Err(format!(
                "serialized spec must expose `execution_mode` as a string: {serialized}"
            ));
        }

        let mut diagnostic = sample_gap_diagnostic();
        let data = diagnostic
            .data
            .as_mut()
            .ok_or("gap diagnostic must carry data")?;
        let object = data
            .as_object_mut()
            .ok_or("gap diagnostic data must be an object")?;
        object.insert(
            "regeneration_command_specs".to_string(),
            serde_json::json!([serialized]),
        );

        let hover = diagnostic_hover_response(&diagnostic);
        let md = extract_markup(&hover)?;
        let marker = format!("- regenerate (direct): `{}`", spec.display);
        if !md.contains(&marker) {
            return Err(format!(
                "missing serialized-spec marker {marker:?} in:\n{md}"
            ));
        }
        Ok(())
    }

    fn unique_hover_root(label: &str) -> Result<PathBuf, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("system time before epoch: {err}"))?;
        Ok(std::env::temp_dir().join(format!(
            "ripr-lsp-hover-{label}-{}-{}",
            std::process::id(),
            now.as_nanos()
        )))
    }

    fn write_first_action_report(
        root: &Path,
        report_root: &str,
        seam_id: &str,
    ) -> Result<(), String> {
        let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
        let parent = report_path
            .parent()
            .ok_or_else(|| format!("missing parent for {}", report_path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
        let report = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "first_useful_action",
            "root": report_root,
            "status": "actionable",
            "audience": "developer",
            "action_kind": "write_focused_test",
            "title": "Add equality-boundary discriminator test",
            "selected": {
                "seam_id": seam_id,
                "path": "src/pricing.rs",
                "line": 88,
                "missing_discriminator": "discount_threshold (equality boundary)"
            },
            "target": {
                "file": "tests/pricing.rs",
                "related_test": "tests/pricing.rs::below_threshold_has_no_discount"
            },
            "commands": {
                "verify": "ripr agent verify --root . --json",
                "receipt": "ripr agent receipt --root . --json"
            },
            "warnings": []
        });
        fs::write(&report_path, format!("{report}\n"))
            .map_err(|err| format!("write {}: {err}", report_path.display()))
    }

    fn extract_markup(hover: &Hover) -> Result<&str, String> {
        match &hover.contents {
            HoverContents::Markup(content) => Ok(content.value.as_str()),
            other => Err(format!("expected MarkupContent, got {other:?}")),
        }
    }

    // #9929: the seam hover's Strong/Weak evidence lists, evidence stage lines
    // and missing-discriminator reasons spell the producer marker in words;
    // embedded source text with the token is left alone.
    #[test]
    fn reachable_unrevealed_hover_states_reach_conservatively() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::ReachableUnrevealed;
        let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
        let md = extract_markup(&hover)?;
        for needle in [
            "Tests appear to reach this code, but nothing found would notice a change",
            "tests appear to reach this code, but no check that would notice a change was found.",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        if md.contains("Tests run this code") || md.contains("tests reach this code") {
            return Err(format!("hover states reach as fact:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn seam_hover_labels_an_error_variant_as_a_value_or_check_not_an_input() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "PricingError::Boundary".to_string(),
            reason: "no test asserts this error variant".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
        let md = extract_markup(&hover)?;
        for needle in [
            "## Missing value or check",
            "- `PricingError::Boundary` \u{2014} no test asserts this error variant",
            "- missing value or check `PricingError::Boundary`:",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        if md.contains("test input") {
            return Err(format!("an error variant is not a test input:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn seam_hover_spells_the_unconfirmed_observation_in_words() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.evidence.observe = stage(
            StageState::Yes,
            "assertion reads the value (observation_unverified)",
        );
        seam.evidence.discriminate = stage(
            StageState::Weak,
            "changed value never named (observation_unverified)",
        );
        seam.evidence.missing_discriminators = vec![
            MissingDiscriminatorFact {
                value: "a".to_string(),
                reason: "input unexecuted (observation_unverified)".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            },
            MissingDiscriminatorFact {
                value: "b".to_string(),
                reason: "missing proof: `raise ValueError(\"observation_unverified\")`."
                    .to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            },
        ];
        let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
        let md = extract_markup(&hover)?;
        if md.contains("(observation_unverified)") {
            return Err(format!("seam hover kept the producer marker:\n{md}"));
        }
        for needle in [
            "- observation yes: assertion reads the value\n",
            "- discrimination weak: changed value never named\n",
            "* observation yes: assertion reads the value\n",
            "- missing value or check `a`: input unexecuted\n",
            "`raise ValueError(\"observation_unverified\")`.",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        Ok(())
    }

    #[test]
    fn given_seam_diagnostic_when_hover_is_requested_then_hover_renders_grip_evidence_path()
    -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        for needle in [
            "changed behavior",
            "amount >= discount_threshold",
            "## How well tests check this",
            "Tests only loosely check this",
            "## Why this diagnostic?",
            "the tests found check this loosely, or a specific value or check is missing.",
            "Strong evidence:",
            "Weak / missing evidence:",
            "Recommended next move:",
            "## Evidence",
            "reach yes:",
            "activation yes:",
            "propagation yes:",
            "observation yes:",
            "discrimination weak:",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        // #10695: static evidence is not stated as a test outcome.
        if md.contains("would not notice") {
            return Err(format!("hover predicts a test outcome:\n{md}"));
        }
        // #10695: no internal jargon or machine class names in hover prose.
        for banned in [
            "Grip",
            "grip class",
            "behavioral seam",
            "weakly_gripped",
            "Missing discriminator",
            "missing discriminator",
        ] {
            if md.contains(banned) {
                return Err(format!("hover prose leaks {banned:?}:\n{md}"));
            }
        }
        Ok(())
    }

    #[test]
    fn given_weakly_gripped_boundary_when_hover_is_rendered_then_missing_boundary_discriminator_is_shown()
    -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("## Missing value or check") {
            return Err(format!("missing section header in:\n{md}"));
        }
        if !md.contains("discount_threshold (equality boundary)") {
            return Err(format!("missing boundary value in:\n{md}"));
        }
        if !md.contains("missing value or check `discount_threshold (equality boundary)`") {
            return Err(format!("missing classification explanation in:\n{md}"));
        }
        if !md.contains("## Next step") {
            return Err(format!("missing next-step in:\n{md}"));
        }
        if !md.contains("equality boundary") {
            return Err(format!(
                "next-step should mention the equality boundary in:\n{md}"
            ));
        }
        Ok(())
    }

    #[test]
    fn given_seam_with_related_tests_when_hover_is_rendered_then_oracle_kind_and_strength_appear()
    -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("## Related tests") {
            return Err(format!("missing related-tests section in:\n{md}"));
        }
        if !md.contains("tests/pricing.rs:12") {
            return Err(format!("missing related test location in:\n{md}"));
        }
        if !md.contains("below_threshold_has_no_discount") {
            return Err(format!("missing related test name in:\n{md}"));
        }
        if !md.contains("exact_value / strong") {
            return Err(format!("missing oracle kind/strength in:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn given_seam_hover_when_rendered_then_suggested_test_shape_is_visible() -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        for needle in [
            "## Suggested test shape",
            "- file: `tests/pricing.rs`",
            "- name: `discounted_total_boundary_discriminator`",
            "- candidate value: `discount_threshold (equality boundary)`",
            "- assertion shape: assert_eq!(discounted_total",
            "  (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the changed code produces now)",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        if md.contains("assertion template") {
            return Err(format!(
                "placeholder assertion must not be labelled a template:\n{md}"
            ));
        }
        Ok(())
    }

    #[test]
    fn given_seam_hover_with_snapshot_when_rendered_then_verify_and_receipt_commands_match_mode()
    -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let snapshot = sample_snapshot(Mode::Ready);
        let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
        let md = extract_markup(&hover)?;
        // #3999/#4001: every handoff command binds the snapshot's selected
        // workspace root — `--root` and the redirect target alike — never
        // the language-server process working directory.
        let workspace = snapshot.root.to_string_lossy();
        let root = loop_commands::shell_arg(&loop_commands::bound_root(&workspace));
        let anchored = |tail: &str| {
            loop_commands::shell_arg(&loop_commands::anchored_redirect_target(&workspace, tail))
        };
        for needle in [
            "## Handoff, verify, and receipt commands".to_string(),
            format!("- packet: `ripr agent packet --root {root} --seam-id"),
            format!("- brief: `ripr agent brief --root {root} --seam-id"),
            format!(
                "- after snapshot: `ripr check --root {root} --mode ready --format repo-exposure-json > "
            ),
            format!(
                "- verify: `ripr agent verify --root {root} --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json > "
            ),
            format!(
                "ripr agent receipt --root {root} --verify-json target/ripr/agent/agent-verify.json --seam-id"
            ),
            "--json --out target/ripr/agent/agent-receipt.json".to_string(),
            format!(
                "--json > {}",
                anchored("target/ripr/agent/agent-packet.json")
            ),
            format!(
                "--json > {}",
                anchored("target/ripr/agent/agent-brief.json")
            ),
            format!(
                "--format repo-exposure-json > {}",
                anchored("target/ripr/pilot/after.repo-exposure.json")
            ),
            format!(
                "--json > {}",
                anchored("target/ripr/agent/agent-verify.json")
            ),
        ] {
            if !md.contains(&needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        // Discriminator: the process working directory is not the
        // workspace, and no handoff command may name it.
        let process_root = loop_commands::bound_root(".");
        if process_root != loop_commands::bound_root(&workspace) && md.contains(&process_root) {
            return Err(format!("hover named the process working directory:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn given_matching_first_action_report_when_hover_is_rendered_then_hover_projects_action()
    -> Result<(), String> {
        let root = unique_hover_root("matching-action")?;
        let seam = weakly_gripped_classified();
        let seam_id = seam.seam.id().as_str().to_string();
        write_first_action_report(&root, ".", &seam_id)?;
        let diagnostic = sample_diagnostic();
        let mut snapshot = sample_snapshot(Mode::Ready);
        snapshot.root = root.clone();
        let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
        let md = extract_markup(&hover)?;
        for needle in [
            "## First useful action",
            "- status: `actionable`",
            "- action: `write_focused_test`",
            "- title: Add equality-boundary discriminator test",
            "- location: `src/pricing.rs:88`",
            "- missing value or check: `discount_threshold (equality boundary)`",
            "- target: `tests/pricing.rs`",
            "- related test: `tests/pricing.rs::below_threshold_has_no_discount`",
            "- verify: `ripr agent verify --root . --json`",
            "- receipt: `ripr agent receipt --root . --json`",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        fs::remove_dir_all(root).map_err(|err| format!("remove temp hover root: {err}"))?;
        Ok(())
    }

    #[test]
    fn given_wrong_root_or_seam_first_action_report_when_hover_is_rendered_then_action_is_ignored()
    -> Result<(), String> {
        let matching_seam = weakly_gripped_classified();
        let matching_seam_id = matching_seam.seam.id().as_str().to_string();
        for (label, report_root, seam_id) in [
            ("wrong-root", "other-workspace", matching_seam_id.as_str()),
            ("wrong-seam", ".", "deadbeef00000000"),
        ] {
            let root = unique_hover_root(label)?;
            let seam = weakly_gripped_classified();
            write_first_action_report(&root, report_root, seam_id)?;
            let diagnostic = sample_diagnostic();
            let mut snapshot = sample_snapshot(Mode::Ready);
            snapshot.root = root.clone();
            let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
            let md = extract_markup(&hover)?;
            if md.contains("## First useful action") {
                return Err(format!("{label} should fail closed, got:\n{md}"));
            }
            fs::remove_dir_all(root).map_err(|err| format!("remove temp hover root: {err}"))?;
        }
        Ok(())
    }

    #[test]
    fn given_seam_hover_when_rendered_then_static_limits_are_explicit() -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        for needle in [
            "## Limits",
            "Static evidence only; this hover does not run mutation testing or prove runtime adequacy.",
            "Suggested assertions are work-order guidance, not generated tests or source edits.",
        ] {
            if !md.contains(needle) {
                return Err(format!("missing {needle:?} in:\n{md}"));
            }
        }
        Ok(())
    }

    #[test]
    fn given_lsp_hover_with_related_tests_when_rendered_then_relation_reason_is_visible()
    -> Result<(), String> {
        // Pin the terse trailing tag format chosen for hover:
        //   `test_name — oracle_kind/oracle_strength · reason/confidence`.
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("· direct_owner_call / high") {
            return Err(format!("hover should carry terse relation tag; got:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn seam_hover_class_reason_covers_each_grip_class() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        for class in SeamGripClass::ALL {
            seam.class = class;
            let reason = seam_class_reason(&seam);
            if reason.is_empty() {
                return Err(format!("missing reason for {}", class.as_str()));
            }
        }
        Ok(())
    }

    #[test]
    fn strongly_gripped_seam_hover_explains_when_no_gap_evidence_is_recorded() -> Result<(), String>
    {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::StronglyGripped;
        seam.evidence.discriminate = stage(StageState::Yes, "Exact boundary assertion exists");
        seam.evidence.missing_discriminators.clear();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("no weak or missing stage evidence recorded") {
            return Err(format!("expected no-gap explanation in:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn ungripped_seam_hover_explains_when_no_yes_stage_evidence_is_recorded() -> Result<(), String>
    {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::Ungripped;
        seam.evidence.reach = stage(StageState::No, "No related test reaches discounted_total");
        seam.evidence.activate = stage(StageState::No, "No activation evidence recorded");
        seam.evidence.propagate = stage(StageState::No, "No propagation evidence recorded");
        seam.evidence.observe = stage(StageState::No, "No observation evidence recorded");
        seam.evidence.discriminate = stage(StageState::No, "No discriminator evidence recorded");
        seam.evidence.missing_discriminators.clear();
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("no yes-stage evidence recorded in the current snapshot") {
            return Err(format!("expected no-yes-stage explanation in:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn opaque_seam_hover_advises_inspecting_static_limitation() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::Opaque;
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        if !md.contains("Inspect the static limitation") {
            return Err(format!("expected opaque next-step text in:\n{md}"));
        }
        Ok(())
    }

    #[test]
    fn unknown_class_seam_hover_advises_inspecting_static_limitation() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::ActivationUnknown;
        let diagnostic = sample_diagnostic();
        let hover = classified_seam_hover_response(&seam, &diagnostic, None);
        let md = extract_markup(&hover)?;
        let next_step = md
            .split("## Next step")
            .nth(1)
            .ok_or_else(|| format!("missing Next step section in unknown-class hover:\n{md}"))?;
        if !next_step.contains(
            "Inspect the static limitation: helper, macro, or fixture that hides evidence.",
        ) {
            return Err(format!(
                "unknown-class next-step should inspect the static limitation:\n{md}"
            ));
        }
        if next_step.contains("Add an exact-value assertion") {
            return Err(format!(
                "unknown-class next-step must not advise adding an assertion:\n{md}"
            ));
        }
        Ok(())
    }

    #[test]
    fn unknown_class_seam_hover_omits_brief_handoff_and_keeps_packet() -> Result<(), String> {
        let mut seam = weakly_gripped_classified();
        seam.class = SeamGripClass::ActivationUnknown;
        let diagnostic = sample_diagnostic();
        let snapshot = sample_snapshot(Mode::Ready);
        let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
        let md = extract_markup(&hover)?;
        let handoff = md
            .split("## Handoff, verify, and receipt commands")
            .nth(1)
            .ok_or_else(|| format!("missing Handoff section in unknown-class hover:\n{md}"))?;
        if !handoff.contains("- packet: `ripr agent packet --root") {
            return Err(format!(
                "unknown-class hover must keep the packet handoff:\n{md}"
            ));
        }
        if handoff.contains("- brief:") {
            return Err(format!(
                "unknown-class hover must omit the brief handoff:\n{md}"
            ));
        }
        Ok(())
    }

    #[test]
    fn ordinary_seam_hover_still_offers_brief_handoff() -> Result<(), String> {
        let seam = weakly_gripped_classified();
        let diagnostic = sample_diagnostic();
        let snapshot = sample_snapshot(Mode::Ready);
        let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
        let md = extract_markup(&hover)?;
        let handoff = md
            .split("## Handoff, verify, and receipt commands")
            .nth(1)
            .ok_or_else(|| format!("missing Handoff section in ordinary-seam hover:\n{md}"))?;
        if !handoff.contains("- brief: `ripr agent brief --root") {
            return Err(format!(
                "ordinary gap-class hover must keep the brief handoff:\n{md}"
            ));
        }
        if !handoff.contains("- packet: `ripr agent packet --root") {
            return Err(format!(
                "ordinary gap-class hover must keep the packet handoff:\n{md}"
            ));
        }
        Ok(())
    }
}

#[cfg(all(test, not(windows)))]
mod root_identity_tests {
    use super::root_matches_report;
    use std::path::Path;

    /// A Windows-produced report root spelled with `\` fails closed on Unix
    /// instead of aliasing `<root>/sub/proj`.
    #[test]
    fn backslash_report_root_does_not_alias_slash_root_on_unix() {
        let root = Path::new("/w/sub/proj");
        assert!(root_matches_report(root, Some("/w/sub/proj")));
        assert!(!root_matches_report(root, Some("/w\\sub\\proj")));
    }
}

#[cfg(test)]
mod unanalyzed_file_cause_tests {
    use super::*;

    #[test]
    fn classification_follows_observed_state_in_order() {
        use AnalysisAttemptState::{Cancelled, Failed, Queued, Running, Stopped, Succeeded};
        assert_eq!(
            classify_unanalyzed_file(false, Running, true),
            UnanalyzedFileCause::NotOnDisk
        );
        for state in [Queued, Running] {
            assert_eq!(
                classify_unanalyzed_file(true, state, true),
                UnanalyzedFileCause::AttemptInProgress
            );
        }
        for state in [Failed, Succeeded, Stopped] {
            assert_eq!(
                classify_unanalyzed_file(true, state, true),
                UnanalyzedFileCause::SnapshotDidNotRecordFile
            );
        }
        assert_eq!(
            classify_unanalyzed_file(true, Failed, false),
            UnanalyzedFileCause::LatestAttemptFailed
        );
        // Negative control: an attempt that ended without a snapshot and
        // without a failure is neither reported as a failure nor in progress.
        for state in [Cancelled, Stopped, Succeeded] {
            assert_eq!(
                classify_unanalyzed_file(true, state, false),
                UnanalyzedFileCause::NoCommittedAnalysis
            );
        }
    }

    #[test]
    fn every_cause_has_distinct_static_wording_without_unobserved_claims() {
        let causes = [
            UnanalyzedFileCause::NotOnDisk,
            UnanalyzedFileCause::AttemptInProgress,
            UnanalyzedFileCause::SnapshotDidNotRecordFile,
            UnanalyzedFileCause::LatestAttemptFailed,
            UnanalyzedFileCause::NoCommittedAnalysis,
        ];
        let texts: Vec<&str> = causes
            .iter()
            .map(|cause| unanalyzed_file_hover_route(*cause))
            .collect();
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.contains("in this session"), "{text}");
            assert!(!text.contains("evidence appears"), "{text}");
            assert!(!text.contains("exposed"), "{text}");
            for other in &texts[index + 1..] {
                assert_ne!(text, other);
            }
        }
    }
}

/// #11821: the top limitation of one finding reads the same on every surface
/// the shared owner feeds — MCP `ripr_get_top_limitation`, the LSP hover and
/// the CLI explanation — and none renders a stronger claim than the MCP result.
#[cfg(test)]
mod top_limitation_parity_tests {
    use super::*;
    use crate::domain::{ProbeFamily, StaticLimitKind};
    use crate::mcp::gaps::{GapItem, test_finding};
    use tower_lsp_server::ls_types::{Position, Range};

    fn hover_text(finding: &Finding) -> String {
        let diagnostic = Diagnostic {
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 1,
                },
            },
            source: Some("ripr".to_string()),
            message: "limited".to_string(),
            ..Diagnostic::default()
        };
        match finding_hover_response(finding, &diagnostic).contents {
            HoverContents::Markup(markup) => markup.value,
            HoverContents::Scalar(_) | HoverContents::Array(_) => String::new(),
        }
    }

    fn limitation_field(finding: &Finding, field: &str) -> Result<String, String> {
        let item = GapItem::from_finding(finding, Path::new("."))?;
        let document = item.limitation_document("snap");
        document
            .pointer(&format!("/limitation/{field}"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("limitation document has no {field}: {document}"))
    }

    #[test]
    fn one_limitation_reads_the_same_on_mcp_hover_and_cli() -> Result<(), String> {
        // `RustAssertionContextUnresolved` on a match arm is the one kind whose
        // wording depends on the probe family, so it catches a surface that
        // describes the kind without the family.
        for (family, kind) in [
            (
                ProbeFamily::MatchArm,
                StaticLimitKind::RustAssertionContextUnresolved,
            ),
            (
                ProbeFamily::Predicate,
                StaticLimitKind::RustAssertionContextUnresolved,
            ),
            (ProbeFamily::Predicate, StaticLimitKind::UnsupportedSyntax),
        ] {
            let mut finding = test_finding()?;
            finding.probe.family = family.clone();
            finding.static_limit_kind = Some(kind);

            let mcp_kind = limitation_field(&finding, "kind")?;
            let mcp_reason = limitation_field(&finding, "reason")?;
            let mcp_recovery = limitation_field(&finding, "recovery")?;
            let mcp_stage = limitation_field(&finding, "stage")?;
            assert_eq!(mcp_stage, "producer_static_limit");
            assert_eq!(mcp_kind, kind.as_str());

            let hover = hover_text(&finding);
            let hover_line = format!("Static limit: {mcp_kind} \u{2014} {mcp_reason}");
            assert!(
                hover.contains(&hover_line),
                "hover must carry the MCP kind and reason for {family:?}/{kind:?}\nexpected line: {hover_line}\nhover:\n{hover}"
            );

            let cli = crate::output::human::render_finding(&finding);
            let cli_line = format!("  {mcp_kind} \u{2014} {mcp_reason}\n");
            assert!(
                cli.contains(&cli_line),
                "CLI must carry the MCP kind and reason for {family:?}/{kind:?}\nexpected: {cli_line}\ncli:\n{cli}"
            );
            assert!(
                cli.contains(&format!("  Next: {mcp_recovery}\n")),
                "CLI next step must equal the MCP recovery for {family:?}/{kind:?}\n{cli}"
            );
        }
        Ok(())
    }

    /// #15335: hover names the old-file line of a finding on removed code,
    /// because the diagnostic sits at a current-file position that every
    /// line of one removed run shares.
    #[test]
    fn hover_names_the_old_line_of_a_finding_on_removed_code() -> Result<(), String> {
        let mut finding = test_finding()?;
        finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        let without = hover_text(&finding);
        assert!(
            without.contains(
                "**Source:** base_deleted \u{2014} base-side evidence, not a candidate edit target\n"
            ),
            "{without}"
        );
        assert!(!without.contains("old line"), "{without}");

        finding.base_line = Some(15);
        let with = hover_text(&finding);
        assert!(
            with.contains(
                "**Source:** base_deleted \u{2014} base-side evidence, not a candidate edit target (old line 15)\n"
            ),
            "{with}"
        );
        Ok(())
    }

    #[test]
    fn a_base_side_finding_is_never_offered_as_a_repair_route_on_any_surface() -> Result<(), String>
    {
        // #11821: a finding whose source is not a candidate edit target
        // (`base_deleted`) must not become a stronger route on any surface.
        let mut finding = test_finding()?;
        finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;

        let item = GapItem::from_finding(&finding, Path::new("."))?;
        let document = item.limitation_document("snap");
        let kind = document
            .pointer("/limitation/kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("no limitation kind: {document}"))?;
        assert_eq!(kind, "not_candidate_actionable");
        assert_ne!(
            document
                .pointer("/limitation/stage")
                .and_then(Value::as_str),
            Some("none"),
            "a base-side item must carry a limitation on MCP"
        );

        let cli = crate::output::human::render_finding(&finding);
        assert!(
            cli.contains("base_deleted \u{2014} base-side evidence, not a candidate edit target"),
            "the CLI must say the source is not a candidate edit target:\n{cli}"
        );

        let hover = hover_text(&finding);
        assert!(
            hover.contains("no bounded repair instruction available"),
            "hover must not offer a repair instruction for a base-side item:\n{hover}"
        );
        assert!(
            !hover.contains("ripr repair"),
            "hover must not offer a repair command for a base-side item:\n{hover}"
        );
        Ok(())
    }

    #[test]
    fn a_limited_finding_never_reads_as_repair_ready_on_any_surface() -> Result<(), String> {
        let mut finding = test_finding()?;
        finding.static_limit_kind = Some(StaticLimitKind::UnsupportedSyntax);
        let item = GapItem::from_finding(&finding, Path::new("."))?;
        assert_ne!(
            item.limitation_document("snap")
                .pointer("/limitation/kind")
                .and_then(Value::as_str),
            Some("no_limitation_established"),
            "a producer static limit must outrank the absence of a limitation"
        );
        let hover = hover_text(&finding);
        assert!(
            hover.contains("Static limit: unsupported_syntax"),
            "hover must disclose the same limit the MCP result names:\n{hover}"
        );
        Ok(())
    }

    /// A ledger-derived limitation item (no repair route, analyzer limitation)
    /// reaches the editor through two stored-field readers: hover and the
    /// code-action note. They must name the same kind and detail, and neither
    /// may turn the limitation into a repair offer.
    #[test]
    fn a_ledger_limitation_reads_the_same_in_hover_and_the_code_action_note() {
        let data = serde_json::json!({
            "source": "gap_decision_ledger",
            "gap_state": "static_limitation",
            "repairability": "analyzer_limitation",
            "static_limit_kind": "rust_assertion_context_unresolved",
            "static_limit_detail": "The assertion macro could not be read.",
            "repair_route": Value::Null,
        });
        let diagnostic = Diagnostic {
            source: Some("ripr".to_string()),
            message: "limited".to_string(),
            data: Some(data.clone()),
            ..Diagnostic::default()
        };
        let hover = gap_diagnostic_hover_markdown(&diagnostic, &data);
        let note = crate::lsp::actions::static_limit_note(&data).unwrap_or_default();
        for surface in [&hover, &note] {
            assert!(
                surface.contains("Static limit: rust_assertion_context_unresolved"),
                "kind missing:\n{surface}"
            );
            assert!(
                surface.contains("The assertion macro could not be read."),
                "stored detail missing:\n{surface}"
            );
            assert!(
                !surface.contains("ripr repair"),
                "a limitation must not offer a repair command:\n{surface}"
            );
        }
        assert!(
            note.contains("Boundary: static evidence only; advisory action."),
            "the code-action note keeps its advisory boundary:\n{note}"
        );
    }
}

#[cfg(test)]
mod plain_hover_summary_tests {
    use super::plain_hover_summary;

    #[test]
    fn rewrites_producer_prose_but_not_user_source_text() {
        assert_eq!(
            plain_hover_summary("the equality-boundary check is missing"),
            "the equality-boundary check is missing"
        );
        // Known forms that append source text: the tail stays verbatim.
        assert_eq!(
            plain_hover_summary("Complete propagation witness reaches return value: discriminator"),
            "Complete propagation witness reaches return value: discriminator"
        );
        assert_eq!(
            plain_hover_summary(
                "Related tests appear to reach f: discriminator_holds, discriminator"
            ),
            "Related tests appear to reach f: discriminator_holds, discriminator"
        );
        // Backticked source text stays verbatim.
        assert_eq!(
            plain_hover_summary("no strong discriminator for `discriminator`"),
            "no strong check for `discriminator`"
        );
        // A lone backtick may belong to source text: leave the line alone.
        assert_eq!(
            plain_hover_summary("no strong discriminator for `x"),
            "no strong discriminator for `x"
        );
    }

    #[test]
    fn says_spot_where_the_producer_says_seam() {
        assert_eq!(
            plain_hover_summary(
                "Related tests exercise the wrapper seam's converted callee (the changed owner is not invoked by them): seam_helper, seam"
            ),
            "Related tests exercise the wrapper spot's converted callee (the changed owner is not invoked by them): seam_helper, seam"
        );
        assert_eq!(
            plain_hover_summary("no test reaches this seam; other seams are fine"),
            "no test reaches this spot; other spots are fine"
        );
    }

    #[test]
    fn protects_bracketed_literals_and_name_token_tails() {
        assert_eq!(
            plain_hover_summary(
                "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no discriminator found"
            ),
            "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no check found"
        );
        assert_eq!(
            plain_hover_summary(
                "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
            ),
            "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
        );
    }

    #[test]
    fn every_source_text_prefix_still_appears_in_a_producer() {
        // The prefix list is a reviewed allowlist; if a producer rewords its
        // summary the entry stops protecting anything, so fail loudly (#12284).
        // Production code only: test fixtures in the same files repeat the
        // wording and would mask a production reword.
        let producers = [
            include_str!("../analysis/classify/flow.rs"),
            include_str!("../analysis/classify/reach.rs"),
            include_str!("../analysis/classify/infection.rs"),
            include_str!("../../../ripr-contract/src/domain/classification.rs"),
        ]
        .map(|source| {
            // Cut at the real test module: producers carry earlier item-level
            // `#[cfg(test)]` attributes that a bare first-match cut would hit.
            source
                .split("#[cfg(test)]\nmod tests {")
                .next()
                .unwrap_or(source)
        })
        .join("\n");
        for prefix in super::SOURCE_TEXT_AFTER_COLON_PREFIXES {
            assert!(
                producers.contains(prefix),
                "no producer emits {prefix:?}; update SOURCE_TEXT_AFTER_COLON_PREFIXES"
            );
        }
    }

    #[test]
    fn rewrites_producer_prose_after_a_label_colon() {
        // Real producer summaries (boundary_pairing.rs, Python static limit):
        // the colon separates a label from producer prose, which is rewritten.
        assert_eq!(
            plain_hover_summary(
                "Discriminator unconfirmed: no admitted discriminating oracle is paired with the owner's boundary call (same_test_pairing_missing); a boundary input and a separate exact oracle do not establish that discriminator"
            ),
            "Check unconfirmed: no admitted discriminating oracle is paired with the owner's boundary call (same_test_pairing_missing); a boundary input and a separate exact oracle do not establish that check"
        );
        assert_eq!(
            plain_hover_summary(
                "Static limit `x`: cannot prove whether the generated cases include the changed discriminator."
            ),
            "Static limit `x`: cannot prove whether the generated cases include the changed check."
        );
        // A Rust path colon is not a label colon.
        assert_eq!(
            plain_hover_summary("std::cmp::max discriminator"),
            "std::cmp::max check"
        );
    }
}
