#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::DomainLanguageId;
use super::parse_budget_limitation;
use crate::analysis::language::python::source_facts::{PythonSourceFacts, PythonSourceLimitation};
use crate::analysis_outcome::{AnalysisRecoveryKind, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS};
use crate::domain::StaticLimitKind;
use std::path::PathBuf;

#[test]
fn fixture_refusal_survives_long_repository_relative_path() -> Result<(), String> {
    let deep = PathBuf::from(format!(
        "tests/syntax-tests/{}/file.py",
        "nested/".repeat(120)
    ));
    let facts = PythonSourceFacts {
        file: deep.clone(),
        language: DomainLanguageId::Python.as_str(),
        owners: Vec::new(),
        tests: Vec::new(),
        fixtures: Vec::new(),
        fixture_side_effects: Default::default(),
        substitution_scope: Default::default(),
        helper_module: Default::default(),
        conftest_implicit_setup: false,
        conftest_declares_fixture_or_hook: false,
        facts: Vec::new(),
        limitations: vec![PythonSourceLimitation {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "parse_budget: depth exceeded".to_string(),
            missing: String::new(),
        }],
        docstring_line_ranges: Vec::new(),
        import_line_ranges: Vec::new(),
        assigned_attributes: None,
        module_attribute_writes: Vec::new(),
        foreign_lexes: None,
        star_facts: None,
        derived_bindings: None,
        exported_mixin_tests: Vec::new(),
        overriding_mixins: Vec::new(),
        imported_mixin_uses: Vec::new(),
        imported_base_tests: Default::default(),
        route_apps: Default::default(),
        generated_machines: Vec::new(),
    };
    let limitation = parse_budget_limitation(&deep, &facts)?
        .ok_or_else(|| "expected a parse-budget limitation".to_string())?;
    assert_eq!(
        limitation.recovery.kind,
        AnalysisRecoveryKind::DeclarePreviewExcludedPatterns
    );
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        "detail must stay bounded, got {} chars",
        detail.chars().count()
    );
    Ok(())
}
