#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "domain"))]
use super::*;
use crate::domain::{DiagnosticConfidence, DiagnosticWitness, DiagnosticWitnessLimitation};

fn witness_with_fix_site() -> DiagnosticWitness {
    DiagnosticWitness {
        kind: "static_discriminator_gap".to_string(),
        probe_family: "test".to_string(),
        changed_expression: "expr".to_string(),
        before: None,
        before_condition: None,
        after: None,
        expected_sink: None,
        missing_discriminators: Vec::new(),
        fix_site: Some(crate::domain::DiagnosticFixSite {
            file: "src/lib.rs".to_string(),
            line: 10,
            test_name: "test_foo".to_string(),
            current_oracle: None,
            oracle_kind: "exact_value".to_string(),
            oracle_strength: "strong".to_string(),
            oracle_location: None,
        }),
        suggested_assertion: None,
        explain_command: "ripr explain".to_string(),
        confidence: DiagnosticConfidence {
            value: Some(0.8),
            basis: "static_only".to_string(),
        },
        limitations: Vec::new(),
    }
}

fn witness_with_limitation(kind: &str) -> DiagnosticWitness {
    let mut witness = witness_with_fix_site();
    witness.fix_site = None;
    witness.limitations = vec![DiagnosticWitnessLimitation {
        kind: kind.to_string(),
        detail: "test limitation".to_string(),
    }];
    witness
}

fn bare_witness() -> DiagnosticWitness {
    let mut witness = witness_with_fix_site();
    witness.fix_site = None;
    witness.limitations = Vec::new();
    witness
}

#[test]
fn fix_site_ready_when_fix_site_present_and_no_limitation() {
    let summary = FixInstructionSummary::from_witness(&witness_with_fix_site());
    assert_eq!(summary.state, FixInstructionState::FixSiteReady);
    assert!(summary.has_fix_site);
}

#[test]
fn static_limitation_when_missing_discriminator() {
    let witness = witness_with_limitation("missing_discriminator_unavailable");
    let summary = FixInstructionSummary::from_witness(&witness);
    assert_eq!(summary.state, FixInstructionState::StaticLimitation);
}

#[test]
fn stale_when_stale_limitation_present() {
    let witness = witness_with_limitation("snapshot_stale");
    let summary = FixInstructionSummary::from_witness(&witness);
    assert_eq!(summary.state, FixInstructionState::Stale);
}

#[test]
fn inspect_only_when_no_fix_site_and_no_limitations() {
    let summary = FixInstructionSummary::from_witness(&bare_witness());
    assert_eq!(summary.state, FixInstructionState::InspectOnly);
}

#[test]
fn unavailable_when_no_witness() {
    let summary = FixInstructionSummary::unavailable();
    assert_eq!(summary.state, FixInstructionState::Unavailable);
    assert!(!summary.has_fix_site);
}

#[test]
fn stale_takes_precedence_over_static_limitation() {
    let mut witness = witness_with_limitation("missing_discriminator_unavailable");
    witness.limitations.push(DiagnosticWitnessLimitation {
        kind: "snapshot_stale".to_string(),
        detail: "stale".to_string(),
    });
    let summary = FixInstructionSummary::from_witness(&witness);
    assert_eq!(summary.state, FixInstructionState::Stale);
}

fn identity_context<'a>(
    canonical: &'a CanonicalItemId,
    head: &'a str,
    witness: &'a DiagnosticWitness,
) -> FixInstructionIdentityContext<'a> {
    FixInstructionIdentityContext {
        canonical_item: Some(canonical),
        workspace_identity: Some("ws:demo"),
        repository_head: Some(head),
        snapshot_currentness: Some(InstructionSnapshotCurrentness::Current),
        witness: Some(witness),
    }
}

#[test]
fn semantic_id_stable_when_only_snapshot_head_moves() -> Result<(), String> {
    let witness = witness_with_fix_site();
    let canonical = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    let mut first = FixInstructionSummary::from_witness(&witness);
    first.attach_identities(&identity_context(&canonical, "aaa", &witness));
    let mut second = FixInstructionSummary::from_witness(&witness);
    second.attach_identities(&identity_context(&canonical, "bbb", &witness));
    assert_eq!(
        first.instruction_semantic_id, second.instruction_semantic_id,
        "semantic id must not move for snapshot-only change"
    );
    assert_ne!(
        first.instruction_instance_id, second.instruction_instance_id,
        "instance id must move when snapshot head moves"
    );
    Ok(())
}

#[test]
fn semantic_id_changes_when_instruction_state_changes() -> Result<(), String> {
    let ready_witness = witness_with_fix_site();
    let limited_witness = witness_with_limitation("missing_discriminator_unavailable");
    let canonical = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    let mut ready = FixInstructionSummary::from_witness(&ready_witness);
    ready.attach_identities(&identity_context(&canonical, "aaa", &ready_witness));
    let mut limited = FixInstructionSummary::from_witness(&limited_witness);
    limited.attach_identities(&identity_context(&canonical, "aaa", &limited_witness));
    assert_ne!(
        ready.instruction_semantic_id,
        limited.instruction_semantic_id
    );
    Ok(())
}

#[test]
fn stale_instance_does_not_authorize_current_operation() -> Result<(), String> {
    let witness = witness_with_limitation("snapshot_stale");
    let canonical = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    let mut summary = FixInstructionSummary::from_witness(&witness);
    let context = identity_context(&canonical, "aaa", &witness);
    summary.attach_identities(&context);
    assert!(!summary.instance_authorizes_current_operation(&context));
    Ok(())
}

#[test]
fn typed_ids_reject_cross_class_parse() -> Result<(), String> {
    match InstructionSemanticId::parse("instruction-instance:deadbeef") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected parse failure, got {value:?}"));
        }
    }
    match InstructionInstanceId::parse("instruction-semantic:deadbeef") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected parse failure, got {value:?}"));
        }
    }
    match InstructionSemanticId::parse("gap:67f9714ba37b3967") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected parse failure, got {value:?}"));
        }
    }
    Ok(())
}

#[test]
fn instance_id_requires_completed_snapshot_fields() -> Result<(), String> {
    let witness = witness_with_fix_site();
    let canonical = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    let mut summary = FixInstructionSummary::from_witness(&witness);
    let partial = FixInstructionIdentityContext {
        canonical_item: Some(&canonical),
        workspace_identity: None,
        repository_head: None,
        snapshot_currentness: None,
        witness: Some(&witness),
    };
    summary.attach_identities(&partial);
    assert!(summary.instruction_semantic_id.is_some());
    assert!(summary.instruction_instance_id.is_none());
    assert!(!summary.instance_authorizes_current_operation(&partial));
    Ok(())
}
