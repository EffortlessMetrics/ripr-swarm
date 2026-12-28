#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
//! #21814: suggested inputs tell the changed condition from the old one.

use super::*;
use crate::analysis::seams::ExpectedSink;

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
        (int("v >= 0x10"), "v >= 0x10", "v >= 0x11", "v = 16", true),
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
    let label = &moved.fill_ins[0];
    assert!(label.contains("(the changed code returns 9; with the old `v >= 10` it returns 7; keep the intended one)"), "{label}");
    let guard =
        "pub fn owner(v: i64) -> u8 {\n    if v < 0 {\n        return 7;\n    }\n    9\n}\n";
    let added = stub(guard, "v < 0", "false")?;
    let label = &added.fill_ins[0];
    assert!(label.contains("(the changed code returns 7; without this condition it returns 9; keep the intended one)"), "{label}");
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

fn returns_bool(body: &str) -> String {
    format!("pub fn owner(v: i64, t: &str, a: bool, b: bool) -> bool {{\n    {body}\n}}\n")
}

fn returns_int(body: &str) -> String {
    format!("pub fn owner(v: i64) -> i64 {{\n{body}\n}}\n")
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
    stub(&returns_int(recursive), "v > 12", "false")?;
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
    // The condition reads the local value, so the parameter is not told to.
    let rebound = "pub fn owner(v: i64) -> bool {\n    let v = v.abs();\n    v >= 11\n}\n";
    let rebound = stub(rebound, "v >= 11", "v >= 10")?;
    assert!(rebound.derived_inputs.is_empty(), "{}", rebound.text);
    assert!(!rebound.text.contains("so that"), "{}", rebound.text);
    // Only one of the two compared values is the caller's.
    for local in ["let v = 3;", "let v = v + 1;"] {
        let half =
            format!("pub fn owner(v: i64, a: i64) -> bool {{\n    {local}\n    a >= v\n}}\n");
        let half = stub(&half, "a >= v", "a > v")?;
        assert!(half.derived_inputs.is_empty(), "{}", half.text);
        assert!(half.text.contains("so that a == v"), "{}", half.text);
    }
    let spaces = "pub fn owner(v: &str) -> bool {\n    v == \"a,b\"\n}\n";
    stub(spaces, "v == \"a,b\"", "v == \"a, b\"")?;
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
    stub(own, "v.is_empty()\n", "v.len() == 0")?;
    let vec = |import: &str, after: &str| {
        let source = format!(
            "{import}\npub fn owner(v: &Vec<u8>) -> bool {{\n    v.len() == 0\n}}\n{after}"
        );
        stub(&source, "v.len() == 0", "v.is_empty()").err()
    };
    let same = Some("same_condition");
    assert_eq!(vec("use crate::custom::Vec;", ""), None);
    assert_eq!(vec("use crate::custom::*;", ""), None);
    assert_eq!(vec("use std::vec::Vec;", "").as_deref(), same);
    assert_eq!(vec("use std::collections::*;", "").as_deref(), same);
    // The function is not in the module that has this glob.
    let tests = "mod inner {\n    use super::*;\n}\n";
    assert_eq!(vec("", tests).as_deref(), same);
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
            "v = \"xxx\"",
        ),
        (
            "&str",
            "v.len() >= 5 && !v.is_empty()",
            "v.len() >= 5",
            "v.len() >= 3",
            "v = \"xxx\"",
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
    // The old limit was a number. 100 and 100 separate these, unless another
    // operand decides both versions there.
    let limit = stub(&source("i64", "a > v"), "a > v", "a > 10")?;
    assert_eq!(limit.derived_inputs, ["v = 100", "a = 100"]);
    let decided = stub(&source("i64", "a > v && a < 50"), "a > v", "a > 10")?;
    assert_eq!(decided.derived_inputs, ["v = 8", "a = 9"]);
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

/// `--was` speaks of one spot, which need not be the part that changed.
#[test]
fn a_part_of_a_longer_condition_says_what_the_old_condition_was_compared_with() -> Result<(), String>
{
    let source = "pub fn owner(n: i64, big: bool) -> i64 {\n    if n > 5 && big {\n        return 1;\n    }\n    if n > 9 {\n        return 3;\n    }\n    2\n}\n";
    let scope = |condition: &str, was: &str| -> Result<Option<String>, String> {
        Ok(was_scope(&seam(source, condition)?, source, was))
    };
    let part = scope("n > 5", "true")?.unwrap_or_default();
    assert!(part.contains("compared with `n > 5` only"), "{part}");
    let whole = scope("n > 5 && big", "true")?.unwrap_or_default();
    assert!(whole.contains("all of `n > 5 && big` is new"), "{whole}");
    assert_eq!(scope("n > 5 && big", "big")?, None);
    assert_eq!(scope("n > 9", "n > 8")?, None);

    // A part or a whole can hold operators of its own.
    let source = "pub fn owner(a: bool, b: bool, c: bool) -> i64 {\n    if a && b || c {\n        return 1;\n    }\n    if !(b && c) {\n        return 3;\n    }\n    2\n}\n";
    let scope = |condition: &str, was: &str| -> Result<String, String> {
        Ok(was_scope(&seam(source, condition)?, source, was).unwrap_or_default())
    };
    let part = scope("a && b", "a && b")?;
    assert!(part.contains("compared with `a && b` only"), "{part}");
    for whole in ["a && b || c", "!(b && c)"] {
        let note = scope(whole, "false")?;
        assert!(note.contains(&format!("all of `{whole}` is new")), "{note}");
    }
    Ok(())
}

#[test]
fn only_the_same_condition_is_refused_as_the_same() -> Result<(), String> {
    let source = |condition: &str| {
        format!("pub fn owner(a: bool, n: i64, s: &str) -> bool {{\n    {condition}\n}}\n")
    };
    for (new, was) in [
        ("a && s == \"x  y\"", "a && s == \"x  y\""),
        ("a && n > 5", "(a&&n > 5)"),
        ("n > 5 // limit\n && a", "n > 5 && a"),
    ] {
        let refused = stub(&source(new), new, was).err();
        assert_eq!(refused.as_deref(), Some("same_condition"), "{new} / {was}");
    }
    for (new, was) in [
        ("s == \"x  y\"", "s == \"x y\""),
        ("a && s == \"x  y\"", "a && s == \"x y\""),
    ] {
        let stub = stub(&source(new), new, was)?;
        assert!(stub.text.contains("x  y"), "{}", stub.text);
    }
    Ok(())
}

#[test]
fn an_input_that_cannot_separate_the_whole_condition_is_not_written() -> Result<(), String> {
    // A local holds the length that the other operand reads.
    for local in [
        "let n = s.len();",
        "let n;\n    n = s.len();",
        "let mut n = 0;\n    for _ in s.chars() { n += 1; }",
    ] {
        let source =
            format!("fn owner(s: &str) -> bool {{\n    {local}\n    s.len() >= 5 && n > 3\n}}\n");
        let stub = stub(&source, "s.len() >= 5", "s.len() >= 3")?;
        assert!(stub.derived_inputs.is_empty(), "{}", stub.text);
    }
    // An existing test's argument would make both versions return the same.
    for body in [
        "v >= 11 && k > 0 { 1 } else { zero }",
        "v >= 11 { k } else { 0 }",
    ] {
        let source = format!(
            "pub fn owner(v: i64, k: i64) -> i64 {{\n    let zero = 0;\n    if {body}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn it() {{\n        assert_eq!(owner(0, 0), 0);\n    }}\n}}\n"
        );
        let stub = stub(&source, "v >= 11", "v >= 10")?;
        assert_eq!(stub.derived_inputs, ["v = 10"]);
        assert!(stub.text.contains("k: i64 = todo!("), "{}", stub.text);
    }
    // The old code panics on an empty string.
    let panics = "pub fn owner(s: &str) -> usize {\n    if s.len() == 0 {\n        return 0;\n    }\n    (s.len() - 1) + 1\n}\n";
    stub(panics, "s.len() == 0", "false")?;
    // The value that `new()` builds may fail the other operand.
    let method = "pub struct S(i64);\nimpl S {\n    pub fn new() -> Self {\n        S(0)\n    }\n    pub fn owner(&self, v: i64) -> bool {\n        v >= 5 && self.0 > 3\n    }\n}\n";
    let method = stub(method, "v >= 5", "v >= 3")?;
    assert!(method.text.contains("S = todo!("), "{}", method.text);
    Ok(())
}
