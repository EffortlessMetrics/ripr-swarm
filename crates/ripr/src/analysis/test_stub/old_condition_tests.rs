#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
//! #21814: suggested inputs tell the changed condition from the old one.

use super::*;
use crate::analysis::seams::ExpectedSink;
use crate::analysis_outcome::ChangedLineIndex;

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
            "name = \"xxx\"",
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
            "set it so `subject.len == 7`",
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

/// The diff from `old` to `new`: the lines between their common head and tail.
fn diff(path: &str, old: &str, new: &str) -> ChangedLineIndex {
    let (old, new) = (
        old.lines().collect::<Vec<_>>(),
        new.lines().collect::<Vec<_>>(),
    );
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut index = ChangedLineIndex::default();
    index.record(path.to_string(), head + 1..=new.len() - tail);
    index.record_removed_lines(
        path.to_string(),
        old[head..old.len() - tail]
            .iter()
            .map(|text| (head + 1, (*text).to_string())),
    );
    index
}

fn side_in(
    index: &ChangedLineIndex,
    constant: Option<(&str, &str)>,
    new: &str,
    condition: &str,
) -> Result<OldSide, String> {
    let change = ConditionChange {
        root: std::path::Path::new("/repo"),
        constant,
        diff: Some(index),
    };
    Ok(old_side(change, &seam(new, condition)?, new))
}

/// The old side of `condition` after `old` became `new`.
fn side(old: &str, new: &str, condition: &str) -> Result<OldSide, String> {
    side_in(&diff("src/lib.rs", old, new), None, new, condition)
}

fn was(text: &str) -> OldSide {
    OldSide::Was(text.to_string())
}

fn returns_bool(body: &str) -> String {
    format!("pub fn owner(v: i64, t: &str, a: bool, b: bool) -> bool {{\n    {body}\n}}\n")
}

fn returns_int(body: &str) -> String {
    format!("pub fn owner(v: i64) -> i64 {{\n{body}\n}}\n")
}

#[test]
fn a_changed_condition_names_the_old_one_in_the_same_place() -> Result<(), String> {
    let cases = [
        ("v >= 10", "v >= 11", "v >= 11", was("v >= 10")),
        ("a && v < 8", "a && v < 9", "v < 9", was("v < 8")),
        ("a && !(v < 8)", "a && !(v < 9)", "v < 9", was("v < 8")),
        ("a", "a && v < 9", "v < 9", was("true")),
        ("a", "v < 9 && a", "v < 9", was("true")),
        ("a", "a && !(v < 9)", "v < 9", was("false")),
        ("a || b", "a || b || v < 9", "v < 9", was("false")),
        ("a || b", "a && b", "a && b", was("a || b")),
        ("v < 9 && a", "v < 9", "v < 9", was("v < 9 && a")),
        // Another part of the line changed, alone or as well.
        ("v < 9 && a", "v < 9 && b", "v < 9", OldSide::Unknown),
        ("v < 8 && a", "v < 9 && b", "v < 9", OldSide::Unknown),
        ("v < 8 || a", "v < 9 && a", "v < 9", OldSide::Unknown),
        // Two spaces inside a string do not survive as a command argument.
        (
            "t == \"a  b\"",
            "t == \"a b\"",
            "t == \"a b\"",
            OldSide::Unknown,
        ),
        // Only the layout changed.
        ("v  <  9", "v < 9", "v < 9", OldSide::Unknown),
    ];
    for (old, new, condition, expected) in cases {
        assert_eq!(
            side(&returns_bool(old), &returns_bool(new), condition)?,
            expected,
            "{old} -> {new}"
        );
    }
    Ok(())
}

#[test]
fn an_added_condition_was_false_unless_it_wraps_code_that_ran() -> Result<(), String> {
    let cases = [
        (
            "    v * 2",
            "    if v < 0 {\n        return 0;\n    }\n    v * 2",
            was("false"),
        ),
        (
            "    let mut t = 1;\n    t += v;\n    t",
            "    let mut t = 1;\n    if v < 0 {\n        t += v;\n    }\n    t",
            was("true"),
        ),
        (
            "    v * 2",
            "    if v < 0 {\n        0\n    } else {\n        v * 2\n    }",
            was("false"),
        ),
        (
            "    v * 2",
            "    if v < 0 {\n        v * 2\n    } else {\n        0\n    }",
            was("true"),
        ),
        (
            "    v * 2",
            "    if !(v < 0) {\n        v * 2\n    } else {\n        0\n    }",
            was("false"),
        ),
        // One link of a chain.
        (
            "    if v > 9 {\n        1\n    } else {\n        2\n    }",
            "    if v > 9 {\n        1\n    } else if v < 0 {\n        3\n    } else {\n        2\n    }",
            was("false"),
        ),
        (
            "    if v > 9 {\n        return 1;\n    }\n    2",
            "    if v > 9 {\n        return 1;\n    } else if v < 0 {\n        return 3;\n    }\n    2",
            was("false"),
        ),
        (
            "    match v {\n        1 => 5,\n        _ => 6,\n    }",
            "    match v {\n        1 if v < 0 => 5,\n        _ => 6,\n    }",
            was("true"),
        ),
        (
            "    match v {\n        _ => 6,\n    }",
            "    match v {\n        _ if v < 0 => 5,\n        _ => 6,\n    }",
            was("false"),
        ),
        // Neither branch is the old code.
        (
            "    v * 3",
            "    if v < 0 {\n        0\n    } else {\n        v * 2\n    }",
            OldSide::Unknown,
        ),
        // Both branches are.
        (
            "    v",
            "    if v < 0 {\n        v\n    } else {\n        v\n    }",
            OldSide::Unknown,
        ),
        // Two guards added together: without one, the other still answers.
        (
            "    v",
            "    if v < 0 {\n        return 0;\n    }\n    if v < 9 {\n        return 9;\n    }\n    v",
            OldSide::Unknown,
        ),
        (
            "    v",
            "    if v < 0 {\n        return 0;\n    } else if v < 9 {\n        return 9;\n    }\n    v",
            OldSide::Unknown,
        ),
        // An added condition behind another added one.
        (
            "    v",
            "    if v < 9 {\n        if v < 0 {\n            return 0;\n        }\n    }\n    v",
            OldSide::Unknown,
        ),
    ];
    for (old, new, expected) in cases {
        assert_eq!(
            side(&returns_int(old), &returns_int(new), "v < 0")?,
            expected,
            "{old}\n->\n{new}"
        );
    }
    Ok(())
}

/// Each rewrite leaves the function doing the same at the value the two
/// conditions alone would suggest, so none names an old side.
#[test]
fn a_second_edit_in_the_function_leaves_the_old_side_unknown() -> Result<(), String> {
    let cases = [
        // Swapped branches.
        (
            "    if v >= 10 {\n        1\n    } else {\n        2\n    }",
            "    if v < 10 {\n        2\n    } else {\n        1\n    }",
            "v < 10",
        ),
        // A clamp written as a guard, beside the removed call and away from it.
        (
            "    v.max(0)",
            "    if v < 0 {\n        return 0;\n    }\n    v",
            "v < 0",
        ),
        (
            "    let w = v;\n    drop(w);\n    v.max(0)",
            "    if v < 0 {\n        return 0;\n    }\n    let w = v;\n    drop(w);\n    v",
            "v < 0",
        ),
        // A removed rebinding.
        (
            "    let v = v + 1;\n    i64::from(v > 10)",
            "    i64::from(v >= 10)",
            "v >= 10",
        ),
        // Two guards merged.
        (
            "    if v < 0 {\n        return 7;\n    }\n    if v == 0 {\n        return 7;\n    }\n    v",
            "    if v <= 0 {\n        return 7;\n    }\n    v",
            "v <= 0",
        ),
        // The body behind an unchanged condition.
        (
            "    if v > 10 { return 1; }\n    0",
            "    if v > 10 { return 2; }\n    0",
            "v > 10",
        ),
    ];
    for (old, new, condition) in cases {
        assert_eq!(
            side(&returns_int(old), &returns_int(new), condition)?,
            OldSide::Unknown,
            "{old}\n->\n{new}"
        );
    }
    Ok(())
}

#[test]
fn a_function_is_new_only_when_the_diff_removes_no_old_form_of_it() -> Result<(), String> {
    let new = returns_bool("v >= 11");
    let other = "pub fn other() {}\n";
    assert_eq!(side("", &new, "v >= 11")?, OldSide::NoOldCode);
    assert_eq!(
        side(other, &format!("{other}{new}"), "v >= 11")?,
        OldSide::NoOldCode
    );
    // Renamed in this file.
    let renamed = returns_bool("v >= 10").replace("owner", "older");
    assert_eq!(side(&renamed, &new, "v >= 11")?, OldSide::Unknown);
    // Its `impl` was renamed, with the `fn` line unchanged.
    let method = |ty: &str, limit: &str| {
        format!(
            "pub struct A;\npub struct B;\nimpl {ty} {{\n    pub fn owner(v: i64) -> bool {{\n        v >= {limit}\n    }}\n}}\n"
        )
    };
    let index = diff("src/lib.rs", &method("A", "10"), &method("B", "11"));
    assert_eq!(
        side_in(&index, None, &method("B", "11"), "v >= 11")?,
        OldSide::Unknown
    );
    // Moved here from another file.
    let mut moved = diff("src/lib.rs", "", &new);
    moved.record_removed_lines(
        "src/old.rs".to_string(),
        [(1, "pub fn owner(v: i64) -> bool {".to_string())],
    );
    assert_eq!(side_in(&moved, None, &new, "v >= 11")?, OldSide::Unknown);
    // Two functions of that name in one place.
    let twins = format!("#[cfg(unix)]\n{new}#[cfg(windows)]\n{new}");
    let before = twins.replacen("v >= 11", "v >= 10", 1);
    assert_eq!(side(&before, &twins, "v >= 11")?, OldSide::Unknown);
    // The diff is not at hand.
    let change = ConditionChange {
        root: std::path::Path::new("/repo"),
        constant: None,
        diff: None,
    };
    assert_eq!(
        old_side(change, &seam(&new, "v >= 11")?, &new),
        OldSide::Unknown
    );
    Ok(())
}

#[test]
fn a_changed_constant_names_the_old_limit() -> Result<(), String> {
    let source = |max: &str, condition: &str| {
        format!("const MAX: i64 = {max};\npub fn owner(v: i64) -> bool {{\n    {condition}\n}}\n")
    };
    let new = source("11", "v >= MAX");
    let old = |max: &str, condition: &str, name: &str| {
        let before = format!("const {name}: i64 = {max};");
        side_in(
            &diff("src/lib.rs", &source(max, condition), &new),
            Some(("MAX", &before)),
            &new,
            "v >= MAX",
        )
    };
    assert_eq!(old("10", "v >= MAX", "MAX")?, was("v >= 10"));
    assert_eq!(old("limit()", "v >= MAX", "MAX")?, OldSide::Unknown);
    assert_eq!(old("10", "v >= MAX", "MIN")?, OldSide::Unknown);
    // The function returns the constant too, or one made of it, so its old
    // value decides more than the condition.
    for (extra, result) in [("", "MAX"), ("const TWICE: i64 = MAX * 2;\n", "TWICE")] {
        let capped = |max: &str| {
            format!(
                "const MAX: i64 = {max};\n{extra}pub fn owner(v: i64) -> i64 {{\n    if v >= MAX {{\n        return {result};\n    }}\n    v\n}}\n"
            )
        };
        let side = side_in(
            &diff("src/lib.rs", &capped("10"), &capped("11")),
            Some(("MAX", "const MAX: i64 = 10;")),
            &capped("11"),
            "v >= MAX",
        )?;
        assert_eq!(side, OldSide::Unknown, "{result}");
    }
    // The operator moved with the constant: `v > 10` is `v >= 11`.
    assert_eq!(old("10", "v > MAX", "MAX")?, OldSide::Unknown);
    assert_eq!(
        side(&source("10", "v > MAX"), &new, "v >= MAX")?,
        OldSide::Unknown
    );
    // So it is when the constant sits in another file.
    let imported = "pub fn owner(v: i64) -> bool {\n    v >= MAX\n}\n";
    let mut index = diff("src/lib.rs", &imported.replace(">=", ">"), imported);
    assert_eq!(side_in(&index, None, imported, "v >= MAX")?, was("v > MAX"));
    let renamed = format!(
        "use crate::limits::MAX as CAP;\n{}",
        imported.replace("MAX", "CAP")
    );
    // The changed line of that declaration does not name the constant.
    let root = std::env::temp_dir().join(format!("ripr-old-limit-{}", std::process::id()));
    let limits = root.join("src/limits.rs");
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(&limits, "pub const MAX: i64 =\n    11;\n")
        .map_err(|error| error.to_string())?;
    index.record("src/limits.rs".to_string(), [2]);
    index.record_removed_lines("src/limits.rs".to_string(), [(2, "    10;".to_string())]);
    let change = ConditionChange {
        root: &root,
        constant: None,
        diff: Some(&index),
    };
    let side = old_side(change, &seam(imported, "v >= MAX")?, imported);
    let mut index = diff("src/lib.rs", &renamed.replace(">=", ">"), &renamed);
    index.record("src/limits.rs".to_string(), [2]);
    index.record_removed_lines("src/limits.rs".to_string(), [(2, "    10;".to_string())]);
    let change = ConditionChange {
        diff: Some(&index),
        ..change
    };
    let alias = old_side(change, &seam(&renamed, "v >= CAP")?, &renamed);
    // The other file declares it under another name.
    std::fs::write(
        &limits,
        "pub const TOP: i64 =\n    11;\npub use self::TOP as MAX;\n",
    )
    .map_err(|error| error.to_string())?;
    let source = format!("use crate::limits::MAX;\n{imported}");
    let mut index = diff("src/lib.rs", &source.replace(">=", ">"), &source);
    index.record("src/limits.rs".to_string(), [2]);
    index.record_removed_lines("src/limits.rs".to_string(), [(2, "    10;".to_string())]);
    let change = ConditionChange {
        diff: Some(&index),
        ..change
    };
    let exported = old_side(change, &seam(&source, "v >= MAX")?, &source);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(side, OldSide::Unknown);
    assert_eq!(alias, OldSide::Unknown);
    assert_eq!(exported, OldSide::Unknown);
    Ok(())
}

/// A constant can change without its own declaration doing so.
#[test]
fn a_constant_changed_out_of_sight_leaves_the_old_side_unknown() -> Result<(), String> {
    let owner = |op: &str| format!("pub fn owner(v: i64) -> bool {{\n    v {op} MAX\n}}\n");
    let same = "pub const MAX: i64 = 10;\n";
    let cases = [
        (same, same, was("v > MAX")),
        (
            "const BASE: i64 = 10;\nconst MAX: i64 = BASE;\n",
            "const BASE: i64 = 11;\nconst MAX: i64 = BASE;\n",
            OldSide::Unknown,
        ),
        (
            "const fn limit() -> i64 { 10 }\nconst MAX: i64 = limit();\n",
            "const fn limit() -> i64 { 11 }\nconst MAX: i64 = limit();\n",
            OldSide::Unknown,
        ),
        (
            "mod a { pub const MAX: i64 = 10; }\nmod b { pub const MAX: i64 = 11; }\nuse a::MAX;\n",
            "mod a { pub const MAX: i64 = 10; }\nmod b { pub const MAX: i64 = 11; }\nuse b::MAX;\n",
            OldSide::Unknown,
        ),
    ];
    for (old, new, expected) in cases {
        let new = format!("{new}{}", owner(">="));
        assert_eq!(
            side(&format!("{old}{}", owner(">")), &new, "v >= MAX")?,
            expected,
            "{new}"
        );
    }
    // A constant the body returns changed with the limit.
    let capped = |cap: &str, limit: &str| {
        format!(
            "const CAP: i64 = {cap};\npub fn owner(v: i64) -> i64 {{\n    if v >= {limit} {{\n        return CAP;\n    }}\n    v\n}}\n"
        )
    };
    assert_eq!(
        side(&capped("10", "10"), &capped("11", "11"), "v >= 11")?,
        OldSide::Unknown
    );
    Ok(())
}

/// The conditions differ at the boundary or beside it, but the results do not.
#[test]
fn an_input_where_both_versions_return_the_same_is_not_suggested() -> Result<(), String> {
    let refused = [
        (
            "    if v == 0 {\n        return 0;\n    }\n    v * 2",
            "v == 0",
        ),
        ("    if v == 0 {\n        return 0;\n    }\n    v", "v == 0"),
        (
            "    if v <= 5 {\n        return 7;\n    }\n    if v == 5 {\n        return 8;\n    }\n    9",
            "v == 5",
        ),
        (
            "    if v == 0 {\n        return 0;\n    }\n    v * 15 / 100",
            "v == 0",
        ),
        (
            "    if v == 0 {\n        return 0;\n    }\n    (v as i32 as i64) * 2",
            "v == 0",
        ),
        // An earlier branch answers first.
        (
            "    if v < 5 {\n        return v * 2;\n    }\n    if v < 0 {\n        return 0;\n    }\n    9",
            "v < 0",
        ),
        (
            "    if v < 5 {\n        return helper(v);\n    }\n    if v < 0 {\n        return 0;\n    }\n    9",
            "v < 0",
        ),
    ];
    for (body, condition) in refused {
        assert_eq!(
            stub(&returns_int(body), condition, "false")
                .err()
                .as_deref(),
            Some("same_old_output"),
            "{body}"
        );
    }
    // The result is the comparison itself, alone or inside another expression.
    for (body, input) in [("v >= 11", "v = 10"), ("(v >= 11) == a", "v = 10")] {
        let stub = stub(&returns_bool(body), "v >= 11", "v >= 10")?;
        assert!(
            stub.derived_inputs.contains(&input.to_string()),
            "{body}: {:?}",
            stub.derived_inputs
        );
    }
    let method = "pub struct Rate;\nimpl Rate {\n    pub fn owner(&self, v: i64) -> i64 {\n        if v < 100 {\n            return 0;\n        }\n        if v < 60 {\n            return 1;\n        }\n        v\n    }\n}\n";
    assert_eq!(
        stub(method, "v < 60", "v < 50").err().as_deref(),
        Some("same_old_output")
    );
    // The old code panics at the limit, so the results do differ.
    let underflow = "pub fn owner(v: u32) -> u32 {\n    if v == 0 {\n        return 0;\n    }\n    v * (v - 1)\n}\n";
    assert_eq!(
        stub(underflow, "v == 0", "false")?.derived_inputs,
        ["v = 0"]
    );
    // The earlier branch calls the function again, so it proves nothing.
    let recursive = "    if v > 10 {\n        return owner(v - 20);\n    }\n    if v > 12 {\n        return 7;\n    }\n    9";
    assert!(stub(&returns_int(recursive), "v > 12", "false").is_ok());
    // A limit and a result named by a constant.
    let clamp = "const MAX: i64 = 10;\npub fn owner(v: i64) -> i64 {\n    if v >= MAX {\n        return MAX;\n    }\n    v\n}\n";
    assert_eq!(
        stub(clamp, "v >= MAX", "false")?.derived_inputs,
        ["v = MAX + 1"]
    );
    let moved = [
        // Every value near the limit meets an earlier branch.
        (
            "    if v <= 100 {\n        return 5;\n    }\n    if v > 40 {\n        return 3;\n    }\n    v",
            "v > 40",
            "v = 101",
        ),
        (
            "    if v <= 0 {\n        return 0;\n    }\n    v * 2",
            "v <= 0",
            "v = -1",
        ),
        (
            "    if v <= 1 {\n        return v;\n    }\n    v * v",
            "v <= 1",
            "v = -1",
        ),
    ];
    for (body, condition, input) in moved {
        let stub = stub(&returns_int(body), condition, "false")?;
        assert_eq!(stub.derived_inputs, [input], "{body}");
    }
    Ok(())
}

#[test]
fn a_shadowed_parameter_and_mixed_length_units_are_never_refused_as_the_same_condition()
-> Result<(), String> {
    let shadowed = "pub fn owner(v: u8) -> i16 {\n    let v = v as i16 - 200;\n    if v < 0 {\n        return 7;\n    }\n    v * 2\n}\n";
    let shadowed = stub(shadowed, "v < 0", "false")?;
    assert!(shadowed.derived_inputs.is_empty());
    // Only the text inside the string changed.
    let spaces = "pub fn owner(v: &str) -> bool {\n    v == \"a,b\"\n}\n";
    assert!(stub(spaces, "v == \"a,b\"", "v == \"a, b\"").is_ok());
    // A length is never negative, so these two are the same condition.
    let length = "pub fn owner(v: &[u8]) -> bool {\n    v.len() > 0\n}\n";
    assert_eq!(
        stub(length, "v.len() > 0", "v.len() != 0").err().as_deref(),
        Some("same_condition")
    );
    // `is_empty` is a length of zero, on either side of the change.
    for (ty, new, old, same) in [
        ("&str", "v.len() == 0", "v.is_empty()", true),
        ("&[u8]", "v.len() > 0", "!v.is_empty()", true),
        ("&str", "v.is_empty()", "v.len() == 0", true),
        ("&[u8]", "v.is_empty()", "v.len() < 1", true),
        ("&str", "v.len() == 1", "v.is_empty()", false),
        ("&str", "v.is_empty()", "v.len() < 2", false),
    ] {
        let source = format!("pub fn owner(v: {ty}) -> bool {{\n    {new}\n}}\n");
        let refusal = stub(&source, new, old).err();
        let expected = same.then_some("same_condition");
        assert_eq!(refusal.as_deref(), expected, "{old} -> {new}");
    }
    let own = "pub struct Bag(Vec<u8>);\nimpl Bag {\n    pub fn is_empty(&self) -> bool {\n        self.0.iter().all(|slot| *slot == 0)\n    }\n}\npub fn owner(v: &Bag) -> bool {\n    v.is_empty()\n}\n";
    assert!(stub(own, "v.is_empty()\n", "v.len() == 0").is_ok());
    // Nothing is above `u8::MAX`.
    let bound = "const CAP: u8 = u8::MAX;\npub fn owner(v: u8) -> bool {\n    v == CAP\n}\n";
    assert_eq!(
        stub(bound, "v == CAP", "v >= CAP").err().as_deref(),
        Some("same_condition")
    );
    // The type of a cast is out of sight: no value past the limit is named.
    let cast = "pub fn owner(v: i64) -> bool {\n    v as u8 > 255\n}\n";
    let cast = stub(cast, "v as u8 > 255", "false")?;
    assert!(
        cast.fill_ins[0].contains("`v as u8 > 255` is true"),
        "{:?}",
        cast.fill_ins
    );
    let units = "pub fn owner(s: &str) -> bool {\n    s.chars().count() > 5\n}\n";
    let units = stub(units, "s.chars().count() > 5", "s.len() > 5")?;
    assert!(units.derived_inputs.is_empty());
    assert!(
        units.fill_ins[0].contains("give different results"),
        "{:?}",
        units.fill_ins
    );
    Ok(())
}

/// The value has to get past the other operands of the same condition too.
#[test]
fn an_input_that_another_operand_decides_or_reads_is_not_suggested() -> Result<(), String> {
    let source = |ty: &str, condition: &str| {
        format!("pub fn owner(v: {ty}, a: i64) -> bool {{\n    {condition}\n}}\n")
    };
    let cases = [
        // The other operand reads the text the stub would write.
        (
            "&str",
            "v.len() > 1 && v.starts_with('0')",
            "v.len() > 1",
            "v.len() > 2",
            "",
        ),
        (
            "u64",
            "v >= 64 || v.is_power_of_two()",
            "v >= 64",
            "v > 64",
            "",
        ),
        // It decides at the first value, and not at the next.
        ("i64", "v > 20 && v != 20", "v > 20", "v > 10", "v = 19"),
        // It leaves the value alone, or depends on an open input.
        ("i64", "v >= 11 && v > 5", "v >= 11", "v >= 10", "v = 10"),
        ("i64", "v >= 11 && a > v", "v >= 11", "v >= 10", "v = 10"),
    ];
    for (ty, condition, changed, was, input) in cases {
        let stub = stub(&source(ty, condition), changed, was)?;
        assert_eq!(stub.derived_inputs.join(", "), input, "{condition}");
    }
    // Each operand counts by itself: an open one hides no other.
    let compound = [
        (
            "&str",
            "f && v.starts_with('0') && v.len() > 1",
            "v.len() > 1",
            "v.len() > 2",
            "",
        ),
        (
            "i64",
            "v.count_ones() > 2 && f && v >= 11",
            "v >= 11",
            "v >= 10",
            "",
        ),
        (
            "i64",
            "f || v == 10 || v >= 11",
            "v >= 11",
            "v >= 9",
            "v = 9",
        ),
        (
            "i64",
            "v >= 11 && !(f || v == 9)",
            "v >= 11",
            "v >= 9",
            "v = 10",
        ),
        (
            "i64",
            "v >= 11 && (f || v != 10)",
            "v >= 11",
            "v >= 10",
            "v = 10",
        ),
        (
            "&str",
            "v.len() >= 5 && v.len() <= 20",
            "v.len() >= 5",
            "v.len() >= 3",
            "v = \"xxxx\"",
        ),
        (
            "&str",
            "v.len() >= 5 && !v.is_empty()",
            "v.len() >= 5",
            "v.len() >= 3",
            "v = \"xxxx\"",
        ),
        (
            "&str",
            "v.len() >= 5 && v.chars().count() < 4",
            "v.len() >= 5",
            "v.len() >= 3",
            "v = \"xxx\"",
        ),
    ];
    for (ty, condition, changed, was, input) in compound {
        let source = source(ty, condition).replace("a: i64", "f: bool");
        let stub = stub(&source, changed, was)?;
        assert_eq!(stub.derived_inputs.join(", "), input, "{condition}");
    }
    // `a = b = 1` separates these, though 100 and 100 do not.
    let pair = stub(&source("i64", "a > v && a < 50"), "a > v", "a >= v")?;
    assert!(pair.derived_inputs.is_empty(), "{:?}", pair.derived_inputs);
    // Every value where the operand differs, the other one already decides.
    assert_eq!(
        stub(&source("i64", "v >= 11 && v > 50"), "v >= 11", "v >= 10")
            .err()
            .as_deref(),
        Some("same_old_output")
    );
    Ok(())
}

/// Each of these reads as impossible to tell apart, or as decided by the
/// values tried, only when a type or a constant is taken for another.
#[test]
fn a_type_or_constant_out_of_sight_is_never_refused_as_the_same_condition() -> Result<(), String> {
    let owner = |ty: &str, condition: &str| {
        format!("pub fn owner(v: {ty}) -> bool {{\n    {condition}\n}}\n")
    };
    let undecided = [
        // `Queue` may answer `is_empty` and `len` as it likes.
        (
            owner("&Queue", "v.is_empty()"),
            "v.is_empty()",
            "v.len() == 0",
        ),
        (
            owner("&Queue", "v.len() < -1"),
            "v.len() < -1",
            "v.len() < 0",
        ),
        // Every value that differs is above `i128::MAX`.
        (
            owner("u128", "v > 170141183460469231731687303715884105727"),
            "v > 170141183460469231731687303715884105727",
            "false",
        ),
        (owner("i64", "v < v"), "v < v", "false"),
        // Not the `CAP` that the function reads.
        (
            format!(
                "use crate::limits::CAP;\nmod other {{\n    const CAP: u8 = u8::MAX;\n}}\n{}",
                owner("u8", "v == CAP")
            ),
            "v == CAP",
            "v >= CAP",
        ),
    ];
    for (source, condition, was) in undecided {
        let stub = stub(&source, condition, was)?;
        assert!(
            !stub.derived_inputs.contains(&"v = 99".to_string()),
            "{condition}"
        );
    }
    let same = [
        (
            owner("&str", "v.is_empty()"),
            "v.is_empty()",
            "v.len() == 0",
        ),
        (
            owner("&'a [u8]", "v.len() < 1"),
            "v.len() < 1",
            "v.len() == 0",
        ),
        (
            owner("&mut Vec<u8>", "v.iter().count() > 0"),
            "v.iter().count() > 0",
            "v.iter().count() != 0",
        ),
        (
            format!("const CAP: u8 = u8::MAX;\n{}", owner("u8", "v == CAP")),
            "v == CAP",
            "v >= CAP",
        ),
    ];
    for (source, condition, was) in same {
        assert_eq!(
            stub(&source, condition, was).err().as_deref(),
            Some("same_condition"),
            "{condition}"
        );
    }
    Ok(())
}
