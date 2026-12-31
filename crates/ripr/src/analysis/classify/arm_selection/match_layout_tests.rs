#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]

use super::match_layout::{owner_match_layout, read_layout};
use super::{ArmSelector, enclosing_match};
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::analysis::syntax::run_memo;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation, SymbolId};
use crate::testing::scale::assert_growth_within;

fn owner(body: &str, name: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn arm_probe(expression: &str, line: usize) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:src_lib_rs:{line}:match_arm")),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(SymbolId("src/lib.rs::rate".to_string())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: Some("4 => 5,".to_string()),
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn source_line_of_pattern(source: &str, needle: &str) -> Option<usize> {
    source
        .lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
}

fn generated_match_source(arms: usize, changed_arm: usize, changed_body: &str) -> String {
    let mut source = String::from("pub fn rate(x: i32) -> i32 {\n    match x {\n");
    for arm in 0..arms {
        let body = if arm == changed_arm {
            changed_body.to_string()
        } else {
            (arm + 1).to_string()
        };
        source.push_str(&format!("        {arm} => {body},\n"));
    }
    source.push_str("        _ => 0,\n    }\n}\n");
    source
}

#[test]
fn layout_reads_guards_multi_pattern_and_wildcard_arms() -> Result<(), String> {
    let source = "pub fn rate(x: i32) -> i32 {\n    match x {\n        1 | 2 => 10,\n        n if n > 5 => 20,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "rate");
    let layout = read_layout(&owner_fn).ok_or("expected a readable whole-body match")?;
    if layout.arms.len() != 3 {
        return Err(format!("expected 3 arms, got {}", layout.arms.len()));
    }
    if layout.arms[0].pattern.trim() != "1 | 2" {
        return Err(format!("unexpected first arm {:?}", layout.arms[0].pattern));
    }
    let line = layout.arms[1].line;
    let enclosing = enclosing_match(&owner_fn, line, false).ok_or("enclosing match")?;
    if enclosing.earlier_patterns.len() != 1 {
        return Err("expected one earlier arm".to_string());
    }
    let probe = arm_probe("n if n > 5 => 20,", line);
    if ArmSelector::establish(&probe, &owner_fn).is_some() {
        return Err("guarded arms stay unreadable".to_string());
    }
    Ok(())
}

#[test]
fn layout_arm_lines_match_each_pattern_line_in_source() -> Result<(), String> {
    let source = "pub fn over(n: i32) -> i32 {\n    match n {\n        1 => 10,\n        2 => 25,\n        3 => 30,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "over");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    let needles = ["1 => 10", "2 => 25", "3 => 30", "_ => 0"];
    if layout.arms.len() != needles.len() {
        return Err(format!("expected {} arms", needles.len()));
    }
    for (arm, needle) in layout.arms.iter().zip(needles) {
        let line = source_line_of_pattern(source, needle).ok_or("source line")?;
        if arm.line != line {
            return Err(format!(
                "arm {:?} expected source line {line}, layout had {}",
                arm.pattern, arm.line
            ));
        }
    }
    Ok(())
}

#[test]
fn layout_arm_lines_skip_comments_between_arms() -> Result<(), String> {
    let source = "pub fn over(n: i32) -> i32 {\n    match n {\n        1 => 10,\n        // note\n        2 => 25,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "over");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    let second = layout.arms.get(1).ok_or("second arm")?;
    let expected = source_line_of_pattern(source, "2 => 25").ok_or("second line")?;
    if second.line != expected {
        return Err(format!(
            "expected arm on line {expected}, got {}",
            second.line
        ));
    }
    Ok(())
}

#[test]
fn literal_arm_change_keeps_test_call_credit_on_later_arms() -> Result<(), String> {
    let source = "pub fn over(n: i32) -> i32 {\n    match n {\n        1 => 10,\n        2 => 25,\n        3 => 30,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "over");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    let changed_line = layout.arms[1].line;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:over-arm-2".to_string()),
        location: SourceLocation::new("src/lib.rs", changed_line, 1),
        owner: Some(SymbolId("src/lib.rs::over".to_string())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: Some("2 => 20,".to_string()),
        after: Some("2 => 25,".to_string()),
        expression: "2 => 25,".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let selector = ArmSelector::establish(&probe, &owner_fn).ok_or("selector")?;
    let test = TestSummary {
        name: "t".to_string(),
        file: "tests/t.rs".into(),
        start_line: 1,
        end_line: 2,
        body: "#[test]\nfn t() { assert_eq!(over(2), 20); }\n"
            .to_string()
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    if !selector.some_call_selects(&test) {
        return Err("call on changed arm line must retain credit".to_string());
    }
    Ok(())
}

#[test]
fn layout_preserves_arm_selector_on_changed_literal_arm() -> Result<(), String> {
    let source = generated_match_source(8, 4, "99");
    let owner_fn = owner(&source, "rate");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    let changed_line = layout.arms[4].line;
    let probe = arm_probe("4 => 99,", changed_line);
    let selector = ArmSelector::establish(&probe, &owner_fn).ok_or("selector")?;
    let test = TestSummary {
        name: "t".to_string(),
        file: "tests/t.rs".into(),
        start_line: 1,
        end_line: 2,
        body: "#[test]\nfn t() { assert_eq!(rate(4), 99); }\n"
            .to_string()
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    if !selector.some_call_selects(&test) {
        return Err("literal call must select its arm".to_string());
    }
    Ok(())
}

#[test]
fn establishing_selectors_scales_linearly_in_arm_count() {
    let _scope = run_memo::enter();
    assert_growth_within("arm selector establish", 1_500, 3_000, 3, |arms| {
        let changed = arms / 2;
        let source = generated_match_source(arms, changed, "7");
        let owner_fn = owner(&source, "rate");
        let line = read_layout(&owner_fn)
            .and_then(|layout| layout.arms.get(changed).map(|arm| arm.line))
            .unwrap_or(0);
        let probe = arm_probe(&format!("{changed} => 7,"), line);
        let _ = ArmSelector::establish(&probe, &owner_fn);
    });
}

#[test]
fn memoized_layout_matches_direct_read() -> Result<(), String> {
    let source = generated_match_source(32, 10, "42");
    let owner_fn = owner(&source, "rate");
    let _scope = run_memo::enter();
    let direct = read_layout(&owner_fn).ok_or("direct")?;
    let memo = owner_match_layout(&owner_fn)
        .as_ref()
        .clone()
        .ok_or("memo")?;
    if direct.arms.len() != memo.arms.len() || direct.scrutinee != memo.scrutinee {
        return Err("memo head drift".to_string());
    }
    for (left, right) in direct.arms.iter().zip(&memo.arms) {
        if left.line != right.line || left.pattern != right.pattern || left.body != right.body {
            return Err("memo arm drift".to_string());
        }
    }
    Ok(())
}

#[test]
fn comma_less_block_arm_keeps_its_neighbour_and_avoids_false_credit() -> Result<(), String> {
    // #22773: the unbraced `match` ends at its `}`, so the next arm is its own.
    let swallowed = "fn f(n: u8, flag: bool) -> u8 {\n    match n {\n        0 => match flag { true => 1, false => 2 }\n        x if x > 5 => 9,\n        7 => 70,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(swallowed, "f");
    let layout = read_layout(&owner_fn).ok_or("every arm ends where Rust ends it")?;
    let arms: Vec<_> = layout
        .arms
        .iter()
        .map(|arm| (arm.pattern.as_str(), arm.body.trim_end_matches(',')))
        .collect();
    assert_eq!(
        arms,
        [
            ("0", "match flag { true => 1, false => 2 }"),
            ("x if x > 5", "9"),
            ("7", "70"),
            ("_", "0"),
        ]
    );
    // What follows may continue the body, so the layout still refuses.
    let unread = "fn f(n: i8, flag: bool) -> i8 {\n    match n {\n        0 => match flag { true => 1, false => 2 }\n        -1 => 9,\n        _ => 0,\n    }\n}\n";
    if read_layout(&owner(unread, "f")).is_some() {
        return Err("an arm end ripr cannot place must refuse the layout".to_string());
    }
    let seven_line = swallowed
        .lines()
        .position(|line| line.contains("7 => 70"))
        .map(|index| index + 1)
        .ok_or("seven arm line")?;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:swallowed".to_string()),
        location: SourceLocation::new("src/lib.rs", seven_line, 1),
        owner: Some(SymbolId("src/lib.rs::f".to_string())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: Some("7 => 70,".to_string()),
        after: Some("7 => 70,".to_string()),
        expression: "7 => 70,".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let selector = ArmSelector::establish(&probe, &owner_fn);
    if selector.is_some_and(|selector| selector.assertion_selects("assert_eq!(f(7, true), 9);")) {
        return Err("must not credit guarded input on later arm".to_string());
    }
    Ok(())
}

#[test]
fn earlier_pattern_comments_are_blank_before_classifier_reads() -> Result<(), String> {
    let source = "pub fn rate(x: i32) -> i32 {\n    match x {\n        1 /* legacy code */ => 10,\n        2 => 30,\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "rate");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    if layout.arms.len() < 2 {
        return Err("expected at least two literal arms".to_string());
    }
    if layout.arms[0].pattern.trim() != "1" {
        return Err(format!(
            "expected blanked pattern `1`, got {:?}",
            layout.arms[0].pattern
        ));
    }
    let changed_line = layout.arms[1].line;
    let enclosing = enclosing_match(&owner_fn, changed_line, false).ok_or("enclosing")?;
    if enclosing.earlier_patterns.first().map(String::as_str) != Some("1") {
        return Err(format!(
            "expected comment-blanked earlier pattern, got {:?}",
            enclosing.earlier_patterns
        ));
    }
    Ok(())
}

#[test]
fn multi_line_arm_body_is_preserved_for_later_arm_credit() -> Result<(), String> {
    let source = "pub fn rate(x: i32) -> i32 {\n    match x {\n        1 => {\n            let y = 2;\n            y\n        }\n        _ => 0,\n    }\n}\n";
    let owner_fn = owner(source, "rate");
    let layout = read_layout(&owner_fn).ok_or("layout")?;
    let first = layout.arms.first().ok_or("first arm")?;
    if !first.body.contains("let y = 2") {
        return Err(format!("expected block body, got {:?}", first.body));
    }
    let enclosing = enclosing_match(&owner_fn, first.line, true).ok_or("enclosing")?;
    let from_changed = enclosing.arms_from_changed.ok_or("later arms")?;
    if from_changed.first().map(|(pattern, _)| pattern.as_str()) != Some(first.pattern.as_str()) {
        return Err("changed arm must lead later-arm bodies".to_string());
    }
    Ok(())
}
