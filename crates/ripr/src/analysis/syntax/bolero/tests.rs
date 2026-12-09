#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

const GOOD: &str = r#"
fn increment(n: u8) -> u16 {
    u16::from(n) + 1
}

#[test]
fn increment_matches_model() {
    bolero::check!()
        .with_type::<u8>()
        .for_each(|n| {
            assert_eq!(increment(*n), u16::from(*n) + 1);
        });
}
"#;

#[test]
fn prefixed_crate_import_does_not_bind_check() {
    let source = r#"
use bolero_engine::check;
#[test]
fn fake() {
    check!().with_type::<u8>().for_each(|n| { assert_eq!(*n, 1); });
}
"#;
    assert!(bolero_profiles(source).is_empty());
}

#[test]
fn qualified_chain_is_admitted() {
    let profiles = bolero_profiles(GOOD);
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].input_type, "u8");
    assert!(profiles[0].complete);
}

#[test]
fn builder_without_for_each_is_not_complete() {
    let source = GOOD.replace(
        ".for_each(|n| {\n            assert_eq!(increment(*n), u16::from(*n) + 1);\n        });",
        ";",
    );
    let profiles = bolero_profiles(&source);
    assert!(
        profiles.is_empty() || profiles.iter().all(|profile| !profile.complete),
        "builder-only must not complete the profile"
    );
}

#[test]
fn local_check_lookalike_is_ignored() {
    let source = r#"
macro_rules! check { ($($t:tt)*) => {}; }
#[test]
fn fake() {
    check!().with_type::<u8>().for_each(|n| { assert_eq!(*n, 1); });
}
"#;
    assert!(bolero_profiles(source).is_empty());
}

#[test]
fn unsupported_engine_method_refuses_the_chain() {
    let source = GOOD.replace(
        ".with_type::<u8>()",
        ".with_type::<u8>().with_generator(/* unsupported */)",
    );
    assert!(bolero_profiles(&source).is_empty());
}

fn named_test_function(source: &str, name: &str) -> Result<ast::Fn, &'static str> {
    let parsed = parse_clean_source_file(source).ok_or("parse")?;
    parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| function.name().is_some_and(|found| found.text() == name))
        .ok_or("test function")
}

#[test]
fn escape_requires_the_complete_chain_in_its_own_function() -> Result<(), &'static str> {
    let source = concat!(
        "#[test]\n",
        "fn same() { bolero::check!().with_type::<u8>().for_each(|_| {}); } ",
        "mod other { #[test] fn same() { bolero::check!(); assert!(true); } }",
    );
    let parsed = parse_clean_source_file(source).ok_or("parse")?;
    let functions: Vec<_> = parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .collect();
    let [complete, incomplete] = functions.as_slice() else {
        return Err("expected two same-line declarations");
    };
    assert!(bolero_macro_escape_allowed(
        complete,
        source,
        "bolero::check"
    ));
    assert!(!bolero_macro_escape_allowed(
        incomplete,
        source,
        "bolero::check"
    ));
    Ok(())
}

#[test]
fn nested_function_chain_does_not_authorize_its_enclosing_test() -> Result<(), &'static str> {
    let source = "#[test] fn outer() { #[test] fn inner() { bolero::check!().with_type::<u8>().for_each(|_| {}); } bolero::check!(); }";
    let outer = named_test_function(source, "outer")?;
    let inner = named_test_function(source, "inner")?;
    assert!(!bolero_macro_escape_allowed(
        &outer,
        source,
        "bolero::check"
    ));
    assert!(bolero_macro_escape_allowed(&inner, source, "bolero::check"));
    Ok(())
}

fn binding_scans() -> usize {
    BINDING_SCANS.with(std::cell::Cell::get)
}

#[test]
fn escape_scans_the_file_binding_only_for_a_bare_check_path() -> Result<(), &'static str> {
    let source = r#"
use bolero::check;
#[test]
fn bare_chain() {
    check!().with_type::<u8>().for_each(|n| { assert_eq!(*n, 1); });
}
"#;
    let function = named_test_function(source, "bare_chain")?;
    let before = binding_scans();
    assert!(!bolero_macro_escape_allowed(
        &function,
        source,
        "assert_matches"
    ));
    assert!(!bolero_macro_escape_allowed(
        &function,
        source,
        "my_crate::check"
    ));
    assert_eq!(
        binding_scans() - before,
        0,
        "a path that is not a bare `check` must not rescan the file"
    );
    // A qualified path reads the binding only through the profile pass.
    let before = binding_scans();
    assert!(bolero_macro_escape_allowed(
        &function,
        source,
        "bolero::check"
    ));
    assert_eq!(binding_scans() - before, 1);
    // A bare `check` reads it for the path and again for the profiles.
    let before = binding_scans();
    assert!(bolero_macro_escape_allowed(&function, source, "check !"));
    assert_eq!(binding_scans() - before, 2);
    Ok(())
}

#[test]
fn bare_check_escape_still_requires_the_file_binding() -> Result<(), &'static str> {
    let source = GOOD.replace("bolero::check!()", "check!()");
    let function = named_test_function(&source, "increment_matches_model")?;
    assert!(!bolero_macro_escape_allowed(&function, &source, "check"));
    // A complete qualified profile without a `use bolero::check` binding:
    // only the file-binding conjunct refuses an opaque bare `check`.
    let good_function = named_test_function(GOOD, "increment_matches_model")?;
    assert!(!bolero_macro_escape_allowed(&good_function, GOOD, "check"));
    assert!(bolero_macro_escape_allowed(
        &good_function,
        GOOD,
        "bolero::check"
    ));
    Ok(())
}

#[test]
fn eager_path_accepts_bolero_for_each_closure() -> Result<(), &'static str> {
    let parsed = parse_clean_source_file(GOOD).ok_or("parse")?;
    let function = parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| {
            function
                .name()
                .is_some_and(|name| name.text() == "increment_matches_model")
        })
        .ok_or("test function")?;
    let closure = function
        .body()
        .ok_or("body")?
        .syntax()
        .descendants()
        .find_map(ast::ClosureExpr::cast)
        .ok_or("closure")?;
    assert!(bolero_for_each_consumer(&closure, &function).is_some());
    Ok(())
}
