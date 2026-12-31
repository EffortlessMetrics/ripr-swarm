#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;

#[test]
fn composes_modules_reads_spaced_include_and_bracket_attributes() {
    assert!(composes_modules(b"include !(\"x.rs\");"));
    assert!(composes_modules(b"#[path = \"a.rs\"] mod a;"));
    assert!(composes_modules(
        b"#[cfg_attr(unix, path = \"u.rs\")] mod check;"
    ));
    assert!(composes_modules(b"# [ path = \"a.rs\" ] mod a;"));
    assert!(!composes_modules(b"#[derive(Debug)] struct S;"));
}

#[test]
fn composes_modules_skips_comments_and_unicode_gap_whitespace() {
    assert!(composes_modules(
        b"#[/*c*/ cfg_attr(unix, path = \"u.rs\")] mod platform;"
    ));
    assert!(composes_modules(b"# /*c*/ [path = \"a.rs\"] mod a;"));
    assert!(composes_modules(
        "#[\u{00a0}path = \"a.rs\"] mod a;".as_bytes()
    ));
    assert!(composes_modules(b"#[\x0Bpath = \"a.rs\"] mod a;"));
}

#[test]
fn withheld_unparsable_source_disables_crate_root_routing() {
    let path = Path::new("e/src/broken.rs");
    // Only a file that may mount another one leaves that one without a place
    // (#23182).
    for (source, disables) in [
        ("fn oops( {", false),
        ("fn oops( { mod inner { fn f() {} }", false),
        ("fn oops( {\nmod other;", true),
        ("fn oops( {\nmod last", true),
        ("fn oops( {\ninclude!(\"other.rs\");", true),
        ("fn oops( {\n#[path = \"o.rs\"] mod other {}", true),
        ("fn oops( {\nfn model_mod_x(); struct Amod;", false),
    ] {
        assert_eq!(
            withheld_source_disables_crate_root_routing(path, source.as_bytes()),
            disables,
            "{source}"
        );
    }
    assert!(!withheld_source_disables_crate_root_routing(
        path,
        b"fn ok() {}"
    ));
    assert!(withheld_source_disables_crate_root_routing(
        path,
        b"\xff not utf8"
    ));
}

#[test]
fn composition_admission_agrees_with_the_parser_on_a_global_path_attribute() {
    use crate::analysis::facts::ModulePathTarget;
    use crate::analysis::syntax::module_path_targets;

    for source in [
        "#[::path = \"lib.rs\"] mod borrowed;",
        "#[::r#path = \"lib.rs\"] mod borrowed;",
    ] {
        assert!(composes_modules(source.as_bytes()));
        assert_eq!(
            module_path_targets(source),
            Some(vec![ModulePathTarget::Literal("lib.rs".to_owned())])
        );
    }
    assert!(!composes_modules(
        b"#[vendor::path = \"lib.rs\"] mod borrowed;"
    ));
}
