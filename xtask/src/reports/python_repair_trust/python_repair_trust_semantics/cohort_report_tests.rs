use super::*;
use crate::reports::python_repair_verification::VerificationReceipt;

fn observation() -> Result<CheckOutcome, String> {
    let (manifest, digest) = accepted_manifest(&manifest_value(alternate_selections()))?;
    let envelope = attempts_value(
        alternate_attempt_rows(),
        &digest,
        alternate_aggregates(manifest.selections.len()),
    );
    let envelopes = validate_envelope_value(&envelope, &manifest, &digest)?;
    Ok(CheckOutcome {
        manifest_path: "selection.json".into(),
        manifest: Some(manifest),
        attempts_input: Some("attempts.json".into()),
        envelopes,
    })
}

#[test]
fn cohort_rows_keep_abandoned_stale_and_unreported_selections() -> Result<(), String> {
    let mut outcome = observation()?;
    let report = cohort_report::document(&outcome, &[])?;
    let rows = report["rows"].as_array().ok_or("missing report rows")?;
    assert_eq!(
        Some(rows.len() as u64),
        report["selected_denominator"].as_u64()
    );
    assert_eq!(report["counts"]["current_state"]["stale"], 2);
    assert_eq!(report["counts"]["current_state"]["abandoned"], 1);
    assert_eq!(
        report["counts"]["lifecycle_reached"]["selected"],
        rows.len()
    );
    assert_eq!(report["counts"]["lifecycle_reached"]["accepted"], 1);
    assert_eq!(report["counts"]["attempt_execution"]["failed"], 1);
    assert_eq!(report["counts"]["attempt_movement"]["unchanged"], 1);
    assert_eq!(
        report["counts"]["verification_receipt"]["unreported"],
        rows.len()
    );
    assert!(
        rows.iter()
            .all(|r| r["envelope_digest"].as_str().is_some_and(|d| d.len() == 64))
    );
    let md = cohort_report::markdown(&report);
    assert!(md.contains("| current_state | stale | 2 |"));
    assert!(md.contains("| attempt_execution | failed | 1 |"));

    outcome.envelopes.clear();
    let report = cohort_report::document(&outcome, &[])?;
    assert_eq!(report["attempt_evidence"], "not_run");
    assert_eq!(report["rows"].as_array().map(Vec::len), Some(rows.len()));
    assert_eq!(report["counts"]["current_state"]["unrecorded"], rows.len());
    assert_eq!(report["attempt_records"], 0);

    outcome.manifest = None;
    let report = cohort_report::document(&outcome, &[])?;
    assert!(report["selected_denominator"].is_null());
    assert!(report["counts"].is_null());
    assert!(cohort_report::markdown(&report).contains("unestablished"));
    Ok(())
}

fn receipt_for_alpha() -> VerificationReceipt {
    VerificationReceipt {
        display: "receipt.json".into(),
        sha256: DIGEST_TWO.into(),
        trust_attempt_id: "att-alpha".into(),
        execution_state: "passed".into(),
        execution_currentness: Some("current".into()),
        movement_state: "improved".into(),
        rollback_state: "not_run".into(),
        patch_digest: DIGEST_TWO.into(),
        analyzer_digest: DIGEST_ONE.into(),
        config_profile: "default".into(),
        unrelated_regressed: false,
        unrelated_improved: false,
    }
}

#[test]
fn cohort_receipts_bind_to_attempt_evidence_without_granting_acceptance() -> Result<(), String> {
    let outcome = observation()?;
    let alpha = outcome
        .envelopes
        .iter()
        .flat_map(|e| &e.rows)
        .find(|r| r.attempt_id == "att-alpha")
        .ok_or("missing alpha")?;
    let mut receipt = receipt_for_alpha();
    receipt.patch_digest = alpha.patch_digest.clone().ok_or("missing patch")?;
    receipt.analyzer_digest = alpha.analyzer_digest.clone().ok_or("missing binary")?;
    receipt.config_profile = alpha.config_profile.clone().ok_or("missing config")?;
    let report = cohort_report::document(&outcome, std::slice::from_ref(&receipt))?;
    assert_eq!(report["counts"]["receipt_execution"]["passed"], 1);
    assert_eq!(report["counts"]["receipt_movement"]["improved"], 1);
    assert_eq!(report["counts"]["rollback"]["not_run"], 1);
    assert_eq!(report["counts"]["execution_currentness"]["current"], 1);
    let rows = report["rows"].as_array().ok_or("missing rows")?;
    let row = rows
        .iter()
        .find(|r| r["attempt_id"] == "att-alpha")
        .ok_or("missing alpha row")?;
    assert_eq!(row["verification_receipt"]["sha256"], DIGEST_TWO);
    // A standalone verification record is evidence of execution and movement.
    // It cannot supply lifecycle transitions omitted by the attempt recorder.
    let mut selection_only = observation()?;
    selection_only.envelopes.clear();
    let standalone = cohort_report::document(&selection_only, std::slice::from_ref(&receipt))?;
    assert_eq!(standalone["counts"]["receipt_execution"]["passed"], 1);
    assert!(standalone["counts"]["lifecycle_reached"]["accepted"].is_null());
    assert_eq!(standalone["attempt_records"], 0);
    receipt.patch_digest = "wrong".into();
    let error = cohort_report::document(&outcome, std::slice::from_ref(&receipt))
        .err()
        .ok_or("wrong patch accepted")?;
    assert!(error.contains("patch identity differs"));
    receipt.patch_digest = alpha.patch_digest.clone().ok_or("missing patch")?;
    receipt.execution_state = "failed".into();
    let error = cohort_report::document(&outcome, std::slice::from_ref(&receipt))
        .err()
        .ok_or("conflicting execution accepted")?;
    assert!(error.contains("conflicts"));
    let error = cohort_report::document(&outcome, &[receipt_for_alpha(), receipt_for_alpha()])
        .err()
        .ok_or("duplicate accepted")?;
    assert!(error.contains("multiple verification receipts"));
    Ok(())
}
