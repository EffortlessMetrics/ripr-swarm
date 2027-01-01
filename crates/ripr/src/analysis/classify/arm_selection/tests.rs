#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]
use super::*;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation, SymbolId};

pub(super) fn owner(body: &str, name: &str) -> FunctionSummary {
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
        owner: Some(SymbolId("src/lib.rs::reason".to_string())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn test_with(body: &str) -> TestSummary {
    TestSummary {
        name: "t".to_string(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn error_path_arm_probe_restores_the_removed_expression_on_one_arm_line() {
    let body = "fn parse(raw: &str) -> Result<u32, E> {\n    match raw {\n        \"k\" => Ok(1),\n        _ => Err(E::Blank),\n    }\n}";
    let owner = self::owner(body, "parse");
    let mut probe = arm_probe("Err(E::Blank)", 4);
    probe.family = ProbeFamily::ErrorPath;
    probe.before = Some("Err(E::Unknown)".to_string());
    let arm = error_path_arm_probe(&probe, &owner);
    assert_eq!(
        arm.as_ref().map(|arm| &arm.family),
        Some(&ProbeFamily::MatchArm)
    );
    assert_eq!(
        arm.as_ref().map(|arm| arm.expression.as_str()),
        Some("_ => Err(E::Blank),")
    );
    assert_eq!(
        arm.as_ref().and_then(|arm| arm.before.as_deref()),
        Some("_ => Err(E::Unknown),")
    );

    // The match result is bound and remapped afterwards: the owner's
    // return value is not the arm's.
    let remapped = "fn parse(raw: &str) -> Result<u32, E> {\n    let r = match raw {\n        \"k\" => Ok(1),\n        _ => Err(E::Blank),\n    };\n    r.map_err(|_| E::Unknown)\n}";
    let remapped_owner = self::owner(remapped, "parse");
    let mut remapped_probe = probe.clone();
    remapped_probe.location = SourceLocation::new("src/lib.rs", 4, 1);
    assert!(error_path_arm_probe(&remapped_probe, &remapped_owner).is_none());

    // Not an arm line: nothing to select.
    let mut statement = probe.clone();
    statement.location = SourceLocation::new("src/lib.rs", 2, 1);
    assert!(error_path_arm_probe(&statement, &owner).is_none());
    // No paired old text: the removed variant is unknown.
    probe.before = None;
    assert!(error_path_arm_probe(&probe, &owner).is_none());
}

#[test]
fn pattern_only_error_path_arm_probe_builds_a_match_arm_selector() {
    let body = "fn from_str(s: &str) -> Result<Self, Self::Err> {\n    match s {\n        \"b\" | \"c\" => Err(Bad),\n        _ => Err(Bad),\n    }\n}";
    let owner = self::owner(body, "from_str");
    let mut probe = arm_probe("Err(Bad)", 3);
    probe.family = ProbeFamily::ErrorPath;
    probe.before = Some("Err(Bad)".to_string());
    probe.after = Some("Err(Bad)".to_string());
    let removed = crate::analysis::diff::ChangedLine {
        line: 3,
        new_side_line: 3,
        text: "        \"b\" => Err(Bad),".to_string(),
    };
    let arm = pattern_only_error_path_arm_probe(&probe, &owner, Some(&removed));
    assert_eq!(
        arm.as_ref().map(|arm| arm.expression.as_str()),
        Some("\"b\" | \"c\" =>")
    );
    assert_eq!(
        arm.as_ref().and_then(|arm| arm.before.as_deref()),
        Some("\"b\" =>")
    );
}

#[test]
#[cfg(feature = "lang-rust")]
fn seeded_22314_error_path_selector_uses_diff_counterpart() -> Result<(), String> {
    use crate::analysis::diff::parse_unified_diff;
    use crate::analysis::probes::probes_for_file_with_relations;
    use crate::analysis::rust_index::{
        RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter, find_owner_function,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SOURCE: &str = "#[derive(Debug, PartialEq)]
pub struct Bad;

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = Bad;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(Bad),
            _ => Err(Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_c() {
        assert_eq!(\"c\".parse::<U>(), Err(Bad));
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,7 +10,7 @@ impl std::str::FromStr for U {
     type Err = Bad;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(Bad),
+            \"b\" | \"c\" => Err(Bad),
             _ => Err(Bad),
         }
     }
 }
";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, SOURCE)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let changed = parse_unified_diff(DIFF)
        .into_iter()
        .find(|file| file.path == path)
        .ok_or("missing changed file")?;
    let counterpart = changed.replaced_line_counterpart(13);
    let probes = probes_for_file_with_relations(Path::new("."), &changed, &index, &[])
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect::<Vec<_>>();
    let error_path = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::ErrorPath)
        .ok_or("missing error_path probe")?;
    let owner = find_owner_function(&index, &path, error_path.location.line)
        .ok_or("missing from_str owner")?;
    let selector_probe = error_path_selector_probe(error_path, owner, counterpart, Some(&changed))
        .ok_or("error_path_selector_probe returned None")?;
    let selector = ArmSelector::establish_with_diff(&selector_probe, owner, Some(&changed))
        .ok_or("ArmSelector::establish returned None")?;
    assert!(
        !selector.assertion_selects("assert_eq!(\"c\".parse::<U>(), Err(Bad));"),
        "input c moved from fallback to changed arm with same Err(Bad)"
    );
    assert!(
        !crate::analysis::classify::owner_is_unique_beside_tests(owner, &index),
        "fixture pins #20458 ambiguity beside embedded tests"
    );
    assert_eq!(
        error_path.before.as_deref(),
        Some("\"b\" => Err(Bad),"),
        "diff seeds the removed arm line as the error_path before text"
    );
    assert!(
        error_path_selector_probe(error_path, owner, None, Some(&changed)).is_some(),
        "whole-arm before text can supply the old pattern without a diff counterpart"
    );
    assert!(
        selector.pattern_only_edit_shares_fallback_error(),
        "coincident _ => Err(Bad) fallback shares the changed arm error"
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-rust")]
fn pattern_only_extension_scans_arms_until_catch_all() -> Result<(), String> {
    use crate::analysis::diff::parse_unified_diff;
    use crate::analysis::probes::probes_for_file_with_relations;
    use crate::analysis::rust_index::{
        RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter, find_owner_function,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SOURCE: &str = "#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Other,
}

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = E;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(E::Bad),
            \"c\" | \"d\" => Err(E::Other),
            _ => Err(E::Bad),
        }
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -13,7 +13,7 @@ impl std::str::FromStr for U {
     type Err = E;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(E::Bad),
+            \"b\" | \"c\" => Err(E::Bad),
             \"c\" | \"d\" => Err(E::Other),
             _ => Err(E::Bad),
         }
     }
 }
";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, SOURCE)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let changed = parse_unified_diff(DIFF)
        .into_iter()
        .find(|file| file.path == path)
        .ok_or("missing changed file")?;
    let counterpart = changed.replaced_line_counterpart(16);
    let probes = probes_for_file_with_relations(Path::new("."), &changed, &index, &[])
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect::<Vec<_>>();
    let error_path = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::ErrorPath)
        .ok_or("missing error_path probe")?;
    let owner = find_owner_function(&index, &path, error_path.location.line)
        .ok_or("missing from_str owner")?;
    let selector_probe = error_path_selector_probe(error_path, owner, counterpart, Some(&changed))
        .ok_or("error_path_selector_probe returned None")?;
    let selector = ArmSelector::establish_with_diff(&selector_probe, owner, Some(&changed))
        .ok_or("ArmSelector::establish returned None")?;
    assert!(
        !selector.pattern_only_edit_shares_fallback_error(),
        "an intervening arm returning E::Other sits before the shared _ => Err(E::Bad) fallback"
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-rust")]
fn pattern_only_shared_fallback_requires_sole_match_line_diff() -> Result<(), String> {
    use crate::analysis::classify::arm_selection::sole_match_arm_line_diff;
    use crate::analysis::diff::parse_unified_diff;
    use crate::analysis::probes::probes_for_file_with_relations;
    use crate::analysis::rust_index::{
        RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter, find_owner_function,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SOURCE: &str = "#[derive(Debug, PartialEq)]
pub enum E { Bad, Low }

#[derive(Debug, PartialEq)]
pub enum U { A }

fn f(s: &str) -> Result<U, E> {
    match s {
        \"b\" | \"c\" => Err(E::Bad),
        _ => Err(E::Bad),
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,7 @@ pub enum U { A }
 fn f(s: &str) -> Result<U, E> {
     match s {
-        \"b\" => Err(E::Bad),
-        \"c\" => Err(E::Low),
+        \"b\" | \"c\" => Err(E::Bad),
         _ => Err(E::Bad),
     }
 }
";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, SOURCE)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let changed = parse_unified_diff(DIFF)
        .into_iter()
        .find(|file| file.path == path)
        .ok_or("missing changed file")?;
    let probes = probes_for_file_with_relations(Path::new("."), &changed, &index, &[])
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect::<Vec<_>>();
    let error_path = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::ErrorPath)
        .ok_or("missing error_path probe")?;
    let owner =
        find_owner_function(&index, &path, error_path.location.line).ok_or("missing owner")?;
    assert!(
        !sole_match_arm_line_diff(&changed, owner, error_path.location.line),
        "merging a neighbour arm must not count as a sole-line match edit"
    );
    let counterpart = changed.replaced_line_counterpart(error_path.location.line);
    assert!(
        error_path_selector_probe(error_path, owner, counterpart, Some(&changed)).is_none(),
        "merging two arms must not build a pattern-only selector"
    );
    Ok(())
}

#[test]
fn binding_pattern_fallback_terminates_shared_error_scan() -> Result<(), String> {
    let body = "fn f(s: &str) -> Result<(), E> {\n    match s {\n        \"b\" | \"c\" => Err(E::Bad),\n        _other => Err(E::Bad),\n    }\n}";
    let owner = self::owner(body, "f");
    let mut probe = arm_probe("\"b\" | \"c\" =>", 3);
    probe.before = Some("\"b\" =>".to_string());
    let selector =
        ArmSelector::establish(&probe, &owner).ok_or("ArmSelector::establish returned None")?;
    assert!(
        selector.pattern_only_edit_shares_fallback_error(),
        "_other binding without a guard is a catch-all fallback"
    );
    Ok(())
}

#[test]
fn arm_bodies_share_error_requires_positive_constructor_and_payload_match() {
    assert!(arm_bodies_share_error("Err(Bad)", "Err(Bad),"));
    assert!(!arm_bodies_share_error("Err(404)", "Err(400)"));
    assert!(!arm_bodies_share_error("Err(404)", "Result::Err(400)"));
}

#[test]
#[cfg(feature = "lang-rust")]
fn pattern_only_error_path_probe_refuses_pattern_and_body_change() -> Result<(), String> {
    use crate::analysis::diff::parse_unified_diff;
    use crate::analysis::probes::probes_for_file_with_relations;
    use crate::analysis::rust_index::{
        RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter, find_owner_function,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SOURCE: &str = "#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Other,
}

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = E;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(E::Bad),
            _ => Err(E::Bad),
        }
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -13,7 +13,7 @@ impl std::str::FromStr for U {
     type Err = E;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(E::Other),
+            \"b\" | \"c\" => Err(E::Bad),
             _ => Err(E::Bad),
         }
     }
 }
";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, SOURCE)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let changed = parse_unified_diff(DIFF)
        .into_iter()
        .find(|file| file.path == path)
        .ok_or("missing changed file")?;
    let counterpart = changed.replaced_line_counterpart(16);
    let probes = probes_for_file_with_relations(Path::new("."), &changed, &index, &[])
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect::<Vec<_>>();
    let error_path = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::ErrorPath)
        .ok_or("missing error_path probe")?;
    let owner = find_owner_function(&index, &path, error_path.location.line)
        .ok_or("missing from_str owner")?;
    assert!(
        pattern_only_error_path_arm_probe(error_path, owner, counterpart).is_none(),
        "pattern-only selector must not apply when the arm error body changed"
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-rust")]
fn field_selector_limit_refuses_ambiguous_or_computed_subjects() {
    let valid = "fn reason(lease: &Lease) -> u64 {\n    match lease.elapsed {\n        Some(ms) => ms,\n        None => 600,\n    }\n}";
    let owner = self::owner(valid, "reason");
    for line in [2, 3, 4] {
        assert_eq!(
            unresolved_parameter_field_selector(&arm_probe("", line), &owner).as_deref(),
            Some("lease.elapsed")
        );
        // Establishing syntax alone never supplies field value evidence.
        if let Some(selector) = ArmSelector::establish(&arm_probe("None => 600,", line), &owner) {
            assert!(
                !selector.assertion_selects("assert_eq!(reason(&Lease { elapsed: None }), 600)")
            );
        }
    }
    assert!(unresolved_parameter_field_selector(&arm_probe("", 5), &owner).is_none());
    let mut wrong_owner = arm_probe("", 3);
    wrong_owner.owner = None;
    assert!(unresolved_parameter_field_selector(&wrong_owner, &owner).is_none());
    for unsupported in [
        valid.replace("lease.elapsed", "lease.elapsed.as_ref()"),
        valid.replace("lease.elapsed", "lease.inner.elapsed"),
        valid.replace("lease.elapsed", "lease.0"),
        valid.replace("match lease.elapsed", "let lease = other();\n    match lease.elapsed"),
        valid.replace("match lease.elapsed", "if ready() { return 1; }\n    match lease.elapsed"),
        valid.replace("Some(ms) =>", "Some(ms) if ms > 0 =>"),
        valid.replace("Some(ms) => ms,", "Some(ms) => match ms.field { A => 1, B => 2 },"),
        valid.replace("Some(ms) => ms,", "Some(ms) => (|| ms)(),"),
        valid.replace("    match lease.elapsed {", "    (|| match lease.elapsed {").replace("    }\n}", "    })()\n}"),
        valid.replace("lease.elapsed", "unknown.elapsed"),
        "fn reason(lease: &Lease) -> u64 { match lease.elapsed { Some(ms) => ms, None => 600 } }".to_string(),
        "fn reason(lease: &Lease) -> u64 {\n match lease.elapsed { Some(ms) => ms, None => 600 }\n}".to_string(),
    ] {
        let owner = self::owner(&unsupported, "reason");
        for line in 1..=unsupported.lines().count() {
            assert!(unresolved_parameter_field_selector(&arm_probe("", line), &owner).is_none(), "unexpected selector on line {line}: {unsupported}");
        }
    }
}

#[test]
#[cfg(feature = "lang-rust")]
fn a_field_selector_cannot_retain_admission_from_an_older_workspace() -> Result<(), String> {
    use crate::analysis::rust_index::{FileFacts, RustIndex};
    let body = "fn reason(lease: &Lease) -> u64 {\n    match lease.elapsed {\n        Some(ms) => ms,\n        None => 600,\n    }\n}";
    let mut owner = self::owner(body, "reason");
    owner.start_line = 2;
    owner.end_line += 1;
    let selector = ArmSelector::establish(&arm_probe("None => 600,", 5), &owner)
        .ok_or("the direct field selector must establish")?;
    let index = |fallback| {
        let mut index = RustIndex::default();
        index.insert_file(
            "src/lib.rs".into(),
            FileFacts {
                path: "src/lib.rs".into(),
                source: format!("struct Lease {{ elapsed: Option<u64> }}\n{body}").into(),
                used_lexical_fallback: fallback,
                ..FileFacts::default()
            },
            true,
        );
        index
    };
    let assertion = "assert_eq!(reason(&Lease { elapsed: None }), 600)";
    let valid = selector.in_workspace(&index(false), std::iter::empty());
    assert!(valid.assertion_selects(assertion));
    for stale in [&RustIndex::default(), &index(true)] {
        let rebound = valid.clone().in_workspace(stale, std::iter::empty());
        assert!(!rebound.assertion_selects(assertion));
    }
    let imported = std::path::Path::new("tests/external.rs");
    let rebound = valid.in_workspace(&index(false), [imported]);
    assert!(!rebound.assertion_selects(assertion));
    assert!(
        rebound
            .in_workspace(&index(false), std::iter::empty())
            .assertion_selects(assertion)
    );
    Ok(())
}

const REASON: &str = "pub fn reason(x: Option<i32>) -> i32 {\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}\n";

fn reason_selector() -> Result<ArmSelector, String> {
    ArmSelector::establish(&arm_probe("None => 0,", 4), &owner(REASON, "reason"))
        .ok_or_else(|| "premise: the None arm reads its scrutinee from x".to_string())
}

fn oracle(line: usize, text: &str) -> crate::analysis::facts::OracleFact {
    crate::analysis::facts::OracleFact {
        line,
        text: text.to_string(),
        kind: crate::domain::OracleKind::ExactErrorVariant,
        strength: crate::domain::OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

/// `fn check(input, want) { assert_eq!(reason(input), want); }` called
/// as `check(None, 0);` selects the `None` arm, unless the call line is
/// at the call-fact budget: then a dropped call may share the line.
#[test]
fn a_loan_call_line_at_the_call_fact_budget_selects_nothing() -> Result<(), String> {
    use crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
    let tier =
        "pub fn tier(n: u32) -> u32 {\n    match n {\n        0 => 1,\n        _ => 2,\n    }\n}\n";
    let selector = ArmSelector::establish(&arm_probe("0 => 1,", 3), &owner(tier, "tier"))
        .ok_or_else(|| "premise: the 0 arm reads its scrutinee from n".to_string())?;
    let text = "check(0, 1);";
    let assertion_text = "assert_eq!(tier(input), want);";
    let loan = HelperLoan {
        name: "check".to_string(),
        helper: "fn check(input: u32, want: u32) { assert_eq!(tier(input), want); }".to_string(),
        parameters: vec!["input".to_string(), "want".to_string()],
        call_lines: vec![2],
        eager_call_lines: Vec::new(),
    };
    let call_fact = || crate::analysis::facts::CallFact {
        line: 2,
        name: "check".to_string(),
        text: text.into(),
    };
    let mut test = test_with("fn t() {\n    check(0, 1);\n}\n");
    test.calls = vec![call_fact()].into();
    let selects = |test: &TestSummary| selector.loan_selects(test, assertion_text, &loan);
    assert!(
        selects(&test),
        "control: one helper call on the line selects"
    );
    // Same-name, same-text facts pass the "every fact is the helper
    // call" check, so only the budget guard can refuse the full line.
    test.calls = (0..MAX_CALL_FACTS_PER_LINE).map(|_| call_fact()).collect();
    assert!(
        !selects(&test),
        "a line at the budget may hide a foreign call"
    );
    test.calls.truncate(MAX_CALL_FACTS_PER_LINE - 1);
    assert!(
        selects(&test),
        "control: one fact under the budget still selects"
    );
    Ok(())
}

/// #6616: an admitted exact pattern pin selects the trailing `_` arm
/// only through an input that misses every sibling literal; a pin the
/// admission refused selects nothing.
#[test]
fn an_admitted_pattern_pin_selects_the_wildcard_arm_by_its_input() -> Result<(), String> {
    let units = "pub fn parse_unit(raw: &str) -> Result<u32, UnitError> {\n    match raw {\n        \"\" => Err(UnitError::Blank),\n        \"k\" => Ok(1_000),\n        _ => Err(UnitError::Unknown),\n    }\n}\n";
    let mut probe = arm_probe("_ => Err(UnitError::Blank),", 5);
    probe.before = Some("_ => Err(UnitError::Unknown),".to_string());
    let mut test = test_with(
        "fn t() {\n    assert_matches!(parse_unit(\"q\"), Err(UnitError::Unknown));\n    assert_matches!(parse_unit(\"k\"), Ok(1_000));\n    assert_matches!(parse_unit(\"\"), Err(UnitError::Blank));\n    assert_matches!(parse_unit(\"z\"), Err(UnitError::Unknown));\n}\n",
    );
    test.assertions = vec![
        oracle(
            2,
            "assert_matches!(parse_unit(\"q\"), Err(UnitError::Unknown));",
        ),
        oracle(3, "assert_matches!(parse_unit(\"k\"), Ok(1_000));"),
        oracle(
            4,
            "assert_matches!(parse_unit(\"\"), Err(UnitError::Blank));",
        ),
        oracle(
            5,
            "assert_matches!(parse_unit(\"z\"), Err(UnitError::Unknown));",
        ),
    ];
    let selector = ArmSelector::establish(&probe, &owner(units, "parse_unit"))
        .ok_or_else(|| "premise: the `_` arm reads its scrutinee from raw".to_string())?
        .with_pattern_pins([&test], |_, assertion| {
            // The admission refused line 5 (say, after a `return;`).
            (assertion.line != 5).then(|| {
                let open = assertion.text.find('(').unwrap_or(0) + 1;
                let close = assertion.text.find(", ").unwrap_or(open);
                assertion.text[open..close].to_string()
            })
        });
    let selects = |index: usize| selector.pattern_pin_selects(&test, &test.assertions[index]);
    assert!(selects(0), "\"q\" misses every sibling literal");
    assert!(!selects(1), "\"k\" selects a sibling arm");
    assert!(!selects(2), "\"\" selects a sibling arm");
    assert!(!selects(3), "a refused pin selects nothing");
    // The text-only reader never reads a pattern pin as a comparison.
    assert!(!selector.assertion_selects(&test.assertions[0].text));
    Ok(())
}

#[test]
fn sibling_variant_input_selects_other_arm() -> Result<(), String> {
    let selector = reason_selector()?;
    let observed = selector
        .observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n}\n",
        ))
        .ok_or_else(|| "premise: the owner call is readable".to_string())?;
    assert_eq!(observed.inputs, vec!["Some(5)".to_string()]);
    assert_eq!(observed.selection, ArmSelection::SelectsOther);
    Ok(())
}

#[test]
fn matching_input_selects_and_any_selecting_call_wins() -> Result<(), String> {
    let selector = reason_selector()?;
    let observed = selector
        .observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n    assert_eq!(reason(None), 0);\n}\n",
        ))
        .ok_or_else(|| "premise: both owner calls are readable".to_string())?;
    assert_eq!(observed.selection, ArmSelection::Selects);
    assert!(selector.assertion_selects("assert_eq!(reason(None), 0);"));
    assert!(!selector.assertion_selects("assert_eq!(reason(Some(5)), 6);"));
    // A variant named only on the expected side is not an input.
    assert!(!selector.assertion_selects("assert_eq!(reason(Some(5)), None);"));
    Ok(())
}

#[test]
fn opaque_or_unreadable_inputs_never_select_other() -> Result<(), String> {
    let selector = reason_selector()?;
    let variable = selector
        .observed_inputs(&test_with(
            "fn t() {\n    let x = Some(5);\n    assert_eq!(reason(x), 6);\n}\n",
        ))
        .ok_or_else(|| "premise: the call is readable".to_string())?;
    assert_eq!(variable.selection, ArmSelection::Unknown);
    // A function pointer may be called with any input.
    assert_eq!(
        selector.observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n    let _ = [None].map(reason);\n}\n",
        )),
        None
    );
    // A call split across lines is not read.
    assert_eq!(
        selector.observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(reason(\n        Some(5)), 6);\n}\n",
        )),
        None
    );
    // No owner call at all: the test may reach the arm another way.
    assert_eq!(
        selector.observed_inputs(&test_with("fn t() {\n    assert_eq!(other(1), 2);\n}\n")),
        None
    );
    Ok(())
}

#[test]
fn receiver_scrutinee_reads_glob_imported_variants() -> Result<(), String> {
    let body = "pub fn apply_to_variant(self, variant: &str) -> String {\n    match self {\n        None | PascalCase => variant.to_owned(),\n        LowerCase => str::to_ascii_lowercase(variant),\n        UpperCase => variant.to_ascii_uppercase(),\n    }\n}\n";
    let mut apply = owner(body, "apply_to_variant");
    apply.impl_context = crate::analysis::facts::FunctionImplContext::Impl {
        self_type: "RenameRule".to_string(),
    };
    let selector = ArmSelector::establish(
        &arm_probe("LowerCase => str::to_ascii_lowercase(variant),", 4),
        &apply,
    )
    .ok_or_else(|| "premise: the arm reads its scrutinee from self".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(LowerCase.apply_to_variant(original), lower);"));
    assert!(
        selector.assertion_selects(
            "assert_eq!(RenameRule::LowerCase.apply_to_variant(original), lower);"
        )
    );
    assert!(
        !selector.assertion_selects("assert_eq!(UpperCase.apply_to_variant(original), upper);")
    );
    // A same-named variant of another enum is not this scrutinee's input.
    assert!(
        !selector.assertion_selects(
            "assert_eq!(OtherRule::LowerCase.apply_to_variant(original), lower);"
        )
    );
    // A computed receiver is not an input this module reads.
    assert!(!selector.assertion_selects("assert_eq!(rule().apply_to_variant(original), lower);"));
    // A same-named type outside the workspace is another type.
    assert!(!selector.assertion_selects(
        "assert_eq!(other_crate::RenameRule::LowerCase.apply_to_variant(original), lower);"
    ));
    assert!(!selector.assertion_selects(
        "assert_eq!(::other_crate::RenameRule::LowerCase.apply_to_variant(original), lower);"
    ));
    assert!(selector.assertion_selects(
        "assert_eq!(crate::RenameRule::LowerCase.apply_to_variant(original), lower);"
    ));
    Ok(())
}

#[test]
fn an_inequality_never_selects() -> Result<(), String> {
    let selector = reason_selector()?;
    assert!(selector.assertion_selects("assert_eq!(reason(None), 0);"));
    // `None => 0` changed to `None => 1` passes `!= 2` either way.
    assert!(!selector.assertion_selects("assert_ne!(reason(None), 2);"));
    assert!(!selector.assertion_selects("debug_assert_ne!(reason(None), 2);"));
    assert!(!selector.assertion_selects("prop_assert_ne!(reason(None), 2);"));
    assert!(selector.assertion_selects("debug_assert_eq!(reason(None), 0);"));
    // A bound owner result may stand on the expected side.
    assert!(selector.binds_owner_result(&test_with(
        "fn t() {\n    let expected = reason(None);\n    assert_eq!(reason(None), expected);\n}\n"
    )));
    assert!(!selector.binds_owner_result(&test_with(
        "fn t() {\n    let expected = 0;\n    assert_eq!(reason(None), expected);\n}\n"
    )));
    // Both sides run the arm, so the comparison holds whatever it yields.
    assert!(!selector.assertion_selects("assert_eq!(reason(None), (reason(None)));"));
    assert!(!selector.assertion_selects("assert_eq!(reason(None), reason(None) + 0);"));
    Ok(())
}

#[test]
fn a_bare_variant_imported_from_another_enum_is_not_read() -> Result<(), String> {
    let body = "pub fn apply_to_variant(self, variant: &str) -> String {\n    match self {\n        None | PascalCase => variant.to_owned(),\n        LowerCase => str::to_ascii_lowercase(variant),\n        UpperCase => variant.to_ascii_uppercase(),\n    }\n}\n";
    let mut apply = owner(body, "apply_to_variant");
    apply.impl_context = crate::analysis::facts::FunctionImplContext::Impl {
        self_type: "RenameRule".to_string(),
    };
    let mut selector = ArmSelector::establish(
        &arm_probe("LowerCase => str::to_ascii_lowercase(variant),", 4),
        &apply,
    )
    .ok_or_else(|| "premise: the arm reads its scrutinee from self".to_string())?;
    let test =
        test_with("fn t() {\n    assert_eq!(LowerCase.apply_to_variant(original), lower);\n}\n");
    let with_imports = |selector: &mut ArmSelector, source: &str| {
        selector.test_imports = Some(
            [(test.file.clone(), flattened_use_paths(source))]
                .into_iter()
                .collect(),
        );
    };
    with_imports(&mut selector, "use crate::RenameRule::*;\nuse super::*;\n");
    assert_eq!(
        selector
            .observed_inputs(&test)
            .map(|observed| observed.selection),
        Some(ArmSelection::Selects)
    );
    with_imports(
        &mut selector,
        "use crate::{RenameRule::{LowerCase, UpperCase}};\n",
    );
    assert_eq!(
        selector
            .observed_inputs(&test)
            .map(|observed| observed.selection),
        Some(ArmSelection::Selects)
    );
    for foreign in [
        "use other_crate::OtherRule::LowerCase;\n",
        "use other_crate::{OtherRule::{LowerCase}};\n",
        "use other_crate::OtherRule::*;\n",
        "use crate::RenameRule::UpperCase as LowerCase;\n",
        "use other_crate::RenameRule::LowerCase;\n",
        "use other_crate::RenameRule::*;\n",
    ] {
        with_imports(&mut selector, foreign);
        assert_eq!(selector.observed_inputs(&test), None, "{foreign}");
    }
    // A test file whose imports were not read is ambiguous.
    selector.test_imports = Some(Default::default());
    assert_eq!(selector.observed_inputs(&test), None);
    // A same-named type imported from outside the workspace is another type.
    let qualified = test_with(
        "fn t() {\n    assert_eq!(RenameRule::LowerCase.apply_to_variant(original), lower);\n}\n",
    );
    let with_qualified_imports = |selector: &mut ArmSelector, source: &str| {
        selector.test_imports = Some(
            [(qualified.file.clone(), flattened_use_paths(source))]
                .into_iter()
                .collect(),
        );
    };
    with_qualified_imports(&mut selector, "use other_crate::RenameRule;\n");
    assert_eq!(selector.observed_inputs(&qualified), None);
    with_qualified_imports(&mut selector, "use crate::RenameRule;\n");
    assert_eq!(
        selector
            .observed_inputs(&qualified)
            .map(|observed| observed.selection),
        Some(ArmSelection::Selects)
    );
    Ok(())
}

#[test]
fn a_lowercase_name_the_owner_file_may_resolve_to_a_constant_is_not_a_binding() -> Result<(), String>
{
    let body = "pub fn pick(n: u8) -> u8 {\n    match n {\n        target => 10,\n    }\n}\n";
    let selector = ArmSelector::establish(&arm_probe("target => 10,", 3), &owner(body, "pick"))
        .ok_or_else(|| "premise: the arm reads its scrutinee from n".to_string())?;
    let test = test_with("fn t() {\n    assert_eq!(pick(2), 10);\n}\n");
    let judged = |source: Option<&str>| {
        let mut selector = selector.clone();
        selector.demote_constant_bindings(source);
        selector
            .observed_inputs(&test)
            .map(|observed| observed.selection)
    };
    assert_eq!(judged(Some(body)), Some(ArmSelection::Selects));
    for constant in [
        "const target: u8 = 1;\n",
        "static target: u8 = 1;\n",
        "use crate::limits::target;\n",
        "use crate::limits::*;\n",
    ] {
        let source = format!("{constant}{body}");
        assert_eq!(
            judged(Some(&source)),
            Some(ArmSelection::Unknown),
            "{constant}"
        );
    }
    // An enum glob brings in CamelCase variants only.
    assert_eq!(
        judged(Some(&format!("use Rule::*;\n{body}"))),
        Some(ArmSelection::Selects)
    );
    // An item macro may declare the constant (#7863).
    for macro_item in [
        "macro_rules! def_const { ($n:ident) => { const $n: u8 = 0; }; }\ndef_const!(target);\n",
        "def_const!(target);\n",
    ] {
        let source = format!("{macro_item}{body}");
        assert_eq!(
            judged(Some(&source)),
            Some(ArmSelection::Unknown),
            "{macro_item}"
        );
    }
    // An owner file that was not read may declare anything.
    assert_eq!(judged(None), Some(ArmSelection::Unknown));
    Ok(())
}

#[test]
fn may_name_constant_ignores_inline_test_module_super_glob() {
    let label = concat!(
        "pub fn label(n: u8) -> &'static str {\n",
        "    match n {\n",
        "        0 => \"zero\",\n",
        "        other => \"many\",\n",
        "    }\n",
        "}\n",
    );
    let inline_tests = concat!(
        "#[cfg(test)]\n",
        "mod tests {\n",
        "    use super::*;\n",
        "    #[test]\n",
        "    fn t() {\n",
        "        assert_eq!(label(5), \"many\");\n",
        "    }\n",
        "}\n",
    );
    assert!(
        !may_name_constant(&format!("{label}{inline_tests}"), "other"),
        "inline mod use super::* must not demote a binding arm"
    );
    assert!(
        may_name_constant(&format!("use super::*;\n{label}"), "other"),
        "file-root use super::* may still rebind"
    );
    assert!(
        may_name_constant(
            &format!("const other: u8 = 1;\n{label}{inline_tests}"),
            "other"
        ),
        "declared const still counts"
    );
    assert!(
        may_name_constant(&format!("use some_mod::*;\n{label}"), "other"),
        "non-super module globs unchanged"
    );
}

fn resolve_with(selector: &ArmSelector, source: Option<&str>) -> ArmSelector {
    let mut selector = selector.clone();
    let declared =
        source
            .zip(selector.bare_scrutinee_type.clone())
            .and_then(|(source, type_name)| {
                declared_enum_variants(source, &type_name, &selector.owner)
            });
    selector.resolve_uncased_variants(declared);
    selector
}

fn uncased_selection_of(selector: &ArmSelector, owner_call: &str) -> Option<ArmSelection> {
    selector
        .observed_inputs(&test_with(&format!(
            "fn t() {{\n    assert_eq!({owner_call}, 0);\n}}\n"
        )))
        .map(|observed| observed.selection)
}

const KIND: &str =
    "pub fn f(k: Kind) -> i32 {\n    match k {\n        Kind::A => 1,\n        _ => 0,\n    }\n}\n";

/// #7670: an input that moved from the changed arm to a later uncased
/// arm earns moved-input credit once that later arm reads as the
/// declared variant, and none while `Kind` is undeclared.
#[test]
fn a_later_uncased_arm_resolves_for_moved_input_credit() -> Result<(), String> {
    let body = "pub fn f(k: Kind) -> i32 {\n    match k {\n        Kind::A => 1,\n        Kind::B => 2,\n        _ => 0,\n    }\n}\n";
    let mut narrowed = arm_probe("Kind::A => 1,", 3);
    narrowed.before = Some("Kind::A | Kind::B =>".to_string());
    let selector = ArmSelector::establish(&narrowed, &owner(body, "f"))
        .ok_or_else(|| "premise: the narrowed arm is readable".to_string())?;
    let declared = format!("pub enum Kind {{\n    A,\n    B,\n    C,\n}}\n{body}");
    let resolved = resolve_with(&selector, Some(&declared));
    assert!(resolved.assertion_selects("assert_eq!(f(Kind::B), 2);"));
    // An input that stayed in this arm earns nothing from moving.
    assert!(!resolved.assertion_selects("assert_eq!(f(Kind::C), 0);"));
    let undeclared = resolve_with(&selector, Some(body));
    assert!(!undeclared.assertion_selects("assert_eq!(f(Kind::B), 2);"));
    Ok(())
}

#[test]
fn uncased_variants_read_only_when_the_owner_file_declares_the_enum() -> Result<(), String> {
    let selector = ArmSelector::establish(&arm_probe("_ => 0,", 4), &owner(KIND, "f"))
        .ok_or_else(|| "premise: the arm reads its scrutinee from k".to_string())?;
    let judged = |source: Option<&str>, input: &str| {
        uncased_selection_of(&resolve_with(&selector, source), &format!("f({input})"))
    };
    let declared = format!("pub enum Kind {{\n    A,\n    B,\n}}\n{KIND}");
    assert_eq!(
        judged(Some(&declared), "Kind::A"),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        judged(Some(&declared), "Kind::B"),
        Some(ArmSelection::Selects)
    );
    // Every source below declares `enum Kind { A, .. }` too, except the
    // first two, so each refusal is what keeps `Kind::A` unreadable: it
    // may be a constant, which a pattern compares by value.
    for source in [
        None,
        Some(KIND.to_string()),
        Some(format!(
            "pub enum Kind {{ A, B }}\npub struct Kind(u8);\n{KIND}"
        )),
        Some(format!(
            "pub enum Kind {{ A, B }}\npub union Kind {{ a: u8 }}\n{KIND}"
        )),
        Some(format!(
            "pub enum Kind {{ A, B }}\npub trait Kind {{}}\n{KIND}"
        )),
        Some(format!("enum Kind {{ A, B }}\ntype Kind = u8;\n{KIND}")),
        Some(format!("use other::Kind;\nenum Kind {{ A, B }}\n{KIND}")),
        Some(format!(
            "use other::Thing as Kind;\nenum Kind {{ A, B }}\n{KIND}"
        )),
        Some(format!(
            "use other::Kind::{{self}};\nenum Kind {{ A, B }}\n{KIND}"
        )),
        Some(format!(
            "use crate::flags::*;\nenum Kind {{ A, B }}\n{KIND}"
        )),
        Some(format!(
            "bitflags! {{ struct Kind: u8 {{ const A = 1; }} }}\nmod legacy {{\n    pub enum Kind {{ A, B }}\n}}\n{KIND}"
        )),
        Some(format!(
            "mod a {{\n    enum Kind {{ A }}\n}}\nmod b {{\n    enum Kind {{ A, B }}\n}}\n{KIND}"
        )),
        Some(format!("enum Kind {{ Alpha, B }}\n{KIND}")),
    ] {
        assert_eq!(
            judged(source.as_deref(), "Kind::A"),
            Some(ArmSelection::Unknown),
            "{source:?}"
        );
    }
    // A file-root `use super::*` brings in another file's items.
    assert_eq!(
        judged(Some(&format!("use super::*;\n{declared}")), "Kind::A"),
        Some(ArmSelection::Unknown)
    );
    // In an inline test module it brings in only this file's items.
    let inline_tests = format!("{declared}#[cfg(test)]\nmod tests {{\n    use super::*;\n}}\n");
    assert_eq!(
        judged(Some(&inline_tests), "Kind::A"),
        Some(ArmSelection::SelectsOther)
    );
    // A variant glob of the enum itself binds no type name.
    assert_eq!(
        judged(Some(&format!("use Kind::*;\n{declared}")), "Kind::A"),
        Some(ArmSelection::SelectsOther)
    );
    // Another type's uncased name is never this enum's variant.
    assert_eq!(
        judged(Some(&declared), "Other::A"),
        Some(ArmSelection::Unknown)
    );
    Ok(())
}

/// #7692: an unread attribute or derive on the owner, or on an item in
/// its body, may declare a local `Kind` whose `A` is a constant.
#[test]
fn an_owner_attr_or_body_derive_that_may_declare_kind_is_unread() -> Result<(), String> {
    let selector = ArmSelector::establish(&arm_probe("_ => 0,", 4), &owner(KIND, "f"))
        .ok_or_else(|| "premise: the arm reads its scrutinee from k".to_string())?;
    let judged =
        |source: &str| uncased_selection_of(&resolve_with(&selector, Some(source)), "f(Kind::A)");
    let declared = format!("pub enum Kind {{\n    A,\n    B,\n}}\n{KIND}");
    assert_eq!(judged(&declared), Some(ArmSelection::SelectsOther));
    // Builtin attributes and standard derives expand to no item, so the
    // uncased read stands; a sibling function's proc-macro attribute
    // cannot reach the match.
    for source in [
        format!("pub enum Kind {{ A, B }}\n#[inline]\n{KIND}"),
        format!("pub enum Kind {{ A, B }}\n#[must_use]\n{KIND}"),
        format!("pub enum Kind {{ A, B }}\n#[shadowing_attr]\npub fn g() {{}}\n{KIND}"),
    ] {
        assert_eq!(
            judged(&source),
            Some(ArmSelection::SelectsOther),
            "{source}"
        );
    }
    let local_body = "pub fn f(k: Kind) -> i32 {\n    #[derive(Clone)]\n    struct Local;\n    match k {\n        Kind::A => 1,\n        _ => 0,\n    }\n}\n";
    assert_eq!(
        judged(&format!("pub enum Kind {{ A, B }}\n{local_body}")),
        Some(ArmSelection::SelectsOther)
    );
    // A glob of the enum's own variants cannot name an attribute macro.
    assert_eq!(
        judged(&format!(
            "pub enum Kind {{ A, B }}\nuse Kind::*;\n#[inline]\n{KIND}"
        )),
        Some(ArmSelection::SelectsOther)
    );
    // Each source below declares `enum Kind { A, B }` too, so the
    // refusal is the unread expansion: `Kind::A` may be a constant.
    for source in [
        format!("pub enum Kind {{ A, B }}\n#[shadowing_attr]\n{KIND}"),
        format!("pub enum Kind {{ A, B }}\n#[cfg_attr(all(), shadowing)]\n{KIND}"),
        format!("use pm::inline;\npub enum Kind {{ A, B }}\n#[inline]\n{KIND}"),
        format!(
            "pub enum Kind {{ A, B }}\n{}",
            local_body.replace("#[derive(Clone)]", "#[derive(Shadowing)]")
        ),
    ] {
        assert_eq!(judged(&source), Some(ArmSelection::Unknown), "{source}");
    }
    Ok(())
}

#[test]
fn an_uncased_pattern_reads_only_through_the_bare_scrutinee_type() -> Result<(), String> {
    let declared = "pub enum Method {\n    GET,\n    POST,\n    PUT,\n}\n";
    let judged = |arms: &str, input: &str| -> Result<Option<ArmSelection>, String> {
        let body = format!(
            "pub fn f(m: Method) -> i32 {{\n    match m {{\n{arms}\n        _ => 0,\n    }}\n}}\n"
        );
        let selector = ArmSelector::establish(&arm_probe("_ => 0,", 4), &owner(&body, "f"))
            .ok_or_else(|| "premise: the arm reads its scrutinee from m".to_string())?;
        let source = format!("{declared}{body}");
        Ok(uncased_selection_of(
            &resolve_with(&selector, Some(&source)),
            &format!("f({input})"),
        ))
    };
    // A multi-letter uncased variant.
    assert_eq!(
        judged("        Method::GET => 1,", "Method::GET")?,
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        judged("        Method::GET => 1,", "Method::POST")?,
        Some(ArmSelection::Selects)
    );
    // `Other::GET` and `presets::Method::GET` may be constants of other
    // types, which could equal `Method::POST`.
    for earlier in [
        "        Other::GET => 1,",
        "        presets::Method::GET => 1,",
    ] {
        assert_eq!(
            judged(earlier, "Method::POST")?,
            Some(ArmSelection::Unknown),
            "{earlier}"
        );
    }
    Ok(())
}

#[test]
fn self_names_the_scrutinee_enum_only_in_its_own_impl() -> Result<(), String> {
    let judged = |impl_type: &str, body: &str, input: &str| -> Result<_, String> {
        let mut function = owner(body, "f");
        function.impl_context = crate::analysis::facts::FunctionImplContext::Impl {
            self_type: impl_type.to_string(),
        };
        let selector = ArmSelector::establish(&arm_probe("_ => 0,", 4), &function)
            .ok_or_else(|| "premise: the arm reads its scrutinee".to_string())?;
        let source = format!("pub enum Kind {{ A, B }}\nimpl {impl_type} {{\n{body}}}\n");
        Ok(uncased_selection_of(
            &resolve_with(&selector, Some(&source)),
            input,
        ))
    };
    let on_parameter = "pub fn f(k: Kind) -> i32 {\n    match k {\n        Self::A => 1,\n        _ => 0,\n    }\n}\n";
    // In `impl Router`, `Self::A` is a `Router` constant: it may equal
    // `Kind::B`, so a `Kind::B` input is not shown to reach `_`.
    assert_eq!(
        judged("Router", on_parameter, "Router::f(Kind::B)")?,
        Some(ArmSelection::Unknown)
    );
    assert_eq!(
        judged("Kind", on_parameter, "Kind::f(Kind::B)")?,
        Some(ArmSelection::Selects)
    );
    // A test-side `Self::B` names the test's own impl type, which the
    // owner's `impl Kind` says nothing about.
    assert_eq!(
        judged("Kind", on_parameter, "Kind::f(Self::B)")?,
        Some(ArmSelection::Unknown)
    );
    let on_receiver = "pub fn f(self) -> i32 {\n    match self {\n        Self::A => 1,\n        _ => 0,\n    }\n}\n";
    assert_eq!(
        judged("Kind", on_receiver, "Kind::A.f()")?,
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        judged("Kind", on_receiver, "Kind::B.f()")?,
        Some(ArmSelection::Selects)
    );
    Ok(())
}

#[test]
fn uncased_variants_need_an_unqualified_scrutinee_type() -> Result<(), String> {
    let body = KIND.replace("k: Kind", "k: crate::Kind");
    let selector = ArmSelector::establish(&arm_probe("_ => 0,", 4), &owner(&body, "f"))
        .ok_or_else(|| "premise: the arm reads its scrutinee from k".to_string())?;
    let source = format!("pub enum Kind {{ A, B }}\n{body}");
    assert_eq!(
        uncased_selection_of(&resolve_with(&selector, Some(&source)), "f(Kind::B)"),
        Some(ArmSelection::Unknown)
    );
    Ok(())
}

#[test]
fn a_changed_uncased_pattern_resolves_both_sides() -> Result<(), String> {
    let body = "pub fn f(k: Kind) -> i32 {\n    match k {\n        Kind::A | Kind::B => 1,\n        _ => 0,\n    }\n}\n";
    let source = format!("pub enum Kind {{ A, B, C, D }}\n{body}");
    let changed = |before: &str| -> Result<ArmSelector, String> {
        let mut probe = arm_probe("Kind::A | Kind::B => 1,", 3);
        probe.before = Some(before.to_string());
        ArmSelector::establish(&probe, &owner(body, "f"))
            .ok_or_else(|| "premise: the arm reads its scrutinee from k".to_string())
    };
    let selector = changed("Kind::A | Kind::C => 1,")?;
    let resolved = resolve_with(&selector, Some(&source));
    // Neither pattern takes `Kind::D`; the old one took `Kind::C`.
    assert_eq!(
        uncased_selection_of(&resolved, "f(Kind::D)"),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        uncased_selection_of(&resolved, "f(Kind::C)"),
        Some(ArmSelection::Unknown)
    );
    assert_eq!(
        uncased_selection_of(&resolve_with(&selector, None), "f(Kind::D)"),
        Some(ArmSelection::Unknown)
    );
    // An original pattern that cannot be read stays unreadable.
    let unreadable = changed("Kind::A => 1, Kind::C => 1,")?;
    if unreadable.changed_from != Some(None) {
        return Err(format!(
            "premise: a two-arm old line is unreadable, got {:?}",
            unreadable.changed_from
        ));
    }
    let resolved = resolve_with(&unreadable, Some(&source));
    assert_eq!(resolved.changed_from, Some(None));
    assert_eq!(
        uncased_selection_of(&resolved, "f(Kind::D)"),
        Some(ArmSelection::Unknown)
    );
    Ok(())
}

#[test]
fn a_test_file_that_may_rebind_the_type_is_refused() {
    let roots = ["crate", "self", "super", "Self", "my_crate"].map(str::to_string);
    let rebinds = |source: &str| test_file_may_rebind(source, "Kind", &roots);
    for source in [
        "struct Kind;\nimpl Kind { const A: u8 = 1; }\n",
        "pub(crate) enum Kind { A }\n",
        "type Kind = my_crate::Other;\n",
        "use my_crate::Other as Kind;\n",
        "use my_crate::presets::*;\n",
        "use other::*;\n",
    ] {
        assert!(rebinds(source), "{source}");
    }
    for source in [
        "use my_crate::{Kind, f};\nfn t() { f(Kind::A); }\n",
        "use my_crate::*;\n",
        "use super::*;\n",
        "use my_crate::Kind::*;\n",
        "struct KindHolder;\nfn kind() {}\n// struct Kind\n",
    ] {
        assert!(!rebinds(source), "{source}");
    }
}

#[test]
fn integer_arms_compare_by_value() -> Result<(), String> {
    let body = "fn max_scalar_value(nbytes: usize) -> u32 {\n    match nbytes {\n        1 => 0x007F,\n        2 => 0x7FF,\n        3 => 0xFFFF,\n        _ => unreachable!(),\n    }\n}\n";
    let selector = ArmSelector::establish(
        &arm_probe("2 => 0x7FF,", 4),
        &owner(body, "max_scalar_value"),
    )
    .ok_or_else(|| "premise: the arm reads its scrutinee from nbytes".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(max_scalar_value(2), 0x07FF);"));
    assert!(selector.assertion_selects("assert_eq!(max_scalar_value(0x2usize), 2047);"));
    assert!(!selector.assertion_selects("assert_eq!(max_scalar_value(3), 0xFFFF);"));
    assert_eq!(
        selector
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(max_scalar_value(3), 0xFFFF);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::SelectsOther)
    );
    Ok(())
}

#[test]
fn char_literal_arms_compare_by_value() -> Result<(), String> {
    // The arm-head reader once masked char literals as comments, so
    // `'C' | 'S' =>` read as `|` and no char arm established.
    let body = "pub fn suit_color(suit: char) -> &'static str {\n    match suit {\n        'H' | 'D' => \"red\",\n        'S' | 'C' => \"black\",\n        _ => \"unknown\",\n    }\n}\n";
    let selector = ArmSelector::establish(
        &arm_probe("'S' | 'C' => \"black\",", 4),
        &owner(body, "suit_color"),
    )
    .ok_or_else(|| "premise: the char arm reads its scrutinee from suit".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(suit_color('S'), \"black\");"));
    assert!(selector.assertion_selects("assert_eq!(suit_color('C'), \"black\");"));
    assert!(!selector.assertion_selects("assert_eq!(suit_color('H'), \"red\");"));
    Ok(())
}

#[test]
fn byte_literal_arms_compare_as_their_integer_values() -> Result<(), String> {
    // shlex's `double_quoted_ok` shape (#18957): before, `b'…'` read as
    // opaque on both sides, so no test could confirm the arm.
    let body = "fn double_quoted_ok(c: u8) -> bool {\n    match c {\n        b'$' | b'`' | b'\"' | b'\\\\' => false,\n        _ => true,\n    }\n}\n";
    let selector = ArmSelector::establish(
        &arm_probe("b'$' | b'`' | b'\"' | b'\\\\' => false,", 3),
        &owner(body, "double_quoted_ok"),
    )
    .ok_or_else(|| "premise: the byte arm reads its scrutinee from c".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(double_quoted_ok(b'\\\\'), false);"));
    assert!(selector.assertion_selects("assert_eq!(double_quoted_ok(b'\"'), false);"));
    // A byte literal is its `u8` value.
    assert!(selector.assertion_selects("assert_eq!(double_quoted_ok(36), false);"));
    assert!(!selector.assertion_selects("assert_eq!(double_quoted_ok(b'a'), true);"));

    assert_eq!(literal_value("b'a'"), Some(LiteralValue::Int(97)));
    assert_eq!(literal_value("b'\\n'"), Some(LiteralValue::Int(10)));
    assert_eq!(literal_value("b'\\x7f'"), Some(LiteralValue::Int(127)));
    // A non-ASCII escape, a unicode escape and a byte string stay unknown.
    for text in ["b'\\xff'", "b'\\u{41}'", "b\"a\"", "b'ab'"] {
        assert_eq!(literal_value(text), None, "{text}");
    }
    assert_eq!(
        integer_range("b'a'..=b'z'"),
        Some(PatternHead::IntRange {
            start: Some(97),
            end: Some(122)
        })
    );
    Ok(())
}

#[test]
fn escaped_char_literal_arms_match_decoded_inputs() -> Result<(), String> {
    let cases = [
        ("'\\n' => 1,", "'\\n'", 1),
        ("'\\\\' => 2,", "'\\\\'", 2),
        ("'\\'' => 3,", "'\\''", 3),
        ("'\\x41' => 4,", "'\\x41'", 4),
        ("'\\u{e9}' => 5,", "'\\u{e9}'", 5),
    ];
    for (arm, input, want) in cases {
        let body = format!(
            "pub fn code(c: char) -> u32 {{\n    match c {{\n        {arm}\n        _ => 0,\n    }}\n}}\n"
        );
        let selector = ArmSelector::establish(&arm_probe(arm, 3), &owner(&body, "code"))
            .ok_or_else(|| format!("premise: arm {arm} should establish"))?;
        assert!(
            selector.assertion_selects(&format!("assert_eq!(code({input}), {want});")),
            "arm {arm} with input {input}"
        );
    }
    let newline_body = "pub fn code(c: char) -> u32 {\n    match c {\n        '\\n' => 1,\n        _ => 0,\n    }\n}\n";
    let selector =
        ArmSelector::establish(&arm_probe("'\\n' => 1,", 3), &owner(newline_body, "code"))
            .ok_or_else(|| "premise: newline arm".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(code('n'), 1);"));
    Ok(())
}

#[test]
fn invalid_escaped_char_literals_stay_unknown() {
    assert_eq!(literal_value("'\\q'"), None);
    assert_eq!(literal_value("'\\u{110000}'"), None);
    assert_eq!(literal_value("'\\u{_}'"), None);
    assert_eq!(literal_value("'\\u{_41}'"), None);
    assert_eq!(literal_value("'\\u{0000000}'"), None);
}

#[test]
fn escaped_char_literals_decode_for_literal_value() {
    assert_eq!(
        literal_value("'\\n'"),
        Some(LiteralValue::Char("\n".to_string()))
    );
    assert_eq!(
        literal_value("'\\\\'"),
        Some(LiteralValue::Char("\\".to_string()))
    );
    assert_eq!(
        literal_value("'\\''"),
        Some(LiteralValue::Char("'".to_string()))
    );
    assert_eq!(
        literal_value("'\\x41'"),
        Some(LiteralValue::Char("A".to_string()))
    );
    assert_eq!(
        literal_value("'\\u{e9}'"),
        Some(LiteralValue::Char("é".to_string()))
    );
}

#[test]
fn integer_scrutinee_arithmetic_evaluates_the_input() -> Result<(), String> {
    // RIPR-SPEC-0229 decision 6: `status / 100` reads `301` as `3`.
    let body = "pub fn http_class(status: u16) -> &'static str {\n    match status / 100 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n";
    let selector = ArmSelector::establish(
        &arm_probe("3 => \"redirect\",", 4),
        &owner(body, "http_class"),
    )
    .ok_or_else(|| "premise: the arm reads status / 100".to_string())?;
    assert_eq!(selector.scrutinee(), "status");
    assert!(selector.assertion_selects("assert_eq!(http_class(301), \"redirect\");"));
    assert!(selector.assertion_selects("assert_eq!(http_class(399), \"redirect\");"));
    assert!(!selector.assertion_selects("assert_eq!(http_class(404), \"other\");"));
    assert!(!selector.assertion_selects("assert_eq!(http_class(code), \"redirect\");"));
    let remainder = "pub fn weekday(day: i64) -> &'static str {\n    match day % 7 {\n        0 => \"sun\",\n        6 => \"sat\",\n        _ => \"weekday\",\n    }\n}\n";
    let selector =
        ArmSelector::establish(&arm_probe("6 => \"sat\",", 4), &owner(remainder, "weekday"))
            .ok_or_else(|| "premise: the arm reads day % 7".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(weekday(13), \"sat\");"));
    assert!(!selector.assertion_selects("assert_eq!(weekday(14), \"sun\");"));
    // Rust's remainder keeps the dividend's sign: -1 % 7 is -1, not 6.
    assert!(!selector.assertion_selects("assert_eq!(weekday(-1), \"sat\");"));
    // Only a primitive integer parameter, one operator and a positive
    // literal divisor are read.
    for unread in [
        "pub fn http_class(status: Code) -> &'static str {\n    match status / 100 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
        "pub fn http_class(status: u16) -> &'static str {\n    match status / 0 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
        "pub fn http_class(status: u16, by: u16) -> &'static str {\n    match status / by {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
        "pub fn http_class(status: u16) -> &'static str {\n    match status / 10 / 10 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
        "pub fn http_class(status: u16) -> &'static str {\n    match status * 100 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
        "pub fn http_class(mut status: u16) -> &'static str {\n    status += 1;\n    match status / 100 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n",
    ] {
        let line = unread
            .lines()
            .position(|line| line.contains("3 =>"))
            .map_or(0, |at| at + 1);
        assert!(
            ArmSelector::establish(
                &arm_probe("3 => \"redirect\",", line),
                &owner(unread, "http_class")
            )
            .is_none(),
            "must not establish: {unread}"
        );
    }
    Ok(())
}

#[test]
fn a_value_equal_literal_respelling_reads_as_unchanged() -> Result<(), String> {
    let body = "pub fn http_class(status: u16) -> &'static str {\n    match status / 100 {\n        2 => \"success\",\n        0x3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n";
    let mut respelled = arm_probe("0x3 => \"redirect\",", 4);
    respelled.before = Some("3 => \"redirect\",".to_string());
    let selector = ArmSelector::establish(&respelled, &owner(body, "http_class"))
        .ok_or_else(|| "premise: the respelled arm is readable".to_string())?;
    assert_eq!(selector.changed_from, None);
    assert!(selector.assertion_selects("assert_eq!(http_class(301), \"redirect\");"));
    // A different value is a changed pattern.
    let mut changed = arm_probe("0x3 => \"redirect\",", 4);
    changed.before = Some("4 => \"redirect\",".to_string());
    let selector = ArmSelector::establish(&changed, &owner(body, "http_class"))
        .ok_or_else(|| "premise: the changed arm is readable".to_string())?;
    assert!(selector.changed_from.is_some());
    assert!(!same_literal_values("3", "3 | 4"));
    assert!(same_literal_values("1..=3 | 7", "7 | 0x1..=0x3"));
    assert!(!same_literal_values("Kind::A", "Kind::A"));
    Ok(())
}

#[test]
fn a_constant_row_table_lends_its_cells_to_the_owner_call() -> Result<(), String> {
    // RIPR-SPEC-0229 decision 7.
    let body = "pub fn http_class(status: u16) -> &'static str {\n    match status / 100 {\n        2 => \"success\",\n        3 => \"redirect\",\n        _ => \"other\",\n    }\n}\n";
    let selector = ArmSelector::establish(
        &arm_probe("3 => \"redirect\",", 4),
        &owner(body, "http_class"),
    )
    .ok_or_else(|| "premise: the arm reads status / 100".to_string())?;
    let assertion = "assert_eq!(http_class(status), want, \"{status}\");";
    let selecting = test_with(
        "fn t() {\n    let cases = [(200, \"success\"), (301, \"redirect\")];\n    for (status, want) in cases {\n        assert_eq!(http_class(status), want, \"{status}\");\n    }\n}\n",
    );
    assert!(selector.table_row_selects(&selecting, assertion, 4));
    let other_rows = test_with(
        "fn t() {\n    let cases = [(200, \"success\"), (404, \"other\")];\n    for (status, want) in cases {\n        assert_eq!(http_class(status), want, \"{status}\");\n    }\n}\n",
    );
    assert!(!selector.table_row_selects(&other_rows, assertion, 4));
    // A table built at run time lends nothing.
    let computed = test_with(
        "fn t() {\n    let cases = statuses();\n    for (status, want) in cases {\n        assert_eq!(http_class(status), want, \"{status}\");\n    }\n}\n",
    );
    assert!(!selector.table_row_selects(&computed, assertion, 4));
    // `assert_ne!` passes for many arm results.
    assert!(!selector.table_row_selects(
        &selecting,
        "assert_ne!(http_class(status), want, \"{status}\");",
        4
    ));
    // Only the test's own statement directly in the loop body reads the
    // table: a borrowed helper assertion on another line, a skipped
    // row, a conditional or a closure never does.
    assert!(!selector.table_row_selects(&selecting, assertion, 7));
    for unrun in [
        "fn t() {\n    let cases = [(200, \"success\"), (301, \"redirect\")];\n    for (status, want) in cases {\n        if status == 301 { continue; }\n        assert_eq!(http_class(status), want, \"{status}\");\n    }\n}\n",
        "fn t() {\n    let cases = [(200, \"success\"), (301, \"redirect\")];\n    for (status, want) in cases {\n        if status < 300 {\n        assert_eq!(http_class(status), want, \"{status}\");\n        }\n    }\n}\n",
        "fn t() {\n    let cases = [(200, \"success\"), (301, \"redirect\")];\n    for (status, want) in cases {\n        let check = ||\n        assert_eq!(http_class(status), want, \"{status}\");\n    }\n}\n",
    ] {
        let line = unrun
            .lines()
            .position(|line| line.trim_start().starts_with("assert_eq!"))
            .map_or(0, |at| at + 1);
        assert!(
            !selector.table_row_selects(&test_with(unrun), assertion, line),
            "must not read the table: {unrun}"
        );
    }
    Ok(())
}

#[test]
fn a_skip_guard_over_a_literal_list_drops_only_the_listed_rows() -> Result<(), String> {
    // RIPR-SPEC-0229 decision 7, opening skip guard.
    let body = "pub fn default_port(scheme: &str) -> Option<u16> {\n    match scheme {\n        \"http\" => Some(80),\n        \"ftp\" => Some(21),\n        \"gopher\" => Some(70),\n        _ => None,\n    }\n}\n";
    let assertion = "assert_eq!(default_port(scheme), expected, \"{scheme}\");";
    let test = test_with(
        "fn t() {\n    let table = [(\"http\", Some(80)), (\"ftp\", Some(21)), (\"gopher\", Some(71))];\n    for (scheme, expected) in table {\n        if SKIPPED.contains(&scheme) {\n            continue;\n        }\n        assert_eq!(default_port(scheme), expected, \"{scheme}\");\n    }\n}\n",
    );
    let line = 7;
    let listed = |names: &str| {
        let mut selector =
            ArmSelector::establish(&arm_probe(names, 4), &owner(body, "default_port"))
                .ok_or_else(|| "premise: the arm reads scheme".to_string())?;
        selector.test_sources.insert(
            "src/lib.rs".into(),
            std::sync::Arc::from("const SKIPPED: &[&str] = &[\"gopher\"];\n"),
        );
        Ok::<_, String>(selector)
    };
    // ftp is not listed, so its row runs and selects the changed arm.
    assert!(listed("\"ftp\" => Some(21),")?.table_row_selects(&test, assertion, line));
    // gopher is listed, so no row of the loop selects its arm.
    let gopher = listed("\"gopher\" => Some(70),")?;
    assert!(!gopher.table_row_selects(&test, assertion, line));
    // Without a readable list the guard reads as an unknown skip.
    let mut unlisted = listed("\"ftp\" => Some(21),")?;
    unlisted.test_sources.clear();
    assert!(!unlisted.table_row_selects(&test, assertion, line));
    Ok(())
}

#[test]
fn refutable_or_unprovable_patterns_stay_unknown() -> Result<(), String> {
    let body = "pub fn reason(x: Option<i32>) -> i32 {\n    match x {\n        Some(0) => 9,\n        Some(v) => v + 1,\n        _ => 0,\n    }\n}\n";
    // `Some(0)` refutes on its payload. Since #17419 a literal payload is
    // compared: the equal `Some(0)` selects it, `Some(5)` selects another
    // arm, and a payload the test does not spell as a literal stays unknown.
    let some_zero = ArmSelector::establish(&arm_probe("Some(0) => 9,", 3), &owner(body, "reason"))
        .ok_or_else(|| "premise: the Some(0) arm is readable".to_string())?;
    assert!(some_zero.assertion_selects("assert_eq!(reason(Some(0)), 9);"));
    assert!(!some_zero.assertion_selects("assert_eq!(reason(Some(5)), 6);"));
    assert_eq!(
        some_zero
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        some_zero
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(reason(Some(n)), 9);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::Unknown)
    );
    // RIPR-SPEC-0229 decision 2: a wildcard arm is judged by first
    // match. `Some(5)` is taken by the earlier `Some(v)` arm, `None`
    // falls through to `_`.
    let wildcard = ArmSelector::establish(&arm_probe("_ => 0,", 5), &owner(body, "reason"))
        .ok_or_else(|| "premise: the wildcard arm is readable".to_string())?;
    assert_eq!(
        wildcard
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::SelectsOther)
    );
    assert!(wildcard.assertion_selects("assert_eq!(reason(None), 0);"));
    // Only a refutable earlier arm stands before `_`. Its literal payload
    // is compared (#17419): `Some(5)` passes `Some(0)` and reaches `_`,
    // `Some(0)` stops at the earlier arm, and an unreadable payload may
    // stop there or not.
    let refutable = "pub fn reason(x: Option<i32>) -> i32 {\n    match x {\n        Some(0) => 9,\n        _ => 0,\n    }\n}\n";
    let wildcard = ArmSelector::establish(&arm_probe("_ => 0,", 4), &owner(refutable, "reason"))
        .ok_or_else(|| "premise: the wildcard arm is readable".to_string())?;
    for (call, selection) in [
        ("reason(Some(5))", ArmSelection::Selects),
        ("reason(Some(0))", ArmSelection::SelectsOther),
        ("reason(Some(n))", ArmSelection::Unknown),
    ] {
        assert_eq!(
            wildcard
                .observed_inputs(&test_with(&format!(
                    "fn t() {{\n    assert_eq!({call}, 0);\n}}\n"
                )))
                .map(|observed| observed.selection),
            Some(selection),
            "{call}"
        );
    }
    // A guarded arm never establishes selection.
    let guarded = "pub fn reason(x: Option<i32>) -> i32 {\n    match x {\n        None if flag() => 0,\n        _ => 1,\n    }\n}\n";
    assert!(
        ArmSelector::establish(
            &arm_probe("None if flag() => 0,", 3),
            &owner(guarded, "reason")
        )
        .is_none()
    );
    // A SCREAMING name may be a constant compared by value.
    let constant = "pub fn reason(x: u8) -> u8 {\n    match x {\n        LIMIT => 0,\n        _ => 1,\n    }\n}\n";
    let limit = ArmSelector::establish(&arm_probe("LIMIT => 0,", 3), &owner(constant, "reason"))
        .ok_or_else(|| "premise: the LIMIT arm is readable".to_string())?;
    assert_eq!(
        limit
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(reason(OTHER), 1);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::Unknown)
    );
    Ok(())
}

#[test]
fn computed_or_rebound_scrutinee_establishes_nothing() {
    let computed = "pub fn reason(x: Option<i32>) -> i32 {\n    match x.map(|v| v * 2) {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}\n";
    assert!(
        ArmSelector::establish(&arm_probe("None => 0,", 4), &owner(computed, "reason")).is_none()
    );
    let rebound = "pub fn reason(x: Option<i32>) -> i32 {\n    let x = x.filter(|v| *v > 0);\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}\n";
    assert!(
        ArmSelector::establish(&arm_probe("None => 0,", 5), &owner(rebound, "reason")).is_none()
    );
    let if_let = "pub fn reason(x: Option<Option<i32>>) -> i32 {\n    if let Some(x) = x {\n        return match x {\n            Some(v) => v + 1,\n            None => 0,\n        };\n    }\n    1\n}\n";
    assert!(
        ArmSelector::establish(&arm_probe("None => 0,", 5), &owner(if_let, "reason")).is_none()
    );
    // A plain read before the match is not a rebinding.
    let read = "pub fn reason(x: Option<i32>) -> i32 {\n    if x.is_some() {\n        debug_log();\n    }\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}\n";
    assert!(ArmSelector::establish(&arm_probe("None => 0,", 7), &owner(read, "reason")).is_some());
    // An arm of a nested match reads that match's scrutinee.
    let nested = "pub fn reason(x: Option<i32>, y: bool) -> i32 {\n    match y {\n        true => match x {\n            Some(v) => v,\n            None => 0,\n        },\n        false => 1,\n    }\n}\n";
    let selector = ArmSelector::establish(&arm_probe("None => 0,", 5), &owner(nested, "reason"));
    assert_eq!(
        selector.map(|selector| selector.binding),
        Some(ScrutineeBinding::Parameter(0))
    );
}

#[test]
fn a_match_the_call_may_skip_never_credits_the_arm() -> Result<(), String> {
    let skippable = [
        // Nested in another arm: `reason(None, false)` never enters it.
        (
            "pub fn reason(x: Option<i32>, y: bool) -> i32 {\n    match y {\n        true => match x {\n            Some(v) => v,\n            None => 0,\n        },\n        false => 7,\n    }\n}\n",
            5,
            "reason(None, false)",
        ),
        // A short circuit may skip the match.
        (
            "pub fn reason(x: Option<i32>, flag: bool) -> bool {\n    let ok = flag && match x {\n        Some(v) => v > 0,\n        None => true,\n    };\n    ok\n}\n",
            4,
            "reason(None, false)",
        ),
        // After an early return that `None` takes.
        (
            "pub fn reason(x: Option<i32>) -> i32 {\n    if x.is_none() {\n        return 7;\n    }\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}\n",
            7,
            "reason(None)",
        ),
        // After a `?` that may return first.
        (
            "pub fn reason(x: Option<i32>) -> Option<i32> {\n    let y = check()?;\n    match x {\n        Some(v) => Some(v + y),\n        None => Some(0),\n    }\n}\n",
            5,
            "reason(None)",
        ),
    ];
    for (body, line, call) in skippable {
        let selector =
            ArmSelector::establish(&arm_probe("None => 0,", line), &owner(body, "reason"))
                .ok_or_else(|| format!("premise: the None arm at line {line} is readable"))?;
        assert!(
            !selector.assertion_selects(&format!("assert_eq!({call}, 7);")),
            "a match the call may skip cannot credit its arm: {body}"
        );
        // Missing the arm's pattern still misses the arm.
        let observed = selector
            .observed_inputs(&test_with(&format!(
                "fn t() {{\n    assert_eq!({}, 7);\n}}\n",
                call.replace("None", "Some(1)")
            )))
            .ok_or_else(|| "premise: the call is readable".to_string())?;
        assert_eq!(observed.selection, ArmSelection::SelectsOther);
    }
    // Control: `let` statements with no control flow always run first.
    let straight = "pub fn reason(x: Option<i32>) -> i32 {\n    let base = 1;\n    let total = match x {\n        Some(v) => v + base,\n        None => 0,\n    };\n    total\n}\n";
    let selector = ArmSelector::establish(&arm_probe("None => 0,", 5), &owner(straight, "reason"))
        .ok_or_else(|| "premise: the None arm is readable".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(reason(None), 0);"));
    Ok(())
}

#[test]
fn a_changed_pattern_credits_only_a_moved_input_and_names_only_when_both_miss() -> Result<(), String>
{
    let body = "pub fn kind(k: Kind) -> u8 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 2,\n        Kind::Gamma => 3,\n    }\n}\n";
    let mut probe = arm_probe("Kind::Beta => 2,", 4);
    // The diff's head cut of `Kind::Beta | Kind::Gamma => 2,`.
    probe.before = Some("Kind::Beta | Kind::Gamma =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(body, "kind"))
        .ok_or_else(|| "premise: the changed arm is readable".to_string())?;
    // `Kind::Beta` runs this arm under both patterns: no discriminator.
    assert!(!selector.assertion_selects("assert_eq!(kind(Kind::Beta), 2);"));
    let observed = |call: &str| {
        selector
            .observed_inputs(&test_with(&format!(
                "fn t() {{\n    assert_eq!({call}, 0);\n}}\n"
            )))
            .map(|observed| observed.selection)
    };
    // `Kind::Gamma` moved from this arm (result 2) to `Kind::Gamma => 3`:
    // the results are unequal literals, so the input discriminates the
    // change (RIPR-SPEC-0229 example 8) and the arm is not named.
    assert_eq!(observed("kind(Kind::Gamma)"), Some(ArmSelection::Selects));
    assert!(selector.assertion_selects("assert_eq!(kind(Kind::Gamma), 3);"));
    // `Kind::Alpha` misses both patterns.
    assert_eq!(
        observed("kind(Kind::Alpha)"),
        Some(ArmSelection::SelectsOther)
    );
    // A pairing whose patterns share no alternative may be another arm
    // of a multi-line hunk (#5638 review P1): the original pattern is
    // unreadable, so no input names the arm.
    let mut mispaired = arm_probe("Kind::Beta => 2,", 4);
    mispaired.before = Some("Kind::Gamma => 3,".to_string());
    let selector = ArmSelector::establish(&mispaired, &owner(body, "kind"))
        .ok_or_else(|| "premise: the changed arm is readable".to_string())?;
    assert_eq!(
        selector
            .observed_inputs(&test_with(
                "fn t() {\n    assert_eq!(kind(Kind::Alpha), 1);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::Unknown)
    );
    assert!(!selector.assertion_selects("assert_eq!(kind(Kind::Beta), 2);"));
    // A body-only change keeps selection credit.
    let mut body_only = arm_probe("Kind::Beta => 2,", 4);
    body_only.before = Some("Kind::Beta => 7,".to_string());
    let selector = ArmSelector::establish(&body_only, &owner(body, "kind"))
        .ok_or_else(|| "premise: the changed arm is readable".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(kind(Kind::Beta), 2);"));
    // Reordered alternatives take the same inputs: the arm keeps
    // selection credit, and a partial overlap still does not.
    let zones = "pub fn shipping_zone(country: &str) -> u32 {\n    match country {\n        \"US\" => 1,\n        \"MX\" | \"CA\" => 2,\n        _ => 3,\n    }\n}\n";
    let mut reordered = arm_probe("\"MX\" | \"CA\" => 2,", 4);
    reordered.before = Some("\"CA\" | \"MX\" => 2,".to_string());
    let selector = ArmSelector::establish(&reordered, &owner(zones, "shipping_zone"))
        .ok_or_else(|| "premise: the reordered arm is readable".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(shipping_zone(\"CA\"), 2);"));
    let mut narrowed = arm_probe("\"MX\" | \"CA\" => 2,", 4);
    narrowed.before = Some("\"CA\" | \"MX\" | \"US\" => 2,".to_string());
    let selector = ArmSelector::establish(&narrowed, &owner(zones, "shipping_zone"))
        .ok_or_else(|| "premise: the narrowed arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(shipping_zone(\"CA\"), 2);"));
    // A payload change is not a reorder, though both payloads share a
    // variant head.
    let options = "pub fn f(x: Option<u8>) -> u8 {\n    match x {\n        None | Some(2) => 2,\n        _ => 3,\n    }\n}\n";
    let mut repayloaded = arm_probe("None | Some(2) => 2,", 4);
    repayloaded.before = Some("Some(1) | None => 2,".to_string());
    let selector = ArmSelector::establish(&repayloaded, &owner(options, "f"))
        .ok_or_else(|| "premise: the repayloaded arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(None), 2);"));
    // A removed-line probe whose arm no longer stands on that line
    // establishes nothing.
    let mut removed = arm_probe("Kind::Delta => 2,", 4);
    removed.before = Some("Kind::Delta => 2,".to_string());
    removed.after = None;
    assert!(ArmSelector::establish(&removed, &owner(body, "kind")).is_none());
    Ok(())
}

const DIGIT: &str = "pub fn f(n: u32) -> &'static str {\n    match n {\n        0 => \"zero\",\n        1..=9 => \"digit\",\n        _ => \"many\",\n    }\n}\n";

fn digit_selector(before: Option<&str>) -> Result<ArmSelector, String> {
    let mut probe = arm_probe("1..=9 => \"digit\",", 4);
    probe.before = before.map(str::to_string);
    ArmSelector::establish(&probe, &owner(DIGIT, "f"))
        .ok_or_else(|| "premise: the range arm reads its scrutinee from n".to_string())
}

fn selection_of(selector: &ArmSelector, call: &str) -> Option<ArmSelection> {
    selector
        .observed_inputs(&test_with(&format!(
            "fn t() {{\n    assert_eq!({call}, \"x\");\n}}\n"
        )))
        .map(|observed| observed.selection)
}

/// RIPR-SPEC-0229 example 7: a range arm whose body changed is judged
/// by value, so inputs outside it select another arm and an input
/// inside it credits the arm.
#[test]
fn integer_range_arms_select_by_value() -> Result<(), String> {
    let selector = digit_selector(Some("1..=9 => \"digits\","))?;
    assert_eq!(
        selection_of(&selector, "f(0)"),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        selection_of(&selector, "f(42)"),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(
        selection_of(&selector, "f(10)"),
        Some(ArmSelection::SelectsOther)
    );
    assert_eq!(selection_of(&selector, "f(9)"), Some(ArmSelection::Selects));
    assert!(selector.assertion_selects("assert_eq!(f(1), \"digit\");"));
    assert!(!selector.assertion_selects("assert_eq!(f(0), \"zero\");"));
    // The lower bound is read: 4 is below `5..=9`, 5 is inside it.
    let low = PatternHead::IntRange {
        start: Some(5),
        end: Some(9),
    };
    assert_eq!(
        judge_alternative(&low, &PatternHead::Literal(LiteralValue::Int(4))),
        ArmSelection::SelectsOther
    );
    assert_eq!(
        judge_alternative(&low, &PatternHead::Literal(LiteralValue::Int(5))),
        ArmSelection::Selects
    );
    // A non-integer input against a range is not judged.
    assert_eq!(
        selection_of(&selector, "f('a')"),
        Some(ArmSelection::Unknown)
    );
    // Exclusive, half-open and negative bounds.
    assert_eq!(
        integer_range("0..10"),
        Some(PatternHead::IntRange {
            start: Some(0),
            end: Some(9)
        })
    );
    assert_eq!(
        integer_range("..=-1"),
        Some(PatternHead::IntRange {
            start: None,
            end: Some(-1)
        })
    );
    assert_eq!(
        integer_range("10u8.."),
        Some(PatternHead::IntRange {
            start: Some(10),
            end: None
        })
    );
    // #20460: char ranges read as scalar values, inclusive.
    assert_eq!(
        char_range("'a'..='f'"),
        Some(PatternHead::CharRange {
            start: Some(u32::from('a')),
            end: Some(u32::from('f'))
        })
    );
    assert_eq!(
        char_range("'a'..'g'"),
        Some(PatternHead::CharRange {
            start: Some(u32::from('a')),
            end: Some(u32::from('f'))
        })
    );
    for text in ["1..=9", "b'a'..=b'z'", "'a'..=", ".."] {
        assert_eq!(char_range(text), None, "{text}");
    }
    // Not integer ranges: a char range, a path bound, a bare `..`, an
    // inclusive range without an end.
    for text in ["'a'..='z'", "MIN..=MAX", "..", "1..="] {
        assert_eq!(integer_range(text), None, "{text}");
    }
    assert_eq!(
        pattern_head("\"a..b\""),
        PatternHead::Literal(LiteralValue::Str("a..b".into()))
    );
    Ok(())
}

// #20460: exclusive and half-open bounds included. A path bound, a mixed
// bound and an integer input are not judged.
#[test]
fn char_range_arms_select_by_character() {
    for (pattern, input, expected) in [
        ("'a'..='f'", "'a'", ArmSelection::Selects),
        ("'a'..='f'", "'f'", ArmSelection::Selects),
        ("'a'..='f'", "'g'", ArmSelection::SelectsOther),
        ("'a'..'f'", "'f'", ArmSelection::SelectsOther),
        ("'a'..", "'\\u{e9}'", ArmSelection::Selects),
        ("..='9'", "'a'", ArmSelection::SelectsOther),
        ("'.'..='/'", "'/'", ArmSelection::Selects),
        ("'a'..='f'", "97", ArmSelection::Unknown),
        ("'a'..='f'", "\"a\"", ArmSelection::Unknown),
        ("'a'..=LAST", "'b'", ArmSelection::Unknown),
        ("'a'..=9", "'b'", ArmSelection::Unknown),
    ] {
        assert_eq!(
            judge_alternative(&pattern_head(pattern), &input_head(input)),
            expected,
            "{pattern} on {input}"
        );
    }
}

/// RIPR-SPEC-0229 example 8: widening `1..=8` to `1..=9`. The input 9
/// moved from `_ => "many"` to this arm, whose results differ, so it
/// credits the arm; 5 runs this arm under both patterns and earns
/// nothing; 0 and 42 miss both, so the arm may be named.
#[test]
fn an_input_that_moved_to_an_unequal_result_credits_a_changed_pattern() -> Result<(), String> {
    let selector = digit_selector(Some("1..=8 =>"))?;
    assert_eq!(selection_of(&selector, "f(9)"), Some(ArmSelection::Selects));
    assert!(selector.assertion_selects("assert_eq!(f(9), \"many\");"));
    assert!(selector.assertion_selects("assert_eq!(f(9), \"digit\");"));
    assert_eq!(selection_of(&selector, "f(5)"), Some(ArmSelection::Unknown));
    assert!(!selector.assertion_selects("assert_eq!(f(5), \"digit\");"));
    assert_eq!(
        selection_of(&selector, "f(42)"),
        Some(ArmSelection::SelectsOther)
    );
    // Narrowing: 9 moved out of this arm to `_`, unequal results too.
    let mut narrowed = arm_probe("1..=8 => \"digit\",", 4);
    narrowed.before = Some("1..=9 =>".to_string());
    let narrow = DIGIT.replace("1..=9", "1..=8");
    let selector = ArmSelector::establish(&narrowed, &owner(&narrow, "f"))
        .ok_or_else(|| "premise: the narrowed arm is readable".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(f(9), \"many\");"));
    assert!(!selector.assertion_selects("assert_eq!(f(8), \"digit\");"));
    Ok(())
}

/// RIPR-SPEC-0229 example 9 and the fail-closed edges of moved-input
/// credit: a computed or equal result, an old line with another body,
/// a guarded arm in the fall-through path, or an unreached `match`.
#[test]
fn moved_input_credit_needs_provably_unequal_results() -> Result<(), String> {
    let computed = "pub fn f(n: u32) -> u32 {\n    match n {\n        0..=4 => 1 + 1,\n        _ => 2,\n    }\n}\n";
    let mut probe = arm_probe("0..=4 => 1 + 1,", 3);
    probe.before = Some("0..=3 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(computed, "f"))
        .ok_or_else(|| "premise: the computed arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(4), 2);"));
    let equal = computed.replace("1 + 1", "2");
    let mut probe = arm_probe("0..=4 => 2,", 3);
    probe.before = Some("0..=3 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(&equal, "f"))
        .ok_or_else(|| "premise: the equal arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(4), 2);"));
    // An old whole line whose body differs is not this arm with only
    // its pattern changed, even when the patterns share an alternative
    // and the moved input's results are unequal.
    let selector = digit_selector(Some("1..=8 => \"digits\","))?;
    assert!(!selector.assertion_selects("assert_eq!(f(9), \"many\");"));
    let kinds = "pub fn kind(k: Kind) -> u8 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 2,\n        Kind::Gamma => 3,\n    }\n}\n";
    let mut rebodied = arm_probe("Kind::Beta => 2,", 4);
    rebodied.before = Some("Kind::Beta | Kind::Gamma => 5,".to_string());
    let selector = ArmSelector::establish(&rebodied, &owner(kinds, "kind"))
        .ok_or_else(|| "premise: the rebodied arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(kind(Kind::Gamma), 3);"));
    // A whole old line with an equal body is not a head cut either: the
    // diff keeps whole lines when another arm of the hunk changed.
    rebodied.before = Some("Kind::Beta | Kind::Gamma => 2,".to_string());
    let selector = ArmSelector::establish(&rebodied, &owner(kinds, "kind"))
        .ok_or_else(|| "premise: the whole old arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(kind(Kind::Gamma), 3);"));
    // An old head that shares no leading text with the current pattern
    // is not an anchored cut of this line (#5992 review: `0 =>` paired
    // with `1..=9 => 2,` from another arm of the hunk).
    let selector = digit_selector(Some("0 =>"))?;
    assert!(!selector.assertion_selects("assert_eq!(f(5), \"many\");"));
    assert_eq!(selection_of(&selector, "f(5)"), Some(ArmSelection::Unknown));
    // A `match` whose value is bound and read later is not the return
    // value: `if t > 0` maps unequal results to one value.
    let bound = "pub fn f(n: u32) -> u32 {\n    let t = match n {\n        0..=4 => 1,\n        _ => 2,\n    };\n    if t > 0 { 7 } else { 0 }\n}\n";
    let mut probe = arm_probe("0..=4 => 1,", 3);
    probe.before = Some("0..=3 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(bound, "f"))
        .ok_or_else(|| "premise: the bound match is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(4), 7);"));
    // A guarded arm between this one and `_` may take the input.
    let guarded = "pub fn f(n: u32) -> &'static str {\n    match n {\n        0 => \"zero\",\n        1..=9 => \"digit\",\n        k if k > 100 => \"huge\",\n        _ => \"many\",\n    }\n}\n";
    let mut probe = arm_probe("1..=9 => \"digit\",", 4);
    probe.before = Some("1..=8 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(guarded, "f"))
        .ok_or_else(|| "premise: the guarded match is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(9), \"many\");"));
    // Constructor results compare by name and literal payload.
    let options = "pub fn f(n: u32) -> Option<u8> {\n    match n {\n        0..=4 => Some(1),\n        _ => None,\n    }\n}\n";
    let mut probe = arm_probe("0..=4 => Some(1),", 3);
    probe.before = Some("0..=3 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(options, "f"))
        .ok_or_else(|| "premise: the option arm is readable".to_string())?;
    assert!(selector.assertion_selects("assert_eq!(f(4), None);"));
    let some = |text: &str| result_value(text);
    assert!(
        some("Some(1)")
            .zip(some("Some(2),"))
            .is_some_and(|(l, r)| provably_unequal(&l, &r))
    );
    assert!(
        !some("Some(1)")
            .zip(some("Some(1u8)"))
            .is_some_and(|(l, r)| provably_unequal(&l, &r))
    );
    assert!(
        !some("Kind::Alpha")
            .zip(some("Alpha"))
            .is_some_and(|(l, r)| provably_unequal(&l, &r))
    );
    assert!(
        !some("Quiet")
            .zip(some("Level::Low"))
            .is_some_and(|(l, r)| provably_unequal(&l, &r))
    );
    assert!(
        some("Level::High")
            .zip(some("Level::Low"))
            .is_some_and(|(l, r)| provably_unequal(&l, &r))
    );
    assert_eq!(some("Some(x)"), None);
    // A CamelCase call with literal arguments is not a variant: `Make(1)`
    // and `Make(2)` may return the same value (#5992 review).
    assert_eq!(some("Make(1)"), None);
    assert_eq!(some("Kind::Make(2)"), None);
    assert!(some("Option::Some(1)").is_some());
    assert_eq!(some("{ 1 }"), None);
    // An uncased name may be an associated constant, and two constants
    // may hold one value, so `Kind::A` and `Kind::B` are never one value
    // each (#7543 merged with #5992).
    assert_eq!(some("Kind::A"), None);
    assert_eq!(some("Kind::MAX"), None);
    // A `match` the call may skip credits nothing.
    let skipped = "pub fn f(n: u32) -> &'static str {\n    if n == 7 { return \"seven\"; }\n    match n {\n        0 => \"zero\",\n        1..=9 => \"digit\",\n        _ => \"many\",\n    }\n}\n";
    let mut probe = arm_probe("1..=9 => \"digit\",", 5);
    probe.before = Some("1..=8 =>".to_string());
    let selector = ArmSelector::establish(&probe, &owner(skipped, "f"))
        .ok_or_else(|| "premise: the skipped match is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(f(9), \"many\");"));
    Ok(())
}

#[test]
fn a_test_names_the_owner_through_its_body_or_an_imported_alias() -> Result<(), String> {
    let body = "pub fn kind(k: Kind) -> u8 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 2,\n    }\n}\n";
    let mut selector =
        ArmSelector::establish(&arm_probe("Kind::Beta => 2,", 4), &owner(body, "kind"))
            .ok_or_else(|| "premise: the Beta arm is readable".to_string())?;
    let wrapper_only = test_with("fn t() {\n    assert_eq!(f(Kind::Alpha), 1);\n}\n");
    assert!(selector.mentioned_by(&test_with(
        "fn t() {\n    assert_eq!(kind(Kind::Beta), 2);\n}\n"
    )));
    assert!(!selector.mentioned_by(&wrapper_only));
    let mut with_imports = |source: &str| {
        selector.test_imports = Some(
            [(wrapper_only.file.clone(), flattened_use_paths(source))]
                .into_iter()
                .collect(),
        );
        selector.mentioned_by(&wrapper_only)
    };
    // `f` is the owner under another name, so the test calls it.
    assert!(with_imports("use crate::{Kind, kind as f};\n"));
    // A plain import of the owner is not a call through another name.
    assert!(!with_imports("use crate::{Kind, kind};\n"));
    // A file whose imports were not read may alias the owner.
    selector.test_imports = Some(Default::default());
    assert!(selector.mentioned_by(&wrapper_only));
    Ok(())
}

#[test]
fn an_earlier_arm_that_may_match_blocks_selection() -> Result<(), String> {
    // An earlier guarded arm may take `2` first.
    let guarded = "fn width(n: u8) -> u8 {\n    match n {\n        v if v > 1 => {\n            v\n        }\n        2 => 20,\n        _ => 0,\n    }\n}\n";
    let selector = ArmSelector::establish(&arm_probe("2 => 20,", 6), &owner(guarded, "width"))
        .ok_or_else(|| "premise: the 2 arm is readable".to_string())?;
    assert!(!selector.assertion_selects("assert_eq!(width(2), 20);"));
    // A non-matching input still provably misses the changed arm.
    assert_eq!(
        selector
            .observed_inputs(&test_with("fn t() {\n    assert_eq!(width(3), 3);\n}\n"))
            .map(|observed| observed.selection),
        Some(ArmSelection::SelectsOther)
    );
    // Earlier arms that provably miss, including a block arm, let the
    // changed arm select.
    let plain = "fn width(n: u8) -> u8 {\n    match n {\n        1 => {\n            10\n        }\n        3 | 4 => 30,\n        2 => 20,\n        _ => 0,\n    }\n}\n";
    let selector = ArmSelector::establish(&arm_probe("2 => 20,", 7), &owner(plain, "width"))
        .ok_or_else(|| "premise: the 2 arm is readable".to_string())?;
    assert_eq!(selector.scrutinee(), "n");
    assert!(selector.assertion_selects("assert_eq!(width(2), 20);"));
    // The changed line must start an arm of the enclosing match.
    assert!(ArmSelector::establish(&arm_probe("10", 4), &owner(plain, "width")).is_none());
    Ok(())
}

/// #22773: a guard runs only for an input its pattern matches, and an unbraced
/// `if` body needs no comma.
#[test]
fn an_earlier_guarded_arm_that_misses_does_not_block_selection() -> Result<(), String> {
    let selects = |arms: &str, input: &str| -> Result<bool, String> {
        let body =
            format!("fn width(n: u8, on: bool) -> u8 {{\n    match n {{\n{arms}    }}\n}}\n");
        let line = body
            .lines()
            .position(|line| line.contains("=> 20,"))
            .ok_or("premise: no changed arm")?;
        let changed = body.lines().nth(line).ok_or("premise: no line")?.trim();
        let selector =
            ArmSelector::establish(&arm_probe(changed, line + 1), &owner(&body, "width"))
                .ok_or_else(|| format!("premise: unread arm in {arms}"))?;
        Ok(selector.assertion_selects(&format!("assert_eq!(width({input}, true), 20);")))
    };
    let guarded = "        1 if on => 10,\n        _ => 20,\n";
    assert!(selects(guarded, "2")?);
    assert!(!selects(guarded, "1")?);
    let bound = "        v if on => v,\n        _ => 20,\n";
    assert!(!selects(bound, "2")?);
    let constant = "        LIMIT if on => 10,\n        _ => 20,\n";
    assert!(!selects(constant, "2")?);
    let unbraced = "        1 => if on { 10 } else { 11 }\n        3 => 12,\n        _ => 20,\n";
    assert!(selects(unbraced, "2")?);
    assert!(!selects(unbraced, "1")?);
    assert!(!selects(unbraced, "3")?);
    Ok(())
}

#[test]
fn non_ascii_receivers_and_mut_self_methods_are_read_safely() -> Result<(), String> {
    let body = "pub fn flip(&mut self, mode: Mode) -> u8 {\n    match mode {\n        Mode::Cold => 0,\n        Mode::Hot => 1,\n    }\n}\n";
    let selector =
        ArmSelector::establish(&arm_probe("Mode::Hot => 1,", 4), &owner(body, "flip"))
            .ok_or_else(|| "premise: the Hot arm reads its scrutinee from mode".to_string())?;
    // `&mut self` is not counted: `mode` is the call's first argument.
    assert_eq!(selector.binding, ScrutineeBinding::Parameter(0));
    assert!(selector.assertion_selects("assert_eq!(obj.flip(Mode::Hot), 1);"));
    // A non-ASCII receiver is read on character boundaries.
    assert!(selector.assertion_selects("assert_eq!(café.flip(Mode::Hot), 1);"));
    assert!(!selector.assertion_selects("assert_eq!(\"é\".flip(Mode::Cold), 0);"));
    assert_eq!(
        selector
            .observed_inputs(&test_with(
                "fn t() {\n    let mut café = Thing;\n    assert_eq!(café.flip(Mode::Cold), 0);\n}\n"
            ))
            .map(|observed| observed.selection),
        Some(ArmSelection::SelectsOther)
    );
    Ok(())
}

#[test]
fn typed_mutable_receivers_establish_nothing() -> Result<(), String> {
    let shape = |signature: &str| {
        format!(
            "pub fn level({signature}) -> u8 {{\n    self.bump();\n    match *self {{\n        Mode::Cold => 0,\n        Mode::Hot => 1,\n    }}\n}}\n"
        )
    };
    // Control: an immutable typed receiver cannot change between reads.
    let shared = shape("self: &Self");
    let selector =
        ArmSelector::establish(&arm_probe("Mode::Hot => 1,", 5), &owner(&shared, "level"))
            .ok_or_else(|| "premise: `self: &Self` reads the receiver".to_string())?;
    assert_eq!(selector.binding, ScrutineeBinding::Receiver);
    // `self.bump()` may change a mutable typed receiver before the match.
    for signature in ["self: &mut Self", "self: Pin<&mut Self>", "mut self: Self"] {
        let body = shape(signature);
        assert!(
            ArmSelector::establish(&arm_probe("Mode::Hot => 1,", 5), &owner(&body, "level"))
                .is_none(),
            "{signature}"
        );
    }
    Ok(())
}

#[test]
fn a_free_owner_called_through_a_foreign_path_is_not_read() -> Result<(), String> {
    let selector = reason_selector()?;
    // `other_crate::reason` may be another function: never credited,
    // and a test that calls it gives no readable inputs.
    assert!(!selector.assertion_selects("assert_eq!(other_crate::reason(None), 0);"));
    assert_eq!(
        selector.observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(reason(Some(5)), 6);\n    assert_eq!(other_crate::reason(None), 0);\n}\n"
        )),
        None
    );
    assert!(!selector.assertion_selects("assert_eq!(::reason(None), 0);"));
    // Workspace-rooted paths still read.
    assert!(selector.assertion_selects("assert_eq!(crate::reason(None), 0);"));
    assert!(selector.assertion_selects("assert_eq!(super::reason(None), 0);"));
    assert!(!selector.assertion_selects("assert_eq!(my_pkg::reason(None), 0);"));
    let packages = std::collections::BTreeSet::from(["my-pkg".to_string()]);
    let selector = selector.with_workspace_packages(&packages);
    assert!(selector.assertion_selects("assert_eq!(my_pkg::reason(None), 0);"));
    Ok(())
}

/// Review findings on #5638: each shape below once read as `Selects`
/// for an input Rust routes to a different arm.
#[test]
fn review_false_credit_shapes_stay_unjudged() -> Result<(), String> {
    // `true`/`false` in a payload refute; they are not bindings.
    let bools = "fn f(x: Option<bool>) -> u8 {\n    match x {\n        Some(true) => 1,\n        Some(false) => 2,\n        None => 0,\n    }\n}\n";
    let some_true = ArmSelector::establish(&arm_probe("Some(true) => 1,", 3), &owner(bools, "f"))
        .ok_or_else(|| "premise: the Some(true) arm is readable".to_string())?;
    assert!(!some_true.assertion_selects("assert_eq!(f(Some(false)), 2);"));
    // A comma-less block-like body must not swallow the guard arm after it.
    let swallowed = "fn f(n: u8, flag: bool) -> u8 {\n    match n {\n        0 => match flag { true => 1, false => 2 }\n        x if x > 5 => 9,\n        7 => 70,\n        _ => 0,\n    }\n}\n";
    let seven = ArmSelector::establish(&arm_probe("7 => 70,", 5), &owner(swallowed, "f"));
    assert!(seven.is_none_or(|selector| !selector.assertion_selects("assert_eq!(f(7, true), 9);")));
    // A `for` loop, a field-rename destructure, or a mutating method
    // rebinds or changes the parameter.
    for body in [
        "fn f(x: Option<u8>, xs: Vec<Option<u8>>) -> u8 {\n    for x in xs {\n        match x {\n            Some(v) => v,\n            None => 100,\n        };\n    }\n    1\n}\n",
        "fn f(x: Option<u8>, w: W) -> u8 {\n    let W { inner: x } = w;\n    match x {\n        Some(v) => v,\n        None => 100,\n    }\n}\n",
        "fn f(mut x: Option<u8>) -> u8 {\n    let _ = x.take();\n    match x {\n        Some(v) => v,\n        None => 100,\n    }\n}\n",
    ] {
        let line = body
            .lines()
            .position(|line| line.contains("None => 100"))
            .unwrap_or(0)
            + 1;
        assert!(
            ArmSelector::establish(&arm_probe("None => 100,", line), &owner(body, "f")).is_none(),
            "{body}"
        );
    }
    // A loop that reassigns the scrutinee after the match.
    let looped = "fn run(mut s: State) -> u8 {\n    loop {\n        match s {\n            Start => return 1,\n            Idle => s = Start,\n        }\n    }\n}\n";
    assert!(
        ArmSelector::establish(&arm_probe("Start => return 1,", 4), &owner(looped, "run"))
            .is_none()
    );
    // A `&mut self` method that assigns `*self` before the match.
    let reassigned = "fn f(&mut self) -> u8 {\n    *self = Mode::Off;\n    match self {\n        On => 1,\n        Off => 0,\n    }\n}\n";
    assert!(ArmSelector::establish(&arm_probe("On => 1,", 4), &owner(reassigned, "f")).is_none());
    // Two arms on one line: which one changed is not known.
    assert!(ArmSelector::establish(&arm_probe("None => 0, Some(v) => v + 1,", 3), &owner("fn f(x: Option<u8>) -> u8 {\n    match x {\n        None => 0, Some(v) => v + 1,\n    }\n}\n", "f")).is_none());
    // Another enum's variant with the same name is not this one's.
    let typed = "fn f(level: Level) -> u8 {\n    match level {\n        Level::Low => 1,\n        Level::High => 2,\n    }\n}\n";
    let low = ArmSelector::establish(&arm_probe("Level::Low => 1,", 3), &owner(typed, "f"))
        .ok_or_else(|| "premise: the Low arm is readable".to_string())?;
    assert!(low.assertion_selects("assert_eq!(f(Level::Low), 1);"));
    assert!(!low.assertion_selects("assert_eq!(f(Priority::Low), 1);"));
    Ok(())
}
/// #12143: a `match` whose value is consumed before the owner returns it
/// (method call on the `match`, or a `let` binding used again) remaps the
/// arm's result; a bare `let`-then-return does not.
#[test]
fn a_consumed_match_value_marks_the_arm_result_remapped() -> Result<(), String> {
    let remapped = |body: &str| -> Result<bool, String> {
        ArmSelector::establish(&arm_probe("_ => 20,", 4), &owner(body, "f"))
            .map(|selector| selector.result_remapped())
            .ok_or_else(|| format!("premise: the arm is readable in {body:?}"))
    };
    let method = "fn f(x: u8) -> Result<u8, E> {\n    match x {\n        0 => Ok(1),\n        _ => Ok(20),\n    }.map_err(|_| E)\n}\n";
    assert!(remapped(method)?);
    // A binary operator, cast or `?` after the closing brace consumes it too.
    for consumer in ["% 7", "+ 1", "as u32", "?", "== 3", "[0]"] {
        let body = format!(
            "fn f(x: u8) -> u32 {{\n    match x {{\n        0 => 1,\n        _ => 20,\n    }} {consumer}\n}}\n"
        );
        assert!(remapped(&body)?, "{consumer}");
    }
    let used = "fn f(x: u8) -> u8 {\n    let v = match x {\n        0 => 1,\n        _ => 20,\n    };\n    v.saturating_add(1)\n}\n";
    assert!(remapped(used)?);
    let bare = "fn f(x: u8) -> u8 {\n    let v = match x {\n        0 => 1,\n        _ => 20,\n    };\n    v\n}\n";
    assert!(!remapped(bare)?);
    let typed = "fn f(x: u8) -> u8 {\n    let mut v: u8 = match x {\n        0 => 1,\n        _ => 20,\n    };\n    v\n}\n";
    assert!(!remapped(typed)?);
    let tail = "fn f(x: u8) -> u8 {\n    match x {\n        0 => 1,\n        _ => 20,\n    }\n}\n";
    assert!(!remapped(tail)?);
    Ok(())
}

#[test]
fn computed_arm_input_names_only_a_computed_scrutinee_with_a_readable_arm() {
    let body = |scrutinee: &str, arm: &str| {
        format!(
            "fn reason(a: &str, b: &str) -> u32 {{\n    match {scrutinee} {{\n        {arm}\n        _ => 0,\n    }}\n}}"
        )
    };
    let arm = "(Ok(x), Ok(y)) => x + y,";
    let computed = "(a.parse::<u32>(), b.parse::<u32>())";
    let owner_of = |text: &str| self::owner(text, "reason");
    let found = |text: &str, expression: &str| {
        computed_arm_input(&arm_probe(expression, 3), &owner_of(text))
            .map(|computed| computed.scrutinee)
    };
    assert_eq!(found(&body(computed, arm), arm).as_deref(), Some(computed));
    assert_eq!(
        found(&body("(a.next(), b.next())", arm), arm).as_deref(),
        Some("(a.next(), b.next())")
    );
    // Plain parameter, field, bare-name tuple, constructor: not computed.
    for scrutinee in ["a", "a.len", "(a, b)", "Some(a)"] {
        assert!(found(&body(scrutinee, arm), arm).is_none(), "{scrutinee}");
    }
    // A guarded arm and a removed arm are other causes.
    let guarded = "(Ok(x), Ok(y)) if x > y => x,";
    assert!(found(&body(computed, guarded), guarded).is_none());
    let mut removed = arm_probe(arm, 3);
    removed.after = None;
    assert!(computed_arm_input(&removed, &owner_of(&body(computed, arm))).is_none());
    // An owner with no input a test could supply.
    let none = body(computed, arm).replace("a: &str, b: &str", "");
    assert!(found(&none, arm).is_none());
}

#[test]
fn computed_arm_input_needs_an_owner_input_and_a_returned_value() {
    let arm = "(Ok(x), Ok(y)) => x + y,";
    let computed = "(a.parse::<u32>(), b.parse::<u32>())";
    let found = |text: &str| {
        computed_arm_input(&arm_probe(arm, 3), &self::owner(text, "reason"))
            .map(|computed| computed.scrutinee)
    };
    let shaped = |before: &str, after: &str| {
        format!(
            "fn reason(a: &str, b: &str, log: &mut Vec<u32>) -> u32 {{\n{before}    match {computed} {{\n        {arm}\n        _ => 0,\n    }}{after}\n}}"
        )
    };
    // The match is the tail expression.
    assert!(found(&shaped("", "")).is_some());
    // The value is returned through a `let`, bare or by `return`, but not
    // when it only feeds a log or is shadowed before the return.
    let bound = |after: &str| {
        let text = shaped("    let r =", &format!(";{after}"));
        text.replace("let r =    match", "let r = match")
    };
    assert!(found(&bound("\n    r")).is_some());
    assert!(found(&bound("\n    if r > 1 { return r; }\n    0")).is_some());
    assert!(found(&bound("\n    log.push(r);\n    7")).is_none());
    assert!(found(&bound("\n    let r = 3;\n    r")).is_none());
    // A scrutinee with no owner input reads the same on every call.
    let literal = shaped("", "").replace(computed, "\"5\".parse::<u32>()");
    assert!(found(&literal).is_none());
    // The raw source is kept for display, strings included.
    let shown =
        shaped("", "").replace(computed, "\"5\".parse::<u32>().and(a.len().checked_sub(1))");
    assert_eq!(
        found(&shown).as_deref(),
        Some("\"5\".parse::<u32>().and(a.len().checked_sub(1))")
    );
}

#[test]
fn normalize_arm_pattern_equates_only_binding_renames() {
    let n = normalize_arm_pattern;
    // Binding names and `_` are one thing; whitespace collapses.
    assert_eq!(n("(Ok(x), Ok(y)) => x"), n("(Ok(_),   Ok(_)) =>"));
    assert_eq!(n("Some(count) =>"), "Some(_)");
    assert_eq!(n("n @ 1..=5 =>"), n("m @ 1..=5 =>"));
    // Literals, constructors, paths, keywords and field names are kept.
    assert_ne!(n("Ok(0) | Err(_) =>"), n("Err(_) =>"));
    assert_ne!(n("Ok(0) =>"), n("Ok(1) =>"));
    assert_ne!(n("Ok(x) =>"), n("Err(x) =>"));
    assert_ne!(n("Mode::Fast =>"), n("Mode::Slow =>"));
    assert_ne!(n("true =>"), n("false =>"));
    assert_ne!(n("Ok(ref x) =>"), n("Ok(x) =>"));
    assert_ne!(n("P { x: a } =>"), n("P { y: a } =>"));
    assert_ne!(n("\"a\" =>"), n("\"b\" =>"));
    assert_eq!(n("Ok(x) =>"), "Ok(_)");
    // A name before `(`, `{`, `::` or `!` is not a binding.
    assert_eq!(n("foo(x) =>"), "foo(_)");
    assert_eq!(n("a::B =>"), "a::B");
    // A guard keeps its own text; an arm line's body is not part of the pattern.
    assert_ne!(n("Ok(x) if x > 1 =>"), n("Ok(x) if x > 2 =>"));
    assert_ne!(n("Ok(x) if x > 1 =>"), n("Ok(x) =>"));
    assert_eq!(n("Ok(x) => x + 1,"), n("Ok(y) => y * 2,"));
}

#[test]
fn arm_pattern_unchanged_pairs_one_removed_arm_or_a_clean_addition() {
    let probe = |before: Option<&str>, after: &str| {
        let mut probe = arm_probe(after, 3);
        probe.before = before.map(str::to_string);
        probe
    };
    let renamed = probe(Some("(Ok(_), Ok(_)) => a.cmp(b),"), "(Ok(x), Ok(y)) =>");
    assert!(arm_pattern_unchanged(&renamed, Some(1)));
    // Unknown removed lines, an ambiguous pairing and a narrowed pattern refuse.
    assert!(!arm_pattern_unchanged(&renamed, None));
    assert!(!arm_pattern_unchanged(&renamed, Some(2)));
    assert!(!arm_pattern_unchanged(&renamed, Some(0)));
    let narrowed = probe(Some("Ok(0) | Err(_) => Err(e),"), "Err(_) =>");
    assert!(!arm_pattern_unchanged(&narrowed, Some(1)));
    // A new arm needs a diff with no removed arm line.
    let added = probe(None, "Ok(0) =>");
    assert!(arm_pattern_unchanged(&added, Some(0)));
    assert!(!arm_pattern_unchanged(&added, Some(1)));
    assert!(!arm_pattern_unchanged(&added, None));
    let mut removed_only = probe(Some("Ok(0) => 1,"), "Ok(0) =>");
    removed_only.after = None;
    assert!(!arm_pattern_unchanged(&removed_only, Some(1)));
}

/// #15320 review: a pin must compare the owner call itself, not a value
/// derived from it or a call that wraps it.
#[test]
fn oracle_pins_owner_result_needs_the_call_as_the_compared_operand() {
    let pins = |oracle: &str| oracle_pins_owner_result(oracle, "f");
    assert!(pins("assert_eq!(f(\"1\", \"2\"), vec![1]);"));
    assert!(pins("assert_eq!(Ok(1), f(a, b));"));
    assert!(pins("assert_eq!(limiter.f(\"a\"), 0);"));
    assert!(pins("assert_eq!(Self::f(1), 2);"));
    assert!(pins("assert_eq!(&f(1), &2);"));
    assert!(pins("assert_eq!(f::<u8>(1).unwrap(), 2);"));
    assert!(pins("assert_ne!(f(g(1)), 2);"));
    // Derived, wrapped or combined values, other names, and non-comparisons.
    assert!(!pins("assert_eq!(f(\"1\", \"2\").len(), 1);"));
    assert!(!pins("assert_eq!(f(1).0, 1);"));
    assert!(!pins("assert_eq!(wrap(f(1)), 1);"));
    assert!(!pins("assert_eq!(Some(f(1)), None);"));
    assert!(!pins("assert_eq!(g(2) * f(1), 0);"));
    assert!(!pins("assert_eq!(f(1) + 1, 2);"));
    assert!(!pins("assert_eq!(of(1), 2);"));
    assert!(!pins("assert_eq!(state.budget, 10);"));
    assert!(!pins("assert_eq!(\"f(1)\", name);"));
    assert!(!pins("assert!(f(1));"));
    assert!(!oracle_pins_owner_result("assert_eq!(f(1), 2);", ""));
}

/// #15320 review: a local counts as an owner input only when its value
/// derives, transitively, from a parameter or `self`.
#[test]
fn computed_arm_input_needs_a_scrutinee_derived_from_an_owner_input() {
    let arm = "Some(x) => x + 1,";
    let found = |text: &str| computed_arm_input(&arm_probe(arm, 4), &self::owner(text, "reason"));
    let shaped = |binding: &str| {
        format!(
            "fn reason(a: &str) -> u32 {{\n    {binding}\n    match lookup(k) {{\n        {arm}\n        None => 0,\n    }}\n}}"
        )
    };
    assert!(found(&shaped("let k = a.len();")).is_some());
    assert!(found(&shaped("let n = a.len(); let k = n + 1;")).is_some());
    assert!(found(&shaped("let k: usize = a.len();")).is_some());
    // Bound from literals or constants only: the same value on every call.
    assert!(found(&shaped("let k = 3;")).is_none());
    assert!(found(&shaped("let n = 3; let k = n + LIMIT;")).is_none());
    assert!(found(&shaped("let k: usize = 3; let unused = a.len();")).is_none());
    // A name any site binds from a non-input is not an input anywhere.
    assert!(found(&shaped("for k in a.bytes() { drop(k); } let k = 3;")).is_none());
    assert!(found(&shaped("let k = a.len(); let k = 3;")).is_none());
    assert!(found(&shaped("let a = 3; let k = a;")).is_none());
    assert!(found(&shaped("let k; k = 3;")).is_none());
    assert!(found(&shaped("let k = a.len(); let f = |k| k + 1;")).is_none());
    assert!(found(&shaped("let n = 3; let n = a.len(); let k = n;")).is_none());
}

/// #15320 review: an arm that produces no value is not observed by an
/// assertion on the owner's result.
#[test]
fn computed_arm_input_refuses_an_arm_that_diverges() {
    let shaped = |arm: &str| {
        format!(
            "fn reason(a: &str) -> u32 {{\n    match a.trim().len() {{\n        {arm}\n        _ => 2,\n    }}\n}}"
        )
    };
    let found = |arm: &str| {
        let pattern = arm.split("=>").next().unwrap_or_default();
        computed_arm_input(
            &arm_probe(&format!("{pattern}=>"), 3),
            &self::owner(&shaped(arm), "reason"),
        )
    };
    assert!(found("0 => 1,").is_some());
    assert!(found("0 => return 1,").is_some());
    for arm in [
        "0 => panic!(\"empty\"),",
        "0 => unreachable!(),",
        "0 => todo!(),",
        "0 => unimplemented!(),",
        "0 => { panic!(\"empty\") }",
        "0 => {\n            panic!(\"empty\")\n        }",
        "0 => { eprintln!(\"x\"); panic!(\"empty\") }",
        "0 => {\n            let m = 1;\n            std::unreachable!(\"{m}\")\n        }",
        "0 => std::process::exit(2),",
        "0 => continue,",
        "0 => { log(1); continue }",
        "0 => {\n            log(1);\n            break;\n        }",
    ] {
        assert!(found(arm).is_none(), "{arm}");
    }
}

/// #15320 review: inside a closure, `return` and the tail belong to the
/// closure, so the arm's value is not the owner's result.
#[test]
fn computed_arm_input_refuses_a_match_inside_a_closure() {
    let arm = "1 => return 1,";
    let found = |text: &str, line: usize| {
        computed_arm_input(&arm_probe("1 =>", line), &self::owner(text, "reason")).is_some()
    };
    let direct = "fn reason(a: &str) -> u32 {\n    match a.trim().len() {\n        1 => return 1,\n        _ => 0,\n    }\n}";
    assert!(direct.contains(arm) && found(direct, 3));
    let block = "fn reason(a: &str) -> u32 {\n    let g = || {\n        match a.trim().len() {\n            1 => return 1,\n            _ => 0,\n        }\n    };\n    let _ = g();\n    7\n}";
    assert!(!found(block, 4));
    let bare = "fn reason(a: &str) -> u32 {\n    let g = || match a.trim().len() {\n        1 => return 1,\n        _ => 0,\n    };\n    let _ = g();\n    7\n}";
    assert!(!found(bare, 3));
}

/// #15320 review: the head line reported for a computed scrutinee is the line
/// of the `match` block's opening brace.
#[test]
fn computed_arm_input_reports_the_match_head_line() -> Result<(), String> {
    let text = "fn reason(a: &str, b: &str) -> u32 {\n    match (a.parse::<u32>(), b.parse::<u32>()) {\n        (Ok(x), Ok(y)) => x + y,\n        _ => 0,\n    }\n}";
    let owner = self::owner(text, "reason");
    let computed = computed_arm_input(&arm_probe("(Ok(x), Ok(y)) => x + y,", 3), &owner)
        .ok_or("premise: the scrutinee is computed")?;
    assert_eq!(computed.head_end_line, owner.start_line + 1);
    Ok(())
}

/// #15320 review: a shorthand field names the field it reads.
#[test]
fn normalize_arm_pattern_keeps_shorthand_field_names() {
    let n = normalize_arm_pattern;
    assert_ne!(n("P { x, .. } =>"), n("P { y, .. } =>"));
    assert_ne!(n("P { x, y: 0 } =>"), n("P { y, y: 0 } =>"));
    assert_ne!(n("P { ref x } =>"), n("P { ref y } =>"));
    // A binding in a field's value position, or in a tuple, is still free.
    assert_eq!(n("P { x: a, .. } =>"), n("P { x: b, .. } =>"));
    assert_eq!(n("P { x: (a, b) } =>"), n("P { x: (c, d) } =>"));
    assert_eq!(n("(a, b) =>"), n("(c, d) =>"));
}

/// #17871: a one-line arm body edit in a part the arm may skip reads like a
/// remapped result, so a selecting input confirms nothing; an edit the arm
/// always evaluates keeps its reading.
#[test]
fn a_body_edit_the_arm_may_skip_marks_the_arm_result_remapped() -> Result<(), String> {
    let remapped = |current: &str, before: &str| -> Result<bool, String> {
        let body = format!(
            "fn score(kind: Kind, strict: bool) -> u32 {{\n    match kind {{\n        {current}\n        Kind::B => 5,\n    }}\n}}\n"
        );
        let mut probe = arm_probe("Kind::A =>", 3);
        probe.before = Some(before.to_string());
        ArmSelector::establish(&probe, &owner(&body, "score"))
            .map(|selector| selector.result_remapped())
            .ok_or_else(|| format!("premise: the arm is readable in {body:?}"))
    };
    assert!(remapped(
        "Kind::A => if strict { 10 } else { 21 },",
        "Kind::A => if strict { 10 } else { 20 },"
    )?);
    assert!(!remapped("Kind::A => 11,", "Kind::A => 10,")?);
    // A changed pattern is judged by its moved inputs, not by this reading.
    assert!(!remapped(
        "Kind::A => if strict { 10 } else { 20 },",
        "Kind::C => if strict { 10 } else { 20 },"
    )?);
    Ok(())
}

/// #17514: the character in front of a name can be wider than one byte.
#[test]
fn a_value_call_is_read_after_a_wide_character() {
    for text in ["→load(x)", "“load(x)", "\u{2028}load(x)"] {
        assert!(contains_value_call(text), "{text}");
    }
    assert!(!contains_value_call("→Some(x)"));
}
