#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for removed-only Python probes (#7587, RIPR-SPEC-0156): a deleted
//! behavior line no added line pairs with is base-side evidence on its owner,
//! never nothing and never a candidate edit target.

use super::deleted_lines::{guard_names_only_parameters, old_guard_view};
use super::*;
use crate::analysis::diff::ChangedLine;
use crate::domain::SourceCurrentness;
use std::collections::BTreeSet;

const CART_TEST_PY: &str = "from src.cart import capped_total\n\n\ndef test_capped_total_stops_at_the_cap():\n    assert capped_total([80, 50]) == 100\n";

fn line(number: usize, new_side_line: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line: number,
        new_side_line,
        text: text.to_string(),
    }
}

/// Runs the adapter on `source` (the candidate file) with `added` new-side
/// line numbers and `removed` lines, and returns every finding.
fn analyze(
    label: &str,
    source: &str,
    added: &[usize],
    removed: Vec<ChangedLine>,
) -> Result<Vec<Finding>, String> {
    analyze_with_test(label, source, CART_TEST_PY, added, removed)
}

pub(super) fn analyze_with_test(
    label: &str,
    source: &str,
    test_source: &str,
    added: &[usize],
    removed: Vec<ChangedLine>,
) -> Result<Vec<Finding>, String> {
    analyze_with_tests(
        label,
        source,
        &[("tests/test_cart.py", test_source)],
        &[],
        added,
        removed,
    )
}

/// [`analyze_with_test`] with several test files, `changed_tests` of which
/// the diff also edits (one added line each).
fn analyze_with_tests(
    label: &str,
    source: &str,
    tests: &[(&str, &str)],
    changed_tests: &[&str],
    added: &[usize],
    removed: Vec<ChangedLine>,
) -> Result<Vec<Finding>, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system time: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-python-deleted-lines-{label}-{}-{nanos}",
        std::process::id()
    ));
    for (path, contents) in std::iter::once(&("src/cart.py", source)).chain(tests) {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
        }
        std::fs::write(&file, contents)
            .map_err(|err| format!("write({}): {err}", file.display()))?;
    }
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let mut added_lines = Vec::new();
    for number in added {
        let text = source
            .lines()
            .nth(number - 1)
            .ok_or_else(|| format!("fixture has no line {number}"))?;
        added_lines.push(line(*number, *number, text));
    }
    let mut changed_files = vec![ChangedFile {
        path: PathBuf::from("src/cart.py"),
        added_lines,
        removed_lines: removed,
    }];
    for path in changed_tests {
        let text = tests
            .iter()
            .find(|(name, _)| name == path)
            .and_then(|(_, contents)| contents.lines().last())
            .ok_or_else(|| format!("no test fixture {path}"))?;
        changed_files.push(ChangedFile {
            path: PathBuf::from(path),
            added_lines: vec![line(1, 1, text)],
            removed_lines: Vec::new(),
        });
    }
    let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    assert_eq!(
        result.changed_files,
        1 + changed_tests.len(),
        "the changed files must be analyzed"
    );
    Ok(result.findings)
}

/// The base-side records: (projected line, owner name, currentness).
fn base_side(findings: &[Finding]) -> Vec<(usize, String, SourceCurrentness)> {
    findings
        .iter()
        .filter(|finding| finding.source_currentness != SourceCurrentness::CandidateCurrent)
        .map(|finding| {
            (
                finding.probe.location.line,
                finding
                    .probe
                    .owner
                    .as_ref()
                    .map(|owner| owner.0.rsplit("::").next().unwrap_or_default().to_string())
                    .unwrap_or_default(),
                finding.source_currentness,
            )
        })
        .collect()
}

fn assert_base_side_shape(findings: &[Finding], expression: &str) -> Result<(), String> {
    let finding = findings
        .iter()
        .find(|finding| finding.probe.expression.trim() == expression)
        .ok_or_else(|| format!("no record for `{expression}`: {findings:?}"))?;
    assert_eq!(finding.probe.after, None, "{finding:?}");
    assert_eq!(
        finding.probe.before.as_deref().map(str::trim),
        Some(expression),
        "{finding:?}"
    );
    assert_eq!(finding.id, finding.probe.id.0);
    assert!(!finding.source_currentness.permits_candidate_action());
    Ok(())
}

const CAPPED: &str = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n# keep the cap\n    return total\n";

#[test]
fn an_unpaired_match_alternative_line_requires_a_row_that_flips_arms() -> Result<(), String> {
    let alternative = "            | 'y'";
    let short = "def kind(val):\n    match val:\n        case (\n            'yes'\n        ):\n            return True\n        case _:\n            return False\n";
    let long = short.replace("        ):", &format!("{alternative}\n        ):"));
    for (value, class) in [
        ("yes", ExposureClass::WeaklyExposed),
        ("y", ExposureClass::Exposed),
    ] {
        for (source, added, removed, currentness) in [
            (
                short,
                vec![],
                vec![line(5, 5, alternative)],
                SourceCurrentness::BaseDeleted,
            ),
            (
                long.as_str(),
                vec![5],
                vec![],
                SourceCurrentness::CandidateCurrent,
            ),
        ] {
            let test = format!(
                "from src.cart import kind\n\ndef test_kind():\n    assert kind('{value}') == True\n"
            );
            let findings = analyze_with_test("match-or-line", source, &test, &added, removed)?;
            let [finding] = findings.as_slice() else {
                return Err(format!("expected one match finding: {findings:?}"));
            };
            assert_eq!(finding.source_currentness, currentness);
            assert_eq!(finding.class, class);
            if class == ExposureClass::WeaklyExposed {
                assert!(
                    finding
                        .activation
                        .missing_discriminators
                        .iter()
                        .any(|m| m.value == "val == 'y'")
                );
            }
        }
    }
    // The separator can stay on the previous line while one member is replaced.
    let source = short.replace("'yes'", "'yes' |\n            't'");
    let test = "from src.cart import kind\n\ndef test_kind():\n    assert kind('yes') == True\n";
    let findings = analyze_with_test(
        "match-or-replaced-member",
        &source,
        test,
        &[5],
        vec![line(5, 5, "            'y'")],
    )?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one replaced member: {findings:?}"));
    };
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|m| m.value == "val == 'y'")
    );
    Ok(())
}

#[test]
fn whole_match_arm_uses_its_own_rows_on_either_side() -> Result<(), String> {
    let base = "def kind(val):\n    match val:\n";
    for suite in [" return True", "\n            return True"] {
        let arm = format!("        case 'yes' | 'y':{suite}\n");
        for rest in [
            "        case 'no': return False\n        case _: return None\n",
            "        case _: return False\n",
        ] {
            let full = format!("{base}{arm}{rest}");
            let short = format!("{base}{rest}");
            let added: Vec<_> = (3..3 + arm.lines().count()).collect();
            for (source, add, remove, currentness) in [
                (
                    &full,
                    added.clone(),
                    vec![],
                    SourceCurrentness::CandidateCurrent,
                ),
                (
                    &short,
                    vec![],
                    arm.lines()
                        .enumerate()
                        .map(|(i, raw)| line(3 + i, 3, raw))
                        .collect(),
                    SourceCurrentness::BaseDeleted,
                ),
            ] {
                for (value, expected, class) in [
                    ("no", "False", ExposureClass::WeaklyExposed),
                    ("yes", "True", ExposureClass::Exposed),
                    ("y", "True", ExposureClass::Exposed),
                ] {
                    let test = format!(
                        "from src.cart import kind\n\ndef test_kind():\n    assert kind('{value}') == {expected}\n"
                    );
                    let findings =
                        analyze_with_test("whole-case", source, &test, &add, remove.clone())?;
                    assert_eq!(findings.len(), arm.lines().count());
                    for finding in findings {
                        assert_eq!(finding.source_currentness, currentness);
                        assert_eq!(
                            finding.class, class,
                            "row {value} and probe {}",
                            finding.probe.expression
                        );
                        let missing = &finding.activation.missing_discriminators;
                        if class == ExposureClass::WeaklyExposed {
                            assert!(
                                missing.iter().any(|fact| fact.value == "val == 'yes'"),
                                "{missing:?}"
                            );
                        } else {
                            assert!(missing.is_empty(), "{missing:?}");
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn whole_match_arm_declines_when_the_owner_runs_again() -> Result<(), String> {
    // `kind('no')` reaches `fallback`, which calls `kind('yes')` back: the
    // test tells the arm's loss apart though no test call spells `'yes'`
    // (#19548). The control `fallback` returns the same value directly.
    let arm = "        case 'yes' | 'y': return True\n";
    let source = |back: &str| {
        format!(
            "def kind(val):\n    match val:\n{arm}        case 'no': return fallback()\n        case _: return None\n\n\ndef fallback():\n    return {back}\n"
        )
    };
    let short = |back: &str| {
        format!(
            "def kind(val):\n    match val:\n        case 'no': return fallback()\n        case _: return None\n\n\ndef fallback():\n    return {back}\n"
        )
    };
    let test = "from src.cart import kind\n\ndef test_kind():\n    assert kind('no') == True\n";
    let missing_yes = |findings: &[Finding]| {
        findings.iter().any(|finding| {
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value == "val == 'yes'")
        })
    };
    for (back, gap) in [("True", true), ("kind('yes')", false)] {
        let inserted = analyze_with_test("whole-case-reentry", &source(back), test, &[3], vec![])?;
        assert_eq!(
            missing_yes(&inserted),
            gap,
            "inserted, fallback returns {back}"
        );
        let deleted = analyze_with_test(
            "whole-case-reentry-deleted",
            &short(back),
            test,
            &[],
            vec![line(3, 3, arm.trim_end_matches('\n'))],
        )?;
        assert_eq!(
            missing_yes(&deleted),
            gap,
            "deleted, fallback returns {back}"
        );
    }
    Ok(())
}

#[test]
fn whole_match_arm_requires_a_distinguishing_return_pin() -> Result<(), String> {
    let header = "def kind(val):\n    match val:\n";
    let arm = "        case 'yes' | 'y': return True";
    let test = |expected| {
        format!(
            "from src.cart import kind\n\ndef test_kind():\n    assert kind('yes') == {expected}\n"
        )
    };
    for (prior, fallback, expected) in [
        ("", "case _: return True", "True"),  // equal returns
        ("", "case _: return None", "False"), // neither return matches
        (
            "        case 'yes': return True\n",
            "case _: return None",
            "True",
        ), // shadowed input
        ("", "case str() if val: return None", "True"), // uncertain successor
    ] {
        let short = format!("{header}{prior}        {fallback}\n");
        let location = 3 + prior.lines().count();
        let findings = analyze_with_test(
            "uncertain-whole-case",
            &short,
            &test(expected),
            &[],
            vec![line(location, location, arm)],
        )?;
        let [finding] = findings.as_slice() else {
            return Err(format!("expected one finding: {findings:?}"));
        };
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{fallback} {prior} {expected}"
        );
    }
    Ok(())
}

/// The #7587 shape: the indented comment is re-added at column 0 and pairs
/// with the old comment by content, so no added line pairs with the deleted
/// clamp. It was silent; it is now base-side evidence on `capped_total`.
#[test]
fn deleted_line_beside_a_moved_comment_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "moved-comment",
        CAPPED,
        &[6],
        vec![
            line(6, 6, "    # keep the cap"),
            line(7, 6, "    total = min(total, CAP)"),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            6,
            "capped_total".to_string(),
            SourceCurrentness::BaseDeleted
        )],
        "{findings:?}"
    );
    assert_base_side_shape(&findings, "total = min(total, CAP)")?;
    Ok(())
}

/// A pure deletion inside a body, with no added line at all.
#[test]
fn pure_deletion_inside_a_body_is_base_side_evidence() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "pure-deletion",
        source,
        &[],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            6,
            "capped_total".to_string(),
            SourceCurrentness::BaseDeleted
        )],
        "{findings:?}"
    );
    assert_base_side_shape(&findings, "total = min(total, CAP)")?;
    Ok(())
}

#[test]
fn base_deleted_findings_retain_witness_projection_on_production_path() -> Result<(), String> {
    use crate::analysis::witness::{from_finding, retain_finding_projection};
    use crate::domain::LanguageId;

    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "witness-retain-deleted",
        source,
        &[],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    let deleted = findings
        .iter()
        .filter(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
        .collect::<Vec<_>>();
    assert_eq!(deleted.len(), 1, "{findings:?}");
    let finding = deleted[0];
    assert_eq!(finding.language, Some(LanguageId::Python));
    retain_finding_projection(finding);
    assert!(from_finding(finding).digest_matches());
    Ok(())
}

/// The diff parser records a line deleted from the end of a body at the
/// line after the owner; the owner is the one that ends on the line before.
#[test]
fn deletion_at_the_end_of_a_body_resolves_the_owner_above() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n\n\nLIMIT = 3\n";
    let findings = analyze(
        "tail-deletion",
        source,
        &[],
        vec![line(6, 6, "    return min(total, CAP)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            6,
            "capped_total".to_string(),
            SourceCurrentness::BaseDeleted
        )],
        "{findings:?}"
    );
    Ok(())
}

/// Every removed line of an even block pairs with an added line, so the
/// rewrite keeps only its candidate-side finding.
#[test]
fn even_block_leaves_no_base_side_record() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    # cap it\n    return min(total, CAP)\n";
    let findings = analyze(
        "even-block",
        source,
        &[6, 7],
        vec![
            line(6, 6, "    # keep the cap"),
            line(7, 6, "    return total"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.probe.location.line == 7),
        "the rewritten return keeps its candidate-side finding: {findings:?}"
    );
    Ok(())
}

/// The same text re-added elsewhere in the file is movement evidence, so the
/// record is `moved_or_renamed`, and its probe id does not collide with the
/// candidate-side finding for the re-added line.
#[test]
fn deleted_line_re_added_elsewhere_is_moved_or_renamed() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n\n\ndef clamp(total):\n    total = min(total, CAP)\n    return total\n";
    let findings = analyze(
        "moved-line",
        source,
        &[10],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            6,
            "capped_total".to_string(),
            SourceCurrentness::MovedOrRenamed
        )],
        "{findings:?}"
    );
    let mut ids: Vec<&str> = findings.iter().map(|finding| finding.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(
        ids.len(),
        findings.len(),
        "probe ids stay unique: {findings:?}"
    );
    Ok(())
}

/// A body line whose `def` was deleted with it belonged to an owner that no
/// longer exists; it is not credited to a neighbour.
#[test]
fn deleted_function_body_is_not_given_to_a_neighbour() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "deleted-function",
        source,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def clamp(total):"),
            line(10, 7, "    return min(total, CAP)"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A module-level line deleted right after a function is not indented under
/// its header, so it is not that function's line: it is the module's.
#[test]
fn deleted_module_line_after_a_function_is_the_modules() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\nLIMIT = 3\n";
    let findings = analyze(
        "module-line",
        source,
        &[],
        vec![line(7, 7, "CAP = min(CAP, 10)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(7, "<module>".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// Comments, docstring-free blank lines, imports and lone brackets run no
/// behavior, so deleting them leaves no record.
#[test]
fn deleted_quiet_lines_leave_no_record() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "quiet-lines",
        source,
        &[],
        vec![
            line(6, 6, "    # keep the cap"),
            line(7, 6, "    import math"),
            line(8, 6, "    )"),
            line(9, 6, ""),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// The same line deleted twice from one owner hashes to the same probe id;
/// the second record takes an ordinal suffix, as Rust probe ids do.
#[test]
fn repeated_deleted_line_in_one_owner_keeps_ids_unique() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "repeated-line",
        source,
        &[],
        vec![
            line(6, 6, "    total = min(total, CAP)"),
            line(7, 6, "    total = min(total, CAP)"),
        ],
    )?;
    assert_eq!(base_side(&findings).len(), 2, "{findings:?}");
    let first = &findings[0].id;
    assert_eq!(findings[1].id, format!("{first}.2"), "{findings:?}");
    assert_eq!(findings[1].id, findings[1].probe.id.0);
    Ok(())
}

/// Two different deleted lines can share an eight-hex fingerprint (#8838).
/// Which one takes the `.2` ordinal must not depend on the order the diff
/// lists them in. `16976` and `28141` collide under this owner and path.
#[test]
fn colliding_deleted_lines_keep_their_ids_under_reorder() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let low = "    total = min(total, 16976)";
    let high = "    total = min(total, 28141)";
    let id_of = |findings: &[Finding], text: &str| {
        findings
            .iter()
            .find(|finding| finding.probe.before.as_deref() == Some(text))
            .map(|finding| finding.id.clone())
            .ok_or_else(|| format!("no record for {text}: {findings:?}"))
    };
    let forward = analyze(
        "collide-forward",
        source,
        &[],
        vec![line(6, 6, low), line(7, 6, high)],
    )?;
    let reversed = analyze(
        "collide-reversed",
        source,
        &[],
        vec![line(6, 6, high), line(7, 6, low)],
    )?;
    let base = "probe:src_cart.py:python_preview:6bbc8bb2";
    for text in [low, high] {
        assert_eq!(id_of(&forward, text)?, id_of(&reversed, text)?, "{text}");
    }
    let mut ids = [id_of(&forward, low)?, id_of(&forward, high)?];
    ids.sort();
    assert_eq!(ids, [base.to_string(), format!("{base}.2")]);
    Ok(())
}

/// A candidate-side finding keeps the unsuffixed id, so a deleted line whose
/// fingerprint collides with it numbers after it, whichever line is which.
#[test]
fn deleted_line_colliding_with_a_candidate_finding_numbers_after_it() -> Result<(), String> {
    let base = "probe:src_cart.py:python_preview:6bbc8bb2";
    for (label, kept, deleted) in [
        ("cand-low", "16976", "28141"),
        ("cand-high", "28141", "16976"),
    ] {
        let source = format!(
            "CAP = 100\n\n\ndef capped_total(items):\n    total = min(total, {kept})\n    return total\n\n\nTAIL = 1\n"
        );
        let removed = format!("    total = min(total, {deleted})");
        let findings = analyze(label, &source, &[5], vec![line(7, 7, &removed)])?;
        let id_of = |text: &str| {
            findings
                .iter()
                .find(|finding| finding.probe.expression.trim() == text.trim())
                .map(|finding| finding.id.clone())
                .ok_or_else(|| format!("no record for {text}: {findings:?}"))
        };
        assert_eq!(
            id_of(&format!("total = min(total, {kept})"))?,
            base,
            "{label}"
        );
        assert_eq!(id_of(&removed)?, format!("{base}.2"), "{label}");
    }
    Ok(())
}

/// Added lines get collision ordinals too (#10450): identical lines at one
/// owner no longer share an id, and two different lines that share a
/// fingerprint keep their ids whichever comes first in the file.
#[test]
fn candidate_findings_with_a_shared_fingerprint_get_distinct_stable_ids() -> Result<(), String> {
    let base = "probe:src_cart.py:python_preview:6bbc8bb2";
    let body = |first: &str, second: &str| {
        format!(
            "CAP = 100\n\n\ndef capped_total(items):\n    total = min(total, {first})\n    total = min(total, {second})\n    return total\n"
        )
    };
    let id_of = |findings: &[Finding], text: &str| {
        findings
            .iter()
            .find(|finding| finding.probe.expression.trim() == text)
            .map(|finding| finding.id.clone())
            .ok_or_else(|| format!("no record for {text}: {findings:?}"))
    };
    let forward = analyze("cand-fwd", &body("16976", "28141"), &[5, 6], Vec::new())?;
    let reversed = analyze("cand-rev", &body("28141", "16976"), &[5, 6], Vec::new())?;
    for text in ["total = min(total, 16976)", "total = min(total, 28141)"] {
        assert_eq!(id_of(&forward, text)?, id_of(&reversed, text)?, "{text}");
    }
    let mut ids = [
        id_of(&forward, "total = min(total, 16976)")?,
        id_of(&forward, "total = min(total, 28141)")?,
    ];
    ids.sort();
    assert_eq!(ids, [base.to_string(), format!("{base}.2")]);

    let same = analyze("cand-same", &body("16976", "16976"), &[5, 6], Vec::new())?;
    let mut ids: Vec<_> = same.iter().map(|finding| finding.id.clone()).collect();
    ids.sort();
    assert_eq!(ids, [base.to_string(), format!("{base}.2")], "{same:?}");
    for finding in &same {
        assert_eq!(finding.id, finding.probe.id.0);
    }
    Ok(())
}

/// A deleted line inside the old docstring ran no behavior, even when its
/// text looks like code; the old-side docstring ranges say so.
#[test]
fn deleted_docstring_line_leaves_no_record() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    \"\"\"Sum the items.\n    \"\"\"\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "docstring-line",
        source,
        &[],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// Review of #7587: a method's last line deleted where its class goes on
/// sits on a line only the class holds; the method above held it.
#[test]
fn method_tail_deleted_inside_a_continuing_class_is_the_methods() -> Result<(), String> {
    let source = "class Cart:\n    def capped(self, total):\n        total = total + 1\n\n    def size(self):\n        return 0\n";
    let findings = analyze(
        "method-tail",
        source,
        &[],
        vec![line(4, 4, "        return min(total, 100)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(4, "Cart.capped".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// Review of #7587: a line deleted from a top-level `if` block is indented
/// but outside every `def` and `class`, so it is the module's line, as the
/// same line added there would be.
#[test]
fn line_deleted_from_a_top_level_block_is_the_modules() -> Result<(), String> {
    let source = "import sys\n\nif sys.argv:\n    LIMIT = 3\n\n\ndef capped_total(items):\n    return sum(items)\n";
    let findings = analyze("module-block", source, &[], vec![line(5, 5, "    MAX = 4")])?;
    assert_eq!(
        base_side(&findings),
        vec![(5, "<module>".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// Review of #7587: a deleted predicate can read `weakly_exposed` with a
/// missing discriminator, the shape the Python repair card serves. The card
/// itself is withheld from base-side records in `output` (tested beside
/// `start_here_prefers_a_python_finding_with_a_repair_card`).
#[test]
fn deleted_predicate_can_carry_a_repair_card_shape() -> Result<(), String> {
    let source = "def step_value(x):\n    y = 0\n    if x > 1:\n        y = 1\n        y = 2\n    return y\n";
    let test = "from src.cart import step_value\n\n\ndef test_step_value():\n    assert step_value(1) == 2\n";
    let findings = analyze_with_test(
        "card-shape",
        source,
        test,
        &[],
        vec![line(5, 5, "    elif x > 0:")],
    )?;
    assert!(
        findings.iter().any(|finding| {
            finding.source_currentness == SourceCurrentness::BaseDeleted
                && finding.class == ExposureClass::WeaklyExposed
                && !finding.activation.missing_discriminators.is_empty()
        }),
        "{findings:?}"
    );
    Ok(())
}

/// Re-review of #7587: a blank line kept between the body and the deleted
/// `return` sits between them; the owner is still the function above.
#[test]
fn tail_deleted_after_a_kept_blank_line_is_the_functions() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n\n\n\ndef other():\n    return 1\n";
    let findings = analyze(
        "blank-before-tail",
        source,
        &[],
        vec![line(7, 7, "    return min(total, CAP)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            7,
            "capped_total".to_string(),
            SourceCurrentness::BaseDeleted
        )],
        "{findings:?}"
    );
    Ok(())
}

/// Re-review of #7587: a method tail deleted after a kept comment line,
/// while the class goes on, is the method's.
#[test]
fn method_tail_deleted_after_a_kept_comment_is_the_methods() -> Result<(), String> {
    let source = "class Cart:\n    def capped(self, total):\n        total = total + 1\n        # cap it\n\n    def size(self):\n        return 0\n";
    let findings = analyze(
        "comment-before-tail",
        source,
        &[],
        vec![line(5, 5, "        return min(total, 100)")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(5, "Cart.capped".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// Review of #7680: an added line interrupting a deleted function's body
/// gives the body lines after it another new-side coordinate. They still
/// lost their `def`, so they are not given to a neighbour.
#[test]
fn interrupted_deleted_function_body_is_not_given_to_a_neighbour() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    LIMIT = 3\n    return total\n";
    let findings = analyze(
        "interrupted-deleted-function",
        source,
        &[6],
        vec![
            line(6, 6, "def clamp(total):"),
            line(7, 6, "    total = min(total, CAP)"),
            line(8, 7, "    return total * 2"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A kept line between a deleted `def` and a deleted body line means the
/// body line's owner is live, so it keeps its record.
#[test]
fn kept_owner_between_a_deleted_def_and_a_body_line_keeps_the_record() -> Result<(), String> {
    let source =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "kept-owner-between",
        source,
        &[],
        vec![
            line(4, 4, "def clamp(total):"),
            line(5, 4, "    return min(total, CAP)"),
            line(8, 6, "    total = min(total, CAP)"),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(
            6,
            "capped_total".to_string(),
            SourceCurrentness::BaseDeleted
        )],
        "{findings:?}"
    );
    Ok(())
}

/// A deleted `def` whose signature spans lines closes with a column-0 `):`;
/// that line continues the signature, so the walk still reaches the `def`
/// and the body line is not given to the function above.
#[test]
fn deleted_function_with_a_multi_line_signature_is_not_given_to_a_neighbour() -> Result<(), String>
{
    let source = "CAP = 100\n\n\ndef keep(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "multi-line-signature",
        source,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def clamp("),
            line(10, 7, "    total,"),
            line(11, 7, "):"),
            line(12, 7, "    return min(total, CAP)"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// The closing quotes of a string written at column 0 inside a deleted body
/// say nothing about nesting either.
#[test]
fn column_zero_string_close_in_a_deleted_body_keeps_the_def() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef keep(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "column-zero-string",
        source,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def clamp(total):"),
            line(10, 7, "    note = \"\"\""),
            line(11, 7, "hello"),
            line(12, 7, "\"\"\""),
            line(13, 7, "    return min(total, CAP)"),
        ],
    )?;
    assert!(
        base_side(&findings)
            .iter()
            .all(|(_, owner, _)| owner != "keep"),
        "{findings:?}"
    );
    Ok(())
}

/// A deleted `try:` inside a live function is a block header: its body lines
/// belong to the function, not to a deleted nested `def` above the `try:`.
#[test]
fn deleted_try_block_after_a_deleted_nested_def_keeps_the_live_owner() -> Result<(), String> {
    let source = "def outer(total):\n    x = 1\n    return x\n";
    let findings = analyze(
        "try-after-nested-def",
        source,
        &[],
        vec![
            line(3, 3, "    def helper():"),
            line(4, 3, "        return 1"),
            line(5, 3, "    try:"),
            line(6, 3, "        total = run(total)"),
            line(7, 3, "    finally:"),
            line(8, 3, "        total = min(total, 100)"),
        ],
    )?;
    let owners: Vec<String> = base_side(&findings)
        .into_iter()
        .map(|(_, owner, _)| owner)
        .collect();
    assert_eq!(
        owners,
        vec!["outer".to_string(), "outer".to_string()],
        "{findings:?}"
    );
    Ok(())
}

/// Devin review of #7680: an annotation-only header edit pairs the old `def`
/// with the new one, so the owner is live and the deleted body line keeps
/// its record.
#[test]
fn deleted_body_line_under_an_annotation_only_header_edit_keeps_its_owner() -> Result<(), String> {
    let source = "def f(x: str):\n    return x\n";
    let findings = analyze(
        "annotation-header",
        source,
        &[1],
        vec![
            line(1, 1, "def f(x: int):"),
            line(2, 2, "    x = adjust(x)"),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(2, "f".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// A formatter joins the wrapped header in the edit that deletes the body
/// line below it, so the deletion sits at the new header (#21315).
#[test]
fn deleted_body_line_under_a_joined_header_keeps_its_owner() -> Result<(), String> {
    let source = "def g():\n    return 2\n\n\ndef f(x: str) -> str:\n    return x\n";
    let findings = analyze(
        "joined-header",
        source,
        &[5],
        vec![
            line(5, 5, "def f("),
            line(6, 5, "    x: str,"),
            line(7, 5, ") -> str:"),
            line(8, 5, "    x = adjust(x)"),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(5, "f".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    // The function went, and another took its place: no owner is left.
    let findings = analyze(
        "replaced-function",
        source,
        &[5, 6],
        vec![
            line(5, 5, "def h("),
            line(6, 5, "    x: str,"),
            line(7, 5, ") -> str:"),
            line(8, 5, "    x = adjust(x)"),
            line(9, 5, "    return x"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// Devin review of #7680: a module statement deleted at the end of the file
/// projects past every surviving line and still belongs to the module.
#[test]
fn module_line_deleted_at_end_of_file_is_the_modules() -> Result<(), String> {
    let source = "def f():\n    return 1\n";
    let findings = analyze("module-eof", source, &[], vec![line(3, 3, "LIMIT = 3")])?;
    assert_eq!(
        base_side(&findings),
        vec![(3, "<module>".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// Devin review of #7680: a deleted tail resolves its owner from the line
/// above it, but every line-bearing fact names the deleted line's own
/// projected coordinate, not that surviving neighbour.
#[test]
fn deleted_tail_evidence_names_its_own_line() -> Result<(), String> {
    let source = "class Cart:\n    def capped(self, total):\n        total = total + 1\n\n    def size(self):\n        return 0\n";
    let findings = analyze(
        "tail-sink-line",
        source,
        &[],
        vec![line(4, 4, "        return min(total, 100)")],
    )?;
    let base: Vec<&Finding> = findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .collect();
    assert_eq!(base.len(), 1, "{findings:?}");
    let finding = base[0];
    assert_eq!(finding.probe.location.line, 4);
    assert!(!finding.flow_sinks.is_empty(), "{finding:?}");
    for sink in &finding.flow_sinks {
        assert_eq!(sink.line, 4, "{sink:?}");
    }
    for missing in &finding.activation.missing_discriminators {
        assert!(!missing.reason.contains("line 3"), "{missing:?}");
        if let Some(sink) = &missing.flow_sink {
            assert_eq!(sink.line, 4, "{sink:?}");
        }
    }
    Ok(())
}

const KEEP: &str = "CAP = 100\n\n\ndef keep(items):\n    total = sum(items)\n    return total\n";

/// The text of every base-side record, trimmed.
fn base_side_texts(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .filter_map(|finding| finding.probe.before.as_deref())
        .map(|text| text.trim().to_string())
        .collect()
}

/// A deleted statement that wraps its arguments is one record, on the line
/// that starts it: the argument line and the closing line are fragments of
/// it, not statements of their own (#7690).
#[test]
fn deleted_multi_line_statement_is_one_record() -> Result<(), String> {
    let findings = analyze(
        "multi-line-statement",
        KEEP,
        &[],
        vec![
            line(6, 6, "    total = min("),
            line(7, 6, "        total,"),
            line(8, 6, "        CAP,"),
            line(9, 6, "    )"),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(6, "keep".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    assert_eq!(base_side_texts(&findings), vec!["total = min("]);
    Ok(())
}

/// The issue's `with open(` shape: the block header wraps, and the body
/// line under it is a statement of its own.
#[test]
fn deleted_wrapped_block_header_keeps_only_statement_starts() -> Result<(), String> {
    let findings = analyze(
        "wrapped-with",
        KEEP,
        &[],
        vec![
            line(6, 6, "    with open("),
            line(7, 6, "        path,"),
            line(8, 6, "    ) as handle:"),
            line(9, 6, "        total = handle.read()"),
        ],
    )?;
    assert_eq!(
        base_side_texts(&findings),
        vec!["with open(", "total = handle.read()"],
        "{findings:?}"
    );
    assert!(
        base_side(&findings)
            .iter()
            .all(|(_, owner, _)| owner == "keep"),
        "{findings:?}"
    );
    Ok(())
}

/// A triple-quoted string deleted from a live function, its body at column
/// 0, is one record on the function: its body and closing quotes are not
/// module statements.
#[test]
fn deleted_triple_quoted_string_body_is_not_the_modules() -> Result<(), String> {
    let findings = analyze(
        "triple-quoted-body",
        KEEP,
        &[],
        vec![
            line(6, 6, "    note = \"\"\""),
            line(7, 6, "hello"),
            line(8, 6, "\"\"\""),
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(6, "keep".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// A deleted `def` whose signature closes with `) -> int:` at column 0
/// records nothing: the closing line continues the deleted signature.
#[test]
fn deleted_signature_close_with_a_return_type_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "signature-return-type",
        KEEP,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def clamp("),
            line(10, 7, "    total,"),
            line(11, 7, ") -> int:"),
            line(12, 7, "    return min(total, CAP)"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A backslash continues a statement onto the next line.
#[test]
fn deleted_backslash_continuation_is_one_record() -> Result<(), String> {
    let findings = analyze(
        "backslash",
        KEEP,
        &[],
        vec![
            line(6, 6, "    total = total + \\"),
            line(7, 6, "        CAP"),
        ],
    )?;
    assert_eq!(base_side_texts(&findings), vec!["total = total + \\"]);
    Ok(())
}

/// A deleted function whose docstring spans lines records nothing: the
/// docstring body is one string, so the `return` under it still belongs to
/// the deleted `def`, not to the kept function above (#7690).
#[test]
fn deleted_function_with_a_multi_line_docstring_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "multi-line-docstring",
        KEEP,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def gone(total):"),
            line(10, 7, "    \"\"\"Doc."),
            line(11, 7, "    more"),
            line(12, 7, "    \"\"\""),
            line(13, 7, "    return min(total, CAP)"),
        ],
    )?;
    assert!(base_side_texts(&findings).is_empty(), "{findings:?}");
    Ok(())
}

/// A backslash that ends a comment is part of the comment, so the next
/// deleted line is a statement of its own (#7690).
#[test]
fn backslash_ending_a_comment_does_not_join_lines() -> Result<(), String> {
    let findings = analyze(
        "comment-backslash",
        KEEP,
        &[],
        vec![
            line(6, 6, "    total = total + 1  # wraps \\"),
            line(7, 6, "    total = min(total, CAP)"),
        ],
    )?;
    assert_eq!(
        base_side_texts(&findings),
        vec!["total = total + 1  # wraps \\", "total = min(total, CAP)"]
    );
    Ok(())
}

/// A deleted run that starts inside a kept docstring closes it: the `"""`
/// is the docstring's close, so the statement after it is still recorded
/// (#7690).
#[test]
fn deleted_run_closing_a_kept_docstring_keeps_the_statement_after_it() -> Result<(), String> {
    let findings = analyze(
        "kept-docstring-opener",
        "def f(x):\n    \"\"\"Summary.\n\n    \"\"\"\n    return x\n",
        &[4],
        vec![
            line(4, 4, "    Details."),
            line(5, 4, "    \"\"\""),
            line(6, 5, "    x = adjust(x)"),
        ],
    )?;
    assert!(
        base_side(&findings).contains(&(5, "f".to_string(), SourceCurrentness::BaseDeleted)),
        "{findings:?}"
    );
    assert!(
        base_side_texts(&findings).contains(&"x = adjust(x)".to_string()),
        "{findings:?}"
    );
    Ok(())
}

/// The same when a kept assignment opens the string the run closes.
#[test]
fn deleted_run_closing_a_kept_string_keeps_the_statement_after_it() -> Result<(), String> {
    let findings = analyze(
        "kept-string-opener",
        "def keep(items):\n    note = \"\"\"\nhello\nbye\"\"\"\n    return items\n",
        &[4],
        vec![line(4, 4, "\"\"\""), line(5, 5, "    items = clamp(items)")],
    )?;
    assert_eq!(
        base_side_texts(&findings),
        vec!["items = clamp(items)"],
        "{findings:?}"
    );
    Ok(())
}

/// An argument deleted from a kept multi-line call is a deletion of its
/// own: the call starts and closes on kept lines, so the removed line is
/// the record, on the function that holds the call (#7690).
#[test]
fn argument_deleted_from_a_kept_call_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "kept-call-argument",
        "def keep(items):\n    total = min(\n        sum(items),\n    )\n    return total\n",
        &[],
        vec![line(4, 4, "        CAP,")],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![(4, "keep".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    assert_eq!(base_side_texts(&findings), vec!["CAP,"]);
    Ok(())
}

/// Two arguments deleted together from a kept call: the first is the
/// record and the second is a fragment of the same statement.
#[test]
fn arguments_deleted_together_from_a_kept_call_are_one_record() -> Result<(), String> {
    let findings = analyze(
        "kept-call-arguments",
        "def keep(items):\n    total = min(\n        sum(items),\n    )\n    return total\n",
        &[],
        vec![line(4, 4, "        CAP,"), line(5, 4, "        FLOOR,")],
    )?;
    assert_eq!(base_side_texts(&findings), vec!["CAP,"], "{findings:?}");
    Ok(())
}

/// Inside a kept call, a removed argument an added argument replaces is the
/// candidate side's record, so the argument deleted after it still gets
/// its own base-side record (#7690).
#[test]
fn argument_deleted_after_a_replaced_one_in_a_kept_call_is_recorded() -> Result<(), String> {
    let findings = analyze(
        "kept-call-replaced-argument",
        "def keep(items):\n    total = min(\n        c,\n    )\n    return total\n",
        &[3],
        vec![line(3, 3, "        a,"), line(4, 3, "        b,")],
    )?;
    assert_eq!(base_side_texts(&findings), vec!["b,"], "{findings:?}");
    assert_eq!(
        base_side(&findings),
        vec![(3, "keep".to_string(), SourceCurrentness::BaseDeleted)],
        "{findings:?}"
    );
    Ok(())
}

/// A deleted call wrapped in a lone opening bracket is still one record,
/// on its first behavior line: the bracket line carries no behavior of its
/// own (#7690).
#[test]
fn deleted_statement_opening_with_a_lone_bracket_is_recorded() -> Result<(), String> {
    let findings = analyze(
        "lone-bracket-start",
        KEEP,
        &[],
        vec![
            line(6, 6, "    ("),
            line(7, 6, "        send_event()"),
            line(8, 6, "    )"),
        ],
    )?;
    assert_eq!(
        base_side_texts(&findings),
        vec!["send_event()"],
        "{findings:?}"
    );
    Ok(())
}

/// A bracket only the candidate opens does not swallow later deletions: the
/// run's start comes from the old file's kept lines, so each deleted call is
/// a record of its own (#7690).
#[test]
fn candidate_only_bracket_does_not_merge_later_deletions() -> Result<(), String> {
    let findings = analyze(
        "candidate-only-bracket",
        "def keep(items):\n    value = (\n    # note\n    # more\n        1\n    )\n    return value\n",
        &[2, 5, 6],
        vec![
            line(2, 2, "    value = 1"),
            line(4, 4, "    log_a()"),
            line(5, 4, "    log_b()"),
        ],
    )?;
    let texts = base_side_texts(&findings);
    assert!(texts.contains(&"log_a()".to_string()), "{findings:?}");
    assert!(texts.contains(&"log_b()".to_string()), "{findings:?}");
    Ok(())
}

/// A line inside a bracket keeps the indent of the statement it sits in:
/// a zero-indented call inside a deleted function's lone `(` neither moves
/// the function's `return` to the kept function above nor records on it
/// (#7690).
#[test]
fn zero_indented_line_inside_a_bracket_does_not_decide_nesting() -> Result<(), String> {
    let findings = analyze(
        "zero-indented-in-bracket",
        KEEP,
        &[],
        vec![
            line(7, 7, ""),
            line(8, 7, ""),
            line(9, 7, "def gone():"),
            line(10, 7, "    ("),
            line(11, 7, "send_event()"),
            line(12, 7, "    )"),
            line(13, 7, "    return 2"),
        ],
    )?;
    assert!(base_side_texts(&findings).is_empty(), "{findings:?}");
    Ok(())
}

// #11889: a deleted guard block that no observed input enters ran under no
// test, so a strong oracle cannot notice its removal.
const DISCOUNT_NEW: &str =
    "def apply_discount(total, vip=False):\n    result = total\n    return result\n";
const DISCOUNT_TESTS: &str = "from src.cart import apply_discount\n\n\ndef test_small():\n    assert apply_discount(100) == 100\n\n\ndef test_mid():\n    assert apply_discount(500) == 500\n";

// Only the body line is judged: the header reads the boundary rule too.
fn deleted_guard_classes(
    label: &str,
    new_source: &str,
    tests: &str,
    removed: Vec<ChangedLine>,
) -> Result<Vec<(String, ExposureClass)>, String> {
    deleted_guard_classes_with(label, new_source, tests, &[], removed)
}

fn deleted_guard_classes_with(
    label: &str,
    new_source: &str,
    tests: &str,
    added: &[usize],
    removed: Vec<ChangedLine>,
) -> Result<Vec<(String, ExposureClass)>, String> {
    let findings = analyze_with_test(label, new_source, tests, added, removed)?;
    Ok(findings
        .iter()
        .filter(|finding| {
            finding.source_currentness != SourceCurrentness::CandidateCurrent
                && finding.probe.expression.trim().starts_with("result =")
        })
        .map(|finding| {
            (
                finding.probe.expression.trim().to_string(),
                finding.class.clone(),
            )
        })
        .collect())
}

fn discount_block() -> Vec<ChangedLine> {
    vec![
        line(3, 3, "    if total > 1000:"),
        line(4, 3, "        result = total - 50"),
    ]
}

#[test]
fn deleted_guard_block_no_observed_input_enters_is_weakly_exposed() -> Result<(), String> {
    let classes = deleted_guard_classes(
        "guard-unentered",
        DISCOUNT_NEW,
        DISCOUNT_TESTS,
        discount_block(),
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    for (expression, class) in &classes {
        assert_eq!(*class, ExposureClass::WeaklyExposed, "{expression}");
    }
    Ok(())
}

// Positive control for the negatives below: with a test input that enters the
// block, the same deletion keeps its `exposed` credit.
#[test]
fn deleted_guard_block_an_observed_input_enters_stays_exposed() -> Result<(), String> {
    let tests =
        format!("{DISCOUNT_TESTS}\n\ndef test_big():\n    assert apply_discount(2000) == 1950\n");
    let classes = deleted_guard_classes("guard-entered", DISCOUNT_NEW, &tests, discount_block())?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    for (expression, class) in &classes {
        assert_eq!(*class, ExposureClass::Exposed, "{expression} {classes:?}");
    }
    Ok(())
}

#[test]
fn deleted_guard_block_fails_open_on_unreadable_or_changed_structure() -> Result<(), String> {
    // A condition that is not a comparison or a readable flag cannot be
    // evaluated. (A bare flag with a literal default is readable: `if vip:`
    // under `vip=False` is provably never entered.)
    let flag_block = vec![
        line(3, 3, "    if validate(total):"),
        line(4, 3, "        result = total - 50"),
    ];
    // An `or` with an operand the reader cannot read is not read. (A
    // readable one is, since #17965: `total > 1000 or vip`.)
    let or_block = vec![
        line(3, 3, "    if total > 1000 or validate(total):"),
        line(4, 3, "        result = total - 50"),
    ];
    // The owner header differs between the old and the new file.
    let rewritten = "def apply_discount(total, vip=True):\n    result = total\n    return result\n";
    let mut header_block = discount_block();
    header_block.insert(0, line(1, 1, "def apply_discount(total, vip=False):"));
    for (label, source, added, removed) in [
        ("flag", DISCOUNT_NEW, &[][..], flag_block),
        ("or", DISCOUNT_NEW, &[][..], or_block),
        ("header", rewritten, &[1][..], header_block),
    ] {
        let classes = deleted_guard_classes_with(label, source, DISCOUNT_TESTS, added, removed)?;
        assert!(!classes.is_empty(), "{label}");
        for (expression, class) in &classes {
            assert_eq!(*class, ExposureClass::Exposed, "{label}: {expression}");
        }
    }
    Ok(())
}

// An input that makes one conjunct false excludes the row even when another
// conjunct is not a comparison; a call that binds no literal keeps the verdict.
#[test]
fn deleted_guard_block_reads_a_conjunction_past_an_unreadable_conjunct() -> Result<(), String> {
    let removed = vec![
        line(3, 3, "    if vip and total > 1000:"),
        line(4, 3, "        result = total - 50"),
    ];
    let classes =
        deleted_guard_classes("conjunction", DISCOUNT_NEW, DISCOUNT_TESTS, removed.clone())?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    for (expression, class) in &classes {
        assert_eq!(*class, ExposureClass::WeaklyExposed, "{expression}");
    }
    let computed = "from src.cart import apply_discount\n\n\ndef test_small():\n    amount = 100\n    assert apply_discount(amount * 30) == 3000\n";
    let computed_removed = vec![
        line(3, 3, "    if total > 1000 and total < 5000:"),
        line(4, 3, "        result = total - 50"),
    ];
    let classes = deleted_guard_classes(
        "conjunction-computed",
        DISCOUNT_NEW,
        computed,
        computed_removed,
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    for (expression, class) in &classes {
        assert_eq!(*class, ExposureClass::Exposed, "{expression} {classes:?}");
    }
    Ok(())
}

// #11889 residual: a guard that also names a local (`seq_index is None and
// start < 0` in more-itertools `iter_index`) is read through its
// parameter-only conjuncts. One of them provably false keeps every observed
// input out of the deleted block, whatever the local was.
#[test]
fn deleted_guard_block_reads_a_parameter_conjunct_beside_a_local() -> Result<(), String> {
    let removed = vec![
        line(3, 3, "    if result is not None and total > 1000:"),
        line(4, 3, "        result = total - 50"),
    ];
    let classes = deleted_guard_classes(
        "local-conjunct",
        DISCOUNT_NEW,
        DISCOUNT_TESTS,
        removed.clone(),
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::WeaklyExposed, "{classes:?}");
    // Positive control: an input that satisfies the parameter conjunct may
    // enter the block, so the deletion keeps its credit.
    let tests =
        format!("{DISCOUNT_TESTS}\n\ndef test_big():\n    assert apply_discount(2000) == 1950\n");
    let classes = deleted_guard_classes("local-conjunct-entered", DISCOUNT_NEW, &tests, removed)?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::Exposed, "{classes:?}");
    Ok(())
}

#[test]
fn deleted_guard_block_refuses_a_walrus_that_can_rebind_a_kept_parameter() -> Result<(), String> {
    let removed = vec![
        line(
            3,
            3,
            "    if (total := 2000) and result is not None and total > 1000:",
        ),
        line(4, 3, "        result = total - 50"),
    ];
    let classes = deleted_guard_classes(
        "walrus-rebinds-kept-parameter",
        DISCOUNT_NEW,
        DISCOUNT_TESTS,
        removed,
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::Exposed, "{classes:?}");
    Ok(())
}

#[test]
fn deleted_guard_block_refuses_a_mutating_call_beside_a_parameter_truthiness_check()
-> Result<(), String> {
    let removed = vec![
        line(3, 3, "    if fill(total) and total:"),
        line(4, 3, "        result = total - 50"),
    ];
    let classes = deleted_guard_classes(
        "call-mutates-kept-parameter",
        DISCOUNT_NEW,
        DISCOUNT_TESTS,
        removed,
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::Exposed, "{classes:?}");
    Ok(())
}

// What the parameter-only reading must not exclude on: a guard over locals or
// module constants alone, a parameter conjunct that holds, and `or` or a
// conditional expression, where dropping an operand can turn a true guard
// false.
#[test]
fn deleted_guard_block_beside_a_local_fails_open_without_a_false_parameter_conjunct()
-> Result<(), String> {
    for (label, guard) in [
        ("local-only", "    if result > 1000:"),
        (
            "local-and-true-parameter",
            "    if result is not None and total < 5000:",
        ),
        (
            "local-or-parameter",
            "    if result is None or total > 1000:",
        ),
        (
            "or-inside-a-conjunct",
            "    if (result or total > 1000) and total > 1000 or vip is None:",
        ),
        (
            "conditional-expression",
            "    if (result if total > 1000 else True) and total > 1000:",
        ),
        (
            "constant-and-true-parameter",
            "    if total > LIMIT and total < 5000:",
        ),
    ] {
        let removed = vec![line(3, 3, guard), line(4, 3, "        result = total - 50")];
        let classes = deleted_guard_classes(label, DISCOUNT_NEW, DISCOUNT_TESTS, removed)?;
        assert_eq!(classes.len(), 1, "{label}: {classes:?}");
        assert_eq!(classes[0].1, ExposureClass::Exposed, "{label}: {classes:?}");
    }
    Ok(())
}

// An early exit keeps a row off the deleted line by HOLDING, which a partial
// conjunction cannot show: `total < 1000 and flag` leaves through the exit
// only when the local is truthy too.
#[test]
fn deleted_line_after_an_early_exit_naming_a_local_fails_open() -> Result<(), String> {
    let exits = |condition: &str| {
        format!(
            "def apply_discount(total, vip=False):\n    result = total\n    flag = total > 5\n    if {condition}:\n        return result\n    return result\n"
        )
    };
    let removed = || vec![line(6, 6, "    result = total - 50")];
    let classes = deleted_guard_classes(
        "exit-local",
        &exits("total < 1000 and flag"),
        DISCOUNT_TESTS,
        removed(),
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::Exposed, "{classes:?}");
    // Control: the same exit over the parameter alone is read whole.
    let classes = deleted_guard_classes(
        "exit-parameter",
        &exits("total < 1000"),
        DISCOUNT_TESTS,
        removed(),
    )?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::WeaklyExposed, "{classes:?}");
    Ok(())
}

#[test]
fn parameter_only_guard_keeps_what_an_old_side_read_may_evaluate() {
    use super::guard_activation::parameter_only_guard;
    let params = vec!["total".to_string(), "start".to_string()];
    for (condition, expected) in [
        ("total > 1000", Some("total > 1000")),
        (
            "total > 1000 or start < 0",
            Some("total > 1000 or start < 0"),
        ),
        ("seq_index is None and start < 0", Some("start < 0")),
        (
            "start < 0 and seq_index is None and total > 1",
            Some("start < 0 and total > 1"),
        ),
        ("(seq_index is None) and (start < 0)", Some("(start < 0)")),
        ("seq_index is None", None),
        ("total > LIMIT", None),
        ("seq_index is None or start < 0", None),
        ("(seq_index or start < 0) and total > 1", None),
        ("seq_index and start < 0 or total > 1", None),
        ("(seq_index if start < 0 else total) and start < 0", None),
        ("fill(total) and total > 1000", None),
        ("fill(total) and total", None),
        ("(total := 2000) and total > 1000", None),
        ("any(x for x in total) and start < 0", None),
        ("(lambda: seq_index)() and start < 0", None),
        ("seq_index.ready() and start < 0", None),
        ("handlers[0](seq_index) and start < 0", None),
        ("fill (total) and total", None),
        // A keyword before `(` opens a group or a display, not a call.
        ("total in (1, 2)", Some("total in (1, 2)")),
        (
            "total not in (1, 2) and seq_index is None",
            Some("total not in (1, 2)"),
        ),
        (
            "seq_index is None and not (start < 0)",
            Some("not (start < 0)"),
        ),
    ] {
        assert_eq!(
            parameter_only_guard(condition, &params).as_deref(),
            expected,
            "{condition}"
        );
    }
}

// A guard dropped while part of its body is kept (dedented) leaves that part
// running for every input, so the removal is not a deletion of an unentered
// block: the header gets no old-side view and the existing verdict stands.
#[test]
fn deleted_guard_header_with_a_dedented_body_line_fails_open() {
    let new = "def f(total):\n    result = total\n    result += 1\n    return result\n";
    let old = "def f(total):\n    result = total\n    if total > 1000:\n        result = total - 50\n        result += 1\n    return result\n";
    let removed = [
        line(3, 3, "    if total > 1000:"),
        line(4, 3, "        result = total - 50"),
        line(5, 3, "        result += 1"),
    ];
    // Control: the whole block deleted, nothing paired, reads at the body line.
    assert_eq!(old_view_line(new, old, "f", &removed, 3, &[]), Some(4));
    // The last body line pairs with the dedented added line.
    assert_eq!(old_view_line(new, old, "f", &removed, 3, &[5]), None);
    // The last body line is not a removed line at all (kept in place).
    assert_eq!(old_view_line(new, old, "f", &removed[..2], 3, &[]), None);
}

// F2 (#11889): constants resolve on the new side, so a guard that names a
// module constant is refused rather than judged against the wrong value.
#[test]
fn deleted_guard_block_naming_a_changed_module_constant_fails_open() -> Result<(), String> {
    let new_source = "LIMIT = 10000\n\n\ndef apply_discount(total, vip=False):\n    result = total\n    return result\n";
    let removed = vec![
        line(1, 1, "LIMIT = 10"),
        line(6, 6, "    if total > LIMIT:"),
        line(7, 6, "        result = total - 50"),
    ];
    let classes =
        deleted_guard_classes_with("constant", new_source, DISCOUNT_TESTS, &[1], removed)?;
    assert_eq!(classes.len(), 1, "{classes:?}");
    assert_eq!(classes[0].1, ExposureClass::Exposed, "{classes:?}");
    Ok(())
}

#[test]
fn guard_names_only_parameters_is_a_closed_reading() {
    let params = vec!["total".to_string(), "vip".to_string()];
    assert!(guard_names_only_parameters("total > 1000 and vip", &params));
    assert!(guard_names_only_parameters("total.real > 1e3", &params));
    assert!(guard_names_only_parameters("total == 'LIMIT'", &params));
    assert!(guard_names_only_parameters("not (total is None)", &params));
    assert!(!guard_names_only_parameters("total > LIMIT", &params));
    assert!(!guard_names_only_parameters("other > 1", &params));
}

fn old_view_line(
    new_source: &str,
    old_source: &str,
    owner_name: &str,
    removed: &[ChangedLine],
    target: usize,
    paired: &[usize],
) -> Option<usize> {
    let file = Path::new("src/cart.py");
    let owners = super::owners_tests::extract_owners(file, new_source);
    let owner = owners.iter().find(|owner| owner.name == owner_name)?;
    let changed = ChangedFile {
        path: file.to_path_buf(),
        added_lines: Vec::new(),
        removed_lines: removed.to_vec(),
    };
    let target = removed.iter().find(|candidate| candidate.line == target)?;
    let paired: BTreeSet<usize> = paired.iter().copied().collect();
    old_guard_view(
        &changed,
        target,
        owner,
        Some(new_source),
        Some(old_source),
        &paired,
    )
    .map(|view| view.line)
}

// F1 (#11889): a removed block header is read at its first body line only
// when that body line is itself a deleted line no added line pairs with.
#[test]
fn deleted_guard_header_view_requires_an_unpaired_removed_body() {
    let new = "def f(total):\n    return total\n";
    let old = "def f(total):\n    if total > 1000:\n        total = total - 50\n    return total\n";
    let removed = [
        line(2, 2, "    if total > 1000:"),
        line(3, 2, "        total = total - 50"),
    ];
    // Whole block deleted: the header is read at its body line.
    assert_eq!(old_view_line(new, old, "f", &removed, 2, &[]), Some(3));
    // The body is kept (dedented) and pairs by content: no view.
    assert_eq!(old_view_line(new, old, "f", &removed, 2, &[3]), None);
    // A body line itself is read at its own line.
    assert_eq!(old_view_line(new, old, "f", &removed, 3, &[]), Some(3));
}

#[test]
fn deleted_guard_header_view_covers_elif_else_while_nested_methods_and_decorators() {
    for header in ["elif total > 5:", "else:", "while total > 5:"] {
        let new = "def f(total):\n    if total > 1:\n        total = 1\n    return total\n";
        let old = format!(
            "def f(total):\n    if total > 1:\n        total = 1\n    {header}\n        total = 2\n    return total\n"
        );
        let removed = [
            line(4, 4, &format!("    {header}")),
            line(5, 4, "        total = 2"),
        ];
        assert_eq!(
            old_view_line(new, &old, "f", &removed, 4, &[]),
            Some(5),
            "{header}"
        );
        assert_eq!(
            old_view_line(new, &old, "f", &removed, 4, &[5]),
            None,
            "{header}"
        );
    }
    // Nested: the inner header reads at its own body line.
    let new = "def f(total):\n    if total > 1:\n        pass\n    return total\n";
    let old = "def f(total):\n    if total > 1:\n        if total > 9:\n            total = 2\n        pass\n    return total\n";
    let removed = [
        line(3, 3, "        if total > 9:"),
        line(4, 3, "            total = 2"),
    ];
    assert_eq!(old_view_line(new, old, "f", &removed, 3, &[]), Some(4));
    // A method in a class and a decorated function resolve their own header.
    let new = "class Cart:\n    def m(self, total):\n        return total\n";
    let old = "class Cart:\n    def m(self, total):\n        if total > 1:\n            total = 2\n        return total\n";
    let removed = [
        line(3, 3, "        if total > 1:"),
        line(4, 3, "            total = 2"),
    ];
    assert_eq!(old_view_line(new, old, "m", &removed, 3, &[]), Some(4));
    let new = "@cache\ndef f(total):\n    return total\n";
    let old = "@cache\ndef f(total):\n    if total > 1:\n        total = 2\n    return total\n";
    let removed = [
        line(3, 3, "    if total > 1:"),
        line(4, 3, "        total = 2"),
    ];
    assert_eq!(old_view_line(new, old, "f", &removed, 3, &[]), Some(4));
}

const CLAMP_SRC: &str =
    "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";

fn stamps(finding: &Finding) -> Vec<&str> {
    finding
        .evidence
        .iter()
        .filter_map(|entry| entry.strip_prefix(crate::domain::RELATED_TEST_CHANGED_IN_DIFF_PREFIX))
        .collect()
}

/// #14027 production path: a pure deletion whose related test files include
/// an untouched first row and an edited later one stamps the edited row, and
/// the shared headline names it.
#[test]
fn deleted_line_finding_stamps_the_changed_related_test_and_leads_the_headline()
-> Result<(), String> {
    let test_a = "from src.cart import capped_total\n\n\ndef test_a():\n    assert capped_total([80, 50]) == 130\n";
    let test_z = "from src.cart import capped_total\n\n\ndef test_z():\n    assert capped_total([80, 50]) == 130\n";
    let findings = analyze_with_tests(
        "stamp-headline",
        CLAMP_SRC,
        &[("tests/test_a.py", test_a), ("tests/test_z.py", test_z)],
        &["tests/test_z.py"],
        &[],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    let deleted = findings
        .iter()
        .find(|finding| finding.source_currentness != SourceCurrentness::CandidateCurrent)
        .ok_or_else(|| format!("no deleted-line finding: {findings:?}"))?;
    assert_eq!(
        deleted.related_tests.first().map(|row| row.file.clone()),
        Some(PathBuf::from("tests/test_a.py")),
        "untouched file sorts first: {deleted:?}"
    );
    assert_eq!(stamps(deleted).len(), 1, "{deleted:?}");
    assert!(
        stamps(deleted)[0].starts_with("tests/test_z.py:"),
        "{deleted:?}"
    );
    assert_eq!(
        deleted.headline_related_test().map(|row| row.file.clone()),
        Some(PathBuf::from("tests/test_z.py"))
    );
    Ok(())
}

/// #14027 stamping unit: nothing when row 0 is already changed or nothing
/// matches; only exact-file rows are stamped.
#[test]
fn stamping_changed_related_rows_is_exact_and_skips_a_changed_first_row() -> Result<(), String> {
    let findings = analyze(
        "stamp-unit",
        CLAMP_SRC,
        &[],
        vec![line(6, 6, "    total = min(total, CAP)")],
    )?;
    let mut base = findings
        .into_iter()
        .find(|finding| !finding.related_tests.is_empty())
        .ok_or_else(|| "no finding with a related row".to_string())?;
    base.evidence.clear();
    let template = base.related_tests[0].clone();
    let row = |file: &str, line: usize| {
        let mut row = template.clone();
        row.file = PathBuf::from(file);
        row.line = line;
        row
    };
    base.related_tests = vec![
        row("tests/a.py", 1),
        row("tests/b.py", 2),
        row("tests/bb.py", 3),
    ];
    let changed = |files: &[&str]| files.iter().map(PathBuf::from).collect::<BTreeSet<_>>();

    let mut exact = base.clone();
    stamp_related_tests_changed_in_diff(&mut exact, &changed(&["tests/b.py"]), &BTreeSet::new());
    assert_eq!(stamps(&exact), vec!["tests/b.py:2"], "exact match only");

    let mut first_changed = base.clone();
    stamp_related_tests_changed_in_diff(
        &mut first_changed,
        &changed(&["tests/a.py", "tests/b.py"]),
        &BTreeSet::new(),
    );
    assert!(stamps(&first_changed).is_empty(), "row 0 already changed");

    let mut none = base.clone();
    stamp_related_tests_changed_in_diff(&mut none, &changed(&["tests/c.py"]), &BTreeSet::new());
    assert!(stamps(&none).is_empty(), "no related row changed");

    // #18140: a doctest prompt's row names the changed module holding it.
    // As the anchor it is not a changed test, so it neither suppresses the
    // edited test's mark nor is marked itself.
    let mut prompt_first = base.clone();
    prompt_first.related_tests[0].file = PathBuf::from("pkg/a.py");
    let prompts = BTreeSet::from([(PathBuf::from("pkg/a.py"), 1)]);
    stamp_related_tests_changed_in_diff(
        &mut prompt_first,
        &changed(&["pkg/a.py", "tests/b.py"]),
        &prompts,
    );
    assert_eq!(
        stamps(&prompt_first),
        vec!["tests/b.py:2"],
        "a docstring prompt in the changed module is not an edited test"
    );

    let mut empty = base.clone();
    stamp_related_tests_changed_in_diff(&mut empty, &BTreeSet::new(), &BTreeSet::new());
    assert!(stamps(&empty).is_empty(), "no changed files");

    // #14083 B5a: row 0 is in a changed file but cannot observe the change,
    // so the headline anchor is the untouched observing row 1. The skip reads
    // that anchor, not row 0, so changed observing row 2 is stamped and leads.
    let mut blind_first = base;
    blind_first.related_tests[0].miss = Some(crate::domain::RelatedTestMiss::NoCallPath);
    assert_eq!(
        blind_first.related_tests[1].observation_tier(),
        blind_first.related_tests[2].observation_tier(),
        "rows 1 and 2 share the anchor's tier"
    );
    assert!(
        blind_first.related_tests[0].observation_tier()
            < blind_first.related_tests[1].observation_tier(),
        "row 0 ranks below the anchor"
    );
    stamp_related_tests_changed_in_diff(
        &mut blind_first,
        &changed(&["tests/a.py", "tests/bb.py"]),
        &BTreeSet::new(),
    );
    assert_eq!(
        stamps(&blind_first),
        vec!["tests/a.py:1", "tests/bb.py:3"],
        "a changed row 0 below the anchor does not suppress the marks"
    );
    assert_eq!(
        blind_first
            .headline_related_test()
            .map(|row| row.file.clone()),
        Some(PathBuf::from("tests/bb.py")),
        "the changed row sharing the anchor's tier leads"
    );
    Ok(())
}

/// #13875: a deleted part of an implicitly concatenated message argument
/// changes the raised message. Inside the open bracket it is an argument, not
/// a docstring, so it is base-side evidence. Control: the same bare string as
/// its own statement outside brackets still leaves no record.
#[test]
fn deleted_string_argument_inside_brackets_is_base_side_evidence() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    raise ValueError(\n        \"items exceed the cap\"\n    )\n";
    let findings = analyze(
        "bracketed-string",
        source,
        &[],
        vec![line(7, 7, "        \" for this cart\"")],
    )?;
    assert_eq!(
        base_side_texts(&findings),
        vec!["\" for this cart\"".to_string()],
        "{findings:?}"
    );

    let statement =
        "CAP = 100\n\n\ndef capped_total(items):\n    total = sum(items)\n    return total\n";
    let findings = analyze(
        "standalone-string",
        statement,
        &[],
        vec![line(5, 5, "    \" for this cart\"")],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// #13875 through the whole adapter: a changed message string on a bracket
/// continuation line gets a candidate finding, while the same edit to a real
/// docstring stays quiet.
#[test]
fn changed_string_argument_inside_brackets_gets_a_finding() -> Result<(), String> {
    let source = "CAP = 100\n\n\ndef capped_total(items):\n    raise ValueError(\n        \"XXitems exceed the capXX\"\n    )\n";
    let findings = analyze(
        "changed-bracketed-string",
        source,
        &[6],
        vec![line(6, 6, "        \"items exceed the cap\"")],
    )?;
    assert!(
        findings.iter().any(|finding| {
            finding.source_currentness == SourceCurrentness::CandidateCurrent
                && finding.probe.location.line == 6
        }),
        "{findings:?}"
    );

    let docstring = "CAP = 100\n\n\ndef capped_total(items):\n    \"XXSum the items.XX\"\n    return sum(items)\n";
    let findings = analyze(
        "changed-docstring",
        docstring,
        &[5],
        vec![line(5, 5, "    \"Sum the items.\"")],
    )?;
    assert!(
        findings
            .iter()
            .all(|finding| finding.probe.location.line != 5),
        "{findings:?}"
    );
    Ok(())
}

/// #13875 review: a message string continuing `raise E(` is an error-path
/// change. A test that pins the function's return value with `==` and only
/// checks the exception type with `pytest.raises` does not observe the
/// message, so the finding must not claim `exposed` (isodate 17cb25eb,
/// `parse_datetime`). Control: the same string continuing `return (` is a
/// returned value that the exact assertion does observe.
#[test]
fn changed_raise_message_inside_brackets_is_not_exposed_by_a_return_assertion() -> Result<(), String>
{
    let test = "import pytest\nfrom src.cart import capped_total\n\n\ndef test_capped_total():\n    assert capped_total(1) == \"one\"\n    with pytest.raises(ValueError):\n        capped_total(0)\n";
    let raising = "def capped_total(items):\n    if not items:\n        raise ValueError(\n            \"XXno itemsXX\"\n        )\n    return \"one\"\n";
    let findings = analyze_with_test(
        "raise-message",
        raising,
        test,
        &[4],
        vec![line(4, 4, "            \"no items\"")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 4)
        .ok_or_else(|| format!("no finding on the message line: {findings:?}"))?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::ErrorPath,
        "{finding:?}"
    );
    assert_ne!(
        finding.class,
        crate::domain::ExposureClass::Exposed,
        "a type-only raises check does not observe the message: {finding:?}"
    );

    let returning = "def capped_total(items):\n    return (\n        \"XXoneXX\"\n    )\n";
    let findings = analyze_with_test(
        "return-string",
        returning,
        test,
        &[3],
        vec![line(3, 3, "        \"one\"")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 3)
        .ok_or_else(|| format!("no finding on the returned string: {findings:?}"))?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::ReturnValue,
        "{finding:?}"
    );
    Ok(())
}

/// #16018: a literal keyword argument on a continuation line of a bracketed
/// call takes the call's shape, as the same call has on one line. A changed
/// `stacklevel=` of a statement-level `warnings.warn(` is a side effect the
/// return assertion does not observe, so it is not `exposed` (werkzeug
/// `Response.get_wsgi_headers`).
#[test]
fn literal_keyword_argument_line_takes_the_call_shape() -> Result<(), String> {
    let test = "from src.cart import headers\n\n\ndef test_headers():\n    assert headers(\"x\") == {\"a\": \"x\"}\n";
    let warning = "import warnings\n\n\ndef headers(env):\n    warnings.warn(\n        \"deprecated\",\n        DeprecationWarning,\n        stacklevel=3,\n    )\n    return {\"a\": env}\n";
    let findings = analyze_with_test(
        "warn-stacklevel",
        warning,
        test,
        &[8],
        vec![line(8, 8, "        stacklevel=2,")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 8)
        .ok_or_else(|| format!("no finding on the keyword line: {findings:?}"))?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::SideEffect,
        "{finding:?}"
    );
    assert_ne!(
        finding.class,
        crate::domain::ExposureClass::Exposed,
        "a return assertion does not observe a warning argument: {finding:?}"
    );

    // Control: the same keyword line continuing `return build(` is part of
    // the returned value.
    let returning = "def build(limit):\n    return {\"a\": limit}\n\n\ndef headers(env):\n    return build(\n        limit=3,\n    )\n";
    let findings = analyze_with_test(
        "return-keyword",
        returning,
        test,
        &[7],
        vec![line(7, 7, "        limit=2,")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 7)
        .ok_or_else(|| format!("no finding on the returned keyword: {findings:?}"))?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::ReturnValue,
        "{finding:?}"
    );

    // Comments on the call's own lines, including after the closing `)`, do
    // not hide the call.
    let commented = "import warnings\n\n\ndef headers(env):\n    warnings.warn(  # old API\n        \"deprecated\",\n        DeprecationWarning,\n        stacklevel=3,  # caller's caller\n    )  # removed in 2.0\n    return {\"a\": env}\n";
    let findings = analyze_with_test(
        "warn-commented",
        commented,
        test,
        &[8],
        vec![line(8, 8, "        stacklevel=2,  # caller's caller")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 8)
        .ok_or_else(|| format!("commented: no finding: {findings:?}"))?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::SideEffect,
        "commented: {finding:?}"
    );
    assert_ne!(
        finding.class,
        crate::domain::ExposureClass::Exposed,
        "commented: {finding:?}"
    );

    // A parameter default in a `def` header is not a call argument: another
    // default's imported call does not put an import limit on it.
    let defaults = "import os\n\n\ndef headers(\n    env,\n    limit=3,\n    base=os.getcwd(),\n):\n    return {\"a\": env, \"limit\": limit}\n";
    let pinned = "from src.cart import headers\n\n\ndef test_headers():\n    assert headers(\"x\") == {\"a\": \"x\", \"limit\": 3}\n";
    let findings = analyze_with_test(
        "def-default",
        defaults,
        pinned,
        &[6],
        vec![line(6, 6, "    limit=2,")],
    )?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.line == 6)
        .ok_or_else(|| format!("def default: no finding: {findings:?}"))?;
    assert_ne!(
        finding.static_limit_kind,
        Some(crate::domain::StaticLimitKind::MissingImportGraph),
        "def default: {finding:?}"
    );

    // A keyword whose value is not a literal (`stacklevel=level`) or that
    // carries a comparison (`strict=level > 2`) keeps the line's own shape.
    for (label, new, old) in [
        (
            "name value",
            "        stacklevel=level,",
            "        stacklevel=depth,",
        ),
        (
            "comparison",
            "        stacklevel=level > 2,",
            "        stacklevel=level > 1,",
        ),
    ] {
        let source = format!(
            "import warnings\n\n\ndef headers(env, level=2, depth=2):\n    warnings.warn(\n        \"deprecated\",\n        DeprecationWarning,\n{new}\n    )\n    return {{\"a\": env}}\n"
        );
        let findings = analyze_with_test(label, &source, test, &[8], vec![line(8, 8, old)])?;
        let finding = findings
            .iter()
            .find(|finding| finding.probe.location.line == 8)
            .ok_or_else(|| format!("{label}: no finding: {findings:?}"))?;
        assert_eq!(
            finding.probe.family,
            crate::domain::ProbeFamily::Predicate,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

const TO_BOOL_LINES: &str = "def to_bool(val):\n    if val in (\n        True,\n        \"yes\",\n        \"on\",\n    ):\n        return True\n    return False\n";

fn to_bool_test(cases: &str) -> String {
    format!(
        "import pytest\n\nfrom src.cart import to_bool\n\n\n@pytest.mark.parametrize(\"val\", [{cases}])\ndef test_truthy(val):\n    assert to_bool(val) == True\n"
    )
}

/// #15632: deleting the `"y",` line of a multi-line membership display is a
/// removed-only line. It credits `exposed` only when a strong row passes
/// `"y"`.
#[test]
fn a_deleted_membership_member_line_needs_a_row_on_the_member() -> Result<(), String> {
    for (label, cases, expected) in [
        (
            "membership-missed",
            "\"yes\", \"on\"",
            crate::domain::ExposureClass::WeaklyExposed,
        ),
        (
            "membership-hit",
            "\"yes\", \"y\"",
            crate::domain::ExposureClass::Exposed,
        ),
    ] {
        let findings = analyze_with_test(
            label,
            TO_BOOL_LINES,
            &to_bool_test(cases),
            &[],
            vec![line(5, 5, "        \"y\",")],
        )?;
        let finding = findings
            .iter()
            .find(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
            .ok_or_else(|| format!("no base-side record for the deleted member: {findings:?}"))?;
        assert_eq!(finding.class, expected, "{label}: {finding:?}");
    }
    Ok(())
}

/// #15632: deleting two adjacent member lines (`"y",` and `"on",`) arrives
/// as one removed line plus a fragment. Rows that pass both removed members
/// keep `exposed`; a row on only one of them does not.
#[test]
fn deleting_two_adjacent_membership_member_lines_needs_a_row_on_each() -> Result<(), String> {
    let source = "def to_bool(val):\n    if val in (\n        True,\n        \"yes\",\n    ):\n        return True\n    return False\n";
    for (label, cases, expected) in [
        (
            "membership-run-missed",
            "\"yes\", \"y\"",
            crate::domain::ExposureClass::WeaklyExposed,
        ),
        (
            "membership-run-hit",
            "\"yes\", \"y\", \"on\"",
            crate::domain::ExposureClass::Exposed,
        ),
    ] {
        let findings = analyze_with_test(
            label,
            source,
            &to_bool_test(cases),
            &[],
            vec![line(5, 5, "        \"y\","), line(6, 5, "        \"on\",")],
        )?;
        let finding = findings
            .iter()
            .find(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
            .ok_or_else(|| format!("no base-side record for the deleted members: {findings:?}"))?;
        assert_eq!(finding.class, expected, "{label}: {finding:?}");
    }
    Ok(())
}

#[test]
fn changed_string_after_explicit_join_matches_parenthesized_value() -> Result<(), String> {
    let shape = |first: &str, close: &str, original: &str| {
        let source =
            format!("def capped_total(items):\n    {first}\n        \" the payload!\"\n{close}");
        let test = format!(
            "from src.cart import capped_total\n\ndef test_message():\n    assert capped_total([1]) == {original:?}\n"
        );
        let findings = analyze_with_test(
            "changed-continuation",
            &source,
            &test,
            &[3],
            vec![line(3, 3, "        \" the payload\"")],
        )?;
        let finding = findings
            .into_iter()
            .find(|f| {
                f.source_currentness == SourceCurrentness::CandidateCurrent
                    && f.probe.location.line == 3
            })
            .ok_or_else(|| format!("no candidate finding on line 3 of {source}"))?;
        Ok::<_, String>((finding.probe.family, finding.class, finding.related_tests))
    };
    let returned = shape("return (", "    )\n", " the payload")?;
    assert_eq!(returned.0, crate::domain::ProbeFamily::ReturnValue);
    assert_eq!(shape("return\\", "", " the payload")?, returned);

    assert!(
        !returned.2.is_empty(),
        "the control must select an assertion"
    );
    for first in ["if items: return \\", "marker = 1; return \\"] {
        assert_eq!(shape(first, "", " the payload")?, returned);
    }

    // Both assignment spellings must report the suffix. Their right-hand
    // sides go through the existing classifier for the enclosing statement.
    for (first, close) in [
        ("msg = \"Could not load\" \\", "    return msg\n"),
        ("msg = (\"Could not load\"", "    )\n    return msg\n"),
    ] {
        shape(first, close, "Could not load the payload")?;
    }
    // A lambda colon still belongs to the expression producing the string.
    shape("msg = lambda: \\", "    return msg()\n", " the payload")?;
    Ok(())
}

#[test]
fn deleted_string_after_explicit_join_is_base_side_evidence() -> Result<(), String> {
    // The unchanged blank line ends the continued assignment after deletion.
    let source = "def capped_total(items):\n    msg = \"Could not load\" \\\n\n    return msg\n";
    let findings = analyze(
        "explicit-deletion",
        source,
        &[],
        vec![line(3, 3, "        \" the payload\"")],
    )?;
    assert_base_side_shape(&findings, "\" the payload\"")
}

#[test]
fn explicit_join_lookalikes_and_standalone_strings_stay_quiet() -> Result<(), String> {
    for preceding in [
        "    # documentation \\",
        "    value = 1  # documentation \\",
        "    msg = \"literal \\\\\"",
        "    \"first part\" \\",
        "    value = 1; \"first part\" \\",
        "    if items: \"first part\" \\",
        "    if lambda: items: \"first part\" \\",
    ] {
        let source =
            format!("def capped_total(items):\n{preceding}\n    \"new text\"\n    return items\n");
        let findings = analyze(
            "quiet-string",
            &source,
            &[3],
            vec![line(3, 3, "    \"old text\"")],
        )?;
        assert!(findings.is_empty(), "{source}: {findings:?}");
    }
    Ok(())
}

const CAP_TEST_PY: &str = "from src.cart import capped_total\n\n\ndef test_capped_total_stops_at_the_cap():\n    assert capped_total(150, 100) == 100\n    assert capped_total(50, 100) == 50\n";

/// Order-free comparison: the adapter's finding order is not the claim.
fn sorted(mut texts: Vec<String>) -> Vec<String> {
    texts.sort();
    texts
}

/// The candidate-side findings as (line, trimmed expression).
fn candidate_side(findings: &[Finding]) -> Vec<(usize, String)> {
    findings
        .iter()
        .filter(|finding| finding.source_currentness == SourceCurrentness::CandidateCurrent)
        .map(|finding| {
            (
                finding.probe.location.line,
                finding.probe.expression.trim().to_string(),
            )
        })
        .collect()
}

/// Code replaced by a comment was deleted. The diff pairs the comment with
/// the removed guard; reading the pair as an edit reported the comment text
/// as a changed predicate and graded it `exposed` (click f67c2bb replay).
/// The guard and its body are base-side records naming the removed code, as
/// they are when nothing is added, and the comment is no finding at all.
#[test]
fn code_replaced_by_a_comment_is_base_side_evidence_naming_the_code() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    result = total\n    # The cap moved to the caller.\n\n    return result\n";
    let removed = || {
        vec![
            line(3, 3, "    if total > cap:"),
            line(4, 3, "        result = cap"),
        ]
    };
    let findings = analyze_with_test("comment-for-code", source, CAP_TEST_PY, &[3], removed())?;
    assert_eq!(candidate_side(&findings), Vec::new(), "{findings:?}");
    assert_eq!(
        sorted(base_side_texts(&findings)),
        vec!["if total > cap:".to_string(), "result = cap".to_string()],
        "{findings:?}"
    );
    assert_base_side_shape(&findings, "if total > cap:")?;
    // The same deletion with no comment added reads the same.
    let bare = "def capped_total(total, cap):\n    result = total\n\n    return result\n";
    let pure = analyze_with_test("comment-for-code-pure", bare, CAP_TEST_PY, &[], removed())?;
    let classes = |findings: &[Finding]| {
        sorted(
            findings
                .iter()
                .map(|finding| {
                    format!("{} => {:?}", finding.probe.expression.trim(), finding.class)
                })
                .collect(),
        )
    };
    assert_eq!(classes(&findings), classes(&pure));
    Ok(())
}

/// A blank line and a comment beside an added import hold no code either.
#[test]
fn code_replaced_by_a_comment_and_an_import_is_base_side_evidence() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    result = total\n    # Imported late.\n    import textwrap\n\n    return result\n";
    let findings = analyze_with_test(
        "comment-and-import-for-code",
        source,
        CAP_TEST_PY,
        &[3, 4],
        vec![
            line(3, 3, "    if total > cap:"),
            line(4, 3, "        result = cap"),
        ],
    )?;
    assert_eq!(candidate_side(&findings), Vec::new(), "{findings:?}");
    assert_eq!(
        sorted(base_side_texts(&findings)),
        vec!["if total > cap:".to_string(), "result = cap".to_string()],
        "{findings:?}"
    );
    Ok(())
}

/// A comment that opens an added run with code replaces nothing either
/// (#16011). The diff pairs it with the first removed line by coordinate;
/// keeping that pair hid the removed line, since a comment inside a run with
/// code carries no probe, so the deletion had no record at all.
#[test]
fn code_beside_a_comment_in_a_run_with_code_keeps_its_base_side_record() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    result = total\n    # Clamp below as well.\n    result = max(result, 0)\n    return result\n";
    let findings = analyze_with_test(
        "comment-in-code-run",
        source,
        CAP_TEST_PY,
        &[3, 4],
        vec![
            line(3, 3, "    if total > cap:"),
            line(4, 3, "        result = cap"),
        ],
    )?;
    assert!(
        candidate_side(&findings)
            .iter()
            .all(|(_, text)| !text.starts_with('#')),
        "{findings:?}"
    );
    assert!(
        base_side_texts(&findings).contains(&"if total > cap:".to_string()),
        "{findings:?}"
    );
    Ok(())
}

/// A removed statement folded into the run's code was rewritten, not
/// deleted, so the comment beside that code keeps its pairing (#16011).
#[test]
fn statement_folded_into_code_beside_a_comment_has_no_base_side_record() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    # one clamp for both ends\n    return max(min(total, cap), 0)\n";
    let findings = analyze_with_test(
        "comment-beside-folded-code",
        source,
        CAP_TEST_PY,
        &[2, 3],
        vec![
            line(2, 2, "    total = min(total, cap)"),
            line(3, 2, "    return max(total, 0)"),
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A comment that replaces a removed import in a run with no code holds no
/// code either, so it pairs with nothing and is no finding (#16011 review).
#[test]
fn comment_replacing_a_removed_import_is_no_finding() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    # Loaded at module level now.\n    return min(total, cap)\n";
    let findings = analyze_with_test(
        "comment-for-import",
        source,
        CAP_TEST_PY,
        &[2],
        vec![line(2, 2, "    import textwrap")],
    )?;
    // A removed import records nothing, and the comment is no finding.
    assert_eq!(findings.len(), 0, "{findings:?}");
    Ok(())
}

/// A lone closing bracket in the run is structure, not rewritten code, so
/// it does not keep a comment's pair alive (#16011 review).
#[test]
fn lone_closer_beside_a_comment_does_not_hide_a_deleted_argument() -> Result<(), String> {
    let source = "def capped_total(total, cap, rebate):\n    return calculate(\n        total,\n        # Use the service default.\n        discount=compute_discount(rebate),\n    )\n";
    let findings = analyze_with_test(
        "comment-with-closer",
        source,
        CAP_TEST_PY,
        &[4, 5, 6],
        vec![
            line(4, 4, "        priority=cap,"),
            line(5, 4, "        discount=compute_discount(total))"),
        ],
    )?;
    assert!(
        base_side_texts(&findings).contains(&"priority=cap,".to_string()),
        "{findings:?}"
    );
    Ok(())
}

/// Names inside a string are text: a removed guard whose expression only
/// survives inside a string literal was deleted (#16011 review).
#[test]
fn guard_named_only_inside_a_string_is_deleted() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    # The cap moved to the caller.\n    log(\"total > cap\")\n    return total\n";
    let findings = analyze_with_test(
        "comment-with-string",
        source,
        CAP_TEST_PY,
        &[2, 3],
        vec![
            line(2, 2, "    if total > cap:"),
            line(3, 2, "        total = log(cap)"),
        ],
    )?;
    assert!(
        base_side_texts(&findings).contains(&"if total > cap:".to_string()),
        "{findings:?}"
    );
    Ok(())
}

/// A `#` line inside a multi-line string is content. It replaced the old
/// content line, so the pair stays an edit on the candidate side.
#[test]
fn hash_line_inside_a_multi_line_string_keeps_its_pairing() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    note = \"\"\"\n    # capped\n    \"\"\"\n    return min(total, cap), note\n";
    let findings = analyze_with_test(
        "hash-in-string",
        source,
        CAP_TEST_PY,
        &[3],
        vec![line(3, 3, "    uncapped")],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    assert_eq!(
        candidate_side(&findings),
        vec![(3, "# capped".to_string())],
        "{findings:?}"
    );
    Ok(())
}

/// The continuation rows of a parenthesized import are part of the import,
/// so a comment and a wrapped import that replace code hold no code.
#[test]
fn code_replaced_by_a_comment_and_a_wrapped_import_is_base_side_evidence() -> Result<(), String> {
    let source = "def capped_total(total, cap):\n    result = total\n    # Loaded late.\n    from textwrap import (\n        dedent,\n    )\n    return result\n";
    let removed = || {
        vec![
            line(3, 3, "    if total > cap:"),
            line(4, 3, "        result = cap"),
            line(5, 3, "    if result < 0:"),
            line(6, 3, "        result = 0"),
        ]
    };
    let findings = analyze_with_test(
        "comment-and-wrapped-import-for-code",
        source,
        CAP_TEST_PY,
        &[3, 4, 5, 6],
        removed(),
    )?;
    assert_eq!(candidate_side(&findings), Vec::new(), "{findings:?}");
    // The same deletion with nothing added records the same removed code.
    let bare = "def capped_total(total, cap):\n    result = total\n    return result\n";
    let pure = analyze_with_test("wrapped-import-pure", bare, CAP_TEST_PY, &[], removed())?;
    assert_eq!(
        sorted(base_side_texts(&findings)),
        sorted(base_side_texts(&pure)),
        "{findings:?}"
    );
    assert!(
        base_side_texts(&findings).contains(&"if total > cap:".to_string()),
        "{findings:?}"
    );
    Ok(())
}

/// A continuation row of a wrapped import that replaces one re-points a
/// name: the pair stays an edit and the old row is no deletion.
#[test]
fn wrapped_import_row_replacing_a_row_keeps_its_pairing() -> Result<(), String> {
    let source = "from textwrap import (\n    indent,\n)\n\n\ndef capped_total(total, cap):\n    return min(total, cap)\n";
    let findings = analyze_with_test(
        "wrapped-import-row-edit",
        source,
        CAP_TEST_PY,
        &[2],
        vec![line(2, 2, "    dedent,")],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// #22550: the two multiline-string readers lexed the whole file again for
/// each changed line. Only a line that a multiline string holds needs them.
#[test]
fn changed_lines_outside_a_string_do_not_scan_the_file_again() -> Result<(), String> {
    let scans = |rows: usize| -> Result<usize, String> {
        let mut source = String::from("def capped_total(prices):\n    total = 0\n");
        let mut removed = Vec::new();
        for row in 0..rows {
            let number = row + 3;
            source.push_str(&format!("    if total >= {row}: total += 1\n"));
            removed.push(line(
                number,
                3,
                &format!("    if total > {row}: total += 1"),
            ));
        }
        source.push_str("    return total\n");
        let added: Vec<usize> = (3..3 + rows).collect();
        let before = super::no_behavior::STRING_LINE_SCANS.get();
        let findings = analyze("string-scans", &source, &added, removed)?;
        assert!(findings.len() >= rows, "{} findings", findings.len());
        Ok(super::no_behavior::STRING_LINE_SCANS.get() - before)
    };
    let few = scans(4)?;
    assert!(few > 0, "the adapter must run on this thread");
    assert_eq!(few, scans(40)?);
    Ok(())
}
