//! SARIF 2.1.0 renderer for static `ripr` evidence.
//!
//! This module renders existing Finding and classified-seam facts. It does not
//! classify, suppress, or compare baselines; those decisions belong to
//! analysis, config/suppression loading, and future CI policy code.

use crate::analysis::ClassifiedSeam;
use crate::analysis::SeamLimitInfo;
use crate::analysis::seams::SeamGripClass;
use crate::analysis_outcome::{AnalysisLimitation, AnalysisOutcome, AnalysisOutcomeKind};
use crate::app::CheckOutput;
use crate::config::{ConfigSeverity, RiprConfig};
use crate::domain::{
    ExposureClass, Finding, LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleStrength,
    RelatedTest, StageEvidence, StageState,
};
use crate::output::next_step::reconcile_next_step;
use crate::output::observed_values::{bounded_observed_values, elided_observed_values_total};
use crate::output::path::{CheckoutAnchor, display_path_text, path_display_lossy};
use crate::output::perl_gap_record_projection::perl_preview_projection_json;
use crate::output::preview_actionability::{
    preview_actionability_for, preview_actionability_json_value,
};
use crate::output::python_repair_card::{
    PythonRepairRoute, python_finding_is_heuristic_only, python_repair_card,
    python_repair_card_json_value, python_repair_route,
};
use crate::output::repo_exposure::{PythonRepoExposureGuidance, TsFullRepoGuidance};
use crate::output::suppressions::{SuppressionEntry, current_iso_date};
use crate::output::typescript_preview_card::{
    typescript_preview_card, typescript_preview_card_json_value,
};
use serde_json::{Map, Value, json};
use std::path::Path;

const SARIF_SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";
const SARIF_VERSION: &str = "2.1.0";
const RIPR_SARIF_SCHEMA_VERSION: &str = "0.1";
/// Environment variable overriding the SARIF results-array byte budget.
/// Set to `0` to remove the cap (unbounded); any positive integer sets the
/// budget explicitly. When unset, [`DEFAULT_SARIF_RESULTS_BYTES`] applies.
/// Mirrors `RIPR_CHECK_FINDINGS_BYTES` (#5203): an unparseable value fails
/// the run, never the opt-out.
pub(crate) const SARIF_RESULTS_BYTES_ENV: &str = "RIPR_SARIF_RESULTS_BYTES";
/// Default cap on rendered results-array bytes in SARIF output. SARIF
/// results are pretty-printed and carry full evidence properties, so an
/// unbounded run can exceed code-scanning and agent-context limits with no
/// self-declared truncation. The budget keeps large runs consumable while
/// leaving ordinary runs untouched; operators can raise or remove the cap
/// via [`SARIF_RESULTS_BYTES_ENV`].
pub(crate) const DEFAULT_SARIF_RESULTS_BYTES: usize = 1_000_000;

/// Disclosed SARIF results truncation: `rendered + omitted == total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SarifResultsBound {
    pub(crate) rendered: usize,
    pub(crate) total: usize,
    pub(crate) budget: usize,
}

/// Effective SARIF results-array byte budget: `None` is the unbounded
/// opt-out. Fails closed on unparseable values.
pub(crate) fn sarif_results_byte_budget() -> Result<Option<usize>, String> {
    sarif_results_byte_budget_from_env(std::env::var(SARIF_RESULTS_BYTES_ENV))
}

pub(crate) fn sarif_results_byte_budget_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<Option<usize>, String> {
    match value {
        Ok(raw) => parse_sarif_results_bytes(&raw),
        Err(std::env::VarError::NotPresent) => Ok(Some(DEFAULT_SARIF_RESULTS_BYTES)),
        Err(std::env::VarError::NotUnicode(value)) => Err(format!(
            "{SARIF_RESULTS_BYTES_ENV} is not valid UTF-8 (got {value:?}): set a positive byte budget, or 0 to \
             remove the cap"
        )),
    }
}

fn parse_sarif_results_bytes(value: &str) -> Result<Option<usize>, String> {
    let trimmed = value.trim();
    let invalid = |value: &str| {
        format!(
            "{SARIF_RESULTS_BYTES_ENV} `{value}` is not a byte budget: set a positive integer, or 0 to remove \
             the cap"
        )
    };
    match trimmed.parse::<usize>() {
        // Only the exact spelling `0` is the opt-out, mirroring
        // `RIPR_CHECK_FINDINGS_BYTES` (#4606 review).
        Ok(0) if trimmed == "0" => Ok(None),
        Ok(0) => Err(invalid(value)),
        Ok(limit) => Ok(Some(limit)),
        Err(_) => Err(invalid(value)),
    }
}

/// Byte size of one result as it will appear nested under
/// `runs[].results` in the final pretty document: the standalone pretty
/// rendering plus two spaces per nesting level (four levels) on every
/// line after the first. Counting the final form keeps the budget a hard
/// cap on rendered results bytes, not an undercount.
fn nested_result_bytes(rendered: &str) -> usize {
    rendered.len() + 8 * (rendered.matches('\n').count() + 1)
}

/// Admission rank of a SARIF result by `level`: errors first, then
/// warnings, then notes, then `none` or anything else (including a missing
/// level).
fn sarif_level_rank(result: &Value) -> u8 {
    match result.get("level").and_then(Value::as_str) {
        Some("error") => 0,
        Some("warning") => 1,
        Some("note") => 2,
        _ => 3,
    }
}

/// Keep the highest-priority results that fit `budget` final-form bytes
/// (plus separators), always keeping the first admitted result so a
/// nonempty analysis never yields an empty bounded subset. Unsuppressed
/// results are admitted before results carrying `suppressions` metadata
/// (#15377: a policy audit row never displaces a live alert, which CI policy
/// readers would then never see); within each group, by level rank (error,
/// warning, note, anything else) with the original index as the tiebreak, so a cut drops notes before warnings
/// instead of dropping whatever happens to sit late in file order (a
/// dropped warning would be closed as "fixed" by code scanning). Admission
/// stops at the first result that does not fit (a strict priority prefix;
/// skipping ahead to smaller lower-priority rows would make the subset
/// depend on row sizes). The kept results are emitted in their original
/// relative order, so output is unchanged when nothing is cut. Returns the
/// kept results and the disclosed bound when results were omitted; `None`
/// budget renders all.
fn bound_sarif_results(
    results: Vec<Value>,
    budget: Option<usize>,
) -> (Vec<Value>, Option<SarifResultsBound>) {
    let Some(budget) = budget else {
        return (results, None);
    };
    let total = results.len();
    let mut order: Vec<usize> = (0..total).collect();
    order.sort_by_key(|&index| {
        (
            results[index].get("suppressions").is_some(),
            sarif_level_rank(&results[index]),
            index,
        )
    });
    let mut admitted: Vec<usize> = Vec::new();
    // Nonempty arrays add `[` + newline and newline + six spaces + `]`
    // around the indented results. Count that framing before admitting rows.
    let mut array_bytes = 10usize;
    for index in order {
        let payload_bytes = serde_json::to_string_pretty(&results[index])
            .map(|rendered| nested_result_bytes(&rendered))
            .unwrap_or(usize::MAX);
        let next_bytes = array_bytes
            .saturating_add(payload_bytes)
            .saturating_add(if admitted.is_empty() { 0 } else { 2 });
        // Hard cap: only the first result may cross the budget (a nonempty
        // analysis never yields an empty subset); later results that would
        // cross it are omitted and disclosed, not kept.
        if next_bytes > budget && !admitted.is_empty() {
            break;
        }
        array_bytes = next_bytes;
        admitted.push(index);
        if array_bytes > budget {
            break;
        }
    }
    admitted.sort_unstable();
    let kept: Vec<Value> = {
        let mut slots: Vec<Option<Value>> = results.into_iter().map(Some).collect();
        admitted
            .iter()
            .filter_map(|&index| slots.get_mut(index).and_then(Option::take))
            .collect()
    };
    if kept.len() < total {
        let bound = SarifResultsBound {
            rendered: kept.len(),
            total,
            budget,
        };
        (kept, Some(bound))
    } else {
        (kept, None)
    }
}

/// Disclose a byte-bounded results array (#17458 row 9). A run whose
/// analysis finished but whose results were cut no longer reports
/// `run_status: "complete"`: it reports `bounded_status` instead, while
/// `analysis_complete` keeps the analysis verdict. A status that already
/// names a limit (`incomplete`, `seam_limit_applied`, `limited_*`) stays,
/// since it already says the document is not the complete answer.
fn insert_sarif_bound_properties(
    properties: &mut Map<String, Value>,
    bound: &SarifResultsBound,
    bounded_status: &str,
) {
    if properties.get("run_status").and_then(Value::as_str) == Some("complete") {
        properties.insert("run_status".to_string(), json!(bounded_status));
    }
    properties.insert("results_rendered".to_string(), json!(bound.rendered));
    properties.insert("results_total".to_string(), json!(bound.total));
    properties.insert(
        "results_omitted".to_string(),
        json!(bound.total - bound.rendered),
    );
    properties.insert("results_byte_budget".to_string(), json!(bound.budget));
    properties.insert("limited_results_bound".to_string(), json!(true));
    properties.insert("document_complete".to_string(), json!(false));
}

const SARIF_RESULTS_BOUND_NOTIFICATION_ID: &str = "limited_results_bound";

/// #20332: a byte-bound cut was disclosed only in ripr's own run properties,
/// which code scanning does not read. Like the incomplete-analysis (#17337)
/// and seam-limit (#17411) disclosures, it gets a declared notification and a
/// warning-level `toolExecutionNotifications` entry. The run executed and its
/// results are valid, so `executionSuccessful` stays true; an invocation
/// another disclosure already wrote keeps its own value and entries. No
/// result or rule is added, and the results array and its byte budget are
/// untouched.
fn insert_results_bound_notification(run: &mut Value, bound: &SarifResultsBound) {
    let omitted = bound.total - bound.rendered;
    let descriptor = json!({
        "id": SARIF_RESULTS_BOUND_NOTIFICATION_ID,
        "shortDescription": {
            "text": "ripr left results out of this file to stay within its byte budget, so a short result list is not a complete result."
        }
    });
    let notification = json!({
        "level": "warning",
        "descriptor": { "id": SARIF_RESULTS_BOUND_NOTIFICATION_ID },
        "message": { "text": format!(
            "ripr left {omitted} of {} results out to stay within the {}-byte results budget, so a result missing here is not a clean result. Set {SARIF_RESULTS_BYTES_ENV} to a larger byte count, or 0 to remove the cap, and rerun.",
            bound.total, bound.budget
        ) },
        "properties": {
            "results_total": bound.total,
            "results_omitted": omitted,
            "results_byte_budget": bound.budget,
            "control": SARIF_RESULTS_BYTES_ENV
        }
    });
    match run["tool"]["driver"]["notifications"].as_array_mut() {
        Some(declared) => declared.push(descriptor),
        None => run["tool"]["driver"]["notifications"] = json!([descriptor]),
    }
    let existing = run
        .get_mut("invocations")
        .and_then(|invocations| invocations.get_mut(0))
        .and_then(|invocation| invocation.get_mut("toolExecutionNotifications"))
        .and_then(Value::as_array_mut);
    match existing {
        Some(entries) => entries.push(notification),
        None => {
            run["invocations"] = json!([
                {
                    "executionSuccessful": true,
                    "toolExecutionNotifications": [notification]
                }
            ]);
        }
    }
}

/// What a rendered SARIF document says its byte bound left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SarifCut {
    pub(crate) omitted: u64,
    pub(crate) total: u64,
    pub(crate) budget: u64,
}

/// The byte-bound cut a rendered SARIF document discloses, read from the run
/// properties [`insert_sarif_bound_properties`] writes, so the log and job
/// summary lines cannot disagree with the file. `None` for an uncut document.
pub(crate) fn sarif_results_cut(document: &Value) -> Option<SarifCut> {
    let properties = document.get("runs")?.get(0)?.get("properties")?;
    let number = |name: &str| properties.get(name).and_then(Value::as_u64);
    Some(SarifCut {
        omitted: number("results_omitted").filter(|omitted| *omitted > 0)?,
        total: number("results_total")?,
        budget: number("results_byte_budget")?,
    })
}

/// The `ripr check` stderr line for a byte-bounded SARIF document.
pub(crate) fn sarif_results_cut_warning(rendered: &str) -> Option<String> {
    // Only a bounded document names the property; skip parsing the rest.
    if !rendered.contains("\"results_omitted\"") {
        return None;
    }
    let cut = sarif_results_cut(&serde_json::from_str(rendered).ok()?)?;
    Some(format!(
        "ripr: warning: SARIF results were cut: {} of {} left out to stay within the {}-byte results budget; set {SARIF_RESULTS_BYTES_ENV} to a larger byte count, or 0 to remove the cap, and rerun",
        cut.omitted, cut.total, cut.budget
    ))
}

/// Match the producers' Unicode scalar-value columns. SARIF 2.1.0 §3.14.27
/// requires this declaration for nonempty text results; empty runs may carry it.
const SARIF_COLUMN_KIND: &str = "unicodeCodePoints";
/// Per-class rule help anchors (#7371, #7397). Finding rules point at the
/// exposure class table a maintainer landing on a code-scanning rule page
/// needs; seam rules point at the seam inventory spec's classification
/// contract. The SARIF policy spec (RIPR-SPEC-0008) documents severity
/// mapping, `--root` stability, and RFC 3986 URI encoding, not per-class
/// meaning, so it no longer backs every rule's helpUri. Cited docs use the
/// current `ripr-swarm` blob so code-scanning help tracks the emitting
/// development trunk instead of a stale `EffortlessMetrics/ripr` snapshot.
const STATIC_EXPOSURE_MODEL_URI: &str = "https://github.com/EffortlessMetrics/ripr-swarm/blob/main/docs/STATIC_EXPOSURE_MODEL.md#exposure-classes";
const SEAM_GRIP_SPEC_URI: &str = "https://github.com/EffortlessMetrics/ripr-swarm/blob/main/docs/specs/RIPR-SPEC-0005-repo-seam-inventory.md";
const PYTHON_PREVIEW_AUTHORITY_BOUNDARY: &str = "preview_advisory_only";

/// Run-level result disclosures carried into the SARIF property bag.
struct SarifRunDisclosures<'a> {
    omitted_not_current: usize,
    withheld_by_owner_opt_out: usize,
    folded_same_line: usize,
    results_bound: Option<&'a SarifResultsBound>,
}

/// Render diff-scoped Findings as SARIF, keeping only the leading results
/// that fit `results_budget` pretty-printed bytes (`None` renders all), with
/// every `artifactLocation.uri` (and the fingerprint path) resolved from the checkout top level through
/// `anchor`, the base code scanning resolves uris against. An unknown anchor
/// keeps the root-relative spelling.
pub(crate) fn render_findings_sarif_anchored(
    output: &CheckOutput,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
    results_budget: Option<usize>,
    anchor: &CheckoutAnchor,
) -> String {
    let today = current_iso_date();
    let rules = finding_rules(&output.findings);
    // #5091: count what the candidate-actionable filter drops so an
    // all-omitted complete run is not indistinguishable from a clean run.
    // This is the SARIF sibling of the GitHub annotation denominator (#4393).
    let omitted_not_current = output
        .findings
        .iter()
        .filter(|finding| !finding.is_candidate_actionable())
        .count();
    // #13819: a finding whose changed owner carries `#[mutants::skip]` is
    // withheld from actionable output, so it opens no code-scanning alert.
    // Policy suppressions keep their SARIF-native `suppressions` marking
    // below; only owner opt-outs are dropped, and the run discloses how many.
    let owner_withheld: std::collections::BTreeSet<&str> = output
        .owner_opt_outs
        .iter()
        .map(|opt_out| opt_out.finding_id.as_str())
        .collect();
    let withheld_by_owner_opt_out = output
        .findings
        .iter()
        .filter(|finding| finding.is_candidate_actionable())
        .filter(|finding| owner_withheld.contains(finding.id.as_str()))
        .count();
    let results = output
        .findings
        .iter()
        .filter(|finding| !owner_withheld.contains(finding.id.as_str()))
        // Candidate-actionable eligibility (#3281): a SARIF result is a
        // current diagnostic for CI annotation consumers; base-side
        // evidence and unresolved subjects stay visible on the check JSON
        // and human surfaces instead of becoming annotation obligations.
        .filter(|finding| finding.is_candidate_actionable())
        .filter_map(|finding| {
            finding_result(&output.root, anchor, finding, config, suppressions, &today)
        })
        .collect::<Vec<_>>();
    let (results, folded_same_line) = fold_same_line_results(results);
    let (results, results_bound) = bound_sarif_results(results, results_budget);
    sarif_document(
        "finding",
        rules,
        results,
        output.analysis_outcome.as_ref(),
        output.analyzed_revisions.as_ref(),
        SarifRunDisclosures {
            omitted_not_current,
            withheld_by_owner_opt_out,
            folded_same_line,
            results_bound: results_bound.as_ref(),
        },
    )
}

/// One alert per changed line and class (#11219): two probes of the same
/// class on one line (for example an `error_path` and a `return_value`
/// probe) read as one edit to the author, yet code scanning opens one alert
/// for each. The kept result is the one with the smallest fingerprint, so a
/// reorder of the findings never changes which alert survives; it keeps its
/// message, fingerprint and location. The others are named, sorted by
/// fingerprint, in its `properties.folded_results` and counted for the run,
/// so nothing is dropped silently. Results with different classes or
/// different suppression metadata, and results without a line, stay
/// separate: a weaker class never hides a stronger one and a suppressed
/// result never hides an active one. Returns the kept results, in the order
/// their groups first appear, and how many were folded.
fn fold_same_line_results(results: Vec<Value>) -> (Vec<Value>, usize) {
    type Key = (String, String, u64, String);
    let mut groups: Vec<Vec<Value>> = Vec::new();
    let mut index: std::collections::HashMap<Key, usize> = std::collections::HashMap::new();
    for result in results {
        let region = &result["locations"][0]["physicalLocation"];
        let key = region["region"]["startLine"].as_u64().map(|line| {
            (
                result["ruleId"].as_str().unwrap_or_default().to_string(),
                region["artifactLocation"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                line,
                result
                    .get("suppressions")
                    .map(Value::to_string)
                    .unwrap_or_default(),
            )
        });
        match key {
            Some(key) => match index.get(&key) {
                Some(&at) => groups[at].push(result),
                None => {
                    index.insert(key, groups.len());
                    groups.push(vec![result]);
                }
            },
            None => groups.push(vec![result]),
        }
    }
    let fingerprint = |result: &Value| -> String {
        result["partialFingerprints"]["riprFingerprintV1"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let mut folded = 0usize;
    let mut kept = Vec::with_capacity(groups.len());
    for mut group in groups {
        group.sort_by_key(|result| fingerprint(result));
        let mut rest = group.split_off(1).into_iter();
        let Some(mut keeper) = group.pop() else {
            continue;
        };
        let notes: Vec<Value> = rest
            .by_ref()
            .map(|result| {
                json!({
                    "finding_id": result["properties"]["finding_id"],
                    "probe_id": result["properties"]["probe_id"],
                    "probe_family": result["properties"]["probe_family"],
                })
            })
            .collect();
        folded += notes.len();
        if !notes.is_empty()
            && let Some(Value::Object(properties)) = keeper.get_mut("properties")
        {
            properties.insert("folded_results".to_string(), Value::Array(notes));
        }
        kept.push(keeper);
    }
    (kept, folded)
}

/// What a repo-scoped SARIF run discloses beside its results.
#[derive(Clone, Copy, Default)]
pub(crate) struct RepoSarifDisclosures<'a> {
    pub(crate) limit_info: Option<&'a SeamLimitInfo>,
    pub(crate) evidence_limitations: &'a [AnalysisLimitation],
    /// The repo-exposure diff-first guidance (#20511): a Python or
    /// TypeScript root has no repo seams, so an empty result list is not a
    /// clean scan.
    pub(crate) ts_guidance: Option<&'a TsFullRepoGuidance>,
    pub(crate) python_guidance: Option<&'a PythonRepoExposureGuidance>,
}

/// Render repo-scoped classified seams as SARIF, keeping only the leading
/// results that fit `results_budget` pretty-printed bytes (`None` renders
/// all). Omitted results are disclosed in the run properties.
pub(crate) fn render_repo_seams_sarif_with_budget(
    classified: &[ClassifiedSeam],
    disclosures: RepoSarifDisclosures<'_>,
    config: &RiprConfig,
    results_budget: Option<usize>,
    anchor: &CheckoutAnchor,
) -> String {
    let rules = seam_rules();
    // Ordinals are assigned over every classified seam, before the severity
    // filter, so a neighbour's class or an `off` setting never renumbers it.
    let ordinals = seam_ordinals(classified);
    let results = classified
        .iter()
        .zip(ordinals)
        .filter_map(|(entry, ordinal)| seam_result(entry, ordinal, config, anchor))
        .collect::<Vec<_>>();
    let (results, results_bound) = bound_sarif_results(results, results_budget);
    sarif_document_repo_seam(rules, results, disclosures, results_bound.as_ref())
}

/// Render diff-scoped Findings as minified SARIF (#13195): the
/// \RIPR_SARIF_RESULTS_BYTES\-bounded document (#13102) with insignificant
/// whitespace removed, so parsed values match \--format sarif\ exactly,
/// including its disclosed \limited_results_bound\ truncation, with uris
/// anchored like [`render_findings_sarif_anchored`].
pub(crate) fn render_findings_sarif_compact_anchored(
    output: &CheckOutput,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
    results_budget: Option<usize>,
    anchor: &CheckoutAnchor,
) -> String {
    minify_sarif_document(&render_findings_sarif_anchored(
        output,
        config,
        suppressions,
        results_budget,
        anchor,
    ))
}

/// Render the refusal document minified for \sarif-compact\ (#13195), so a
/// refused run stays uploadable to code scanning like \--format sarif\.
pub(crate) fn render_refusal_sarif_compact(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
) -> String {
    minify_sarif_document(&render_refusal_sarif(notice, root, base))
}

/// Render repo-scoped classified seams as minified SARIF (#13195): the
/// \RIPR_SARIF_RESULTS_BYTES\-bounded document (#13102) minified, so parsed
/// values match \--format repo-sarif\ exactly.
pub(crate) fn render_repo_seams_sarif_compact(
    classified: &[ClassifiedSeam],
    disclosures: RepoSarifDisclosures<'_>,
    config: &RiprConfig,
    anchor: &CheckoutAnchor,
) -> Result<String, String> {
    Ok(render_repo_seams_sarif_compact_with_budget(
        classified,
        disclosures,
        config,
        sarif_results_byte_budget()?,
        anchor,
    ))
}

fn render_repo_seams_sarif_compact_with_budget(
    classified: &[ClassifiedSeam],
    disclosures: RepoSarifDisclosures<'_>,
    config: &RiprConfig,
    results_budget: Option<usize>,
    anchor: &CheckoutAnchor,
) -> String {
    minify_sarif_document(&render_repo_seams_sarif_with_budget(
        classified,
        disclosures,
        config,
        results_budget,
        anchor,
    ))
}

/// Minifies a rendered SARIF document: parses and re-serializes without
/// insignificant whitespace, so the parsed value is identical to the pretty
/// document. A document that does not parse is returned unchanged, so this
/// step can never corrupt output.
fn minify_sarif_document(pretty: &str) -> String {
    match serde_json::from_str::<Value>(pretty) {
        Ok(document) => {
            let mut minified =
                serde_json::to_string(&document).unwrap_or_else(|_| pretty.to_string());
            minified.push('\n');
            minified
        }
        Err(_) => pretty.to_string(),
    }
}

/// Notification id the repo-seam SARIF declares and references when the
/// shared seam-evidence warm failed (#13340). One declared id; the typed
/// limitation rides in the notification's and the run's property bags.
const SARIF_EVIDENCE_FAILED_NOTIFICATION_ID: &str = "seam_evidence_limited";

pub(crate) fn evidence_limitation_value(limitation: &AnalysisLimitation) -> Value {
    let mut entry = Map::new();
    entry.insert("category".to_string(), json!(limitation.kind.as_str()));
    entry.insert(
        "producer_stage".to_string(),
        json!(limitation.producer_stage.as_str()),
    );
    entry.insert(
        "scope".to_string(),
        json!(crate::output::repo_exposure::evidence_limitation_scope(
            limitation
        )),
    );
    if let Some(path) = limitation.path.as_deref() {
        entry.insert("path".to_string(), json!(path));
    }
    if let Some(detail) = limitation.bounded_detail.as_deref() {
        entry.insert("detail".to_string(), json!(detail));
    }
    entry.insert(
        "repair_route".to_string(),
        json!(limitation.recovery.detail),
    );
    Value::Object(entry)
}

/// The diff-first entries (#20511): the `limitations[]` value and the
/// notification text for each guidance that fired. Same category, file count
/// and repair route as `repo-exposure-json`.
fn diff_first_limitations(disclosures: RepoSarifDisclosures<'_>) -> Vec<(Value, String)> {
    let mut entries = Vec::new();
    if let Some(guidance) = disclosures.ts_guidance {
        entries.push((
            json!({
                "category": TsFullRepoGuidance::CATEGORY,
                "ts_file_count": guidance.ts_file_count,
                "analysis_model": "diff_first",
                "repair_route": TsFullRepoGuidance::REPAIR_ROUTE
            }),
            format!(
                "This report has no results for the {} TypeScript/JavaScript file(s) in this repository, so an empty result list is not a clean result. {}",
                guidance.ts_file_count,
                TsFullRepoGuidance::REPAIR_ROUTE
            ),
        ));
    }
    if let Some(guidance) = disclosures.python_guidance {
        entries.push((
            json!({
                "category": PythonRepoExposureGuidance::CATEGORY,
                "python_file_count": guidance.python_file_count,
                "analysis_model": "diff_first",
                "repair_route": PythonRepoExposureGuidance::REPAIR_ROUTE
            }),
            format!(
                "This report has no results for the {} Python file(s) in this repository. {}",
                guidance.python_file_count,
                PythonRepoExposureGuidance::REPAIR_ROUTE
            ),
        ));
    }
    entries
}

/// Notification id for a root whose language has no repo-wide seams (#20511).
const SARIF_DIFF_FIRST_NOTIFICATION_ID: &str = "language_diff_first";

/// `run` with one declared notification and one warning-level
/// `toolExecutionNotifications` entry per diff-first language (#20511), added
/// beside any another disclosure already wrote. A run without such a language
/// comes back unchanged.
fn with_diff_first_notifications(mut run: Value, disclosures: RepoSarifDisclosures<'_>) -> Value {
    let notifications = diff_first_limitations(disclosures)
        .into_iter()
        .map(|(limitation, text)| {
            json!({
                "level": "warning",
                "descriptor": { "id": SARIF_DIFF_FIRST_NOTIFICATION_ID },
                "message": { "text": text },
                "properties": limitation
            })
        })
        .collect::<Vec<_>>();
    if notifications.is_empty() {
        return run;
    }
    let descriptor = json!({
        "id": SARIF_DIFF_FIRST_NOTIFICATION_ID,
        "shortDescription": {
            "text": "The repository's source is analyzed only through a diff, so this repo-wide report has no results for it."
        }
    });
    match run["tool"]["driver"]["notifications"].as_array_mut() {
        Some(declared) => declared.push(descriptor),
        None => run["tool"]["driver"]["notifications"] = json!([descriptor]),
    }
    let existing = run
        .get_mut("invocations")
        .and_then(|invocations| invocations.get_mut(0))
        .and_then(|invocation| invocation.get_mut("toolExecutionNotifications"))
        .and_then(Value::as_array_mut);
    match existing {
        Some(entries) => entries.extend(notifications),
        None => {
            run["invocations"] = json!([
                {
                    "executionSuccessful": true,
                    "toolExecutionNotifications": notifications
                }
            ]);
        }
    }
    run
}

fn sarif_document_repo_seam(
    rules: Vec<Value>,
    results: Vec<Value>,
    disclosures: RepoSarifDisclosures<'_>,
    results_bound: Option<&SarifResultsBound>,
) -> String {
    let RepoSarifDisclosures {
        limit_info,
        evidence_limitations,
        ..
    } = disclosures;
    let mut props = Map::new();
    props.insert("tool".to_string(), json!("ripr"));
    props.insert(
        "schema_version".to_string(),
        json!(RIPR_SARIF_SCHEMA_VERSION),
    );
    props.insert("scope".to_string(), json!("repo_seam"));
    // A failed evidence warm outranks the seam cut for `run_status` (the same
    // precedence as repo-exposure JSON): every seam is an opaque stand-in, so
    // no count read from the results is a complete answer.
    let evidence_failed = !evidence_limitations.is_empty();
    let mut limitations: Vec<Value> = Vec::new();
    match limit_info {
        None => {
            if !evidence_failed {
                props.insert("run_status".to_string(), json!("complete"));
            }
        }
        Some(info) => {
            if !evidence_failed {
                props.insert("run_status".to_string(), json!("seam_limit_applied"));
            }
            limitations.push(json!({
                "category": "repo_seam_limit_applied",
                "seams_analyzed": info.analyzed,
                "seams_total": info.total,
                "limit_source": info.source.as_str(),
                "control": "RIPR_REPO_EXPOSURE_SEAM_LIMIT"
            }));
        }
    }
    if evidence_failed {
        props.insert(
            "run_status".to_string(),
            json!(crate::output::repo_exposure::EVIDENCE_FAILED_RUN_STATUS),
        );
        limitations.extend(evidence_limitations.iter().map(evidence_limitation_value));
    }
    // `run_status` stays as it is, as in repo-exposure JSON
    // (RIPR-SPEC-0074): the Rust and Perl seam scan itself completed.
    limitations.extend(
        diff_first_limitations(disclosures)
            .into_iter()
            .map(|(limitation, _)| limitation),
    );
    if !limitations.is_empty() {
        props.insert("limitations".to_string(), Value::Array(limitations));
    }
    if let Some(bound) = results_bound {
        insert_sarif_bound_properties(&mut props, bound, "limited_results_bound");
    }
    let mut run = json!({
        "columnKind": SARIF_COLUMN_KIND,
        "tool": {
            "driver": {
                "name": "ripr",
                "semanticVersion": env!("CARGO_PKG_VERSION"),
                "informationUri": "https://github.com/EffortlessMetrics/ripr",
                "rules": rules
            }
        },
        "results": results,
        "properties": props
    });
    insert_repo_seam_notifications(&mut run, limit_info, evidence_limitations);
    if let Some(bound) = results_bound {
        insert_results_bound_notification(&mut run, bound);
    }
    json_pretty(json!({
        "$schema": SARIF_SCHEMA,
        "version": SARIF_VERSION,
        "runs": [with_diff_first_notifications(run, disclosures)]
    }))
}

const SARIF_SEAM_LIMIT_NOTIFICATION_ID: &str = "repo_seam_limit_applied";

/// #17411: a seam cut (`RIPR_REPO_EXPOSURE_SEAM_LIMIT`) was disclosed only
/// in ripr's own run properties, so a SARIF consumer that reads standard
/// fields saw a normal run with fewer results. Like the diff-scoped
/// incomplete-analysis notification (#17337), the cut gets a declared
/// notification and a warning-level `toolExecutionNotifications` entry: the
/// run executed and its results are valid, so `executionSuccessful` stays
/// true and no result or rule is added. A failed evidence warm adds its own
/// entries beside it. A run with neither emits no `invocations`.
fn insert_repo_seam_notifications(
    run: &mut Value,
    limit_info: Option<&SeamLimitInfo>,
    evidence_limitations: &[AnalysisLimitation],
) {
    let mut descriptors = Vec::new();
    let mut notifications = Vec::new();
    if let Some(info) = limit_info {
        descriptors.push(json!({
            "id": SARIF_SEAM_LIMIT_NOTIFICATION_ID,
            "shortDescription": {
                "text": "ripr analyzed only part of the seam inventory, so a short result list is not a complete result."
            }
        }));
        notifications.push(json!({
            "level": "warning",
            "descriptor": { "id": SARIF_SEAM_LIMIT_NOTIFICATION_ID },
            "message": { "text": format!(
                "ripr analyzed {} of {} seams because of the seam limit, so seams past the limit have no result here. {}",
                info.analyzed,
                info.total,
                crate::output::repo_exposure::repo_exposure_inventory_repair_route(&info.source)
            ) },
            "properties": {
                "seams_analyzed": info.analyzed,
                "seams_total": info.total,
                "limit_source": info.source.as_str(),
                "control": "RIPR_REPO_EXPOSURE_SEAM_LIMIT"
            }
        }));
    }
    if !evidence_limitations.is_empty() {
        let (descriptor, entries) = evidence_failed_notifications(evidence_limitations);
        descriptors.push(descriptor);
        notifications.extend(entries);
    }
    if notifications.is_empty() {
        return;
    }
    run["tool"]["driver"]["notifications"] = Value::Array(descriptors);
    run["invocations"] = json!([
        {
            "executionSuccessful": true,
            "toolExecutionNotifications": notifications
        }
    ]);
}

/// The declared notification and one warning-level
/// `toolExecutionNotifications` entry per failed-warm limitation, so a SARIF
/// consumer that reads invocations (not ripr properties) still sees that the
/// inventory is degraded. The run executed to completion, so
/// `executionSuccessful` stays true; no result or rule is added.
fn evidence_failed_notifications(limitations: &[AnalysisLimitation]) -> (Value, Vec<Value>) {
    let notifications: Vec<Value> = limitations
        .iter()
        .map(|limitation| {
            json!({
                "level": "warning",
                "descriptor": { "id": SARIF_EVIDENCE_FAILED_NOTIFICATION_ID },
                "message": { "text": match limitation.path.as_deref() {
                    Some(path) => format!(
                        "Rust path `{path}` could not be read and was skipped; tests and owners in it are not considered, so this inventory is not a complete result. {}",
                        limitation.recovery.detail
                    ),
                    None => format!(
                        "The seam-evidence pass failed; every seam is an opaque stand-in and this inventory is not a complete result. {}",
                        limitation.recovery.detail
                    ),
                } },
                "properties": evidence_limitation_value(limitation)
            })
        })
        .collect();
    let descriptor = json!({
        "id": SARIF_EVIDENCE_FAILED_NOTIFICATION_ID,
        "shortDescription": {
            "text": "The seam-evidence pass failed or a Rust path was unreadable; the inventory is limited, not complete."
        }
    });
    (descriptor, notifications)
}

fn sarif_document(
    scope: &str,
    rules: Vec<Value>,
    results: Vec<Value>,
    analysis_outcome: Option<&AnalysisOutcome>,
    revisions: Option<&crate::analysis::AnalyzedRevisions>,
    disclosures: SarifRunDisclosures<'_>,
) -> String {
    let mut properties = Map::new();
    properties.insert("tool".to_string(), json!("ripr"));
    properties.insert(
        "schema_version".to_string(),
        json!(RIPR_SARIF_SCHEMA_VERSION),
    );
    properties.insert("scope".to_string(), json!(scope));
    // RIPR-SPEC-0116 amendment: the run names the base and head it analyzed,
    // with the same field names the check JSON uses. Additive; absent for
    // diff-file, stdin and candidate-tree inputs.
    if let Some(revisions) = revisions {
        properties.insert("base".to_string(), json!(revisions.base_ref));
        if let Some(commit) = &revisions.base_commit {
            properties.insert("base_commit".to_string(), json!(commit));
        }
        if let Some(commit) = &revisions.merge_base_commit {
            properties.insert("merge_base_commit".to_string(), json!(commit));
        }
        let mut head = Map::new();
        head.insert(
            "source".to_string(),
            json!(crate::output::analyzed_revisions::head_source(revisions)),
        );
        if let Some(commit) = &revisions.head_commit {
            head.insert("commit".to_string(), json!(commit));
        }
        properties.insert("head".to_string(), Value::Object(head));
    }
    if let Some(outcome) = analysis_outcome {
        properties.insert(
            "run_status".to_string(),
            json!(if outcome.kind.is_complete() {
                "complete"
            } else {
                "incomplete"
            }),
        );
        properties.insert(
            "analysis_complete".to_string(),
            json!(outcome.kind.is_complete()),
        );
        properties.insert(
            "analysis_outcome".to_string(),
            serde_json::to_value(outcome).unwrap_or_else(
                |error| json!({"serialization_error": escape_message(&error.to_string())}),
            ),
        );
    }
    // Additive and absent when nothing was omitted, so ordinary clean runs
    // do not grow a zero-valued property. The omitted findings stay out of
    // `results`; this count only discloses the filter (#5091).
    if disclosures.omitted_not_current > 0 {
        properties.insert(
            "omitted_not_current".to_string(),
            json!(disclosures.omitted_not_current),
        );
    }
    // Additive and absent when no owner opted out (#13819).
    if disclosures.withheld_by_owner_opt_out > 0 {
        properties.insert(
            "withheld_by_owner_opt_out".to_string(),
            json!(disclosures.withheld_by_owner_opt_out),
        );
    }
    if disclosures.folded_same_line > 0 {
        properties.insert(
            "folded_same_line_results".to_string(),
            json!(disclosures.folded_same_line),
        );
    }
    if let Some(bound) = disclosures.results_bound {
        insert_sarif_bound_properties(&mut properties, bound, "incomplete");
    }
    let mut run = json!({
        "columnKind": SARIF_COLUMN_KIND,
        "tool": {
            "driver": {
                "name": "ripr",
                "semanticVersion": env!("CARGO_PKG_VERSION"),
                "informationUri": "https://github.com/EffortlessMetrics/ripr",
                "rules": rules
            }
        },
        "results": results,
        "properties": properties
    });
    if let Some(outcome) = analysis_outcome.filter(|outcome| !outcome.kind.is_complete()) {
        insert_incomplete_analysis_notification(&mut run, outcome);
    }
    if let Some(bound) = disclosures.results_bound {
        insert_results_bound_notification(&mut run, bound);
    }
    json_pretty(json!({
        "$schema": SARIF_SCHEMA,
        "version": SARIF_VERSION,
        "runs": [run]
    }))
}

const SARIF_ANALYSIS_INCOMPLETE_NOTIFICATION_ID: &str = "analysis_incomplete";

/// #17337: an incomplete analysis (partial scope, unsupported input, a
/// producer failure) said so only in ripr's own run properties, so code
/// scanning, which reads `invocations`, showed an empty result set as a clean
/// scan. Declare a notification and attach a warning-level
/// `toolExecutionNotifications` entry naming the outcome. A producer failure
/// is an unsuccessful execution; a partial or unsupported input ran to the
/// end of what it could read.
fn insert_incomplete_analysis_notification(run: &mut Value, outcome: &AnalysisOutcome) {
    let kind = outcome.kind.as_str();
    let failed = matches!(
        outcome.kind,
        AnalysisOutcomeKind::AnalysisFailed | AnalysisOutcomeKind::UnsupportedInput
    );
    run["tool"]["driver"]["notifications"] = json!([
        {
            "id": SARIF_ANALYSIS_INCOMPLETE_NOTIFICATION_ID,
            "shortDescription": {
                "text": "ripr did not analyze the whole change, so an empty or short result list is not a clean result."
            }
        }
    ]);
    run["invocations"] = json!([
        {
            // ripr could not analyze the requested input at all: an
            // unsuccessful execution with an error (SARIF 2.1.0 3.20.14,
            // 3.20.21). A partial run did execute and its results are
            // probably valid: a warning (3.58.6).
            "executionSuccessful": !failed,
            "toolExecutionNotifications": [
                {
                    "level": if failed { "error" } else { "warning" },
                    "descriptor": { "id": SARIF_ANALYSIS_INCOMPLETE_NOTIFICATION_ID },
                    "message": {
                        "text": format!(
                            "ripr's analysis of this change is incomplete (`{kind}`), so missing results are not a clean result. Run `ripr check` locally to see what was left out."
                        )
                    },
                    "properties": { "analysis_outcome": kind }
                }
            ]
        }
    ]);
}

fn json_pretty(value: Value) -> String {
    match serde_json::to_string_pretty(&value) {
        Ok(mut rendered) => {
            rendered.push('\n');
            rendered
        }
        Err(err) => format!(
            "{{\"version\":\"{SARIF_VERSION}\",\"runs\":[],\"properties\":{{\"render_error\":\"{}\"}}}}\n",
            escape_message(err.to_string().as_str())
        ),
    }
}

/// The notification id every SARIF refusal document declares and references.
/// One declared id — the typed identity and repair route ride in the
/// notification's property bag and the run's properties, never in a
/// dynamically named rule.
const SARIF_REFUSAL_NOTIFICATION_ID: &str = "run_refused";

/// Render a SARIF 2.1.0 refusal document for a run that never analyzed
/// (#7332). Schema-valid and code-scanning-uploadable: one run with an
/// `invocations[].toolConfigurationNotifications` entry naming the typed
/// refusal identity and repair route, an empty `results` array, and the
/// ripr property bag echoing the invocation context. A SARIF consumer gets
/// a parseable document that says the run refused — never zero bytes that
/// could read as "the tool was never invoked".
pub(crate) fn render_refusal_sarif(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
) -> String {
    render_refusal_sarif_scoped(notice, root, base, "finding")
}

/// The `repo-sarif` refusal (#14499): the same refusal run as
/// [`render_refusal_sarif`], with the `repo_seam` scope its results use.
pub(crate) fn render_repo_refusal_sarif(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
) -> String {
    render_refusal_sarif_scoped(notice, root, base, "repo_seam")
}

/// [`render_repo_refusal_sarif`], minified like `repo-sarif-compact`.
pub(crate) fn render_repo_refusal_sarif_compact(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
) -> String {
    minify_sarif_document(&render_repo_refusal_sarif(notice, root, base))
}

fn render_refusal_sarif_scoped(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
    scope: &str,
) -> String {
    let mut properties = Map::new();
    properties.insert("tool".to_string(), json!("ripr"));
    properties.insert(
        "schema_version".to_string(),
        json!(RIPR_SARIF_SCHEMA_VERSION),
    );
    properties.insert("scope".to_string(), json!(scope));
    properties.insert("run_status".to_string(), json!("refused"));
    properties.insert("refusal_identity".to_string(), json!(notice.identity));
    properties.insert("repair_route".to_string(), json!(notice.repair_route));
    properties.insert(
        "root".to_string(),
        json!(crate::output::path::display_path(root)),
    );
    if let Some(base) = base {
        properties.insert("base".to_string(), json!(base));
    }
    let document = json!({
        "$schema": SARIF_SCHEMA,
        "version": SARIF_VERSION,
        "runs": [
            {
                "tool": {
                    "driver": {
                        "name": "ripr",
                        "semanticVersion": env!("CARGO_PKG_VERSION"),
                        "informationUri": "https://github.com/EffortlessMetrics/ripr",
                        "notifications": [
                            {
                                "id": SARIF_REFUSAL_NOTIFICATION_ID,
                                "shortDescription": {
                                    "text": "The run refused to analyze; the invocation notification carries the typed identity and repair route."
                                }
                            }
                        ]
                    }
                },
                "invocations": [
                    {
                        "executionSuccessful": false,
                        "toolConfigurationNotifications": [
                            {
                                "level": "error",
                                "descriptor": { "id": SARIF_REFUSAL_NOTIFICATION_ID },
                                "message": { "text": notice.message },
                                "properties": {
                                    "identity": notice.identity,
                                    "repair_route": notice.repair_route
                                }
                            }
                        ]
                    }
                ],
                "results": [],
                "properties": properties
            }
        ]
    });
    json_pretty(document)
}

fn finding_result(
    root: &Path,
    anchor: &CheckoutAnchor,
    finding: &Finding,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
    today: &str,
) -> Option<Value> {
    // The shared effective severity (#17756): an unconfirmed reach claim is
    // a `note` result, the level the human report prints.
    let severity = crate::output::finding_severity::effective_finding_severity(finding, config);
    let level = sarif_level(severity)?;
    let rule_id = finding_rule_id(&finding.class);
    // The location and fingerprints must not move with `--root` spelling:
    // an absolute root would otherwise leak the checkout path into the uri
    // and change every fingerprint between a local and a CI run. The text
    // stays `normalize_path` so existing fingerprints (a literal `%` in a
    // file name, for instance) do not change for a relative root. The
    // anchor resolves it from the checkout top level, so a workspace-member
    // root still names the file code scanning finds there.
    let file = normalize_path(&anchor.relative_path(root, &finding.probe.location.file));
    let line = finding.probe.location.line;
    let mut result = Map::new();
    result.insert("ruleId".to_string(), json!(rule_id));
    result.insert("level".to_string(), json!(level));
    result.insert(
        "message".to_string(),
        json!({ "text": finding_message(finding) }),
    );
    result.insert(
        "locations".to_string(),
        json!([physical_location(
            &file,
            line,
            Some(finding.probe.location.column)
        )]),
    );
    result.insert(
        "partialFingerprints".to_string(),
        json!({ "riprFingerprintV1": finding_fingerprint(&rule_id, finding, &file) }),
    );
    // #2627: also emit the identity as a top-level `fingerprints` entry for
    // SARIF consumers that read it. GitHub's SARIF docs say code scanning
    // only uses `partialFingerprints.primaryLocationLineHash`, which
    // `upload-sarif` computes from source (#17458).
    result.insert(
        "fingerprints".to_string(),
        json!({ "riprFingerprintV1": finding_fingerprint(&rule_id, finding, &file) }),
    );
    result.insert(
        "properties".to_string(),
        finding_properties(finding, severity),
    );
    if let Some(suppression) = active_exposure_suppression(root, finding, suppressions, today) {
        result.insert(
            "suppressions".to_string(),
            json!([suppression_metadata(suppression)]),
        );
    }
    Some(Value::Object(result))
}

fn seam_result(
    entry: &ClassifiedSeam,
    ordinal: usize,
    config: &RiprConfig,
    anchor: &CheckoutAnchor,
) -> Option<Value> {
    let severity = config
        .severity_for_file(entry.seam.file())
        .for_seam(entry.class);
    let level = sarif_level(severity)?;
    let rule_id = seam_rule_id(entry.class);
    // A seam's file is root-relative; the anchor resolves it from the
    // checkout top level, the base code scanning resolves uris against.
    let file = normalize_path(&anchor.root_relative_path(entry.seam.file()));
    let line = entry.seam.display_line();
    let mut result = Map::new();
    result.insert("ruleId".to_string(), json!(rule_id));
    result.insert("level".to_string(), json!(level));
    result.insert(
        "message".to_string(),
        json!({ "text": seam_message(entry) }),
    );
    result.insert(
        "locations".to_string(),
        json!([physical_location(&file, line, None)]),
    );
    result.insert(
        "partialFingerprints".to_string(),
        json!({ "riprFingerprintV1": seam_fingerprint(&rule_id, entry, &file, ordinal) }),
    );
    // #2627: also emit the identity as top-level `fingerprints`; GitHub code
    // scanning itself matches by `primaryLocationLineHash` (see above).
    result.insert(
        "fingerprints".to_string(),
        json!({ "riprFingerprintV1": seam_fingerprint(&rule_id, entry, &file, ordinal) }),
    );
    result.insert("properties".to_string(), seam_properties(entry, severity));
    if entry.class == SeamGripClass::Suppressed {
        result.insert(
            "suppressions".to_string(),
            json!([{
                "kind": "external",
                "justification": "seam is classified as suppressed by ripr configuration",
                "properties": {
                    "source": "ripr",
                    "grip_class": entry.class.as_str()
                }
            }]),
        );
    }
    Some(Value::Object(result))
}

fn sarif_level(severity: ConfigSeverity) -> Option<&'static str> {
    match severity {
        ConfigSeverity::Off => None,
        ConfigSeverity::Info | ConfigSeverity::Note => Some("note"),
        ConfigSeverity::Warning => Some("warning"),
    }
}

fn physical_location(file: &str, line: usize, column: Option<usize>) -> Value {
    let uri = sarif_uri_reference(file);
    let file = uri.as_str();
    // SARIF 2.1.0: `region` is optional. When the finding has no known line
    // (line == 0 — an unlocated probe or a producer bug), omit the region
    // entirely rather than fabricating startLine:1, which would point SARIF
    // viewers (GitHub code scanning, VS Code) at the wrong line (#2407).
    if line == 0 {
        return json!({
            "physicalLocation": {
                "artifactLocation": { "uri": file }
            }
        });
    }
    let mut region = Map::new();
    region.insert("startLine".to_string(), json!(line));
    if let Some(column) = column
        && column > 0
    {
        region.insert("startColumn".to_string(), json!(column));
    }
    json!({
        "physicalLocation": {
            "artifactLocation": { "uri": file },
            "region": region
        }
    })
}

fn finding_properties(finding: &Finding, severity: ConfigSeverity) -> Value {
    let mut properties = Map::new();
    properties.insert("tool".to_string(), json!("ripr"));
    properties.insert("kind".to_string(), json!("finding"));
    properties.insert("finding_id".to_string(), json!(finding.id.as_str()));
    if let Some(gap) = &finding.canonical_gap {
        properties.insert("canonical_gap_id".to_string(), json!(gap.id.as_str()));
        properties.insert(
            "canonical_gap".to_string(),
            json!({
                "id": gap.id.as_str(),
                "language": gap.language.as_str(),
                "file": display_path_text(&gap.file),
                "owner": gap.owner.as_str(),
                "behavior_kind": gap.behavior_kind.as_str(),
                "probe_kind": gap.probe_kind.as_str(),
                "normalized_discriminator": gap.normalized_discriminator.as_str()
            }),
        );
    }
    properties.insert("probe_id".to_string(), json!(finding.probe.id.0.as_str()));
    properties.insert("classification".to_string(), json!(finding.class.as_str()));
    properties.insert("severity".to_string(), json!(severity.as_str()));
    properties.insert(
        "probe_family".to_string(),
        json!(finding.probe.family.as_str()),
    );
    properties.insert(
        "probe_delta".to_string(),
        json!(finding.probe.delta.as_str()),
    );
    properties.insert(
        "confidence".to_string(),
        json!(crate::domain::contract_confidence(finding.confidence)),
    );
    if let Some(owner) = &finding.probe.owner {
        properties.insert("owner".to_string(), json!(owner.0.as_str()));
    }
    if let Some(language) = finding.language {
        properties.insert("language".to_string(), json!(language.as_str()));
    }
    if let Some(status) = finding.language_status {
        properties.insert("language_status".to_string(), json!(status.as_str()));
    }
    if let Some(kind) = finding.owner_kind {
        properties.insert("owner_kind".to_string(), json!(kind.as_str()));
    }
    if let Some(kind) = finding.static_limit_kind {
        properties.insert("static_limit_kind".to_string(), json!(kind.as_str()));
    }
    if let Some(actionability) = preview_actionability_for(finding) {
        properties.insert(
            "preview_actionability".to_string(),
            preview_actionability_json_value(&actionability),
        );
    }
    let python_card = python_repair_card(finding);
    if let Some(card) = &python_card {
        properties.insert(
            "python_repair_card".to_string(),
            python_repair_card_json_value(card),
        );
    } else if let Some(no_action) = python_no_action_properties(finding) {
        properties.insert("python_no_action".to_string(), no_action);
    } else if let Some(route) = python_repair_route(finding) {
        properties.insert(
            "python_repair_route".to_string(),
            python_repair_route_json_value(&route),
        );
    }
    if let Some(card) = typescript_preview_card(finding) {
        properties.insert(
            "typescript_preview_card".to_string(),
            typescript_preview_card_json_value(&card),
        );
    }
    if let Some(card) = perl_preview_projection_json(finding) {
        properties.insert("perl_preview_card".to_string(), card);
    }
    properties.insert(
        "changed_expression".to_string(),
        json!(finding.probe.expression.as_str()),
    );
    properties.insert("ripr".to_string(), finding_ripr_properties(finding));
    properties.insert(
        "stop_reasons".to_string(),
        json!(
            finding
                .effective_stop_reasons()
                .iter()
                .map(|reason| reason.as_str())
                .collect::<Vec<_>>()
        ),
    );
    properties.insert(
        "related_tests_total".to_string(),
        json!(finding.related_tests_total()),
    );
    properties.insert(
        "related_tests".to_string(),
        json!(
            finding
                .related_tests
                .iter()
                .take(5)
                .map(related_test_properties)
                .collect::<Vec<_>>()
        ),
    );
    properties.insert(
        "flow_sinks".to_string(),
        json!(
            finding
                .flow_sinks
                .iter()
                .map(|sink| {
                    json!({
                        "kind": sink.kind.as_str(),
                        "text": sink.text.as_str(),
                        "line": sink.line,
                        "owner": sink.owner.as_ref().map(|owner| owner.0.as_str())
                    })
                })
                .collect::<Vec<_>>()
        ),
    );
    properties.insert(
        "observed_values".to_string(),
        value_facts(&finding.activation.observed_values),
    );
    if let Some(total) = elided_observed_values_total(&finding.activation.observed_values) {
        properties.insert("observed_values_total".to_string(), json!(total));
    }
    properties.insert(
        "missing_discriminators".to_string(),
        missing_discriminators(&finding.activation.missing_discriminators),
    );
    // RIPR-SPEC-0088 §PR8: use the shared reconciliation fn so SARIF
    // suggested_next_action agrees with the human and JSON surfaces.
    properties.insert(
        "suggested_next_action".to_string(),
        json!(reconcile_next_step(finding)),
    );
    Value::Object(properties)
}

fn python_no_action_properties(finding: &Finding) -> Option<Value> {
    if finding.language != Some(LanguageId::Python)
        || finding.language_status != Some(LanguageStatus::Preview)
    {
        return None;
    }
    if let Some(no_action_kind) = python_ordinary_no_action_kind(finding) {
        return Some(python_ordinary_no_action_properties(
            finding,
            no_action_kind,
        ));
    }
    python_static_limit_no_action_properties(finding)
}

fn python_ordinary_no_action_kind(finding: &Finding) -> Option<&'static str> {
    match &finding.class {
        ExposureClass::Exposed => Some("already_observed"),
        ExposureClass::NoStaticPath => Some("no_related_test"),
        ExposureClass::WeaklyExposed if python_finding_is_heuristic_only(finding) => {
            Some("heuristic_only")
        }
        _ => None,
    }
}

/// #17795: the producer's repair placement for a card-less weak Python
/// finding, the same facts `check --format json` carries in
/// `repair_placement`. Advisory review context: it names no missing
/// discriminator and is not a repair card, agent packet or receipt.
fn python_repair_route_json_value(route: &PythonRepairRoute<'_>) -> Value {
    let mut suggested_location = serde_json::Map::new();
    suggested_location.insert("test_file".to_string(), json!(route.test_file));
    suggested_location.insert("test_name".to_string(), json!(route.test_name));
    if let Some(node_id) = route.test_node_id {
        suggested_location.insert("pytest_node_id".to_string(), json!(node_id));
    }
    let mut verify = serde_json::Map::new();
    verify.insert("command".to_string(), json!(route.verify_command));
    if let Some(cwd) = route.verify_cwd {
        verify.insert("cwd".to_string(), json!(cwd));
    }
    verify.insert("confidence".to_string(), json!(route.verify_confidence));
    json!({
        "source": "check_python_preview",
        "language": "python",
        "language_status": "preview",
        "authority_boundary": "preview_advisory_only",
        "repair_card_present": false,
        "repair_packet_ready": false,
        "missing_check": route.missing_check,
        "suggested_location": Value::Object(suggested_location),
        "verify": Value::Object(verify),
    })
}

fn python_ordinary_no_action_properties(finding: &Finding, no_action_kind: &str) -> Value {
    let changed_owner = finding.probe.owner.as_ref().map(|owner| owner.0.as_str());
    let stop_conditions = python_ordinary_no_action_stop_conditions(finding, no_action_kind);
    json!({
        "source": "check_python_preview",
        "language": "python",
        "language_status": "preview",
        "authority_boundary": PYTHON_PREVIEW_AUTHORITY_BOUNDARY,
        "repairability": "no_action",
        "repair_packet_ready": false,
        "repair_card_present": false,
        "gap_state": no_action_kind,
        "no_action_kind": no_action_kind,
        "changed_owner": changed_owner,
        "why_not_actionable": python_ordinary_no_action_reason(no_action_kind),
        "verify": {
            "command": Value::Null,
            "status": "not_applicable_no_action"
        },
        "receipt": {
            "command": Value::Null,
            "status": "not_applicable_no_action"
        },
        "stop_conditions": stop_conditions,
        "limits": [
            "Syntax-first Python preview evidence only.",
            "No repair card or agent packet emitted for no-action Python states.",
            "No source edits, generated tests, mutation execution, provider calls, or gate authority."
        ]
    })
}

fn python_ordinary_no_action_reason(no_action_kind: &str) -> &'static str {
    match no_action_kind {
        "already_observed" => {
            "Current Python test evidence already observes the changed behavior; no missing proof was routed."
        }
        "no_related_test" => {
            "No related Python test was statically linked, so RIPR cannot choose a safe edit target."
        }
        "heuristic_only" => {
            "Only heuristic Python related-test proximity was found, so bounded repair routing would overclaim."
        }
        _ => "Python preview did not find a bounded repair route.",
    }
}

fn python_ordinary_no_action_stop_conditions(
    finding: &Finding,
    no_action_kind: &str,
) -> Vec<&'static str> {
    let mut stop_conditions = finding
        .effective_stop_reasons()
        .iter()
        .map(|reason| reason.as_str())
        .collect::<Vec<_>>();
    if stop_conditions.is_empty() {
        stop_conditions.push(match no_action_kind {
            "already_observed" => "missing_proof_already_observed",
            "no_related_test" => "related_python_test_not_found",
            "heuristic_only" => "related_test_link_uncertain",
            _ => "no_repair_packet_emitted",
        });
    }
    stop_conditions
}

fn python_static_limit_no_action_properties(finding: &Finding) -> Option<Value> {
    let static_limit_kind = finding.static_limit_kind?;
    let static_limit_kind = static_limit_kind.as_str();
    let stop_reasons = finding
        .effective_stop_reasons()
        .iter()
        .map(|reason| reason.as_str())
        .collect::<Vec<_>>();
    let changed_owner = finding.probe.owner.as_ref().map(|owner| owner.0.as_str());
    let why_not_actionable = python_static_limit_detail(finding, static_limit_kind);

    Some(json!({
        "source": "check_python_preview",
        "language": "python",
        "language_status": "preview",
        "authority_boundary": PYTHON_PREVIEW_AUTHORITY_BOUNDARY,
        "repairability": "analyzer_limitation",
        "repair_packet_ready": false,
        "repair_card_present": false,
        "gap_state": "static_limitation",
        "no_action_kind": "static_limit",
        "static_limit_kind": static_limit_kind,
        "changed_owner": changed_owner,
        "why_not_actionable": why_not_actionable,
        "verify": {
            "command": Value::Null,
            "status": "not_applicable_static_limit"
        },
        "receipt": {
            "command": Value::Null,
            "status": "not_applicable_static_limit"
        },
        "stop_conditions": stop_reasons,
        "limits": [
            "Syntax-first Python preview evidence only.",
            "No repair card or agent packet emitted for static limits.",
            "No source edits, generated tests, mutation execution, provider calls, or gate authority."
        ]
    }))
}

fn python_static_limit_detail(finding: &Finding, static_limit_kind: &str) -> String {
    finding
        .missing
        .iter()
        .find_map(|detail| non_empty(detail).map(ToString::to_string))
        .or_else(|| {
            finding
                .evidence
                .iter()
                .find(|detail| {
                    detail.contains("static_limit") || detail.contains(static_limit_kind)
                })
                .cloned()
        })
        .unwrap_or_else(|| {
            format!(
                "Python preview reported static limit `{static_limit_kind}` without a bounded repair route."
            )
        })
}

fn non_empty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn seam_properties(entry: &ClassifiedSeam, severity: ConfigSeverity) -> Value {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let mut properties = json!({
        "tool": "ripr",
        "kind": "seam",
        "seam_id": seam.id().as_str(),
        "grip_class": entry.class.as_str(),
        "severity": severity.as_str(),
        "seam_kind": seam.kind().as_str(),
        "owner": seam.owner(),
        "expression": seam.expression(),
        "expected_sink": seam.expected_sink().as_str(),
        "required_discriminator": seam.required_discriminator().as_str(),
        "headline_eligible": entry.class.is_headline_eligible(),
        "evidence": {
            "reach": stage_properties(&evidence.reach),
            "activate": stage_properties(&evidence.activate),
            "propagate": stage_properties(&evidence.propagate),
            "observe": stage_properties(&evidence.observe),
            "discriminate": stage_properties(&evidence.discriminate)
        },
        "related_tests_total": evidence.related_tests.len(),
        "related_tests": evidence
            .related_tests
            .iter()
            .take(8)
            .map(|test| json!({
                "name": test.test_name.as_str(),
                "file": normalize_path(&test.file),
                "line": test.line,
                "oracle_kind": test.oracle_kind.as_str(),
                "oracle_strength": test.oracle_strength.as_str(),
                "evidence_summary": test.evidence_summary.as_str(),
                "relation_reason": test.relation_reason.as_str(),
                "relation_confidence": test.relation_confidence.as_str()
            }))
            .collect::<Vec<_>>(),
        "observed_values": value_facts(&evidence.observed_values),
        "missing_discriminators": missing_discriminators(&evidence.missing_discriminators)
    });
    if let (Some(total), Some(object)) = (
        elided_observed_values_total(&evidence.observed_values),
        properties.as_object_mut(),
    ) {
        object.insert("observed_values_total".to_string(), json!(total));
    }
    properties
}

fn finding_ripr_properties(finding: &Finding) -> Value {
    json!({
        "reach": stage_properties(&finding.ripr.reach),
        "infect": stage_properties(&finding.ripr.infect),
        "propagate": stage_properties(&finding.ripr.propagate),
        "observe": stage_properties(&finding.ripr.reveal.observe),
        "discriminate": stage_properties(&finding.ripr.reveal.discriminate)
    })
}

fn stage_properties(stage: &StageEvidence) -> Value {
    json!({
        "state": stage.state.as_str(),
        "confidence": stage.confidence.as_str(),
        "summary": stage.summary.as_str()
    })
}

fn related_test_properties(test: &RelatedTest) -> Value {
    json!({
        "name": test.name.as_str(),
        "file": normalize_path(&test.file),
        "line": test.line,
        "oracle_kind": test.oracle_kind.as_str(),
        "oracle_strength": test.oracle_strength.as_str(),
        "oracle": test.oracle.as_deref()
    })
}

/// The bounded observed-value projection (`output::observed_values`); the
/// call site discloses `observed_values_total` when the cap drops values.
fn value_facts<T: crate::output::observed_values::SourceValue + serde::Serialize>(
    values: &[T],
) -> Value {
    json!(bounded_observed_values(values))
}

fn missing_discriminators(missing: &[MissingDiscriminatorFact]) -> Value {
    json!(
        missing
            .iter()
            .map(|missing| {
                json!({
                    "value": missing.value.as_str(),
                    "reason": missing.reason.as_str(),
                    "flow_sink": missing.flow_sink.as_ref().map(|sink| {
                        json!({
                            "kind": sink.kind.as_str(),
                            "text": sink.text.as_str(),
                            "line": sink.line,
                            "owner": sink.owner.as_ref().map(|owner| owner.0.as_str())
                        })
                    })
                })
            })
            .collect::<Vec<_>>()
    )
}

/// The policy entry that suppresses `finding`'s result, decided by the same
/// rule `ripr check --suppression-policy` and the badges use (#15377), so a
/// `path` glob or `static_class` entry marks a code-scanning alert too.
fn active_exposure_suppression<'a>(
    root: &Path,
    finding: &Finding,
    suppressions: &'a [SuppressionEntry],
    today: &str,
) -> Option<&'a SuppressionEntry> {
    crate::output::suppressions::matching_exposure_entry(
        &crate::output::suppressions::CheckSuppressionCandidate::for_finding(root, finding),
        suppressions,
        today,
    )
}

fn suppression_metadata(entry: &SuppressionEntry) -> Value {
    json!({
        "kind": "external",
        "justification": entry.reason.as_str(),
        "properties": {
            "source": "ripr",
            "suppression_kind": entry.kind.as_str(),
            "owner": entry.owner.as_str(),
            "expires": entry.expires.as_deref(),
            "block_line": entry.block_line
        }
    })
}

/// One-line alert text for GitHub code scanning, which shows `message.text`
/// verbatim (#11219, #15374): the missing check (when the analyzer named one),
/// what the static evidence suggests about the changed code in the same plain
/// words the human summary uses, then the reconciled next step. Source text is
/// whitespace-collapsed and length-bounded; the class token, probe family and
/// the full evidence stay in `ruleId` and `properties`.
fn finding_message(finding: &Finding) -> String {
    let mut parts = Vec::new();
    // #11219: lead with the missing check when the analyzer named one, so no
    // bound can drop it; the full list stays in
    // `properties.missing_discriminators`.
    if let Some(missing) = finding.activation.missing_discriminators.first() {
        let reason = bounded_single_line(&missing.reason, MAX_MISSING_CHECK_CHARS);
        if !reason.is_empty() {
            parts.push(sentence(&format!("Missing check: {reason}")));
        }
    }
    // #17795: a card-less weak Python finding names no discriminator, but
    // its producer recorded the missing-check guidance and a suggested test,
    // which human and JSON print. Lead with the guidance and name the test.
    let route = python_repair_route(finding)
        .filter(|_| finding.activation.missing_discriminators.is_empty());
    if let Some(missing) = route
        .as_ref()
        .and_then(|route| route.missing_check.as_deref())
    {
        let missing = bounded_single_line(missing, MAX_ROUTE_GUIDANCE_CHARS);
        parts.push(sentence(&format!("Missing check: {missing}")));
    }
    let source =
        super::flow_sink_line::wrapped_python_preview(finding).unwrap_or(&finding.probe.expression);
    let expression = bounded_single_line(source, MAX_EXPRESSION_CHARS);
    let subject = if expression.is_empty() {
        "The changed code".to_string()
    } else {
        // #18960: a backtick inside the changed code must not close the quote.
        format!(
            "Changed code {}",
            crate::output::markdown::code_span(&expression)
        )
    };
    parts.push(format!(
        "{subject} {}.",
        finding_class_message_predicate(finding)
    ));
    if let Some(route) = &route {
        parts.push(format!(
            "Suggested test: `{}`; verify `{}` (preview advisory).",
            route.test_display(),
            route.verify_display()
        ));
    }
    // RIPR-SPEC-0088 §PR8: the SARIF message text is a machine-consumed surface.
    // Use the shared reconciliation fn (not the raw field) so the embedded
    // "Next step" agrees with suggested_next_action and the other surfaces. It
    // is never cut, so a blocked-state or complete-packet disclosure at its end
    // survives; only whitespace and the internal analyzer-routing sentence go.
    if finding.recommended_next_step.is_some() {
        let step = alert_next_step(&reconcile_next_step(finding));
        if !step.is_empty() {
            parts.push(format!("Next step: {step}"));
        }
    }
    parts.join(" ")
}

/// What the static evidence suggests about the changed code, completing
/// "Changed code `x` ...". Mirrors the human summary vocabulary ("appear
/// noticed by tests", "partly noticed", "reached but not noticed", "no test
/// path", "unclear") and states no runtime verdict.
///
/// The two classes whose plain name claims a reaching test ("partly
/// noticed", "reached") claim it only when reach is `yes` and not callee-only,
/// the same guard the human hint and Summary apply (#7003, #7330, #15295).
/// Owner reach alone does not reach the changed expression: when tests call
/// the owner but infection is `no` (a skipped branch, a default every call
/// overrides) or anything short of `yes`, the message stays at the owner
/// level instead of saying the change is reached.
fn finding_class_message_predicate(finding: &Finding) -> &'static str {
    let reach_established = finding.ripr.reach.state == StageState::Yes
        && !finding
            .ripr
            .reach
            .summary
            .starts_with(crate::domain::CALLEE_ONLY_REACH_PREFIX);
    match &finding.class {
        ExposureClass::ReachableUnrevealed if !reach_established => {
            "has no assertion that appears to notice a change, and test reach to it is not established"
        }
        ExposureClass::WeaklyExposed if !reach_established => {
            "has only a weak check that may notice a change, and test reach to it is not established"
        }
        ExposureClass::ReachableUnrevealed if finding.ripr.infect.state == StageState::No => {
            "is in code tests call, but no test input appears to exercise it"
        }
        ExposureClass::ReachableUnrevealed if finding.ripr.infect.state != StageState::Yes => {
            "is in code tests call, but whether a test input exercises it is not established"
        }
        ExposureClass::Exposed => "appears noticed by tests",
        ExposureClass::WeaklyExposed => "is only partly noticed by tests",
        ExposureClass::ReachableUnrevealed => {
            "is reached by tests, but no assertion appears to notice a change"
        }
        ExposureClass::NoStaticPath => "has no test path that static analysis could find",
        ExposureClass::InfectionUnknown => {
            "may be reached by tests, but static analysis cannot tell whether their inputs exercise it"
        }
        ExposureClass::PropagationUnknown => {
            "may be reached by tests, but static analysis cannot tell whether a wrong result reaches an assertion"
        }
        ExposureClass::StaticUnknown => "could not be judged by static analysis",
    }
}

/// Longest changed-code excerpt a finding message quotes (#15374).
const MAX_EXPRESSION_CHARS: usize = 120;
/// Longest missing-check reason a finding message quotes (#15374).
const MAX_MISSING_CHECK_CHARS: usize = 160;
/// Longest Python route guidance a finding message quotes (#17795). The
/// producer's guidance states its context first and ends with the
/// imperative ("Add an assertion on the changed owner's output"), so the
/// discriminator-reason bound would cut exactly the remedy.
const MAX_ROUTE_GUIDANCE_CHARS: usize = 320;

/// Collapses every whitespace run (newlines and source indentation included)
/// to one space, trims the ends, and cuts to `max_chars` with a trailing
/// `...` when longer. Display only: fingerprints never read this text.
fn bounded_single_line(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut bounded: String = collapsed
        .chars()
        .take(max_chars.saturating_sub(3))
        .collect();
    // Drop trailing dots and joining punctuation too, so a cut after `self.`
    // or `etc.` reads `self...`, never `self....`.
    let kept = bounded
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ':' | ';'))
        .len();
    bounded.truncate(kept);
    bounded.push_str("...");
    bounded
}

/// Ends `text` with exactly one sentence terminator: a text already ending in
/// `.`, `!`, `?` or a `...` cut is kept, so a cut never reads `....`; a
/// trailing `,`, `:` or `;` is dropped first, so it never reads `:.`.
fn sentence(text: &str) -> String {
    let text = text.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | ';'));
    if text.ends_with(['.', '!', '?']) {
        text.to_string()
    } else {
        format!("{text}.")
    }
}

/// The reconciled next step as alert text: one line. Only line breaks and the
/// indentation around them become one space; spaces inside a line stay, so a
/// quoted literal (an exact error message to assert) keeps its bytes. The
/// internal analyzer route stays out of the next step itself (#15309).
fn alert_next_step(step: &str) -> String {
    step.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn seam_message(entry: &ClassifiedSeam) -> String {
    let title = seam_class_title(&entry.class);
    let expression = bounded_single_line(entry.seam.expression(), MAX_EXPRESSION_CHARS);
    if expression.is_empty() {
        format!("{title}.")
    } else {
        format!(
            "{title}: {}.",
            crate::output::markdown::code_span(&expression)
        )
    }
}

/// Keep a supported native finding/probe identity across display-line moves.
/// Location-bound producer IDs retain their own limits; the renderer does not
/// infer semantic equivalence or alias historical suppression selectors.
fn finding_fingerprint(rule_id: &str, finding: &Finding, file: &str) -> String {
    format!("{rule_id}|{}|{}|{file}", finding.id, finding.probe.id.0)
}

/// Line- and offset-independent seam alert identity (#11219).
///
/// `rule_id | normalized_file | identity_hash | ordinal`. The hash covers the
/// owner, seam kind and whitespace-collapsed expression; `ordinal` ranks
/// textual duplicates of one `(file, owner, kind, expression)` group (see
/// [`seam_ordinals`]). Neither the display line nor the byte offset is read,
/// so an unrelated edit above a seam keeps its code-scanning alert. The
/// analysis `SeamId` is offset-derived and is deliberately not used here.
fn seam_fingerprint(rule_id: &str, entry: &ClassifiedSeam, file: &str, ordinal: usize) -> String {
    format!(
        "{rule_id}|{file}|{}|{ordinal}",
        seam_identity_hash(entry, file)
    )
}

/// Canonical identity text with length-prefixed fields so no field can bleed
/// into its neighbour (`a|b` + `c` never equals `a` + `b|c`).
fn seam_identity_text(entry: &ClassifiedSeam, file: &str) -> String {
    let expression = collapse_whitespace_outside_strings(entry.seam.expression());
    let kind = entry.seam.kind().as_str();
    let owner = entry.seam.owner();
    format!(
        "{}:{file}{}:{owner}{}:{kind}{}:{expression}",
        file.len(),
        owner.len(),
        kind.len(),
        expression.len()
    )
}

/// Collapses runs of whitespace between tokens to one space and trims the ends,
/// but keeps the contents of string literals byte for byte: `"a  b"` and
/// `"a b"` are different expressions, so a baseline must not conflate them.
/// Handles `"..."` with backslash escapes and raw strings (`r"..."`,
/// `r#"..."#`); an unterminated literal keeps the rest of the text verbatim
/// (fail closed toward distinct fingerprints).
fn collapse_whitespace_outside_strings(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut pending_space = false;
    while index < chars.len() {
        let current = chars[index];
        if current.is_whitespace() {
            pending_space = true;
            index += 1;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        let end = string_literal_end(&chars, index).unwrap_or(index + 1);
        out.extend(&chars[index..end]);
        index = end;
    }
    out
}

/// End (exclusive) of the string literal starting at `start`, if one starts
/// there; an unterminated literal runs to the end of the text.
fn string_literal_end(chars: &[char], start: usize) -> Option<usize> {
    let mut cursor = start;
    let mut hashes = 0;
    let raw = chars[cursor] == 'r' || (chars[cursor] == 'b' && chars.get(cursor + 1) == Some(&'r'));
    if raw {
        cursor += if chars[cursor] == 'b' { 2 } else { 1 };
        while chars.get(cursor) == Some(&'#') {
            hashes += 1;
            cursor += 1;
        }
        if chars.get(cursor) != Some(&'"') {
            return None;
        }
        cursor += 1;
        while cursor < chars.len() {
            let closing = chars.get(cursor + 1..cursor + 1 + hashes);
            if chars[cursor] == '"' && closing.is_some_and(|run| run.iter().all(|c| *c == '#')) {
                return Some(cursor + 1 + hashes);
            }
            cursor += 1;
        }
        return Some(chars.len());
    }
    if chars[cursor] == 'b' && chars.get(cursor + 1) == Some(&'"') {
        cursor += 1;
    }
    if chars[cursor] != '"' {
        return None;
    }
    cursor += 1;
    while cursor < chars.len() {
        match chars[cursor] {
            '\\' => cursor += 2,
            '"' => return Some(cursor + 1),
            _ => cursor += 1,
        }
    }
    Some(chars.len())
}

/// 128-bit identity: two FNV-1a passes with distinct offset bases, rendered as
/// 32 lowercase hex characters. Stable across Rust versions and platforms.
fn seam_identity_hash(entry: &ClassifiedSeam, file: &str) -> String {
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    const BASES: [u64; 2] = [0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4];
    let text = seam_identity_text(entry, file);
    let mut out = String::with_capacity(32);
    for base in BASES {
        let mut hash = base;
        for byte in text.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        out.push_str(&format!("{hash:016x}"));
    }
    out
}

/// Zero-based rank of each seam among those sharing its identity text, in
/// source order (byte offset, then input order). Only the relative order is
/// read, never an offset value, so distinct textual duplicates stay distinct
/// without making the fingerprint depend on where they sit.
fn seam_ordinals(classified: &[ClassifiedSeam]) -> Vec<usize> {
    let mut groups: std::collections::BTreeMap<String, Vec<(usize, usize)>> =
        std::collections::BTreeMap::new();
    for (index, entry) in classified.iter().enumerate() {
        let file = normalize_path(entry.seam.file());
        groups
            .entry(seam_identity_text(entry, &file))
            .or_default()
            .push((entry.seam.byte_offset(), index));
    }
    let mut ordinals = vec![0; classified.len()];
    for members in groups.values_mut() {
        members.sort();
        for (rank, (_, index)) in members.iter().enumerate() {
            ordinals[*index] = rank;
        }
    }
    ordinals
}

fn finding_rule_id(class: &ExposureClass) -> String {
    format!("ripr.finding.{}", class.as_str())
}

fn seam_rule_id(class: SeamGripClass) -> String {
    format!("ripr.seam.{}", class.as_str())
}

fn finding_rules(findings: &[Finding]) -> Vec<Value> {
    // One rule speaks for every result of its class, so a single finding
    // without a strong oracle takes the claim of one out of the title.
    let title = |class: &ExposureClass| {
        findings
            .iter()
            .filter(|finding| finding.class == *class)
            .map(finding_title)
            .find(|title| *title != finding_class_title(class))
            .unwrap_or(finding_class_title(class))
    };
    all_exposure_classes()
        .iter()
        .map(|class| {
            let (full_description, help) = finding_class_help(class);
            rule(
                finding_rule_id(class),
                format!("ripr {}", class.as_str()),
                title(class).to_string(),
                full_description,
                help,
                STATIC_EXPOSURE_MODEL_URI,
            )
        })
        .collect()
}

fn seam_rules() -> Vec<Value> {
    SeamGripClass::ALL
        .iter()
        .map(|class| {
            let (full_description, help) = seam_class_help(class);
            rule(
                seam_rule_id(*class),
                format!("ripr seam {}", class.as_str()),
                seam_class_title(class).to_string(),
                full_description,
                help,
                SEAM_GRIP_SPEC_URI,
            )
        })
        .collect()
}

/// The title of one finding: the title of its class, without the claim of a
/// strong oracle when related tests are listed and none of them has one.
pub(crate) fn finding_title(finding: &Finding) -> &'static str {
    let tests = &finding.related_tests;
    let weak = !tests.is_empty()
        && tests
            .iter()
            .all(|test| test.oracle_strength != OracleStrength::Strong);
    if finding.class == ExposureClass::Exposed && weak {
        return "Changed behavior appears to be noticed by a test";
    }
    finding_class_title(&finding.class)
}

/// Author-facing alert titles (#11219): what the Security tab lists. They say
/// what the static evidence suggests and avoid runtime verdicts.
/// The author-facing title of a finding class, shared with the GitHub
/// annotation titles (#11219, #17913).
fn finding_class_title(class: &ExposureClass) -> &'static str {
    match class {
        ExposureClass::Exposed => "Changed behavior appears covered by a strong test oracle",
        ExposureClass::WeaklyExposed => "Changed behavior may not be caught by the current tests",
        ExposureClass::ReachableUnrevealed => {
            "Tests reach the changed code but no assertion appears to check it"
        }
        ExposureClass::NoStaticPath => "No test appears to reach the changed code",
        ExposureClass::InfectionUnknown => {
            "Tests may reach the change but their inputs are not visible to static analysis"
        }
        ExposureClass::PropagationUnknown => {
            "Static analysis cannot tell whether a wrong result would reach an assertion"
        }
        ExposureClass::StaticUnknown => "Static analysis could not judge this change",
    }
}

fn seam_class_title(class: &SeamGripClass) -> &'static str {
    match class {
        SeamGripClass::StronglyGripped => "Tests appear to grip this code strongly",
        SeamGripClass::WeaklyGripped => "Tests only weakly grip this code",
        SeamGripClass::Ungripped => "No test appears to grip this code",
        SeamGripClass::ReachableUnrevealed => {
            "Tests reach this code but no assertion appears to check it"
        }
        SeamGripClass::ActivationUnknown => {
            "Static analysis cannot tell whether tests activate this code"
        }
        SeamGripClass::PropagationUnknown => {
            "Static analysis cannot tell whether a wrong result here would be observed"
        }
        SeamGripClass::ObservationUnknown => {
            "Static analysis cannot tell where a wrong result here would be observed"
        }
        SeamGripClass::DiscriminationUnknown => {
            "An assertion observes this code but may not discriminate a wrong result"
        }
        SeamGripClass::Opaque => {
            "This code sits behind a boundary static analysis cannot see through"
        }
        SeamGripClass::Intentional => "Project records no discriminating test here by choice",
        SeamGripClass::Suppressed => "Exposure gap waived by project policy",
    }
}

/// Per-class rule metadata for someone who has never seen ripr (#7371): one
/// or two sentences defining the class, stating the static/advisory boundary,
/// and naming the typical next step. The vocabulary mirrors
/// `docs/STATIC_EXPOSURE_MODEL.md` and the seam inventory spec; these strings
/// are the rule-page text code scanning shows on its alert and rule pages.
fn finding_class_help(class: &ExposureClass) -> (&'static str, &'static str) {
    match class {
        ExposureClass::Exposed => (
            "Static analysis found a complete path from the changed code to a test oracle strong enough to observe the changed behavior.",
            "This is static evidence, not a runtime verdict: ripr did not execute any test. Next step: run the linked related test and confirm it observes the changed sink.",
        ),
        ExposureClass::WeaklyExposed => (
            "A static path from the change to a related test exists, but the infection or the oracle's discrimination looks weak, so the test could pass even when the behavior is wrong.",
            "Static evidence only; no test was executed. Next step: strengthen the nearest assertion so it observes the changed sink directly, then re-run ripr check.",
        ),
        ExposureClass::ReachableUnrevealed => (
            "Related tests appear to reach the changed code, but no meaningful oracle was found that would notice a wrong result.",
            "Static evidence only; no test was executed. Next step: add or sharpen an assertion that discriminates the changed behavior.",
        ),
        ExposureClass::NoStaticPath => (
            "No static test path to the changed owner was found; static analysis could not trace any related test to this behavior.",
            "This is a static reachability statement, not a runtime coverage measurement. Next step: add a focused test that exercises the changed behavior.",
        ),
        ExposureClass::InfectionUnknown => (
            "Tests may reach the change, but the input or fixture evidence is opaque, so static analysis cannot tell whether a wrong result would propagate.",
            "Static evidence only; no test was executed. Next step: make the decisive input or fixture value explicit, then re-run ripr check.",
        ),
        ExposureClass::PropagationUnknown => (
            "The changed behavior crosses a boundary static analysis cannot see through, so it is unknown whether a wrong result would reach an observable sink.",
            "Static evidence only; no test was executed. Next step: add an assertion at an observable sink beyond the boundary.",
        ),
        ExposureClass::StaticUnknown => (
            "Syntax-first analysis could not make a credible judgment for this finding, usually because parsing or symbol resolution was incomplete.",
            "This is an analysis limitation disclosure, not a coverage verdict. Next step: re-run with fuller analysis settings or triage the finding manually.",
        ),
    }
}

fn seam_class_help(class: &SeamGripClass) -> (&'static str, &'static str) {
    match class {
        SeamGripClass::StronglyGripped => (
            "Current tests strongly grip this seam: a related test reaches it with a discriminating oracle.",
            "Static grip evidence only; ripr did not execute any test. Confirm by running the related test named on the result.",
        ),
        SeamGripClass::WeaklyGripped => (
            "Tests reach this seam, but the grip is weak: infection or discrimination is thin, so the seam could move without any test failing.",
            "Static evidence only; no test was executed. Next step: strengthen the nearest assertion so it observes the seam's sink.",
        ),
        SeamGripClass::Ungripped => (
            "No related test grips this seam; static analysis found no path from a test to this seam.",
            "Static reachability evidence, not a runtime coverage measurement. Next step: add a focused test for this seam.",
        ),
        SeamGripClass::ReachableUnrevealed => (
            "Related tests appear to reach this seam, but no oracle was found that would notice a wrong outcome.",
            "Static evidence only; no test was executed. Next step: add a discriminating assertion at the seam's sink.",
        ),
        SeamGripClass::ActivationUnknown => (
            "Whether the changed path can be activated at all is unknown from the static evidence.",
            "This is an analysis limitation, not a verdict. Next step: exercise the path in a test to establish activation.",
        ),
        SeamGripClass::PropagationUnknown => (
            "The seam's effect crosses an opaque propagation boundary, so static analysis cannot tell whether a wrong outcome would reach an observable sink.",
            "Static evidence only. Next step: assert at a sink beyond the boundary.",
        ),
        SeamGripClass::ObservationUnknown => (
            "The sink a wrong outcome would manifest at is unknown, so no oracle can be checked against it.",
            "This is an analysis limitation. Next step: identify where the effect is observable and assert there.",
        ),
        SeamGripClass::DiscriminationUnknown => (
            "An oracle observes the seam, but whether its assertion discriminates the changed behavior is unknown.",
            "Static evidence only. Next step: run the test with a deliberate behavior change to see whether it notices.",
        ),
        SeamGripClass::Opaque => (
            "The seam sits behind an opaque helper or boundary that static analysis cannot see through.",
            "Static limitation disclosure, not a coverage verdict. Next step: make the boundary transparent to tests or assert across it.",
        ),
        SeamGripClass::Intentional => (
            "This seam is intentionally left without a discriminating test, recorded as such by the project.",
            "No action is required unless the intention changes.",
        ),
        SeamGripClass::Suppressed => (
            "This seam's exposure gap is suppressed by project policy for a recorded reason and expiry.",
            "No action is required while the suppression is active; check the suppression entry before relying on this seam.",
        ),
    }
}

fn rule(
    id: String,
    name: String,
    short_description: String,
    full_description: &'static str,
    help: &'static str,
    help_uri: &'static str,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "shortDescription": {
            "text": short_description
        },
        "fullDescription": {
            "text": full_description
        },
        "help": {
            "text": help
        },
        "helpUri": help_uri
    })
}

fn all_exposure_classes() -> [ExposureClass; 7] {
    [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ]
}

/// Percent-encode a repository path as an RFC 3986 relative reference for
/// `artifactLocation.uri` (SARIF 2.1.0 §3.4.3). A raw `#` or `?` would be
/// read as a fragment or query and point consumers at a different file; a
/// space or a stray `%` makes the uri invalid. `:` is encoded too, since a
/// colon in the first segment would parse as a scheme. Fingerprints keep
/// the unencoded text so existing alert identity does not move.
fn sarif_uri_reference(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(char::from(byte));
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                encoded.push('%');
                encoded.push(char::from(HEX[usize::from(byte >> 4)]));
                encoded.push(char::from(HEX[usize::from(byte & 0x0F)]));
            }
        }
    }
    encoded
}

fn normalize_path(path: &Path) -> String {
    let raw = path_display_lossy(path);
    raw.strip_prefix("./").unwrap_or(&raw).to_string()
}

fn escape_message(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Render diff-scoped Findings as SARIF, keeping only the leading results
/// that fit `results_budget` pretty-printed bytes (`None` renders all).
/// Omitted results are disclosed in the run properties, never silently.
/// Test-only unanchored form; production renders through
/// [`render_findings_sarif_anchored`].
#[cfg(test)]
pub(crate) fn render_findings_sarif_with_budget(
    output: &CheckOutput,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
    results_budget: Option<usize>,
) -> String {
    render_findings_sarif_anchored(
        output,
        config,
        suppressions,
        results_budget,
        &CheckoutAnchor::unknown(),
    )
}

/// Test-only unanchored `sarif-compact` rendering with an explicit budget;
/// production renders through [`render_findings_sarif_compact_anchored`].
#[cfg(test)]
fn render_findings_sarif_compact_with_budget(
    output: &CheckOutput,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
    results_budget: Option<usize>,
) -> String {
    render_findings_sarif_compact_anchored(
        output,
        config,
        suppressions,
        results_budget,
        &CheckoutAnchor::unknown(),
    )
}

/// Render diff-scoped Findings as SARIF with the default results budget.
/// Test-only: production renders through
/// [`render_findings_sarif_with_budget`] with the CLI-resolved budget.
/// Kept at the test boundary so the evidence-literal ratchet's
/// `#[cfg(test)]` scan cutoff stays at the test module.
#[cfg(test)]
pub(crate) fn render_findings_sarif(
    output: &CheckOutput,
    config: &RiprConfig,
    suppressions: &[SuppressionEntry],
) -> String {
    render_findings_sarif_with_budget(
        output,
        config,
        suppressions,
        Some(DEFAULT_SARIF_RESULTS_BYTES),
    )
}

/// Render repo-scoped classified seams as SARIF with the default results
/// budget. Test-only: production renders through
/// [`render_repo_seams_sarif_with_budget`].
#[cfg(test)]
pub(crate) fn render_repo_seams_sarif(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    config: &RiprConfig,
) -> String {
    render_repo_seams_sarif_with_budget(
        classified,
        RepoSarifDisclosures {
            limit_info,
            ..RepoSarifDisclosures::default()
        },
        config,
        Some(DEFAULT_SARIF_RESULTS_BYTES),
        &CheckoutAnchor::unknown(),
    )
}

#[cfg(test)]
mod tests;
