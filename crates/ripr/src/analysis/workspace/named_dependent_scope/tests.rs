#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::workspace"))]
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
    assert!(withheld_source_disables_crate_root_routing(
        path,
        b"fn oops( {"
    ));
    assert!(!withheld_source_disables_crate_root_routing(
        path,
        b"fn ok() {}"
    ));
    assert!(withheld_source_disables_crate_root_routing(
        path,
        b"\xff not utf8"
    ));
}
