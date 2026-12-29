#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #22256: bare owner call spellings follow what the test file binds.

use super::super::classify::classify_change_with_old;
use super::super::effect_alignment;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::{
    PythonRelationKind, apply_rival_definition_modules, related_test_candidates,
    related_test_relation,
};
use crate::domain::{ExposureClass, OracleStrength};
use std::path::Path;

const SCORE_ELIGIBLE: &str = "def eligible(n):\n    return n > 10\n";
const OTHER_ELIGIBLE: &str = "def eligible(n):\n    return n > 10\n";
const RETURN_NEW: &str = "    return n > 10";
const RETURN_OLD: &str = "    return n >= 10";

fn score_owner_with_rivals() -> Result<super::super::PythonOwner, String> {
    let mut owners = extract_owners(Path::new("src/score.py"), SCORE_ELIGIBLE);
    owners.extend(
        extract_owners(Path::new("src/other.py"), OTHER_ELIGIBLE)
            .into_iter()
            .filter(|owner| owner.name == "eligible"),
    );
    apply_rival_definition_modules(&mut owners);
    owners
        .into_iter()
        .find(|owner| owner.file.ends_with("score.py"))
        .ok_or_else(|| "expected score.py owner".to_string())
}

fn classify_score_change(test_source: &str) -> Result<crate::domain::Finding, String> {
    let owner = score_owner_with_rivals()?;
    classify_change_with_old(
        Path::new("src/score.py"),
        2,
        RETURN_NEW,
        Some(RETURN_OLD),
        std::slice::from_ref(&owner),
        &extract_tests(Path::new("tests/test_score.py"), test_source),
    )
    .ok_or_else(|| "boundary edit should classify".to_string())
}

#[test]
fn foreign_bare_name_does_not_credit_when_owner_is_imported_under_an_alias() -> Result<(), String> {
    let repro = "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    assert real(20) == True\n    assert eligible(10) == False\n";
    let finding = classify_score_change(repro)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "foreign bare `eligible` must not observe the score owner at the boundary"
    );
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "test_a" && test.oracle_strength == OracleStrength::Strong),
        "owner call off the boundary should remain strongly related"
    );
    Ok(())
}

#[test]
fn alias_call_at_the_boundary_stays_exposed() -> Result<(), String> {
    let control = "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    assert real(20) == True\n    assert real(10) == False\n";
    let finding = classify_score_change(control)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn direct_owner_import_without_alias_stays_exposed() -> Result<(), String> {
    let control = "from src.score import eligible\n\n\
def test_a():\n    assert eligible(10) == False\n";
    let finding = classify_score_change(control)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn parenthesized_foreign_import_does_not_credit_bare_name() -> Result<(), String> {
    let repro = "from src.score import eligible as real\n\
from src.other import (eligible, helper)\n\n\
def test_a():\n    assert real(20) == True\n    assert eligible(10) == False\n";
    let finding = classify_score_change(repro)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn module_import_without_bare_shadow_keeps_qualified_owner_calls() -> Result<(), String> {
    let control = "from src.score import eligible as real\nimport src.other\n\n\
def test_a():\n    assert real(10) == False\n    assert src.other.eligible(10) == False\n";
    let finding = classify_score_change(control)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn effect_alignment_omits_foreign_bare_import_aliases_from_owner_call_names() -> Result<(), String>
{
    let owner = score_owner_with_rivals()?;
    let tests = extract_tests(
        Path::new("tests/test_score.py"),
        "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    assert real(20) == True\n    assert eligible(10) == False\n",
    );
    let [test] = tests.as_slice() else {
        return Err("expected one test".to_string());
    };
    let names = effect_alignment::owner_call_names(test, &owner);
    assert_eq!(names, vec!["real".to_string()]);
    Ok(())
}

#[test]
fn rebound_owner_import_alias_does_not_relate_or_credit_the_owner() -> Result<(), String> {
    let owner = score_owner_with_rivals()?;
    let source = "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    real = lambda n: False\n    assert real(10) is False\n";
    let tests = extract_tests(Path::new("tests/test_score.py"), source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".to_string());
    };
    assert_ne!(
        related_test_relation(test, &owner),
        Some(PythonRelationKind::ImportAliasCall),
        "rebound alias must not relate as an owner import call"
    );
    let finding = classify_score_change(source)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn bare_name_does_not_syntactically_relate_when_bound_from_a_rival_module() -> Result<(), String> {
    let owner = score_owner_with_rivals()?;
    let tests = extract_tests(
        Path::new("tests/test_score.py"),
        "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    assert real(20) == True\n    assert eligible(10) == False\n",
    );
    let [test] = tests.as_slice() else {
        return Err("expected one test".to_string());
    };
    assert_ne!(
        related_test_relation(test, &owner),
        Some(PythonRelationKind::SyntacticCall),
        "bare `eligible` must not relate by syntactic_call when it names src.other"
    );
    assert!(
        !related_test_candidates(&owner, &tests).is_empty(),
        "test should remain related through the owner alias"
    );
    Ok(())
}
