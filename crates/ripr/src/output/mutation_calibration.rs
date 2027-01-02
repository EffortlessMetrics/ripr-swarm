//! Render advisory static/runtime calibration reports.
//!
//! `ripr calibrate cargo-mutants` imports already-produced cargo-mutants JSON
//! and joins it to a `repo-exposure-json` snapshot. Runtime mutation
//! vocabulary is intentionally isolated to this calibration report; static
//! RIPR outputs keep their evidence vocabulary.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MUTATION_CALIBRATION_SCHEMA_VERSION: &str = "0.3";

const READABLE_CALIBRATION_SCHEMAS: [&str; 3] = ["0.1", "0.2", MUTATION_CALIBRATION_SCHEMA_VERSION];

/// Totals every calibration producer writes (under `metrics`, or the legacy
/// `summary`); evidence-health reads these names. A totals object without any
/// of them is not calibration output.
const CALIBRATION_TOTALS: [&str; 6] = [
    "mutants_total",
    "matched_total",
    "static_seams_total",
    "static_without_runtime_total",
    "ambiguous_file_line_total",
    "unmatched_mutants_total",
];

/// Check the schema version and totals container used by the calibration producer.
pub(crate) fn check_calibration_context_shape(value: &Value) -> Result<(), String> {
    match value.get("schema_version") {
        Some(Value::String(version))
            if READABLE_CALIBRATION_SCHEMAS.contains(&version.as_str()) => Ok(()),
        Some(found) => {
            let readable = READABLE_CALIBRATION_SCHEMAS.join(", ");
            let mut found = found.to_string();
            if found.len() > 64 {
                let cut = (0..=64)
                    .rev()
                    .find(|i| found.is_char_boundary(*i))
                    .unwrap_or(0);
                found.truncate(cut);
                found.push_str("...");
            }
            Err(format!(
                "has schema_version {found}; supported schemas are {readable}; regenerate it with `ripr calibrate cargo-mutants --mutants-json PATH --repo-exposure-json PATH --format json --out PATH`, then rerun"
            ))
        }
        None => Err(
                "has no schema_version; regenerate it with `ripr calibrate cargo-mutants --mutants-json PATH --repo-exposure-json PATH --format json --out PATH`, then rerun".to_string()),
    }?;
    // A calibration carries its totals under `metrics` (current producers) or
    // the legacy `summary`. The container counts only when it holds at least
    // one calibration total: a gate decision (schema 0.1, `summary` of
    // advisory/blocking counts) and an evidence-health report (schema 0.2,
    // `metrics` of seam counts) must not load as calibration (#16890 review).
    let carries_totals = |section: &str| {
        value
            .get(section)
            .and_then(Value::as_object)
            .is_some_and(|totals| {
                CALIBRATION_TOTALS
                    .iter()
                    .any(|total| totals.contains_key(*total))
            })
    };
    let has_metrics = carries_totals("metrics");
    let has_legacy_summary = carries_totals("summary");
    if !has_metrics && !has_legacy_summary {
        return Err(
            "has no metrics object with calibration totals (such as `mutants_total`); regenerate it with `ripr calibrate cargo-mutants --mutants-json PATH --repo-exposure-json PATH --format json --out PATH`, then rerun".to_string());
    }
    Ok(())
}

const STATIC_WITHOUT_RUNTIME_SAMPLE_LIMIT: usize = 50;
const AGREEMENT_SAMPLE_LIMIT: usize = 50;
const ZERO_MUTANT_RECORDS_ERROR: &str = concat!(
    "0 mutant records recognized in the cargo-mutants JSON; ",
    "expected cargo-mutants outcomes.json or mutants.json. ",
    "An empty array, empty object, or other valid JSON with no mutant records ",
    "is not a successful empty calibration.",
);
const NO_RUNTIME_MUTANTS_IMPORTED: &str = "No runtime mutants were imported.\n";
const ALL_IMPORTED_MUTANTS_MATCHED: &str = "All imported runtime mutants matched a static seam.\n";
const EVERY_STATIC_SEAM_MATCHED: &str =
    "Every static seam matched at least one runtime mutant in the imported data.\n";

mod outcome_records;

use outcome_records::parse_mutation_outcomes_json;

/// One imported cargo-mutants outcome. Shared by `ripr calibrate cargo-mutants`
/// and `cargo xtask mutation-calibration` so those entry points cannot drift.
///
/// Additive location fields (`span`, `span_conflict`) are the join inputs
/// `ripr calibrate cargo-mutants` already used internally after #5580. They
/// do not change that command's JSON or markdown; they exist so xtask can
/// call [`join_cargo_mutants_location`] instead of a file/line-only copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CargoMutantsOutcomeRecord {
    pub mutant_id: Option<String>,
    pub seam_id: Option<String>,
    pub file: Option<String>,
    pub line: Option<usize>,
    /// Complete mutated range when the importer could retain one.
    pub span: Option<CargoMutantsRuntimeSpan>,
    /// Set when merged duplicates disagreed on span, file, or line.
    pub span_conflict: bool,
    pub mutation_operator: String,
    pub runtime_outcome: String,
    pub duration: Option<String>,
    pub test_command: Option<String>,
}

/// A runtime mutant's complete source range as 1-based `(line, character
/// column)` positions with an exclusive `end`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CargoMutantsRuntimeSpan {
    pub start: (usize, usize),
    pub end: (usize, usize),
}

/// Static seam geometry consumed by [`join_cargo_mutants_location`].
///
/// `column`, `end_line`, and `end_column` are required together for a
/// complete span; missing any of them keeps the seam line-only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CargoMutantsSeamLocation {
    pub file: String,
    pub line: usize,
    pub column: Option<usize>,
    pub end_line: Option<usize>,
    pub end_column: Option<usize>,
}

/// Location-join result used by `ripr calibrate cargo-mutants` and
/// `cargo xtask mutation-calibration`. Indices refer to the seam slice
/// passed to [`join_cargo_mutants_location`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CargoMutantsLocationJoin {
    Matched(&'static str, usize),
    /// Several seams share the mutant's line and no span decides between
    /// them.
    AmbiguousFileLine(Vec<usize>),
    /// Several seam spans contain the mutant and none is strictly inside the
    /// others: equal or crossing ranges.
    AmbiguousSpanOverlap(Vec<usize>),
    Unmatched(&'static str),
}

/// Parse cargo-mutants JSON (a file body or a combined `mutants.out` array)
/// using the product importer.
pub fn parse_cargo_mutants_outcomes_json(
    json: &str,
) -> Result<Vec<CargoMutantsOutcomeRecord>, String> {
    Ok(parse_mutation_outcomes_json(json)?
        .into_iter()
        .map(CargoMutantsOutcomeRecord::from)
        .collect())
}

impl From<MutationOutcomeRecord> for CargoMutantsOutcomeRecord {
    fn from(record: MutationOutcomeRecord) -> Self {
        Self {
            mutant_id: record.mutant_id,
            seam_id: record.seam_id,
            file: record.file,
            line: record.line,
            span: record.span,
            span_conflict: record.span_conflict,
            mutation_operator: record.mutation_operator,
            runtime_outcome: record.runtime_outcome,
            duration: record.duration,
            test_command: record.test_command,
        }
    }
}

impl From<&StaticSeamRecord> for CargoMutantsSeamLocation {
    fn from(seam: &StaticSeamRecord) -> Self {
        Self {
            file: seam.file.clone(),
            line: seam.line,
            column: seam.column,
            end_line: seam.end_line,
            end_column: seam.end_column,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StaticSeamRecord {
    seam_id: String,
    seam_kind: String,
    file: String,
    line: usize,
    column: Option<usize>,
    end_line: Option<usize>,
    end_column: Option<usize>,
    seam_grip_class: String,
    oracle_kind: String,
    oracle_strength: String,
    observed_values: Vec<String>,
    missing_discriminators: Vec<String>,
}

type RuntimeSpan = CargoMutantsRuntimeSpan;

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutationOutcomeRecord {
    mutant_id: Option<String>,
    seam_id: Option<String>,
    file: Option<String>,
    line: Option<usize>,
    span: Option<RuntimeSpan>,
    /// Set when merged duplicates of this mutant disagreed on complete span,
    /// file or line; the span is then dropped rather than choosing one.
    span_conflict: bool,
    mutation_operator: String,
    runtime_outcome: String,
    duration: Option<String>,
    test_command: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MutationCalibrationReport {
    static_seams_total: usize,
    mutants_total: usize,
    agreement: MutationCalibrationAgreement,
    precision_notes: Vec<String>,
    missed_runtime_signals: Vec<MutationCalibrationRuntimeSignal>,
    missed_runtime_signals_total: usize,
    static_only_findings: Vec<MutationCalibrationStaticOnlyFinding>,
    static_only_findings_total: usize,
    matched: Vec<MutationCalibrationMatch>,
    ambiguous_file_line: Vec<AmbiguousMutationCalibrationMatch>,
    ambiguous_span_overlap: Vec<AmbiguousMutationCalibrationMatch>,
    unmatched_mutants: Vec<UnmatchedMutation>,
    static_without_runtime: Vec<StaticSeamRecord>,
    /// Artifact identity carried in-band so an `--out` report stays
    /// self-describing after the stderr disclosure is gone (#8753).
    provenance: CalibrationProvenance,
}

/// Which repository head each input artifact reports, when it reports one.
///
/// cargo-mutants `outcomes.json` usually carries no head at all, so the
/// common case is a repo-exposure snapshot head with `mutants_head: None`.
/// A directory import combines `outcomes.json` and `mutants.json` before
/// joining; when those members record more than one distinct head, no
/// single mutants subject can be named and the heads are kept in
/// `mutants_head_conflict` instead. The verdict string is rendered in both
/// md and JSON so a saved report never silently inherits a foreign
/// subject's authority (#7449, #8753).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CalibrationProvenance {
    repo_exposure_head: Option<String>,
    mutants_head: Option<String>,
    /// Every distinct head the cargo-mutants inputs recorded when they
    /// disagree with each other; empty when they agree (or record no head).
    mutants_head_conflict: Vec<String>,
}

impl CalibrationProvenance {
    fn verdict(&self) -> &'static str {
        if !self.mutants_head_conflict.is_empty() {
            return "conflicting_mutants_heads";
        }
        match (&self.repo_exposure_head, &self.mutants_head) {
            (Some(snapshot), Some(mutants)) if snapshot == mutants => "same_head",
            (Some(_), Some(_)) => "different_heads",
            (Some(_), None) => "only_repo_exposure_head",
            (None, Some(_)) => "only_mutants_head",
            (None, None) => "no_head_recorded",
        }
    }

    fn json(&self) -> Value {
        let mut value = serde_json::json!({
            "repo_exposure_head": self.repo_exposure_head,
            "mutants_head": self.mutants_head,
            "verdict": self.verdict(),
            "disclosure": self.disclosure_sentence(),
        });
        // Keep the conflict list conditional: agreeing or headless inputs
        // must not appear to have conflicting subjects.
        if !self.mutants_head_conflict.is_empty() {
            value["mutants_head_conflict"] =
                serde_json::Value::from(self.mutants_head_conflict.clone());
        }
        value
    }

    /// Full join qualification shared by stderr and both saved surfaces.
    fn disclosure_sentence(&self) -> String {
        if !self.mutants_head_conflict.is_empty() {
            let snapshot = self.repo_exposure_head.as_deref().map_or_else(
                || "the repo-exposure snapshot does not carry a head SHA; ".to_string(),
                |head| format!("the repo-exposure snapshot reports repository head {head}; "),
            );
            return format!(
                "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; {snapshot}the cargo-mutants directory members report conflicting repository heads ({}), so this import does not establish a single mutants subject; ensure both artifacts are from the same repository and adjacent commits.",
                self.mutants_head_conflict.join(", ")
            );
        }
        match (self.repo_exposure_head.as_deref(), self.mutants_head.as_deref()) {
            (Some(snapshot_head), Some(mutants_head)) if snapshot_head == mutants_head => format!(
                "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; both artifacts report repository head {snapshot_head}, so they are from the same commit (the working tree may still differ between them)."
            ),
            (Some(snapshot_head), Some(mutants_head)) => format!(
                "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; the artifacts report different repository heads (repo-exposure {snapshot_head}, cargo-mutants {mutants_head}), so matched rows may describe a different subject than the static snapshot."
            ),
            (Some(snapshot_head), None) => format!(
                "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; the repo-exposure snapshot reports repository head {snapshot_head}, so the join assumes that subject. The cargo-mutants JSON does not carry a head SHA, so ensure the mutants were produced from the same repository and adjacent commits."
            ),
            (None, Some(mutants_head)) => format!(
                "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; the cargo-mutants JSON reports repository head {mutants_head}, but the repo-exposure snapshot does not carry a head SHA, so ensure both artifacts are from the same repository and adjacent commits."
            ),
            (None, None) => "ripr calibrate cargo-mutants: join matches by seam_id, span containment, or file/line; at least one of the repo-exposure / cargo-mutants artifacts does not carry a head SHA, so ensure both artifacts are from the same repository and adjacent commits.".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct MutationCalibrationAgreement {
    static_gap_and_runtime_signal: usize,
    static_gap_without_runtime_signal: usize,
    runtime_signal_without_static_gap: usize,
    static_clean_and_runtime_clean: usize,
    runtime_inconclusive: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutationCalibrationRuntimeSignal {
    runtime: MutationOutcomeRecord,
    static_seam: Option<StaticSeamRecord>,
    confidence_label: &'static str,
    reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutationCalibrationStaticOnlyFinding {
    seam: StaticSeamRecord,
    confidence_label: &'static str,
    reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutationCalibrationMatch {
    join_method: &'static str,
    seam: StaticSeamRecord,
    mutation: MutationOutcomeRecord,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AmbiguousMutationCalibrationMatch {
    mutation: MutationOutcomeRecord,
    candidates: Vec<StaticSeamRecord>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct UnmatchedMutation {
    mutation: MutationOutcomeRecord,
    reason: &'static str,
    /// For `no_containing_seam`: the spanned seams starting on the record's
    /// line, so the refused same-line join can be checked from the report.
    line_seams: Vec<StaticSeamRecord>,
}

pub(crate) fn mutation_calibration_report_from_json(
    repo_exposure_json: &str,
    mutants_json: &str,
) -> Result<MutationCalibrationReport, String> {
    let static_seams = parse_repo_exposure_static_seams(repo_exposure_json)?;
    let runtime_mutants =
        require_imported_runtime_mutants(parse_mutation_outcomes_json(mutants_json)?)?;
    let mut report = build_mutation_calibration_report(static_seams, runtime_mutants);
    report.provenance = calibration_provenance(repo_exposure_json, mutants_json);
    Ok(report)
}

/// Provenance from the two input artifacts. The mutants side is read with
/// the array-aware detail reader because a directory import arrives as the
/// combined `outcomes.json` + `mutants.json` array: the member heads decide
/// the verdict, and disagreeing members are disclosed as a conflict rather
/// than misread as "no head recorded".
fn calibration_provenance(repo_exposure_json: &str, mutants_json: &str) -> CalibrationProvenance {
    let mutants_head = crate::output::outcome::snapshot_repository_head_detail(mutants_json);
    let mut provenance = CalibrationProvenance {
        repo_exposure_head: crate::output::outcome::snapshot_repository_head(repo_exposure_json),
        ..CalibrationProvenance::default()
    };
    match mutants_head {
        crate::output::outcome::SnapshotRepositoryHead::Absent => {}
        crate::output::outcome::SnapshotRepositoryHead::Unique(head) => {
            provenance.mutants_head = Some(head);
        }
        crate::output::outcome::SnapshotRepositoryHead::Conflicting(heads) => {
            provenance.mutants_head_conflict = heads;
        }
    }
    provenance
}

impl MutationCalibrationReport {
    pub(crate) fn head_provenance_disclosure(&self) -> String {
        self.provenance.disclosure_sentence()
    }
}

#[cfg(test)]
pub(crate) fn calibrate_head_provenance_disclosure(
    repo_exposure_json: &str,
    mutants_json: &str,
) -> String {
    calibration_provenance(repo_exposure_json, mutants_json).disclosure_sentence()
}

fn require_imported_runtime_mutants(
    records: Vec<MutationOutcomeRecord>,
) -> Result<Vec<MutationOutcomeRecord>, String> {
    if records.is_empty() {
        // Fail closed: a wrong-shaped or empty import is indistinguishable
        // from a genuine all-matched calibration if it still exits 0 and
        // renders "All imported runtime mutants matched a static seam."
        Err(ZERO_MUTANT_RECORDS_ERROR.to_string())
    } else {
        Ok(records)
    }
}

pub(crate) fn render_mutation_calibration_json(
    report: &MutationCalibrationReport,
) -> Result<String, String> {
    let value = serde_json::json!({
        "schema_version": MUTATION_CALIBRATION_SCHEMA_VERSION,
        "scope": "repo",
        "status": "advisory",
        "provenance": report.provenance.json(),
        "how_to_read": agreement_how_to_read_json(),
        "metrics": {
            "static_seams_total": report.static_seams_total,
            "mutants_total": report.mutants_total,
            "matched_total": report.matched.len(),
            "ambiguous_file_line_total": report.ambiguous_file_line.len(),
            "ambiguous_span_overlap_total": report.ambiguous_span_overlap.len(),
            "unmatched_mutants_total": report.unmatched_mutants.len(),
            "unmatched_reason_counts": unmatched_reason_counts(report),
            "static_without_runtime_total": report.static_without_runtime.len(),
            "runtime_outcome_counts": runtime_outcome_counts(report),
            "join_method_counts": join_method_counts(report),
        },
        "agreement": mutation_calibration_agreement_json(&report.agreement),
        "precision_notes": &report.precision_notes,
        "missed_runtime_signals": report
            .missed_runtime_signals
            .iter()
            .map(mutation_calibration_runtime_signal_json)
            .collect::<Vec<_>>(),
        "static_only_findings": report
            .static_only_findings
            .iter()
            .map(mutation_calibration_static_only_json)
            .collect::<Vec<_>>(),
        "matches": report
            .matched
            .iter()
            .map(mutation_calibration_match_json)
            .collect::<Vec<_>>(),
        "ambiguous_file_line_matches": report
            .ambiguous_file_line
            .iter()
            .map(ambiguous_mutation_calibration_match_json)
            .collect::<Vec<_>>(),
        "ambiguous_span_overlap_matches": report
            .ambiguous_span_overlap
            .iter()
            .map(ambiguous_mutation_calibration_match_json)
            .collect::<Vec<_>>(),
        "unmatched_mutants": report
            .unmatched_mutants
            .iter()
            .map(unmatched_mutation_json)
            .collect::<Vec<_>>(),
        "static_without_runtime_sample": report
            .static_without_runtime
            .iter()
            .take(STATIC_WITHOUT_RUNTIME_SAMPLE_LIMIT)
            .map(static_seam_json)
            .collect::<Vec<_>>(),
    });
    super::json::render_pretty_with_newline(&value, "mutation calibration")
}

pub(crate) fn render_mutation_calibration_md(report: &MutationCalibrationReport) -> String {
    let mut out = String::new();
    out.push_str("# ripr mutation calibration report\n\n");
    out.push_str("Status: advisory\n\n");
    out.push_str(
        "This report joins static seam evidence to supplied cargo-mutants runtime data. \
         Runtime outcome vocabulary in this report comes from that runtime data; static \
         ripr reports continue to use audit vocabulary only.\n\n",
    );
    out.push_str("## Provenance\n\n");
    out.push_str(&report.head_provenance_disclosure());
    out.push_str("\n\n");
    out.push_str("## Summary\n\n");
    out.push_str("| Metric | Count |\n| --- | ---: |\n");
    out.push_str(&format!(
        "| static_seams_total | {} |\n",
        report.static_seams_total
    ));
    out.push_str(&format!("| mutants_total | {} |\n", report.mutants_total));
    out.push_str(&format!("| matched_total | {} |\n", report.matched.len()));
    out.push_str(&format!(
        "| ambiguous_file_line_total | {} |\n",
        report.ambiguous_file_line.len()
    ));
    out.push_str(&format!(
        "| ambiguous_span_overlap_total | {} |\n",
        report.ambiguous_span_overlap.len()
    ));
    out.push_str(&format!(
        "| unmatched_mutants_total | {} |\n",
        report.unmatched_mutants.len()
    ));
    out.push_str(&format!(
        "| static_without_runtime_total | {} |\n",
        report.static_without_runtime.len()
    ));
    if let Some(note) = no_observed_runtime_outcome_note(report) {
        out.push_str("\nNote: ");
        out.push_str(&note);
        out.push_str(".\n");
    }

    out.push_str("\n## Static/runtime agreement\n\n");
    out.push_str("How to read this table: a **static gap** is a static seam whose grip class is outside the \
                  strong set `strongly_gripped` / `intentional` / `suppressed` (for example `ungripped` or \
                  `weakly_gripped`). A **runtime gap signal** is an imported cargo-mutants outcome the runtime \
                  failed to catch (`missed`, `survived`, `not_caught`, `uncaught`); a **runtime clean signal** \
                  is one it caught (`caught`, `timeout`).\n\n");
    let guide = agreement_how_to_read();
    for bucket in AGREEMENT_GUIDE_ORDER {
        if let Some(text) = guide.get(bucket) {
            out.push_str(&format!("- `{bucket}`: {text}\n"));
        }
    }
    out.push_str("\n| Agreement bucket | Count |\n| --- | ---: |\n");
    out.push_str(&format!(
        "| static_gap_and_runtime_signal | {} |\n",
        report.agreement.static_gap_and_runtime_signal
    ));
    out.push_str(&format!(
        "| static_gap_without_runtime_signal | {} |\n",
        report.agreement.static_gap_without_runtime_signal
    ));
    out.push_str(&format!(
        "| runtime_signal_without_static_gap | {} |\n",
        report.agreement.runtime_signal_without_static_gap
    ));
    out.push_str(&format!(
        "| static_clean_and_runtime_clean | {} |\n",
        report.agreement.static_clean_and_runtime_clean
    ));
    out.push_str(&format!(
        "| runtime_inconclusive | {} |\n",
        report.agreement.runtime_inconclusive
    ));

    out.push_str("\nPrecision notes:\n\n");
    for note in &report.precision_notes {
        out.push_str(&format!("- {}\n", md_cell(note)));
    }

    out.push_str("\n### Runtime signals without static gaps\n\n");
    if report.missed_runtime_signals.is_empty() {
        out.push_str("No imported runtime gap signals lacked a matching static gap.\n");
    } else {
        push_agreement_sample_note(
            &mut out,
            report.missed_runtime_signals.len(),
            report.missed_runtime_signals_total,
        );
        out.push_str("| Runtime mutant | Location | Runtime outcome | Static class | Confidence label | Reason |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- |\n");
        for record in &report.missed_runtime_signals {
            let mutant = record.runtime.mutant_id.as_deref().unwrap_or("unknown");
            let location = mutation_location_label(&record.runtime);
            let static_class = record
                .static_seam
                .as_ref()
                .map(|seam| seam.seam_grip_class.as_str())
                .unwrap_or("unmatched");
            out.push_str(&format!(
                "| {} | {} | {} | {} | `{}` | {} |\n",
                md_code(mutant),
                md_cell(&location),
                md_cell(&record.runtime.runtime_outcome),
                md_code(static_class),
                record.confidence_label,
                md_cell(&record.reason)
            ));
        }
    }

    out.push_str("\n### Static gaps without runtime signals\n\n");
    if report.static_only_findings.is_empty() {
        out.push_str("No static gap seams lacked a runtime gap signal in this import.\n");
    } else {
        push_agreement_sample_note(
            &mut out,
            report.static_only_findings.len(),
            report.static_only_findings_total,
        );
        out.push_str("| Seam | Class | Location | Confidence label | Reason |\n");
        out.push_str("| --- | --- | --- | --- | --- |\n");
        for record in &report.static_only_findings {
            let location = format!("{}:{}", record.seam.file, record.seam.line);
            out.push_str(&format!(
                "| {} | {} | {} | `{}` | {} |\n",
                md_code(&record.seam.seam_id),
                md_code(&record.seam.seam_grip_class),
                md_cell(&location),
                record.confidence_label,
                md_cell(&record.reason)
            ));
        }
    }

    out.push_str("\n## Runtime Outcome Counts\n\n");
    out.push_str("| Runtime outcome | Count |\n| --- | ---: |\n");
    let counts = runtime_outcome_counts(report);
    if counts.is_empty() {
        out.push_str("| none | 0 |\n");
    } else {
        for (outcome, count) in counts {
            out.push_str(&format!("| {} | {} |\n", md_cell(&outcome), count));
        }
    }

    out.push_str("\n## Matched Mutants\n\n");
    if report.matched.is_empty() {
        if report.mutants_total == 0 {
            out.push_str(NO_RUNTIME_MUTANTS_IMPORTED);
        } else {
            out.push_str("No runtime mutants matched static seams.\n");
        }
    } else {
        out.push_str("| Seam | Class | Oracle | Mutation operator | Runtime outcome | Join | Confidence label |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
        for record in &report.matched {
            out.push_str(&format!(
                "| {} | {} | {}/{} | {} | {} | `{}` | `{}` |\n",
                md_code(&record.seam.seam_id),
                md_code(&record.seam.seam_grip_class),
                md_code(&record.seam.oracle_kind),
                md_code(&record.seam.oracle_strength),
                md_cell(&record.mutation.mutation_operator),
                md_cell(&record.mutation.runtime_outcome),
                record.join_method,
                confidence_label_for_match(record)
            ));
        }
    }

    out.push_str("\n## Ambiguous File/Line Matches\n\n");
    push_ambiguous_md(
        &mut out,
        &report.ambiguous_file_line,
        "No line-only runtime mutants matched multiple static seams.\n",
    );

    out.push_str("\n## Ambiguous Span Overlaps\n\n");
    push_ambiguous_md(
        &mut out,
        &report.ambiguous_span_overlap,
        "No runtime mutant span was contained by equal or crossing innermost seam spans.\n",
    );

    out.push_str("\n## Unmatched Runtime Mutants\n\n");
    if report.unmatched_mutants.is_empty() {
        if report.mutants_total == 0 {
            out.push_str(NO_RUNTIME_MUTANTS_IMPORTED);
        } else {
            out.push_str(ALL_IMPORTED_MUTANTS_MATCHED);
        }
    } else {
        out.push_str(
            "| Location | Mutation operator | Runtime outcome | Reason | Test command |\n",
        );
        out.push_str("| --- | --- | --- | --- | --- |\n");
        for unmatched in &report.unmatched_mutants {
            let record = &unmatched.mutation;
            let location = mutation_location_label(record);
            let command = record.test_command.as_deref().unwrap_or("unknown");
            out.push_str(&format!(
                "| {} | {} | {} | `{}` | {} |\n",
                md_cell(&location),
                md_cell(&record.mutation_operator),
                md_cell(&record.runtime_outcome),
                unmatched.reason,
                md_cell(command)
            ));
        }
    }

    out.push_str("\n## Static Seams Without Runtime Data\n\n");
    if report.static_without_runtime.is_empty() {
        if report.mutants_total == 0 {
            out.push_str(NO_RUNTIME_MUTANTS_IMPORTED);
        } else {
            out.push_str(EVERY_STATIC_SEAM_MATCHED);
        }
    } else {
        out.push_str(
            "Sample only; see JSON `static_without_runtime_total` for the full count.\n\n",
        );
        out.push_str("| Seam | Kind | Class | Location | Confidence label |\n");
        out.push_str("| --- | --- | --- | --- | --- |\n");
        for seam in report
            .static_without_runtime
            .iter()
            .take(STATIC_WITHOUT_RUNTIME_SAMPLE_LIMIT)
        {
            out.push_str(&format!(
                "| {} | {} | {} | {}:{} | `no_runtime_data` |\n",
                md_code(&seam.seam_id),
                md_code(&seam.seam_kind),
                md_code(&seam.seam_grip_class),
                md_cell(&seam.file),
                seam.line
            ));
        }
    }

    out
}

fn parse_repo_exposure_static_seams(json: &str) -> Result<Vec<StaticSeamRecord>, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|err| {
        format!(
            "repo exposure input is not valid JSON ({err}); pass a file written by `ripr check --format repo-exposure-json`"
        )
    })?;
    let seams = value
        .get("seams")
        .and_then(Value::as_array)
        .ok_or_else(|| "repo exposure JSON is missing `seams` array; pass a file written by `ripr check --format repo-exposure-json`".to_string())?;
    // #23777: a seam-file snapshot holds one file's seams and reads complete.
    crate::output::repo_exposure::require_repo_scope(
        &value,
        "mutants in every other file would read as unmatched",
    )?;
    // #12108: a byte-bounded pilot file lists only some seams, so mutants on
    // the cut seams would be counted as unmatched. Refuse it.
    let cut = crate::output::repo_exposure::seam_limit_cut_controls(&value);
    if crate::output::repo_exposure::is_byte_bounded_repo_exposure(&value) {
        if !cut.is_empty() {
            // #12226: cut both ways; name every control in this first refusal.
            let controls = crate::output::repo_exposure::byte_and_seam_cut_controls(&cut);
            return Err(format!(
                "repo exposure JSON is a byte-bounded and seam-limited `ripr pilot` file (seams[] cut by {}), so cut seams would read as unmatched mutants; {}",
                controls.join(" and "),
                crate::output::repo_exposure::seam_limit_cut_repair(&controls)
            ));
        }
        return Err(
            "repo exposure JSON is a byte-bounded `ripr pilot` file (seams[] cut to RIPR_PILOT_REPO_EXPOSURE_BYTES), so cut seams would read as unmatched mutants; rerun `ripr pilot` with RIPR_PILOT_REPO_EXPOSURE_BYTES=0, or produce the file with `ripr check --format repo-exposure-json`, then calibrate".to_string(),
        );
    }
    // #12150: a seam-capped file is a prefix of the inventory; same class.
    if !cut.is_empty() {
        return Err(format!(
            "repo exposure JSON is a seam-limited file (seams[] cut by {}), so cut seams would read as unmatched mutants; {}",
            cut.join(" and "),
            crate::output::repo_exposure::seam_limit_cut_repair(&cut)
        ));
    }

    let mut records = Vec::new();
    for seam in seams {
        let seam_id = required_json_string(seam, "seam_id")?;
        let seam_kind = required_json_string(seam, "kind")?;
        let file = normalize_report_path(&required_json_string(seam, "file")?);
        let line = required_json_usize(seam, "line")?;
        let column = seam.get("column").and_then(json_scalar_as_usize);
        let end_line = seam.get("end_line").and_then(json_scalar_as_usize);
        let end_column = seam.get("end_column").and_then(json_scalar_as_usize);
        let seam_grip_class = required_json_string(seam, "grip_class")?;
        let (oracle_kind, oracle_strength) = strongest_related_oracle(seam);
        records.push(StaticSeamRecord {
            seam_id,
            seam_kind,
            file,
            line,
            column,
            end_line,
            end_column,
            seam_grip_class,
            oracle_kind,
            oracle_strength,
            observed_values: string_array_field(seam, "observed_values"),
            missing_discriminators: missing_discriminator_strings(seam),
        });
    }
    Ok(records)
}

fn build_mutation_calibration_report(
    static_seams: Vec<StaticSeamRecord>,
    runtime_mutants: Vec<MutationOutcomeRecord>,
) -> MutationCalibrationReport {
    let mut static_by_id: BTreeMap<String, usize> = BTreeMap::new();
    let mut static_by_line: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
    let mut spanned_by_file: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let seam_locations = static_seams
        .iter()
        .map(CargoMutantsSeamLocation::from)
        .collect::<Vec<_>>();
    for (idx, seam) in static_seams.iter().enumerate() {
        static_by_id.insert(seam.seam_id.clone(), idx);
        static_by_line
            .entry((normalize_report_path(&seam.file), seam.line))
            .or_default()
            .push(idx);
        if seam_span(&seam_locations[idx]).is_some() {
            spanned_by_file
                .entry(normalize_report_path(&seam.file))
                .or_default()
                .push(idx);
        }
    }

    let mut matched_static_ids = BTreeSet::new();
    let mut ambiguous_static_ids = BTreeSet::new();
    let mut matched = Vec::new();
    let mut ambiguous_file_line = Vec::new();
    let mut ambiguous_span_overlap = Vec::new();
    let mut unmatched_mutants = Vec::new();

    for mutation in runtime_mutants {
        let by_seam_id = mutation
            .seam_id
            .as_ref()
            .and_then(|seam_id| static_by_id.get(seam_id).copied())
            .map(|idx| LocationJoin::Matched("seam_id", idx));
        let seam_match = by_seam_id.unwrap_or_else(|| {
            location_join_indexed(
                &seam_locations,
                &static_by_line,
                &spanned_by_file,
                mutation.file.as_deref(),
                mutation.line,
                mutation.span,
                mutation.span_conflict,
            )
        });

        let (bucket, candidates) = match seam_match {
            LocationJoin::Matched(join_method, idx) => {
                let seam = static_seams[idx].clone();
                matched_static_ids.insert(seam.seam_id.clone());
                matched.push(MutationCalibrationMatch {
                    join_method,
                    seam,
                    mutation,
                });
                continue;
            }
            LocationJoin::Unmatched(reason) => {
                let mut line_seams = if reason == UNMATCHED_NO_CONTAINING_SEAM {
                    mutation
                        .file
                        .as_deref()
                        .map(normalize_report_path)
                        .zip(mutation.line)
                        .and_then(|key| static_by_line.get(&key))
                        .into_iter()
                        .flatten()
                        .map(|idx| static_seams[*idx].clone())
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                line_seams.sort_by(|left, right| {
                    candidate_order_key(left).cmp(&candidate_order_key(right))
                });
                unmatched_mutants.push(UnmatchedMutation {
                    mutation,
                    reason,
                    line_seams,
                });
                continue;
            }
            LocationJoin::AmbiguousFileLine(candidates) => (&mut ambiguous_file_line, candidates),
            LocationJoin::AmbiguousSpanOverlap(candidates) => {
                (&mut ambiguous_span_overlap, candidates)
            }
        };
        let mut candidates = candidates
            .iter()
            .map(|idx| {
                let seam = static_seams[*idx].clone();
                ambiguous_static_ids.insert(seam.seam_id.clone());
                seam
            })
            .collect::<Vec<_>>();
        // Candidate order follows source geometry and seam identity, never
        // snapshot order, so the evidence is stable across inputs.
        candidates
            .sort_by(|left, right| candidate_order_key(left).cmp(&candidate_order_key(right)));
        bucket.push(AmbiguousMutationCalibrationMatch {
            mutation,
            candidates,
        });
    }

    let static_without_runtime = static_seams
        .iter()
        .filter(|seam| {
            !matched_static_ids.contains(&seam.seam_id)
                && !ambiguous_static_ids.contains(&seam.seam_id)
        })
        .cloned()
        .collect::<Vec<_>>();

    let (agreement, precision_notes, mut missed_runtime_signals, mut static_only_findings) =
        mutation_calibration_agreement(
            &static_seams,
            &matched,
            ambiguous_file_line.iter().chain(&ambiguous_span_overlap),
            &unmatched_mutants,
        );
    let missed_runtime_signals_total = missed_runtime_signals.len();
    let static_only_findings_total = static_only_findings.len();
    missed_runtime_signals.truncate(AGREEMENT_SAMPLE_LIMIT);
    static_only_findings.truncate(AGREEMENT_SAMPLE_LIMIT);

    let mut report = MutationCalibrationReport {
        static_seams_total: static_seams.len(),
        mutants_total: matched.len()
            + ambiguous_file_line.len()
            + ambiguous_span_overlap.len()
            + unmatched_mutants.len(),
        agreement,
        precision_notes,
        missed_runtime_signals,
        missed_runtime_signals_total,
        static_only_findings,
        static_only_findings_total,
        matched,
        ambiguous_file_line,
        ambiguous_span_overlap,
        unmatched_mutants,
        static_without_runtime,
        provenance: CalibrationProvenance::default(),
    };
    if let Some(note) = no_observed_runtime_outcome_note(&report) {
        report.precision_notes.push(note);
    }
    let unmatched_gap_signals = report
        .unmatched_mutants
        .iter()
        .filter(|unmatched| runtime_gap_signal(&unmatched.mutation.runtime_outcome))
        .count();
    if unmatched_gap_signals > 0 {
        report.precision_notes.push(format!(
            "`runtime_signal_without_static_gap` includes {unmatched_gap_signals} unmatched gap-signal record{} also counted in `unmatched_mutants_total`",
            if unmatched_gap_signals == 1 { "" } else { "s" }
        ));
    }
    report
}

fn candidate_order_key(seam: &StaticSeamRecord) -> (usize, usize, usize, usize, &str) {
    (
        seam.line,
        seam.column.unwrap_or(0),
        seam.end_line.unwrap_or(0),
        seam.end_column.unwrap_or(0),
        seam.seam_id.as_str(),
    )
}

type LocationJoin = CargoMutantsLocationJoin;

/// Unmatched reason: the runtime record names no file or no line.
const UNMATCHED_NO_LOCATION: &str = "no_location";
/// Unmatched reason: merged duplicates of the record disagreed on complete
/// span, file or line, so its location is untrusted and only a `seam_id`
/// joins it.
const UNMATCHED_CONFLICTING_LOCATION: &str = "conflicting_runtime_location";
/// Unmatched reason: no static seam starts on the runtime record's line and
/// no seam span is available to compare against.
const UNMATCHED_NO_SEAM_ON_LINE: &str = "no_seam_on_line";
/// Unmatched reason: the mutant span and the file's seam spans are complete
/// and no seam span contains the mutant.
const UNMATCHED_NO_CONTAINING_SEAM: &str = "no_containing_seam";

/// Join a runtime mutant to a static seam by location.
///
/// Precedence after an explicit `seam_id`:
///
/// 1. Span containment. When the mutant carries a complete span, every seam
///    in the same file with a complete span is a candidate when its half-open
///    range contains the mutated range, whatever line the seam starts on.
///    The unique innermost candidate (strictly inside every other) joins as
///    `span_containment`. Equal or crossing innermost ranges are a true
///    overlap and stay ambiguous; source order, length and ID never break
///    the tie. Span-less seams do not compete with a containment match.
/// 2. Line fallback. With no containing span, seams without a span (match
///    keyword shapes, legacy arms from snapshots older than 0.5, or other
///    entries from snapshots older than `repo-exposure-json` 0.4) on the
///    mutant's start line join by `file_line`, unique or ambiguous. A mutant
///    without a complete span uses this fallback over every seam on its line.
/// 3. Otherwise the mutant is unmatched. When the file has seam spans that
///    could have contained it, the reason is `no_containing_seam`: a seam
///    that merely starts on the same line is never joined.
pub fn join_cargo_mutants_location(
    mutation: &CargoMutantsOutcomeRecord,
    seams: &[CargoMutantsSeamLocation],
) -> CargoMutantsLocationJoin {
    let mut static_by_line: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
    let mut spanned_by_file: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, seam) in seams.iter().enumerate() {
        static_by_line
            .entry((normalize_report_path(&seam.file), seam.line))
            .or_default()
            .push(idx);
        if seam_span(seam).is_some() {
            spanned_by_file
                .entry(normalize_report_path(&seam.file))
                .or_default()
                .push(idx);
        }
    }
    location_join_indexed(
        seams,
        &static_by_line,
        &spanned_by_file,
        mutation.file.as_deref(),
        mutation.line,
        mutation.span,
        mutation.span_conflict,
    )
}

fn location_join_indexed(
    seams: &[CargoMutantsSeamLocation],
    static_by_line: &BTreeMap<(String, usize), Vec<usize>>,
    spanned_by_file: &BTreeMap<String, Vec<usize>>,
    file: Option<&str>,
    line: Option<usize>,
    span: Option<RuntimeSpan>,
    span_conflict: bool,
) -> LocationJoin {
    if span_conflict {
        return LocationJoin::Unmatched(UNMATCHED_CONFLICTING_LOCATION);
    }
    let (Some(file), Some(line)) = (file.map(normalize_report_path), line) else {
        return LocationJoin::Unmatched(UNMATCHED_NO_LOCATION);
    };
    let same_line = static_by_line
        .get(&(file.clone(), line))
        .map(Vec::as_slice)
        .unwrap_or_default();

    let Some(mutant_span) = span else {
        return file_line_join(same_line, UNMATCHED_NO_SEAM_ON_LINE);
    };

    let spanned = spanned_by_file
        .get(&file)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let containing: Vec<(usize, SeamRange)> = spanned
        .iter()
        .filter_map(|idx| {
            let range = seam_span(&seams[*idx])?;
            span_contains(range, mutant_span).then_some((*idx, range))
        })
        .collect();
    if containing.is_empty() {
        let line_only = same_line
            .iter()
            .copied()
            .filter(|idx| seam_span(&seams[*idx]).is_none())
            .collect::<Vec<_>>();
        let reason = if spanned.is_empty() {
            UNMATCHED_NO_SEAM_ON_LINE
        } else {
            UNMATCHED_NO_CONTAINING_SEAM
        };
        return file_line_join(&line_only, reason);
    }

    // Minimal elements under strict containment: seams that strictly enclose
    // no other containing seam. Equal ranges do not enclose each other
    // strictly, so both survive and stay ambiguous, as do crossing ranges.
    let innermost = containing
        .iter()
        .filter(|(_, range)| {
            !containing
                .iter()
                .any(|(_, inner)| strictly_encloses(*range, *inner))
        })
        .map(|(idx, _)| *idx)
        .collect::<Vec<_>>();
    match innermost.as_slice() {
        [idx] => LocationJoin::Matched("span_containment", *idx),
        tied => LocationJoin::AmbiguousSpanOverlap(tied.to_vec()),
    }
}

fn file_line_join(candidates: &[usize], unmatched_reason: &'static str) -> LocationJoin {
    match candidates {
        [] => LocationJoin::Unmatched(unmatched_reason),
        [idx] => LocationJoin::Matched("file_line", *idx),
        several => LocationJoin::AmbiguousFileLine(several.to_vec()),
    }
}

/// A `[start, end)` source range of 1-based `(line, character column)`
/// positions.
type SeamRange = ((usize, usize), (usize, usize));

/// A seam's range when the snapshot carries all three span coordinates and
/// they are ordered; otherwise the seam is line-only.
fn seam_span(seam: &CargoMutantsSeamLocation) -> Option<SeamRange> {
    let start = (seam.line, seam.column?);
    let end = (seam.end_line?, seam.end_column?);
    (start.1 > 0 && end.1 > 0 && start < end).then_some((start, end))
}

/// Half-open containment of the mutated range in a seam range.
fn span_contains(seam: SeamRange, mutant: RuntimeSpan) -> bool {
    let (seam_start, seam_end) = seam;
    seam_start <= mutant.start && mutant.start < seam_end && mutant.end <= seam_end
}

fn strictly_encloses(outer: SeamRange, inner: SeamRange) -> bool {
    outer != inner && outer.0 <= inner.0 && inner.1 <= outer.1
}

fn mutation_calibration_agreement<'a>(
    static_seams: &[StaticSeamRecord],
    matched: &[MutationCalibrationMatch],
    ambiguous: impl Iterator<Item = &'a AmbiguousMutationCalibrationMatch>,
    unmatched_mutants: &[UnmatchedMutation],
) -> (
    MutationCalibrationAgreement,
    Vec<String>,
    Vec<MutationCalibrationRuntimeSignal>,
    Vec<MutationCalibrationStaticOnlyFinding>,
) {
    let mut matches_by_seam: BTreeMap<&str, Vec<&MutationCalibrationMatch>> = BTreeMap::new();
    for record in matched {
        matches_by_seam
            .entry(record.seam.seam_id.as_str())
            .or_default()
            .push(record);
    }

    let mut agreement = MutationCalibrationAgreement::default();
    let mut missed_runtime_signals = Vec::new();
    let mut static_only_findings = Vec::new();

    for seam in static_seams {
        let records = matches_by_seam
            .get(seam.seam_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_runtime_gap = records
            .iter()
            .any(|record| runtime_gap_signal(&record.mutation.runtime_outcome));
        let has_runtime_clean = records
            .iter()
            .any(|record| runtime_clean_signal(&record.mutation.runtime_outcome));
        let has_runtime_inconclusive = records.iter().any(|record| {
            !runtime_gap_signal(&record.mutation.runtime_outcome)
                && !runtime_clean_signal(&record.mutation.runtime_outcome)
        });
        let has_static_gap = static_gap_signal(seam);

        match (has_static_gap, has_runtime_gap, has_runtime_clean) {
            (true, true, _) => agreement.static_gap_and_runtime_signal += 1,
            (true, false, _) => {
                agreement.static_gap_without_runtime_signal += 1;
                static_only_findings.push(MutationCalibrationStaticOnlyFinding {
                    seam: seam.clone(),
                    confidence_label: static_only_confidence_label(records),
                    reason: static_only_reason(records),
                });
            }
            (false, true, _) => {
                agreement.runtime_signal_without_static_gap += 1;
                for record in records
                    .iter()
                    .filter(|record| runtime_gap_signal(&record.mutation.runtime_outcome))
                {
                    missed_runtime_signals.push(MutationCalibrationRuntimeSignal {
                        runtime: record.mutation.clone(),
                        static_seam: Some(seam.clone()),
                        confidence_label: "contradicts_static_clean",
                        reason: "runtime gap signal joined to a static-clean seam".to_string(),
                    });
                }
            }
            (false, false, true) => agreement.static_clean_and_runtime_clean += 1,
            (false, false, false) => {}
        }

        if has_runtime_inconclusive {
            agreement.runtime_inconclusive += 1;
        }
    }

    for record in unmatched_mutants
        .iter()
        .map(|unmatched| &unmatched.mutation)
        .filter(|record| runtime_gap_signal(&record.runtime_outcome))
    {
        agreement.runtime_signal_without_static_gap += 1;
        missed_runtime_signals.push(MutationCalibrationRuntimeSignal {
            runtime: record.clone(),
            static_seam: None,
            confidence_label: "runtime_only_signal",
            reason: "runtime gap signal did not join to a static seam".to_string(),
        });
    }

    for record in ambiguous {
        if runtime_gap_signal(&record.mutation.runtime_outcome) {
            agreement.runtime_inconclusive += 1;
        }
    }

    (
        agreement,
        mutation_calibration_precision_notes(),
        missed_runtime_signals,
        static_only_findings,
    )
}

fn push_agreement_sample_note(out: &mut String, shown: usize, total: usize) {
    if total > shown {
        out.push_str(&format!("Sample only; showing {shown} of {total}.\n\n"));
    }
}

/// One-line reading guide for the agreement table, shared verbatim by the md
/// and JSON renderers so a saved artifact defines the vocabulary it uses
/// (#8750). `static_gap` here means a seam whose grip class is outside the
/// strong set `strongly_gripped` / `intentional` / `suppressed`.
fn agreement_how_to_read() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        (
            "static_gap_and_runtime_signal",
            "ripr flags a static gap (a seam outside the strongly_gripped / intentional / suppressed set) and a runtime mutant went uncaught at that seam: the two sources agree, which supports the static classification.",
        ),
        (
            "static_gap_without_runtime_signal",
            "ripr flags a static gap but this import produced no runtime gap signal (missed / survived / not_caught / uncaught) for it, so the bucket only says the static gap lacks runtime corroboration — not that it went unexercised: `contradicts_static_gap` rows caught the mutant (the runtime disagrees with the static gap), `no_runtime_data` rows matched only inconclusive or unobserved outcomes, and seams with no matched runtime record were not exercised by this import; see the Static gaps without runtime signals table.",
        ),
        (
            "runtime_signal_without_static_gap",
            "a runtime mutant went uncaught where ripr reports no static gap. Joined rows (`contradicts_static_clean`) genuinely disagree with a static-clean seam and are the first ones to investigate; unmatched rows (`runtime_only_signal`) had no static seam to contradict, so they are runtime-only evidence, not a disagreement; see the Runtime signals without static gaps table.",
        ),
        (
            "static_clean_and_runtime_clean",
            "ripr reports no static gap (the seam is strongly_gripped, intentional, or suppressed) and the runtime caught the mutant: the two sources agree.",
        ),
        (
            "runtime_inconclusive",
            "ambiguous joins (several seams on one line, or crossing spans) or unobserved runtime outcomes: counted separately as evidence neither for nor against the static verdict until a seam_id or unambiguous location is available.",
        ),
    ])
}

/// Logical bucket order for the md guide bullets, matching the agreement
/// table below them. (`agreement_how_to_read()` stays a `BTreeMap` so the
/// JSON surface keeps its stable sorted-key serialization.)
const AGREEMENT_GUIDE_ORDER: [&str; 5] = [
    "static_gap_and_runtime_signal",
    "static_gap_without_runtime_signal",
    "runtime_signal_without_static_gap",
    "static_clean_and_runtime_clean",
    "runtime_inconclusive",
];

fn agreement_how_to_read_json() -> Value {
    let guide = agreement_how_to_read();
    serde_json::json!({
        "static_gap": "a static seam whose grip class is outside the strong set: anything other than strongly_gripped, intentional, or suppressed (for example ungripped or weakly_gripped)",
        "runtime_gap_signal": "an imported cargo-mutants outcome the runtime failed to catch: missed, survived, not_caught, or uncaught",
        "runtime_clean_signal": "an imported cargo-mutants outcome the runtime caught: caught or timeout",
        "buckets": guide,
    })
}

fn mutation_calibration_precision_notes() -> Vec<String> {
    vec![
        "runtime gap signals are imported runtime labels such as missed, survived, not_caught, or uncaught".to_string(),
        "runtime clean signals are imported runtime labels such as caught or timeout".to_string(),
        "static_gap_without_runtime_signal includes static gap seams with no matched runtime gap signal in this import".to_string(),
        "runtime records with a complete span join by span_containment to the unique innermost static seam whose span contains the mutated range; with no containing span they fall back to file and line over seams without a span, and records without a complete span join by file and line".to_string(),
        "ambiguous runtime gap signals (ambiguous_file_line: the file/line fallback found several seams on the line; ambiguous_span_overlap: equal or crossing innermost seam spans) are counted as runtime_inconclusive until a seam_id or unambiguous location is available".to_string(),
        "agreement buckets mix counting units: `static_gap_and_runtime_signal`, `static_gap_without_runtime_signal`, `static_clean_and_runtime_clean`, and `runtime_inconclusive` count static seams (with ambiguous records also counted in `runtime_inconclusive`), while `runtime_signal_without_static_gap` counts runtime gap-signal records, so the bucket column need not sum to `matched_total` or `mutants_total`".to_string(),
    ]
}

const NO_OBSERVED_RUNTIME_OUTCOMES_NOTE: &str = concat!(
    "this import has no observed runtime outcomes; ",
    "`matched_total` counts joined candidate mutants, not executed mutants. ",
    "Those rows render as `unknown` / `no_runtime_data` and do not corroborate static evidence",
);

fn mixed_unobserved_runtime_outcome_note(unknown: usize) -> String {
    format!(
        "`matched_total` includes {unknown} joined candidate{} with no observed runtime outcome. Those rows render as `unknown` / `no_runtime_data` and do not corroborate static evidence",
        if unknown == 1 { "" } else { "s" }
    )
}

fn no_observed_runtime_outcome_note(report: &MutationCalibrationReport) -> Option<String> {
    if report.mutants_total == 0 {
        return None;
    }
    // All imported records (matched, ambiguous, unmatched) decide whether the
    // whole import lacks runtime observations. The mixed matched_total note
    // may only count rows that actually sit in matched_total.
    if unobserved_imported_runtime_outcome_total(report) == report.mutants_total {
        return Some(NO_OBSERVED_RUNTIME_OUTCOMES_NOTE.to_string());
    }
    let unknown_matched = unobserved_matched_runtime_outcome_total(report);
    (unknown_matched > 0).then(|| mixed_unobserved_runtime_outcome_note(unknown_matched))
}

fn has_observed_runtime_outcome(outcome: &str) -> bool {
    let label = normalize_runtime_label(outcome);
    !label.is_empty() && label != "unknown"
}

fn unobserved_imported_runtime_outcome_total(report: &MutationCalibrationReport) -> usize {
    runtime_outcome_counts(report)
        .into_iter()
        .filter(|(label, _)| label.is_empty() || label == "unknown")
        .map(|(_, count)| count)
        .sum()
}

fn unobserved_matched_runtime_outcome_total(report: &MutationCalibrationReport) -> usize {
    report
        .matched
        .iter()
        .filter(|record| !has_observed_runtime_outcome(&record.mutation.runtime_outcome))
        .count()
}

fn static_only_reason(records: &[&MutationCalibrationMatch]) -> String {
    if records.is_empty() {
        "static gap seam has no matched runtime record in this import".to_string()
    } else if records
        .iter()
        .any(|record| runtime_clean_signal(&record.mutation.runtime_outcome))
    {
        "static gap seam matched runtime data without a runtime gap signal".to_string()
    } else {
        "static gap seam matched only runtime-inconclusive labels".to_string()
    }
}

fn static_only_confidence_label(records: &[&MutationCalibrationMatch]) -> &'static str {
    if records
        .iter()
        .any(|record| runtime_clean_signal(&record.mutation.runtime_outcome))
    {
        "contradicts_static_gap"
    } else {
        "no_runtime_data"
    }
}

fn static_gap_signal(seam: &StaticSeamRecord) -> bool {
    !matches!(
        seam.seam_grip_class.as_str(),
        "strongly_gripped" | "intentional" | "suppressed"
    )
}

fn runtime_gap_signal(outcome: &str) -> bool {
    matches!(
        normalize_runtime_label(outcome).as_str(),
        "missed" | "survived" | "survive" | "not_caught" | "uncaught"
    )
}

fn runtime_clean_signal(outcome: &str) -> bool {
    matches!(
        normalize_runtime_label(outcome).as_str(),
        "caught" | "timeout" | "timed_out" | "killed"
    )
}

fn confidence_label_for_match(record: &MutationCalibrationMatch) -> &'static str {
    let has_static_gap = static_gap_signal(&record.seam);
    if runtime_gap_signal(&record.mutation.runtime_outcome) {
        if has_static_gap {
            "supports_static_gap"
        } else {
            "contradicts_static_clean"
        }
    } else if runtime_clean_signal(&record.mutation.runtime_outcome) {
        if has_static_gap {
            "contradicts_static_gap"
        } else {
            "supports_static_clean"
        }
    } else {
        "no_runtime_data"
    }
}

fn mutation_calibration_agreement_json(agreement: &MutationCalibrationAgreement) -> Value {
    serde_json::json!({
        "static_gap_and_runtime_signal": agreement.static_gap_and_runtime_signal,
        "static_gap_without_runtime_signal": agreement.static_gap_without_runtime_signal,
        "runtime_signal_without_static_gap": agreement.runtime_signal_without_static_gap,
        "static_clean_and_runtime_clean": agreement.static_clean_and_runtime_clean,
        "runtime_inconclusive": agreement.runtime_inconclusive,
    })
}

fn mutation_calibration_runtime_signal_json(record: &MutationCalibrationRuntimeSignal) -> Value {
    serde_json::json!({
        "runtime": mutation_outcome_json(&record.runtime),
        "static": record.static_seam.as_ref().map(static_seam_json),
        "confidence_label": record.confidence_label,
        "reason": record.reason.as_str(),
    })
}

fn mutation_calibration_static_only_json(record: &MutationCalibrationStaticOnlyFinding) -> Value {
    serde_json::json!({
        "static": static_seam_json(&record.seam),
        "confidence_label": record.confidence_label,
        "reason": record.reason.as_str(),
    })
}

fn mutation_calibration_match_json(record: &MutationCalibrationMatch) -> Value {
    serde_json::json!({
        "join_method": record.join_method,
        "static": static_seam_json(&record.seam),
        "runtime": mutation_outcome_json(&record.mutation),
        "confidence_label": confidence_label_for_match(record),
    })
}

fn push_ambiguous_md(
    out: &mut String,
    records: &[AmbiguousMutationCalibrationMatch],
    empty_line: &str,
) {
    if records.is_empty() {
        out.push_str(empty_line);
        return;
    }
    out.push_str(
        "| Runtime mutant | Location | Runtime outcome | Confidence label | Candidate seams |\n",
    );
    out.push_str("| --- | --- | --- | --- | --- |\n");
    for record in records {
        let mutant = record.mutation.mutant_id.as_deref().unwrap_or("unknown");
        let location = mutation_location_label(&record.mutation);
        let candidates = record
            .candidates
            .iter()
            .map(|candidate| md_code(&candidate.seam_id))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "| {} | {} | {} | `{}` | {} |\n",
            md_code(mutant),
            md_cell(&location),
            md_cell(&record.mutation.runtime_outcome),
            "ambiguous_runtime_join",
            candidates
        ));
    }
}

fn unmatched_mutation_json(record: &UnmatchedMutation) -> Value {
    let mut value = mutation_outcome_json(&record.mutation);
    if let Some(object) = value.as_object_mut() {
        object.insert("unmatched_reason".to_string(), record.reason.into());
        if !record.line_seams.is_empty() {
            object.insert(
                "line_seams".to_string(),
                record
                    .line_seams
                    .iter()
                    .map(static_seam_json)
                    .collect::<Vec<_>>()
                    .into(),
            );
        }
    }
    value
}

fn unmatched_reason_counts(report: &MutationCalibrationReport) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for record in &report.unmatched_mutants {
        *counts.entry(record.reason).or_insert(0) += 1;
    }
    counts
}

fn ambiguous_mutation_calibration_match_json(record: &AmbiguousMutationCalibrationMatch) -> Value {
    serde_json::json!({
        "runtime": mutation_outcome_json(&record.mutation),
        "confidence_label": "ambiguous_runtime_join",
        "candidates": record
            .candidates
            .iter()
            .map(static_seam_json)
            .collect::<Vec<_>>(),
    })
}

fn static_seam_json(record: &StaticSeamRecord) -> Value {
    let mut value = serde_json::json!({
        "seam_id": record.seam_id.as_str(),
        "seam_kind": record.seam_kind.as_str(),
        "file": record.file.as_str(),
        "line": record.line,
        "seam_grip_class": record.seam_grip_class.as_str(),
        "oracle_kind": record.oracle_kind.as_str(),
        "oracle_strength": record.oracle_strength.as_str(),
        "observed_values": &record.observed_values,
        "missing_discriminators": &record.missing_discriminators,
    });
    // Span fields appear only when the seam has a complete range, so
    // line-only snapshots render exactly as before.
    if let (Some(((_, column), (end_line, end_column))), Some(object)) = (
        seam_span(&CargoMutantsSeamLocation::from(record)),
        value.as_object_mut(),
    ) {
        object.insert("column".to_string(), column.into());
        object.insert("end_line".to_string(), end_line.into());
        object.insert("end_column".to_string(), end_column.into());
    }
    value
}

fn mutation_outcome_json(record: &MutationOutcomeRecord) -> Value {
    let mut value = serde_json::json!({
        "mutant_id": record.mutant_id.as_deref(),
        "seam_id": record.seam_id.as_deref(),
        "file": record.file.as_deref(),
        "line": record.line,
        "mutation_operator": record.mutation_operator.as_str(),
        "runtime_outcome": record.runtime_outcome.as_str(),
        "duration": record.duration.as_deref(),
        "test_command": record.test_command.as_deref(),
    });
    if let Some(object) = value.as_object_mut() {
        if let Some(span) = record.span {
            object.insert("column".to_string(), span.start.1.into());
            object.insert("end_line".to_string(), span.end.0.into());
            object.insert("end_column".to_string(), span.end.1.into());
        }
        if record.span_conflict {
            object.insert(
                "span_status".to_string(),
                "conflicting_runtime_location".into(),
            );
        }
    }
    value
}

fn merge_mutation_outcome_records(
    records: Vec<MutationOutcomeRecord>,
) -> Vec<MutationOutcomeRecord> {
    let mut by_id: BTreeMap<String, MutationOutcomeRecord> = BTreeMap::new();
    let mut without_id = Vec::new();

    for record in records {
        match record.mutant_id.clone() {
            Some(id) => {
                if let Some(existing) = by_id.get_mut(&id) {
                    merge_mutation_outcome_record(existing, record);
                } else {
                    by_id.insert(id, record);
                }
            }
            None => without_id.push(record),
        }
    }

    by_id.into_values().chain(without_id).collect::<Vec<_>>()
}

fn merge_mutation_outcome_record(
    target: &mut MutationOutcomeRecord,
    source: MutationOutcomeRecord,
) {
    if target.seam_id.is_none() {
        target.seam_id = source.seam_id;
    }
    // Compare locations before the fill-ins below move source fields.
    let source_file = source.file.as_deref().map(normalize_report_path);
    let target_file = target
        .file
        .as_deref()
        .or(source.file.as_deref())
        .map(normalize_report_path);
    if target.file.is_none() {
        target.file = source.file;
    }
    if target.line.is_none() {
        target.line = source.line;
    }
    // A complete span fills an absent one. Two different complete spans for
    // one mutant cannot both be right, so the record drops to line-only
    // evidence and says why rather than keeping either.
    // A source line that disagrees with the kept line is the same conflict.
    match (target.span, source.span) {
        (_, None) => {}
        (None, Some(span)) if !target.span_conflict && target.line == Some(span.start.0) => {
            target.span = Some(span);
        }
        (Some(existing), Some(span)) if existing == span => {}
        _ => {
            target.span = None;
            target.span_conflict = true;
        }
    }
    if (source.line.is_some() && source.line != target.line)
        || (source_file.is_some() && source_file != target_file)
    {
        target.span = None;
        target.span_conflict = true;
    }
    target.span_conflict |= source.span_conflict;
    if target.mutation_operator == "unknown" && source.mutation_operator != "unknown" {
        target.mutation_operator = source.mutation_operator;
    }
    if target.runtime_outcome == "unknown" && source.runtime_outcome != "unknown" {
        target.runtime_outcome = source.runtime_outcome;
    }
    if target.duration.is_none() {
        target.duration = source.duration;
    }
    if target.test_command.is_none() {
        target.test_command = source.test_command;
    }
}

fn runtime_outcome_counts(report: &MutationCalibrationReport) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for record in report
        .matched
        .iter()
        .map(|matched| &matched.mutation)
        .chain(
            report
                .ambiguous_file_line
                .iter()
                .chain(&report.ambiguous_span_overlap)
                .map(|ambiguous| &ambiguous.mutation),
        )
        .chain(
            report
                .unmatched_mutants
                .iter()
                .map(|unmatched| &unmatched.mutation),
        )
    {
        let key = normalize_runtime_label(&record.runtime_outcome);
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
}

fn join_method_counts(report: &MutationCalibrationReport) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for record in &report.matched {
        *counts.entry(record.join_method).or_insert(0) += 1;
    }
    counts
}

fn normalize_runtime_label(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

fn mutation_location_label(record: &MutationOutcomeRecord) -> String {
    if let Some(seam_id) = record.seam_id.as_ref() {
        return format!("seam:{seam_id}");
    }
    match (&record.file, record.line) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        (Some(file), None) => file.clone(),
        (None, Some(line)) => format!("line {line}"),
        (None, None) => "unknown".to_string(),
    }
}

fn required_json_string(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(json_scalar_as_string)
        .ok_or_else(|| format!("repo exposure seam is missing string field `{key}`; pass a file written by `ripr check --format repo-exposure-json`"))
}

fn required_json_usize(value: &Value, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(json_scalar_as_usize)
        .ok_or_else(|| format!("repo exposure seam is missing numeric field `{key}`; pass a file written by `ripr check --format repo-exposure-json`"))
}

fn strongest_related_oracle(seam: &Value) -> (String, String) {
    let mut best_kind = "unknown".to_string();
    let mut best_strength = "unknown".to_string();
    let mut best_rank = 0;

    if let Some(related) = seam.get("related_tests").and_then(Value::as_array) {
        for test in related {
            let strength = test
                .get("oracle_strength")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let rank = oracle_strength_rank(strength);
            if rank > best_rank {
                best_rank = rank;
                best_strength = strength.to_string();
                best_kind = test
                    .get("oracle_kind")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
            }
        }
    }

    (best_kind, best_strength)
}

fn oracle_strength_rank(strength: &str) -> u8 {
    match strength {
        "strong" => 5,
        "medium" => 4,
        "weak" => 3,
        "smoke" => 2,
        "none" => 1,
        _ => 0,
    }
}

fn string_array_field(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(json_scalar_as_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn missing_discriminator_strings(seam: &Value) -> Vec<String> {
    seam.get("missing_discriminators")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    if let Some(value) = json_scalar_as_string(item) {
                        return Some(value);
                    }
                    let value = item.get("value").and_then(json_scalar_as_string)?;
                    match item.get("reason").and_then(json_scalar_as_string) {
                        Some(reason) if !reason.is_empty() => Some(format!("{value} ({reason})")),
                        _ => Some(value),
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn json_scalar_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn json_scalar_as_usize(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|value| usize::try_from(value).ok()),
        Value::String(text) => text.trim().parse::<usize>().ok(),
        _ => None,
    }
}

fn normalize_report_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .strip_prefix("./")
        .unwrap_or(normalized.as_str())
        .to_string()
}

/// Imported text for a table cell or list item. cargo-mutants names, test
/// commands and paths are supplied input, so they go through the shared
/// Markdown owner: `<` cannot open raw HTML (a generic such as
/// `Option<Vec<String>>` would otherwise lose its type arguments when
/// rendered), `@name` cannot notify anyone, a line ending cannot end the row
/// and `|` cannot split the cell.
fn md_cell(value: &str) -> String {
    crate::output::markdown::table_cell_text(value)
}

/// Imported identifier shown as an inline code span in a table cell. The
/// fence outgrows any backtick run in the value, so an id containing a
/// backtick cannot close the span early.
fn md_code(value: &str) -> String {
    crate::output::markdown::table_code_span(value)
}

#[cfg(test)]
mod tests;
