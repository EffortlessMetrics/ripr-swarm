#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
//! #21814: reading the old condition from the diff.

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
    moved.record("src/old.rs".to_string(), []);
    moved.record_removed_lines(
        "src/old.rs".to_string(),
        [(1, "pub fn owner(v: i64) -> bool {".to_string())],
    );
    assert_eq!(side_in(&moved, None, &new, "v >= 11")?, OldSide::Unknown);
    // Moved here from a file the diff deletes, whose lines are not at hand.
    let mut moved = diff("src/lib.rs", "", &new);
    moved.record_deleted("notes.md".to_string());
    assert_eq!(side_in(&moved, None, &new, "v >= 11")?, OldSide::NoOldCode);
    moved.record_deleted("src/old.rs".to_string());
    assert_eq!(side_in(&moved, None, &new, "v >= 11")?, OldSide::Unknown);
    // Moved here under a new name, from a file that lost it, though another
    // type keeps one of that name. A function whose head changed in place is
    // still there, and a test does not become the code it tests.
    let root = std::env::temp_dir().join(format!("ripr-moved-owner-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let mut sides = Vec::new();
    let twin = "pub fn other() {}\npub struct B;\nimpl B {\n    pub fn accepts() {}\n}\n";
    let old = "pub fn accepts(v: i64) -> bool { v >= 10 }";
    let gone = |attribute: &str| format!("{attribute} {old}");
    let in_tests = gone("#[cfg_attr(test, inline(never))]");
    let for_tests = gone("#[cfg(any(test, feature = \"x\"))]");
    let windows = gone("#[cfg(windows)]");
    for (rest, old) in [
        ("pub fn other() {}\n", in_tests.as_str()),
        ("pub fn other() {}\n", &for_tests),
        // The other platform's version stays.
        (
            "pub fn other() {}\n#[cfg(unix)] pub fn accepts() {}\n",
            &windows,
        ),
        ("pub fn other() {}\n", old),
        (twin, old),
        ("pub fn accepts(v: i64, w: i64) {}\n", old),
        ("pub fn other() {}\n", "#[test] fn accepts() {}"),
        ("pub fn other() {}\n", "#[tokio::test] fn accepts() {}"),
        ("pub fn other() {}\n", "#[cfg(test)] fn accepts() {}"),
    ] {
        std::fs::write(root.join("src/rules.rs"), rest).map_err(|error| error.to_string())?;
        let mut moved = diff("src/lib.rs", "", &new);
        moved.record("src/rules.rs".to_string(), [1]);
        moved.record_removed_lines("src/rules.rs".to_string(), [(1, old.to_string())]);
        let change = ConditionChange {
            root: &root,
            constant: None,
            diff: Some(&moved),
        };
        sides.push(old_side(change, &seam(&new, "v >= 11")?, &new));
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let expected = [
        OldSide::Unknown,
        OldSide::Unknown,
        OldSide::Unknown,
        OldSide::Unknown,
        OldSide::Unknown,
        OldSide::NoOldCode,
        OldSide::NoOldCode,
        OldSide::NoOldCode,
        OldSide::NoOldCode,
    ];
    assert_eq!(sides, expected);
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
    assert_eq!(
        side_in(
            &diff(
                "src/lib.rs",
                &source("11", "v >= MAX"),
                &source("10", "v >= MAX")
            ),
            Some(("MAX", "const MAX: i64 = 11;")),
            &source("10", "v >= MAX"),
            "v >= MAX",
        )?,
        was("v >= 11"),
        "a lowered limit should still name the old threshold in --was"
    );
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
    // The file that held it may be one the diff deletes.
    let mut deleted = index.clone();
    deleted.record_deleted("src/old.rs".to_string());
    let side = side_in(&deleted, None, imported, "v >= MAX")?;
    assert_eq!(side, OldSide::Unknown);
    let number = imported.replace("MAX", "9");
    let mut deleted = diff("src/lib.rs", &number.replace(">=", ">"), &number);
    deleted.record_deleted("src/old.rs".to_string());
    assert_eq!(side_in(&deleted, None, &number, "v >= 9")?, was("v > 9"));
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
    // It takes the constant from elsewhere now, or it only began to read it.
    let mut taken = Vec::new();
    for (old, new) in [
        ("pub use crate::low::MAX;", "pub use crate::high::MAX;\n"),
        ("use crate::low::MAX;", "use crate::high::MAX;\n"),
        ("pub use crate::low::*;", "pub use crate::high::*;\n"),
        ("// none", "use crate::high::MAX;\n"),
        ("// none", "use super::*;\n"),
    ] {
        std::fs::write(&limits, new).map_err(|error| error.to_string())?;
        let mut index = diff("src/lib.rs", &source.replace(">=", ">"), &source);
        index.record("src/limits.rs".to_string(), [1]);
        index.record_removed_lines("src/limits.rs".to_string(), [(1, old.to_string())]);
        let change = ConditionChange {
            diff: Some(&index),
            ..change
        };
        taken.push(old_side(change, &seam(&source, "v >= MAX")?, &source));
    }
    // The constant, the condition or a branch calls a `const fn` over there.
    let mut calls = Vec::new();
    for (limit, qualifier) in [
        ("CAP", ""),
        ("limits::threshold()", "extern \"C\" "),
        ("9 && limits::threshold() > 3", ""),
        ("9 && limits::threshold::<u8>() > 3", ""),
        ("9 && Some(1).map_or_else(limits::threshold, id) > 3", ""),
        ("9 && limits::owner() > 3", ""),
    ] {
        let source = format!(
            "use crate::limits;\npub const CAP: i64 = limits::threshold();\n{}",
            imported.replace("MAX", limit)
        );
        for body in ["    11\n", "    10\n"] {
            let name = if limit.contains("owner") {
                "owner"
            } else {
                "threshold"
            };
            let file = format!("pub const {qualifier}fn {name}() -> i64 {{\n{body}}}\n");
            std::fs::write(&limits, file).map_err(|error| error.to_string())?;
            let mut index = diff("src/lib.rs", &source.replace(">=", ">"), &source);
            index.record("src/limits.rs".to_string(), [2]);
            index.record_removed_lines("src/limits.rs".to_string(), [(2, "    10".to_string())]);
            let change = ConditionChange {
                diff: Some(&index),
                ..change
            };
            let condition = format!("v >= {limit}");
            calls.push(old_side(change, &seam(&source, &condition)?, &source));
        }
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(side, OldSide::Unknown);
    assert_eq!(alias, OldSide::Unknown);
    assert_eq!(exported, OldSide::Unknown);
    let expected = [
        OldSide::Unknown,
        OldSide::Unknown,
        OldSide::Unknown,
        was("v > MAX"),
        was("v > MAX"),
    ];
    assert_eq!(taken, expected);
    // Another type's `const fn` of the same name changed too.
    let full = |limit: &str| {
        format!(
            "pub struct A;\nimpl A {{\n    pub const fn owner(v: i64) -> bool {{\n        v >= {limit}\n    }}\n}}\npub struct B;\nimpl B {{\n    pub const fn owner(v: i64) -> bool {{\n        v > {limit}\n    }}\n}}\n"
        )
    };
    assert_eq!(
        self::side(&full("10"), &full("11"), "v >= 11")?,
        was("v >= 10")
    );
    let expected = [
        OldSide::Unknown,
        was("v > CAP"),
        OldSide::Unknown,
        was("v > limits::threshold()"),
        OldSide::Unknown,
        was("v > 9 && limits::threshold() > 3"),
        OldSide::Unknown,
        was("v > 9 && limits::threshold::<u8>() > 3"),
        OldSide::Unknown,
        was("v > 9 && Some(1).map_or_else(limits::threshold, id) > 3"),
        OldSide::Unknown,
        was("v > 9 && limits::owner() > 3"),
    ];
    assert_eq!(calls, expected);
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
