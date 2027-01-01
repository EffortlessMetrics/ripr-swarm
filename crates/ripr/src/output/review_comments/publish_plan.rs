use crate::agent::loop_commands::display_path;
use crate::analysis::ClassifiedSeam;
use crate::app::agent_brief::{
    AgentBriefResolvedWorkingSet, AgentBriefSelectedSeam, AgentBriefWithheldChangedGap,
    WITHHELD_CHANGED_GAP_REASON, seam_span_contains,
};
use crate::output::agent_seam_packets;
use crate::output::agent_seam_packets::missing_discriminator_records_for as missing_records_for;
use crate::output::evidence_record::{
    actionability_for, cross_language_test_target_unresolved, gap_state_for,
};
use crate::output::gap_decision_ledger::GapRecord;
use crate::output::markdown::code_span;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

use super::digest::outside_changed_lines;
use super::placement::{is_test_like_path, normalize_path_text};
use super::render::gap_record_id;

pub(super) fn review_warnings_json(warnings: &[String]) -> Vec<Value> {
    warnings
        .iter()
        .filter(|warning| !warning.trim().is_empty())
        .map(|warning| json!({ "kind": "other", "message": warning }))
        .collect()
}

pub(super) fn gap_record_cap_suppressed_json(record: &GapRecord) -> Value {
    json!({
        "gap_id": gap_record_id(record),
        "file": record.anchor.as_ref().and_then(|anchor| anchor.file.clone()),
        "line": record.anchor.as_ref().and_then(|anchor| anchor.line),
        "reason": "summary_cap",
        "message": "The PR guidance summary item cap was reached.",
    })
}

pub(super) fn card_gap_state(
    entry: &ClassifiedSeam,
    missing: &[crate::output::agent_seam_packets_legacy::MissingRecord],
) -> &'static str {
    if cross_language_test_target_unresolved(entry) {
        return "static_limitation";
    }
    gap_state_for(entry, &actionability_for(entry, missing))
}

/// Whether the card for `entry` offers a test to add.
pub(super) fn card_is_actionable(entry: &ClassifiedSeam) -> bool {
    card_gap_state(entry, &missing_records_for(entry)) == "actionable"
}

pub(super) fn suppressed_json(
    selected: &AgentBriefSelectedSeam<'_>,
    reason: &str,
    message: &str,
) -> Value {
    let seam = &selected.seam.seam;
    let mut record = json!({
        "seam_id": seam.id().as_str(),
        "file": display_path(seam.file()),
        "line": seam.display_line(),
        "reason": reason,
        "message": message,
    });
    // #21201: a policy hides the gap, not what it is.
    if reason == super::SUPPRESSED_BY_POLICY_REASON {
        record["class"] = json!(selected.seam.class.as_str());
    }
    // #13895: keep the domain-owned canonical gap identity, which survives
    // source movement, so a suppressed gap still matches its reviewed
    // baseline entry instead of reading as resolved.
    if let Some(identity) = crate::analysis::canonical_gap::canonical_gap_identity(selected.seam)
        && let Some(object) = record.as_object_mut()
    {
        object.insert("canonical_gap_id".to_string(), json!(identity.id));
    }
    record
}

/// A changed-scope gap seam the brief withheld as a static limitation
/// (#13892) or as switched off (#21216), in the diff-scoped seam variant of the `suppressed` schema.
pub(super) fn withheld_changed_gap_json(gap: &AgentBriefWithheldChangedGap) -> Value {
    json!({
        "seam_id": gap.seam_id,
        "on_changed_line": gap.on_changed_line,
        "owner": gap.owner,
        "file": display_path(&gap.file),
        "line": gap.line,
        "class": gap.class,
        "reason": gap.reason,
        "message": gap.message,
    })
}

/// A Rust `ripr check` finding of this diff that is not `exposed` and that
/// the check run did not suppress (#20315).
pub(crate) struct CheckOutputOpenFinding {
    id: String,
    canonical_gap_id: Option<String>,
    file: String,
    line: u64,
    class: String,
    owner: Option<String>,
    expression: String,
}

/// Open Rust findings of a `ripr check --json` document (already validated as
/// a consumable producer envelope by the caller). Preview-language findings
/// have their own disclosure (`PREVIEW_NOT_PROJECTED`).
pub(crate) fn check_output_open_findings(document: &Value) -> Vec<CheckOutputOpenFinding> {
    document
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|finding| {
            finding["language"]
                .as_str()
                .is_none_or(|name| name == "rust")
        })
        .filter(|finding| finding["suppressed"] != true && finding["severity"] != "off")
        .filter_map(|finding| {
            let class = finding["classification"].as_str()?;
            if class == "exposed" {
                return None;
            }
            Some(CheckOutputOpenFinding {
                id: finding["id"].as_str()?.to_string(),
                canonical_gap_id: finding["canonical_gap_id"].as_str().map(str::to_string),
                file: normalize_path_text(Path::new(finding["probe"]["file"].as_str()?)),
                line: finding["probe"]["line"].as_u64().filter(|line| *line > 0)?,
                class: class.to_string(),
                owner: finding["canonical_gap"]["owner"]
                    .as_str()
                    .map(str::to_string),
                expression: behavior_text(finding["probe"]["expression"].as_str().unwrap_or("")),
            })
        })
        .collect()
}

/// Source text reduced to the expression it is about: one space between
/// tokens, without the statement words and punctuation around a changed line.
fn behavior_text(source: &str) -> String {
    let joined = source.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = joined
        .trim_end_matches(['{', ';', ',', ' '])
        .trim_start_matches(['}', ' ']);
    for word in ["else ", "if ", "while ", "return "] {
        text = text.strip_prefix(word).unwrap_or(text);
    }
    text.to_string()
}

/// Whether a seam that starts earlier than the finding's line runs across it
/// and is about the finding's expression.
fn spans_finding(
    finding: &CheckOutputOpenFinding,
    file: &str,
    start: usize,
    expression: &str,
) -> bool {
    !finding.expression.is_empty()
        && normalize_path_text(Path::new(file)) == finding.file
        && usize::try_from(finding.line)
            .is_ok_and(|line| seam_span_contains(start, expression, line))
        && behavior_text(expression).contains(&finding.expression)
}

/// `suppressed` rows for the check findings whose changed line no row of this
/// report speaks for, so a finding the seam route did not project cannot
/// vanish (#20315). They grant no repair route and never block.
pub(super) fn unprojected_check_findings_json(
    findings: &[CheckOutputOpenFinding],
    comments: &[Value],
    summary_only: &[Value],
    suppressed: &[Value],
    withheld: &[AgentBriefWithheldChangedGap],
) -> Vec<Value> {
    let at = |row: &Value| {
        let (file, line) = if row["seam"].is_object() {
            (&row["seam"]["file"], &row["seam"]["line"])
        } else {
            (&row["file"], &row["line"])
        };
        Some((
            normalize_path_text(Path::new(file.as_str()?)),
            line.as_u64()?,
        ))
    };
    // A row about unchanged code near the change does not speak for a changed
    // line.
    let covered = comments
        .iter()
        .chain(summary_only)
        .filter(|row| !outside_changed_lines(row))
        .chain(
            suppressed
                .iter()
                .filter(|row| row["on_changed_line"] != false),
        )
        .filter_map(at)
        .collect::<BTreeSet<_>>();
    // A multi-line expression is reported by the line it starts on, while
    // `check` names the changed line inside it. An unrelated row placed on
    // that line does not speak for the finding.
    let spanned = |finding: &CheckOutputOpenFinding| {
        comments
            .iter()
            .chain(summary_only)
            .filter(|row| !outside_changed_lines(row))
            .any(|row| {
                let seam = &row["seam"];
                match (
                    seam["file"].as_str(),
                    seam["line"].as_u64().and_then(|line| line.try_into().ok()),
                    seam["expression"].as_str(),
                ) {
                    (Some(file), Some(line), Some(expression)) => {
                        spans_finding(finding, file, line, expression)
                    }
                    _ => false,
                }
            })
            || withheld.iter().any(|gap| {
                gap.on_changed_line
                    && spans_finding(finding, &display_path(&gap.file), gap.line, &gap.expression)
            })
    };
    findings
        .iter()
        .filter(|finding| {
            !covered.contains(&(finding.file.clone(), finding.line)) && !spanned(finding)
        })
        .map(|finding| {
            let mut row = json!({
                "id": finding.id,
                "file": finding.file,
                "line": finding.line,
                "on_changed_line": true,
                "class": finding.class,
                "reason": WITHHELD_CHANGED_GAP_REASON,
                "message": format!(
                    "`ripr check` reports this changed line as {}, and review guidance has no \
                     entry for it, so no test is suggested here. This is not evidence that the \
                     change is tested; inspect it in the `ripr check` output.",
                    finding.class
                ),
            });
            if let Some(owner) = &finding.owner {
                row["owner"] = json!(owner);
            }
            if let Some(id) = &finding.canonical_gap_id {
                row["canonical_gap_id"] = json!(id);
            }
            row
        })
        .collect()
}

pub(super) fn changed_test_paths(working_set: &AgentBriefResolvedWorkingSet) -> Vec<String> {
    let mut paths = working_set
        .changed_lines
        .iter()
        .filter(|line| is_test_like_path(&line.file))
        .map(|line| normalize_path_text(&line.file))
        .chain(
            working_set
                .changed_tests
                .iter()
                .flat_map(|changes| &changes.files)
                .map(|path| normalize_path_text(path)),
        )
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths
}

/// Changed tests that reach this seam's owner, as `file::name` (#13893).
///
/// The gate keeps a candidate advisory when the PR changed a test that runs
/// the owner. File proximity is not that evidence: the test must be a
/// related test tied to the owner by a relation that establishes reach (the
/// shared [`RelationReason::establishes_reach`] rule, read conservatively as
/// a function owner), and the diff must have touched that test function.
/// Unattributed or unresolved test edits never qualify, and a test name
/// defined more than once in its file must also match by head start line, so
/// the waiver is granted only on positive evidence.
pub(super) fn changed_reaching_tests(
    root: &std::path::Path,
    seam: &ClassifiedSeam,
    test_changes: Option<&crate::analysis::DiffTestChanges>,
) -> Vec<String> {
    let Some(changes) = test_changes else {
        return Vec::new();
    };
    let mut names =
        seam.evidence
            .related_tests
            .iter()
            .filter(|test| test.relation_reason.establishes_reach(true))
            .filter_map(|test| {
                let file = test.file.strip_prefix(root).unwrap_or(&test.file);
                let file_text = normalize_path_text(file);
                let same_file =
                    |changed_file: &std::path::Path| normalize_path_text(changed_file) == file_text;
                // A name defined more than once in the file (for example `checks`
                // in two modules) cannot say which one changed, so it must match
                // the related test's head start line too; otherwise no waiver.
                let ambiguous = changes
                    .ambiguous_names
                    .iter()
                    .any(|(changed_file, name)| name == &test.test_name && same_file(changed_file));
                let touched = if ambiguous {
                    changes
                        .head_functions
                        .iter()
                        .any(|(changed_file, name, start_line)| {
                            name == &test.test_name
                                && *start_line == test.line
                                && same_file(changed_file)
                        })
                } else {
                    changes.functions.iter().any(|(changed_file, name)| {
                        name == &test.test_name && same_file(changed_file)
                    })
                };
                touched.then(|| format!("{file_text}::{}", test.test_name))
            })
            .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

pub(super) fn reason_for(
    selected: &AgentBriefSelectedSeam<'_>,
    gap_state: &str,
    missing: Option<&str>,
    why_not_actionable: Option<&str>,
) -> String {
    // Optional discriminator values do not grant repair authority. Project
    // the same canonical decision that owns the card's typed guidance. This
    // sentence reaches a pull request author as an annotation, so it says
    // what RIPR can do (nothing to add) and why, not which internal state
    // the card is in.
    if gap_state != "actionable" {
        return match (
            why_not_actionable
                .map(|why| why.trim().trim_end_matches('.'))
                .filter(|why| !why.is_empty()),
            gap_state,
        ) {
            (Some(why), _) => format!("RIPR has no test to suggest here: {why}."),
            (None, "static_limitation") => {
                "RIPR has no test to suggest here: it could not follow this change through to a test assertion."
                    .to_string()
            }
            (None, state) => {
                format!("RIPR has no test to suggest here (static evidence state: {state}).")
            }
        };
    }
    if let Some(missing) = missing {
        return format!(
            "Static evidence names missing discriminator {} for this seam.",
            code_span(missing)
        );
    }
    format!(
        "Static evidence class is {}; a focused test can strengthen the named seam.",
        selected.seam.class.as_str()
    )
}

pub(super) fn suggested_test_intent(shape: &agent_seam_packets::AssertionShape) -> &'static str {
    if !shape.is_concrete() {
        return match shape.state() {
            crate::repair_guidance::AssertionState::RequiresObserverSetup => {
                "Establish the named observer before adding an assertion."
            }
            crate::repair_guidance::AssertionState::FixSiteOnly => {
                "Inspect the named fix site; no assertion example is available."
            }
            crate::repair_guidance::AssertionState::VerificationOnly => {
                "Use the verification route; no assertion example is available."
            }
            crate::repair_guidance::AssertionState::Stale => {
                "Refresh the analysis before using assertion guidance."
            }
            crate::repair_guidance::AssertionState::Unresolved => {
                "Inspect the producer-owned seam evidence before designing an assertion."
            }
            crate::repair_guidance::AssertionState::Concrete => {
                "Add one focused discriminator test."
            }
        };
    }
    match shape.kind().map(|kind| kind.as_str()).unwrap_or_default() {
        "exact_error_variant" => "Add an exact error-variant test.",
        "side_effect_observer" => "Add a side-effect observer test.",
        "call_expectation" => "Add a call-observation test.",
        _ => "Add one focused discriminator test.",
    }
}
