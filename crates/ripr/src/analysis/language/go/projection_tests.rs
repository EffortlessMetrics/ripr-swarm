#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]

//! What a hand-written packet becomes. These need no Go toolchain.

use super::findings::Undecided;
use super::{absent_files, assemble, project_packet, toolchain};
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::LanguageDiffResult;
use crate::analysis_outcome::AnalysisLimitationKind;
use crate::domain::{
    ConfidenceCap, ExposureClass, Finding, OracleKind, OracleStrength, RelatedTestMiss,
    RelationConfidence, RelationReason,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn test_row(check: &str, direct: bool) -> Value {
    json!({
        "test": "TestFree", "file": "m_test.go", "line": 5, "package_dir": ".",
        "reaches": true, "differs": true, "observes": !check.is_empty(),
        "direct": direct, "check": check,
    })
}

fn change(line: usize, verdict: &str, reason: &str, tests: &[Value]) -> Value {
    json!({
        "file": "m.go", "line": line, "column": 9, "package": "example.com/m",
        "owner": format!("Free{line}"), "owner_kind": "function", "exported": true,
        "kind": "condition", "new": "total >= 100", "old": "total > 100",
        "verdict": verdict, "reason": reason, "tests": tests,
    })
}

fn observed(line: usize) -> Value {
    change(line, "observed", "", &[test_row("exact_value", true)])
}

/// Projects one packet of the module in `dir`, for a diff that changes `m.go`.
fn project(dir: &str, limits: &Value, changes: &[Value]) -> Result<LanguageDiffResult, String> {
    let text = json!({
        "schema": "ripr-go-facts-v1", "limits": limits, "changes": changes,
    });
    project_packet(dir, "m.go", text.to_string().as_bytes())
}

fn remainder(findings: &[Finding]) -> Option<&Finding> {
    findings
        .iter()
        .find(|finding| finding.id.starts_with("probe:go:remainder:"))
}

#[test]
fn a_changed_line_nothing_covers_is_named_in_the_remainder() -> Result<(), String> {
    let limits = json!([
        {"file": "m.go", "line": 9, "kind": "go_change_not_evaluated"},
        {"file": "m.go", "line": 12, "kind": "go_change_not_evaluated"},
    ]);
    let open = project("", &limits, &[observed(4)])?;
    let rest = remainder(&open.findings).ok_or("the undecided lines have no finding")?;
    assert_eq!(rest.class, ExposureClass::StaticUnknown);
    assert_eq!(rest.probe.location.line, 9);
    assert_eq!(
        rest.missing,
        ["ripr could not decide 2 changed places in this diff"]
    );
    assert!(
        rest.evidence
            .iter()
            .any(|line| line.ends_with(": m.go:9, m.go:12")),
        "{:?}",
        rest.evidence
    );

    let closed = project("", &json!([]), &[observed(4)])?;
    assert!(remainder(&closed.findings).is_none());
    assert!(closed.limitations.is_empty(), "{:?}", closed.limitations);
    Ok(())
}

#[test]
fn work_that_was_not_done_makes_the_run_partial() -> Result<(), String> {
    use AnalysisLimitationKind::{LanguageScopeUnsupported, ProducerTimeout};
    for (kind, line, expected, skipped) in [
        ("go_cgo_boundary", 0, LanguageScopeUnsupported, 1),
        ("go_excluded_by_context", 0, LanguageScopeUnsupported, 1),
        ("go_generated_source", 0, LanguageScopeUnsupported, 1),
        ("go_change_not_evaluated", 7, LanguageScopeUnsupported, 0),
        ("budget", 0, ProducerTimeout, 1),
    ] {
        let limits = json!([{"file": "m.go", "line": line, "kind": kind}]);
        let result = project("", &limits, &[])?;
        let [limitation] = result.limitations.as_slice() else {
            return Err(format!("{kind}: {:?}", result.limitations));
        };
        assert_eq!(limitation.kind, expected, "{kind}");
        assert_eq!(limitation.path.as_deref(), Some("m.go"), "{kind}");
        assert_eq!(result.skipped_files, skipped, "{kind}");
    }
    for (reason, partial) in [
        ("budget", true),
        ("too_large_to_follow", true),
        ("change_not_evaluated", true),
        ("tests_left_out_of_build", true),
        ("tests_in_another_module", true),
        ("fuzz_corpus_not_read", true),
        ("unsupported_feature", true),
        ("go_dependency_missing", true),
        ("test_may_not_run", false),
        ("test_fails_now", false),
        ("input_value_unknown", false),
        ("called_from_code_not_read", false),
        ("may_be_equivalent", false),
        ("tests_share_state", false),
    ] {
        let result = project("", &json!([]), &[change(4, "unknown", reason, &[])])?;
        assert_eq!(!result.limitations.is_empty(), partial, "{reason}");
        assert_eq!(result.skipped_files, 0, "{reason}");
        assert!(remainder(&result.findings).is_some(), "{reason}");
    }
    Ok(())
}

#[test]
fn a_file_without_a_module_is_skipped_scope() -> Result<(), String> {
    let place = Undecided {
        file: PathBuf::from("m.go"),
        line: 0,
        kind: "go_module_not_found".to_string(),
    };
    let changed = BTreeSet::from([PathBuf::from("m.go")]);
    let result = assemble(Vec::new(), vec![place], &[], &changed)?;
    assert_eq!(result.skipped_files, 1);
    assert_eq!(result.limitations.len(), 1);
    assert_eq!(
        remainder(&result.findings).map(|finding| finding.missing.clone()),
        Some(vec![
            "ripr could not decide 1 changed file in this diff".to_string()
        ])
    );
    Ok(())
}

/// A file the diff does not change can carry a limit too. It is disclosed,
/// and is not counted among the undecided changes.
#[test]
fn a_limit_on_an_unchanged_file_is_not_an_undecided_change() -> Result<(), String> {
    let limits = json!([{"file": "near.go", "line": 0, "kind": "go_package_does_not_parse"}]);
    let result = project("", &limits, &[observed(4)])?;
    assert!(remainder(&result.findings).is_none());
    assert_eq!(result.skipped_files, 0);
    assert_eq!(result.limitations.len(), 1);
    Ok(())
}

#[test]
fn withheld_gaps_are_counted_in_the_summary_beside_undecided_places() -> Result<(), String> {
    let gap = |line| change(line, "no_test_reaches", "", &[]);
    let open = change(9, "unknown", "input_value_unknown", &[]);
    let result = project("", &json!([]), &[gap(1), gap(2), gap(3), gap(4), open])?;
    let rest = remainder(&result.findings).ok_or("no remainder")?;
    assert_eq!(
        rest.missing,
        [
            "ripr could not decide 1 changed place in this diff; 2 more possible gaps, not listed as findings"
        ]
    );
    // Two gaps lead, so nothing is left to count.
    let result = project("", &json!([]), &[gap(1), gap(2)])?;
    assert!(remainder(&result.findings).is_none());
    Ok(())
}

#[test]
fn the_related_test_says_how_it_calls_and_what_it_checks() -> Result<(), String> {
    use OracleStrength::{Strong, Unknown, Weak};
    for (check, direct, kind, strength) in [
        ("exact_value", true, OracleKind::ExactValue, Strong),
        (
            "error_identity",
            true,
            OracleKind::ExactErrorVariant,
            Strong,
        ),
        ("error_exists", false, OracleKind::BroadError, Weak),
        ("relation", false, OracleKind::RelationalCheck, Weak),
        ("unknown", false, OracleKind::Unknown, Unknown),
        ("a_later_kind", false, OracleKind::Unknown, Unknown),
    ] {
        let changed = change(4, "observed", "", &[test_row(check, direct)]);
        let result = project("", &json!([]), &[changed])?;
        let [finding] = result.findings.as_slice() else {
            return Err(format!("{check}: {} findings", result.findings.len()));
        };
        assert_eq!(finding.class, ExposureClass::Exposed, "{check}");
        let [test] = finding.related_tests.as_slice() else {
            return Err(format!("{check}: no single related test"));
        };
        assert_eq!(test.oracle_kind, kind, "{check}");
        assert_eq!(test.oracle_strength, strength, "{check}");
        let relation = if direct {
            RelationReason::DirectOwnerCall
        } else {
            RelationReason::HelperOwnerCall
        };
        assert_eq!(test.relation_reason, Some(relation), "{check}");
        let capped = finding.confidence_basis == [ConfidenceCap::OracleBelowStrong];
        // An unnamed check is not known to be a weak one.
        assert_eq!(capped, strength == Weak, "{check}");
        assert!(test.oracle.is_some(), "{check}");
        assert!(finding.headline_related_test().is_some(), "{check}");
    }
    Ok(())
}

/// "Noticed" needs a test that notices it, whatever the packet concludes.
#[test]
fn a_noticed_change_without_its_test_stays_undecided() -> Result<(), String> {
    for tests in [vec![], vec![test_row("", true)]] {
        let result = project("", &json!([]), &[change(4, "observed", "", &tests)])?;
        let [finding] = result.findings.as_slice() else {
            return Err(format!("{} findings", result.findings.len()));
        };
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.probe.location.line, 4);
    }
    Ok(())
}

#[test]
fn a_test_that_checks_something_else_differs_from_one_that_checks_nothing() -> Result<(), String> {
    for (asserts, miss) in [
        (true, RelatedTestMiss::AssertionNotObserving),
        (false, RelatedTestMiss::NoAssertion),
    ] {
        let mut row = test_row("", true);
        row["asserts"] = json!(asserts);
        let result = project("", &json!([]), &[change(4, "not_observed", "", &[row])])?;
        let test = result
            .findings
            .first()
            .and_then(|finding| finding.related_tests.first())
            .ok_or("no related test")?;
        assert_eq!(test.miss, Some(miss));
        assert_eq!(test.oracle.is_some(), asserts);
    }
    Ok(())
}

/// Only running out of time asks for a smaller diff.
#[test]
fn a_limit_says_whether_time_or_the_code_stopped_ripr() -> Result<(), String> {
    use AnalysisLimitationKind::{LanguageScopeUnsupported, ProducerTimeout};
    for (reason, kind) in [
        ("budget", ProducerTimeout),
        ("too_large_to_follow", LanguageScopeUnsupported),
    ] {
        let result = project("", &json!([]), &[change(4, "unknown", reason, &[])])?;
        let kinds: Vec<_> = result
            .limitations
            .iter()
            .map(|limitation| limitation.kind)
            .collect();
        assert_eq!(kinds, [kind], "{reason}");
    }
    Ok(())
}

#[test]
fn a_nearby_file_names_its_own_reason() -> Result<(), String> {
    let limits = json!([
        {"file": "a_test.go", "line": 3, "kind": "go_package_does_not_type_check"},
        {"file": "b_test.go", "line": 2, "kind": "go_dependency_missing"},
    ]);
    let result = project("", &limits, &[observed(4)])?;
    let details: Vec<&str> = result
        .limitations
        .iter()
        .filter_map(|limitation| limitation.bounded_detail.as_deref())
        .collect();
    let [missing, broken] = details.as_slice() else {
        return Err(format!("{details:?}"));
    };
    assert!(missing.contains("module cache") && missing.ends_with("b_test.go:2"));
    assert!(broken.contains("type-check") && broken.ends_with("a_test.go:3"));
    Ok(())
}

#[test]
fn the_most_precise_check_vouches_for_the_change() -> Result<(), String> {
    let rows = [
        test_row("error_exists", true),
        test_row("exact_value", false),
    ];
    let result = project("", &json!([]), &[change(4, "observed", "", &rows)])?;
    let test = result
        .findings
        .first()
        .and_then(|finding| finding.related_tests.first())
        .ok_or("no related test")?;
    assert_eq!(test.oracle_kind, OracleKind::ExactValue);
    Ok(())
}

/// Nothing followed this test, so its call is only known from the call graph.
#[test]
fn a_test_that_was_not_followed_is_not_a_certain_relation() -> Result<(), String> {
    let mut change = change(4, "no_input_reaches", "", &[]);
    change["nearest"] = json!({
        "test": "TestFree", "file": "m_test.go", "line": 5, "package_dir": ".",
        "reaches": false, "differs": false, "observes": false,
    });
    let result = project("", &json!([]), &[change])?;
    let test = result
        .findings
        .first()
        .and_then(|finding| finding.related_tests.first())
        .ok_or("no related test")?;
    assert_eq!(test.relation_confidence, Some(RelationConfidence::Medium));
    Ok(())
}

/// A check that was followed and cannot tell is an answer, not a doubt.
#[test]
fn a_definite_unnoticed_change_carries_no_confidence_cap() -> Result<(), String> {
    let result = project(
        "",
        &json!([]),
        &[change(4, "not_observed", "", &[test_row("", true)])],
    )?;
    let finding = result.findings.first().ok_or("no finding")?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert!(finding.confidence_basis.is_empty());
    Ok(())
}

#[test]
fn a_changed_file_that_is_not_on_disk_is_named() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-go-absent-test-{}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let written = std::fs::write(root.join("here.go"), "package m\n");
    let file = |path: &str| ChangedFile {
        path: PathBuf::from(path),
        added_lines: Vec::new(),
        removed_lines: Vec::new(),
    };
    let (here, gone) = (file("here.go"), file("gone.go"));
    let absent = absent_files(&root, &[&here, &gone]);
    let _ = std::fs::remove_dir_all(&root);
    written.map_err(|error| error.to_string())?;
    assert_eq!(absent, BTreeSet::from([PathBuf::from("gone.go")]));
    Ok(())
}

#[test]
fn a_drive_path_loses_its_verbatim_prefix_and_a_share_keeps_it() {
    let plain = |text: &str| toolchain::without_verbatim_drive(Path::new(text));
    let drive = format!(r"{}:\work\m", 'C');
    assert_eq!(plain(&format!(r"\\?\{drive}")), PathBuf::from(&drive));
    assert_eq!(
        plain(r"\\?\UNC\host\share"),
        PathBuf::from(r"\\?\UNC\host\share")
    );
    assert_eq!(plain("/work/m"), PathBuf::from("/work/m"));
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Vec<&'a str> {
    finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix(prefix))
        .collect()
}

/// The gap ids let a reader of two reports tell a gap that moved into the
/// list from a new one.
#[test]
fn gaps_and_places_that_are_not_listed_keep_their_ids() -> Result<(), String> {
    use crate::analysis::language::{COUNTED_GAP_PREFIX, UNDECIDED_GAP_PREFIX};
    let gap = |line| change(line, "no_test_reaches", "", &[]);
    let open = change(9, "unknown", "input_value_unknown", &[]);
    let result = project("", &json!([]), &[gap(1), gap(2), gap(3), open])?;
    let rest = remainder(&result.findings).ok_or("no remainder")?;
    let counted = evidence_value(rest, COUNTED_GAP_PREFIX);
    let undecided = evidence_value(rest, UNDECIDED_GAP_PREFIX);
    assert!(
        matches!(counted.as_slice(), [id] if id.contains("::Free3:")),
        "{counted:?}"
    );
    assert!(
        matches!(undecided.as_slice(), [id] if id.contains("::Free9:")),
        "{undecided:?}"
    );
    // The same gap has the same id when it is listed.
    let listed = project("", &json!([]), &[gap(3)])?;
    let id = listed
        .findings
        .first()
        .and_then(|finding| finding.canonical_gap.as_ref())
        .map(|gap| gap.id.as_str());
    assert_eq!(id, counted.first().copied());
    Ok(())
}

/// An error in a changed file is named, and is not one more changed place.
#[test]
fn one_line_is_one_place_however_often_it_is_named() -> Result<(), String> {
    let limits = json!([
        {"file": "m.go", "line": 1, "kind": "go_package_does_not_type_check"},
        {"file": "m.go", "line": 9, "kind": "go_package_does_not_type_check"},
        {"file": "m.go", "line": 9, "kind": "go_change_not_evaluated"},
    ]);
    let open = |line| change(line, "unknown", "go_package_does_not_type_check", &[]);
    let result = project("", &limits, &[open(4), open(9)])?;
    let rest = remainder(&result.findings).ok_or("no remainder")?;
    assert_eq!(
        rest.missing,
        ["ripr could not decide 2 changed places in this diff"]
    );
    let details: Vec<&str> = result
        .limitations
        .iter()
        .filter_map(|limitation| limitation.bounded_detail.as_deref())
        .collect();
    assert!(
        details.iter().any(
            |detail| detail.contains("do not type-check") && detail.ends_with("m.go:1, m.go:9")
        ),
        "{details:?}"
    );
    Ok(())
}

#[test]
fn a_new_test_gets_a_name_the_package_does_not_use() -> Result<(), String> {
    for (taken, name, confidence) in [
        (json!(null), "TestFree4", "medium"),
        (json!(["TestOther"]), "TestFree4", "high"),
        (json!(["TestFree4"]), "TestFree4Change", "high"),
        (
            json!(["TestFree4", "TestFree4Change", "TestFree4Change2"]),
            "TestFree4Change3",
            "high",
        ),
    ] {
        let mut gap = change(4, "no_test_reaches", "", &[]);
        gap["nearest"] = test_row("", false);
        gap["taken_test_names"] = taken;
        let result = project("", &json!([]), &[gap])?;
        let finding = result.findings.first().ok_or("no finding")?;
        assert_eq!(evidence_value(finding, "suggested_test_name: "), [name]);
        assert_eq!(
            evidence_value(finding, "suggested_verify_command_confidence: "),
            [confidence]
        );
    }
    Ok(())
}

#[test]
fn a_value_without_a_check_is_worded_as_a_value() -> Result<(), String> {
    let mut gap = change(4, "not_observed", "", &[test_row("", true)]);
    gap["kind"] = json!("value");
    gap["new"] = json!("Read: true");
    let result = project("", &json!([]), &[gap])?;
    let finding = result.findings.first().ok_or("no finding")?;
    assert_eq!(
        finding.missing,
        [
            "TestFree gets a different value from `Read: true` than before the change, but it has no check that can fail"
        ]
    );
    Ok(())
}

#[test]
fn a_row_that_sees_no_difference_is_not_blamed() -> Result<(), String> {
    for (differs, name) in [(true, "TestFree (row 1)"), (false, "TestFree")] {
        let mut row = test_row("", true);
        row["case"] = json!("row 1");
        row["differs"] = json!(differs);
        let result = project("", &json!([]), &[change(4, "not_observed", "", &[row])])?;
        let test = result
            .findings
            .first()
            .and_then(|finding| finding.related_tests.first())
            .ok_or("no related test")?;
        assert_eq!(test.name, name);
    }
    Ok(())
}
