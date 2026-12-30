#![cfg(not(ripr_lib_test_skip = "output"))]
//! What a gap ledger needs before it may say that it covers the workspace,
//! and before its records may be told apart. Each case changes one part of a
//! complete document, so every check stands on its own.

use super::{
    GapRecord, corpus_identity_is_well_formed, parse_gap_records_json,
    recorded_refusal_repair_route, repo_exposure_analysis_coverage,
    validate_gap_record_seam_identities, verified_analysis_coverage,
};
use serde_json::{Value, json};

fn corpus() -> Value {
    json!({
        "scope": "rust_workspace",
        "cache_schema_version": crate::analysis::seam_cache::CACHE_SCHEMA_VERSION,
        "files_content_hash": "0123456789abcdef",
        "analyzed_production_files": ["src/lib.rs"],
    })
}

/// A complete run over the whole workspace that found no seam.
fn complete_run() -> Value {
    json!({
        "artifact": { "kind": "repo_exposure", "producer": { "tool": "ripr" } },
        "scope": "repo",
        "run_status": "complete",
        "seams": [],
        "analysis_outcome": { "analysis_complete": true },
        "source_subject": { "corpus": corpus() },
        "portable_workspace_identity": "tree-1",
        "analysis_inputs": {
            "cfg_features_hash": "a",
            "config_hash": "b",
            "test_intent_hash": "c",
            "suppressions_hash": "d",
            "workspace_manifests_hash": "e",
            "lockfile_hash": "f",
            "toolchain_hash": "g",
            "analyzer_version": "h",
        },
    })
}

/// `document` with the value at `pointer` replaced, or its member removed.
fn changed(mut document: Value, pointer: &str, value: Option<Value>) -> Result<Value, String> {
    let (parent, member) = pointer
        .rsplit_once('/')
        .ok_or_else(|| format!("a pointer: {pointer}"))?;
    let parent = document
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("a parent object: {pointer}"))?;
    match value {
        Some(value) => parent.insert(member.to_string(), value),
        None => parent.remove(member),
    };
    Ok(document)
}

#[test]
fn a_corpus_identity_needs_every_part() -> Result<(), String> {
    assert!(corpus_identity_is_well_formed(&corpus()));
    for (pointer, value) in [
        ("/scope", Some(json!("changed_files"))),
        ("/scope", None),
        ("/unavailable", Some(json!("no cache key"))),
        ("/cache_schema_version", Some(json!("0"))),
        ("/cache_schema_version", None),
        ("/files_content_hash", Some(json!("0123456789ABCDEF"))),
        ("/files_content_hash", Some(json!("0123456789abcde"))),
        ("/files_content_hash", None),
    ] {
        let corpus = changed(corpus(), pointer, value.clone())?;
        assert!(
            !corpus_identity_is_well_formed(&corpus),
            "{pointer}: {value:?}"
        );
    }
    Ok(())
}

#[test]
fn only_a_complete_identified_run_covers_the_workspace() -> Result<(), String> {
    let coverage = repo_exposure_analysis_coverage(Some(&complete_run()), true, &[])
        .ok_or("a complete run covers the workspace")?;
    assert_eq!(
        coverage["corpus"]["portable_workspace_identity"], "tree-1",
        "{coverage}"
    );
    assert_eq!(
        verified_analysis_coverage(&json!({ "analysis_coverage": coverage }), &[]),
        Some(coverage.clone())
    );
    for (pointer, value) in [
        ("/analysis_outcome/analysis_complete", Some(json!(false))),
        ("/analysis_outcome/analysis_complete", None),
        ("/run_limitations", Some(json!([]))),
        ("/run_status", Some(json!("partial"))),
        ("/scope", Some(json!("diff"))),
        (
            "/limitations",
            Some(json!([{ "category": "parse_declined" }])),
        ),
        ("/source_subject/corpus/scope", Some(json!("changed_files"))),
        (
            "/source_subject/corpus/cache_schema_version",
            Some(json!("0")),
        ),
        ("/source_subject/corpus/files_content_hash", None),
        ("/source_subject/corpus/analyzed_production_files", None),
        ("/analysis_inputs/toolchain_hash", None),
        ("/analysis_inputs/toolchain_hash", Some(json!(""))),
        ("/analysis_inputs", None),
    ] {
        let source = changed(complete_run(), pointer, value.clone())?;
        assert_eq!(
            repo_exposure_analysis_coverage(Some(&source), true, &[]),
            None,
            "{pointer}: {value:?}"
        );
    }
    assert_eq!(
        repo_exposure_analysis_coverage(Some(&complete_run()), false, &[]),
        None
    );
    Ok(())
}

#[test]
fn a_run_without_a_portable_identity_covers_the_workspace_and_says_nothing_about_it()
-> Result<(), String> {
    for value in [None, Some(json!("")), Some(json!(7))] {
        let source = changed(
            complete_run(),
            "/portable_workspace_identity",
            value.clone(),
        )?;
        let coverage = repo_exposure_analysis_coverage(Some(&source), true, &[])
            .ok_or_else(|| format!("still covered: {value:?}"))?;
        assert_eq!(
            coverage["corpus"].get("portable_workspace_identity"),
            None,
            "{value:?}"
        );
    }
    Ok(())
}

fn records(rows: &[(&str, Option<&str>)]) -> Result<Vec<GapRecord>, String> {
    let rows = rows
        .iter()
        .map(|(gap, seam)| json!({ "canonical_gap_id": gap, "seam_id": seam }))
        .collect::<Vec<_>>();
    parse_gap_records_json(&json!({ "gap_records": rows }).to_string())
}

#[test]
fn records_of_one_gap_are_refused_once_any_names_a_seam() -> Result<(), String> {
    for (rows, expected) in [
        (
            &[("gap-a", Some("seam-1")), ("gap-b", Some("seam-1"))][..],
            None,
        ),
        // Older records name no seam: nothing here contradicts anything.
        (&[("gap-a", None), ("gap-a", None)][..], None),
        (&[("gap-a", Some(" ")), ("gap-a", None)][..], None),
        // Records without a gap are not records of one gap.
        (&[(" ", Some("seam-1")), (" ", Some("seam-2"))][..], None),
        (
            &[("gap-a", Some("seam-1")), ("gap-a", Some("seam-1"))][..],
            Some("duplicate gap-ledger records with seam identity for canonical gap gap-a"),
        ),
        (
            &[("gap-a", Some("seam-1")), ("gap-a", Some("seam-2"))][..],
            Some("conflicting seam identities for canonical gap gap-a"),
        ),
        (
            &[("gap-a", Some("seam-1")), ("gap-a", None)][..],
            Some("conflicting seam identities for canonical gap gap-a"),
        ),
        (
            &[("gap-a", Some("seam-1")), ("gap-a", Some(" "))][..],
            Some("conflicting seam identities for canonical gap gap-a"),
        ),
    ] {
        let expected = expected.map_or(Ok(()), |error: &str| Err(vec![error.to_string()]));
        assert_eq!(
            validate_gap_record_seam_identities(&records(rows)?),
            expected,
            "{rows:?}"
        );
    }
    Ok(())
}

#[test]
fn a_refusal_route_comes_from_an_entry_that_refuses() {
    let entry = |consumable: bool, route: &str| json!({ "downstream_consumable": consumable, "repair_route": route });
    for (document, expected) in [
        (
            json!({ "analysis_scope": { "repair_route": " rerun " }, "run_limitations": [entry(false, "other")] }),
            Some("rerun"),
        ),
        // An empty route names nothing, so the next source is read.
        (
            json!({ "analysis_scope": { "repair_route": " " }, "run_limitations": [entry(false, "other")] }),
            Some("other"),
        ),
        (
            json!({ "run_limitations": [entry(true, "still usable"), entry(false, ""), entry(false, "other")] }),
            Some("other"),
        ),
        (
            json!({ "run_limitations": [entry(true, "still usable")] }),
            None,
        ),
        (
            json!({ "run_limitations": [{ "repair_route": "says nothing" }] }),
            None,
        ),
        (json!({}), None),
    ] {
        assert_eq!(
            recorded_refusal_repair_route(&document).as_deref(),
            expected,
            "{document}"
        );
    }
}
