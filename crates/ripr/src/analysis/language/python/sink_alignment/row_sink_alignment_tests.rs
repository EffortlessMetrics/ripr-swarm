#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::domain::{OracleKind, OracleStrength, RelatedTestRole};
use std::path::PathBuf;

fn row_align_owner(name: &str) -> PythonOwner {
    PythonOwner {
        name: name.to_string(),
        qualified_name: name.to_string(),
        file: PathBuf::from("owner.py"),
        start_line: 1,
        end_line: 2,
        owner_kind: None,
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

fn row_related(name: &str, oracle: &str) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/test_fees.py"),
        line: 1,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }
}

fn row_importing_test(name: &str, imported: &str) -> PythonTest {
    PythonTest {
        activation_controls: Vec::new(),
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: name.to_string(),
        qualified_name: name.to_string(),
        file: PathBuf::from("tests/test_fees.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: vec![super::super::PythonImport {
            imported: imported.to_string(),
            alias: imported.to_string(),
            source_module: "owner".to_string(),
        }],
        decorators: Vec::new(),
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: super::super::PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    }
}

#[test]
fn repeated_owner_aliases_keep_first_seen_order_and_test_scope() {
    let owner = row_align_owner("calculate_tax");
    let tests = ["quote", "tax", "quote", "tax"].map(|alias| {
        let mut test = row_importing_test("test_fees", "calculate_tax");
        test.imports[0].alias = alias.to_string();
        test
    });
    let prep = AlignmentPrep::new(&owner, &tests);
    assert_eq!(prep.alias_tokens, ["quote", "tax"]);
    assert_eq!(owner_import_aliases(&owner, &tests[1]), ["tax"]);
}

#[test]
fn exact_start_preserves_all_source_matches_in_order() {
    let row = row_related("test_total", "assert calculate_tax(10) == 2");
    let test = row_importing_test("test_total", "calculate_tax");
    let mut tests = vec![test; 5];
    tests[0].line += 1;
    tests[2].file = PathBuf::from("tests/test_other.py");
    tests[3].name = "test_other".into();
    let lookup = TestLookup::new(&tests);
    let matches: Vec<_> = lookup.matching_at(&row).collect();
    assert_eq!(matches.len(), 2);
    assert!(std::ptr::eq(matches[0], &tests[1]));
    assert!(std::ptr::eq(matches[1], &tests[4]));
    assert_eq!(lookup.matching(&row).count(), 3);
}

#[test]
fn mixed_rows_do_not_donate_changed_sink_observation() {
    let owner = row_align_owner("calculate_tax");
    let line = "return amount * rate";
    let related = [
        row_related("test_tax", "assert calculate_tax(100) == 15"),
        row_related("test_shipping", "assert calculate_shipping(100) == 10"),
    ];
    let all = [
        row_importing_test("test_tax", "calculate_tax"),
        row_importing_test("test_shipping", "calculate_shipping"),
    ];
    let prep = AlignmentPrep::new(&owner, &all);
    let rows = row_sink_alignments_prepared(
        &owner,
        line,
        None,
        &related,
        &prep,
        Default::default(),
        super::AlignmentSite::default(),
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].state,
        PythonRowSinkAlignmentState::ConfirmedChangedSink
    );
    assert_eq!(
        rows[1].state,
        PythonRowSinkAlignmentState::AffirmativelyOtherSink
    );
    let aggregate = classify_sink_alignment(&owner, line, &related, &all);
    assert_eq!(aggregate.oracle_alignment, "direct");
    assert!(aggregate.observes());
}

#[test]
fn row_sink_alignment_permutation_is_invariant() {
    let owner = row_align_owner("calculate_tax");
    let line = "return amount * rate";
    let a = row_related("test_tax", "assert calculate_tax(100) == 15");
    let b = row_related("test_shipping", "assert calculate_shipping(100) == 10");
    let all = [
        row_importing_test("test_tax", "calculate_tax"),
        row_importing_test("test_shipping", "calculate_shipping"),
    ];
    let prep = AlignmentPrep::new(&owner, &all);
    let forward = row_sink_alignments_prepared(
        &owner,
        line,
        None,
        &[a.clone(), b.clone()],
        &prep,
        Default::default(),
        super::AlignmentSite::default(),
    );
    let reverse = row_sink_alignments_prepared(
        &owner,
        line,
        None,
        &[b.clone(), a.clone()],
        &prep,
        Default::default(),
        super::AlignmentSite::default(),
    );
    assert_eq!(forward[0].state, reverse[1].state);
    assert_eq!(forward[1].state, reverse[0].state);
    assert_eq!(
        classify_sink_alignment(&owner, line, &[a, b], &all).oracle_alignment,
        "direct"
    );
}

#[test]
fn unresolved_helper_row_is_not_affirmatively_other() -> Result<(), String> {
    use super::super::PythonHelperOrigin;
    let file = PathBuf::from("tests/test_stats.py");
    let source = "from src.stats import Stats\n\ndef check_writes(obj, want):\n    assert obj.writes >= want\n\ndef test_writes():\n    stats = Stats()\n    stats.writes = 0\n    check_writes(stats, 0)\n    assert stats.writes >= 0\n";
    let facts = super::super::source_facts::extract_source_facts(&file, source);
    let mut tests = facts.tests;
    let modules = std::collections::BTreeMap::from([(file.clone(), facts.helper_module)]);
    super::super::helper_assertions::apply_helper_assertions(&mut tests, &modules);
    let test = tests.first().ok_or("expected parsed test")?;
    let helper = test
        .assertions
        .iter()
        .find(|assertion| assertion.helper_origin.is_helper())
        .ok_or("expected helper assertion")?;
    assert_eq!(helper.helper_origin, PythonHelperOrigin::FieldHelperRefused);
    let owner = row_align_owner("writes");
    let line = "self.writes += 1";
    let related = [RelatedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        line: test.line,
        oracle: Some(helper.text.clone()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }];
    let prep = AlignmentPrep::new(&owner, &tests);
    let rows = row_sink_alignments_prepared(
        &owner,
        line,
        None,
        &related,
        &prep,
        Default::default(),
        super::AlignmentSite::default(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, PythonRowSinkAlignmentState::Unresolved);
    Ok(())
}
