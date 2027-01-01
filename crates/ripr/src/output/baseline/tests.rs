#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    baseline_create_report_from_check_json, baseline_create_report_from_gate_decision_json,
    render_baseline_create_json,
};
use serde_json::{Value, json};

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn finding(class: &str, canonical: Option<&str>, file: &str, line: u64) -> Value {
    json!({
        "id": format!("probe:{file}:{line}"),
        "canonical_gap_id": canonical,
        "classification": class,
        "severity": "warning",
        "probe": {"file": file, "line": line},
        "missing_discriminators": [{"value": "n == 10"}],
    })
}

fn check_artifact(
    kind: &str,
    complete: bool,
    base_tree: Option<&str>,
    findings: Vec<Value>,
) -> String {
    check_artifact_with_limitations(kind, complete, base_tree, findings, json!([])).to_string()
}

fn check_artifact_with_limitations(
    kind: &str,
    complete: bool,
    base_tree: Option<&str>,
    findings: Vec<Value>,
    limitations: Value,
) -> String {
    json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "root": ".",
        "analysis_outcome": {
            "analysis_complete": complete,
            "outcome": {
                "kind": kind,
                "identity": {"git_candidate_subject": {"base_tree": base_tree}},
                "limitations": limitations,
            },
        },
        "findings": findings,
    })
    .to_string()
}

fn requested_scope_note(detail: &str) -> Value {
    json!([{
        "kind": "requested_scope_excluded",
        "producer_stage": "diff_load",
        "bounded_detail": detail,
        "recovery": {"kind": "retry", "detail": "widen scope"},
    }])
}

fn requested_scope_note_without_detail() -> Value {
    json!([{
        "kind": "requested_scope_excluded",
        "producer_stage": "diff_load",
        "recovery": {"kind": "retry", "detail": "widen scope"},
    }])
}

fn configured_scope_exclusion_note(detail: &str) -> Value {
    json!([{
        "kind": "requested_scope_excluded",
        "producer_stage": "language_adapter",
        "bounded_detail": detail,
        "recovery": {"kind": "retry", "detail": "narrow pattern"},
    }])
}

fn from_check(text: &str) -> Result<super::BaselineCreateReport, String> {
    baseline_create_report_from_check_json("check.json", "unix_ms:1", text)
}

#[test]
fn whole_repo_check_baselines_only_gap_classes_with_canonical_identity() -> Result<(), String> {
    let text = check_artifact(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![
            finding(
                "weakly_exposed",
                Some("gap:rust:src/a.rs:a:p:x"),
                "./src/a.rs",
                3,
            ),
            finding(
                "reachable_unrevealed",
                Some("gap:rust:src/b.rs:b:p:y"),
                "src/b.rs",
                9,
            ),
            finding(
                "no_static_path",
                Some("gap:rust:src/c.rs:c:p:z"),
                "src/c.rs",
                1,
            ),
            finding("exposed", Some("gap:rust:src/d.rs:d:p:w"), "src/d.rs", 2),
            finding(
                "static_unknown",
                Some("gap:rust:src/e.rs:e:p:v"),
                "src/e.rs",
                2,
            ),
            finding("weakly_exposed", None, "src/f.rs", 4),
        ],
    );
    let report = from_check(&text)?;
    let rendered: Value = serde_json::from_str(&render_baseline_create_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(rendered["kind"], "gate_baseline");
    assert_eq!(rendered["mode"], "whole_repo_check");
    assert_eq!(rendered["reviewed"], false);
    assert_eq!(rendered["summary"]["entries"], 3);
    // exposed + static_unknown are counted, the canonical-less gap is a
    // refused fallback-only identity; none is written.
    assert_eq!(rendered["summary"]["skipped"]["other"], 2);
    assert_eq!(rendered["summary"]["skipped"]["fallback_only"], 1);
    let ids: Vec<&str> = rendered["entries"]
        .as_array()
        .ok_or("entries")?
        .iter()
        .filter_map(|entry| entry.pointer("/identity/canonical_gap_id")?.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "gap:rust:src/a.rs:a:p:x",
            "gap:rust:src/b.rs:b:p:y",
            "gap:rust:src/c.rs:c:p:z"
        ]
    );
    // The path is normalized like the gate-decision route's fallback.
    assert_eq!(rendered["entries"][0]["path"], "src/a.rs");
    assert_eq!(
        rendered["entries"][0]["evidence"]["missing_discriminator"],
        "n == 10"
    );
    assert!(
        rendered["warnings"][0]
            .as_str()
            .is_some_and(|text| text.contains("whole-repository `ripr check` artifact"))
    );
    assert!(
        rendered["warnings"][1]
            .as_str()
            .is_some_and(|text| text.starts_with("source check artifact carries no"))
    );
    Ok(())
}

/// #14083 B1: `json-terse` omits the finding-level `canonical_gap_id` and
/// `missing_discriminators` aliases; the baseline built from that
/// document is the one built from the full document.
#[test]
fn whole_repo_check_reads_a_terse_document_like_the_full_one() -> Result<(), String> {
    let mut gap = finding(
        "weakly_exposed",
        Some("gap:rust:src/a.rs:a:p:x"),
        "src/a.rs",
        3,
    );
    gap["canonical_gap"] = json!({"id": "gap:rust:src/a.rs:a:p:x", "owner": "a"});
    gap["activation"] = json!({"missing_discriminators": [{"value": "n == 10"}]});
    let full = check_artifact("complete_with_findings", true, Some(EMPTY_TREE), vec![gap]);
    let terse = crate::output::json::render_terse(&full)?;
    let terse_value: Value = serde_json::from_str(&terse).map_err(|err| err.to_string())?;
    // The fixture really is the terse shape: both aliases are gone.
    assert_eq!(terse_value["rendering"], "terse");
    assert!(terse_value["findings"][0].get("canonical_gap_id").is_none());
    assert!(
        terse_value["findings"][0]
            .get("missing_discriminators")
            .is_none()
    );
    let from_full = render_baseline_create_json(&from_check(&full)?)?;
    let from_terse = render_baseline_create_json(&from_check(&terse)?)?;
    assert_eq!(from_terse, from_full);
    let rendered: Value = serde_json::from_str(&from_terse).map_err(|err| err.to_string())?;
    assert_eq!(rendered["summary"]["entries"], 1);
    assert_eq!(rendered["summary"]["skipped"]["fallback_only"], 0);
    assert_eq!(
        rendered["entries"][0]["identity"]["canonical_gap_id"],
        "gap:rust:src/a.rs:a:p:x"
    );
    assert_eq!(
        rendered["entries"][0]["evidence"]["missing_discriminator"],
        "n == 10"
    );
    Ok(())
}

#[test]
fn whole_repo_check_entry_joins_on_the_same_identity_as_a_gate_decision() -> Result<(), String> {
    let canonical = "gap:rust:src/a.rs:a:p:x";
    let from_gate = baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:1",
        &json!({
            "schema_version": "0.1",
            "mode": "visible-only",
            "decisions": [{
                "decision": "advisory",
                "canonical_gap_id": canonical,
                "static_class": "weakly_exposed",
                "placement": {"path": "src/a.rs", "line": 3},
            }],
        })
        .to_string(),
    )?;
    let text = check_artifact(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![finding("weakly_exposed", Some(canonical), "src/a.rs", 3)],
    );
    let from_check = from_check(&text)?;
    let identity = |report: &super::BaselineCreateReport| -> Result<Value, String> {
        let value: Value = serde_json::from_str(&render_baseline_create_json(report)?)
            .map_err(|err| err.to_string())?;
        Ok(value["entries"][0]["identity"].clone())
    };
    assert_eq!(identity(&from_check)?, identity(&from_gate)?);
    Ok(())
}

#[test]
fn whole_repo_check_refuses_scoped_incomplete_or_foreign_artifacts() {
    let gap = vec![finding("weakly_exposed", Some("gap:a"), "src/a.rs", 1)];
    let diff_scoped = check_artifact(
        "complete_with_findings",
        true,
        Some("1f0f141e3f5501c293980d256a55df8bbda6b24c"),
        gap.clone(),
    );
    let no_subject = check_artifact("complete_with_findings", true, None, gap.clone());
    let partial = check_artifact(
        "partial_with_limitations",
        false,
        Some(EMPTY_TREE),
        gap.clone(),
    );
    let flag_false = check_artifact("complete_with_findings", false, Some(EMPTY_TREE), gap);
    for (name, text, needle) in [
        ("diff-scoped", diff_scoped, "not a whole-repository run"),
        ("no subject", no_subject, "not a whole-repository run"),
        ("partial", partial, "not a complete whole-repository run"),
        (
            "flag false",
            flag_false,
            "not a complete whole-repository run",
        ),
        (
            "gate decision",
            r#"{"schema_version":"0.1","decisions":[]}"#.to_string(),
            "not a `ripr check` JSON artifact",
        ),
        (
            "no outcome",
            r#"{"schema_version":"0.2","tool":"ripr","findings":[]}"#.to_string(),
            "completeness is not established",
        ),
        ("not json", "nope".to_string(), "parse check JSON failed"),
    ] {
        let error = from_check(&text).err().unwrap_or_default();
        assert!(error.contains(needle), "{name}: {error}");
        if name != "not json" {
            assert!(
                error.contains("`ripr check --candidate-tree HEAD --format json > check.json`"),
                "{name}: {error}"
            );
            // #20658: nothing in the hint is shell syntax that cmd.exe or
            // PowerShell reads differently from POSIX sh.
            for shell_syntax in ["$(", "^", "{"] {
                assert!(!error.contains(shell_syntax), "{name}: {error}");
            }
        }
    }
}

/// #20368: the refusal quotes each limitation's own recovery, because the
/// producer command alone repeats the same partial run.
#[test]
fn whole_repo_check_names_what_limited_a_partial_run() -> Result<(), String> {
    let mut document: Value = serde_json::from_str(&check_artifact(
        "partial_with_limitations",
        false,
        Some(EMPTY_TREE),
        Vec::new(),
    ))
    .map_err(|err| err.to_string())?;
    let limitation = |kind: &str, path: Value, detail: &str| {
        json!({
            "kind": kind,
            "producer_stage": "diff_loading",
            "path": path,
            "recovery": { "kind": "narrow_input", "detail": detail },
        })
    };
    document["analysis_outcome"]["outcome"]["limitations"] = json!([
        limitation(
            "language_scope_unsupported",
            json!("docs/conf.py"),
            "list the file"
        ),
        limitation("diff_scope_oversized", Value::Null, "raise the budget"),
    ]);
    let error = from_check(&document.to_string()).err().unwrap_or_default();
    for needle in [
        "run `ripr check --candidate-tree",
        "; before that rerun, fix what limited this one: `language_scope_unsupported` in \
         docs/conf.py: list the file; `diff_scope_oversized`: raise the budget",
        "partial_with_limitations",
    ] {
        assert!(error.contains(needle), "{error}");
    }

    let many = (0..7)
        .map(|index| {
            limitation(
                "unevaluated_condition",
                json!(format!("test/{index}.ts")),
                "verify it",
            )
        })
        .collect::<Vec<_>>();
    document["analysis_outcome"]["outcome"]["limitations"] = Value::Array(many);
    let error = from_check(&document.to_string()).err().unwrap_or_default();
    assert!(error.contains("test/4.ts"), "{error}");
    assert!(!error.contains("test/5.ts"), "{error}");
    assert!(
        error.contains("2 more in analysis_outcome.outcome.limitations"),
        "{error}"
    );

    document["analysis_outcome"]["outcome"]["limitations"] = json!([]);
    let error = from_check(&document.to_string()).err().unwrap_or_default();
    assert!(!error.contains("what limited this one"), "{error}");
    Ok(())
}

#[test]
fn whole_repo_check_refuses_a_scoped_run_that_omits_source_files() -> Result<(), String> {
    let gap = vec![finding("weakly_exposed", Some("gap:a"), "src/ship.rs", 1)];
    let scoped = check_artifact_with_limitations(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        gap,
        requested_scope_note(
            "3 changed file(s) were outside the requested scope (--path src/ship.rs): .gitignore, Cargo.toml, src/lib.rs",
        ),
    );
    let error = from_check(&scoped).err().unwrap_or_default();
    for needle in [
        "requested_scope_excluded",
        "src/lib.rs",
        "cover only part of the repository",
        "`ripr check --candidate-tree HEAD --format json > check.json`",
    ] {
        assert!(error.contains(needle), "{error}");
    }

    let non_source_only = check_artifact_with_limitations(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![finding("weakly_exposed", Some("gap:a"), "src/ship.rs", 1)],
        requested_scope_note(
            "2 changed file(s) were outside the requested scope (--path src/ship.rs): .gitignore, Cargo.toml",
        ),
    );
    assert!(
        from_check(&non_source_only).is_ok_and(|report| super::baseline_entry_count(&report) == 1)
    );

    let missing_detail = check_artifact_with_limitations(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![finding("weakly_exposed", Some("gap:a"), "src/ship.rs", 1)],
        requested_scope_note_without_detail(),
    );
    let error = from_check(&missing_detail).err().unwrap_or_default();
    assert!(
        error.contains("without a bounded_detail path list"),
        "{error}"
    );

    let truncated_hides_source = check_artifact_with_limitations(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![finding("weakly_exposed", Some("gap:b"), "src/only.rs", 1)],
        requested_scope_note(
            "4 changed file(s) were outside the requested scope (--path src/only.rs): .gitignore, Cargo.toml, README.md and 1 more",
        ),
    );
    let error = from_check(&truncated_hides_source)
        .err()
        .unwrap_or_default();
    assert!(
        error.contains("bounded sample") && error.contains("and N more"),
        "{error}"
    );

    let policy_excludes_generated = check_artifact_with_limitations(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        vec![finding(
            "weakly_exposed",
            Some("gap:c"),
            "src/handwritten.rs",
            1,
        )],
        configured_scope_exclusion_note(
            "1 changed file(s) were outside the configured `generated_file_patterns` scope: src/generated_values.rs",
        ),
    );
    assert!(
        from_check(&policy_excludes_generated)
            .is_ok_and(|report| super::baseline_entry_count(&report) == 1)
    );
    Ok(())
}

#[test]
fn whole_repo_check_refuses_bounded_and_partial_scope_documents() -> Result<(), String> {
    let gap = vec![finding("weakly_exposed", Some("gap:a"), "src/a.rs", 1)];
    let base: Value = serde_json::from_str(&check_artifact(
        "complete_with_findings",
        true,
        Some(EMPTY_TREE),
        gap,
    ))
    .map_err(|err| err.to_string())?;
    let mut document_incomplete = base.clone();
    document_incomplete["analysis_outcome"]["document_complete"] = json!(false);
    document_incomplete["analysis_outcome"]["findings_rendered"] = json!(1);
    document_incomplete["analysis_outcome"]["findings_total"] = json!(900);
    let mut limited_run = base.clone();
    limited_run["run_limitations"] = json!([
        {"run_status": crate::output::json::FINDINGS_BOUND_RUN_STATUS}
    ]);
    for (name, doc) in [
        ("document_complete:false", document_incomplete),
        ("run_limitations", limited_run),
    ] {
        let error = from_check(&doc.to_string()).err().unwrap_or_default();
        assert!(error.contains("findings-budget-bounded"), "{name}: {error}");
        assert!(
            error.contains("RIPR_CHECK_FINDINGS_BYTES=0"),
            "{name}: {error}"
        );
    }
    let mut partial_scope = base.clone();
    partial_scope["analysis_scope"] = json!({"run_status": "limited_partial_scope"});
    let error = from_check(&partial_scope.to_string())
        .err()
        .unwrap_or_default();
    assert!(error.contains("partial-scope run"), "{error}");
    let mut partial_language = base.clone();
    partial_language["language_runs"] = json!([{"language": "rust", "status": "partial"}]);
    let error = from_check(&partial_language.to_string())
        .err()
        .unwrap_or_default();
    assert!(error.contains("partial-scope run"), "{error}");
    // The same artifact without the bound is accepted.
    assert!(
        from_check(&base.to_string()).is_ok_and(|report| super::baseline_entry_count(&report) == 1)
    );
    Ok(())
}

#[test]
fn whole_repo_check_without_findings_writes_an_empty_baseline() -> Result<(), String> {
    let text = check_artifact("complete_no_findings", true, Some(EMPTY_TREE), vec![]);
    let report = from_check(&text)?;
    assert_eq!(super::baseline_entry_count(&report), 0);
    // The sha256 empty tree is also a whole-repository base.
    let sha256 = check_artifact(
        "complete_no_findings",
        true,
        Some("6ef19b41225c5369f1c104d45d8d85efa9d058d53bc6434cd0f5d23e5dc71d12"),
        vec![],
    );
    assert_eq!(super::baseline_entry_count(&from_check(&sha256)?), 0);
    Ok(())
}

#[test]
fn fallback_identity_is_a_host_independent_stored_string() {
    let id = |p| super::fallback_identity(Some(p), Some(7), Some("weakly_gripped"));
    let want = Some("src/a/B.rs:7:weakly_gripped".to_string());
    assert_eq!(id("src/a/B.rs"), want);
    // Linux discriminator: the host-dependent shared key leaves `\\` alone there.
    assert_eq!(id("src\\a\\B.rs"), want);
    assert_eq!(id("./src/a/B.rs"), want);
    // Guards Windows/macOS, where the shared key would fold case.
    // No case folding: stored identity stays case-exact on every host.
    assert_ne!(id("src/a/b.rs"), want);
    assert_eq!(
        super::fallback_identity(Some("a.rs"), None, Some("x")),
        None
    );
}

#[test]
fn baseline_create_includes_visible_gate_decisions_and_skips_hidden_ones() -> Result<(), String> {
    let json = r#"{
          "schema_version": "0.1",
          "mode": "acknowledgeable",
          "decisions": [
            {
              "decision": "suppressed",
              "id": "ripr-gate-hidden",
              "seam_id": "hidden",
              "source_id": "hidden-source",
              "static_class": "weakly_gripped",
              "severity": "off",
              "placement": {"path": "src/lib.rs", "line": 1},
              "evidence": {"configured_off": true, "suppressed": true}
            },
            {
              "decision": "acknowledged",
              "id": "ripr-gate-bbb",
              "seam_id": "bbb",
              "source_id": "ripr-review-bbb",
              "static_class": "weakly_gripped",
              "severity": "warning",
              "source": "pr_guidance",
              "gate_reason": "policy-eligible gap acknowledged by ripr-waive",
              "placement": {"path": "src/b.rs", "line": 20},
              "evidence": {
                "missing_discriminator": "b == 2",
                "assertion_shape": "assert_eq!(b(), 2)",
                "recommended_test": "tests/b.rs::boundary"
              }
            },
            {
              "decision": "advisory",
              "id": "ripr-gate-aaa",
              "seam_id": "aaa",
              "source_id": "ripr-review-aaa",
              "static_class": "weakly_gripped",
              "severity": "warning",
              "source": "pr_guidance",
              "gate_reason": "visible-only mode records evidence without blocking",
              "placement": {"path": "src/a.rs", "line": 10},
              "evidence": {
                "missing_discriminator": "a == 1",
                "assertion_shape": "assert_eq!(a(), 1)",
                "recommended_test": "tests/a.rs::boundary"
              }
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json(
        "target/ripr/reports/gate-decision.json",
        "unix_ms:1",
        json,
    )?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"kind\": \"gate_baseline\""));
    assert!(rendered.contains("\"created_at\": \"unix_ms:1\""));
    assert!(rendered.contains("\"entries\": 2"));
    assert!(rendered.contains("\"suppressed\": 1"));
    assert!(rendered.contains("\"review_after\": null"));
    assert!(rendered.contains("\"source\": \"target/ripr/reports/gate-decision.json\""));
    assert!(rendered.contains("\"seam_id\": \"aaa\""));
    assert!(rendered.contains("\"seam_id\": \"bbb\""));
    assert!(rendered.find("\"aaa\"") < rendered.find("\"bbb\""));
    assert!(!rendered.contains("hidden-source"));
    Ok(())
}

#[test]
fn baseline_create_uses_canonical_gap_identity_when_supplied() -> Result<(), String> {
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "decisions": [
            {
              "decision": "advisory",
              "id": "ripr-gate-old",
              "seam_id": "old",
              "source_id": "ripr-review-old",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/old.rs", "line": 7},
              "evidence_record": {
                "canonical_gap_id": "pricing::discount::threshold_equality"
              },
              "evidence": {"missing_discriminator": "amount == threshold"}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:1", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"canonical_gap_id\": \"pricing::discount::threshold_equality\""));
    Ok(())
}

#[test]
fn baseline_create_refuses_fallback_only_identity_as_primary_authority() -> Result<(), String> {
    // Issue #1964: no new baseline entry is written with fallback identity
    // as primary authority. The refusal is counted and loud, never silent.
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "root": ".",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/pricing.rs", "line": 88},
              "evidence": {}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:2", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"entries\": 0"));
    assert!(rendered.contains("\"fallback_only\": 1"));
    assert!(rendered.contains(
        "refused 1 baseline entry from fallback path/line/static_class identity `src/pricing.rs:88:weakly_gripped` alone"
    ));
    assert!(!rendered.contains("\"fallback\": \"src/pricing.rs:88:weakly_gripped\""));
    Ok(())
}

#[test]
fn baseline_create_preserves_root_identity_on_report_and_entries() -> Result<(), String> {
    // Issue #1964: repository/root identity travels with the new baseline
    // so each entry stays interpretable and cross-root fallback joins can
    // be refused downstream.
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "root": "/repo/acme",
          "decisions": [
            {
              "decision": "advisory",
              "id": "ripr-gate-rooted",
              "seam_id": "rooted",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/rooted.rs", "line": 3},
              "evidence": {}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:5", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"entries\": 1"));
    assert!(rendered.contains("\"root\": \"/repo/acme\""));
    assert!(rendered.contains("\"fallback\": \"src/rooted.rs:3:weakly_gripped\""));
    Ok(())
}

#[test]
fn baseline_create_reports_malformed_entries_without_stopping() -> Result<(), String> {
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "decisions": [
            {
              "decision": "advisory",
              "evidence": {}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:3", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"entries\": 0"));
    assert!(rendered.contains("\"malformed\": 1"));
    assert!(rendered.contains("skipped gate decision without a stable identity or fallback"));
    Ok(())
}

#[test]
fn baseline_create_persists_producing_analyzer_version_from_subject() -> Result<(), String> {
    // Issue #7421: the gate decision's `subject.analyzer_version`
    // (issue #5474) must travel into the baseline so later diffs can
    // disclose analyzer-version identity discontinuity.
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "root": ".",
          "subject": {
            "analyzer_version": "0.11.0+a079b4d61983f4f199cd1895af581a3495847093"
          },
          "decisions": [
            {
              "decision": "advisory",
              "id": "ripr-gate-versioned",
              "seam_id": "versioned",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/versioned.rs", "line": 4},
              "evidence": {}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:6", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(
        rendered
            .contains("\"analyzer_version\": \"0.11.0+a079b4d61983f4f199cd1895af581a3495847093\"")
    );
    assert!(!rendered.contains("no subject.analyzer_version"));
    Ok(())
}

#[test]
fn baseline_create_discloses_missing_producing_analyzer_version() -> Result<(), String> {
    // Issue #7421: a pre-#5474 gate decision carries no subject block;
    // the baseline records the absence as null and warns loudly, so the
    // missing producing-build identity is a creation-time disclosure, not
    // a silent diff-time blind spot.
    let json = r#"{
          "schema_version": "0.1",
          "mode": "visible-only",
          "decisions": [
            {
              "decision": "advisory",
              "id": "ripr-gate-unversioned",
              "seam_id": "unversioned",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/unversioned.rs", "line": 9},
              "evidence": {}
            }
          ]
        }"#;

    let report = baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:7", json)?;
    let rendered = render_baseline_create_json(&report)?;
    assert!(rendered.contains("\"analyzer_version\": null"));
    assert!(rendered.contains(
        "source gate-decision report carries no subject.analyzer_version; the baseline records no producing-build identity, so later diffs cannot disclose analyzer-version identity discontinuity"
    ));
    Ok(())
}

#[test]
fn baseline_create_rejects_unsupported_schema_version() {
    let err = baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:4",
        r#"{"schema_version":"9.9","decisions":[]}"#,
    );
    assert_eq!(
        err,
        Err("unsupported gate-decision schema_version `9.9`; expected `0.1`; regenerate the input with the command that wrote it, then rerun".to_string())
    );
}

#[test]
fn baseline_create_refuses_a_config_error_gate_decision() -> Result<(), String> {
    // #17767: `gate check --mode calibrated-gate` without `--baseline` writes
    // a config_error decision with no decisions; it must not become an empty
    // baseline.
    let config_error = r#"{"schema_version":"0.1","mode":"calibrated-gate","status":"config_error","decisions":[]}"#;
    let message = match baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:8",
        config_error,
    ) {
        Ok(_) => return Err("a config_error decision must be refused".to_string()),
        Err(message) => message,
    };
    assert!(message.starts_with(
        "refusing to baseline gate.json: its gate decision has status `config_error`"
    ));
    assert!(message.contains("rerun `ripr gate evaluate`"));

    // A completed run with no decisions still writes an empty baseline.
    let advisory =
        r#"{"schema_version":"0.1","mode":"visible-only","status":"advisory","decisions":[]}"#;
    let report =
        baseline_create_report_from_gate_decision_json("gate.json", "unix_ms:9", advisory)?;
    assert_eq!(super::baseline_entry_count(&report), 0);
    Ok(())
}
