use super::model::{
    GapCounts, LimitationEntry, LimitationsOrNotAvailable, NullableU64, PrEvidenceSummaryJson,
    ReceiptStatusCounts, TopLimitation, TopRepair, U64OrNotAvailable,
};
use super::util::value_path;
use crate::agent::loop_commands::{bound_root_path, root_path_display, shell_arg};
use serde_json::{Value, json};
use std::path::Path;

/// Build the in-memory summary struct from parsed artifact values.
///
/// - `start_here_value`      — parsed start-here.json, or None.
/// - `gap_ledger_value`      — parsed gap-decision-ledger.json, or None.
/// - `repo_exposure_value`   — parsed repo-exposure.json, or None.
/// - `diff_report_value`     — parsed diff-report.json, or None.
/// - `baseline_value`        — parsed baseline snapshot, or None (no --baseline).
/// - `attempt_ledger_value`  — parsed swarm-attempt-ledger.json, or None.
///   When present, `verify_failed_receipts` is derived from its
///   `attempts[].verify_result` field. When absent, `verify_failed_receipts`
///   stays `not_available` (honest-absent rule: absence ≠ zero).
///
/// Without a selected root the reproduction commands it derives keep the
/// portable `--root .` form; `ripr pr-summary` uses
/// `build_pr_evidence_summary_for_root` so they name the repository it read.
pub fn build_pr_evidence_summary(
    start_here_value: Option<&Value>,
    gap_ledger_value: Option<&Value>,
    repo_exposure_value: Option<&Value>,
    diff_report_value: Option<&Value>,
    baseline_value: Option<&Value>,
    attempt_ledger_value: Option<&Value>,
) -> PrEvidenceSummaryJson {
    build_summary(
        None,
        start_here_value,
        gap_ledger_value,
        repo_exposure_value,
        diff_report_value,
        baseline_value,
        attempt_ledger_value,
    )
}

/// [`build_pr_evidence_summary`] for the repository `ripr pr-summary` read.
/// Its own reproduction commands (`ripr check`, `ripr first-pr`) name that
/// repository, like the repair and verify commands it carries from
/// `start-here.json`, so the list analyzes one repository wherever it is
/// pasted (#4000).
pub(crate) fn build_pr_evidence_summary_for_root(
    root: &Path,
    start_here_value: Option<&Value>,
    gap_ledger_value: Option<&Value>,
    repo_exposure_value: Option<&Value>,
    diff_report_value: Option<&Value>,
    baseline_value: Option<&Value>,
    attempt_ledger_value: Option<&Value>,
) -> PrEvidenceSummaryJson {
    build_summary(
        Some(root),
        start_here_value,
        gap_ledger_value,
        repo_exposure_value,
        diff_report_value,
        baseline_value,
        attempt_ledger_value,
    )
}

fn build_summary(
    root: Option<&Path>,
    start_here_value: Option<&Value>,
    gap_ledger_value: Option<&Value>,
    repo_exposure_value: Option<&Value>,
    diff_report_value: Option<&Value>,
    baseline_value: Option<&Value>,
    attempt_ledger_value: Option<&Value>,
) -> PrEvidenceSummaryJson {
    // #16512: every entry point, the public library builder included, projects
    // nothing from a gap ledger stamped with an unsupported schema version.
    let gap_ledger_value = gap_ledger_value.filter(|value| {
        crate::output::gap_decision_ledger::validate_stamped_gap_ledger_schema(value).is_ok()
    });
    let analysis_outcome = diff_report_value
        .and_then(|value| value.get("analysis_outcome"))
        .cloned();
    // #9010: `analysis_complete` stays the producer's analysis verdict. A
    // findings-bounded check document (the `document_complete` flag or the
    // legacy `run_limitations[]` bound) is a prefix, so it is expressed through
    // `run_status: incomplete` and the propagated `analysis_outcome` members,
    // never by rewriting the producer's boolean.
    let analysis_complete = analysis_outcome
        .as_ref()
        .and_then(|value| value.get("analysis_complete"))
        .and_then(Value::as_bool);
    let document_bounded = diff_report_value.is_some_and(|value| {
        crate::output::gate::discloses_limited_findings_bound(value)
            || crate::output::gate::discloses_bounded_analysis_document(value)
    });
    let findings_bound = document_bounded.then(|| {
        let count = |key: &str| {
            analysis_outcome
                .as_ref()
                .and_then(|value| value.get(key))
                .and_then(Value::as_u64)
        };
        super::model::FindingsBoundDisclosure {
            rendered: count("findings_rendered"),
            total: count("findings_total"),
        }
    });
    let run_status = derive_run_status(diff_report_value, analysis_complete, document_bounded);
    let changed_surfaces = derive_changed_surfaces(diff_report_value);
    let gaps = derive_gaps(gap_ledger_value, baseline_value);
    let limitations = derive_limitations(repo_exposure_value);
    let missing_receipts = derive_missing_receipts(gap_ledger_value);
    let receipt_status =
        derive_receipt_status(gap_ledger_value, &missing_receipts, attempt_ledger_value);
    let (top_repair, top_repair_state) = derive_top_repair(start_here_value);
    let top_limitation = limitations.entries().first().map(|entry| TopLimitation {
        category: entry.category.clone(),
        repair_route: entry.repair_route.clone(),
        why_not_actionable: why_not_actionable_for_category(&entry.category),
    });
    let local_reproduction_commands = derive_local_reproduction_commands(
        root,
        start_here_value,
        diff_report_value,
        top_repair
            .as_ref()
            .and_then(|repair| repair.repair_command.as_deref()),
    );

    PrEvidenceSummaryJson {
        run_status,
        analysis_complete,
        analysis_outcome,
        findings_bound,
        changed_surfaces,
        gaps,
        limitations,
        missing_receipts,
        receipt_status,
        top_repair,
        top_repair_state,
        top_limitation,
        local_reproduction_commands,
    }
}

fn derive_run_status(
    diff_report_value: Option<&Value>,
    analysis_complete: Option<bool>,
    document_bounded: bool,
) -> String {
    if analysis_complete == Some(false) || document_bounded {
        return "incomplete".to_string();
    }
    // Prefer diff-report run_status (top-level field per DiffReport struct).
    if let Some(status) = value_path(diff_report_value, &["run_status"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return status.to_string();
    }
    // A repo-exposure status is a separate evidence product. It cannot
    // establish the completeness of the diff-scoped producer analysis, so a
    // missing diff report must remain explicitly unknown here.
    "unknown".to_string()
}

fn derive_changed_surfaces(diff_report_value: Option<&Value>) -> U64OrNotAvailable {
    // DiffReport.summary.changed_files
    if let Some(n) =
        value_path(diff_report_value, &["summary", "changed_files"]).and_then(Value::as_u64)
    {
        return U64OrNotAvailable::Value(n);
    }
    U64OrNotAvailable::NotAvailable
}

fn derive_gaps(gap_ledger_value: Option<&Value>, baseline_value: Option<&Value>) -> GapCounts {
    let total_actionable = value_path(gap_ledger_value, &["summary", "repairable_total"])
        .and_then(Value::as_u64)
        .map(U64OrNotAvailable::Value)
        .unwrap_or(U64OrNotAvailable::NotAvailable);

    let total_static_limitation =
        value_path(gap_ledger_value, &["summary", "static_limitation_total"])
            .and_then(Value::as_u64)
            .map(U64OrNotAvailable::Value)
            .unwrap_or(U64OrNotAvailable::NotAvailable);

    // Delta fields require a baseline. Honest-baseline rule: never fake zeros.
    let (new_actionable, resolved, regressed, gap_delta_note) = if baseline_value.is_some() {
        // When baseline is present compute simple deltas.
        // #19723: a baseline whose actionable count is absent or not a
        // number is not zero either; it would report every current gap as
        // new.
        let Some(before_actionable) =
            value_path(baseline_value, &["gaps", "total_actionable"]).and_then(Value::as_u64)
        else {
            return GapCounts {
                total_actionable,
                total_static_limitation,
                new_actionable: NullableU64::Null,
                resolved: NullableU64::Null,
                regressed: NullableU64::Null,
                gap_delta_note: Some(
                    "baseline has no actionable count; pass a --baseline written from a readable gap ledger for delta counts"
                        .to_string(),
                ),
            };
        };
        // #16512: an unavailable current count (no ledger, or one refused for
        // its schema version) is not zero; it would report every baseline gap
        // as resolved.
        let U64OrNotAvailable::Value(after_actionable) = total_actionable else {
            return GapCounts {
                total_actionable,
                total_static_limitation,
                new_actionable: NullableU64::Null,
                resolved: NullableU64::Null,
                regressed: NullableU64::Null,
                gap_delta_note: Some(
                    "no current actionable count; pass a gap ledger this ripr can read for delta counts"
                        .to_string(),
                ),
            };
        };
        let new_a = after_actionable.saturating_sub(before_actionable);
        let resolved_a = before_actionable.saturating_sub(after_actionable);
        (
            NullableU64::Value(new_a),
            NullableU64::Value(resolved_a),
            NullableU64::Value(0),
            None,
        )
    } else {
        (
            NullableU64::Null,
            NullableU64::Null,
            NullableU64::Null,
            Some(
                "no baseline snapshot provided; pass --baseline <before.json> for delta counts"
                    .to_string(),
            ),
        )
    };

    GapCounts {
        total_actionable,
        total_static_limitation,
        new_actionable,
        resolved,
        regressed,
        gap_delta_note,
    }
}

/// Read repo-exposure's `limitations[]`, keeping "not read" apart from "none".
///
/// `repo_exposure_value` is `None` when the artifact is missing or unparsable,
/// which is the fail-closed case: nothing was established, so the field is
/// `NotAvailable` rather than an empty list. A present artifact with no
/// `limitations` key genuinely has none — `docs/OUTPUT_SCHEMA.md` documents
/// that key as "present when repo exposure has a named run limitation or
/// guidance disclosure" — so that case is an empty `Entries`. A `limitations`
/// key that is not an array is malformed, so it is fail-closed too.
fn derive_limitations(repo_exposure_value: Option<&Value>) -> LimitationsOrNotAvailable {
    let Some(exposure) = repo_exposure_value else {
        return LimitationsOrNotAvailable::NotAvailable;
    };
    let limitations = match exposure.get("limitations") {
        None => return LimitationsOrNotAvailable::Entries(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return LimitationsOrNotAvailable::NotAvailable,
    };
    let entries = limitations
        .iter()
        .filter_map(|entry| {
            let category = entry.get("category")?.as_str()?.to_string();
            let repair_route = entry
                .get("repair_route")
                .and_then(Value::as_str)
                .unwrap_or("not_available")
                .to_string();
            Some(LimitationEntry {
                category,
                repair_route,
            })
        })
        .collect();
    LimitationsOrNotAvailable::Entries(entries)
}

fn derive_missing_receipts(gap_ledger_value: Option<&Value>) -> U64OrNotAvailable {
    let Some(summary) = value_path(gap_ledger_value, &["summary"]) else {
        return U64OrNotAvailable::NotAvailable;
    };
    // Prefer an explicit receipt_missing_total field if it ever appears.
    if let Some(n) = summary.get("receipt_missing_total").and_then(Value::as_u64) {
        return U64OrNotAvailable::Value(n);
    }
    // Derive: repairable_total minus receipt_improved_total.
    let repairable = summary
        .get("repairable_total")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let improved = summary
        .get("receipt_improved_total")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    U64OrNotAvailable::Value(repairable.saturating_sub(improved))
}

/// Return true when a `verify_result` string value indicates a real verify
/// failure that is counted by this summary.
///
/// Accepted failure tokens come from two producers:
/// - `swarm_ingest.rs` (`verify.status:"failed"`, `exit_code != 0`) → outcome
///   ledger `verify_result:"fail"` (or the verbatim string `"failed"` when the
///   originating value was the status field itself).
/// - The real-repair-attempts corpus, which uses `"error"` for unexpected
///   non-zero exit codes.
///
/// The full token set mirrors what `ripr-swarm attempt-ledger` tolerates in its
/// own `missing_verify_result` detection logic.
fn is_verify_failure_result(v: &str) -> bool {
    matches!(v, "fail" | "failed" | "error")
}

/// Derive `verify_failed_receipts` from the attempt-ledger artifact.
///
/// Returns `NotAvailable` when the artifact is absent — absence means the
/// ledger was never inspected, so a `0` would be a fake zero. Returns
/// `Value(n)` — including `Value(0)` — when the ledger IS present, because
/// then we actually read every entry and a genuinely-failed entry would have
/// been counted (the non-zero is validated and reachable by the test
/// `verify_failed_receipts_nonzero_when_attempt_ledger_has_real_failure`).
///
/// Only the top-level `attempts[]` array is scanned (current-run entries,
/// not the `latest_attempts[]` view). `verify_result` ∈
/// `{"fail", "failed", "error"}` counts as a failure.
fn count_verify_failed_from_attempt_ledger(
    attempt_ledger_value: Option<&Value>,
) -> U64OrNotAvailable {
    let Some(ledger) = attempt_ledger_value else {
        // Absent ledger → not_available (honest-absent rule).
        return U64OrNotAvailable::NotAvailable;
    };
    let attempts = match ledger.get("attempts").and_then(Value::as_array) {
        Some(arr) => arr,
        // Ledger present but `attempts` key absent or not an array → 0 failures
        // found (we did inspect the artifact and found nothing to count).
        None => return U64OrNotAvailable::Value(0),
    };
    let count = attempts
        .iter()
        .filter(|entry| {
            entry
                .get("verify_result")
                .and_then(Value::as_str)
                .is_some_and(is_verify_failure_result)
        })
        .count();
    U64OrNotAvailable::Value(count as u64)
}

/// Derive the six-count receipt-status object.
///
/// `receipts_present` and `missing_receipts` are derivable from existing
/// gap-ledger summary counts. Three counts stay `NotAvailable` because their
/// producers are not available here:
///
/// - `orphan_receipts`: requires a sweep of `target/ripr/receipts/` vs. ledger
///   records to find files that no record references. No filesystem scan is
///   performed during summary derivation.
///   Unlock: add a receipts/ dir sweep to the ledger build path.
/// - `stale_receipts`: the genuine staleness signal lives in `swarm_ingest`
///   (`staleness_status`), which the gap-ledger build does not consume.
///   Emitting `0` would be a fake zero — no production path produces a
///   non-zero today (see #1130 adversarial review).
///   Unlock: wire `swarm_ingest.staleness_status` into the gap-ledger build.
/// - `gap_mismatch_receipts`: requires reading each receipt file to compare
///   its recorded `canonical_gap_id` against the attached gap record.
///   The ledger ingest does not surface the receipt's own gap id field.
///   Unlock: read each receipt's own `canonical_gap_id` in the ledger build.
///
/// `verify_failed_receipts` is NOW derivable when `attempt_ledger_value` is
/// `Some(_)` — it is counted from `attempts[].verify_result` ∈
/// `{"fail", "failed", "error"}`, which flows from the real
/// `swarm_ingest.verify.status/exit_code` pipeline through
/// `actionable-gap-outcomes.json` into the attempt ledger. When the attempt
/// ledger is absent the field stays `not_available` (honest-absent rule).
fn derive_receipt_status(
    gap_ledger_value: Option<&Value>,
    missing_receipts: &U64OrNotAvailable,
    attempt_ledger_value: Option<&Value>,
) -> ReceiptStatusCounts {
    // receipts_present = receipt_improved_total + receipt_unchanged_after_attempt_total.
    // Both are advisory counts; absent, malformed or overflowing counter evidence
    // is NotAvailable, not a fabricated zero or a saturated maximum.
    let receipts_present = if let Some(summary) = value_path(gap_ledger_value, &["summary"]) {
        let improved = summary
            .get("receipt_improved_total")
            .and_then(Value::as_u64);
        let unchanged = summary
            .get("receipt_unchanged_after_attempt_total")
            .and_then(Value::as_u64);
        // An unrepresentable sum is not an exact count either: overflow is
        // NotAvailable, like a missing or malformed counter.
        match (improved, unchanged) {
            (Some(improved), Some(unchanged)) => improved
                .checked_add(unchanged)
                .map_or(U64OrNotAvailable::NotAvailable, U64OrNotAvailable::Value),
            _ => U64OrNotAvailable::NotAvailable,
        }
    } else {
        U64OrNotAvailable::NotAvailable
    };

    // missing_receipts mirrors the already-computed top-level field.
    let missing = match missing_receipts {
        U64OrNotAvailable::Value(n) => U64OrNotAvailable::Value(*n),
        U64OrNotAvailable::NotAvailable => U64OrNotAvailable::NotAvailable,
    };

    ReceiptStatusCounts {
        receipts_present,
        missing_receipts: missing,
        // NOT DERIVABLE from this path: requires a receipts/ dir sweep vs.
        // ledger records. Unlock: add the sweep to the ledger build.
        orphan_receipts: U64OrNotAvailable::NotAvailable,
        // NOT DERIVABLE: the real staleness signal lives in swarm_ingest
        // (staleness_status), which the gap-ledger build does not consume.
        // Emitting 0 would be a fake zero — no production producer exists here.
        // Unlock: wire swarm_ingest.staleness_status into the gap-ledger build.
        stale_receipts: U64OrNotAvailable::NotAvailable,
        // NOT DERIVABLE from this path: requires reading each receipt file to
        // compare its own canonical_gap_id against the attached gap record.
        // Unlock: read each receipt's own canonical_gap_id in the ledger build.
        gap_mismatch_receipts: U64OrNotAvailable::NotAvailable,
        // DERIVABLE from the attempt ledger: count attempts[].verify_result ∈
        // {"fail", "failed", "error"}, which flows from the real
        // swarm_ingest.verify.status/exit_code pipeline. When the attempt
        // ledger is absent, stay not_available (honest-absent rule — absence
        // is NOT zero).
        verify_failed_receipts: count_verify_failed_from_attempt_ledger(attempt_ledger_value),
    }
}

fn derive_top_repair(start_here_value: Option<&Value>) -> (Option<TopRepair>, Option<String>) {
    let Some(v) = start_here_value else {
        return (None, Some("missing_artifact".to_string()));
    };
    let state = value_path(Some(v), &["selected", "state"])
        .and_then(Value::as_str)
        .unwrap_or("not_available");

    if state != "top_gap" {
        let top_repair_state = match state {
            "no_action" | "empty_diff" => "no_actionable_gap".to_string(),
            "missing_artifact" => "missing_artifact".to_string(),
            _ => state.to_string(),
        };
        return (None, Some(top_repair_state));
    }

    let sel = v.get("selected");

    let canonical_gap_id = value_path(sel, &["canonical_gap_id"])
        .or_else(|| value_path(sel, &["gap_id"]))
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let language = value_path(sel, &["language"])
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let repair_kind = value_path(sel, &["repair", "route"])
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let target = value_path(sel, &["repair", "target_file"])
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let verify_command = value_path(sel, &["verify_command"])
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let receipt_command = value_path(sel, &["receipt_command"])
        .and_then(Value::as_str)
        .unwrap_or("not_available")
        .to_string();

    let receipt_state = value_path(sel, &["receipt_state"])
        .and_then(Value::as_str)
        .unwrap_or("receipt_missing")
        .to_string();

    // Carried from start-here, never read from review comments here: a card
    // read directly could pair with a different top gap than start-here's.
    let repair_command = value_path(sel, &["repair_command"])
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty())
        .map(ToString::to_string);

    (
        Some(TopRepair {
            canonical_gap_id,
            language,
            repair_kind,
            target,
            repair_command,
            verify_command,
            receipt_command,
            command_context: value_path(sel, &["command_context"]).cloned(),
            receipt_state,
        }),
        None,
    )
}

fn derive_local_reproduction_commands(
    root: Option<&Path>,
    start_here_value: Option<&Value>,
    diff_report_value: Option<&Value>,
    repair_command: Option<&str>,
) -> Vec<String> {
    let mut commands = Vec::new();

    // The carried repair start leads: it is the one command that begins the
    // repair transaction for the selected seam.
    if let Some(command) = repair_command {
        commands.push(command.to_string());
    }

    // #3886: replay the base the artifacts recorded. Without one, omit
    // `--base` so ripr resolves the repository's default branch rather than
    // naming an `origin/main` that need not exist.
    let base_arg = value_path(diff_report_value, &["base"])
        .or_else(|| value_path(start_here_value, &["inputs", "base"]))
        .and_then(Value::as_str)
        .map(|base| format!(" --base {}", shell_arg(base)))
        .unwrap_or_default();
    let head = value_path(diff_report_value, &["head"])
        .and_then(Value::as_str)
        .unwrap_or("HEAD");

    // The selected repository, resolved once (#4000); without one the
    // commands keep the portable form that runs from the checkout root.
    let root_arg = root.map_or_else(
        || ".".to_string(),
        |root| shell_arg(&root_path_display(&bound_root_path(root))),
    );
    match root {
        Some(_) => commands.push(format!("ripr check --root {root_arg}{base_arg}")),
        None => commands.push(format!("ripr check{base_arg}")),
    }
    commands.push(format!(
        "ripr first-pr --root {root_arg}{base_arg} --head {}",
        shell_arg(head)
    ));

    // Add the verify_command from the top repair when it is a real command.
    let verify = value_path(start_here_value, &["selected", "verify_command"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && *s != "not_available");
    if let Some(verify) = verify {
        commands.push(verify.to_string());
    }

    commands
}

fn why_not_actionable_for_category(category: &str) -> String {
    match category {
        "repo_seam_limit_applied" => {
            "Seam inventory was capped; not all seams were analyzed in this run.".to_string()
        }
        "pilot_seam_budget_applied" => {
            "RIPR_PILOT_SEAM_BUDGET capped the pilot artifacts; not all seams were rendered in this run.".to_string()
        }
        "full_repo_context_not_run" => {
            "Full-repo context was not run; diff-scoped analysis only.".to_string()
        }
        "python_preview" => {
            "Python evidence is advisory preview only; no gate or badge authority.".to_string()
        }
        "perl_preview" => {
            "Perl evidence is advisory preview only; no gate or badge authority.".to_string()
        }
        "typescript_preview" => {
            "TypeScript evidence is advisory preview only; no gate or badge authority.".to_string()
        }
        "static_limitation_visibility_unknown" => {
            "Visibility of changed text could not be statically determined.".to_string()
        }
        other => format!("Static analyzer limitation: {other}."),
    }
}

// ── JSON serialization ────────────────────────────────────────────────────────

fn u64_or_not_available(v: &U64OrNotAvailable) -> Value {
    match v {
        U64OrNotAvailable::Value(n) => json!(*n),
        U64OrNotAvailable::NotAvailable => json!("not_available"),
    }
}

fn nullable_u64(v: &NullableU64) -> Value {
    match v {
        NullableU64::Value(n) => json!(*n),
        NullableU64::Null => Value::Null,
    }
}

/// Render the in-memory summary as a versioned JSON string.
pub fn render_pr_evidence_summary_json(s: &PrEvidenceSummaryJson) -> String {
    let top_repair = match &s.top_repair {
        Some(r) => {
            let mut value = json!({
                "canonical_gap_id": r.canonical_gap_id,
                "language": r.language,
                "repair_kind": r.repair_kind,
                "target": r.target,
                "verify_command": r.verify_command,
                "receipt_command": r.receipt_command,
                "receipt_state": r.receipt_state
            });
            if let Some(context) = &r.command_context {
                value["command_context"] = context.clone();
            }
            // Present only when start-here carried it, like its source field.
            if let Some(command) = &r.repair_command {
                value["repair_command"] = json!(command);
            }
            value
        }
        None => Value::Null,
    };

    let top_limitation = match &s.top_limitation {
        Some(l) => json!({
            "category": l.category,
            "repair_route": l.repair_route,
            "why_not_actionable": l.why_not_actionable
        }),
        None => Value::Null,
    };

    // `NotAvailable` renders as the string the schema names for a field whose
    // source artifact could not be read, the same value `changed_surfaces`,
    // `missing_receipts` and the `receipt_status` counts already use. An empty
    // array stays an empty array, because that is repo-exposure saying none.
    let limitations = match &s.limitations {
        LimitationsOrNotAvailable::NotAvailable => Value::String("not_available".to_string()),
        LimitationsOrNotAvailable::Entries(entries) => Value::Array(
            entries
                .iter()
                .map(|l| {
                    json!({
                        "category": l.category,
                        "repair_route": l.repair_route
                    })
                })
                .collect(),
        ),
    };

    let mut gaps = json!({
        "total_actionable": u64_or_not_available(&s.gaps.total_actionable),
        "total_static_limitation": u64_or_not_available(&s.gaps.total_static_limitation),
        "new_actionable": nullable_u64(&s.gaps.new_actionable),
        "resolved": nullable_u64(&s.gaps.resolved),
        "regressed": nullable_u64(&s.gaps.regressed)
    });
    if let Some(note) = &s.gaps.gap_delta_note {
        gaps["gap_delta_note"] = json!(note);
    }

    let receipt_status = json!({
        "receipts_present": u64_or_not_available(&s.receipt_status.receipts_present),
        "missing_receipts": u64_or_not_available(&s.receipt_status.missing_receipts),
        "orphan_receipts": u64_or_not_available(&s.receipt_status.orphan_receipts),
        "stale_receipts": u64_or_not_available(&s.receipt_status.stale_receipts),
        "gap_mismatch_receipts": u64_or_not_available(&s.receipt_status.gap_mismatch_receipts),
        "verify_failed_receipts": u64_or_not_available(&s.receipt_status.verify_failed_receipts)
    });

    let mut obj = json!({
        "schema_version": "0.1",
        "kind": "pr_evidence_summary",
        "tool": "ripr",
        "run_status": s.run_status,
        "analysis_complete": s.analysis_complete,
        "analysis_outcome": s.analysis_outcome,
        "changed_surfaces": u64_or_not_available(&s.changed_surfaces),
        "gaps": gaps,
        "limitations": limitations,
        "missing_receipts": u64_or_not_available(&s.missing_receipts),
        "receipt_status": receipt_status,
        "local_reproduction_commands": s.local_reproduction_commands
    });

    // top_repair and top_repair_state: only include the non-null one.
    if s.top_repair.is_some() {
        obj["top_repair"] = top_repair;
        // omit top_repair_state
    } else {
        obj["top_repair"] = Value::Null;
        if let Some(state) = &s.top_repair_state {
            obj["top_repair_state"] = json!(state);
        }
    }

    if !matches!(top_limitation, Value::Null) {
        obj["top_limitation"] = top_limitation;
    }

    match serde_json::to_string_pretty(&obj) {
        Ok(mut json) => {
            json.push('\n');
            json
        }
        Err(_) => "{}\n".to_string(),
    }
}

#[cfg(test)]
mod tests;
