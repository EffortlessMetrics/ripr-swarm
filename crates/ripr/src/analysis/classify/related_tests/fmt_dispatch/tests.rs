#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::super::find_related_tests;
use crate::analysis::facts::{FileFacts, FunctionSourceRole, OwnedRustIndex};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{
    DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation, SymbolId,
};
use std::path::PathBuf;

fn fmt_function(file: &str, impl_header: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("{file}::impl {impl_header}::fmt")),
        name: "fmt".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 3,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn test_with_body(name: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/other.rs"),
        start_line: 1,
        end_line: 4,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn probe() -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:fmt".to_string()),
        location: SourceLocation::new("src/error.rs", 2, 1),
        owner: Some(SymbolId("src/error.rs::fmt".to_string())),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Value,
        before: None,
        after: Some("write!(f, \"x\")".to_string()),
        expression: "write!(f, \"x\")".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// Reasons the tests relate through for the given `fmt` impl owners.
fn reasons(impls: &[&str], owner: usize, bodies: &[&str]) -> Vec<(String, RelationReason)> {
    reasons_with(impls, owner, bodies, &[])
}

/// Like `reasons`, with extra source files (type declarations elsewhere).
fn reasons_with(
    impls: &[&str],
    owner: usize,
    bodies: &[&str],
    extra_sources: &[&str],
) -> Vec<(String, RelationReason)> {
    reasons_full(impls, owner, bodies, extra_sources, Vec::new())
}

fn reasons_full(
    impls: &[&str],
    owner: usize,
    bodies: &[&str],
    extra_sources: &[&str],
    extra_functions: Vec<FunctionSummary>,
) -> Vec<(String, RelationReason)> {
    // Each distinct self type is declared once in the owner's file.
    let mut declared: Vec<&str> = impls
        .iter()
        .filter_map(|header| header.rsplit_once(" for ").map(|(_, ty)| ty))
        .collect();
    declared.sort_unstable();
    declared.dedup();
    let owner_source: String = declared
        .iter()
        .map(|ty| format!("pub struct {ty};\n"))
        .collect();
    let mut files = std::collections::BTreeMap::new();
    for (path, source) in std::iter::once(("src/error.rs".to_string(), owner_source.as_str()))
        .chain(
            extra_sources
                .iter()
                .enumerate()
                .map(|(at, source)| (format!("src/extra{at}.rs"), *source)),
        )
    {
        files.insert(
            PathBuf::from(&path),
            FileFacts {
                path: PathBuf::from(&path),
                source: source.into(),
                ..FileFacts::default()
            },
        );
    }
    let mut functions: Vec<FunctionSummary> = impls
        .iter()
        .map(|header| fmt_function("src/error.rs", header))
        .collect();
    let owner = functions[owner].clone();
    functions.extend(extra_functions);
    let tests: Vec<TestSummary> = bodies
        .iter()
        .enumerate()
        .map(|(at, body)| test_with_body(&format!("t{at}"), body))
        .collect();
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions,
        tests,
        files,
        ..Default::default()
    });
    find_related_tests(&probe(), Some(&owner), &index, true, None, None)
        .into_iter()
        .map(|(test, reason)| (test.name.clone(), reason))
        .collect()
}

fn direct(reasons: &[(String, RelationReason)], name: &str) -> bool {
    reasons
        .iter()
        .any(|(test, reason)| test == name && *reason == RelationReason::DirectOwnerCall)
}

/// Two `fmt` owners (`Alpha`, `Beta`) and one test per type, indexed once.
fn two_owner_index() -> RustIndex {
    let source = "pub struct Alpha;\npub struct Beta;\n";
    let mut files = std::collections::BTreeMap::new();
    files.insert(
        PathBuf::from("src/error.rs"),
        FileFacts {
            path: PathBuf::from("src/error.rs"),
            source: source.into(),
            ..FileFacts::default()
        },
    );
    RustIndex::from_owned(OwnedRustIndex {
        functions: vec![
            fmt_function("src/error.rs", "fmt::Display for Alpha"),
            fmt_function("src/error.rs", "fmt::Display for Beta"),
        ],
        tests: vec![
            test_with_body("ta", "assert_eq!(Alpha.to_string(), \"a\");"),
            test_with_body("tb", "assert_eq!(Beta.to_string(), \"b\");"),
        ],
        files,
        ..Default::default()
    })
}

fn related_names(
    index: &RustIndex,
    candidates: &super::super::RelatedTestCandidateIndex,
    owner: &FunctionSummary,
) -> Vec<String> {
    super::super::find_related_tests_with_candidate_index(
        &probe(),
        Some(owner),
        index,
        true,
        None,
        None,
        candidates,
    )
    .into_iter()
    .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
    .map(|(test, _)| test.name.clone())
    .collect()
}

#[test]
fn fmt_context_is_built_once_per_owner_across_probes() {
    let index = two_owner_index();
    let candidates = super::super::RelatedTestCandidateIndex::new(&index);
    let memo = candidates.fmt_contexts();
    let owners: Vec<&FunctionSummary> = index.functions().iter().collect();
    assert_eq!(owners.len(), 2, "fixture must index both fmt owners");
    assert_eq!(memo.builds_for_test(), 0);

    // Several probes of the Alpha owner share one build.
    for _ in 0..4 {
        assert_eq!(related_names(&index, &candidates, owners[0]), ["ta"]);
    }
    assert_eq!(memo.builds_for_test(), 1, "four probes, one owner");

    // A different owner builds its own context and stays independent.
    for _ in 0..3 {
        assert_eq!(related_names(&index, &candidates, owners[1]), ["tb"]);
    }
    assert_eq!(memo.builds_for_test(), 2, "two owners, two builds");

    // Interleaved re-queries of both owners hit the cache.
    assert_eq!(related_names(&index, &candidates, owners[0]), ["ta"]);
    assert_eq!(related_names(&index, &candidates, owners[1]), ["tb"]);
    assert_eq!(memo.builds_for_test(), 2);
}

#[test]
fn fmt_context_memo_never_serves_another_index_or_foreign_owner() {
    let index = two_owner_index();
    let other = two_owner_index();
    let candidates = super::super::RelatedTestCandidateIndex::new(&index);
    let memo = candidates.fmt_contexts();
    let owners: Vec<&FunctionSummary> = index.functions().iter().collect();
    assert_eq!(owners.len(), 2, "fixture must index both fmt owners");
    let owner = owners[0];
    assert!(memo.context(&index, owner).is_some());
    // A clone of the owner is not an element of the index: built fresh.
    let foreign = owner.clone();
    assert!(memo.context(&index, &foreign).is_some());
    assert_eq!(memo.builds_for_test(), 2, "foreign owner is not cached");
    assert!(memo.context(&other, owner).is_some());
    assert_eq!(memo.builds_for_test(), 3, "another index is not cached");
    assert!(memo.context(&index, owner).is_some());
    assert_eq!(memo.builds_for_test(), 3, "bound index still hits");
}

/// Related tests of a helper `sanitize_label` whose one caller is the
/// `fmt` of `impls[0]`, reached through a one-hop helper chain (#8999).
fn helper_reasons(impls: &[&str], bodies: &[&str]) -> Vec<(String, RelationReason)> {
    helper_reasons_via(impls, bodies, &[(true, false)])
}

/// Like `helper_reasons`, with the chain given from the helper upward as
/// `(is_fmt_hop, through_macro)`. A non-fmt hop is a free `wrapper`.
fn helper_reasons_via(
    impls: &[&str],
    bodies: &[&str],
    hops: &[(bool, bool)],
) -> Vec<(String, RelationReason)> {
    use crate::analysis::classify::helper_transfer::{HelperChain, HelperHop};
    let mut files = std::collections::BTreeMap::new();
    let source = "pub struct Merge;\npub struct Other;\n";
    files.insert(
        PathBuf::from("src/error.rs"),
        FileFacts {
            path: PathBuf::from("src/error.rs"),
            source: source.into(),
            ..FileFacts::default()
        },
    );
    let mut helper = fmt_function("src/error.rs", "unused");
    helper.id = SymbolId("src/error.rs::sanitize_label".to_string());
    helper.name = "sanitize_label".to_string();
    let fmts: Vec<FunctionSummary> = impls
        .iter()
        .map(|header| fmt_function("src/error.rs", header))
        .collect();
    let chain = HelperChain {
        hops: hops
            .iter()
            .map(|&(is_fmt, through_macro)| {
                let mut caller = fmts[0].clone();
                if !is_fmt {
                    caller.id = SymbolId("src/error.rs::wrapper".to_string());
                    caller.name = "wrapper".to_string();
                }
                HelperHop {
                    caller,
                    call_text: "sanitize_label(l)".to_string(),
                    arguments: vec!["l".to_string()],
                    receiver: None,
                    through_macro,
                    multi_site: false,
                    module_qualified: false,
                    crate_qualifier: None,
                    transparent_macros_rebound: false,
                    verified_macro_roots: Vec::new(),
                    diverging_handlers: Vec::new(),
                }
            })
            .collect(),
        stop_above: None,
    };
    let mut functions = vec![helper.clone()];
    functions.extend(fmts);
    let tests: Vec<TestSummary> = bodies
        .iter()
        .enumerate()
        .map(|(at, body)| test_with_body(&format!("t{at}"), body))
        .collect();
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions,
        tests,
        files,
        ..Default::default()
    });
    let mut probe = probe();
    probe.owner = Some(helper.id.clone());
    probe.expression = "s.replace('\\n', \" \")".to_string();
    find_related_tests(&probe, Some(&helper), &index, true, Some(&chain), None)
        .into_iter()
        .map(|(test, reason)| (test.name.clone(), reason))
        .collect()
}

#[test]
fn a_helper_called_only_by_display_fmt_is_reached_by_formatting_the_type() {
    let reasons = helper_reasons(
        &["fmt::Display for Merge"],
        &[
            "let merge: Merge = Merge::new(vec![]);\nassert_eq!(\n    merge.to_string(),\n    \"a\"\n);",
            "let merge = Merge { labels: vec![] };\nassert_eq!(format!(\"{}\", merge), \"a\");",
            // Refused: another type, the other trait's placeholder, an
            // untyped factory, and a test that never formats the value.
            "let other = Other;\nassert_eq!(other.to_string(), \"a\");",
            "let merge = Merge;\nassert_eq!(format!(\"{:?}\", merge), \"a\");",
            "let merge = Merge::new(vec![]);\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = Merge;\nassert_eq!(merge.len(), 0);",
            // A path-qualified initializer names the local type only
            // with an in-crate prefix, like an annotation.
            "let merge = crate::Merge { labels: vec![] };\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = self::Merge { labels: vec![] };\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = super::Merge { labels: vec![] };\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = other_crate::Merge { labels: vec![] };\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = other_crate::Merge(vec![]);\nassert_eq!(merge.to_string(), \"a\");",
            "let merge = other_crate::Merge::Variant;\nassert_eq!(merge.to_string(), \"a\");",
            // A path-qualified annotation names the local type only with
            // an in-crate prefix.
            "let merge: crate::Merge = Merge;\nassert_eq!(merge.to_string(), \"a\");",
            "let merge: other_crate::Merge = Merge;\nassert_eq!(merge.to_string(), \"a\");",
            "let merge: shared::Merge = Merge;\nassert_eq!(merge.to_string(), \"a\");",
        ],
    );
    let helper_calls: Vec<&str> = reasons
        .iter()
        .filter(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        helper_calls,
        ["t0", "t1", "t12", "t6", "t7", "t8"],
        "{reasons:?}"
    );
    assert!(
        !reasons
            .iter()
            .any(|(_, reason)| *reason == RelationReason::DirectOwnerCall),
        "reaching a helper through fmt is never a direct owner call: {reasons:?}"
    );
}

#[test]
fn a_macro_argument_hop_carries_no_formatting_reach() {
    let body = "let merge: Merge = Merge::new(vec![]);\nassert_eq!(merge.to_string(), \"a\");";
    let direct = helper_reasons_via(&["fmt::Display for Merge"], &[body], &[(true, false)]);
    assert!(
        direct
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "premise: the same test reaches through a call hop: {direct:?}"
    );
    let through_macro = helper_reasons_via(&["fmt::Display for Merge"], &[body], &[(true, true)]);
    // The macro hop sits below the fmt hop: the helper is only named as a
    // macro token argument of `wrapper`, which `fmt` calls.
    let below = helper_reasons_via(
        &["fmt::Display for Merge"],
        &[body],
        &[(false, true), (true, false)],
    );
    assert!(
        !below
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "{below:?}"
    );
    let above = helper_reasons_via(
        &["fmt::Display for Merge"],
        &[body],
        &[(false, false), (true, false)],
    );
    assert!(
        above
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "premise: direct hops below the fmt hop keep the reach: {above:?}"
    );
    assert!(
        !through_macro
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "{through_macro:?}"
    );
}

#[test]
fn a_helper_chain_entry_that_is_not_a_fmt_owner_is_not_reached_by_formatting() {
    // The chain entry is `fmt` of a trait other than Display/Debug.
    let reasons = helper_reasons(
        &["fmt::LowerHex for Merge"],
        &["let merge = Merge;\nassert_eq!(merge.to_string(), \"a\");"],
    );
    assert!(
        !reasons
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "{reasons:?}"
    );
}

#[test]
fn two_display_impls_for_the_entry_type_fail_closed() {
    let reasons = helper_reasons(
        &["fmt::Display for Merge", "fmt::Display for Merge"],
        &["let merge = Merge;\nassert_eq!(merge.to_string(), \"a\");"],
    );
    assert!(
        !reasons
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "{reasons:?}"
    );
}

#[test]
fn debug_format_of_constructed_value_reaches_debug_fmt() {
    let related = reasons(
        &["fmt::Debug for DecodeError"],
        0,
        &[
            "let err = DecodeError::InvalidLastSymbol(1, b'0');\nassert_eq!(format!(\"{:?}\", err), \"InvalidLastSymbol(1, 48)\");",
            "assert_eq!(format!(\"{:?}\", DecodeError::InvalidByte(0, 1)), \"x\");",
            "let err = DecodeError::InvalidByte(0, 1);\nassert_eq!(format!(\"{err:#?}\"), \"x\");",
            "let mut out = String::new();\nlet e = DecodeError::InvalidByte(0, 1);\nwrite!(out, \"{:?}\", &e).unwrap();",
        ],
    );
    for name in ["t0", "t1", "t2", "t3"] {
        assert!(direct(&related, name), "{name}: {related:?}");
    }
}

#[test]
fn display_dispatch_covers_braces_and_to_string() {
    let related = reasons(
        &["fmt::Display for DecodeError"],
        0,
        &[
            "let err = DecodeError::InvalidByte(0, 1);\nassert_eq!(format!(\"{}\", err), \"x\");",
            "let err = DecodeError::InvalidByte(0, 1);\nassert_eq!(err.to_string(), \"x\");",
            "println!(\"{}: {}\", 7, DecodeError::InvalidByte(0, 1));",
        ],
    );
    for name in ["t0", "t1", "t2"] {
        assert!(direct(&related, name), "{name}: {related:?}");
    }
}

#[test]
fn mismatched_trait_unrelated_type_and_unknown_value_do_not_reach() {
    let related = reasons(
        &["fmt::Debug for DecodeError"],
        0,
        &[
            // Display placeholder cannot run Debug::fmt.
            "let err = DecodeError::InvalidByte(0, 1);\nformat!(\"{}\", err);",
            // Debug of an unrelated type.
            "let other = EncodeError::Overflow;\nassert_eq!(format!(\"{:?}\", other), \"x\");",
            // Argument of unknown type.
            "let err = decode(input).unwrap_err();\nformat!(\"{:?}\", err);",
            // Another placeholder's argument is the typed one; this one is not.
            "let err = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?} {}\", 1, err);",
            // `to_string` is Display, not Debug.
            "let err = DecodeError::InvalidByte(0, 1);\nerr.to_string();",
            // `$` width arguments shift positions; fail closed.
            "let err = DecodeError::InvalidByte(0, 1);\nformat!(\"{:1$?}\", err, 5);",
            // Typed only after the macro.
            "format!(\"{:?}\", err);\nlet err = DecodeError::InvalidByte(0, 1);",
        ],
    );
    assert!(related.is_empty(), "{related:?}");
}

/// Whether `assertion` pins the output of the one `fmt` owner in `impls`.
fn pins_display_string(impls: &[&str], assertion: &str, body: &str) -> bool {
    use crate::analysis::facts::OracleFact;
    use crate::domain::{OracleKind, OracleStrength};
    let mut declared: Vec<&str> = impls
        .iter()
        .filter_map(|header| header.rsplit_once(" for ").map(|(_, ty)| ty))
        .collect();
    declared.sort_unstable();
    declared.dedup();
    let source: String = declared
        .iter()
        .map(|ty| format!("pub struct {ty};\n"))
        .collect();
    let mut files = std::collections::BTreeMap::new();
    files.insert(
        PathBuf::from("src/error.rs"),
        FileFacts {
            path: PathBuf::from("src/error.rs"),
            source: source.as_str().into(),
            ..FileFacts::default()
        },
    );
    let functions: Vec<FunctionSummary> = impls
        .iter()
        .map(|header| fmt_function("src/error.rs", header))
        .collect();
    let owner = functions[0].clone();
    let mut test = test_with_body("t0", body);
    let fact = OracleFact {
        line: 2,
        text: assertion.to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    test.assertions = vec![fact.clone()];
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions,
        tests: vec![test.clone()],
        files,
        ..Default::default()
    });
    super::assertion_pins_display_string(&test, &fact, &owner, &index)
}

#[test]
fn display_to_string_against_a_literal_pins_the_display_output() {
    let impls = ["fmt::Display for Temp"];
    for (assertion, body) in [
        (
            "assert_eq!(Temp(21).to_string(), \"21C\");",
            "assert_eq!(Temp(21).to_string(), \"21C\");",
        ),
        (
            "assert_eq!(\"21C\", t.to_string());",
            "let t = Temp(21);\nassert_eq!(\"21C\", t.to_string());",
        ),
    ] {
        assert!(pins_display_string(&impls, assertion, body), "{body}");
    }
}

#[test]
fn display_string_pin_refuses_a_computed_or_doubled_expectation() {
    let display = ["fmt::Display for Temp"];
    for assertion in [
        "assert_eq!(Temp(1).to_string(), \"1\".to_owned() + \"C\");",
        "assert_eq!(\"1C\", \"1C\");",
    ] {
        assert!(
            !pins_display_string(&display, assertion, assertion),
            "{assertion}"
        );
    }
    // The same side written twice has no single assertion span.
    let twice =
        "assert_eq!(Temp(1).to_string(), \"1C\");\nassert_eq!(Temp(1).to_string(), \"1C\");";
    assert!(!pins_display_string(
        &display,
        "assert_eq!(Temp(1).to_string(), \"1C\");",
        twice
    ));
}

#[test]
fn only_a_change_to_string_literal_text_counts_as_literal_only() {
    let same =
        |before: &str, after: &str| super::changes_only_string_literals(Some(before), Some(after));
    assert!(same(
        "write!(f, \"{}C\", self.0)",
        "write!(f, \"{}F\", self.0)"
    ));
    assert!(same(
        "write!(f, \"{}C\", self.0)",
        "write!(f, \"{}\\u{b0}C\", self.0)"
    ));
    // An argument changed, with or without a literal change beside it.
    assert!(!same(
        "write!(f, \"{}C\", self.0)",
        "write!(f, \"{}C\", self.0 * 2)"
    ));
    assert!(!same(
        "write!(f, \"{}C\", self.0)",
        "write!(f, \"{}F\", self.1)"
    ));
    // A changed placeholder is an argument edit in disguise (#9836): the
    // same value may print the same under `{}`, `{:?}` and `{0}`.
    assert!(!same(
        "write!(f, \"{}\u{b0}C\", self.0)",
        "write!(f, \"{:?}\u{b0}C\", self.0)"
    ));
    assert!(!same(
        "write!(f, \"{}\u{b0}C\", self.0)",
        "write!(f, \"{0}\u{b0}C\", self.0)"
    ));
    // An added or removed group, and an escape traded for a group.
    assert!(!same("write!(f, \"C\")", "write!(f, \"{}C\", self.0)"));
    assert!(!same("write!(f, \"{{}}\")", "write!(f, \"{}\", self.0)"));
    // Text beside identical groups stays text; multiple changed fragments refuse.
    assert!(same(
        "write!(f, \"{} C\", self.0)",
        "write!(f, \"{} F\", self.0)"
    ));
    assert!(!same(
        "write!(f, \"{{{}}}\", self.0)",
        "write!(f, \"[{}]\", self.0)"
    ));
    // Argument-string edits conservatively refuse: precision may hide them.
    assert!(!same(
        "write!(f, \"{}\", \"a}\")",
        "write!(f, \"{}\", \"b}\")"
    ));
    assert!(!same(
        "write!(f, \"{}\", \"a}\")",
        "write!(f, \"{:?}\", \"a}\")"
    ));
    // Unchanged argument braces cannot hide a real template-fragment edit.
    assert!(same(
        r#"write!(f, "{} C", "a}")"#,
        r#"write!(f, "{} F", "a}")"#
    ));
    // Nested width/precision arguments (`{:{}}`) are valid syntax this reader
    // does not interpret: a named conservative gap that withholds credit.
    assert!(!same(
        r#"write!(f, "{:{}}C", self.0, w)"#,
        r#"write!(f, "{:{}}F", self.0, w)"#
    ));
    assert!(!same(
        r#"write!(f, "{:.{}}C", self.0, w)"#,
        r#"write!(f, "{:.{}}F", self.0, w)"#
    ));
    // A lone brace is not format text ripr reads.
    assert!(!same("write!(f, \"a}\")", "write!(f, \"b}\")"));
    // A brace is a valid fill character before an alignment marker (#9836).
    assert!(same(
        r#"write!(f, "{:{<3}C", self.0)"#,
        r#"write!(f, "{:{<3}F", self.0)"#
    ));
    assert!(same(
        r#"write!(f, "{:}>3}C", self.0)"#,
        r#"write!(f, "{:}>3}F", self.0)"#
    ));
    assert!(same(
        r#"write!(f, "{:x<3}C", self.0)"#,
        r#"write!(f, "{:x<3}F", self.0)"#
    ));
    // Changing the fill, or dropping the alignment so the brace is no fill, is a group edit.
    assert!(!same(
        r#"write!(f, "{:{<3}C", self.0)"#,
        r#"write!(f, "{:}<3}F", self.0)"#
    ));
    assert!(!same(
        r#"write!(f, "{:{<3}C", self.0)"#,
        r#"write!(f, "{:{3}F", self.0)"#
    ));
    assert!(!same(
        r#"write!(f, "{:{{}}C", self.0)"#,
        r#"write!(f, "{:{{}}F", self.0)"#
    ));
    // Nothing changed, or no prior text.
    assert!(!same("write!(f, \"x\")", "write!(f, \"x\")"));
    assert!(!super::changes_only_string_literals(
        None,
        Some("write!(f, \"x\")")
    ));
    // An unterminated literal is not read.
    assert!(!same("write!(f, \"x)", "write!(f, \"y)"));
}

#[test]
fn line_continuations_stay_with_their_enclosing_fragment_or_group() {
    let same =
        |before: &str, after: &str| super::changes_only_string_literals(Some(before), Some(after));
    // Fixed output sits beside the skipped bytes: a spelling-only edit.
    assert!(same(
        "write!(f, \"x\\\n   y{}\", self.0)",
        "write!(f, \"xy{}\", self.0)"
    ));
    // Skipped bytes inside a group belong to that group, so editing them
    // edits the placeholder.
    assert!(!same(
        "write!(f, \"{\\\n   }C\", self.0)",
        "write!(f, \"{}F\", self.0)"
    ));
    // A leading continuation has no item to join and is not read.
    assert!(!same(
        "write!(f, \"\\\n   {}C\", self.0)",
        "write!(f, \"{}F\", self.0)"
    ));
}

#[test]
fn literal_only_credit_refuses_hidden_or_unchanged_runtime_edits() {
    let same =
        |before: &str, after: &str| super::changes_only_string_literals(Some(before), Some(after));
    for (before, after) in [
        (
            r#"write!(f, "\u{7b}\u{7d}C", self.0)"#,
            r#"write!(f, "\u{7b}:?\u{7d}C", self.0)"#,
        ),
        (
            r#"write!(f, "\x7b\x7dC", self.0)"#,
            r#"write!(f, "\x7b0\x7dC", self.0)"#,
        ),
        (
            r##"write!(f, r#"quoted"marker"{}C"#, self.0)"##,
            r##"write!(f, r#"quoted"marker"{:?}C"#, self.0)"##,
        ),
        (
            r#"write!(f, "{}\qC", self.0)"#,
            r#"write!(f, "{}\qF", self.0)"#,
        ),
        (
            r#"write!(f, "{}\u{zz}C", self.0)"#,
            r#"write!(f, "{}\u{zz}F", self.0)"#,
        ),
        (
            r#"write!(f, "{}\u{110000}C", self.0)"#,
            r#"write!(f, "{}\u{110000}F", self.0)"#,
        ),
        (
            r#"write!(f, "{}\u{C", self.0)"#,
            r#"write!(f, "{}\u{F", self.0)"#,
        ),
        (
            r#"write!(f, "{}{}{}", '"', self.0, '"')"#,
            r#"write!(f, "{}{}{}", '"', self.1, '"')"#,
        ),
        (
            r#"write!(f, "{}x{}", "", "")"#,
            r#"write!(f, "{}{}x", "", "")"#,
        ),
        (r#"write!(f, "{:.0}", "a}")"#, r#"write!(f, "{:.0}", "b}")"#),
    ] {
        assert!(!same(before, after), "{before} -> {after}");
    }
    assert!(same(
        r#"write!(f, "{}°C", self.0)"#,
        r#"write!(f, "{}\u{b0}F", self.0)"#
    ));
    // Re-spelling a placeholder edits no fixed fragment: not literal-only.
    assert!(!same(
        r#"write!(f, "{}C", self.0)"#,
        r#"write!(f, "\u{7b}\u{7d}C", self.0)"#
    ));
    // A spelling-only rewrite of fixed text prints the same output: the pin
    // stays valid (corpus row `idiom-display-string-pin`), so it is not withheld.
    assert!(same(
        r#"write!(f, "{}°C", self.0)"#,
        r#"write!(f, "{}\u{b0}C", self.0)"#
    ));
}

#[test]
fn display_string_pin_refuses_other_receivers_expectations_and_traits() {
    let display = ["fmt::Display for Temp"];
    for (assertion, body) in [
        // A value of another type.
        (
            "assert_eq!(Other(1).to_string(), \"1C\");",
            "assert_eq!(Other(1).to_string(), \"1C\");",
        ),
        // A receiver of unknown type.
        (
            "assert_eq!(t.to_string(), \"1C\");",
            "let t = make();\nassert_eq!(t.to_string(), \"1C\");",
        ),
        // An expected string computed rather than written.
        (
            "assert_eq!(Temp(1).to_string(), expected);",
            "assert_eq!(Temp(1).to_string(), expected);",
        ),
        // Both sides are values, neither a literal.
        (
            "assert_eq!(Temp(1).to_string(), Temp(2).to_string());",
            "assert_eq!(Temp(1).to_string(), Temp(2).to_string());",
        ),
        // Not an equality assertion.
        (
            "assert!(Temp(1).to_string() == \"1C\");",
            "assert!(Temp(1).to_string() == \"1C\");",
        ),
    ] {
        assert!(!pins_display_string(&display, assertion, body), "{body}");
    }
    // `to_string` is Display, not Debug.
    assert!(!pins_display_string(
        &["fmt::Debug for Temp"],
        "assert_eq!(Temp(1).to_string(), \"1C\");",
        "assert_eq!(Temp(1).to_string(), \"1C\");",
    ));
}

#[test]
fn ambiguous_fmt_impls_for_one_type_fail_closed() {
    let related = reasons(
        &["fmt::Debug for DecodeError", "fmt::Debug for DecodeError"],
        0,
        &["let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?}\", e);"],
    );
    assert!(related.is_empty(), "{related:?}");
}

#[test]
fn sibling_impl_of_another_type_is_not_linked() {
    // The test formats a `DecodeError`; the changed owner is the
    // `EncodeError` Debug impl.
    let related = reasons(
        &["fmt::Debug for DecodeError", "fmt::Debug for EncodeError"],
        1,
        &["let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?}\", e);"],
    );
    assert!(related.is_empty(), "{related:?}");
}

#[test]
fn same_named_type_declared_elsewhere_fails_closed() {
    // Another `DecodeError` (say with a derived `Debug`) makes the bare
    // type name ambiguous, so the formatted value may be that one.
    let related = reasons_with(
        &["fmt::Debug for DecodeError"],
        0,
        &["let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?}\", e);"],
        &["#[derive(Debug)]\npub enum DecodeError { A }\n"],
    );
    assert!(related.is_empty(), "{related:?}");
    // A mention in a comment or string is not a declaration.
    let related = reasons_with(
        &["fmt::Debug for DecodeError"],
        0,
        &["let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?}\", e);"],
        &["// pub struct DecodeError;\nconst S: &str = \"enum DecodeError\";\n"],
    );
    assert!(direct(&related, "t0"), "{related:?}");
}

#[test]
fn display_and_debug_impls_of_one_type_are_told_apart() {
    let impls = ["fmt::Display for DecodeError", "fmt::Debug for DecodeError"];
    let display_only = "let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{}\", e);";
    let debug_only = "let e = DecodeError::InvalidByte(0, 1);\nformat!(\"{:?}\", e);";
    let display_owner = reasons(&impls, 0, &[display_only, debug_only]);
    assert!(direct(&display_owner, "t0"), "{display_owner:?}");
    assert!(!display_owner.iter().any(|(name, _)| name == "t1"));
    let debug_owner = reasons(&impls, 1, &[display_only, debug_only]);
    assert!(direct(&debug_owner, "t1"), "{debug_owner:?}");
    assert!(!debug_owner.iter().any(|(name, _)| name == "t0"));
}

#[test]
fn placeholder_and_macro_forms_are_parsed() {
    let display = |body: &str| {
        let related = reasons(&["fmt::Display for DecodeError"], 0, &[body]);
        direct(&related, "t0")
    };
    let ctor = "let e = DecodeError::InvalidByte(0, 1);\n";
    // Positional index, named argument, width spec, escaped braces.
    assert!(display(&format!("{ctor}format!(\"{{1}} {{0}}\", 1, e);")));
    assert!(display(&format!("{ctor}format!(\"{{v}}\", v = e);")));
    assert!(display(&format!("{ctor}format!(\"{{:>8}}\", e);")));
    assert!(display(&format!("{ctor}format!(\"{{{{}}}} {{}}\", e);")));
    assert!(display(&format!("{ctor}println!(\"{{}}\", e);")));
    assert!(display(&format!(
        "{ctor}let mut s = String::new();\nwriteln!(s, \"{{}}\", e).unwrap();"
    )));
    assert!(display("format!(\"{}\", DecodeError);"));
    // The Display placeholder takes the other argument; hex ignores `e`.
    assert!(!display(&format!("{ctor}format!(\"{{0}}\", 1, e);")));
    assert!(!display(&format!("{ctor}format!(\"{{:x}}\", e);")));
    assert!(!display(&format!(
        "{ctor}format!(\"{{0:{{width}}}}\", e, width = 5);"
    )));
    assert!(!display(&format!("{ctor}format!(\"{{{{}}}}\", e);")));
    assert!(!display(&format!(
        "{ctor}format!(\"{{v}}\", v = 1, w = e);"
    )));
    // Not a formatting macro, or destination mistaken for the value.
    assert!(!display(&format!(
        "{ctor}assert!(matches!(e, DecodeError::A), \"{{}}\", 1);"
    )));
    assert!(!display(&format!("{ctor}write!(e, \"{{}}\", 1);")));
}

const CTOR: &str = "let e = DecodeError::InvalidByte(0, 1);\n";

#[test]
fn rebound_formatting_macros_are_not_credited() {
    let body = format!("{CTOR}format!(\"{{}}\", e);");
    let owner = ["fmt::Display for DecodeError"];
    let local = reasons_with(
        &owner,
        0,
        &[&body],
        &["macro_rules! format { ($($t:tt)*) => {}; }"],
    );
    assert!(local.is_empty(), "{local:?}");
    let imported = reasons_with(&owner, 0, &[&body], &["use mylog::format;\n"]);
    assert!(imported.is_empty(), "{imported:?}");
    let std_import = reasons_with(&owner, 0, &[&body], &["use std::format;\n"]);
    assert!(direct(&std_import, "t0"), "{std_import:?}");
    // Rebinding `println` leaves `format!` credited.
    let other = reasons_with(&owner, 0, &[&body], &["use mylog::println;\n"]);
    assert!(direct(&other, "t0"), "{other:?}");
    let qualified = format!("{CTOR}mylog::format!(\"{{}}\", e);");
    assert!(reasons(&owner, 0, &[&qualified]).is_empty());
    let std_qualified = format!("{CTOR}std::format!(\"{{}}\", e);");
    assert!(direct(&reasons(&owner, 0, &[&std_qualified]), "t0"));
}

#[test]
fn associated_consts_and_factories_are_not_typed_as_self() {
    let owner = ["fmt::Debug for DecodeError"];
    for body in [
        "format!(\"{:?}\", DecodeError::LABEL);".to_string(),
        "format!(\"{:?}\", DecodeError::make());".to_string(),
        "let x = DecodeError::make();\nformat!(\"{:?}\", x);".to_string(),
        "let x = DecodeError::LABEL;\nformat!(\"{:?}\", x);".to_string(),
        "let x = DecodeError::new().unwrap();\nformat!(\"{:?}\", x);".to_string(),
    ] {
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    let annotated = "let x: DecodeError = make();\nformat!(\"{:?}\", x);";
    assert!(direct(&reasons(&owner, 0, &[annotated]), "t0"));
    let unit_variant = "format!(\"{:?}\", DecodeError::Overflow);";
    assert!(direct(&reasons(&owner, 0, &[unit_variant]), "t0"));
}

/// An inherent `impl DecodeError` fn declared on line `line` of the extra
/// source `src/extra0.rs`, as the index records it.
fn inherent_fn(name: &str, line: usize, source: &str) -> FunctionSummary {
    let mut function = fmt_function("src/extra0.rs", "DecodeError");
    function.name = name.to_string();
    function.id = SymbolId(format!("src/extra0.rs::impl DecodeError::{name}"));
    function.start_line = line;
    function.end_line = line;
    function.item.container = crate::analysis::facts::FunctionContainer::Inherent {
        self_ty: "DecodeError".to_string(),
    };
    function.item.has_body = true;
    function.body = source
        .lines()
        .nth(line - 1)
        .and_then(|text| {
            text.find("fn ").map(|at| {
                text[at..]
                    .trim_end()
                    .strip_suffix('}')
                    .unwrap_or(&text[at..])
                    .trim_end()
            })
        })
        .unwrap_or_default()
        .into();
    function
}

/// Whether the tests relate, with one indexed inherent `make` per source
/// line that declares it (none when the source declares no `make`).
fn ctor_reasons(source: &str, body: &str, owner: &str) -> bool {
    let functions = source
        .lines()
        .enumerate()
        .filter(|(_, text)| text.contains("fn make("))
        .map(|(at, text)| {
            let mut function = inherent_fn("make", at + 1, source);
            function.item.has_self_param = text.contains("(self");
            function
        })
        .collect();
    direct(
        &reasons_full(&[owner], 0, &[body], &[source], functions),
        "t0",
    )
}

#[test]
fn a_path_call_to_a_self_returning_inherent_constructor_types_the_receiver() {
    let debug = "fmt::Debug for DecodeError";
    let source = "impl DecodeError { pub fn make(n: u8) -> Self { DecodeError::Overflow } }\n";
    for body in [
        "let e = DecodeError::make(3);\nformat!(\"{:?}\", e);",
        "let e = crate::DecodeError::make(3);\nformat!(\"{:?}\", e);",
        "format!(\"{:?}\", DecodeError::make(3));",
        "let mut e = DecodeError::make(3);\nassert_eq!(format!(\"{e:?}\"), \"x\");",
    ] {
        assert!(ctor_reasons(source, body, debug), "{body}");
    }
    let display = "fmt::Display for DecodeError";
    let to_string = "let e = DecodeError::make(3);\nassert_eq!(e.to_string(), \"x\");";
    assert!(ctor_reasons(source, to_string, display));
    // A return of the type name, with generics, is the same type.
    let named =
        "impl DecodeError { pub fn make(n: u8) -> DecodeError { DecodeError::Overflow } }\n";
    let body = "let e = DecodeError::make(3);\nformat!(\"{:?}\", e);";
    assert!(ctor_reasons(named, body, debug));
}

#[test]
fn constructor_receivers_fail_closed_unless_the_index_proves_the_return() {
    let debug = "fmt::Debug for DecodeError";
    let body = "let e = DecodeError::make(3);\nformat!(\"{:?}\", e);";
    let rows: [(&str, &str); 7] = [
        (
            "a Result wrapper",
            "impl DecodeError { pub fn make(n: u8) -> Result<Self, ()> { Ok(DecodeError::Overflow) } }\n",
        ),
        (
            "another type",
            "impl DecodeError { pub fn make(n: u8) -> Other { Other } }\n",
        ),
        (
            "no declared return",
            "impl DecodeError { pub fn make(n: u8) { } }\n",
        ),
        (
            "a method taking self",
            "impl DecodeError { pub fn make(self) -> Self { self } }\n",
        ),
        (
            "two declarations of the name",
            "impl DecodeError { pub fn make(n: u8) -> Self { DecodeError::Overflow } }\nimpl DecodeError { pub fn make(n: u8) -> Self { DecodeError::Overflow } }\n",
        ),
        (
            "an async constructor",
            "impl DecodeError { pub async fn make(n: u8) -> Self { DecodeError::Overflow } }\n",
        ),
        ("no indexed declaration", "impl DecodeError { }\n"),
    ];
    for (label, source) in rows {
        assert!(!ctor_reasons(source, body, debug), "{label}");
    }
    let source = "impl DecodeError { pub fn make(n: u8) -> Self { DecodeError::Overflow } }\n";
    for body in [
        "let e = DecodeError::make(3).unwrap();\nformat!(\"{:?}\", e);",
        "let e = other::DecodeError::make(3);\nformat!(\"{:?}\", e);",
        "let e = DecodeError::make(3);\nlet f = move || e;\nformat!(\"{:?}\", e);",
        "format!(\"{:?}\", DecodeError::make);",
        "format!(\"{:?}\", DecodeError::other(3));",
    ] {
        assert!(!ctor_reasons(source, body, debug), "{body}");
    }
}

#[test]
fn a_trait_only_constructor_does_not_type_the_receiver() {
    let source = "impl Make for DecodeError { fn make(n: u8) -> Self { DecodeError::Overflow } }\n";
    let mut make = inherent_fn("make", 1, source);
    make.item.container = crate::analysis::facts::FunctionContainer::TraitImpl {
        trait_path: "Make".to_string(),
        self_ty: "DecodeError".to_string(),
        impl_generics: None,
    };
    let body = "let e = DecodeError::make(3);\nformat!(\"{:?}\", e);";
    let related = reasons_full(
        &["fmt::Debug for DecodeError"],
        0,
        &[body],
        &[source],
        vec![make],
    );
    assert!(related.is_empty(), "{related:?}");
}

#[test]
fn inherent_to_string_wins_over_display() {
    let body = format!("{CTOR}assert_eq!(e.to_string(), \"x\");");
    let owner = ["fmt::Display for DecodeError"];
    assert!(
        direct(&reasons(&owner, 0, &[&body]), "t0"),
        "blanket ToString"
    );
    let mut inherent = fmt_function("src/error.rs", "DecodeError");
    inherent.name = "to_string".to_string();
    inherent.id = SymbolId("src/error.rs::impl DecodeError::to_string".to_string());
    let related = reasons_full(&owner, 0, &[&body], &[], vec![inherent]);
    assert!(related.is_empty(), "{related:?}");
}

#[test]
fn unrelated_fmt_call_does_not_hide_a_valid_dispatch() {
    let body = format!("{CTOR}let _ = fmt::Display::fmt(&other, f);\nformat!(\"{{}}\", e);");
    let related = reasons(
        &["fmt::Display for DecodeError", "fmt::Display for Other"],
        0,
        &[&body],
    );
    assert!(direct(&related, "t0"), "{related:?}");
}

#[test]
fn placeholders_must_account_for_every_argument() {
    let owner = ["fmt::Display for DecodeError"];
    for body in [
        // Turbofish and closure commas split one argument into several.
        format!("{CTOR}format!(\"{{:?}} {{:?}} {{}}\", g::<A, B>(), e, y);"),
        format!("{CTOR}format!(\"{{:?}} {{:?}} {{}}\", f(|a, b| a), e, y);"),
        // Unused positional, out-of-range index, unused named argument.
        format!("{CTOR}format!(\"{{}}\", e, 1);"),
        format!("{CTOR}format!(\"{{1}}\", e);"),
        format!("{CTOR}format!(\"{{}}\", e, unused = 1);"),
        format!("{CTOR}format!(\"{{}} {{}}\", e);"),
    ] {
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
}

#[test]
fn variant_named_like_the_type_is_not_the_type() {
    let owner = ["fmt::Debug for DecodeError"];
    for body in [
        "format!(\"{:?}\", Error::DecodeError(inner));".to_string(),
        "let e = Error::DecodeError(inner);\nformat!(\"{:?}\", e);".to_string(),
        // A module prefix may be another crate's module (#8999): only
        // bare, `crate`, `self` and `super` prefixes name the local type.
        "format!(\"{:?}\", m::DecodeError(inner));".to_string(),
        "let e = crate::m::DecodeError(inner);\nformat!(\"{:?}\", e);".to_string(),
    ] {
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    for body in [
        "format!(\"{:?}\", DecodeError(inner));",
        "format!(\"{:?}\", crate::DecodeError(inner));",
        "let e = super::DecodeError(inner);\nformat!(\"{:?}\", e);",
    ] {
        assert!(direct(&reasons(&owner, 0, &[body]), "t0"), "{body}");
    }
}

#[test]
fn rebinding_in_scope_of_the_macro_refuses() {
    let owner = ["fmt::Debug for DecodeError"];
    let typed = "let e = DecodeError::InvalidByte(0, 1);\n";
    let fmt = "format!(\"{:?}\", e)";
    for scoped in [
        format!("if let Some(e) = found {{\n{fmt};\n}}"),
        format!("for e in items {{\n{fmt};\n}}"),
        format!("while let Some(e) = next() {{\n{fmt};\n}}"),
        format!("let f = |e| {{ {fmt} }};"),
        format!("match found {{ Some(e) => {fmt}, None => String::new() }};"),
        format!("let e = other();\n{fmt};"),
        format!("match found {{ None => 0, Some(e) => {fmt} }};"),
        format!("let W {{ e, .. }} = w;\n{fmt};"),
        format!("consume(e);\n{fmt};"),
        format!("fn inner(e: u8) {{ {fmt}; }}"),
    ] {
        let body = format!("{typed}{scoped}");
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    // An unrelated binder name leaves `e` typed.
    let body = format!("{typed}if let Some(x) = found {{\n{fmt};\n}}");
    assert!(direct(&reasons(&owner, 0, &[&body]), "t0"), "{body}");
}

#[test]
fn crate_qualified_variant_named_like_the_type_is_not_the_type() {
    let owner = ["fmt::Debug for DecodeError"];
    let body = "format!(\"{:?}\", crate::Error::DecodeError(inner));";
    assert!(reasons(&owner, 0, &[body]).is_empty());
}

#[test]
fn binders_nested_inside_formatting_macro_arguments_refuse() {
    let owner = ["fmt::Debug for DecodeError"];
    let typed = "let e = DecodeError::InvalidByte(0, 1);\n";
    for nested in [
        "format!(\"{}\", match r { Ok(e) => format!(\"{:?}\", e), Err(_) => String::new() });",
        "format!(\"{}\", if let Some(e) = f { format!(\"{:?}\", e) } else { String::new() });",
        "format!(\"{}\", { let W { e, .. } = w; format!(\"{:?}\", e) });",
    ] {
        let body = format!("{typed}{nested}");
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    // A plain nested macro still credits.
    let body = format!("{typed}format!(\"{{}}\", format!(\"{{:?}}\", e));");
    assert!(direct(&reasons(&owner, 0, &[&body]), "t0"), "{body}");
}

#[test]
fn comma_splits_inside_generics_and_closures_never_link() {
    // Valid Rust uses every argument, so a comma inside `::<A, B>` or
    // `|a, b|` always leaves an unused positional piece and refuses.
    let owner = ["fmt::Display for DecodeError"];
    for body in [
        format!("{CTOR}format!(\"{{}} {{}}\", g::<A, B>(), e);"),
        format!("{CTOR}format!(\"{{1}} {{0}}\", e, g::<A, B>());"),
        format!("{CTOR}format!(\"{{}} {{}}\", f(|a, b| a + b), e);"),
        format!("{CTOR}format!(\"{{x}} {{}}\", e, x = g::<A, B>());"),
        format!("{CTOR}format!(\"{{x}} {{}}\", e, x = f(|a, b| a));"),
    ] {
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
}

#[test]
fn field_access_receiver_is_not_the_typed_binding() {
    let owner = ["fmt::Display for DecodeError"];
    for tail in [
        "assert_eq!(other.e.to_string(), \"x\");",
        "assert_eq!(make().e.to_string(), \"x\");",
        "assert_eq!(other.make(1).to_string(), \"x\");",
    ] {
        let body = format!("{CTOR}{tail}");
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    let body = format!("{CTOR}assert_eq!(e.to_string(), \"x\");");
    assert!(direct(&reasons(&owner, 0, &[&body]), "t0"));
}

#[test]
fn macro_paths_must_be_exactly_rooted_std_or_core() {
    let owner = ["fmt::Display for DecodeError"];
    for path in ["mystd::", "foo::std::", "notcore::", "my::core::"] {
        let body = format!("{CTOR}{path}format!(\"{{}}\", e);");
        assert!(reasons(&owner, 0, &[&body]).is_empty(), "{body}");
    }
    for path in ["std::", "core::", "::std::"] {
        let body = format!("{CTOR}{path}format!(\"{{}}\", e);");
        assert!(direct(&reasons(&owner, 0, &[&body]), "t0"), "{body}");
    }
}

#[test]
fn only_leaf_imports_rebind_a_macro_name() {
    let owner = ["fmt::Display for DecodeError"];
    let body = format!("{CTOR}format!(\"{{}}\", e);");
    let kept = reasons_with(
        &owner,
        0,
        &[&body],
        &["use chrono::format::strftime::StrftimeItems;\n"],
    );
    assert!(direct(&kept, "t0"), "{kept:?}");
    let braced = reasons_with(&owner, 0, &[&body], &["use mylog::{format, other};\n"]);
    assert!(braced.is_empty(), "{braced:?}");
    let renamed = reasons_with(&owner, 0, &[&body], &["use mylog::log as format;\n"]);
    assert!(renamed.is_empty(), "{renamed:?}");
}

#[test]
fn a_nested_item_in_a_dispatcher_body_refuses_it() {
    // #18342 review: `inner` is never called, so its formatting is not the
    // outer function's.
    assert!(super::body_may_rebind_names(
        "fn to_k(s: &str) -> String { fn inner(s: &str) -> String { AsK(s).to_string() } s.to_string() }"
    ));
    for item in ["impl", "trait", "mod", "struct", "use"] {
        let body = format!("fn to_k(s: &str) -> String {{ {item} X {{}} AsK(s).to_string() }}");
        assert!(super::body_may_rebind_names(&body), "{item}");
    }
    assert!(!super::body_may_rebind_names(
        "fn to_k(s: &str) -> String { AsK(s).to_string() }"
    ));
    // A `fn` in a comment or string is masked.
    assert!(!super::body_may_rebind_names(
        "fn to_k(s: &str) -> String { // fn inner\n AsK(s).to_string() }"
    ));
}
