#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

fn sample_receipt(label: &str) -> SavedEditSequenceReceipt {
    let mut receipt = honest_receipt();
    receipt.identity.source_sha = Some(format!("sha-{label}"));
    receipt.identity.binary_path = format!("target/debug/ripr-{label}");
    receipt.identity.binary_digest = Some(format!("sha256:{label}"));
    receipt
        .identity
        .cache_reset_procedure
        .clone_from(&format!("isolated cache for {label}"));
    receipt
}

#[test]
fn packet_digest_is_stable_when_subject_rows_are_reordered() -> Result<(), String> {
    let fixture = sample_receipt("fixture");
    let dogfood = sample_receipt("dogfood");
    let mut packet = build_measurement_packet(&fixture, &dogfood, 10, 12)?;
    let first = packet_digest_semantic(&packet)?;
    if let Some(subjects) = packet.get_mut("subjects").and_then(Value::as_array_mut) {
        subjects.reverse();
    }
    let second = packet_digest_semantic(&packet)?;
    if first != second {
        return Err(format!(
            "digest must not depend on subject order: {first} vs {second}; fix normalize_subject_order and re-run this test"
        ));
    }
    Ok(())
}

#[test]
fn cold_run_marked_warm_without_cache_state_is_rejected() -> Result<(), String> {
    match validate_cold_warm_honesty("warm reuse cache", "cold") {
        Err(message) if message.contains("cold run marked warm") => Ok(()),
        other => Err(format!(
            "expected cold/warm rejection, got {other:?}; fix validate_cold_warm_honesty and re-run this test"
        )),
    }
}

#[test]
fn measurement_packet_retains_executed_fixture_and_self_dogfood_rows() -> Result<(), String> {
    let fixture = sample_receipt("fixture");
    let dogfood = sample_receipt("dogfood");
    let packet = build_measurement_packet(&fixture, &dogfood, 10, 12)?;
    let subjects = packet
        .get("subjects")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "missing subjects; rebuild build_measurement_packet and re-run this test".to_string()
        })?;
    if subjects.len() != 3 {
        return Err(format!(
            "expected three subjects, got {}. Re-run build_measurement_packet after fixing subject rows",
            subjects.len()
        ));
    }
    let fixture_row = &subjects[0];
    if fixture_row.get("tier").and_then(Value::as_str) != Some("deterministic_fixture") {
        return Err(
            "first subject must be deterministic_fixture; fix subject row order and re-run this test"
                .to_string(),
        );
    }
    if fixture_row.get("run_state").and_then(Value::as_str) != Some("executed") {
        return Err(
            "fixture row must be executed; set run_state to executed and re-run this test"
                .to_string(),
        );
    }
    let dogfood_row = &subjects[1];
    if dogfood_row.get("tier").and_then(Value::as_str) != Some("ripr_swarm_self_dogfood") {
        return Err(
            "second subject must be ripr_swarm_self_dogfood; fix subject rows and re-run this test"
                .to_string(),
        );
    }
    if dogfood_row.get("repository").and_then(Value::as_str) != Some(SWARM_REPOSITORY) {
        return Err(
            "self-dogfood row must name ripr-swarm; set repository and re-run this test"
                .to_string(),
        );
    }
    let external = &subjects[2];
    if external.get("run_state").and_then(Value::as_str) != Some("not_authorized") {
        return Err(
            "external row must stay not_authorized; keep governed external honest and re-run this test"
                .to_string(),
        );
    }
    if packet
        .get("packet_digest")
        .and_then(Value::as_str)
        .is_none()
    {
        return Err(
            "packet must include packet_digest. Re-run after computing packet_digest_semantic on the packet"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn endpoints_report_health_useful_and_complete_separately() -> Result<(), String> {
    let mut fixture = sample_receipt("fixture");
    for step in &mut fixture.steps {
        step.elapsed_ms = Some(0);
    }
    if let Some(cold) = fixture
        .steps
        .iter_mut()
        .find(|step| step.step == SequenceStep::ColdStart)
    {
        cold.elapsed_ms = Some(10);
    }
    if let Some(production) = fixture
        .steps
        .iter_mut()
        .find(|step| step.step == SequenceStep::ProductionEdit)
    {
        production.elapsed_ms = Some(5);
    }
    if let Some(full) = fixture
        .steps
        .iter_mut()
        .find(|step| step.step == SequenceStep::ExplicitFullRefresh)
    {
        full.elapsed_ms = Some(7);
    }
    let endpoints = endpoints_from_receipt(&fixture);
    if endpoints.get("first_health_ms").and_then(Value::as_u64) != Some(10) {
        return Err(format!(
            "unexpected endpoints: {endpoints}; fix cumulative endpoints_from_receipt and re-run this test"
        ));
    }
    if endpoints.get("first_useful_ms").and_then(Value::as_u64) != Some(15) {
        return Err(format!(
            "unexpected endpoints: {endpoints}; fix cumulative endpoints_from_receipt and re-run this test"
        ));
    }
    if endpoints.get("complete_ms").and_then(Value::as_u64) != Some(22) {
        return Err(format!(
            "unexpected endpoints: {endpoints}; fix cumulative endpoints_from_receipt and re-run this test"
        ));
    }
    Ok(())
}
