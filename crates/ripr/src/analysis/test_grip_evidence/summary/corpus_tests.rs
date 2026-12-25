#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
//! Analyzer-backed `TestEvidenceSummary` corpus for #1893.

use super::*;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::analysis::seam_inventory::inventory_seams_from_index;
use crate::analysis::seams::{RepoSeam, SeamKind};
use crate::analysis::test_grip_evidence::evidence_for_seam;
use crate::domain::OracleKind;
use std::path::PathBuf;

fn index_from_files(files: &[(PathBuf, &str)]) -> Result<RustIndex, String> {
    let adapter = RaRustSyntaxAdapter;
    let mut index = RustIndex::default();
    for (path, source) in files {
        let facts = adapter
            .summarize_file(path, source)
            .map_err(|error| error.to_string())?;
        index.extend_tests(facts.tests.iter().cloned());
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(path.clone(), facts);
    }
    Ok(index)
}

fn boundary_seam(index: &RustIndex) -> Result<RepoSeam, String> {
    let prod = PathBuf::from("src/lib.rs");
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), index);
    seams
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())
}

fn evidence_for_test_source(tests_src: &str) -> Result<(RepoSeam, TestGripEvidence), String> {
    let prod = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n";
    let index = index_from_files(&[
        (PathBuf::from("src/lib.rs"), prod),
        (PathBuf::from("tests/boundary.rs"), tests_src),
    ])?;
    let seam = boundary_seam(&index)?;
    let evidence = evidence_for_seam(&seam, &index);
    Ok((seam, evidence))
}

fn summary_for_test_source(tests_src: &str) -> Result<TestEvidenceSummary, String> {
    let (seam, evidence) = evidence_for_test_source(tests_src)?;
    Ok(evidence.test_evidence_summary(&seam, SubjectSet::WorkspaceComplete))
}

fn related_entry<'a>(
    summary: &'a TestEvidenceSummary,
    test_name: &str,
) -> Option<&'a crate::domain::TestEvidenceEntry> {
    summary
        .related_tests
        .iter()
        .find(|entry| entry.test_name == test_name)
}

fn error_variant_summary(tests_src: &str) -> Result<TestEvidenceSummary, String> {
    let prod = "pub enum PayErr { Boundary, Other }\npub fn pay(amount: i32) -> Result<i32, PayErr> {\n    if amount < 0 {\n        return Err(PayErr::Boundary);\n    }\n    Ok(amount)\n}\n";
    let index = index_from_files(&[
        (PathBuf::from("src/lib.rs"), prod),
        (PathBuf::from("tests/pay.rs"), tests_src),
    ])?;
    let prod_path = PathBuf::from("src/lib.rs");
    let seam = inventory_seams_from_index(std::slice::from_ref(&prod_path), &index)
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error variant seam".to_string())?;
    let evidence = evidence_for_seam(&seam, &index);
    Ok(evidence.test_evidence_summary(&seam, SubjectSet::WorkspaceComplete))
}

#[test]
fn broad_is_err_stays_distinct_from_exact_error_variant() -> Result<(), String> {
    let broad_src = "#[test]\nfn smoke() {\n    assert!(pay(-1).is_err());\n}\n";
    let exact_src = "#[test]\nfn exact_variant() {\n    assert!(matches!(pay(-1), Err(PayErr::Boundary)));\n}\n";
    let broad = error_variant_summary(broad_src)?;
    let exact = error_variant_summary(exact_src)?;
    assert_ne!(broad.fingerprint, exact.fingerprint);
    let broad_row = related_entry(&broad, "smoke").ok_or("smoke row")?;
    let exact_row = related_entry(&exact, "exact_variant").ok_or("exact row")?;
    assert_eq!(broad_row.oracle_kind, OracleKind::BroadError.as_str());
    assert_eq!(
        exact_row.oracle_kind,
        OracleKind::ExactErrorVariant.as_str()
    );
    Ok(())
}

#[test]
fn boundary_equality_pins_alternate_value() -> Result<(), String> {
    let tests_src =
        "#[test]\nfn boundary() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    let summary = summary_for_test_source(tests_src)?;
    let row = related_entry(&summary, "boundary").ok_or("boundary row")?;
    assert_eq!(row.oracle_kind, "exact_value");
    assert_eq!(summary.behavior_family, "predicate_boundary");
    Ok(())
}

#[test]
fn wrong_owner_nearby_stays_weak_not_direct() -> Result<(), String> {
    let tests_src = "pub fn other(amount: i32, _threshold: i32) -> i32 { amount }\n\n#[test]\nfn wrong_owner() {\n    assert_eq!(other(100, 100), 100);\n}\n";
    let prod = format!(
        "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {{\n    if amount >= threshold {{ amount - 10 }} else {{ amount }}\n}}\n\n{tests_src}"
    );
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), prod.as_str())])?;
    let seam = boundary_seam(&index)?;
    let evidence = evidence_for_seam(&seam, &index);
    let summary = evidence.test_evidence_summary(&seam, SubjectSet::WorkspaceComplete);
    let row = related_entry(&summary, "wrong_owner").ok_or("wrong_owner row")?;
    assert_ne!(
        row.relation_reason, "direct_owner_call",
        "wrong owner must not receive direct-owner credit: {:?}",
        row.relation_reason
    );
    Ok(())
}

#[test]
fn proximity_only_relation_is_labeled() -> Result<(), String> {
    let tests_src = "#[test]\nfn same_file_neighbor() {\n    assert_eq!(other(1, 2), 1);\n}\n";
    let prod = format!(
        "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {{\n    if amount >= threshold {{ amount - 10 }} else {{ amount }}\n}}\npub fn other(amount: i32, _threshold: i32) -> i32 {{ amount }}\n\n{tests_src}"
    );
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), prod.as_str())])?;
    let seam = boundary_seam(&index)?;
    let evidence = evidence_for_seam(&seam, &index);
    let summary = evidence.test_evidence_summary(&seam, SubjectSet::WorkspaceComplete);
    let row = related_entry(&summary, "same_file_neighbor").ok_or("same_file_neighbor row")?;
    assert_ne!(
        row.relation_reason, "direct_owner_call",
        "proximity without a direct owner call must not claim direct-owner credit"
    );
    assert!(
        matches!(
            row.relation_reason.as_str(),
            "same_test_file" | "weak_token_substring" | "same_module"
        ),
        "unexpected relation: {:?}",
        row.relation_reason
    );
    Ok(())
}

#[test]
fn formatting_only_test_changes_preserve_fingerprint() -> Result<(), String> {
    let compact = "#[test]\nfn spaced(){assert_eq!(discounted_total(100,100),90);}\n";
    let spaced = "#[test]\nfn spaced() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    let compact_summary = summary_for_test_source(compact)?;
    let spaced_summary = summary_for_test_source(spaced)?;
    assert_eq!(compact_summary.fingerprint, spaced_summary.fingerprint);
    Ok(())
}

#[test]
fn semantic_oracle_change_alters_fingerprint() -> Result<(), String> {
    let exact = "#[test]\nfn pin() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    let broad = "#[test]\nfn pin() {\n    assert!(discounted_total(100, 100) > 0);\n}\n";
    let exact_summary = summary_for_test_source(exact)?;
    let broad_summary = summary_for_test_source(broad)?;
    assert_ne!(exact_summary.fingerprint, broad_summary.fingerprint);
    let exact_row = related_entry(&exact_summary, "pin").ok_or("exact pin")?;
    let broad_row = related_entry(&broad_summary, "pin").ok_or("broad pin")?;
    assert_eq!(exact_row.oracle_kind, "exact_value");
    assert_ne!(exact_row.oracle_kind, broad_row.oracle_kind);
    Ok(())
}

#[test]
fn producer_summary_carries_owner_and_sink() -> Result<(), String> {
    let tests_src = "#[test]\nfn ok() {\n    assert_eq!(discounted_total(5, 5), -5);\n}\n";
    let summary = summary_for_test_source(tests_src)?;
    assert_eq!(summary.owner, "src/lib.rs::discounted_total");
    assert_eq!(summary.expected_sink, "return_value");
    assert_eq!(summary.input_subject_set, "workspace_complete");
    assert!(
        summary
            .related_tests
            .iter()
            .all(|row| row.relation_reason != "unknown"),
        "relations must come from producer facts, not inference"
    );
    Ok(())
}

#[test]
fn missing_boundary_discriminator_is_retained() -> Result<(), String> {
    let tests_src = "#[test]\nfn weak_only() {\n    assert!(discounted_total(1, 2) >= 0);\n}\n";
    let (seam, evidence) = evidence_for_test_source(tests_src)?;
    let produced = evidence
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect::<Vec<_>>();
    assert!(
        !produced.is_empty(),
        "the producer must report the unexercised boundary"
    );
    let summary = evidence.test_evidence_summary(&seam, SubjectSet::WorkspaceComplete);
    assert_eq!(summary.missing_discriminators, produced);
    assert_eq!(summary.missing_discriminator_count, produced.len());
    Ok(())
}

/// #1893: the summary records the scope the caller declared, so a scoped
/// inventory does not read as a complete one.
#[test]
fn declared_input_scope_reaches_the_summary() -> Result<(), String> {
    let tests_src = "#[test]\nfn ok() {\n    assert_eq!(discounted_total(5, 5), -5);\n}\n";
    let (seam, evidence) = evidence_for_test_source(tests_src)?;
    for (declared, recorded) in [
        (SubjectSet::WorkspaceComplete, "workspace_complete"),
        (SubjectSet::PartialIndex, "partial_index"),
        (SubjectSet::Unspecified, "unspecified_input_completeness"),
    ] {
        let summary = evidence.test_evidence_summary(&seam, declared);
        assert_eq!(summary.input_subject_set, recorded);
    }
    Ok(())
}
