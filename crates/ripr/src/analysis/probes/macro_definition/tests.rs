#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::*;

#[test]
fn extents_cover_matcher_and_transcriber_lines() {
    let source = "fn a() {}\nmacro_rules! m {\n    ($x:ident) => {\n        $x { f: 1 }\n    };\n}\nfn b() {}\n";
    let defs = macro_definitions(source);
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].name, "m");
    assert_eq!((defs[0].start_line, defs[0].end_line), (2, 6));
    let map = MacroMap::new(source);
    assert!(map.owner_of_line(1).is_none());
    assert!(map.owner_of_line(4).is_some());
    assert!(map.owner_of_line(7).is_none());
}

#[test]
fn prose_and_lookalikes_are_not_definitions() {
    let source = "// macro_rules! m { (x) => {} }\nlet s = \"macro_rules! n { }\";\nfn my_macro_rules() {}\nmacro_rules_x! { }\n";
    assert!(macro_definitions(source).is_empty());
}

#[test]
fn an_unclosed_definition_runs_to_the_end_of_the_file() {
    let defs = macro_definitions("macro_rules! m {\n    () => {\n");
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].end_line, 3);
}

#[test]
fn an_unclosed_definition_with_trailing_non_ascii_does_not_panic() {
    let defs = macro_definitions("macro_rules! m {\n    () => { é");
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].end_line, 2);
    let defs = macro_definitions("macro_rules! m (\n    é");
    assert_eq!(defs.len(), 1);
}

#[test]
fn paren_and_bracket_delimiters_are_definitions() {
    let defs = macro_definitions(
        "macro_rules! p (\n    () => {};\n);\nmacro_rules! b [\n    () => {};\n];\n",
    );
    assert_eq!(defs.len(), 2);
    assert_eq!((defs[0].start_line, defs[0].end_line), (1, 3));
    assert_eq!((defs[1].start_line, defs[1].end_line), (4, 6));
}

#[test]
fn nested_braces_and_repetitions_close_at_the_outer_delimiter() {
    let source = "macro_rules! m {\n    ($($x:expr),*) => {\n        $( { $x } )*\n    };\n}\nfn after() {}\n";
    let defs = macro_definitions(source);
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].end_line, 5);
}

#[test]
fn a_brace_char_literal_does_not_unbalance_the_extent() {
    let source = "macro_rules! m {\n    () => { '{' };\n}\nfn after() {}\n";
    let defs = macro_definitions(source);
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].end_line, 3);
}

#[test]
fn spacing_around_the_bang_is_accepted() {
    let defs = macro_definitions("macro_rules !  spaced {\n}\nmacro_rules\n!\nsecond {\n}\n");
    assert_eq!(defs.len(), 2);
    assert_eq!(defs[0].name, "spaced");
    assert_eq!(defs[1].name, "second");
}

#[test]
fn two_same_named_definitions_are_both_found() {
    let defs = macro_definitions("macro_rules! m {\n}\nmacro_rules! m {\n}\n");
    assert_eq!(defs.len(), 2);
    assert_eq!(defs[0].start_line, 1);
    assert_eq!(defs[1].start_line, 3);
}

#[test]
fn raw_identifier_macro_names_are_definitions() {
    let defs = macro_definitions("macro_rules! r#type {\n    () => {};\n}\n");
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].name, "type");
    assert_eq!(defs[0].end_line, 3);
}

#[test]
fn a_mixed_line_is_owned_by_no_definition() {
    let source = "fn f() { macro_rules! m { () => { 1 } } let n = 3; if n > 4 { go(); } }\nmacro_rules! solo { () => { 2 } }\nmacro_rules! tail { () => { 3 } };\n";
    let map = MacroMap::new(source);
    assert!(map.owner_of_line(1).is_none(), "code outside the extent");
    assert_eq!(map.owner_of_line(2).map(|d| d.name.as_str()), Some("solo"));
    assert_eq!(map.owner_of_line(3).map(|d| d.name.as_str()), Some("tail"));
}

/// RIPR-SPEC-0369.
#[test]
fn verus_regions_cover_the_token_tree_and_ignore_lookalikes() {
    let source = "use vstd::prelude::*;\nverus! {\nfn f(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\n}\nfn after() {}\n";
    let regions = verus_regions(source);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].verus_region);
    assert_eq!((regions[0].start_line, regions[0].end_line), (2, 6));
    let map = MacroMap::new(source);
    assert!(map.verus_region_of_line(1).is_none());
    assert!(map.verus_region_of_line(4).is_some());
    assert!(map.verus_region_of_line(7).is_none());
    assert_eq!(verus_region_lines(source, 4), Some((2, 6)));
    assert_eq!(verus_region_lines(source, 7), None);
    // A path-qualified call, other delimiters and spacing still match.
    for source in [
        "vstd::prelude::verus! {\n    spec fn s() -> bool { true }\n}\n",
        "verus !(\n    proof fn p() {}\n);\n",
        "verus![\n    proof fn p() {}\n]\n",
    ] {
        assert_eq!(verus_regions(source).len(), 1, "{source}");
    }
    // Look-alikes, prose and a bare identifier are not regions.
    for source in [
        "my_verus! {\n    fn f() {}\n}\n",
        "verus_other! {\n    fn f() {}\n}\n",
        "// verus! { fn f() {} }\nlet s = \"verus! { }\";\n",
        "fn verus() {}\nlet verus = 1;\n",
        "/// Example:\n/// verus! {\n///     fn f() {}\n/// }\nfn g() {}\n",
        "//! verus! { fn f() {} }\nfn g() {}\n",
        "verus {\n}\n",
    ] {
        assert!(verus_regions(source).is_empty(), "{source}");
    }
}

#[test]
fn a_verus_region_braces_in_comments_strings_and_chars_do_not_unbalance_it() {
    let source =
        "verus! {\n    // }\n    fn f() { let c = '}'; let s = \"}\"; }\n}\nfn after() {}\n";
    let regions = verus_regions(source);
    assert_eq!(regions.len(), 1);
    assert_eq!((regions[0].start_line, regions[0].end_line), (1, 4));
}

#[test]
fn raw_strings_neither_open_nor_unbalance_a_verus_region() {
    let source =
        "verus! {\n    fn f() { let a = r\"}\"; let b = r#\"} \"x\" }\"#; }\n}\nfn after() {}\n";
    let regions = verus_regions(source);
    assert_eq!(regions.len(), 1);
    assert_eq!((regions[0].start_line, regions[0].end_line), (1, 3));
    let prose = "let s = r#\"verus! { fn f() {} }\"#;\nfn g() {}\n";
    assert!(verus_regions(prose).is_empty());
}

#[test]
fn an_unclosed_verus_region_runs_to_the_end_and_a_mixed_line_is_unowned() {
    let source = "verus! {\n    fn f() {\n";
    let regions = verus_regions(source);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].end_line, 3);
    let mixed = "fn a() { verus! { fn b() {} } let n = 3; }\nverus! { fn c() {} }\n";
    let map = MacroMap::new(mixed);
    assert!(
        map.verus_region_of_line(1).is_none(),
        "code outside the extent"
    );
    assert!(map.verus_region_of_line(2).is_some());
}
