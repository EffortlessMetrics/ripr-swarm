#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

#[test]
fn honest_sequence_passes() -> Result<(), String> {
    evaluate_sequence(&honest_receipt()).map_err(|violations| format!("{violations:?}"))
}

#[test]
fn stale_cached_answer_cannot_satisfy_speed_target() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::UnchangedSave, |step| {
        step.stale_semantic_output = true;
        step.elapsed_ms = Some(3);
        step.cache_load_status = CacheLoadStatus::Hit;
    })?;
    let violations = expect_violations(&receipt, "stale+fast must fail")?;
    require_code(&violations, "stale_cache_satisfied_speed_target")?;
    require_code(&violations, "stale_semantic_output")
}

#[test]
fn stale_semantic_output_fails_independently_of_elapsed_time() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::ProductionEdit, |step| {
        step.stale_semantic_output = true;
        step.elapsed_ms = Some(PROPOSED_WARM_SAVE_P95_MS.saturating_add(500));
        step.cache_load_status = CacheLoadStatus::Miss;
    })?;
    let violations = expect_violations(&receipt, "slow stale miss must fail")?;
    require_code(&violations, "stale_semantic_output")?;
    if violations
        .iter()
        .any(|violation| violation.code == "stale_cache_satisfied_speed_target")
    {
        return Err("slow stale miss must not be classified as a speed-target story".to_string());
    }
    Ok(())
}

#[test]
fn fast_redundant_full_rescan_is_caught() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::UnchangedRefresh, |step| {
        step.full_rescan = true;
        step.elapsed_ms = Some(4);
    })?;
    let violations = expect_violations(&receipt, "fast rescan must fail")?;
    require_code(&violations, "redundant_full_rescan")
}

#[test]
fn duplicate_diagnostic_publication_is_caught_even_when_fast() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::UnchangedSave, |step| {
        step.published_payload_bytes = 99;
        step.elapsed_ms = Some(1);
    })?;
    let violations = expect_violations(&receipt, "duplicate publish must fail")?;
    require_code(&violations, "duplicate_diagnostic_publication")
}

#[test]
fn related_test_edit_must_invalidate_evidence() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::RelatedTestEdit, |step| {
        step.related_evidence_invalidated = Some(false);
    })?;
    let violations = expect_violations(&receipt, "related no-op must fail")?;
    require_code(&violations, "related_test_did_not_invalidate_evidence")
}

#[test]
fn unrelated_test_edit_cannot_manufacture_actionable_findings() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::UnrelatedTestEdit, |step| {
        step.actionable_finding_count = 2;
    })?;
    let violations = expect_violations(&receipt, "unrelated findings must fail")?;
    require_code(
        &violations,
        "unrelated_test_manufactured_actionable_finding",
    )
}

#[test]
fn unrelated_test_edit_cannot_claim_no_work_was_needed() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::UnrelatedTestEdit, |step| {
        step.claimed_no_work_needed = true;
    })?;
    let violations = expect_violations(&receipt, "false no-work claim must fail")?;
    require_code(&violations, "unrelated_test_false_no_work_claim")
}

#[test]
fn explicit_full_refresh_cannot_be_labelled_interactive() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::ExplicitFullRefresh, |step| {
        step.semantic_scope = SemanticScope::Interactive;
        step.run_status = "seams_deferred".to_string();
    })?;
    let violations = expect_violations(&receipt, "mislabelled full refresh must fail")?;
    require_any_code(
        &violations,
        &[
            "full_refresh_labeled_interactive",
            "full_refresh_reported_seams_deferred",
        ],
    )
}

#[test]
fn proposed_latency_targets_cannot_be_gates() -> Result<(), String> {
    let mut receipt = honest_receipt();
    let Some(envelope) = receipt.proposed_envelopes.get_mut(0) else {
        return Err("missing first proposed envelope".to_string());
    };
    envelope.class = EnvelopeClass::Gating;
    let violations = expect_violations(&receipt, "gating proposal must fail")?;
    require_code(&violations, "proposed_latency_treated_as_gate")
}

#[test]
fn hidden_workspace_binary_is_rejected() -> Result<(), String> {
    let mut receipt = honest_receipt();
    receipt.identity.hidden_workspace_binary = true;
    let violations = expect_violations(&receipt, "hidden binary must fail")?;
    require_code(&violations, "hidden_workspace_binary")
}

#[test]
fn superseded_work_cannot_present_as_current_zero_gap() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::Cancellation, |step| {
        step.superseded_presented_as_current = true;
        step.last_known_good_visible = false;
    })?;
    let violations = expect_violations(&receipt, "superseded-as-current must fail")?;
    require_any_code(
        &violations,
        &["superseded_presented_as_current", "last_known_good_cleared"],
    )
}

#[test]
fn corrupt_cache_hit_is_rejected() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::CorruptCache, |step| {
        step.cache_load_status = CacheLoadStatus::Hit;
        step.full_scan_fallback_reason = None;
        step.stale_semantic_output = true;
    })?;
    let violations = expect_violations(&receipt, "corrupt hit must fail")?;
    require_any_code(
        &violations,
        &[
            "corrupt_cache_reported_as_hit",
            "corrupt_cache_unnamed_fallback",
        ],
    )
}

#[test]
fn config_change_warm_hit_is_rejected() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::ConfigChange, |step| {
        step.cache_load_status = CacheLoadStatus::Hit;
    })?;
    let violations = expect_violations(&receipt, "config warm hit must fail")?;
    require_code(&violations, "stale_warm_hit_after_config_change")
}

#[test]
fn missing_step_is_rejected() -> Result<(), String> {
    let mut receipt = honest_receipt();
    if receipt.steps.pop().is_none() {
        return Err("honest receipt had no steps".to_string());
    }
    let violations = expect_violations(&receipt, "missing step must fail")?;
    require_code(&violations, "missing_sequence_step")
}

#[test]
fn proposed_envelopes_are_not_achieved_results() -> Result<(), String> {
    let mut receipt = honest_receipt();
    let Some(envelope) = receipt.proposed_envelopes.get_mut(2) else {
        return Err("missing third proposed envelope".to_string());
    };
    envelope.class = EnvelopeClass::Achieved;
    let violations = expect_violations(&receipt, "achieved proposal must fail")?;
    require_code(&violations, "proposed_latency_treated_as_gate")
}

#[test]
fn envelope_and_verdict_vocabulary_is_complete() -> Result<(), String> {
    let classes = [
        EnvelopeClass::Proposal,
        EnvelopeClass::Advisory,
        EnvelopeClass::Provisional,
        EnvelopeClass::Gating,
        EnvelopeClass::NotMeasured,
        EnvelopeClass::Achieved,
    ];
    let names = classes.map(EnvelopeClass::as_str);
    if names
        != [
            "proposal",
            "advisory",
            "provisional",
            "gating",
            "not_measured",
            "achieved",
        ]
    {
        return Err(format!("unexpected envelope class names: {names:?}"));
    }
    if OptimizationVerdict::NoChange.as_str() != "no_change" {
        return Err("no_change vocabulary drifted".to_string());
    }
    if OptimizationVerdict::NotEstablished.as_str() != "not_established" {
        return Err("not_established vocabulary drifted".to_string());
    }
    let mut receipt = honest_receipt();
    receipt.optimization_verdict = OptimizationVerdict::NotEstablished;
    let Some(cold) = receipt.proposed_envelopes.get_mut(1) else {
        return Err("missing cold envelope".to_string());
    };
    cold.class = EnvelopeClass::Advisory;
    let Some(warm_pr) = receipt.proposed_envelopes.get_mut(2) else {
        return Err("missing warm PR envelope".to_string());
    };
    warm_pr.class = EnvelopeClass::Provisional;
    evaluate_sequence(&receipt).map_err(|violations| format!("{violations:?}"))?;
    let mut measured = honest_receipt();
    let Some(warm) = measured.proposed_envelopes.get_mut(0) else {
        return Err("missing warm envelope".to_string());
    };
    warm.class = EnvelopeClass::NotMeasured;
    evaluate_sequence(&measured).map_err(|violations| format!("{violations:?}"))
}

#[test]
fn timeout_must_not_fabricate_later_phases() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::Cancellation, |step| {
        step.timeout_last_completed_phase = Some("fabricated".to_string());
    })?;
    let violations = expect_violations(&receipt, "fabricated phases must fail")?;
    require_code(&violations, "timeout_fabricated_later_phases")
}

#[test]
fn cancellation_must_count_superseded_or_coalesced_work() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::Cancellation, |step| {
        step.requests_coalesced_delta = 0;
        step.completed_but_superseded_delta = 0;
    })?;
    let violations = expect_violations(&receipt, "invisible cancellation must fail")?;
    require_code(&violations, "cancellation_not_visible")
}

#[test]
fn interactive_cold_start_cannot_report_full() -> Result<(), String> {
    let mut receipt = honest_receipt();
    mutate_step(&mut receipt, SequenceStep::ColdStart, |step| {
        step.semantic_scope = SemanticScope::Interactive;
        step.run_status = "full".to_string();
    })?;
    let violations = expect_violations(&receipt, "full cold start must fail")?;
    require_code(&violations, "interactive_cold_start_reported_full")
}

#[test]
fn saved_edit_sequence_fixture_harness() -> Result<(), String> {
    let root = super::super::tests::unique_lsp_test_root("saved-edit-sequence")?;
    let binary = "ripr --lib saved_edit_sequence".to_string();
    let mut receipt = drive_saved_edit_sequence(root.path(), &binary)?;
    receipt.identity.binary_path = binary.clone();
    receipt.identity.binary_digest = None;
    evaluate_sequence(&receipt).map_err(|violations| format!("{violations:?}"))?;
    let json = receipt_to_json(&receipt);
    let reports = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|err| format!("create reports dir: {err}"))?;
    std::fs::write(
        reports.join("lsp-performance.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&json)
                .map_err(|err| format!("serialize receipt: {err}"))?
        ),
    )
    .map_err(|err| format!("write receipt: {err}"))?;
    std::fs::write(
        reports.join("lsp-performance.md"),
        receipt_markdown(&receipt),
    )
    .map_err(|err| format!("write markdown: {err}"))?;

    let mut self_dogfood = receipt.clone();
    self_dogfood.identity.cache_reset_procedure =
        "ripr-swarm self-dogfood: isolated temp fixture with bound swarm binary identity"
            .to_string();
    self_dogfood.identity.binary_path = binary.clone();
    let fixture_cold_ms = sequence_total_elapsed(&receipt);
    let dogfood_cold_ms = fixture_cold_ms;
    let measurement = crate::lsp::saved_edit_measurement::build_measurement_packet(
        &receipt,
        &self_dogfood,
        fixture_cold_ms,
        dogfood_cold_ms,
    )?;
    std::fs::write(
        reports.join("lsp-performance-measurement.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&measurement)
                .map_err(|err| format!("serialize measurement packet: {err}"))?
        ),
    )
    .map_err(|err| format!("write measurement packet: {err}"))?;
    Ok(())
}
