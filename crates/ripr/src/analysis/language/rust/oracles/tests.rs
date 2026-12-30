#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
#[test]
fn a_tolerance_macro_gets_a_numeric_next_step_and_nothing_else_changes() {
    for name in [
        "assert_relative_eq",
        "approx::assert_abs_diff_eq",
        "::approx::assert_ulps_eq",
        "float_cmp::assert_approx_eq",
    ] {
        let step = super::macro_witness_next_step(name);
        assert!(step.contains("floating-point tolerance"), "{name}: {step}");
        assert!(step.contains("cannot establish"), "{name}: {step}");
        assert!(!step.contains("custom assertion macro"), "{name}: {step}");
        // An equality form needs a tighter tolerance than the change.
        assert!(step.contains("within the tolerance"), "{name}: {step}");
        assert!(step.contains("tighter than the smallest"), "{name}: {step}");
    }
    // An inequality form passes when the values differ by more than the
    // tolerance, so tightening it is the wrong advice (Devin, #12248).
    for name in [
        "assert_abs_diff_ne",
        "approx::assert_relative_ne",
        "::approx::assert_ulps_ne",
    ] {
        let step = super::macro_witness_next_step(name);
        assert!(
            step.contains("differ by more than the tolerance"),
            "{name}: {step}"
        );
        assert!(
            step.contains("changed value would fall inside"),
            "{name}: {step}"
        );
        assert!(
            !step.contains("tighter than the smallest"),
            "{name}: {step}"
        );
    }
    // Everything else keeps its previous wording, including look-alikes.
    let custom = "Inspect the custom assertion macro's definition and run the existing test; its spelling does not establish assertion semantics.";
    for name in [
        "assert_result",
        "check_eq",
        "my::assert_relative_eq_all",
        "assert_approx",
    ] {
        assert_eq!(super::macro_witness_next_step(name), custom, "{name}");
    }
    assert!(
        super::macro_witness_next_step("proptest::prop_assert_eq")
            .starts_with("Inspect the property assertion macro's definition")
    );
}

#[test]
fn only_a_plain_literal_expected_value_is_independent_of_the_owner() {
    for attribute in [
        "#[test_case(2 => 4)]",
        "#[test_case(2 => -4 ; \"neg\")]",
        "#[test_case(2 => \"a;b\")]",
        "#[test_case::test_case(2 => true)]",
    ] {
        assert!(super::expected_value_is_a_literal(attribute), "{attribute}");
    }
    for attribute in [
        "#[test_case(2 => with |v: u32| assert_eq!(read(), v))]",
        "#[test_case(2 => matches Ok(_))]",
        "#[test_case(2 => panics \"boom\")]",
        "#[test_case(2 => expected_total())]",
        "#[test_case(2, 4)]",
    ] {
        assert!(
            !super::expected_value_is_a_literal(attribute),
            "{attribute}"
        );
    }
}

#[test]
fn only_the_arrow_forms_of_test_case_generate_an_assertion() {
    for attribute in [
        "#[test_case(2 => 4)]",
        "#[test_case::test_case(2 => 4)]",
        "#[test_case(\"\" => matches Err(_) ; \"empty\")]",
        "#[test_case(150 => with |v: u32| assert!(v <= 100))]",
    ] {
        assert!(generates_assertion(attribute), "{attribute}");
    }
    for attribute in [
        "#[test_case(2, 4)]",
        "#[test_case(\"=>\", 4)]",
        "#[test]",
        "#[other(2 => 4)]",
    ] {
        assert!(!generates_assertion(attribute), "{attribute}");
    }
}

#[test]
fn property_scope_uses_only_valid_retained_package_authority() {
    use crate::analysis::facts::{UnresolvedPropertyMacroFact, WorkspaceFileAuthority};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    let owner = Path::new("crates/owner/src/lib.rs");
    let witness_file = Path::new("custom/nested/src/property.rs");
    let absolute_owner = Path::new("/captured").join(owner);
    let selected_owner = Path::new("selected/root").join(owner);
    let witness = UnresolvedPropertyMacroFact {
        name: "proptest".into(),
        line: 1,
        mentioned_identifiers: vec!["gate".into()],
        binding_only_identifiers: Vec::new(),
    };
    for (package, valid, limited) in [
        ("owner-manifest", true, true),
        ("other-manifest", true, false),
        ("other-manifest", false, true),
    ] {
        let authorities = BTreeMap::from([
            (
                owner.to_path_buf(),
                WorkspaceFileAuthority {
                    source_digest: String::new(),
                    package_identity: "owner-manifest".into(),
                    valid: true,
                },
            ),
            (
                selected_owner.clone(),
                WorkspaceFileAuthority {
                    source_digest: String::new(),
                    package_identity: "decoy".into(),
                    valid: true,
                },
            ),
            (
                witness_file.to_path_buf(),
                WorkspaceFileAuthority {
                    source_digest: String::new(),
                    package_identity: package.into(),
                    valid,
                },
            ),
        ]);
        let mentions = super::PropertyMacroMentionIndex {
            captured_root: Some(Path::new("/captured")),
            selected_root: Path::new("selected/root"),
            by_identifier: BTreeMap::from([(
                "gate",
                vec![super::PropertyMacroLocation {
                    file: witness_file,
                    witness: &witness,
                    metadata_failure: None,
                }],
            )]),
            package_authority: Some(&authorities),
        };
        for owner_path in [&absolute_owner, &selected_owner] {
            let mut finding = no_static_path_finding();
            assert_eq!(
                super::apply_unresolved_property_macro_limit(
                    &mut finding,
                    "gate",
                    owner_path,
                    &mentions
                ),
                limited
            );
        }
    }
    let absent = BTreeMap::<PathBuf, WorkspaceFileAuthority>::new();
    for package_authority in [None, Some(&absent)] {
        let mentions = super::PropertyMacroMentionIndex {
            captured_root: Some(Path::new("/captured")),
            selected_root: Path::new("selected/root"),
            by_identifier: BTreeMap::from([(
                "gate",
                vec![super::PropertyMacroLocation {
                    file: witness_file,
                    witness: &witness,
                    metadata_failure: None,
                }],
            )]),
            package_authority,
        };
        assert!(super::apply_unresolved_property_macro_limit(
            &mut no_static_path_finding(),
            "gate",
            &absolute_owner,
            &mentions
        ));
    }
}

use super::{
    apply_cross_language_limit, apply_rust_macro_wrapped_assertion_limit,
    apply_wrapper_error_binding_limit, assertion_macro_import_aliases, attr_is_ffi_binding,
    cross_language_limit_kind, generates_assertion, is_known_rust_assertion_macro,
    is_unresolved_assertion_like_macro, owner_has_ffi_attr, unresolved_assertion_macro_invocations,
    unresolved_assertion_macro_invocations_among,
};
use crate::analysis::facts::{
    CallFact, FunctionSourceRole, FunctionSummary, LiteralFact, RustIndex, TestSummary,
};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, StaticLimitKind, SymbolId,
};
use std::path::PathBuf;

fn ffi_function(file: &str, name: &str, attrs: Vec<&str>) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("{file}::{name}")),
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 5,
        body: format!("pub fn {name}(x: i32) -> i32 {{ x }}").into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: attrs.into_iter().map(|s| s.to_string()).collect(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    }
}

fn probe_for_owner(file: &str, name: &str, family: ProbeFamily) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:{file}::{name}")),
        location: SourceLocation::new(file, 2, 1),
        owner: Some(SymbolId(format!("{file}::{name}"))),
        family,
        delta: DeltaKind::Control,
        before: None,
        after: Some("x > 0".to_string()),
        expression: "x > 0".to_string(),
        expected_sinks: vec![],
        required_oracles: vec![],
    }
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "stage")
}

fn reachable_unrevealed_finding_with_related_test(
    test_name: &str,
    test_file: &str,
    test_line: usize,
) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib.rs:predicate:test".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.rs:predicate:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::inner".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if a >= b {".to_string()),
            expression: "if a >= b {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::ReachableUnrevealed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(StageState::No),
                discriminate: stage(StageState::No),
            },
        },
        confidence: 0.48,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: test_name.to_string(),
            file: PathBuf::from(test_file),
            line: test_line,
            oracle: None,
            oracle_kind: OracleKind::Unknown,
            oracle_strength: OracleStrength::None,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
    }
}

fn test_summary(name: &str, file: &str, start_line: usize, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line,
        end_line: start_line + body.lines().count(),
        body: body.into(),
        calls: vec![CallFact {
            line: start_line,
            name: "inner".to_string(),
            text: "inner(10, 3)".to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: vec![
            LiteralFact {
                line: start_line,
                value: "10".to_string(),
            },
            LiteralFact {
                line: start_line + 1,
                value: "7".to_string(),
            },
        ]
        .into(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn assertion_import_aliases_read_plain_and_braced_renames_only() {
    let source = "use claims::assert_ok_eq as ok_eq;\nuse claims::{assert_err, assert_some as some, helper as h};\nuse other::check as ck;\n// use claims::assert_none as commented;\nconst S: &str = \"use claims::assert_ok as quoted;\";\nfn note() { let user = 1; }\n";
    assert_eq!(
        assertion_macro_import_aliases(source),
        vec!["ok_eq".to_string(), "some".to_string()]
    );
    assert!(assertion_macro_import_aliases("use claims::assert_ok_eq;").is_empty());
    assert!(assertion_macro_import_aliases("use claims::assert_ok_eq as _;").is_empty());
}

#[test]
fn an_alias_is_named_only_when_the_import_binds_it() {
    let body = "ok_eq!(owner(1), 2);\nother!(owner(1), 2);\n";
    let aliases = vec!["ok_eq".to_string()];
    let named: Vec<String> =
        unresolved_assertion_macro_invocations_among(body, 10, None, &[], &aliases)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
    assert_eq!(named, vec!["ok_eq".to_string()]);
    assert!(unresolved_assertion_macro_invocations(body, 10, None).is_empty());
}

#[test]
fn known_assertion_macros_are_not_unresolved_even_when_path_qualified() {
    for name in [
        "assert",
        "assert_eq",
        "assert_ne",
        "assert_matches",
        "matches",
        "pretty_assertions::assert_eq",
        "insta::assert_snapshot",
        "insta::assert_debug_snapshot",
        "crate::snapshot_assert",
    ] {
        assert!(
            is_known_rust_assertion_macro(name),
            "{name} must remain a known oracle macro"
        );
        assert!(
            !is_unresolved_assertion_like_macro(name),
            "{name} must not be named as an unresolved assertion-like macro"
        );
    }
    // Documented over-credit: any compact name containing "snapshot" is
    // treated as known, so a custom `assert_*snapshot*` macro is not
    // named as unresolved. Pin that rather than silently tightening the
    // matcher in this extraction slice.
    assert!(is_known_rust_assertion_macro("assert_custom_snapshot"));
    assert!(!is_unresolved_assertion_like_macro(
        "assert_custom_snapshot"
    ));
}

#[test]
fn custom_assert_star_macros_are_unresolved_and_std_assert_is_not() {
    assert!(is_unresolved_assertion_like_macro("assert_result"));
    assert!(is_unresolved_assertion_like_macro("assert_ok"));
    assert!(is_unresolved_assertion_like_macro("crate::assert_ok"));
    assert!(!is_unresolved_assertion_like_macro("assert_eq"));
    assert!(!is_unresolved_assertion_like_macro("ensure"));
    assert!(!is_unresolved_assertion_like_macro("println"));
}

#[test]
fn unresolved_assertion_scan_skips_not_equal_and_non_invocation_bangs() {
    let invocations = unresolved_assertion_macro_invocations(
        "let ok = flag != false;\nlet _ = assert_ok!(value);\nmacro_rules! assert_ok { () => {}; }\n",
        4,
        None,
    );
    assert_eq!(invocations, vec![("assert_ok".to_string(), 5)]);
}

#[test]
fn owner_scoped_assertion_scan_requires_an_owner_call_in_the_arguments() {
    let body = "{\n    assert_flag!(bulk(100), true);\n    assert_flag!(bulky(1), true);\n    assert_delta!(\n        0.5,\n        score(\"bulk(\")\n    );\n    assert_flag!(bulk, true); // bulk(1)\n    assert_close!(\n        0.0,\n        other.bulk (2)\n    );\n}\n";
    // Only the first invocation calls the owner bare; a string, a
    // comment, a longer identifier, a bare path and a method call on
    // another value do not.
    assert_eq!(
        unresolved_assertion_macro_invocations(body, 10, Some("bulk")),
        vec![("assert_flag".to_string(), 11)]
    );
    // Without an owner every assertion-like invocation is listed.
    assert_eq!(
        unresolved_assertion_macro_invocations(body, 10, None).len(),
        5
    );
    // A same-named item on another path, and arguments that an unmasked
    // char literal lets run past the statement, do not count.
    let tricky = "{\n    assert_custom!(Bar::bulk(2).is_ok());\n    assert_custom!(c == '('); let _ = bulk(1);\n    assert_twice!(c == '(' || c == '(');\n    let _ = bulk(1);\n    let close = (')', ')');\n    assert_quoted!(stringify!(bulk(1)), \"bulk(1)\");\n    assert_multi!(\n        0.5,\n        bulk (3)\n    );\n}\n";
    assert_eq!(
        unresolved_assertion_macro_invocations(tricky, 1, Some("bulk")),
        vec![("assert_multi".to_string(), 8)]
    );
    // Empty and whitespace-only argument spans name no call.
    assert!(!super::macro_arguments_call("assert_empty!();", 13, "bulk"));
    assert!(!super::macro_arguments_call(
        "assert_space!(   );",
        13,
        "bulk"
    ));
    assert!(!super::macro_arguments_call("assert_open!(", 12, "bulk"));
    assert!(super::macro_arguments_call(
        "assert_flag!(bulk(1));",
        12,
        "bulk"
    ));
    // Non-ASCII identifier characters qualify a name or a nested macro.
    assert!(!super::macro_arguments_call(
        "assert_flag!(quoté!(bulk(1)));",
        12,
        "bulk"
    ));
    assert!(!super::macro_arguments_call(
        "assert_flag!(ébulk(1));",
        12,
        "bulk"
    ));
    for arguments in [
        "bulk(1), snapshot![[text]]",
        "snapshot![[text]], bulk(1)",
        "bulk(1), outer!(inner!({[text]}))",
        "bulk(1), quoté![[text]]",
    ] {
        assert!(super::macro_arguments_call(
            &format!("assert_flag!({arguments});"),
            12,
            "bulk"
        ));
    }
    for arguments in [
        "discard!(bulk(1)), snapshot![[text]]",
        "outer!(inner!(bulk(1))), text",
        "bulk!(1)(2), snapshot![[text]]",
        "other::bulk(1), snapshot![[text]]",
        "other.bulk(1), snapshot![[text]]",
        "bulk(1), snapshot!([text})",
    ] {
        assert!(!super::macro_arguments_call(
            &format!("assert_flag!({arguments});"),
            12,
            "bulk"
        ));
    }
}

#[test]
fn macro_wrapped_assertion_limit_names_reachable_unobserved_assertion_macro() {
    let mut finding = reachable_unrevealed_finding_with_related_test(
        "test_inner_with_custom_assertion_macro",
        "tests/it.rs",
        4,
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_summary(
            "test_inner_with_custom_assertion_macro",
            "tests/it.rs",
            4,
            "let result = inner(10, 3);\nassert_result!(result, 7);",
        )],
        ..Default::default()
    });

    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);

    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );
    assert!(
        finding.evidence.iter().any(|line| {
            line.contains("assertion-like macro `assert_result!` at tests/it.rs:5")
        })
    );
    assert!(finding.evidence.iter().any(|line| {
        line == "limitation_last_established_edge: test `test_inner_with_custom_assertion_macro` (tests/it.rs:4) -> assertion macro `assert_result!` at tests/it.rs:5"
    }));
    assert!(finding.evidence.iter().any(|line| {
        line == "limitation_first_unresolved_edge: assertion macro `assert_result!` semantics toward the changed owner"
    }));
    assert!(
        finding.evidence.iter().any(|line| {
            line == "limitation_analyzer_route: analysis/rust-macro-assertion-oracle"
        })
    );
    assert!(finding.evidence.iter().any(|line| {
        line == "limitation_non_claim: named limitation only; ripr cannot confirm or deny that the macro assertion discriminates the change"
    }));
}

/// #7089: a `weakly_exposed` finding whose direct test calls `inner`
/// inside `assert_result!` and whose only oracle sits in a test that
/// shares the file.
fn weakly_exposed_beside_a_proximity_oracle() -> (Finding, RustIndex) {
    use crate::domain::RelationReason;
    let mut finding =
        reachable_unrevealed_finding_with_related_test("direct_inner", "src/lib.rs", 20);
    finding.class = ExposureClass::WeaklyExposed;
    finding.related_tests[0].relation_reason = Some(RelationReason::DirectOwnerCall);
    let mut proximity = finding.related_tests[0].clone();
    proximity.name = "other_is_positive".to_string();
    proximity.line = 30;
    proximity.relation_reason = Some(RelationReason::SameTestFile);
    proximity.oracle = Some("assert!(other(1) > 0);".to_string());
    proximity.oracle_strength = OracleStrength::Weak;
    finding.related_tests.push(proximity);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_summary(
            "direct_inner",
            "src/lib.rs",
            20,
            "assert_result!(inner(10, 3), 7);",
        )],
        ..Default::default()
    });
    (finding, index)
}

// #9122: a credited same-file macro keeps the named limit instead of a gap.
#[test]
fn credited_local_macro_oracle_keeps_the_macro_limit_but_a_graded_one_does_not() {
    let build = |oracle: &str, kind: OracleKind, strength: OracleStrength| {
        let mut finding = reachable_unrevealed_finding_with_related_test(
            "test_inner_with_custom_assertion_macro",
            "tests/it.rs",
            4,
        );
        finding.class = ExposureClass::WeaklyExposed;
        for related in &mut finding.related_tests {
            related.relation_reason = Some(crate::domain::RelationReason::DirectOwnerCall);
            related.oracle = Some(oracle.to_string());
            related.oracle_kind = kind.clone();
            related.oracle_strength = strength.clone();
        }
        finding
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_summary(
            "test_inner_with_custom_assertion_macro",
            "tests/it.rs",
            4,
            "let result = inner(10, 3);\nassert_result!(result, 7);",
        )],
        ..Default::default()
    });

    let mut credited = build(
        "assert_result!(result, 7)",
        OracleKind::Unknown,
        OracleStrength::Unknown,
    );
    apply_rust_macro_wrapped_assertion_limit(&mut credited, &index, None);
    assert_eq!(
        credited.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );

    let mut graded = build(
        "assert!(inner(10, 3) > 0);",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    apply_rust_macro_wrapped_assertion_limit(&mut graded, &index, None);
    assert_eq!(graded.static_limit_kind, None);
}

// A generated comparison on the direct test keeps its named limit when a
// proximity-only oracle turned the finding `weakly_exposed`.
#[test]
fn a_generated_comparison_keeps_its_limit_beside_a_proximity_oracle() {
    let with_attribute = |attribute: &str| {
        let (finding, _) = weakly_exposed_beside_a_proximity_oracle();
        let mut test = test_summary("direct_inner", "src/lib.rs", 20, "weight(x)");
        test.attrs = vec![attribute.to_string()].into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            tests: vec![test],
            ..Default::default()
        });
        (finding, index)
    };
    let arrow = || with_attribute("#[test_case(4 => 12)]");
    let (mut finding, index) = arrow();
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );

    // The plain-argument form generates no comparison.
    let (mut finding, index) = with_attribute("#[test_case(4, 12)]");
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(finding.static_limit_kind, None);

    // The direct-oracle, truncated-window and no-proximity-oracle safeguards still hold.
    let (mut finding, index) = arrow();
    finding.related_tests[0].oracle = Some("assert!(x > 0);".to_string());
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(finding.static_limit_kind, None);
    let (mut finding, index) = arrow();
    finding.related_tests_matched_total = Some(finding.related_tests.len() + 1);
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(finding.static_limit_kind, None);
    let (mut finding, index) = arrow();
    finding.related_tests[1].oracle = None;
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(finding.static_limit_kind, None);
}

#[test]
fn weakly_exposed_limit_needs_a_complete_direct_window_and_a_proximity_oracle() {
    use crate::domain::RelationReason;
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );

    // Without the owner name the weakly_exposed path does not run.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);
    assert_eq!(finding.static_limit_kind, None);

    // A truncated window may hide a direct test's own oracle.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    finding.related_tests_matched_total = Some(finding.related_tests.len() + 1);
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(finding.static_limit_kind, None);

    // No proximity oracle: the weakness is not explained by proximity.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    finding.related_tests[1].oracle = None;
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(finding.static_limit_kind, None);

    // A test with no relation reason that holds an oracle may be direct.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    let mut unknown = finding.related_tests[1].clone();
    unknown.name = "unknown_relation".to_string();
    unknown.relation_reason = None;
    finding.related_tests.push(unknown);
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(finding.static_limit_kind, None);

    // A direct test whose assertion ripr refused still had one judged.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    finding.related_tests[0].miss = Some(crate::domain::RelatedTestMiss::AssertionNotCredited);
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(finding.static_limit_kind, None);

    // A name-only relation is not a direct test.
    let (mut finding, index) = weakly_exposed_beside_a_proximity_oracle();
    finding.related_tests[0].relation_reason = Some(RelationReason::OwnerNamedTest);
    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, Some("inner"));
    assert_eq!(finding.static_limit_kind, None);
}

#[test]
fn macro_wrapped_assertion_limit_ignores_known_assertion_macros() {
    let mut finding = reachable_unrevealed_finding_with_related_test(
        "test_inner_with_known_assertion_macro",
        "tests/it.rs",
        4,
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_summary(
            "test_inner_with_known_assertion_macro",
            "tests/it.rs",
            4,
            "let result = inner(10, 3);\nassert_eq!(result, 7);",
        )],
        ..Default::default()
    });

    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);

    assert_eq!(finding.static_limit_kind, None);
    assert!(finding.evidence.is_empty());
}

#[test]
fn macro_wrapped_assertion_limit_ignores_comments_and_string_literals() {
    let mut finding = reachable_unrevealed_finding_with_related_test(
        "test_inner_with_commented_assertion_macro",
        "tests/it.rs",
        4,
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_summary(
            "test_inner_with_commented_assertion_macro",
            "tests/it.rs",
            4,
            r##"let result = inner(10, 3);
// assert_result!(result, 7);
/* assert_block_result!(result, 7); */
let note = "assert_string_result!(result, 7)";
let raw = r#"assert_raw_result!(result, 7)"#;
let _ = (result, note, raw);"##,
        )],
        ..Default::default()
    });

    apply_rust_macro_wrapped_assertion_limit(&mut finding, &index, None);

    assert_eq!(finding.static_limit_kind, None);
    assert!(finding.evidence.is_empty());
}

/// #20280: a `map_err` that builds an enum variant gets the same limitation
/// without the boxed-conversion wording, in the evidence and the next step.
#[test]
fn wrapper_error_binding_limit_words_follow_the_conversion() {
    for (expression, boxed) in [
        ("try_parse(raw).map_err(Into::into)", true),
        ("try_parse(raw).map_err(|error| error.into())", true),
        ("try_parse(raw).map_err(Box::new)", true),
        ("try_parse(raw).map_err(From::from)", true),
        ("try_parse(raw).map_err(ParseError::from)", false),
        (
            "raw.parse::<u32>().map_err(|_| AmountError::NotANumber)",
            false,
        ),
        ("read(path).map_err(AmountError::Io)", false),
    ] {
        let mut finding = reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
        finding.probe.family = ProbeFamily::ErrorPath;
        finding.probe.expression = expression.to_string();
        let probe = finding.probe.clone();
        apply_wrapper_error_binding_limit(&mut finding, &probe, true);
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::WrapperErrorBindingUnresolved),
            "{expression}"
        );
        let words = format!(
            "{} {}",
            finding.evidence.join(" "),
            finding.recommended_next_step.as_deref().unwrap_or_default()
        );
        for boxed_word in ["boxed", "Box<dyn Error>", "`Into`", "downcast"] {
            assert_eq!(
                words.contains(boxed_word),
                boxed,
                "{expression}: {boxed_word}"
            );
        }
        assert!(
            words.contains("wrapper_error_binding_unresolved"),
            "{expression}"
        );
    }
}

#[test]
fn wrapper_error_binding_limit_names_map_err_error_and_return_families_only() {
    let mut finding = reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
    let probe = finding.probe.clone();
    apply_wrapper_error_binding_limit(&mut finding, &probe, false);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::WrapperErrorBindingUnresolved)
    );

    let mut returned = reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
    returned.class = ExposureClass::WeaklyExposed;
    returned.probe.family = ProbeFamily::ReturnValue;
    returned.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
    let probe = returned.probe.clone();
    apply_wrapper_error_binding_limit(&mut returned, &probe, false);
    assert_eq!(
        returned.static_limit_kind,
        Some(StaticLimitKind::WrapperErrorBindingUnresolved)
    );

    let mut predicate = reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
    predicate.class = ExposureClass::WeaklyExposed;
    predicate.probe.family = ProbeFamily::Predicate;
    predicate.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
    let probe = predicate.probe.clone();
    apply_wrapper_error_binding_limit(&mut predicate, &probe, false);
    assert_eq!(predicate.static_limit_kind, None);

    let mut already_named =
        reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
    already_named.class = ExposureClass::WeaklyExposed;
    already_named.probe.family = ProbeFamily::ErrorPath;
    already_named.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
    already_named.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    let probe = already_named.probe.clone();
    apply_wrapper_error_binding_limit(&mut already_named, &probe, false);
    assert_eq!(
        already_named.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );

    // #14968: a `reachable_unrevealed` seam keeps the limit and its typed
    // next step only when every related test asserts dropped literals.
    for literal_only in [true, false] {
        let mut unrevealed =
            reachable_unrevealed_finding_with_related_test("wraps", "tests/it.rs", 4);
        unrevealed.probe.family = ProbeFamily::ErrorPath;
        unrevealed.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
        unrevealed.recommended_next_step = Some("Add a meaningful assertion".to_string());
        let probe = unrevealed.probe.clone();
        apply_wrapper_error_binding_limit(&mut unrevealed, &probe, literal_only);
        assert_eq!(unrevealed.class, ExposureClass::ReachableUnrevealed);
        if literal_only {
            assert_eq!(
                unrevealed.static_limit_kind,
                Some(StaticLimitKind::WrapperErrorBindingUnresolved)
            );
            assert_eq!(
                unrevealed.recommended_next_step.as_deref(),
                Some(crate::analysis::classify::WRAPPER_ERROR_BINDING_NEXT_STEP)
            );
        } else {
            assert_eq!(unrevealed.static_limit_kind, None);
            assert_eq!(
                unrevealed.recommended_next_step.as_deref(),
                Some("Add a meaningful assertion")
            );
        }
    }
}

#[test]
fn owner_with_no_mangle_attr_is_ffi() {
    let owner = ffi_function("src/lib.rs", "ffi_fn", vec!["#[no_mangle]"]);
    assert!(owner_has_ffi_attr(&owner));
}

#[test]
fn owner_with_wasm_bindgen_attr_is_ffi() {
    let owner = ffi_function("src/lib.rs", "wasm_fn", vec!["#[wasm_bindgen]"]);
    assert!(owner_has_ffi_attr(&owner));
}

#[test]
fn remaining_ffi_markers_are_recognized_and_plain_attrs_are_not() {
    for marker in [
        "#[export_name = \"x\"]",
        "#[napi]",
        "#[pyo3]",
        "#[uniffi]",
        "#[cxx::bridge]",
    ] {
        let owner = ffi_function("src/lib.rs", "exported", vec![marker]);
        assert!(owner_has_ffi_attr(&owner), "{marker} should be FFI");
    }
    let owner = ffi_function("src/lib.rs", "plain_fn", vec!["#[test]"]);
    assert!(!owner_has_ffi_attr(&owner));
    let empty = ffi_function("src/lib.rs", "pure_fn", vec![]);
    assert!(!owner_has_ffi_attr(&empty));
}

#[test]
fn cross_language_guard_fires_for_weakly_exposed_with_ffi_attr() {
    let owner = ffi_function("src/lib.rs", "exported_fn", vec!["#[no_mangle]"]);
    let probe = probe_for_owner("src/lib.rs", "exported_fn", ProbeFamily::Predicate);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let result = cross_language_limit_kind(&probe, &index, &ExposureClass::WeaklyExposed);
    assert_eq!(
        result,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
}

#[test]
fn cross_language_guard_fires_for_reachable_unrevealed_with_wasm_bindgen() {
    let owner = ffi_function("src/lib.rs", "wasm_fn", vec!["#[wasm_bindgen]"]);
    let probe = probe_for_owner("src/lib.rs", "wasm_fn", ProbeFamily::ReturnValue);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let result = cross_language_limit_kind(&probe, &index, &ExposureClass::ReachableUnrevealed);
    assert_eq!(
        result,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
}

#[test]
fn cross_language_guard_fires_for_infection_unknown_with_ffi_attr() {
    let owner = ffi_function("src/lib.rs", "exported_fn", vec!["#[no_mangle]"]);
    let probe = probe_for_owner("src/lib.rs", "exported_fn", ProbeFamily::Predicate);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let result = cross_language_limit_kind(&probe, &index, &ExposureClass::InfectionUnknown);
    assert_eq!(
        result,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
}

#[test]
fn cross_language_guard_does_not_fire_for_pure_rust_owner_weakly_exposed() {
    let owner = ffi_function("src/lib.rs", "pure_fn", vec![]);
    let probe = probe_for_owner("src/lib.rs", "pure_fn", ProbeFamily::Predicate);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let result = cross_language_limit_kind(&probe, &index, &ExposureClass::WeaklyExposed);
    assert_eq!(result, None);
}

#[test]
fn cross_language_guard_skips_exposed_and_names_no_static_path_with_ffi() {
    let owner = ffi_function("src/lib.rs", "exported_fn", vec!["#[no_mangle]"]);
    let probe = probe_for_owner("src/lib.rs", "exported_fn", ProbeFamily::ReturnValue);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    assert_eq!(
        cross_language_limit_kind(&probe, &index, &ExposureClass::Exposed),
        None
    );
    // RIPR-SPEC-0062: a binding owner tested only from the other language
    // has no Rust test path by construction, so no_static_path names the
    // cross-language limitation instead of flattening to a bare gap.
    assert_eq!(
        cross_language_limit_kind(&probe, &index, &ExposureClass::NoStaticPath),
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
}

#[test]
fn cross_language_guard_does_not_fire_without_an_owner_id() {
    let owner = ffi_function("src/lib.rs", "exported_fn", vec!["#[no_mangle]"]);
    let mut probe = probe_for_owner("src/lib.rs", "exported_fn", ProbeFamily::Predicate);
    probe.owner = None;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    assert_eq!(
        cross_language_limit_kind(&probe, &index, &ExposureClass::WeaklyExposed),
        None
    );
}

fn no_static_path_finding() -> Finding {
    let mut finding = reachable_unrevealed_finding_with_related_test("t", "tests/it.rs", 1);
    finding.class = ExposureClass::NoStaticPath;
    finding.related_tests.clear();
    finding.probe = probe_for_owner("src/lib.rs", "inner", ProbeFamily::Predicate);
    finding
}

#[test]
fn ffi_attr_matches_the_parsed_path_not_the_attribute_text() {
    for attr in [
        "#[unsafe(no_mangle)]",
        "#[export_name = \"fee\"]",
        "#[wasm_bindgen::prelude::wasm_bindgen(js_name = fee)]",
        "#[pyo3::pyfunction]",
        "#[cfg_attr(feature = \"python\", pyfunction)]",
        "#[cfg_attr(feature = \"python\", pyo3::pymethods)]",
        "#[uniffi::export]",
    ] {
        assert!(attr_is_ffi_binding(attr), "{attr} must mark an FFI owner");
    }
    for attr in [
        "#[doc = \"pyfunction helper\"]",
        "/// exported with no_mangle",
        "#[my_pyfunction_like]",
        "#[cfg_attr(feature = \"pyfunction\", derive(Debug))]",
        "#[cfg(feature = \"napi\")]",
        "#[allow(clippy::pyfunction)]",
        "#[unsafe(link_section = \".napi\")]",
    ] {
        assert!(
            !attr_is_ffi_binding(attr),
            "{attr} must not mark an FFI owner"
        );
    }
}

#[test]
fn pyo3_binding_attrs_are_ffi_on_the_function_or_its_impl() {
    // PyO3's attributes do not contain the string `pyo3`.
    for attr in ["#[pyfunction]", "#[pyclass]", "#[pymodule]"] {
        let owner = ffi_function("src/lib.rs", "fee", vec![attr]);
        assert!(owner_has_ffi_attr(&owner), "{attr} must mark an FFI owner");
    }
    let mut method = ffi_function("src/lib.rs", "charge", vec![]);
    assert!(!owner_has_ffi_attr(&method));
    method.impl_attrs = vec!["#[pymethods]".to_string()];
    assert!(
        owner_has_ffi_attr(&method),
        "a method is exposed through its impl block's binding attribute"
    );
    let mut plain_method = ffi_function("src/lib.rs", "charge", vec![]);
    plain_method.impl_attrs = vec!["#[derive(Debug)]".to_string()];
    assert!(!owner_has_ffi_attr(&plain_method));
}

#[test]
fn cross_language_limit_replaces_the_co_located_test_step_on_no_static_path() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![ffi_function("src/lib.rs", "inner", vec!["#[pyfunction]"])],
        ..Default::default()
    });
    let mut finding = no_static_path_finding();
    finding.recommended_next_step = Some("add a co-located test".to_string());
    let probe = finding.probe.clone();
    apply_cross_language_limit(&mut finding, &probe, &index);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved.describe())
    );

    // A gap class that already has reach keeps its own next step.
    let mut weak = no_static_path_finding();
    weak.class = ExposureClass::WeaklyExposed;
    weak.recommended_next_step = Some("strengthen the assertion".to_string());
    apply_cross_language_limit(&mut weak, &probe, &index);
    assert_eq!(
        weak.static_limit_kind,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
    );
    assert_eq!(
        weak.recommended_next_step.as_deref(),
        Some("strengthen the assertion")
    );

    // A no_static_path finding that already names a Rust reach
    // limitation keeps it and its next step.
    let mut witnessed = no_static_path_finding();
    witnessed.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    witnessed.recommended_next_step = Some("open the witnessing test".to_string());
    apply_cross_language_limit(&mut witnessed, &probe, &index);
    assert_eq!(
        witnessed.static_limit_kind,
        Some(StaticLimitKind::RustTransitiveReachUnresolved)
    );
    assert_eq!(
        witnessed.recommended_next_step.as_deref(),
        Some("open the witnessing test")
    );

    // A pure-Rust owner is untouched.
    let pure = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![ffi_function("src/lib.rs", "inner", vec![])],
        ..Default::default()
    });
    let mut plain = no_static_path_finding();
    plain.recommended_next_step = Some("add a co-located test".to_string());
    apply_cross_language_limit(&mut plain, &probe, &pure);
    assert_eq!(plain.static_limit_kind, None);
    assert_eq!(
        plain.recommended_next_step.as_deref(),
        Some("add a co-located test")
    );
}
