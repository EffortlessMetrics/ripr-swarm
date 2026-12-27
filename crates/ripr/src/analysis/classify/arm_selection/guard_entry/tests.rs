#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]
use super::*;

#[test]
fn parameter_comparison_reads_one_literal_bound_either_way_round() {
    assert_eq!(
        parameter_comparison("x > 10"),
        Some(("x".to_string(), Comparison::Greater, Bound::Literal(10)))
    );
    assert_eq!(
        parameter_comparison("(10 <= x)"),
        Some((
            "x".to_string(),
            Comparison::GreaterEqual,
            Bound::Literal(10)
        ))
    );
    assert_eq!(
        parameter_comparison("x != 0"),
        Some(("x".to_string(), Comparison::NotEqual, Bound::Literal(0)))
    );
    assert_eq!(
        parameter_comparison("X > 10"),
        Some(("X".to_string(), Comparison::Greater, Bound::Literal(10)))
    );
    assert_eq!(
        parameter_comparison("LIMIT_2 <= x"),
        Some((
            "x".to_string(),
            Comparison::GreaterEqual,
            Bound::Named("LIMIT_2".to_string())
        ))
    );
    for unread in [
        "x > y",
        "x > 10 && y",
        "x + 1 > 10",
        "!x",
        "x.len() > 10",
        "x >> 2 > 1",
        "let Some(v) = x",
        "LIMIT > MAX",
        "x > Limit",
    ] {
        assert_eq!(parameter_comparison(unread), None, "{unread}");
    }
}

#[test]
fn comparison_holds_like_rust() {
    assert!(!Comparison::Greater.holds(4, 10));
    assert!(Comparison::Greater.holds(11, 10));
    assert!(!Comparison::Greater.holds(10, 10));
    assert!(Comparison::GreaterEqual.holds(10, 10));
    assert!(Comparison::Less.flipped() == Comparison::Greater);
}

#[test]
fn a_loop_or_rebinding_before_the_guard_refuses() {
    assert!(!may_rebind_before("    let y = x + 1;\n    ", "x"));
    assert!(may_rebind_before("    let x = x + 1;\n    ", "x"));
    assert!(may_rebind_before("    x = 3;\n    ", "x"));
    assert!(may_rebind_before("    x += 3;\n    ", "x"));
    assert!(may_rebind_before("    for i in 0..3 {\n    ", "x"));
    assert!(may_rebind_before(
        "    let Some(x) = other else { return };\n",
        "x"
    ));
}

use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation, SymbolId};
use std::path::{Path, PathBuf};

fn facts_for(source: &str) -> crate::analysis::facts::FileFacts {
    crate::analysis::rust_index::summarize_file(PathBuf::from("src/lib.rs"), source.to_string())
}

fn probe_at(line: usize) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("guard".into()),
        location: SourceLocation {
            file: "src/lib.rs".into(),
            line,
            column: 1,
        },
        owner: Some(SymbolId("src/lib.rs::add".into())),
        family: ProbeFamily::SideEffect,
        delta: DeltaKind::Effect,
        before: None,
        after: None,
        expression: "v.push(x);".into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// The guard of line `line` of the `add` owner in `source`.
fn guard_of(source: &str, line: usize) -> Option<GuardEntry> {
    let facts = facts_for(source);
    let owner = facts.functions.iter().find(|f| f.name == "add")?;
    GuardEntry::establish(&probe_at(line), owner, |_| None)
}

const PUSH_IF_GT_10: &str =
    "pub fn add(v: &mut Vec<u32>, x: u32) {\n    if x > 10 {\n        v.push(x);\n    }\n}\n";

/// The inputs `guard` reads from one test body calling `add`.
fn inputs_of(guard: &GuardEntry, body: &str) -> Option<Vec<String>> {
    let facts = facts_for(&format!("#[test]\nfn t() {{\n{body}\n}}\n"));
    guard.unentered_inputs(facts.tests.first()?)
}

fn established(source: &str, line: usize) -> Result<GuardEntry, String> {
    guard_of(source, line).ok_or_else(|| format!("no guard established for:\n{source}"))
}

#[test]
fn establish_refuses_every_unreadable_enclosing_shape() {
    // The changed line is outside any `if` block.
    assert!(
        guard_of(
            "pub fn add(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n}\n",
            2
        )
        .is_none()
    );
    // The signature line has no preceding block.
    assert!(guard_of(PUSH_IF_GT_10, 1).is_none());
    // A line before the owner's own start.
    let facts = facts_for(&format!("\n\n{PUSH_IF_GT_10}"));
    let owner = facts.functions.iter().find(|f| f.name == "add");
    assert!(
        owner.is_some_and(|owner| GuardEntry::establish(&probe_at(1), owner, |_| None).is_none())
    );
    // An `else` block is not the `if` it follows.
    assert!(
        guard_of(
            "pub fn add(v: &mut Vec<u32>, x: u32) {\n    if x > 10 {\n        v.clear();\n    } else {\n        v.push(x);\n    }\n}\n",
            5
        )
        .is_none()
    );
    // A `loop` block around the line is not an `if`.
    assert!(
        guard_of(
            "pub fn add(v: &mut Vec<u32>, x: u32) {\n    loop {\n        v.push(x);\n    }\n}\n",
            3
        )
        .is_none()
    );
    // A brace on the changed line itself.
    assert!(
        guard_of(
            "pub fn add(v: &mut Vec<u32>, x: u32) {\n    if x > 10 {\n        if true { v.push(x); }\n    }\n}\n",
            3
        )
        .is_none()
    );
    // A compound or non-parameter condition.
    for condition in [
        "x > 10 && x < 20",
        "y > 10",
        "x.is_positive()",
        "x + 1 > 10",
    ] {
        let source = format!(
            "pub fn add(v: &mut Vec<u32>, x: u32) {{\n    let y = 1u32;\n    if {condition} {{\n        v.push(x);\n    }}\n}}\n"
        );
        assert!(guard_of(&source, 4).is_none(), "{condition}");
    }
}

#[test]
fn establish_refuses_a_parameter_that_may_change_before_the_guard() {
    for (parameter, prelude) in [
        ("mut x: u32", ""),
        ("x: u32", "    let x = x + 1;\n"),
        ("x: u32", "    for _ in 0..3 {}\n"),
        (
            "x: u32",
            "    let mut y = x;\n    y += 1;\n    while y < 3 { y += 1; }\n",
        ),
    ] {
        let source = format!(
            "pub fn add(v: &mut Vec<u32>, {parameter}) {{\n{prelude}    if x > 10 {{\n        v.push(x);\n    }}\n}}\n"
        );
        let line = source.lines().count() - 2;
        assert!(guard_of(&source, line).is_none(), "{parameter} / {prelude}");
    }
    // A plain read before the guard is fine.
    let source = "pub fn add(v: &mut Vec<u32>, x: u32) {\n    let y = x + 1;\n    if x > 10 {\n        v.push(y);\n    }\n}\n";
    assert!(guard_of(source, 4).is_some());
}

#[test]
fn establish_judges_the_bound_in_the_parameters_own_integer_type() {
    let source = |ty: &str, bound: &str| {
        format!(
            "pub fn add(v: &mut Vec<u32>, x: {ty}) {{\n    if x > {bound} {{\n        v.push(1);\n    }}\n}}\n"
        )
    };
    assert!(guard_of(&source("u8", "255"), 3).is_some());
    // 256 wraps in a `u8`, so the comparison is unread.
    assert!(guard_of(&source("u8", "256"), 3).is_none());
    assert!(guard_of(&source("u8", "-1"), 3).is_none());
    assert!(guard_of(&source("i8", "-128"), 3).is_some());
    assert!(guard_of(&source("i8", "-129"), 3).is_none());
    // Aliases and non-integer parameter types are unread.
    assert!(guard_of(&source("Small", "1"), 3).is_none());
    assert!(guard_of(&source("std::primitive::u32", "1"), 3).is_none());
}

#[test]
fn unentered_inputs_requires_every_call_to_miss_the_guard_exactly() -> Result<(), String> {
    let guard = established(PUSH_IF_GT_10, 3)?;
    let call =
        |argument: &str| format!("    let mut v = Vec::new();\n    add(&mut v, {argument});");
    // `x > 10`: 10 misses, 11 enters.
    assert_eq!(inputs_of(&guard, &call("10")), Some(vec!["10".to_string()]));
    assert_eq!(inputs_of(&guard, &call("0")), Some(vec!["0".to_string()]));
    assert_eq!(inputs_of(&guard, &call("11")), None);
    // A value outside the `u32` range wraps at runtime: unread.
    assert_eq!(inputs_of(&guard, &call("-1")), None);
    assert_eq!(inputs_of(&guard, &call("4294967296")), None);
    // Not an integer literal, and no argument at the parameter's index.
    assert_eq!(inputs_of(&guard, &call("n")), None);
    assert_eq!(
        inputs_of(&guard, "    let mut v = Vec::new();\n    add(&mut v);"),
        None
    );
    // The owner is not named at all, or is named without a call.
    assert_eq!(inputs_of(&guard, "    let v: Vec<u32> = Vec::new();"), None);
    assert_eq!(
        inputs_of(&guard, "    let f = [add][0];\n    f(&mut Vec::new(), 1);"),
        None
    );
    // A local bound to the owner and only called is the owner's call (#21498).
    assert_eq!(
        inputs_of(&guard, "    let f = add;\n    f(&mut Vec::new(), 1);"),
        Some(vec!["1".to_string()])
    );
    // One entering call among missing ones spoils the test.
    assert_eq!(
        inputs_of(
            &guard,
            "    let mut v = Vec::new();\n    add(&mut v, 1);\n    add(&mut v, 20);"
        ),
        None
    );
    assert_eq!(
        inputs_of(
            &guard,
            "    let mut v = Vec::new();\n    add(&mut v, 1);\n    add(&mut v, 2);"
        ),
        Some(vec!["1".to_string(), "2".to_string()])
    );
    Ok(())
}

#[test]
fn unentered_inputs_reads_a_let_bound_name_only_when_it_is_used_as_nothing_else()
-> Result<(), String> {
    let guard = established(PUSH_IF_GT_10, 3)?;
    let with_let = |binding: &str, extra: &str| {
        format!("    {binding}\n    let mut v = Vec::new();\n    add(&mut v, n);\n{extra}")
    };
    assert_eq!(
        inputs_of(&guard, &with_let("let n = 3;", "")),
        Some(vec!["n = 3".to_string()])
    );
    assert_eq!(
        inputs_of(&guard, &with_let("let n: u32 = 4;", "")),
        Some(vec!["n = 4".to_string()])
    );
    // A binding that enters the guard is refused like a literal.
    assert_eq!(inputs_of(&guard, &with_let("let n = 11;", "")), None);
    // Mutable, non-literal and call bindings are unread.
    assert_eq!(inputs_of(&guard, &with_let("let mut n = 3;", "")), None);
    assert_eq!(inputs_of(&guard, &with_let("let n = 1 + 2;", "")), None);
    assert_eq!(inputs_of(&guard, &with_let("let n = other();", "")), None);
    // Any further mention of the name may rebind or shadow it.
    assert_eq!(
        inputs_of(&guard, &with_let("let n = 3;", "    drop(n);")),
        None
    );
    assert_eq!(
        inputs_of(
            &guard,
            &with_let("let n = 3;", "    { let n = 20; add(&mut v, n); }")
        ),
        None
    );
    // A `let` inside a nested block is not a statement of the test's own block.
    assert_eq!(
        inputs_of(&guard, "    { let n = 3; add(&mut Vec::new(), n); }"),
        None
    );
    // The name is bound after its first use.
    assert_eq!(
        inputs_of(&guard, "    add(&mut Vec::new(), n);\n    let n = 3;"),
        None
    );
    Ok(())
}

#[test]
fn let_bound_literal_refuses_a_test_with_a_nested_fn() -> Result<(), String> {
    let facts = facts_for("#[test]\nfn t() {\n    let n = 3;\n    fn n() {}\n    drop(n);\n}\n");
    let test = facts.tests.first().ok_or("test missing")?;
    let masked = mask_comments_and_strings(&test.body);
    assert_eq!(let_bound_literal(test, &masked, "n"), None);
    let facts = facts_for("#[test]\nfn t() {\n    let n = 3;\n    drop(n);\n}\n");
    let test = facts.tests.first().ok_or("test missing")?;
    let masked = mask_comments_and_strings(&test.body);
    assert_eq!(let_bound_literal(test, &masked, "n"), Some("3"));
    assert_eq!(let_bound_literal(test, &masked, "not an identifier"), None);
    assert_eq!(let_bound_literal(test, &masked, "absent"), None);
    Ok(())
}

static NEXT_ROOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `Err` is a fixture/setup failure; `Ok(None)` is the production refusal.
/// Keeping them apart stops a failed setup from satisfying a refusal assertion.
fn named_bound(
    files: &[(&str, &str)],
    owner_file: &str,
    name: &str,
) -> Result<Option<i128>, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-guard-entry-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    if let Some(parent) = root.parent() {
        // Cargo points TMPDIR under target/, which a fresh worktree lacks.
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create temp parent {}: {error}", parent.display()))?;
    }
    std::fs::create_dir(&root)
        .map_err(|error| format!("create fixture root {}: {error}", root.display()))?;
    struct CleanupGuard(PathBuf);
    impl Drop for CleanupGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = CleanupGuard(root.clone());
    let mut paths = Vec::new();
    for (relative, source) in files {
        let path = root.join(relative);
        let parent = path
            .parent()
            .ok_or_else(|| format!("fixture path {relative} has no parent"))?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
        std::fs::write(&path, source)
            .map_err(|error| format!("write {}: {error}", path.display()))?;
        paths.push(PathBuf::from(*relative));
    }
    let index = crate::analysis::rust_index::build_index(&root, &paths)
        .map_err(|error| format!("build index: {error:?}"))?;
    let owner = index
        .functions()
        .iter()
        .find(|f| f.name == "add" && f.file == Path::new(owner_file))
        .ok_or_else(|| format!("fixture has no `add` owner in {owner_file}"))?;
    Ok(named_integer_bound(&index, owner, name))
}

#[test]
fn named_integer_bound_reads_one_file_level_integer_const_and_refuses_the_rest()
-> Result<(), String> {
    let owner = "pub fn add(v: &mut Vec<u32>, x: u32) {\n    if x > LIMIT {\n        v.push(x);\n    }\n}\n";
    let with = |declaration: &str| format!("{declaration}\n{owner}");
    let read = |declaration: &str| {
        named_bound(&[("src/lib.rs", &with(declaration))], "src/lib.rs", "LIMIT")
    };
    assert_eq!(read("const LIMIT: u32 = 10;")?, Some(10));
    assert_eq!(read("const LIMIT: i64 = 0x10;")?, Some(16));
    assert_eq!(read("const LIMIT: u8 = 1_0;")?, Some(10));
    // Not an integer type, not a literal, or attributed: unread.
    assert_eq!(read("type Small = u32;\nconst LIMIT: Small = 10;")?, None);
    assert_eq!(read("const LIMIT: u32 = 5 + 5;")?, None);
    assert_eq!(read("const LIMIT: f32 = 10.0;")?, None);
    assert_eq!(read("#[cfg(unix)]\nconst LIMIT: u32 = 10;")?, None);
    // A renaming or same-name import may bind the name instead.
    assert_eq!(
        read("use other::MAX as LIMIT;\nconst LIMIT: u32 = 10;")?,
        None
    );
    // No declaration at all.
    assert_eq!(read("const OTHER: u32 = 10;")?, None);
    // A second declaration of the name anywhere in the index is ambiguous.
    assert_eq!(
        named_bound(
            &[
                ("src/lib.rs", &with("const LIMIT: u32 = 10;")),
                ("src/other.rs", "pub const LIMIT: u32 = 99;\n"),
            ],
            "src/lib.rs",
            "LIMIT"
        )?,
        None
    );
    // An owner inside an inline module is outside the file-level scope.
    let nested = format!("const LIMIT: u32 = 10;\nmod inner {{\n{owner}}}\n");
    assert_eq!(
        named_bound(&[("src/lib.rs", &nested)], "src/lib.rs", "LIMIT")?,
        None
    );
    Ok(())
}

#[test]
fn float_value_reads_literals_as_the_compiler_rounds_them() {
    assert_eq!(float_value("0.5", false), Some(0.5));
    assert_eq!(float_value("-2.5e3", false), Some(-2500.0));
    assert_eq!(float_value("1_000.25", false), Some(1000.25));
    assert_eq!(float_value("0.2_f64", false), Some(0.2));
    assert_eq!(float_value("0.1f32", true), Some(f64::from(0.1_f32)));
    // A suffix of the other float type does not type-check.
    assert_eq!(float_value("0.1f32", false), None);
    assert_eq!(float_value("0.1f64", true), None);
    for unread in ["rate", "1e400", "0x10", "f64::MAX", "1.0 + x", "", "-"] {
        assert_eq!(float_value(unread, false), None, "{unread}");
    }
}

#[test]
fn negated_comparison_holds_exactly_when_the_original_does_not() {
    for comparison in [
        Comparison::Less,
        Comparison::LessEqual,
        Comparison::Greater,
        Comparison::GreaterEqual,
        Comparison::Equal,
        Comparison::NotEqual,
    ] {
        for value in [9, 10, 11] {
            assert_ne!(
                comparison.holds(value, 10),
                comparison.negated().holds(value, 10),
                "{comparison:?} at {value}"
            );
        }
    }
}

/// The seam-view guard of line `line` of the `add` owner in `source`.
fn branch_guard_of(source: &str, line: usize) -> Option<GuardEntry> {
    let facts = facts_for(source);
    let owner = facts.functions.iter().find(|f| f.name == "add")?;
    GuardEntry::establish_enclosing_branch(&probe_at(line), owner, |_| None)
}

#[test]
fn establish_enclosing_branch_reads_then_and_plain_else_blocks() -> Result<(), String> {
    let source = "pub fn add(x: f64) -> f64 {\n    if x > 0.5 {\n        0.6\n    } else {\n        x\n    }\n}\n";
    let then_guard = branch_guard_of(source, 3).ok_or("then block unread")?;
    assert_eq!(then_guard.block(), "if x > 0.5");
    assert_eq!(
        inputs_of(&then_guard, "    add(0.2);"),
        Some(vec!["0.2".to_string()])
    );
    assert_eq!(inputs_of(&then_guard, "    add(0.75);"), None);
    let else_guard = branch_guard_of(source, 5).ok_or("else block unread")?;
    assert_eq!(else_guard.block(), "else of if x > 0.5");
    assert_eq!(
        inputs_of(&else_guard, "    add(0.75);"),
        Some(vec!["0.75".to_string()])
    );
    // `0.5 > 0.5` is false, so the boundary value runs the `else` block.
    assert_eq!(inputs_of(&else_guard, "    add(0.5);"), None);
    // The changed-side-effect reading keeps refusing float guards.
    let facts = facts_for(source);
    let owner = facts
        .functions
        .iter()
        .find(|f| f.name == "add")
        .ok_or("owner missing")?;
    assert!(GuardEntry::establish(&probe_at(3), owner, |_| None).is_none());
    Ok(())
}

#[test]
fn establish_enclosing_branch_refuses_chained_and_unreadable_else_blocks() {
    for (source, line) in [
        // The final `else` of an `else if` chain.
        (
            "pub fn add(x: u32) -> u32 {\n    if x > 9 {\n        9\n    } else if x > 5 {\n        5\n    } else {\n        x\n    }\n}\n",
            7,
        ),
        // A `let ... else` block.
        (
            "pub fn add(x: Option<u32>) -> u32 {\n    let Some(v) = x else {\n        return 0;\n    };\n    v\n}\n",
            3,
        ),
        // A compound condition.
        (
            "pub fn add(x: u32, y: bool) -> u32 {\n    if x > 9 && y {\n        9\n    } else {\n        x\n    }\n}\n",
            5,
        ),
        // A float compared with a named bound.
        (
            "const LIMIT: f64 = 0.5;\npub fn add(x: f64) -> f64 {\n    if x > LIMIT {\n        0.6\n    } else {\n        x\n    }\n}\n",
            4,
        ),
    ] {
        assert!(branch_guard_of(source, line).is_none(), "{source}");
    }
}

#[test]
fn a_same_line_statement_before_the_if_is_read_as_a_possible_rebinding() {
    // `let x = 9; if x > 5 {` shadows the parameter before the guard reads
    // it, so the guard is not the caller's value (#18656 review).
    let shadowed = "pub fn add(x: u32) -> u32 {\n    let x = 9; if x > 5 {\n        6\n    } else {\n        x\n    }\n}\n";
    assert!(branch_guard_of(shadowed, 3).is_none());
    assert!(guard_of(shadowed, 3).is_none());
    // `let x = if x > 5 {` binds only after the condition, but the prelude
    // scan reads it as a rebinding too: refused, which keeps the previous
    // reading rather than guessing.
    let bound = "pub fn add(x: u32) -> u32 {\n    let x = if x > 5 {\n        6\n    } else {\n        x\n    };\n    x\n}\n";
    assert!(branch_guard_of(bound, 3).is_none());
    // A same-line statement that does not mention the parameter still reads.
    let other = "pub fn add(x: u32) -> u32 {\n    let y = 9; if x > 5 {\n        y\n    } else {\n        x\n    }\n}\n";
    assert!(branch_guard_of(other, 3).is_some());
}

#[test]
fn closest_early_return_reads_only_a_statement_if_whose_block_returns() {
    // `segment` is the text of a block from its `{` to the seam's line.
    let read = |segment: &str| closest_early_return(segment).map(|(condition, _)| condition);
    assert_eq!(
        read("\n    if x >= 10 {\n        return 3;\n    }\n"),
        Some("x >= 10".to_string())
    );
    // A `return` without a semicolon, after another statement.
    assert_eq!(
        read("\n    let y = 1;\n    if x > 2 { log(); return y }\n"),
        Some("x > 2".to_string())
    );
    // The closest qualifying `if` wins; a later non-returning `if` is skipped.
    assert_eq!(
        read("\n    if x > 9 {\n        return 1;\n    }\n    if x > 5 {\n        t = 2;\n    }\n"),
        Some("x > 9".to_string())
    );
    for segment in [
        // No `return` at the block's end.
        "\n    if x > 9 {\n        t = 2;\n    }\n",
        "\n    if x > 9 {\n        return_value(1);\n    }\n",
        // A nested block may leave before the `return`.
        "\n    if x > 9 {\n        if y { stop(); }\n        return 1;\n    }\n",
        // An `else if` depends on an earlier condition too.
        "\n    if y {\n        go();\n    } else if x > 9 {\n        return 1;\n    }\n",
        // A `let` value, not a statement.
        "\n    let t = if x > 9 { return 1; } else { 2 };\n",
        // A closure argument is not at the block's top level.
        "\n    run(|| { if x > 9 { return 1; } });\n",
    ] {
        assert_eq!(read(segment), None, "{segment}");
    }
}

#[test]
fn an_early_return_guard_reads_the_condition_negated() -> Result<(), String> {
    let source =
        "pub fn tier(x: u32) -> u32 {\n    if x >= 10 {\n        return 3;\n    }\n    1\n}\n";
    let facts = facts_for(source);
    let owner = facts
        .functions
        .first()
        .ok_or("expected the owner function")?;
    let guard = GuardEntry::establish_after_early_return(&probe_at(5), owner, |_| None)
        .ok_or("expected the early-return guard")?;
    assert!(guard.follows_early_return());
    assert_eq!(guard.block(), "if x >= 10");
    // Inputs that take the return leave the tail unrun.
    assert_eq!(
        inputs_of(&guard, "    tier(10);\n    tier(12);"),
        Some(vec!["10".to_string(), "12".to_string()])
    );
    // One input that falls through runs the tail.
    assert_eq!(inputs_of(&guard, "    tier(12);\n    tier(9);"), None);
    Ok(())
}
