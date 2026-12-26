#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::{
    apply_rust_value_propagation_limit, attach_changed_binding_predicate_evidence,
    attach_changed_binding_return_evidence, changed_let_binding, find_value_propagation_predicate,
    mask_rust_comments_and_strings,
};
use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, RustIndex};
use crate::analysis::probes::{
    BindingValueResolution, ChangedBindingPredicateUse, PredicateOperandSide,
};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, StaticLimitKind, StopReason, SymbolId,
};
use std::path::PathBuf;

#[test]
fn changed_let_binding_accepts_simple_mut_and_trailing_semicolon() {
    assert_eq!(
        changed_let_binding("    let end = input.rfind(delim).map_or(0, |idx| idx);"),
        Some(("end", "input.rfind(delim).map_or(0, |idx| idx)"))
    );
    assert_eq!(
        changed_let_binding("let mut start = delim.len_utf8();"),
        Some(("start", "delim.len_utf8()"))
    );
}

#[test]
fn changed_let_binding_rejects_patterns_types_and_non_let_forms() {
    assert_eq!(changed_let_binding("let Foo { end } = value;"), None);
    assert_eq!(changed_let_binding("let end: usize = 1;"), None);
    assert_eq!(changed_let_binding("let (end, start) = pair;"), None);
    assert_eq!(changed_let_binding("end = input.len();"), None);
    assert_eq!(changed_let_binding("let  = missing;"), None);
    assert_eq!(changed_let_binding(""), None);
}

#[test]
fn mask_erases_comments_and_strings_but_keeps_newlines_and_code() {
    let source = "call(x); // assert_result!(x, 1)\n/* assert_block!(x) */ keep();\n";
    let masked = mask_rust_comments_and_strings(source);
    assert!(masked.contains("call(x);"));
    assert!(masked.contains("keep();"));
    assert!(!masked.contains("assert_result"));
    assert!(!masked.contains("assert_block"));
    assert_eq!(masked.matches('\n').count(), source.matches('\n').count());
    assert_eq!(masked.len(), source.len());
}

#[test]
fn mask_reads_a_quote_char_literal_as_a_char_not_a_string_start() {
    // #9197: the quote in `'"'` must not open a string that swallows the
    // rebinding after it.
    let source = "let q = '\"'; let x = x + 5; if x > 101 {}";
    let masked = mask_rust_comments_and_strings(source);
    assert!(masked.contains("let x = x + 5;"), "{masked}");
    assert_eq!(masked.len(), source.len());
    for literal in ["'\\''", "b'\"'", "'\\u{1F600}'", "'é'"] {
        let source = format!("let c = {literal}; let x = 1;");
        let masked = mask_rust_comments_and_strings(&source);
        assert!(masked.contains("let x = 1;"), "{literal}: {masked}");
    }
    // Escaped quote, byte char, unicode char, raw string, label and
    // lifetime cases stay sane.
    let masked = mask_rust_comments_and_strings(
        "let a = b'\"'; let b = '\\\"'; let c = '→'; let r = r#\"x = 1\"#; 'outer: loop { let x = 2; }",
    );
    assert!(masked.contains("let x = 2;"), "{masked}");
    assert!(masked.contains("'outer: loop"), "{masked}");
    assert!(!masked.contains("x = 1"), "{masked}");
    // Lifetimes are not char literals; strings and comments still mask.
    let masked = mask_rust_comments_and_strings("fn f<'a>(s: &'a str) { let t = \"x = 1\"; } // y");
    assert!(masked.contains("fn f<'a>(s: &'a str)"), "{masked}");
    assert!(!masked.contains("x = 1"), "{masked}");
    assert!(!masked.contains("// y"), "{masked}");
}

#[test]
fn mask_nested_block_comments_and_hashed_raw_strings() {
    let source = r##"keep(/* /* nested */ still */ done()); let raw = r#"assert_raw!(x)"#;"##;
    let masked = mask_rust_comments_and_strings(source);
    assert!(masked.contains("keep("));
    assert!(masked.contains("done())"));
    assert!(!masked.contains("nested"));
    assert!(!masked.contains("assert_raw"));
}

#[test]
fn mask_keeps_code_after_a_quote_char_literal_unlike_the_old_adapter_mask() {
    // #9197: the quote in a char literal is not a string opener, so code
    // after it stays visible (the adapter mask once blanked the rest of
    // the line, hiding a later rebinding).
    let source = "let quote = '\"'; keep_alive(x);";
    let masked = mask_rust_comments_and_strings(source);
    assert!(masked.contains("keep_alive"), "{masked:?}");
    assert!(masked.contains("let quote"));
}

#[test]
fn char_literal_mask_blanks_content_and_keeps_lifetimes() {
    for (source, hidden) in [
        ("let c = ';'; x", ";"),
        ("let c = '{'; x", "{"),
        ("let c = '\\''; x", "\\"),
        ("let c = '\\u{3b}'; x", "3b"),
        ("let c = '\\x3b'; x", "x3b"),
        ("let c = b';'; x", ";"),
        ("let c = '\u{e9}'; x", "\u{e9}"),
    ] {
        let masked = super::mask_rust_char_literals(source);
        assert_eq!(masked.len(), source.len(), "{source}");
        assert!(
            !masked.contains(&format!("'{hidden}'")),
            "{source} -> {masked:?}"
        );
        assert!(masked.ends_with("; x"), "{source} -> {masked:?}");
    }
    // Lifetimes and labels have no closing quote after one character.
    let kept = "fn f<'a>(x: &'a str) -> &'a str { 'outer: loop { break 'outer; } }";
    assert_eq!(super::mask_rust_char_literals(kept), kept);
    // `'"'` is blanked before the string masker can open a string on it.
    let quote = super::mask_rust_char_literals("let q = '\"'; keep_alive(x);");
    assert!(mask_rust_comments_and_strings(&quote).contains("keep_alive"));
}

#[test]
fn mask_byte_raw_string_and_escaped_plain_string() {
    let source = r##"let start = br#"assert_br!(x)"#; let note = "assert_str!(x)"; call();"##;
    let masked = mask_rust_comments_and_strings(source);
    assert!(masked.contains("let start"));
    assert!(masked.contains("let note"));
    assert!(masked.contains("call();"));
    assert!(!masked.contains("assert_br"));
    assert!(!masked.contains("assert_str"));
}

#[test]
fn find_value_propagation_predicate_accepts_and_or_equality_operands() {
    // The matcher splits on the first `==` only, then keeps the first
    // `&&`/`||` operand of each side. `end` on the left of that first
    // equality is accepted; `end == start` after a preceding `&&`
    // equality stays fail-closed.
    let first_equality = concat!(
        "    let end = input.find(d).map_or(0, |idx| idx);\n",
        "    if end == start || other == marker { return 1; }\n",
    );
    assert_eq!(
        find_value_propagation_predicate(first_equality, "end").map(str::trim),
        Some("if end == start || other == marker { return 1; }")
    );
    let later_equality = concat!(
        "    let end = input.find(d).map_or(0, |idx| idx);\n",
        "    if other == marker && end == start { return 1; }\n",
    );
    assert!(
        find_value_propagation_predicate(later_equality, "end").is_none(),
        "a later &&-clause equality must not be credited as the first == operand"
    );
}

#[test]
fn value_propagation_predicate_ignores_non_entity_text_and_shadowing() {
    let body = r#"
    let end = input.rfind(delim).map_or(0, |idx| idx);
    let copied = end;
    // end == start is only documentation.
    let text = "end == start";
    if other.end == start { return 0; }
    let end = 1;
    if end == start { return 1; }
"#;
    assert!(find_value_propagation_predicate(body, "end").is_none());
}

#[test]
fn value_propagation_predicate_rejects_mixed_operator_line() {
    let body = concat!(
        "    let end = input.rfind(delim).map_or(0, |idx| idx);\n",
        "    if end != start && other == marker { return 0; }\n",
    );
    assert!(find_value_propagation_predicate(body, "end").is_none());
}

#[test]
fn value_propagation_predicate_rejects_binding_outside_equality_operand() {
    let body = concat!(
        "    let end = input.rfind(delim).map_or(0, |idx| idx);\n",
        "    if other == marker && end > 0 { return 0; }\n",
    );
    assert!(find_value_propagation_predicate(body, "end").is_none());
}

#[test]
fn value_propagation_predicate_rejects_map_or_else_shape() {
    let rhs = mask_rust_comments_and_strings("input.find(delim).map_or_else(|| 0, |idx| idx)");
    assert!(!rhs.contains(".map_or("));
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "stage")
}

fn static_unknown_finding(expression: &str, owner: &str) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib.rs:binding:test".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.rs:binding:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId(owner.to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Value,
            before: None,
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Unknown),
            propagate: stage(StageState::Unknown),
            reveal: RevealEvidence {
                observe: stage(StageState::No),
                discriminate: stage(StageState::No),
            },
        },
        confidence: 0.4,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "covers_split".to_string(),
            file: PathBuf::from("tests/it.rs"),
            line: 4,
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
        base_file: None,
    }
}

fn verus_index(source: &str) -> RustIndex {
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: std::collections::BTreeMap::from([(
            PathBuf::from("src/lib.rs"),
            crate::analysis::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: source.into(),
                verus_guard_facts: crate::analysis::verus::verus_guard_facts(source),
                ..crate::analysis::FileFacts::default()
            },
        )]),
        ..Default::default()
    })
}

/// RIPR-SPEC-0369: a static-unknown probe inside `verus! { .. }` is named,
/// keeps its class, credits nothing and requests no test; the same probe
/// outside the block, or of another family, is untouched.
#[test]
fn verus_region_limit_names_the_region_and_changes_nothing_else() {
    let source = "fn plain(x: u32) -> u32 { x }\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 10,\n    ensures r == x + 1,\n{\n    x + 1\n}\n}\n";
    let index = verus_index(source);
    let mut inside = static_unknown_finding("ensures r == x + 1,", "src/lib.rs::inc");
    inside.probe.family = ProbeFamily::StaticUnknown;
    inside.probe.location.line = 5;
    let probe = inside.probe.clone();
    let related = inside.related_tests.clone();
    super::apply_verus_macro_region_limit(&mut inside, &probe, &index, &verus_changed(&[]));
    assert_eq!(inside.class, ExposureClass::StaticUnknown);
    assert_eq!(
        inside.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    assert_eq!(inside.stop_reasons, vec![StopReason::ProcMacroOpaque]);
    assert_eq!(
        inside.related_tests, related,
        "no related test is rewritten"
    );
    assert!(
        inside
            .evidence
            .iter()
            .any(|line| line.contains("verus_guard_fact: owner=inc")),
        "{:?}",
        inside.evidence
    );
    let step = inside.recommended_next_step.as_deref().unwrap_or_default();
    assert!(step.contains("Verus verifier") && step.contains("no test is requested"));

    let untouched = |family: ProbeFamily, line: usize| {
        let mut finding = static_unknown_finding("x", "src/lib.rs::plain");
        finding.probe.family = family;
        finding.probe.location.line = line;
        let probe = finding.probe.clone();
        let before = serde_json::to_value(&finding).ok();
        super::apply_verus_macro_region_limit(&mut finding, &probe, &index, &verus_changed(&[]));
        serde_json::to_value(&finding).ok() == before
    };
    assert!(
        untouched(ProbeFamily::StaticUnknown, 1),
        "outside the block"
    );
    assert!(
        untouched(ProbeFamily::Predicate, 5),
        "not a static-unknown probe"
    );
}

fn verus_changed(removed: &[(usize, usize, &str)]) -> crate::analysis::diff::ChangedFile {
    crate::analysis::diff::ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: Vec::new(),
        removed_lines: removed
            .iter()
            .map(
                |(line, new_side_line, text)| crate::analysis::diff::ChangedLine {
                    line: *line,
                    new_side_line: *new_side_line,
                    text: (*text).to_string(),
                },
            )
            .collect(),
    }
}

/// RIPR-SPEC-0369: a removed-only edit is looked up in the old source at
/// the old-side line, not at the new-side coordinate the probe carries.
#[test]
fn verus_region_limit_resolves_a_removed_line_in_the_old_source() {
    // New file: the `ensures` line is gone, so the deleted line's
    // new-side coordinate (5) now holds the function's `{`.
    let new_source = "fn plain(x: u32) -> u32 { x }\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 10,\n{\n    x + 1\n}\n}\nfn tail() {}\n";
    let index = verus_index(new_source);
    let changed = verus_changed(&[(5, 5, "ensures r == x + 1,")]);
    let mut finding = static_unknown_finding("ensures r == x + 1,", "src/lib.rs::inc");
    finding.probe.family = ProbeFamily::StaticUnknown;
    finding.probe.location.line = 5;
    finding.probe.before = Some("ensures r == x + 1,".to_string());
    finding.probe.after = None;
    let probe = finding.probe.clone();
    super::apply_verus_macro_region_limit(&mut finding, &probe, &index, &changed);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("verus_guard_fact: owner=inc")),
        "{:?}",
        finding.evidence
    );

    // A removed line outside any old-side region stays untouched even when
    // its new-side coordinate falls inside the new file's region.
    let changed = verus_changed(&[(1, 5, "let gone = 1;")]);
    let mut outside = static_unknown_finding("let gone = 1;", "src/lib.rs::plain");
    outside.probe.family = ProbeFamily::StaticUnknown;
    outside.probe.location.line = 5;
    outside.probe.before = Some("let gone = 1;".to_string());
    outside.probe.after = None;
    let probe = outside.probe.clone();
    super::apply_verus_macro_region_limit(&mut outside, &probe, &index, &changed);
    assert_eq!(outside.static_limit_kind, None);
}

fn owner_function(id: &str, name: &str, body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(id.to_string()),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 8,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    }
}

#[test]
#[cfg(feature = "lang-rust")]
fn field_selector_metadata_preserves_facts_and_refuses_stale_or_prior_limits() -> Result<(), String>
{
    use crate::domain::{RelationReason, SourceCurrentness};
    let body = "fn charge(lease: &Lease) -> u64 {\n match lease.elapsed {\n Some(ms) => ms,\n None => 600,\n }\n}";
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner_function("src/lib.rs::charge", "charge", body)],
        ..Default::default()
    });
    let mut original = static_unknown_finding("Some(ms) => ms,", "src/lib.rs::charge");
    original.class = ExposureClass::WeaklyExposed;
    original.probe.family = ProbeFamily::MatchArm;
    original.probe.location.line = 3;
    original.ripr.reveal.discriminate.state = StageState::Weak;
    original.related_tests[0].relation_reason = Some(RelationReason::DirectOwnerCall);
    original.related_tests[0].oracle_strength = OracleStrength::Strong;
    original.related_tests[0].oracle = Some("assert_eq!(charge(&lease), 1)".to_string());
    original.recommended_next_step = Some("old advice".to_string());
    let probe = original.probe.clone();
    let before = serde_json::to_value(&original).map_err(|err| err.to_string())?;
    let mut named = original.clone();
    super::apply_rust_field_match_selector_limit(&mut named, &probe, &index);
    assert_eq!(
        named.static_limit_kind,
        Some(StaticLimitKind::RustFieldMatchSelectorUnresolved)
    );
    let mut after = serde_json::to_value(&named).map_err(|err| err.to_string())?;
    for key in ["static_limit_kind", "evidence", "recommended_next_step"] {
        after[key] = before[key].clone();
    }
    assert_eq!(after, before, "annotation must preserve every other fact");
    for mode in 0..4 {
        let mut refused = original.clone();
        match mode {
            0 => refused.source_currentness = SourceCurrentness::BaseDeleted,
            1 => {
                refused.static_limit_kind =
                    Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
            }
            2 => refused.related_tests[0].relation_reason = Some(RelationReason::SameTestFile),
            _ => refused.related_tests[0].oracle_strength = OracleStrength::Weak,
        }
        let before = serde_json::to_value(&refused).map_err(|err| err.to_string())?;
        super::apply_rust_field_match_selector_limit(&mut refused, &probe, &index);
        assert_eq!(
            serde_json::to_value(&refused).map_err(|err| err.to_string())?,
            before,
            "refusal mode {mode}"
        );
    }
    Ok(())
}

#[test]
fn value_propagation_limit_names_map_or_find_equality_and_does_not_fire_on_map_or_else() {
    let expression = "let end = input.rfind(delim).map_or(0, |idx| idx);";
    let body = concat!(
        "    let end = input.rfind(delim).map_or(0, |idx| idx);\n",
        "    if end == start { return 1; }\n",
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner_function("src/lib.rs::split", "split", body)],
        ..Default::default()
    });

    let mut named = static_unknown_finding(expression, "src/lib.rs::split");
    let probe = named.probe.clone();
    apply_rust_value_propagation_limit(&mut named, &probe, &index);
    assert_eq!(
        named.static_limit_kind,
        Some(StaticLimitKind::RustValuePropagationUnresolved)
    );
    assert!(
        named
            .stop_reasons
            .contains(&StopReason::PropagationEvidenceUnknown)
    );
    assert!(
        named.evidence.iter().any(|line| {
            line.contains("limitation_last_established_edge: changed binding `end`")
        })
    );
    assert_eq!(named.class, ExposureClass::StaticUnknown);

    let mut map_or_else = static_unknown_finding(
        "let end = input.find(delim).map_or_else(|| 0, |idx| idx);",
        "src/lib.rs::split",
    );
    let probe = map_or_else.probe.clone();
    apply_rust_value_propagation_limit(&mut map_or_else, &probe, &index);
    assert_eq!(map_or_else.static_limit_kind, None);
    assert!(map_or_else.evidence.is_empty());
}

#[test]
fn value_propagation_limit_stays_fail_closed_without_tests_or_when_already_named() {
    let expression = "let end = input.rfind(delim).map_or(0, |idx| idx);";
    let body = concat!(
        "    let end = input.rfind(delim).map_or(0, |idx| idx);\n",
        "    if end == start { return 1; }\n",
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner_function("src/lib.rs::split", "split", body)],
        ..Default::default()
    });

    let mut no_tests = static_unknown_finding(expression, "src/lib.rs::split");
    no_tests.related_tests.clear();
    let probe = no_tests.probe.clone();
    apply_rust_value_propagation_limit(&mut no_tests, &probe, &index);
    assert_eq!(no_tests.static_limit_kind, None);

    let mut already_named = static_unknown_finding(expression, "src/lib.rs::split");
    already_named.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    let probe = already_named.probe.clone();
    apply_rust_value_propagation_limit(&mut already_named, &probe, &index);
    assert_eq!(
        already_named.static_limit_kind,
        Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
    );
    assert!(already_named.evidence.is_empty());
}

#[test]
fn changed_binding_predicate_evidence_is_disclosure_only() {
    let mut finding = static_unknown_finding(
        "let end = input.rfind(delim).map_or(0, |idx| idx);",
        "src/lib.rs::split",
    );
    finding.probe.before = Some("input.find(delim).map_or(0, |idx| idx)".to_string());
    finding.class = ExposureClass::WeaklyExposed;
    attach_changed_binding_predicate_evidence(&mut finding, None);
    assert!(finding.evidence.is_empty());
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.static_limit_kind, None);

    let relation = ChangedBindingPredicateUse {
        binding: "end".to_string(),
        binding_line: 2,
        initializer: "input.rfind(delim).map_or(0, |idx| idx)".to_string(),
        predicate_expression: "end == start".to_string(),
        predicate_line: 4,
        operand_side: PredicateOperandSide::Left,
        value_resolution: BindingValueResolution::Unresolved {
            earliest_operation: "rfind".to_string(),
        },
    };
    attach_changed_binding_predicate_evidence(&mut finding, Some(&relation));
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.static_limit_kind, None);
    assert!(finding.stop_reasons.is_empty());
    assert!(finding.evidence.iter().any(|line| {
        line == "binding_predicate_relation: changed binding `end` initializer `input.find(delim).map_or(0, |idx| idx)` -> `input.rfind(delim).map_or(0, |idx| idx)` flows into predicate operand at line 4 (changed `let end` declared at line 2)"
    }));
    assert!(finding.evidence.iter().any(|line| {
        line.contains("binding_predicate_value_unresolved: operand value of `end` unresolved at earliest initializer operation `rfind`")
    }));
    assert!(finding.evidence.iter().any(|line| {
        line == "binding_predicate_non_claim: named analyzer limitation only; ripr does not confirm coverage or prescribe a repair test"
    }));
    let class = finding.class.clone();
    finding.evidence.clear();
    finding.ripr.infect.state = crate::domain::StageState::Yes;
    // Infection from another mechanism keeps the unresolved disclosure.
    attach_changed_binding_predicate_evidence(&mut finding, Some(&relation));
    assert_eq!(finding.evidence.len(), 3);
    finding.evidence.clear();
    finding
        .activation
        .observed_values
        .push(crate::domain::ValueFact {
            line: 1,
            text: "fits(\"abc\", 3) | immutable string literal \"abc\" has byte length 3 via as_bytes().len()"
                .to_string(),
            value: format!("{} = 3", relation.binding),
            context: crate::domain::ValueContext::Unknown,
        });
    attach_changed_binding_predicate_evidence(&mut finding, Some(&relation));
    assert_eq!(finding.class, class);
    assert_eq!(finding.evidence.len(), 1);
    assert!(finding.evidence[0].starts_with("binding_predicate_relation:"));
}

#[test]
fn changed_binding_return_evidence_is_disclosure_only() {
    use crate::analysis::probes::ChangedBindingReturnFlow;
    let mut finding = static_unknown_finding(
        "let end = sku.find('-').unwrap_or_else(|| sku.len());",
        "src/lib.rs::family",
    );
    finding.probe.before = Some("let end = sku.find('-').unwrap_or(sku.len());".to_string());
    attach_changed_binding_return_evidence(&mut finding, None);
    assert!(finding.evidence.is_empty());

    let flow = ChangedBindingReturnFlow {
        binding: "end".to_string(),
        initializer: "sku.find('-').unwrap_or_else(|| sku.len())".to_string(),
        return_expression: "&sku[..end]".to_string(),
        return_line: 7,
        kind: crate::analysis::probes::ReturnFlowKind::RangeBound,
    };
    let class = finding.class.clone();
    attach_changed_binding_return_evidence(&mut finding, Some(&flow));
    assert_eq!(finding.class, class);
    assert_eq!(finding.static_limit_kind, None);
    assert!(finding.stop_reasons.is_empty());
    assert!(finding.evidence.iter().any(|line| {
        line == "binding_return_relation: changed binding `end` initializer `sku.find('-').unwrap_or(sku.len())` -> `sku.find('-').unwrap_or_else(|| sku.len())` reaches the returned expression `&sku[..end]` at line 7 as a range bound"
    }));
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("binding_return_non_claim:"))
    );
}

#[test]
fn credited_whole_binding_return_does_not_claim_unread_value() {
    use crate::analysis::probes::ChangedBindingReturnFlow;
    let mut finding =
        static_unknown_finding("let result = helper(amount * 8);", "src/lib.rs::score");
    finding.class = ExposureClass::Exposed;
    finding.probe.before = Some("let result = helper(amount * 9);".to_string());
    let flow = ChangedBindingReturnFlow {
        binding: "result".to_string(),
        initializer: "helper(amount * 8)".to_string(),
        return_expression: "result".to_string(),
        return_line: 9,
        kind: crate::analysis::probes::ReturnFlowKind::Whole,
    };
    attach_changed_binding_return_evidence(&mut finding, Some(&flow));
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.evidence.iter().any(|line| {
        line.starts_with(
            "binding_return_relation: changed binding `result` initializer `helper(amount * 9)` -> `helper(amount * 8)` reaches the returned expression `result` at line 9 as a whole binding",
        )
    }));
    assert!(
        finding
            .evidence
            .iter()
            .all(|line| !line.starts_with("binding_return_non_claim:")),
        "{:?}",
        finding.evidence
    );
}
