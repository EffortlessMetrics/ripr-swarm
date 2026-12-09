#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

fn kinds(source: &str, owner: (&str, usize)) -> Option<Vec<(EnclosingScopeKind, String)>> {
    enclosing_scopes(source, &[owner])
        .into_iter()
        .next()
        .flatten()
        .map(|scopes| {
            scopes
                .into_iter()
                .map(|scope| (scope.kind, scope.label))
                .collect()
        })
}

#[test]
fn reads_impl_trait_module_and_file_scopes_innermost_first() {
    let source = "#![no_std]\n#[cfg(any())]\nmod outer {\n    #[doc = \"x\"]\n    impl Cart {\n        fn limit(&self) {}\n    }\n    trait Shape {\n        #![mutants::skip]\n        fn area(&self) {}\n    }\n}\n";
    assert_eq!(
        kinds(source, ("limit", 6)),
        Some(vec![
            (EnclosingScopeKind::Impl, "Cart".to_string()),
            (EnclosingScopeKind::Module, "outer".to_string()),
            (EnclosingScopeKind::File, String::new()),
        ])
    );
    assert_eq!(
        kinds(source, ("area", 10)),
        Some(vec![
            (EnclosingScopeKind::Trait, "Shape".to_string()),
            (EnclosingScopeKind::Module, "outer".to_string()),
            (EnclosingScopeKind::File, String::new()),
        ])
    );
}

#[test]
fn inner_attributes_are_rewritten_to_outer_form() {
    let source = "mod a {\n    #![cfg_attr(test, mutants::skip)]\n    fn f() {}\n}\n";
    let scopes = enclosing_scopes(source, &[("f", 3)]);
    let attrs: Vec<String> = scopes
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|scope| scope.attrs)
        .collect();
    assert_eq!(attrs, vec!["#[cfg_attr(test, mutants::skip)]".to_string()]);
}

#[test]
fn unparsable_source_and_ambiguous_owner_yield_nothing() {
    assert_eq!(
        kinds("#[mutants::skip]\nimpl X {\n    fn f( {}\n}\n", ("f", 3)),
        None
    );
    // Two `f` on one line: the owner is not named exactly once.
    assert_eq!(
        kinds("mod a { fn f() {} } mod b { fn f() {} }\n", ("f", 1)),
        None
    );
    // A line with no such function.
    assert_eq!(kinds("fn f() {}\n", ("f", 2)), None);
}
