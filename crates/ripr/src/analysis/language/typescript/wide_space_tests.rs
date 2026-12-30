#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! JavaScript takes a non-breaking space and other blanks outside ASCII where
//! it takes a space, so a reader must end a name there and give one answer.

use super::annotation_only::mentions_identifier;
use super::call_argument_field::bound_once;
use super::clause_witness::{HeldValue, held_value};
use super::deleted_lines::is_type_open_angle;
use super::gap_reach::module_specifiers;
use super::literal_eval::conversion_globals_unshadowed;
use super::module_load_reach::load_call_specifiers;
use super::ts_one_line_returned_expression;

const BLANKS: [&str; 4] = [" ", "\u{a0}", "\u{2009}", "\u{3000}"];

#[test]
fn a_write_after_a_wide_space_is_a_write() {
    for blank in BLANKS {
        let owner = format!("function f(x) {{{blank}x{blank}= 4; return x; }}");
        assert_eq!(
            held_value(&owner, "x", None),
            HeldValue::Written,
            "{blank:?}"
        );
        let regex = format!("function f(x) {{ return{blank}!/x=3/; }}");
        assert_eq!(held_value(&regex, "x", None), HeldValue::Kept, "{blank:?}");
        let twice = format!("const spy = vi.fn(); spy{blank}= vi.fn();");
        assert!(!bound_once(&twice, "spy"), "{blank:?}");
    }
    let longer = "function f(x) { 名x = 4; return x; }";
    assert_eq!(held_value(longer, "x", None), HeldValue::Kept);
    assert!(bound_once("const spy = vi.fn(); 名spy = 1;", "spy"));
}

#[test]
fn a_module_load_beside_a_wide_space_is_seen() {
    for blank in BLANKS {
        let computed = format!("const loaded ={blank}require{blank}(target);");
        assert_eq!(module_specifiers(&computed), None, "{blank:?}");
        let fixed = format!("import{blank}'./a';");
        assert_eq!(
            module_specifiers(&fixed),
            Some(vec!["./a".to_string()]),
            "{blank:?}"
        );
        let call = format!("const a ={blank}require{blank}('./a');");
        assert_eq!(
            load_call_specifiers(&call),
            [("require", "./a".to_string())],
            "{blank:?}"
        );
    }
    assert!(load_call_specifiers("名require('./a')").is_empty());
}

#[test]
fn a_name_ends_at_a_wide_space() {
    for blank in BLANKS {
        let shadow = format!("const{blank}String = (x) => x; String(1);");
        assert!(!conversion_globals_unshadowed(&shadow), "{blank:?}");
        let signature = format!("function foo{blank}(a) {{");
        assert!(mentions_identifier(&signature, "foo"), "{blank:?}");
        let compared = format!("x{blank}< cap");
        assert!(
            !is_type_open_angle(compared.as_bytes(), 1 + blank.len()),
            "{blank:?}"
        );
    }
    assert!(conversion_globals_unshadowed("String(1);"));
    assert!(!mentions_identifier("function foo名(a) {", "foo"));
    assert!(is_type_open_angle("型<T".as_bytes(), "型".len()));
}

#[test]
fn wide_indentation_before_a_one_line_return_is_counted_in_characters() {
    for blank in BLANKS {
        let line = format!("function f(a, b) {{{}return a + b; }}", blank.repeat(16));
        assert_eq!(
            ts_one_line_returned_expression(&line).as_deref(),
            Some("a + b"),
            "{blank:?}"
        );
    }
}
