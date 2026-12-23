//! Report measured cohort evidence without selecting, authorizing or accepting attempts.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::python_repair_verification::{VerificationReceipt, check_verification_artifacts};
use super::{
    AttemptRow, CheckOutcome, Selection, SelectionManifest, check_artifacts, parse_check_args,
};

const OUTPUT: &str = "target/ripr/reports/python-repair-trust";

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let args = parse_check_args(args, "report")?;
    let cohort = check_artifacts(
        &args.manifest,
        args.manifest_explicit,
        args.attempts.as_deref(),
    )?;
    let mut receipts = Vec::new();
    if let Some(input) = args.receipts {
        let checked = check_verification_artifacts(&args.manifest, &input)?;
        if !checked.violations.is_empty() {
            return Err(checked.violations.join("\n"));
        }
        if checked.manifest.as_ref().map(|m| &m.sha256)
            != cohort.manifest.as_ref().map(|m| &m.sha256)
        {
            return Err(
                "selection manifest changed between attempt and verification checks".into(),
            );
        }
        receipts = checked.receipts;
    }
    let report = document(&cohort, &receipts)?;
    let markdown = markdown(&report);
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    let out = Path::new(OUTPUT);
    crate::python_judged_panel_report::write_report_generation(
        &out.join("report.json"),
        &out.join("report.md"),
        &format!("{json}\n"),
        &markdown,
    )?;
    println!(
        "python-repair-trust report: lifecycle evidence {}; {} verification receipts ({OUTPUT}/report.json and report.md)",
        report["attempt_evidence"].as_str().unwrap_or("not_run"),
        report["verification_receipts"]
    );
    Ok(())
}

type Counts = BTreeMap<&'static str, BTreeMap<String, usize>>;

fn count(counts: &mut Counts, axis: &'static str, category: &str) {
    *counts
        .entry(axis)
        .or_default()
        .entry(category.to_owned())
        .or_default() += 1;
}

pub(super) fn document(
    outcome: &CheckOutcome,
    receipts: &[VerificationReceipt],
) -> Result<Value, String> {
    let mut rows = Vec::new();
    let mut counts = Counts::new();
    let attempts: BTreeMap<_, _> = outcome
        .envelopes
        .iter()
        .flat_map(|env| {
            env.rows
                .iter()
                .map(|row| (row.attempt_id.as_str(), (row, &env.digest)))
        })
        .collect();
    let mut receipts_by_id = BTreeMap::new();
    for receipt in receipts {
        if receipts_by_id
            .insert(receipt.trust_attempt_id.as_str(), receipt)
            .is_some()
        {
            return Err(format!(
                "multiple verification receipts for selected attempt {}; choose one immutable observation for this report",
                receipt.trust_attempt_id
            ));
        }
    }
    if let Some(manifest) = &outcome.manifest {
        for selection in &manifest.selections {
            let id = selection.attempt_id.as_str();
            rows.push(selected_row(
                manifest,
                selection,
                attempts.get(id).copied(),
                receipts_by_id.get(id).copied(),
                &mut counts,
            )?);
        }
    }
    let manifest = outcome.manifest.as_ref();
    let diversity = manifest.map(|m| {
        let repositories = counts.get("repository").map_or(0, BTreeMap::len);
        let families = counts.get("family").map_or(0, BTreeMap::len);
        json!({
            "selected_attempts":{"observed":m.selections.len(),"intended":5},
            "repositories":{"observed":repositories,"intended":3},
            "families":{"observed":families,"intended":3},
        })
    });
    Ok(json!({
        "schema_version":"0.1", "kind":"python_repair_trust_cohort_report", "spec":super::KNOWN_SPEC,
        "attempt_evidence":outcome.verdict().as_str(), "manifest_digest":manifest.map(|m|&m.sha256),
        "selected_denominator":manifest.map(|m|m.selections.len()), "attempt_records":attempts.len(),
        "verification_receipts":receipts.len(), "diversity":diversity, "counts":manifest.map(|_|counts), "rows":rows,
        "unmeasured":["independently adjudicated exact or wrong targets", "independently reviewed severe false-actionable cases", "command scope validity"],
        "claim_boundary":"Lifecycle stages are reported as recorded. Execution, static movement, rollback, and adjudication are independent evidence.",
    }))
}

fn selected_row(
    manifest: &SelectionManifest,
    selection: &Selection,
    attempt_evidence: Option<(&AttemptRow, &String)>,
    receipt: Option<&VerificationReceipt>,
    counts: &mut Counts,
) -> Result<Value, String> {
    let id = selection.attempt_id.as_str();
    let fields = manifest
        .row_preimages
        .get(id)
        .ok_or_else(|| format!("selected attempt {id} lacks its selection data"))?;
    let attempt = attempt_evidence.map(|(a, _)| a);
    let mut row = json!({"attempt_id":id, "selection_digest":fields.get("selection_digest"), "envelope_digest":attempt_evidence.map(|(_, digest)|digest)});
    row["target_path"] = json!(selection.target_path);
    row["source_currentness"] = json!(fields.get("source_currentness"));
    count(
        counts,
        "source_currentness",
        row["source_currentness"].as_str().unwrap_or("unreported"),
    );
    for axis in [
        "repository",
        "family",
        "relation",
        "oracle",
        "target_state",
        "diversity_stratum",
    ] {
        let category = fields
            .get(axis)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("selected attempt {id} lacks {axis}"))?;
        count(counts, axis, category);
        row[axis] = json!(category);
    }
    let states = attempt.map_or_else(|| vec!["selected".to_string()], |a| a.states.clone());
    for state in &states {
        count(counts, "lifecycle_reached", state);
    }
    row["lifecycle"] = json!(states);
    row["current_state"] = json!(attempt.map(|a| &a.final_state));
    row["supersedes"] = json!(attempt.and_then(|a| a.supersedes.as_ref()));
    count(
        counts,
        "current_state",
        attempt.map_or("unrecorded", |a| a.final_state.as_str()),
    );
    let execution = attempt.and_then(|a| a.execution.as_deref());
    let movement = attempt.and_then(|a| a.movement.as_deref());
    if let Some(receipt) = receipt {
        validate_receipt_join(id, attempt, execution, movement, receipt)?;
        row["verification_receipt"] = json!({
            "sha256":receipt.sha256, "execution":receipt.execution_state, "execution_currentness":receipt.execution_currentness,
            "movement":receipt.movement_state, "rollback":receipt.rollback_state,
            "unrelated_regressed":receipt.unrelated_regressed, "unrelated_improved":receipt.unrelated_improved,
        });
        count(counts, "receipt_execution", &receipt.execution_state);
        count(counts, "receipt_movement", &receipt.movement_state);
        count(counts, "rollback", &receipt.rollback_state);
        count(
            counts,
            "execution_currentness",
            receipt
                .execution_currentness
                .as_deref()
                .unwrap_or("unrecorded"),
        );
    } else {
        row["verification_receipt"] = Value::Null;
    }
    count(
        counts,
        "verification_receipt",
        if receipt.is_some() {
            "validated"
        } else {
            "unreported"
        },
    );
    count(
        counts,
        "attempt_execution",
        execution.unwrap_or("unreported"),
    );
    count(counts, "attempt_movement", movement.unwrap_or("unreported"));
    row["attempt_execution"] = json!(execution);
    row["attempt_movement"] = json!(movement);
    Ok(row)
}

fn validate_receipt_join(
    id: &str,
    attempt: Option<&AttemptRow>,
    execution: Option<&str>,
    movement: Option<&str>,
    receipt: &VerificationReceipt,
) -> Result<(), String> {
    if let Some(attempt) = attempt {
        for (field, recorded, verified) in [
            ("patch", &attempt.patch_digest, &receipt.patch_digest),
            (
                "analyzer",
                &attempt.analyzer_digest,
                &receipt.analyzer_digest,
            ),
            ("config", &attempt.config_profile, &receipt.config_profile),
        ] {
            if recorded.as_ref().is_some_and(|value| value != verified) {
                return Err(format!(
                    "selected attempt {id}: {field} identity differs from its verification receipt"
                ));
            }
        }
    }
    if execution.is_some_and(|state| state != receipt.execution_state)
        || movement.is_some_and(|state| state != receipt.movement_state)
    {
        return Err(format!(
            "selected attempt {id}: execution or movement conflicts with its verification receipt"
        ));
    }
    Ok(())
}

fn cell(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

pub(super) fn markdown(report: &Value) -> String {
    let mut out = String::from("# Python repair-trust cohort\n\n");
    let selected = report["selected_denominator"]
        .as_u64()
        .map_or_else(|| "unestablished".into(), |n| n.to_string());
    let _ = writeln!(
        out,
        "The selection denominator is {selected}. The inputs contain {} attempt records and {} validated verification receipts.\n",
        report["attempt_records"], report["verification_receipts"]
    );
    let _ = writeln!(
        out,
        "Recorded attempt evidence is `{}`.\n",
        report["attempt_evidence"].as_str().unwrap_or("not_run")
    );
    if let Some(digest) = report["manifest_digest"].as_str() {
        let _ = writeln!(out, "Selection manifest SHA-256 `{digest}`.\n");
    }
    if let Some(diversity) = report["diversity"].as_object() {
        out.push_str("| Diversity | Observed | Intended |\n| --- | ---: | ---: |\n");
        for (scope, value) in diversity {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                scope, value["observed"], value["intended"]
            );
        }
        out.push('\n');
    }
    if let Some(axes) = report["counts"].as_object() {
        out.push_str("| Evidence | Value | Count |\n| --- | --- | ---: |\n");
        for (axis, buckets) in axes {
            if let Some(buckets) = buckets.as_object() {
                for (key, n) in buckets {
                    let _ = writeln!(out, "| {axis} | {} | {n} |", cell(key));
                }
            }
        }
        out.push_str("\n| Selected attempt | Recorded lifecycle | Attempt execution | Attempt movement | Receipt rollback |\n| --- | --- | --- | --- | --- |\n");
        for row in report["rows"].as_array().into_iter().flatten() {
            let field = |s: &Value| cell(s.as_str().unwrap_or("unreported"));
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                field(&row["attempt_id"]),
                field(&row["current_state"]),
                field(&row["attempt_execution"]),
                field(&row["attempt_movement"]),
                field(&row["verification_receipt"]["rollback"])
            );
        }
    }
    out.push_str("\n## Unmeasured outcomes\n\n");
    for item in report["unmeasured"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "- {}", item.as_str().unwrap_or(""));
    }
    let _ = writeln!(out, "\n{}", report["claim_boundary"].as_str().unwrap_or(""));
    out
}
