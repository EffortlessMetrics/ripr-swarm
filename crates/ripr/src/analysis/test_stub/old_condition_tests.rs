#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
//! #21814: suggested inputs tell the changed condition from the old one.

use super::*;
use crate::analysis::seams::ExpectedSink;
use std::collections::BTreeSet;

/// The boundary seam for `condition` in `source`.
fn seam(source: &str, condition: &str) -> Result<RepoSeam, String> {
    let offset = source
        .find(condition)
        .ok_or_else(|| format!("source has `{condition}`"))?;
    Ok(RepoSeam::new(
        "src/lib.rs",
        "owner",
        SeamKind::PredicateBoundary,
        offset,
        source[..offset].matches('\n').count() + 1,
        condition,
        RequiredDiscriminator::BoundaryValue {
            description: condition.to_string(),
        },
        ExpectedSink::ReturnValue,
    ))
}

fn stub(source: &str, condition: &str, was: &str) -> Result<RustTestStub, String> {
    rust_test_stub_replacing(&seam(source, condition)?, None, source, None, Some(was))
        .map_err(|refusal| refusal.as_str().to_string())
}

fn holds(left: i64, op: &str, right: i64) -> bool {
    match op {
        "<" => left < right,
        "<=" => left <= right,
        ">" => left > right,
        ">=" => left >= right,
        "==" => left == right,
        _ => left != right,
    }
}

/// Every pair of comparisons, checked against the truth at each `u8` value: a
/// written input separates them, and a refusal means that none does.
#[test]
fn a_written_input_separates_the_conditions_whenever_one_exists() -> Result<(), String> {
    const OPS: [&str; 6] = ["<", "<=", ">", ">=", "==", "!="];
    let limits = [0i64, 1, 2, 9, 254, 255];
    let mut olds = vec![("true".to_string(), None), ("false".to_string(), None)];
    for op in OPS {
        for limit in limits {
            olds.push((format!("v {op} {limit}"), Some((op, limit))));
        }
    }
    let mut separated = 0;
    for op in OPS {
        for limit in limits {
            let new = format!("v {op} {limit}");
            let source = format!("pub fn owner(v: u8) -> bool {{\n    {new}\n}}\n");
            for (was, old) in &olds {
                if *was == new {
                    continue;
                }
                let differs = |value: i64| {
                    let before = old.map_or(was == "true", |(op, limit)| holds(value, op, limit));
                    holds(value, op, limit) != before
                };
                match stub(&source, &new, was) {
                    Ok(stub) => {
                        let value = stub
                            .derived_inputs
                            .first()
                            .and_then(|input| input.strip_prefix("v = "))
                            .and_then(|value| value.parse::<i64>().ok())
                            .ok_or_else(|| format!("{was} -> {new}: {:?}", stub.derived_inputs))?;
                        assert!(
                            (0..=255).contains(&value) && differs(value),
                            "{was} -> {new} suggests {value}"
                        );
                        separated += 1;
                    }
                    Err(refusal) => {
                        assert_eq!(refusal, "same_condition", "{was} -> {new}");
                        assert!(!(0..=255).any(differs), "{was} -> {new} was refused");
                    }
                }
            }
        }
    }
    assert!(separated > 1_000, "{separated}");
    Ok(())
}

#[test]
fn a_moved_limit_or_added_guard_changes_the_suggested_input() -> Result<(), String> {
    let int = |condition: &str| format!("pub fn owner(v: i64) -> bool {{\n    {condition}\n}}\n");
    let cases = [
        (int("11 <= v"), "11 <= v", "10 <= v", "v = 10", true),
        // The new boundary already separates these, so nothing changes.
        (int("v > 20"), "v > 20", "v > 10", "v = 20", false),
        (int("v > 20"), "v > 20", "v >= 20", "v = 20", false),
        (int("v < 0"), "v < 0", "false", "v = -1", true),
        (int("v <= 0"), "v <= 0", "false", "v = 0", false),
        (int("v < 9"), "v < 9", "true", "v = 9", false),
        (
            "const MAX: i64 = 11;\npub fn owner(v: i64) -> bool {\n    v >= MAX\n}\n".to_string(),
            "v >= MAX",
            "v >= 10",
            "v = MAX - 1",
            true,
        ),
        (
            // The other file's value is unknown, and a guard needs only a
            // value past it.
            "use crate::MAX;\npub fn owner(v: i64) -> bool {\n    v > MAX\n}\n".to_string(),
            "v > MAX",
            "false",
            "v = MAX + 1",
            true,
        ),
        (
            "pub fn owner(a: u32, b: u32) -> bool {\n    a < b\n}\n".to_string(),
            "a < b",
            "false",
            "a = 99, b = 100",
            true,
        ),
        (
            "pub fn owner(name: &str) -> bool {\n    name.len() >= 5\n}\n".to_string(),
            "name.len() >= 5",
            "name.len() >= 3",
            "name = \"xxxx\"",
            true,
        ),
    ];
    for (source, condition, was, inputs, needs_was) in cases {
        let stub = stub(&source, condition, was)?;
        assert_eq!(
            stub.derived_inputs.join(", "),
            inputs,
            "{was} -> {condition}"
        );
        assert_eq!(
            stub.replaced_condition.as_deref(),
            needs_was.then_some(was),
            "{was} -> {condition}"
        );
    }
    Ok(())
}

#[test]
fn the_expected_label_names_what_the_old_condition_returned() -> Result<(), String> {
    let source =
        "pub fn owner(v: i64) -> u8 {\n    if v >= 11 {\n        return 7;\n    }\n    9\n}\n";
    let moved = stub(source, "v >= 11", "v >= 10")?;
    assert!(
        moved.fill_ins[0].contains(
            "(the changed code returns 9; with the old `v >= 10` it returns 7; keep the intended one)"
        ),
        "{:?}",
        moved.fill_ins
    );
    let guard =
        "pub fn owner(v: i64) -> u8 {\n    if v < 0 {\n        return 7;\n    }\n    9\n}\n";
    let added = stub(guard, "v < 0", "false")?;
    assert!(
        added.fill_ins[0].contains(
            "(the changed code returns 7; without this condition it returns 9; keep the intended one)"
        ),
        "{:?}",
        added.fill_ins
    );
    Ok(())
}

/// An earlier guard hides the first separating value, so the next one is
/// tried; when every one returns the same, the stub is refused.
#[test]
fn an_input_the_function_answers_the_same_way_is_skipped() -> Result<(), String> {
    let source = "pub fn owner(v: i64) -> u8 {\n    if v == 0 {\n        return 7;\n    }\n    if v <= 0 {\n        return 7;\n    }\n    9\n}\n";
    let next = stub(source, "v <= 0", "false")?;
    assert_eq!(next.derived_inputs, ["v = -1"]);
    let same = "pub fn owner(v: i64) -> u8 {\n    if v < 0 {\n        return 9;\n    }\n    9\n}\n";
    assert_eq!(
        stub(same, "v < 0", "false"),
        Err("same_old_output".to_string())
    );
    Ok(())
}

/// Without a value to write, the label states the condition; it never falls
/// back to the new boundary.
#[test]
fn a_label_states_the_condition_when_no_value_can_be_written() -> Result<(), String> {
    let method = |condition: &str| {
        format!(
            "pub struct Queue {{ len: usize }}\nimpl Queue {{\n    pub fn owner(&self) -> bool {{\n        {condition}\n    }}\n}}\n"
        )
    };
    let cases = [
        (
            method("self.len > 5"),
            "self.len > 5",
            "self.len > 7",
            "set it so `subject.len == 6`",
        ),
        (
            method("self.len > 5"),
            "self.len > 5",
            "false",
            "set it so `subject.len > 5` is true",
        ),
        (
            "pub fn owner(v: f64) -> bool {\n    v > 2.5\n}\n".to_string(),
            "v > 2.5",
            "v > 1.5",
            "choose `v` so that `v > 2.5` and the old `v > 1.5` give different results",
        ),
        (
            "pub fn owner(a: bool, b: bool) -> bool {\n    a && b\n}\n".to_string(),
            "a && b",
            "a",
            "so that `a && b` and the old `a` give different results",
        ),
        (
            "pub fn owner(a: bool, b: bool) -> bool {\n    a && b\n}\n".to_string(),
            "a && b",
            "a || b",
            "exactly one of `a` and `b` is true",
        ),
    ];
    for (source, condition, was, label) in cases {
        let stub = stub(&source, condition, was)?;
        assert!(stub.derived_inputs.is_empty(), "{:?}", stub.derived_inputs);
        assert!(stub.fill_ins[0].contains(label), "{:?}", stub.fill_ins);
    }
    Ok(())
}

/// The old side of `condition` in `new`, where the diff added `added`,
/// removed `removed` and paired `before` with `after`.
fn side(
    new: &str,
    condition: &str,
    pair: Option<(&str, &str)>,
    added: &[usize],
    removed: &[(usize, &str)],
) -> Result<OldSide, String> {
    let added = added.iter().copied().collect::<BTreeSet<_>>();
    let removed = removed
        .iter()
        .map(|(line, text)| (*line, (*text).to_string()))
        .collect::<Vec<_>>();
    let change = ConditionChange {
        before: pair.map(|(before, _)| before),
        before_condition: None,
        after: pair.map(|(_, after)| after),
        constant: None,
        lines: Some((&added, &removed)),
    };
    Ok(old_side(change, &seam(new, condition)?, new))
}

fn was(text: &str) -> OldSide {
    OldSide::Was(text.to_string())
}

#[test]
fn a_changed_line_names_the_old_operand_in_the_same_place() -> Result<(), String> {
    let cases = [
        ("v >= 11", "v >= 10", "v >= 11", was("v >= 10")),
        ("v < 9", "a && v < 8", "a && v < 9", was("v < 8")),
        ("v < 9", "if a && !(v < 8) {", "a && !(v < 9)", was("v < 8")),
        ("v < 9", "a", "a && v < 9", was("true")),
        ("v < 9", "if a || b {", "a || b || v < 9", was("false")),
        // The changed operand is another one, or the pairing is not one to one.
        ("v < 9", "v < 9 && a", "v < 9 && b", OldSide::Unknown),
        ("v < 9", "a && b", "v < 9 && c", OldSide::Unknown),
        // The old line is a value the change put behind the condition.
        ("v < 9", "v * 2", "v < 9", OldSide::Unknown),
        ("v < 9", "helper(v)", "v < 9", OldSide::Unknown),
    ];
    for (condition, before, after, expected) in cases {
        let source = format!("pub fn owner(v: i64) -> bool {{\n    {after}\n}}\n");
        assert_eq!(
            side(&source, condition, Some((before, after)), &[2], &[])?,
            expected,
            "{before} -> {after}"
        );
    }
    Ok(())
}

#[test]
fn an_added_condition_was_false_unless_it_wraps_code_that_ran() -> Result<(), String> {
    let guard =
        "pub fn owner(v: i64) -> i64 {\n    if v < 0 {\n        return 0;\n    }\n    v * 2\n}\n";
    let wrapped = "pub fn owner(v: i64) -> i64 {\n    let mut t = 1;\n    if v < 0 {\n        t += v;\n    }\n    t\n}\n";
    let branch = "pub fn owner(v: i64) -> i64 {\n    if v < 0 {\n        0\n    } else {\n        v * 2\n    }\n}\n";
    let operand = "pub fn owner(v: i64, a: bool) -> i64 {\n    if a\n        && v < 0\n    {\n        return 0;\n    }\n    1\n}\n";
    let cases = [
        (guard, &[2, 3, 4][..], &[][..], was("false")),
        // The whole function is new: its boundary is the input to try.
        (guard, &[1, 2, 3, 4, 5, 6], &[], OldSide::NoOldCode),
        (
            guard,
            &[1, 2, 3, 4, 5, 6],
            &[(1, "pub fn owner(v: i64) -> i64 { v }")],
            OldSide::Unknown,
        ),
        // A removed condition may be this one's old form.
        (
            guard,
            &[2, 3, 4],
            &[(5, "    if v < 9 {")],
            OldSide::Unknown,
        ),
        // The comparison is old, so another line changed.
        (guard, &[3], &[], OldSide::Unknown),
        (wrapped, &[3, 5], &[], was("true")),
        (wrapped, &[3, 4, 5], &[(3, "    t += v;")], was("true")),
        (wrapped, &[3, 4, 5], &[], was("false")),
        (branch, &[2, 3, 4, 5, 6], &[(2, "    v * 2")], was("false")),
        // Neither branch shows which one ran before.
        (
            branch,
            &[2, 3, 4, 5, 6],
            &[(2, "    v * 3")],
            OldSide::Unknown,
        ),
        (operand, &[3], &[], was("true")),
        (operand, &[2, 3, 4, 5, 6], &[], was("false")),
    ];
    for (source, added, removed, expected) in cases {
        assert_eq!(
            side(source, "v < 0", None, added, removed)?,
            expected,
            "{source}\nadded {added:?} removed {removed:?}"
        );
    }
    // The old line paired with the new head is the code it now guards.
    let lines = [(2, "    v * 2".to_string())];
    let added = [2, 3, 4, 5, 6].into_iter().collect::<BTreeSet<_>>();
    let change = ConditionChange {
        before: Some("v * 2"),
        before_condition: None,
        after: Some("v < 0"),
        constant: None,
        lines: Some((&added, &lines)),
    };
    assert_eq!(
        old_side(change, &seam(branch, "v < 0")?, branch),
        was("false")
    );
    Ok(())
}

#[test]
fn a_changed_constant_names_the_old_limit() -> Result<(), String> {
    let source = "const MAX: i64 = 11;\npub fn owner(v: i64) -> bool {\n    v >= MAX\n}\n";
    let old = |before| {
        Ok::<_, String>(old_side(
            ConditionChange {
                before: Some(before),
                before_condition: None,
                after: Some("const MAX: i64 = 11;"),
                constant: Some("MAX"),
                lines: None,
            },
            &seam(source, "v >= MAX")?,
            source,
        ))
    };
    assert_eq!(old("const MAX: i64 = 10;")?, was("v >= 10"));
    assert_eq!(old("const MAX: i64 = limit();")?, OldSide::Unknown);
    assert_eq!(old("const MIN: i64 = 10;")?, OldSide::Unknown);
    Ok(())
}
