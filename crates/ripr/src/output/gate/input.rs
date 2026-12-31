use super::baseline_match::{BaselineIndex, baseline_index_from_value};
use super::model::*;
use super::{display_path, read_json_value_with_display, string_field};
use crate::output::gap_decision_ledger::{self, GapRecord};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Digests of the exact bytes each decision-affecting reader parsed, keyed
/// by input name for the subject block (#5263 review round 2): a reader that
/// consumed a file records the hash of those bytes, so the receipt cannot
/// bind the decision to contents it never evaluated. Warn-only inputs that
/// no reader parses are absent here and hash from a fresh read at
/// subject-build time instead.
#[derive(Default)]
pub(super) struct ConsumedInputHashes {
    pub(super) gap_ledger: Option<String>,
    pub(super) labels_json: Option<String>,
    pub(super) recommendation_calibration: Option<String>,
    pub(super) mutation_calibration: Option<String>,
    pub(super) baseline: Option<String>,
    pub(super) exception_policy: Option<String>,
    pub(super) acknowledgements: Option<String>,
}

impl ConsumedInputHashes {
    /// Bytes-once helper: reads the file and returns the parsed JSON value
    /// together with `sha256:<hex>` of the exact bytes parsed. The caller
    /// records the digest under its own input name.
    fn read_json_and_record(&self, root: &Path, display: &Path) -> Result<(Value, String), String> {
        let resolved = contained_input_path(root, display).map_err(|reason| {
            format!(
                "read {} failed: it {reason}; then rerun",
                display_path(display)
            )
        })?;
        let bytes = crate::bounded_input::read_regular_bytes(&resolved).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                format!("read {} failed: not found", display_path(display))
            } else {
                format!("read {} failed: {err}", display_path(display))
            }
        })?;
        let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
        let text = crate::bounded_input::decode_artifact_text(&bytes).map_err(|err| {
            format!(
                "read {} failed: {err}; save the file as UTF-8, then rerun",
                display_path(display)
            )
        })?;
        let value = serde_json::from_str(&text)
            .map_err(|err| format!("parse {} failed: {err}; fix the JSON, or regenerate the input if a command wrote it (never regenerate a reviewed baseline), then rerun", display_path(display)))?;
        Ok((value, digest))
    }

    /// Bytes-once helper for the TOML ledgers: returns the file text for the
    /// caller's TOML parse together with `sha256:<hex>` of the exact bytes
    /// read. A relative path must stay inside the repository root.
    pub(super) fn read_toml_text_and_record(
        &self,
        root: &Path,
        requested: &Path,
        display: &str,
        flag: &str,
    ) -> Result<(String, String), String> {
        let resolved = contained_input_path(root, requested)
            .map_err(|reason| format!("{flag} `{display}` {reason}"))?;
        let bytes = crate::bounded_input::read_regular_bytes(&resolved).map_err(|err| {
            format!(
                "failed to read {flag} `{display}`: {}",
                crate::bounded_input::unreadable_input_phrase(
                    &err,
                    "check that the path exists and is a readable TOML file, then rerun"
                )
            )
        })?;
        let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
        let text = String::from_utf8(bytes)
            .map_err(|err| format!("{flag} `{display}` is not valid UTF-8: {err}; save the policy file as UTF-8, then rerun"))?;
        Ok((text, digest))
    }
}

/// Why a gate input path was not read; follows the input's name in messages.
const OUTSIDE_ROOT: &str = "resolves outside the repository root, so it was not read; keep it as a regular file inside the repository, or pass its absolute path if that outside file is the one you mean";

/// Whether `requested` names a location the caller chose outside `root`: an
/// absolute path, or a relative one that still starts with `..` once `.` and
/// `..` are folded lexically.
fn caller_left_root(requested: &Path) -> bool {
    use std::path::Component;
    if requested.is_absolute() {
        return true;
    }
    let mut depth = 0usize;
    for part in requested.components() {
        match part {
            Component::ParentDir => match depth.checked_sub(1) {
                Some(above) => depth = above,
                None => return true,
            },
            Component::Normal(_) => depth += 1,
            _ => {}
        }
    }
    false
}

/// Where the gate input named by `requested` is read from. A relative path
/// that stays inside `root` names a repository file, and a committed link
/// there can point anywhere, so one that resolves outside is refused (#17514).
/// Every gate input read goes through this, and so do the `pr-comments` ones.
pub(crate) fn contained_input_path(root: &Path, requested: &Path) -> Result<PathBuf, &'static str> {
    let resolved = super::resolve_root_path(root, requested);
    if caller_left_root(requested) {
        return Ok(resolved);
    }
    match (root.canonicalize(), resolved.canonicalize()) {
        (Ok(root), Ok(path)) if path.starts_with(&root) => Ok(path),
        (Ok(_), Ok(_)) => Err(OUTSIDE_ROOT),
        // Missing or unresolvable: the read names the cause.
        _ => Ok(resolved),
    }
}

/// A TOML parse failure as the parser's message plus line and column. The
/// parser's own rendering adds the offending source line, which this leaves
/// out (#17514). The message itself can still name a key or value.
pub(super) fn toml_error_without_excerpt(text: &str, error: &toml::de::Error) -> String {
    let message = error.message().trim().replace('\n', " ");
    let Some(before) = error.span().and_then(|span| text.get(..span.start)) else {
        return message;
    };
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    format!("{message} (line {line}, column {column})")
}

pub(super) fn read_labels_impl(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut ConsumedInputHashes,
) -> Vec<String> {
    let mut labels = input
        .labels
        .iter()
        .filter(|label| !label.trim().is_empty())
        .cloned()
        .collect::<BTreeSet<_>>();
    if let Some(path) = &input.labels_json {
        match consumed.read_json_and_record(&input.root, path) {
            Ok((value, digest)) => {
                consumed.labels_json = Some(digest);
                let (read, unread) = labels_from_value(&value);
                labels.extend(read.into_iter().filter(|label| !label.trim().is_empty()));
                if let Some(unread) = unread {
                    warnings.push(format!(
                        "optional labels_json {} {unread}",
                        display_path(path)
                    ));
                }
            }
            Err(error) => warnings.push(format!(
                "optional labels_json {} is unavailable: {error}",
                display_path(path)
            )),
        }
    }
    labels.into_iter().collect()
}

pub(super) fn warn_for_optional_json_impl(
    root: &Path,
    path: Option<&PathBuf>,
    name: &str,
    warnings: &mut Vec<String>,
) {
    let Some(path) = path else {
        return;
    };
    let read = contained_input_path(root, path)
        .map_err(|reason| {
            format!(
                "read {} failed: it {reason}; then rerun",
                display_path(path)
            )
        })
        .and_then(|resolved| read_json_value_with_display(&resolved, path));
    if let Err(error) = read {
        warnings.push(format!(
            "optional {name} {} is unavailable: {error}",
            display_path(path)
        ));
    }
}

pub(super) fn read_gap_ledger_impl(
    input: &GateEvaluateInput,
    config_errors: &mut Vec<String>,
    consumed: &mut ConsumedInputHashes,
    coverage: &mut Option<Value>,
    refusal: &mut Vec<String>,
    owner_opt_outs: &mut Option<Value>,
) -> Option<Vec<GapRecord>> {
    let path = input.gap_ledger.as_ref()?;
    // Read once: the subject hash is computed from exactly the bytes parsed
    // here, so the receipt cannot bind the decision to other contents
    // (review round 1, #5263).
    let read = contained_input_path(&input.root, path)
        .map_err(|reason| format!("it {reason}"))
        .and_then(|resolved| {
            crate::bounded_input::read_regular_bytes(&resolved).map_err(|error| error.to_string())
        });
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(error) => {
            config_errors.push(format!(
                "required gap decision ledger input {} is invalid: read failed: {error}",
                display_path(path)
            ));
            return Some(Vec::new());
        }
    };
    let consumed_hash = format!("sha256:{:x}", Sha256::digest(&bytes));
    consumed.gap_ledger = Some(consumed_hash);
    let text = match crate::bounded_input::decode_artifact_text(&bytes) {
        Ok(text) => text,
        Err(error) => {
            config_errors.push(format!(
                "required gap decision ledger input {} is invalid: {error}",
                display_path(path)
            ));
            return Some(Vec::new());
        }
    };
    if let Ok(value) = serde_json::from_str::<Value>(&text) {
        // RIPR-PROP-0019 decision 5: a ledger disclosing a `limited_partial_scope`
        // producer run is not a valid gate input — fail closed rather than gating
        // on a partial denominator.
        // #5203: a ledger built from a findings-bounded run hides omitted
        // findings — fail closed rather than gating on a bounded denominator.
        // Checked before the older limited states so a bounded document names
        // its own budget repair.
        if let Some(bound_error) =
            super::findings_bound_input_error(&value, path, "gap decision ledger input")
        {
            config_errors.push(format!("required {bound_error}"));
            return Some(Vec::new());
        }
        if super::discloses_limited_partial_scope(&value) {
            config_errors.push(format!(
                "required gap decision ledger input {} discloses a {} analysis run \
                 (gate_eligibility: {}); a partial denominator is never a gate input",
                display_path(path),
                crate::analysis::PartialDiffScope::RUN_STATUS,
                crate::analysis::PartialDiffScope::GATE_ELIGIBILITY,
            ));
            return Some(Vec::new());
        }
        if super::discloses_incomplete_analysis_outcome(&value) {
            let kind = super::incomplete_analysis_outcome_kind(&value);
            config_errors.push(format!(
                "required gap decision ledger input {} discloses an incomplete analysis \
                 outcome ({kind}); an incomplete denominator is never a gate input",
                display_path(path),
            ));
            return Some(Vec::new());
        }
        // #10733: a producer refusal (exit 2, empty findings,
        // `downstream_consumable: false`) is not a denominator at all. Runs
        // after the typed bounded/partial/incomplete checks so those keep
        // their named repairs.
        if let Some(refusal_error) =
            super::refusal_input_error(&value, path, "gap decision ledger input")
        {
            config_errors.push(format!("required {refusal_error}"));
            return Some(Vec::new());
        }
        // #19575: `reports gap-ledger` writes a `blocked` ledger with no
        // records when its source cannot be used, then exits 2. That empty
        // ledger is not a reading of zero gaps, so it is never a gate input.
        // A `no_records` ledger (a clean source with nothing to record) stays
        // admissible.
        if value.get("kind").and_then(Value::as_str) == Some("gap_decision_ledger")
            && value.get("status").and_then(Value::as_str) == Some("blocked")
        {
            config_errors.push(format!(
                "required gap decision ledger input {} is a `blocked` ledger: \
                 `ripr reports gap-ledger` could not use its source, so it holds \
                 no records and is never a gate input; rebuild it from a valid \
                 source and rerun the gate",
                display_path(path),
            ));
            return Some(Vec::new());
        }
        if let Some(error) = unprojected_findings_error(&value, path) {
            config_errors.push(error);
            return Some(Vec::new());
        }
        // #16512: schema authority precedes every record and coverage field.
        // It runs after the typed refusals above, which only ever refuse, so
        // a bounded or partial document (for example `ripr check --json`
        // output, which stamps its own schema) keeps its named repair instead
        // of a misleading "regenerate the ledger" message.
        if let Err(error) = gap_decision_ledger::validate_stamped_gap_ledger_schema(&value) {
            // A ledger of another version is regenerated by its own command. Any
            // other stamped document never was a ledger, so it needs the route
            // to a usable input instead.
            let is_ledger =
                value.get("kind").and_then(Value::as_str) == Some("gap_decision_ledger");
            let problem = if is_ledger {
                error
            } else {
                format!("[unsupported_schema] {}", gap_ledger_source_hint(&text))
            };
            config_errors.push(format!(
                "required gap decision ledger input {} is invalid: {problem}",
                display_path(path)
            ));
            return Some(Vec::new());
        }
    }
    match gap_decision_ledger::parse_gap_records_json(&text) {
        Ok(records) => {
            if let Err(errors) = gap_decision_ledger::validate_gap_record_seam_identities(&records)
            {
                for error in errors {
                    config_errors.push(format!(
                        "required gap decision ledger input {} is invalid: {error}",
                        display_path(path)
                    ));
                }
                return Some(Vec::new());
            }
            // #9599: a producer coverage disclosure counts only while it still
            // describes exactly this record set.
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                // #14898: seams the source withheld by an owner opt-out are
                // absent from the records; the disclosure travels with them
                // so a baseline consumer never reads them as resolved.
                *owner_opt_outs = value.get("owner_opt_outs").cloned();
                match gap_decision_ledger::verified_analysis_coverage(&value, &records) {
                    Some(mut verified) => match ledger_coverage_admission(&input.root, &verified) {
                        Ok(in_tree_only) => {
                            // #10166: the marker is the gate's own finding, never
                            // the ledger's: drop any copy the file carried.
                            if let Some(object) = verified.as_object_mut() {
                                object.remove(crate::output::gap_source_subject::IN_TREE_ONLY_KEY);
                                if in_tree_only {
                                    object.insert(
                                        crate::output::gap_source_subject::IN_TREE_ONLY_KEY
                                            .to_string(),
                                        Value::Bool(true),
                                    );
                                }
                            }
                            *coverage = Some(verified);
                        }
                        Err(mismatched) => *refusal = mismatched,
                    },
                    // A disclosure that no longer describes these records (or is
                    // malformed) is refused as such; no disclosure is no refusal.
                    None if value.get("analysis_coverage").is_some() => {
                        *refusal = vec!["records_or_disclosure".to_string()];
                    }
                    None => {}
                }
            }
            Some(records)
        }
        Err(error) => {
            config_errors.push(format!(
                "required gap decision ledger input {} is invalid: {error}; {}",
                display_path(path),
                gap_ledger_source_hint(&text),
            ));
            Some(Vec::new())
        }
    }
}

/// Names the way forward for a mode that needs a baseline the run does not
/// have (#11206): start non-blocking, then create the baseline from a real
/// gate decision.
fn baseline_start_hint(mode: &str) -> String {
    format!(
        "To start without blocking, use --mode visible-only \
         (RIPR_GATE_MODE=visible-only). To adopt {mode}, create a baseline from a \
         gate decision with `ripr baseline create --from target/ripr/reports/gate-decision.json`, \
         commit it, and pass it with --baseline (see docs/BASELINE_LEDGER_WORKFLOW.md)"
    )
}

/// Where a `--gap-ledger` that cannot be gated should go instead. The
/// `--check-output` route is not offered: it projects no ordinary Rust finding,
/// so following it turned a blocked change into an empty, passing ledger
/// (#20554).
const GATE_PR_ROUTE: &str = "To gate a pull request, run `ripr gate check --base <rev>`, or \
     pass --pr-guidance target/ripr/review/comments.json (from `ripr review-comments`)";

/// A `--gap-ledger` that is not a gap decision ledger usually is the
/// repo-exposure report or another full-repo document. Say which input the
/// gate accepts instead of only the parser's key list (#11206).
fn gap_ledger_source_hint(text: &str) -> String {
    let value = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    let has = |key: &str| value.get(key).is_some_and(Value::is_array);
    let (what, ledger_route) = if has("seams") {
        (
            "this file is a repo-exposure report, not a gap decision ledger",
            ". `ripr reports gap-ledger --repo-exposure <this file>` builds a ledger \
             for baseline comparison; its repository-wide records never block",
        )
    } else if has("findings") {
        (
            "this file is a `ripr check` report, not a gap decision ledger",
            "",
        )
    } else {
        ("this file is not a gap decision ledger", "")
    };
    format!("{what}. {GATE_PR_ROUTE}{ledger_route}")
}

/// A `--check-output` ledger that recorded nothing although the check report had
/// findings evaluated none of them, so its zero records are not a clean result
/// (#20554). The producer warns on a `no_records` ledger only in that case.
fn unprojected_findings_error(value: &Value, path: &Path) -> Option<String> {
    let text = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
    if text("/kind") != Some("gap_decision_ledger")
        || text("/status") != Some("no_records")
        || text("/inputs/source_kind") != Some("check_output")
    {
        return None;
    }
    let warning = value.pointer("/warnings/0").and_then(Value::as_str)?;
    Some(format!(
        "required gap decision ledger input {} holds no records although its check report has findings, so it is never a gate input: {warning}. {GATE_PR_ROUTE}",
        display_path(path)
    ))
}

/// #9599: the disclosed corpus, production membership and non-Rust analysis
/// inputs must still be the tree being gated. A ledger from an older tree, an
/// unreadable workspace or a missing/unloadable config keeps the ledger
/// fail-closed (`gap_ledger_artifact`); the returned classes name why.
/// `Ok(true)` when coverage was admitted only on in-tree inputs (#10166).
fn ledger_coverage_admission(
    root: &std::path::Path,
    coverage: &Value,
) -> Result<bool, Vec<String>> {
    use crate::output::gap_source_subject::CoverageAdmission;
    let Ok(config) = crate::config::load_for_root(root) else {
        return Err(vec!["config_unloadable".to_string()]);
    };
    match crate::output::gap_source_subject::rust_workspace_coverage_admission(
        root, coverage, &config,
    ) {
        CoverageAdmission::Admitted { in_tree_only } => Ok(in_tree_only),
        CoverageAdmission::Refused(classes) => {
            Err(classes.into_iter().map(str::to_string).collect())
        }
    }
}

pub(super) fn read_recommendation_calibration_impl(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut ConsumedInputHashes,
) -> CalibrationIndex {
    let mut index = CalibrationIndex::default();
    let Some(path) = &input.recommendation_calibration else {
        return index;
    };
    let value = match consumed.read_json_and_record(&input.root, path) {
        Ok((v, digest)) => {
            consumed.recommendation_calibration = Some(digest);
            v
        }
        Err(error) => {
            warnings.push(format!(
                "optional recommendation_calibration {} is unavailable: {error}",
                display_path(path)
            ));
            return index;
        }
    };
    for item in value
        .get("recommendations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let evidence = CalibrationEvidence {
            available: true,
            outcome: string_field(item.pointer("/calibration/outcome")),
            confidence_effect: recommendation_confidence_effect(
                item.pointer("/calibration/outcome").and_then(Value::as_str),
            )
            .to_string(),
        };
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            index.by_source_id.insert(id.to_string(), evidence.clone());
        }
        if let Some(seam_id) = item.get("seam_id").and_then(Value::as_str) {
            index.by_seam_id.insert(seam_id.to_string(), evidence);
        }
    }
    index
}

pub(super) fn read_mutation_calibration_impl(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut ConsumedInputHashes,
) -> CalibrationIndex {
    let mut index = CalibrationIndex::default();
    let Some(path) = &input.mutation_calibration else {
        return index;
    };
    let calibration =
        consumed
            .read_json_and_record(&input.root, path)
            .and_then(|(value, digest)| {
                crate::output::mutation_calibration::check_calibration_context_shape(&value)?;
                Ok((value, digest))
            });
    let (value, digest) = match calibration {
        Ok(calibration) => calibration,
        Err(error) => {
            warnings.push(format!(
                "optional mutation_calibration {} is unavailable: {error}",
                display_path(path)
            ));
            return index;
        }
    };
    consumed.mutation_calibration = Some(digest);
    for item in value
        .get("matches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let seam_id = item
            .pointer("/static/seam_id")
            .and_then(Value::as_str)
            .or_else(|| item.pointer("/runtime/seam_id").and_then(Value::as_str));
        let Some(seam_id) = seam_id else {
            continue;
        };
        let outcome = item
            .pointer("/runtime/runtime_outcome")
            .and_then(Value::as_str)
            .or_else(|| item.pointer("/runtime/outcome").and_then(Value::as_str));
        index.by_seam_id.insert(
            seam_id.to_string(),
            CalibrationEvidence {
                available: true,
                outcome: outcome.map(ToOwned::to_owned),
                confidence_effect: mutation_confidence_effect(outcome).to_string(),
            },
        );
    }
    for item in value
        .get("static_only_findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(seam_id) = item.pointer("/static/seam_id").and_then(Value::as_str) {
            index.by_seam_id.insert(
                seam_id.to_string(),
                CalibrationEvidence {
                    available: true,
                    outcome: Some("static_gap_without_runtime_signal".to_string()),
                    confidence_effect: "keeps_advisory".to_string(),
                },
            );
        }
    }
    let has_records = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    };
    if has_records("ambiguous_file_line_matches") {
        warnings.push(format!("mutation_calibration {} contains ambiguous file/line matches; those records do not raise gate confidence", display_path(path)));
    }
    if has_records("ambiguous_span_overlap_matches") {
        warnings.push(format!("mutation_calibration {} contains ambiguous span overlaps; those records do not raise gate confidence", display_path(path)));
    }
    index
}

pub(super) fn read_baseline_impl(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    config_errors: &mut Vec<String>,
    consumed: &mut ConsumedInputHashes,
) -> BaselineIndex {
    if input.mode.requires_baseline() && input.baseline.is_none() {
        config_errors.push(format!(
            "{} mode requires an explicit --baseline artifact (RIPR_GATE_BASELINE in the \
             generated workflow). {}",
            input.mode.as_str(),
            baseline_start_hint(input.mode.as_str())
        ));
        return BaselineIndex::default();
    }
    let Some(path) = &input.baseline else {
        return BaselineIndex::default();
    };
    match consumed.read_json_and_record(&input.root, path) {
        Ok((value, digest)) => {
            consumed.baseline = Some(digest);
            // #5203: a baseline built from a findings-bounded run is a
            // bounded denominator — fail closed instead of diffing against
            // it. Checked before the older limited states so a bounded
            // document names its own budget repair.
            if let Some(bound_error) =
                super::findings_bound_input_error(&value, path, "baseline input")
            {
                config_errors.push(bound_error);
                return BaselineIndex::default();
            }
            // RIPR-PROP-0019 decision 5: a baseline built from a
            // `limited_partial_scope` run is a partial denominator, never a
            // valid gate baseline — fail closed instead of diffing against it.
            if super::discloses_limited_partial_scope(&value) {
                config_errors.push(format!(
                    "baseline {} discloses a {} analysis run (gate_eligibility: {}); \
                     a partial denominator is never a baseline input",
                    display_path(path),
                    crate::analysis::PartialDiffScope::RUN_STATUS,
                    crate::analysis::PartialDiffScope::GATE_ELIGIBILITY,
                ));
                return BaselineIndex::default();
            }
            if super::discloses_incomplete_analysis_outcome(&value) {
                let kind = super::incomplete_analysis_outcome_kind(&value);
                config_errors.push(format!(
                    "baseline {} discloses an incomplete analysis outcome ({kind}); \
                     an incomplete denominator is never a baseline input",
                    display_path(path),
                ));
                return BaselineIndex::default();
            }
            // #10733: a producer refusal is not a denominator at all; the
            // same shared refusal admission as the ledger input applies.
            if let Some(refusal_error) = super::refusal_input_error(&value, path, "baseline input")
            {
                config_errors.push(refusal_error);
                return BaselineIndex::default();
            }
            if let Some(defect) = baseline_document_defect(&value, &display_path(&input.root)) {
                let display = display_path(path);
                let mut error =
                    format!("baseline {display} is not a recognized gate baseline: {defect}");
                if let Some(hint) =
                    crate::output::baseline_delta::gate_baseline_document_recover_hint(&defect)
                {
                    error.push_str("; ");
                    error.push_str(hint);
                }
                config_errors.push(error);
                return BaselineIndex::default();
            }
            let index = baseline_index_from_value(&value);
            if index.entries_without_identity > 0 {
                warnings.push(format!(
                    "baseline {}: {} of its `entries` name no gap, so the gate skipped them; \
                     repair or remove them after review, then rerun",
                    display_path(path),
                    index.entries_without_identity
                ));
            }
            index
        }
        Err(error) if input.mode.requires_baseline() => {
            config_errors.push(format!(
                "required baseline {} is invalid: {error}. {}",
                display_path(path),
                baseline_start_hint(input.mode.as_str())
            ));
            BaselineIndex::default()
        }
        Err(error) => {
            warnings.push(format!(
                "optional baseline {} is unavailable: {error}",
                display_path(path)
            ));
            BaselineIndex::default()
        }
    }
}

/// Labels a `--labels-json` document names, plus a warning when part of it
/// was not read (#21198).
///
/// The document is an array of labels, or an object with a `labels` array.
/// Each label is a string, or an object with a string `name`: the shape
/// `gh pr view --json labels` and the GitHub REST pull request object use.
/// Before, only strings were read, so `[{"name":"ripr-waive"}]` loaded as no
/// labels with no warning and the gate blocked a waived pull request for a
/// "missing" label the file contained.
fn labels_from_value(value: &Value) -> (Vec<String>, Option<&'static str>) {
    let Some(entries) = value
        .as_array()
        .or_else(|| value.get("labels").and_then(Value::as_array))
    else {
        return (
            Vec::new(),
            Some(
                "is neither a JSON array of labels nor an object with a `labels` array, so no label was read from it",
            ),
        );
    };
    let mut labels = Vec::new();
    let mut unread = false;
    for entry in entries {
        match entry
            .as_str()
            .or_else(|| entry.get("name").and_then(Value::as_str))
        {
            Some(label) => labels.push(label.to_owned()),
            None => unread = true,
        }
    }
    (
        labels,
        unread.then_some(
            "has a label entry that is neither a string nor an object with a string `name`; that entry was ignored",
        ),
    )
}
fn recommendation_confidence_effect(outcome: Option<&str>) -> &'static str {
    match outcome {
        Some("useful" | "summary_only_correct" | "suppressed_correctly") => "supports_static_gap",
        Some("noisy" | "wrong_line" | "wrong_target" | "already_covered") => "keeps_advisory",
        Some(_) => "unknown",
        None => "not_used",
    }
}
fn mutation_confidence_effect(outcome: Option<&str>) -> &'static str {
    let Some(outcome) = outcome else {
        return "not_used";
    };
    if is_runtime_gap_outcome(outcome) {
        "supports_static_gap"
    } else if matches!(
        outcome,
        "caught" | "timeout" | "static_gap_without_runtime_signal"
    ) {
        "keeps_advisory"
    } else {
        "unknown"
    }
}
fn is_runtime_gap_outcome(outcome: &str) -> bool {
    outcome == "missed" || outcome == "not_caught" || outcome == "uncaught" || outcome == "survived" // ripr-allow: static-language: runtime mutation-calibration import vocabulary, not static output
}
/// Kind marker `ripr baseline create` writes on a gate baseline ledger.
const GATE_BASELINE_KIND: &str = "gate_baseline";

/// True only when `recorded` is positively identifiable as another
/// repository: both it and the gate root are absolute (after normalization)
/// and differ, or it is a non-string, non-null value. JSON null, blank and
/// relative spellings are "unknown" and accepted: relative and absolute forms
/// of one checkout are not comparable, and a hard failure needs positive
/// evidence (`baseline create` writes `"root": null` for rootless decisions).
fn foreign_absolute_root(recorded: &Value, current_root: &str) -> bool {
    use crate::output::baseline_delta::normalize_root_for_comparison as normalize;
    match recorded {
        Value::Null => false,
        Value::String(text) => {
            let recorded = normalize(text);
            let current = normalize(current_root);
            is_absolute_spelling(&recorded) && is_absolute_spelling(&current) && recorded != current
        }
        _ => true,
    }
}

fn is_absolute_spelling(normalized: &str) -> bool {
    let bytes = normalized.as_bytes();
    normalized.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/')
}

/// Identity-bearing arrays the gate indexes from a baseline file. `entries`
/// is the `ripr baseline create` ledger shape; `decisions`, `comments`,
/// `summary_only`, and `suppressed` are the documented compatibility shapes
/// for reviewed hand-built baselines (docs/CI.md, "Gate baseline workflow").
const BASELINE_IDENTITY_ARRAYS: [&str; 5] = [
    "entries",
    "decisions",
    "comments",
    "summary_only",
    "suppressed",
];

/// Returns `Some(defect)` when `value` is not a baseline the gate can index:
/// not a JSON object, a `kind` other than
/// `gate_baseline` (or a `gate_baseline` without an `entries` array), or no
/// identity-bearing array at all. Such a file must not silently act as an
/// empty baseline (every finding new) or as an unrelated document whose ids
/// happen to be harvested. `schema_version` is not required because the
/// documented hand-built compatibility baselines may omit it.
fn baseline_document_defect(value: &Value, current_root: &str) -> Option<String> {
    let Some(object) = value.as_object() else {
        return Some("expected a JSON object".to_string());
    };
    // #9301: a recorded `schema_version` must be the supported one (the same
    // refusal `ripr baseline diff` applies; unlike diff, an absent value stays
    // accepted for hand-built compatibility baselines). The root refusal is a
    // gate-only contract: see `foreign_absolute_root`.
    if let Some(version) = object.get("schema_version")
        && version.as_str() != Some(crate::output::baseline_delta::BASELINE_SCHEMA_VERSION)
    {
        return Some(format!(
            "unsupported schema_version {version}; expected \"{}\"",
            crate::output::baseline_delta::BASELINE_SCHEMA_VERSION
        ));
    }
    // Every array the gate indexes is checked, not only `entries`.
    let item_roots = BASELINE_IDENTITY_ARRAYS
        .iter()
        .filter_map(|field| object.get(*field).and_then(Value::as_array))
        .flatten()
        .filter_map(|item| item.get("root"));
    for root in object.get("root").into_iter().chain(item_roots) {
        if foreign_absolute_root(root, current_root) {
            return Some(format!(
                "baseline root {root} names a different repository than the gate root \"{current_root}\""
            ));
        }
    }
    match object.get("kind") {
        Some(Value::String(kind)) if kind == GATE_BASELINE_KIND => {
            return if object.get("entries").is_some_and(Value::is_array) {
                None
            } else {
                Some(format!(
                    "`kind: {GATE_BASELINE_KIND}` requires an `entries` array"
                ))
            };
        }
        Some(other) => {
            return Some(format!(
                "field `kind` is {other}, expected \"{GATE_BASELINE_KIND}\""
            ));
        }
        None => {}
    }
    if BASELINE_IDENTITY_ARRAYS
        .iter()
        .any(|field| object.get(*field).is_some_and(Value::is_array))
    {
        None
    } else {
        Some(format!(
            "no identity array found (expected `kind: {GATE_BASELINE_KIND}` with `entries`, or one of {})",
            BASELINE_IDENTITY_ARRAYS
                .iter()
                .map(|field| format!("`{field}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}
