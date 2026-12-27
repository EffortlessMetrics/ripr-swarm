#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    CheckOutputSuppressedFinding, ReviewCommentsSuppression, check_output_suppressed_findings,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::canonical_gap::seam_nameable_ids;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::{Confidence, StageEvidence, StageState};
use crate::output::suppressions::{CheckSuppressionCandidate, SuppressionEntry};
use serde_json::json;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

fn seam_at(owner: &str, line: usize) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/retry.rs",
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        "attempt >= limit",
        RequiredDiscriminator::BoundaryValue {
            description: "attempt == limit".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "test stage");
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(),
            unresolved_reach_limit: None,
            activate: stage(),
            propagate: stage(),
            observe: stage(),
            discriminate: stage(),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: SeamGripClass::WeaklyGripped,
    }
}

fn id_entry(id: &str) -> SuppressionEntry {
    let mut entry = super::synthetic_entry(id);
    entry.owner = "team".to_string();
    entry
}

fn aliases(candidates: &[CheckSuppressionCandidate]) -> Vec<usize> {
    candidates
        .iter()
        .map(|candidate| candidate.finding_aliases.len())
        .collect()
}

const OWNER: &str = "src/retry.rs::retry_allowed";

#[test]
fn a_unique_bare_id_binds_to_exactly_one_seam() {
    let only = seam_at(OWNER, 3);
    let other = seam_at("src/retry.rs::backoff_ms", 9);
    let id = seam_nameable_ids(&only)[0].clone();
    let entries = vec![id_entry(&id)];
    let (candidates, warnings) = CheckSuppressionCandidate::for_seams(
        Path::new("."),
        &[&only, &other],
        &entries,
        Some(&BTreeSet::new()),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(aliases(&candidates), vec![1, 0]);
    assert_eq!(candidates[0].finding_aliases, vec![id]);
}

#[test]
fn an_id_naming_two_selected_seams_warns_and_suppresses_nothing() {
    let first = seam_at(OWNER, 3);
    let second = seam_at(OWNER, 12);
    let id = seam_nameable_ids(&first)[0].clone();
    assert_eq!(id, seam_nameable_ids(&second)[0]);
    let entries = vec![id_entry(&id)];
    let (candidates, warnings) = CheckSuppressionCandidate::for_seams(
        Path::new("."),
        &[&first, &second],
        &entries,
        Some(&BTreeSet::from([id.clone()])),
    );
    assert_eq!(aliases(&candidates), vec![0, 0]);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("names 2 review seams"), "{warnings:?}");
}

#[test]
fn an_unselected_sibling_makes_the_id_ambiguous() {
    // Only the second seam is selected; the first sits outside the cap but
    // carries the same bare id, so the entry must not reach the second.
    let first = seam_at(OWNER, 3);
    let second = seam_at(OWNER, 12);
    let id = seam_nameable_ids(&first)[0].clone();
    let entries = vec![id_entry(&id)];
    let (candidates, warnings) = CheckSuppressionCandidate::for_seams(
        Path::new("."),
        &[&second],
        &entries,
        Some(&BTreeSet::from([id.clone()])),
    );
    assert_eq!(aliases(&candidates), vec![0]);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("another seam in the diff-scoped inventory"),
        "{warnings:?}"
    );
}

#[test]
fn an_id_is_refused_when_the_full_inventory_is_unavailable() {
    let only = seam_at(OWNER, 3);
    let id = seam_nameable_ids(&only)[0].clone();
    let entries = vec![id_entry(&id)];
    let (candidates, warnings) =
        CheckSuppressionCandidate::for_seams(Path::new("."), &[&only], &entries, None);
    assert_eq!(aliases(&candidates), vec![0]);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("inventory is unavailable")),
        "{warnings:?}"
    );
}

#[test]
fn an_ordinal_id_is_refused_with_a_warning() {
    let only = seam_at(OWNER, 3);
    let id = format!("{}.2", seam_nameable_ids(&only)[0]);
    let entries = vec![id_entry(&id)];
    let (candidates, warnings) = CheckSuppressionCandidate::for_seams(
        Path::new("."),
        &[&only],
        &entries,
        Some(&BTreeSet::new()),
    );
    assert_eq!(aliases(&candidates), vec![0]);
    assert!(
        warnings.iter().any(|w| w.contains("collision ordinal")),
        "{warnings:?}"
    );
}

#[test]
fn a_static_class_entry_is_reported_not_silently_skipped() {
    let only = seam_at(OWNER, 3);
    let mut entry = super::synthetic_entry("unused");
    entry.finding_id = None;
    entry.path = Some("src/retry.rs".to_string());
    entry.function = Some("retry_allowed".to_string());
    entry.static_class = Some("weakly_exposed".to_string());
    entry.owner = "team".to_string();
    let suppression = ReviewCommentsSuppression::with_today(
        Some("policy.toml".to_string()),
        vec![entry],
        Vec::new(),
        "2026-01-01".to_string(),
    );
    let resolved = suppression.resolve(Path::new("."), &[&only]);
    assert!(resolved.by_seam.is_empty());
    assert_eq!(resolved.warnings.len(), 1, "{:?}", resolved.warnings);
    assert!(
        resolved.warnings[0].contains(
            "static_class, which does not apply to review-comments seams; entry not applied"
        ),
        "{:?}",
        resolved.warnings
    );
}

#[test]
fn only_findings_marked_suppressed_are_read_from_check_output() {
    let document = json!({"findings": [
        {"id": "probe:a", "suppressed": true, "suppressed_by": "src/a.rs::f"},
        {"id": "probe:b"},
        {"id": "probe:c", "suppressed": false},
        {"suppressed": true, "suppressed_by": "src/**"},
    ]});
    assert_eq!(
        check_output_suppressed_findings(&document),
        vec![CheckOutputSuppressedFinding {
            finding_id: "probe:a".to_string(),
            selector: "src/a.rs::f".to_string(),
        }]
    );
    assert!(check_output_suppressed_findings(&json!({})).is_empty());
}

#[test]
fn a_check_output_function_label_is_not_widened_to_the_owner() {
    let suppression = ReviewCommentsSuppression::with_today(
        None,
        Vec::new(),
        vec![CheckOutputSuppressedFinding {
            finding_id: "probe:a".to_string(),
            selector: "src/a.rs::f".to_string(),
        }],
        "2026-01-01".to_string(),
    );
    let entries = suppression.check_output_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].finding_id.as_deref(), Some("probe:a"));
    assert!(entries[0].path.is_none() && entries[0].function.is_none());
}

#[test]
fn check_output_suppresses_only_the_named_finding_in_a_two_seam_function() {
    let kept = seam_at(OWNER, 3);
    let mut suppressed = seam_at(OWNER, 12);
    // Distinct expression so each finding has its own id.
    suppressed.seam = RepoSeam::new(
        "src/retry.rs",
        OWNER,
        SeamKind::PredicateBoundary,
        120,
        12,
        "attempt > limit",
        RequiredDiscriminator::BoundaryValue {
            description: "attempt == limit".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    suppressed.evidence.seam_id = suppressed.seam.id().clone();
    let id = seam_nameable_ids(&suppressed)[0].clone();
    assert_ne!(id, seam_nameable_ids(&kept)[0]);
    let suppression = ReviewCommentsSuppression::with_today(
        None,
        Vec::new(),
        vec![CheckOutputSuppressedFinding {
            finding_id: id,
            selector: "src/retry.rs::retry_allowed".to_string(),
        }],
        "2026-01-01".to_string(),
    )
    .with_inventory_shared_ids(BTreeSet::new());
    let resolved = suppression.resolve(Path::new("."), &[&kept, &suppressed]);
    assert_eq!(
        resolved.by_seam.keys().cloned().collect::<Vec<_>>(),
        vec![suppressed.seam.id().as_str().to_string()],
        "{:?}",
        resolved.warnings
    );
}
