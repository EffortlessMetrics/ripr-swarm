//! A key-level edit of a one-line returned literal (a key added, removed or
//! renamed, or a spread member changed) is not witnessed by a read of a field
//! it leaves alone (#18007, RIPR-SPEC-0243 rule 24).
use super::*;

fn key_change(old: &str, new: &str) -> Option<(Vec<String>, Vec<String>)> {
    ts_object_key_change(Some(old), new).map(|change| (change.untouched, change.touched))
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn key_level_edits_name_the_fields_they_leave_alone() {
    let old = "  return { retries: n, mode: \"slow\" };";
    for (label, new, untouched, touched) in [
        (
            "added",
            "  return { retries: n, mode: \"slow\", timeout: 5 };",
            &["retries", "mode"][..],
            &["timeout"][..],
        ),
        (
            "removed",
            "  return { retries: n };",
            &["retries"],
            &["mode"],
        ),
        (
            "renamed",
            "  return { retries: n, kind: \"slow\" };",
            &["retries"],
            &["mode", "kind"],
        ),
        (
            "spread-before",
            "  return { ...extra, retries: n, mode: \"slow\" };",
            &["retries", "mode"],
            &[],
        ),
        (
            "shorthand",
            "  return { retries: n, mode: \"slow\", n };",
            &["retries", "mode"],
            &["n"],
        ),
    ] {
        assert_eq!(
            key_change(old, new),
            Some((strings(untouched), strings(touched))),
            "{label}"
        );
    }
    // A field that moves in front of an unchanged spread may now be
    // overridden by it, so it is not left alone.
    assert_eq!(
        key_change(
            "  return { ...extra, retries: n, mode: \"slow\" };",
            "  return { retries: n, ...extra, mode: \"slow\", timeout: 5 };"
        ),
        Some((strings(&["mode"]), strings(&["retries", "timeout"]))),
        "moved-before-spread"
    );
    // With two spreads, a field that moves across the first one is touched
    // even though it stays before the last: with `a = { k: 9 }` the first
    // literal yields `k === 1` and the second `k === 9`.
    assert_eq!(
        key_change(
            "  return { ...a, k: 1, ...b };",
            "  return { k: 1, ...a, ...b, added: 0 };"
        ),
        None,
        "moved-across-first-of-two-spreads"
    );
    // A field before both unchanged spreads in both literals keeps its place
    // in the override order and is left alone.
    assert_eq!(
        key_change(
            "  return { k: 1, ...a, ...b };",
            "  return { k: 1, ...a, ...b, added: 0 };"
        ),
        Some((strings(&["k"]), strings(&["added"]))),
        "before-both-spreads"
    );
}

#[test]
fn edits_without_a_provably_untouched_field_are_not_key_changes() {
    let old = "  return { retries: n, mode: \"slow\" };";
    for new in [
        // A value-only edit is the multi-value rule's shape.
        "  return { retries: n, mode: \"fast\" };",
        // A spread after every field may override all of them.
        "  return { retries: n, mode: \"slow\", ...extra };",
        // Every field moved.
        "  return { tries: n };",
        // A repeated key.
        "  return { retries: n, mode: \"slow\", retries: 2 };",
        // Not one returned literal.
        "  return build({ retries: n });",
        "  const value = { retries: n, timeout: 5 };",
    ] {
        assert_eq!(key_change(old, new), None, "{new}");
    }
    assert_eq!(ts_object_key_change(None, old), None);
}

fn settings_finding(label: &str, new: &str, assertion: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let owner =
        format!("export function settings(n: number, extra: object = {{}}) {{\n{new}\n}}\n");
    let test = format!(
        "import {{ test, expect }} from 'vitest';\nimport {{ settings }} from '../src/s';\ntest('settings', () => {{\n  {assertion}\n}});\n"
    );
    ts_write_file(&root.join("src/s.ts"), &owner)?;
    ts_write_file(&root.join("tests/s.test.ts"), &test)?;
    let mut changed = changed_with_lines("src/s.ts", &[(2, new)]);
    changed.removed_lines = vec![crate::analysis::diff::ChangedLine {
        line: 2,
        text: "  return { retries: n, mode: \"slow\" };".to_string(),
        new_side_line: 2,
    }];
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: missing finding"))
}

#[test]
fn a_read_of_an_untouched_field_does_not_witness_a_key_level_edit() -> Result<(), String> {
    let sibling = "expect(settings(1).retries).toBe(1);";
    for (label, new) in [
        (
            "key-added",
            "  return { retries: n, mode: \"slow\", timeout: 5 };",
        ),
        ("key-removed", "  return { retries: n };"),
        ("key-renamed", "  return { retries: n, kind: \"slow\" };"),
        (
            "spread-before",
            "  return { ...extra, retries: n, mode: \"slow\" };",
        ),
    ] {
        let finding = settings_finding(label, new, sibling)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_read_of_the_edited_key_or_the_whole_result_keeps_credit() -> Result<(), String> {
    for (label, new, assertion) in [
        (
            "added-key-read",
            "  return { retries: n, mode: \"slow\", timeout: 5 };",
            "expect(settings(1).timeout).toBe(5);",
        ),
        (
            "renamed-key-read",
            "  return { retries: n, kind: \"slow\" };",
            "expect(settings(1).kind).toBe(\"slow\");",
        ),
        (
            "whole-result",
            "  return { retries: n, mode: \"slow\", timeout: 5 };",
            "expect(settings(1)).toEqual({ retries: 1, mode: \"slow\", timeout: 5 });",
        ),
        (
            "spread-may-override",
            "  return { retries: n, mode: \"slow\", ...extra };",
            "expect(settings(1).retries).toBe(1);",
        ),
    ] {
        let finding = settings_finding(label, new, assertion)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
