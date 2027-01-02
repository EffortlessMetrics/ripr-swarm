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
    // Only a file that may mount another one leaves that one without a place
    // (#23182).
    for (source, may_mount) in [
        ("fn ok() { mod_x(); }", None),
        ("fn oops( {", Some(false)),
        ("fn oops( { mod inner { fn f() {} }", Some(false)),
        ("fn oops( {\nfn model_mod_x(); struct Amod;", Some(false)),
        ("fn oops( {\nmod other;", Some(true)),
        ("fn oops( {\nmod last", Some(true)),
        ("fn oops( {\ninclude!(\"other.rs\");", Some(true)),
        ("fn oops( {\n#[path = \"o.rs\"] mod other {}", Some(true)),
    ] {
        assert_eq!(
            unparsed_source_may_mount(source.as_bytes()),
            may_mount,
            "{source}"
        );
    }
    assert_eq!(unparsed_source_may_mount(b"\xff not utf8"), Some(true));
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

/// Most `cfg_attr`s load no file (#23263).
#[test]
fn a_cfg_attr_that_never_says_path_composes_nothing() {
    for (source, composes) in [
        ("#[cfg_attr(ci, serial)] fn f() {}", false),
        ("#![cfg_attr(docsrs, feature(doc_cfg))]", false),
        ("#[cfg_attr(a, doc = \"path]\", allow(b))] mod m;", false),
        ("#[cfg_attr(a, doc = \"\\\"\")] use std::path::Path;", false),
        ("#[cfg_attr(a, my_path)] mod m;", false),
        ("#[cfg_attr(a, path = \"b.rs\")] mod m;", true),
        ("#[cfg_attr(a, r#path = \"b.rs\")] mod m;", true),
        (
            "#[cfg_attr(a, allow(b), cfg_attr(c, path = \"b.rs\"))] mod m;",
            true,
        ),
        (
            "#[cfg_attr(feature = \"a]\", path = \"b.rs\")] mod m;",
            true,
        ),
        ("#[cfg_attr(a, doc = r\"]\", path = \"b.rs\")] mod m;", true),
        (
            "#[cfg_attr(a, doc = r##\"\"# ]\"##, path = \"b.rs\")] mod m;",
            true,
        ),
        ("#[cfg_attr(a, doc = r#\"never closed\")] mod m;", true),
        (
            "#[cfg_attr(a, r#case(r#\"a\"path]\"#, br\"path\"))] mod m;",
            false,
        ),
        ("#[cfg_attr(a, /* ] */ path = \"b.rs\")] mod m;", true),
        ("#[cfg_attr(a, b(']'), path = \"b.rs\")] mod m;", true),
        ("#[cfg_attr(a, b", true),
        ("#[cfg_attr(a, b = \"open", true),
    ] {
        assert_eq!(composes_modules(source.as_bytes()), composes, "{source}");
    }
}
