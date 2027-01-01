#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::domain::DiscriminatorShape;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, FindingCanonicalGap,
    MissingDiscriminatorFact, Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence,
    SourceLocation, StageEvidence, StageState,
};
use std::collections::BTreeSet;

fn base_site_finding(id: &str, family: ProbeFamily) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation {
                file: std::path::PathBuf::from("src/lib.rs"),
                line: 1,
                column: 4,
            },
            owner: Some(crate::domain::SymbolId("src/lib.rs::can_vote".to_string())),
            family,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "age >= 18".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reached"),
            infect: StageEvidence::new(StageState::Yes, Confidence::High, "infected"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagated"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Medium, "observed"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "weak discriminator",
                ),
            },
        },
        confidence: 0.75,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn gapped_site_finding(id: &str, family: ProbeFamily, gap_id: &str, missing: &str) -> Finding {
    let mut finding = base_site_finding(id, family.clone());
    finding.id = id.to_string();
    finding.probe.id = ProbeId(id.to_string());
    finding.probe.family = family.clone();
    finding.probe.owner = Some(crate::domain::SymbolId("src/lib.rs::can_vote".to_string()));
    finding.probe.expression = "age >= 18".to_string();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step =
        Some("Add boundary tests for below, equal, and above the changed threshold with exact assertions.".to_string());
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact::equality_spelled(
        missing.to_string(),
        "no test uses the boundary".to_string(),
        None,
    )];
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: gap_id.to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "can_vote".to_string(),
        behavior_kind: match family {
            ProbeFamily::Predicate => "predicate_boundary".to_string(),
            ProbeFamily::ReturnValue => "return_value".to_string(),
            _ => "other".to_string(),
        },
        probe_kind: family.as_str().to_string(),
        normalized_discriminator: missing.to_string(),
    });
    finding
}

#[test]
fn same_site_shared_missing_discriminator_collapses_to_one_group() -> Result<(), String> {
    let predicate = gapped_site_finding(
        "probe:lib:1:predicate",
        ProbeFamily::Predicate,
        "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
        "age == 18",
    );
    let return_value = gapped_site_finding(
        "probe:lib:1:return_value",
        ProbeFamily::ReturnValue,
        "gap:rust:src/lib.rs:can_vote:return_value:return_value:age>=18",
        "age == 18",
    );
    let mut return_value = return_value;
    return_value.recommended_next_step = Some(
        "Replace broad assertions with exact equality or a property that constrains the changed returned value.".to_string(),
    );
    let third = gapped_site_finding(
        "probe:lib:1:predicate_alt",
        ProbeFamily::Predicate,
        "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18:alt",
        "age == 18",
    );

    let findings = [predicate, return_value, third];
    let groups = canonical_group_members(&findings);
    if groups.len() != 1 {
        return Err(format!("expected one group, got {}", groups.len()));
    }
    let (primary, members) = &groups[0];
    if members.len() != 3 {
        return Err(format!("expected three raw members, got {}", members.len()));
    }
    if primary.probe.family != ProbeFamily::Predicate {
        return Err("predicate probe should rank as the primary diagnostic".to_string());
    }
    let ids = members
        .iter()
        .map(|finding| finding.id.as_str())
        .collect::<BTreeSet<_>>();
    if ids.len() != 3 {
        return Err("group must retain every finding id".to_string());
    }
    Ok(())
}

/// Group order is a function of the groups' stable keys, not of the order
/// the snapshot lists findings in (#11862 made it follow list order).
#[test]
fn group_order_does_not_depend_on_the_order_findings_are_listed() -> Result<(), String> {
    let canonical = gapped_site_finding(
        "probe:lib:9:predicate",
        ProbeFamily::Predicate,
        "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
        "age == 18",
    );
    let mut raw = gapped_site_finding(
        "probe:lib:2:predicate",
        ProbeFamily::Predicate,
        "unused",
        "other == 1",
    );
    raw.canonical_gap = None;
    raw.probe.location.line = 2;

    let primaries = |findings: &[Finding]| -> Vec<String> {
        canonical_group_members(findings)
            .into_iter()
            .map(|(primary, _)| primary.id.clone())
            .collect()
    };
    let forward = primaries(&[canonical.clone(), raw.clone()]);
    let reversed = primaries(&[raw, canonical]);
    if forward != reversed {
        return Err(format!(
            "order moved with input: {forward:?} vs {reversed:?}"
        ));
    }
    if forward != ["probe:lib:9:predicate", "probe:lib:2:predicate"] {
        return Err(format!("canonical group must sort before raw: {forward:?}"));
    }
    Ok(())
}

#[test]
fn same_site_different_missing_values_stay_separate() -> Result<(), String> {
    let first = gapped_site_finding(
        "probe:lib:1:predicate",
        ProbeFamily::Predicate,
        "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
        "age == 18",
    );
    let mut second = gapped_site_finding(
        "probe:lib:1:return_value",
        ProbeFamily::ReturnValue,
        "gap:rust:src/lib.rs:can_vote:return_value:return_value:age>=18",
        "age >= 18",
    );
    second.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "age >= 18".to_string(),
        reason: "missing return pin".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];

    let findings = [first, second];
    let groups = canonical_group_members(&findings);
    if groups.len() != 2 {
        return Err(format!("expected two groups, got {}", groups.len()));
    }
    Ok(())
}
