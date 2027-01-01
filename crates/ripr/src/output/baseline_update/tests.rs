#![cfg(not(ripr_lib_test_skip = "output"))]
use serde_json::json;

use super::{
    BaselineUpdateInput, baseline_update_after_entry_count, baseline_update_before_entry_count,
    baseline_update_ignored_new_current_count, baseline_update_migrated_count,
    baseline_update_preserved_stale_count, baseline_update_removed_resolved_count,
    baseline_update_warnings, build_baseline_update_remove_resolved, render_baseline_update_json,
    unmatched_absence_is_build_discontinuity,
};

#[test]
fn baseline_update_removes_resolved_without_adopting_new_current_debt() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "gate_baseline",
          "created_at": "unix_ms:1",
          "source_report": "old-gate.json",
          "mode": "baseline-check",
          "reviewed": false,
          "summary": {
            "entries": 3,
            "included": 2,
            "skipped": {"suppressed": 0, "not_applicable": 0, "malformed": 1, "other": 0}
          },
          "entries": [
            {
              "identity": {"seam_id": "same"},
              "path": "src/same.rs",
              "line": 1,
              "static_class": "weakly_gripped",
              "review": {
                "owner": "test-platform",
                "reason": "known baseline debt",
                "created_at": "2026-05-08T00:00:00Z",
                "review_after": "2026-08-08T00:00:00Z",
                "source": "target/ripr/reports/gate-decision.json"
              }
            },
            {"identity": {"seam_id": "gone"}, "path": "src/gone.rs", "line": 2, "static_class": "weakly_gripped"},
            {"identity": {}, "decision": "advisory"}
          ],
          "warnings": []
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/gone.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
          "decisions": [
            {"decision": "advisory", "seam_id": "same", "static_class": "weakly_gripped", "placement": {"path": "src/same.rs", "line": 1}, "evidence": {}},
            {"decision": "blocking", "seam_id": "new", "static_class": "weakly_gripped", "placement": {"path": "src/new.rs", "line": 9}, "evidence": {}}
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: ".ripr/gate-baseline.json".to_string(),
        current_gate_decision_path: "target/ripr/reports/gate-decision.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_before_entry_count(&report), 3);
    assert_eq!(baseline_update_after_entry_count(&report), 2);
    assert_eq!(baseline_update_removed_resolved_count(&report), 1);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 1);
    assert!(rendered.contains("\"seam_id\": \"same\""));
    assert!(rendered.contains("\"owner\": \"test-platform\""));
    assert!(rendered.contains("\"review_after\": \"2026-08-08T00:00:00Z\""));
    assert!(rendered.contains("\"source\": \"target/ripr/reports/gate-decision.json\""));
    assert!(!rendered.contains("\"seam_id\": \"gone\""));
    assert!(!rendered.contains("\"seam_id\": \"new\""));
    assert!(rendered.contains("\"entries\": 2"));
    assert!(rendered.contains("\"included\": 1"));
    assert!(rendered.contains("\"malformed\": 1"));
    assert!(rendered.contains("\"removed_resolved\": 1"));
    assert!(rendered.contains("\"ignored_new_current\": 1"));
    assert!(rendered.contains("preserved malformed baseline entry"));
    Ok(())
}

#[test]
fn baseline_update_preserves_ambiguous_and_fallback_matches() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"fallback": "src/fallback.rs:7:weakly_gripped"}, "path": "src/fallback.rs", "line": 7, "static_class": "weakly_gripped"},
            {"identity": {"fallback": "src/ambiguous.rs:8:weakly_gripped"}, "path": "src/ambiguous.rs", "line": 8, "static_class": "weakly_gripped"}
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/fallback.rs", "line": 7}},
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 8}},
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 8}}
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_warnings(&report).len(), 2);
    assert!(rendered.contains("src/fallback.rs:7:weakly_gripped"));
    assert!(rendered.contains("fallback path/line/static_class"));
    assert!(rendered.contains("matched 2 current decisions by fallback"));
    Ok(())
}

/// The ledger is a committed file: rerunning the update on its own output
/// must not add the same warnings again.
#[test]
fn baseline_update_rerun_records_each_warning_once() -> Result<(), String> {
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 8}},
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 8}}
          ]
        }"#;
    let update = |baseline: String| {
        build_baseline_update_remove_resolved(BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: baseline,
            current_gate_decision_json: current.to_string(),
            remove_resolved: false,
            migrate_legacy_identities: true,
        })
        .and_then(|report| {
            assert_eq!(baseline_update_warnings(&report).len(), 1);
            render_baseline_update_json(&report)
        })
    };
    let first = update(
        r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"fallback": "src/ambiguous.rs:8:weakly_gripped"}, "path": "src/ambiguous.rs", "line": 8, "static_class": "weakly_gripped"}
          ],
          "warnings": ["kept from an earlier run"]
        }"#
        .to_string(),
    )?;
    let second = update(first.clone())?;
    let warnings = |rendered: &str| -> Result<serde_json::Value, String> {
        serde_json::from_str::<serde_json::Value>(rendered)
            .map(|value| value["warnings"].clone())
            .map_err(|err| err.to_string())
    };
    let recorded = warnings(&first)?;
    assert_eq!(recorded.as_array().map(Vec::len), Some(2), "{recorded}");
    assert_eq!(recorded[0], "kept from an earlier run");
    assert_eq!(warnings(&second)?, recorded);
    Ok(())
}

/// A baseline entry's path is repository text: a line break or an escape
/// sequence in it must not reach the terminal as one.
#[test]
fn baseline_update_warnings_escape_control_characters_from_the_baseline() -> Result<(), String> {
    let decision = r#"{"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/a\nBaseline: clean\u001b[31m.rs", "line": 8}}"#;
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"fallback": "src/a\nBaseline: clean\u001b[31m.rs:8:weakly_gripped"}, "path": "src/a\nBaseline: clean\u001b[31m.rs", "line": 8, "static_class": "weakly_gripped"}
          ]
        }"#
        .to_string(),
        current_gate_decision_json: format!(
            r#"{{"schema_version": "0.1", "decisions": [{decision}, {decision}]}}"#
        ),
        remove_resolved: false,
        migrate_legacy_identities: true,
    })?;
    let warnings = baseline_update_warnings(&report);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains(r"src/a\u{0a}Baseline: clean\u{1b}[31m.rs"),
        "{warnings:?}"
    );
    assert!(!warnings[0].contains(char::is_control), "{warnings:?}");
    Ok(())
}

#[test]
fn baseline_update_preserves_refactored_entry_matched_by_canonical_gap_id() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "pricing::discount::threshold_equality",
                "seam_id": "old-seam"
              },
              "path": "src/old.rs",
              "line": 10,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "seam_id": "new-seam",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/new.rs", "line": 88},
              "evidence_record": {
                "canonical_gap_id": "pricing::discount::threshold_equality"
              }
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert!(rendered.contains("\"canonical_gap_id\": \"pricing::discount::threshold_equality\""));
    assert!(rendered.contains("\"seam_id\": \"old-seam\""));
    Ok(())
}

#[test]
fn baseline_update_uses_unique_seam_after_shared_canonical_gap_is_ambiguous() -> Result<(), String>
{
    let baseline = r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[
          {"identity":{"canonical_gap_id":"gap:shared","seam_id":"seam:a"}},
          {"identity":{"canonical_gap_id":"gap:shared","seam_id":"seam:b"}}
        ]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[
          {"decision":"advisory","canonical_gap_id":"gap:shared","seam_id":"seam:a","static_class":"weakly_gripped","placement":{"path":"src/a.rs","line":1}},
          {"decision":"advisory","canonical_gap_id":"gap:shared","seam_id":"seam:b","static_class":"weakly_gripped","placement":{"path":"src/b.rs","line":2}}
        ]}"#;
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    assert_eq!(baseline_update_before_entry_count(&report), 2);
    assert_eq!(baseline_update_after_entry_count(&report), 2);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 0);
    assert_eq!(baseline_update_warnings(&report).len(), 0);
    Ok(())
}

#[test]
fn baseline_update_rejects_invalid_inputs() {
    let valid_baseline = r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[]}"#;
    let valid_current = r#"{"schema_version":"0.1","decisions":[]}"#;
    for (baseline_json, current_json, expected) in [
        ("{", valid_current, "parse baseline baseline.json failed"),
        (
            r#"{"schema_version":"9","kind":"gate_baseline","entries":[]}"#,
            valid_current,
            "unsupported schema_version",
        ),
        (
            r#"{"schema_version":"0.1","kind":"other","entries":[]}"#,
            valid_current,
            "unsupported kind",
        ),
        (
            r#"{"schema_version":"0.1","kind":"gate_baseline"}"#,
            valid_current,
            "missing entries array",
        ),
        (
            valid_baseline,
            r#"{"schema_version":"0.1"}"#,
            "missing decisions array",
        ),
        (
            valid_baseline,
            r#"{"schema_version":"9","decisions":[]}"#,
            "unsupported schema_version",
        ),
    ] {
        let result = build_baseline_update_remove_resolved(BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: baseline_json.to_string(),
            current_gate_decision_json: current_json.to_string(),
            remove_resolved: true,
            migrate_legacy_identities: false,
        });
        assert!(
            matches!(result, Err(ref message) if message.contains(expected)),
            "{result:?}"
        );
    }
}

#[test]
fn baseline_update_migrates_legacy_identity_without_adopting_new_debt() -> Result<(), String> {
    // Issue #1964, fixture 7 + migration route: the update removes
    // resolved debt, migrates the reviewed legacy identity to the
    // unambiguously joined canonical gap id, preserves everything else,
    // and never adopts new current debt.
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {"fallback": "src/legacy.rs:7:weakly_gripped"},
              "path": "src/legacy.rs",
              "line": 7,
              "static_class": "weakly_gripped",
              "decision": "advisory",
              "evidence": {"missing_discriminator": "legacy == 7"},
              "review": {"reviewed": true, "owner": "test-platform", "reason": "known debt"}
            },
            {
              "identity": {"seam_id": "gone"},
              "path": "src/gone.rs",
              "line": 2,
              "static_class": "weakly_gripped"
            },
            {
              "identity": {"fallback": "src/plain.rs:9:weakly_gripped"},
              "path": "src/plain.rs",
              "line": 9,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/gone.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/legacy.rs", "line": 7},
              "evidence_record": {"canonical_gap_id": "legacy::gap::seven"},
              "evidence": {}
            },
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/plain.rs", "line": 9},
              "evidence": {}
            },
            {
              "decision": "blocking",
              "seam_id": "brand-new",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/new.rs", "line": 1},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: true,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    // Resolved debt removed, legacy entry migrated, plain fallback entry
    // preserved untouched, brand-new current debt ignored.
    assert_eq!(baseline_update_before_entry_count(&report), 3);
    assert_eq!(baseline_update_after_entry_count(&report), 2);
    assert_eq!(baseline_update_removed_resolved_count(&report), 1);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 1);
    assert_eq!(baseline_update_migrated_count(&report), 1);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"legacy::gap::seven\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"fallback\": \"src/legacy.rs:7:weakly_gripped\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"missing_discriminator\": \"legacy == 7\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("migrated baseline entry src/legacy.rs:7:weakly_gripped"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"migrated_legacy_identities\": ["),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"legacy_identity\": \"src/legacy.rs:7:weakly_gripped\""),
        "{rendered}"
    );
    assert!(!rendered.contains("\"seam_id\": \"gone\""), "{rendered}");
    assert!(
        !rendered.contains("\"seam_id\": \"brand-new\""),
        "{rendered}"
    );
    // The unmigratable plain entry is preserved as reviewed: the only
    // canonical gap id in the output is the migrated one (kept entry +
    // review ledger), and the plain fallback entry is untouched.
    assert!(
        rendered.contains("\"fallback\": \"src/plain.rs:9:weakly_gripped\""),
        "{rendered}"
    );
    assert_eq!(
        rendered
            .matches("\"canonical_gap_id\": \"legacy::gap::seven\"")
            .count(),
        2,
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_update_migration_is_off_by_default() -> Result<(), String> {
    // Without the explicit compatibility flag the reviewed legacy identity
    // is preserved as-is: migration is opt-in, never silent default.
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"fallback": "src/legacy.rs:7:weakly_gripped"}, "path": "src/legacy.rs", "line": 7, "static_class": "weakly_gripped"}
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/legacy.rs", "line": 7},
              "evidence_record": {"canonical_gap_id": "legacy::gap::seven"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_migrated_count(&report), 0);
    assert!(!rendered.contains("legacy::gap::seven"), "{rendered}");
    assert!(!rendered.contains("migrated baseline entry"), "{rendered}");
    assert!(
        rendered.contains("\"migrated_legacy_identities\": []"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_update_migration_refuses_conflicts_and_foreign_roots() -> Result<(), String> {
    // A reviewed canonical identity is never overwritten: the conflict
    // entry joins by fallback (the current candidate names no canonical)
    // and migration refuses with a loud reason. A foreign root never
    // joins at all: the stale-join refusal preserves the entry unchanged
    // and leaves the current decision unmatched.
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "reviewed::canonical",
                "fallback": "src/conflict.rs:1:weakly_gripped"
              },
              "path": "src/conflict.rs",
              "line": 1,
              "static_class": "weakly_gripped"
            },
            {
              "identity": {"fallback": "src/foreign.rs:2:weakly_gripped"},
              "path": "src/foreign.rs",
              "line": 2,
              "static_class": "weakly_gripped",
              "root": "/other/repo"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/conflict.rs", "line": 1},
              "evidence": {}
            },
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/foreign.rs", "line": 2},
              "evidence_record": {"canonical_gap_id": "foreign::gap"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: true,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_migrated_count(&report), 0);
    assert_eq!(baseline_update_after_entry_count(&report), 2);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"reviewed::canonical\""),
        "{rendered}"
    );
    assert!(!rendered.contains("foreign::gap"), "{rendered}");
    assert!(rendered.contains("refusing to overwrite it"), "{rendered}");
    assert!(rendered.contains("another repository root"), "{rendered}");
    assert!(rendered.contains("/other/repo -> ."), "{rendered}");
    assert_eq!(baseline_update_ignored_new_current_count(&report), 1);
    Ok(())
}

#[test]
fn baseline_update_migrate_only_preserves_unmatched_entries() -> Result<(), String> {
    // Issue #1964, review: a migration-only run (no --remove-resolved)
    // migrates what it can and preserves everything else. The reviewed
    // baseline never shrinks without the explicit shrink flag.
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {"fallback": "src/legacy.rs:7:weakly_gripped"},
              "path": "src/legacy.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            },
            {
              "identity": {"seam_id": "gone"},
              "path": "src/gone.rs",
              "line": 2,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/legacy.rs", "line": 7},
              "evidence_record": {"canonical_gap_id": "legacy::gap::seven"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: false,
        migrate_legacy_identities: true,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_before_entry_count(&report), 2);
    assert_eq!(baseline_update_after_entry_count(&report), 2);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_migrated_count(&report), 1);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"legacy::gap::seven\""),
        "{rendered}"
    );
    assert!(rendered.contains("\"seam_id\": \"gone\""), "{rendered}");
    assert!(
        rendered.contains("\"remove_resolved\": false"),
        "{rendered}"
    );
    assert!(rendered.contains("without --remove-resolved"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_update_refuses_diverged_fallback_join_as_stale() -> Result<(), String> {
    // Issue #1964, review: the update agrees with the delta refusal. A
    // diverged fallback join preserves the entry unchanged and leaves
    // the current decision unmatched (ignored, never adopted).
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "pricing::discount::old_rule",
                "fallback": "src/pricing.rs:88:weakly_gripped"
              },
              "path": "src/pricing.rs",
              "line": 88,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/pricing.rs", "line": 88},
              "evidence_record": {"canonical_gap_id": "pricing::discount::new_rule"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: true,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_after_entry_count(&report), 1);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 1);
    assert_eq!(baseline_update_migrated_count(&report), 0);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"pricing::discount::old_rule\""),
        "{rendered}"
    );
    // The new canonical appears only in the disclosure warning, never as
    // a joined identity: the entry keeps the old canonical.
    assert!(
        !rendered.contains("\"canonical_gap_id\": \"pricing::discount::new_rule\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("canonical identity diverged"),
        "{rendered}"
    );
    Ok(())
}

const BUILD_A: &str = "0.11.0+a079b4d61983f4f199cd1895af581a3495847093";
const BUILD_B: &str = "0.11.0+c60acdff5a8e3d95ef19f7fcc73b5e6896aa5a8f";

fn reviewed_unmatched_baseline(analyzer_version: Option<&str>) -> String {
    let version = analyzer_version.map_or("null".to_string(), |value| format!("\"{value}\""));
    format!(
        r#"{{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "subject": {{ "analyzer_version": {version} }},
          "entries": [
            {{
              "identity": {{
                "canonical_gap_id": "gap:dedf923a13a00573",
                "seam_id": "8f7fa8644fd12280"
              }},
              "path": "src/pricing.rs",
              "line": 88,
              "static_class": "weakly_gripped",
              "review": {{
                "reviewed": true,
                "owner": "test-platform",
                "reason": "known baseline debt",
                "created_at": "2026-10-14T00:00:00Z",
                "review_after": "2026-12-01T00:00:00Z",
                "source": "target/ripr/reports/gate-decision.json"
              }}
            }}
          ]
        }}"#
    )
}

fn empty_current(analyzer_version: Option<&str>) -> String {
    let version = analyzer_version.map_or("null".to_string(), |value| format!("\"{value}\""));
    format!(
        r#"{{
          "schema_version": "0.1",
          "subject": {{ "analyzer_version": {version} }},
          "analysis_scope": {{"scope": "diff_scoped_changed_files", "changed_production_files": ["src/pricing.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0}},
          "decisions": []
        }}"#
    )
}

fn update_unmatched(
    baseline_version: Option<&str>,
    current_version: Option<&str>,
    remove_resolved: bool,
) -> Result<super::BaselineUpdateReport, String> {
    build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: reviewed_unmatched_baseline(baseline_version),
        current_gate_decision_json: empty_current(current_version),
        remove_resolved,
        migrate_legacy_identities: false,
    })
}

/// Pre-#7941 `MatchResult::None` shrink: unmatched entries are dropped
/// whenever `--remove-resolved` is set, ignoring analyzer-build
/// discontinuity. Compared against production `removed_resolved` below
/// so restoring that arm makes the two counts match and the test fail.
fn reverted_guard_removed_resolved_count(remove_resolved: bool, unmatched_entries: usize) -> usize {
    if remove_resolved {
        unmatched_entries
    } else {
        0
    }
}

#[test]
fn unmatched_absence_classification_matches_delta_discontinuity_table() {
    assert!(!unmatched_absence_is_build_discontinuity(
        Some(BUILD_A),
        Some(BUILD_A)
    ));
    assert!(!unmatched_absence_is_build_discontinuity(None, None));
    assert!(unmatched_absence_is_build_discontinuity(
        Some(BUILD_A),
        Some(BUILD_B)
    ));
    assert!(unmatched_absence_is_build_discontinuity(
        None,
        Some(BUILD_B)
    ));
    assert!(unmatched_absence_is_build_discontinuity(
        Some(BUILD_A),
        None
    ));
}

#[test]
fn baseline_update_preserves_different_build_absence_with_reviewed_metadata() -> Result<(), String>
{
    let report = update_unmatched(Some(BUILD_A), Some(BUILD_B), true)?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_before_entry_count(&report), 1);
    assert_eq!(baseline_update_after_entry_count(&report), 1);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_preserved_stale_count(&report), 1);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 0);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"gap:dedf923a13a00573\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"review_after\": \"2026-12-01T00:00:00Z\""),
        "{rendered}"
    );
    assert!(rendered.contains("\"reviewed\": true"), "{rendered}");
    assert!(
        rendered.contains("stale identity discontinuity, not resolved debt"),
        "{rendered}"
    );
    assert!(
        rendered.contains(&format!("baseline `{BUILD_A}` -> current `{BUILD_B}`")),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_update_preserves_one_missing_stamp_absence() -> Result<(), String> {
    let missing_baseline = update_unmatched(None, Some(BUILD_B), true)?;
    assert_eq!(baseline_update_after_entry_count(&missing_baseline), 1);
    assert_eq!(baseline_update_removed_resolved_count(&missing_baseline), 0);
    assert_eq!(baseline_update_preserved_stale_count(&missing_baseline), 1);
    let rendered = render_baseline_update_json(&missing_baseline)?;
    assert!(
        rendered.contains("baseline `none recorded` -> current"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );

    let missing_current = update_unmatched(Some(BUILD_A), None, true)?;
    assert_eq!(baseline_update_after_entry_count(&missing_current), 1);
    assert_eq!(baseline_update_removed_resolved_count(&missing_current), 0);
    assert_eq!(baseline_update_preserved_stale_count(&missing_current), 1);
    Ok(())
}

#[test]
fn baseline_update_still_shrinks_same_build_genuine_absence() -> Result<(), String> {
    let report = update_unmatched(Some(BUILD_A), Some(BUILD_A), true)?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_after_entry_count(&report), 0);
    assert_eq!(baseline_update_removed_resolved_count(&report), 1);
    assert_eq!(baseline_update_preserved_stale_count(&report), 0);
    assert!(!rendered.contains("gap:dedf923a13a00573"), "{rendered}");
    assert!(!rendered.contains("test-platform"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_update_still_shrinks_unversioned_old_vs_old_absence() -> Result<(), String> {
    let report = update_unmatched(None, None, true)?;
    assert_eq!(baseline_update_after_entry_count(&report), 0);
    assert_eq!(baseline_update_removed_resolved_count(&report), 1);
    assert_eq!(baseline_update_preserved_stale_count(&report), 0);
    Ok(())
}

#[test]
fn baseline_update_migrate_only_still_preserves_build_crossing_absence() -> Result<(), String> {
    let report = update_unmatched(Some(BUILD_A), Some(BUILD_B), false)?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_after_entry_count(&report), 1);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert!(rendered.contains("without --remove-resolved"), "{rendered}");
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_update_keeps_stable_canonical_join_across_different_builds() -> Result<(), String> {
    let baseline = format!(
        r#"{{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "subject": {{ "analyzer_version": "{BUILD_A}" }},
          "entries": [
            {{
              "identity": {{
                "canonical_gap_id": "gap:surviving",
                "seam_id": "old-seam"
              }},
              "path": "src/kept.rs",
              "line": 2,
              "static_class": "weakly_gripped",
              "review": {{ "reviewed": true, "owner": "test-platform", "reason": "kept" }}
            }}
          ]
        }}"#
    );
    let current = format!(
        r#"{{
          "schema_version": "0.1",
          "subject": {{ "analyzer_version": "{BUILD_B}" }},
          "decisions": [
            {{
              "decision": "advisory",
              "canonical_gap_id": "gap:surviving",
              "seam_id": "new-seam",
              "static_class": "weakly_gripped",
              "placement": {{ "path": "src/kept.rs", "line": 88 }},
              "evidence": {{}}
            }}
          ]
        }}"#
    );
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline,
        current_gate_decision_json: current,
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_after_entry_count(&report), 1);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_preserved_stale_count(&report), 0);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 0);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"gap:surviving\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );
    assert!(
        !rendered.contains("stale identity discontinuity"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_update_preserves_renamed_build_crossing_debt_without_adopting_current()
-> Result<(), String> {
    // Distinct path/line so the pair is `MatchResult::None` rather than a
    // fallback join. Same-location canonical divergence is already
    // preserved by the stale-join refusal; this control is the
    // unmatched renamed identity across a build boundary (#7941).
    let baseline = format!(
        r#"{{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "subject": {{ "analyzer_version": "{BUILD_A}" }},
          "entries": [
            {{
              "identity": {{
                "canonical_gap_id": "gap:old",
                "seam_id": "old-seam"
              }},
              "path": "src/old.rs",
              "line": 10,
              "static_class": "activation_unknown",
              "review": {{ "reviewed": true, "owner": "test-platform", "reason": "known debt" }}
            }}
          ]
        }}"#
    );
    let current = format!(
        r#"{{
          "schema_version": "0.1",
          "subject": {{ "analyzer_version": "{BUILD_B}" }},
          "decisions": [
            {{
              "decision": "advisory",
              "canonical_gap_id": "gap:renamed",
              "seam_id": "new-seam",
              "static_class": "activation_unknown",
              "placement": {{ "path": "src/new.rs", "line": 11 }},
              "evidence": {{}}
            }}
          ]
        }}"#
    );
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline,
        current_gate_decision_json: current,
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    assert_eq!(baseline_update_after_entry_count(&report), 1);
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_preserved_stale_count(&report), 1);
    assert_eq!(baseline_update_ignored_new_current_count(&report), 1);
    assert!(
        rendered.contains("\"canonical_gap_id\": \"gap:old\""),
        "{rendered}"
    );
    assert!(!rendered.contains("gap:renamed"), "{rendered}");
    assert!(
        rendered.contains("stale identity discontinuity, not resolved debt"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"owner\": \"test-platform\""),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn reverted_guard_unconditional_remove_resolved_still_drops_build_crossing_debt()
-> Result<(), String> {
    let unmatched = 1usize;
    let old_removed = reverted_guard_removed_resolved_count(true, unmatched);
    assert_eq!(
        old_removed, unmatched,
        "pre-repair None arm drops every unmatched row under --remove-resolved"
    );
    assert_eq!(reverted_guard_removed_resolved_count(false, unmatched), 0);

    let report = update_unmatched(Some(BUILD_A), Some(BUILD_B), true)?;
    assert_eq!(
        baseline_update_after_entry_count(&report),
        1,
        "production must keep the entry the reverted guard would drop"
    );
    assert_eq!(baseline_update_removed_resolved_count(&report), 0);
    assert_eq!(baseline_update_preserved_stale_count(&report), 1);
    assert_ne!(
        old_removed,
        baseline_update_removed_resolved_count(&report),
        "if production restores the pre-#7941 None arm, removed_resolved becomes {old_removed} and this control fails"
    );
    Ok(())
}

#[test]
fn baseline_update_joins_the_same_gaps_as_the_gate() -> Result<(), String> {
    let entry = |canonical: &str, seam: Option<&str>| {
        json!({
            "identity": {"canonical_gap_id": canonical, "seam_id": seam},
            "review": {"owner": "team"},
        })
    };
    let baseline = json!({"schema_version": "0.1", "kind": "gate_baseline", "entries": [
        // #20364: the code at this offset changed.
        entry("gap:10", Some("seam:a")),
        // #20363: a whole-repository entry, named as `ripr check` names it.
        entry("gap:rust:src/lib.rs:f:x", None),
        // Two entries for two gaps that share an id and moved.
        entry("gap:twin", Some("old:a")),
        entry("gap:twin", Some("old:b")),
    ]});
    let decision = |canonical: &str, seam: &str| json!({"decision": "advisory", "canonical_gap_id": canonical, "seam_id": seam});
    let mut checked = decision("gap:hash", "seam:f");
    checked["check_gap_id"] = json!("gap:rust:src/lib.rs:f:x");
    let current = json!({"schema_version": "0.1", "decisions": [
        decision("gap:500", "seam:a"),
        checked,
        decision("gap:twin", "new:a"),
        decision("gap:twin", "new:b"),
    ]});
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.to_string(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let rendered = render_baseline_update_json(&report)?;
    // Nothing is dropped, only the edited gap is stale, and only its
    // replacement is new.
    assert_eq!(baseline_update_after_entry_count(&report), 4, "{rendered}");
    assert_eq!(
        baseline_update_preserved_stale_count(&report),
        1,
        "{rendered}"
    );
    assert_eq!(
        baseline_update_ignored_new_current_count(&report),
        1,
        "{rendered}"
    );
    assert!(rendered.contains("gap:10 -> gap:500"), "{rendered}");
    Ok(())
}
