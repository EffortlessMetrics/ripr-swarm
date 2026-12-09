#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

fn synthetic_corpus() -> Value {
    json!({"cases": [], "exclusions": [1], "observations": [1, 2]})
}

#[test]
fn wire_envelope_check_rejects_embedded_packets_and_markers() -> Result<(), String> {
    let seam_id = "seam-demo";
    let plain_card = json!({
        "kind": "repair_card.v1",
        "seam_id": seam_id,
        "note": "compact card without packet content",
    });
    let plain_wire = serde_json::to_string_pretty(&plain_card)
        .map_err(|error| format!("serialize plain card: {error}"))?;
    if !wire_omits_packet_envelope(&plain_wire, seam_id) {
        return Err("a card without packet content must omit the envelope".to_string());
    }
    let embedded = json!({
        "kind": "repair_card.v1",
        "seam_id": seam_id,
        "packet": "{\"packets\":[{\"seam_id\":\"seam-demo\"}]}",
    });
    let embedded_wire = serde_json::to_string_pretty(&embedded)
        .map_err(|error| format!("serialize embedded card: {error}"))?;
    if wire_omits_packet_envelope(&embedded_wire, seam_id) {
        return Err("an embedded packet envelope must not pass the omission check".to_string());
    }
    let marker_card =
        format!("{{\"kind\":\"repair_card.v1\",\"marker\":\"{PACKET_ENVELOPE_MARKER}\"}}");
    if wire_omits_packet_envelope(&marker_card, seam_id) {
        return Err("the raw CLI format marker must not pass the omission check".to_string());
    }
    Ok(())
}

#[test]
fn report_is_deterministic_across_runs() -> Result<(), String> {
    let first = repair_card_usability_report(&synthetic_corpus())?;
    let second = repair_card_usability_report(&synthetic_corpus())?;
    let first_rendered = serde_json::to_string_pretty(&first)
        .map_err(|error| format!("serialize first report: {error}"))?;
    let second_rendered = serde_json::to_string_pretty(&second)
        .map_err(|error| format!("serialize second report: {error}"))?;
    if first_rendered != second_rendered {
        return Err("the usability report must be byte-identical across runs".to_string());
    }
    Ok(())
}

#[test]
fn every_profile_satisfies_the_ratification_relations() -> Result<(), String> {
    let report = repair_card_usability_report(&synthetic_corpus())?;
    let profiles = report
        .get("synthetic_profiles")
        .and_then(Value::as_array)
        .ok_or_else(|| "synthetic_profiles must be an array".to_string())?;
    if profiles.len() != 4 {
        return Err(format!(
            "expected four synthetic profiles, got {}",
            profiles.len()
        ));
    }
    // The card-vs-packet size comparison is a reported measurement, not a
    // ratification relation: on these single-seam synthetic profiles the
    // compact card wire is not smaller than the single-seam packet wire,
    // because both are small and the card carries its envelope, nine
    // detail references, and digests. The ratification relations are the
    // default bounds and the packet-envelope boundaries.
    let mut violations = Vec::new();
    for profile in profiles {
        let name = profile
            .get("profile")
            .and_then(Value::as_str)
            .map_or("unknown", |name| name);
        for relation in [
            "card_within_default_item_bound",
            "card_within_default_byte_bound",
            "wire_card_omits_packet_envelope",
            "packet_envelope_surfaces_seam",
        ] {
            if profile.get(relation).and_then(Value::as_bool) != Some(true) {
                violations.push(format!("{name}: {relation}"));
            }
        }
    }
    if !violations.is_empty() {
        return Err(format!(
            "ratification relations violated: {}",
            violations.join(", ")
        ));
    }
    Ok(())
}

#[test]
fn zero_attempt_cases_keep_real_measurement_not_measurable() -> Result<(), String> {
    let report = repair_card_usability_report(&synthetic_corpus())?;
    let real = report
        .get("real_opportunities")
        .ok_or_else(|| "real_opportunities missing".to_string())?;
    if real.get("attempt_cases").and_then(Value::as_u64) != Some(0) {
        return Err("the synthetic corpus carries no attempt cases".to_string());
    }
    if real.get("card_measurement_state").and_then(Value::as_str) != Some("not_measurable") {
        return Err("zero attempt cases must keep real measurement not_measurable".to_string());
    }
    if real.get("exclusions").and_then(Value::as_u64) != Some(1)
        || real.get("observations").and_then(Value::as_u64) != Some(2)
    {
        return Err("exclusions and observations must stay in the denominator".to_string());
    }
    Ok(())
}

#[test]
fn attempt_cases_flip_real_measurement_to_measurable() -> Result<(), String> {
    let corpus = json!({"cases": [1], "exclusions": [], "observations": []});
    let report = repair_card_usability_report(&corpus)?;
    if report
        .get("real_opportunities")
        .and_then(|real| real.get("card_measurement_state"))
        .and_then(Value::as_str)
        != Some("measurable")
    {
        return Err("attempt cases must make real measurement measurable".to_string());
    }
    Ok(())
}

#[test]
fn ratified_defaults_match_the_domain_constants() -> Result<(), String> {
    let report = repair_card_usability_report(&synthetic_corpus())?;
    let defaults = report
        .get("ratified_defaults")
        .ok_or_else(|| "ratified_defaults missing".to_string())?;
    if defaults.get("max_detail_items").and_then(Value::as_u64)
        != Some(DEFAULT_REPAIR_CARD_MAX_DETAIL_ITEMS as u64)
        || defaults.get("max_serialized_bytes").and_then(Value::as_u64)
            != Some(DEFAULT_REPAIR_CARD_MAX_SERIALIZED_BYTES as u64)
    {
        return Err("ratified defaults must name the domain constants verbatim".to_string());
    }
    Ok(())
}
