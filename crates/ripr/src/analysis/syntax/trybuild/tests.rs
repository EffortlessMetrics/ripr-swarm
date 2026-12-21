#![cfg(not(ripr_lib_test_skip = "analysis::syntax::trybuild"))]

use super::*;

#[test]
fn pass_and_compile_fail_literals_are_collected_from_qualified_runner() -> Result<(), String> {
    let source = r#"
#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass_*.rs");
    t.compile_fail("tests/ui/fail_*.rs");
}
"#;
    let selections = trybuild_selections(source);
    if selections.len() != 2 {
        return Err(format!("expected two selections, got {selections:?}"));
    }
    if selections[0].profile != TrybuildProfile::Pass
        || selections[0].pattern.as_deref() != Some("tests/ui/pass_*.rs")
    {
        return Err(format!("pass selection: {:?}", selections[0]));
    }
    if selections[1].profile != TrybuildProfile::CompileFail
        || selections[1].pattern.as_deref() != Some("tests/ui/fail_*.rs")
    {
        return Err(format!("compile_fail selection: {:?}", selections[1]));
    }
    Ok(())
}

#[test]
fn dynamic_paths_and_unqualified_runners_contribute_nothing() -> Result<(), String> {
    let dynamic = r#"
#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass(dir);
}
"#;
    let selections = trybuild_selections(dynamic);
    if selections.len() != 1 || selections[0].pattern.is_some() {
        return Err(format!(
            "expected one non-literal pass selection, got {selections:?}"
        ));
    }

    let missing_new = r#"
#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    let _ = t;
}
"#;
    assert!(trybuild_selections(missing_new).is_empty());

    let not_test = r#"
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/a.rs");
}
"#;
    assert!(trybuild_selections(not_test).is_empty());

    let alien_receiver = r#"
#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    other.pass("tests/ui/a.rs");
}
"#;
    assert!(trybuild_selections(alien_receiver).is_empty());
    Ok(())
}
