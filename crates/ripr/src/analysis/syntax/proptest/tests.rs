#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::proptest_expansions;

const SOURCE: &str = "proptest::proptest! {\n #[test]\n fn boundary(n in proptest::strategy::Just(100i32)) {\n  proptest::prop_assert_eq!(owner(n, 100), 90);\n }\n}\n";
const ORIGINAL_EMPTY: &str = include_str!(
    "../../../../tests/fixtures/proptest_empty_string/input/tests/prop_utf16_roundtrip.rs"
);

#[test]
fn original_empty_string_property_keeps_typed_borrow_and_result_flow() -> Result<(), String> {
    let expanded = proptest_expansions(ORIGINAL_EMPTY);
    let [empty] = expanded.as_slice() else {
        return Err(format!(
            "only the original empty-string sibling is admitted: {expanded:?}"
        ));
    };
    assert_eq!(empty.macro_name, "proptest");
    assert!(!empty.macro_complete);
    assert!(
        empty
            .source
            .contains("fn empty_string() { let s = String::new();")
    );
    assert!(
        empty
            .source
            .contains("let (line, col) = offset_to_utf16_line_col(&s, 0);")
    );
    assert!(empty.source.contains("assert_eq!((line, col), (0, 0));"));
    assert!(
        empty
            .source
            .contains("let back = utf16_line_col_to_offset(&s, line, col);")
    );
    assert!(empty.source.contains("assert_eq!(back, 0);"));
    assert_eq!(empty.singleton_value, Some(("s".into(), "\"\"".into())));
    for (offset, line) in empty.source.lines().enumerate() {
        if line.contains("assert_eq!") {
            let original = ORIGINAL_EMPTY.lines().nth(empty.function_line + offset - 2);
            assert_eq!(
                original.map(|text| text.replace("prop_assert_eq!", "assert_eq!")),
                Some(line.to_string())
            );
        }
    }
    Ok(())
}

#[test]
fn original_empty_string_profile_refuses_changed_bindings_and_flow() {
    for (from, to) in [
        ("use proptest::prelude::*;", "use other::prelude::*;"),
        (
            "use proptest::prelude::*;",
            "use proptest::prelude::*; use other::*;",
        ),
        (
            "use proptest::prelude::*;",
            "use proptest::prelude::*; use other::String;",
        ),
        (
            "use proptest::prelude::*;",
            "use proptest::prelude::*; use other::Just;",
        ),
        (
            "use proptest::prelude::*;",
            "use proptest::prelude::*; use other::prop_assert_eq;",
        ),
        (
            "use proptest::prelude::*;",
            "use proptest::prelude::*; struct String;",
        ),
        ("Just(String::new())", "Just(String::from(\"\"))"),
        (
            "let (line, col) = offset_to_utf16_line_col(&s, 0);",
            "let (line, col) = (0, 0);",
        ),
        (
            "prop_assert_eq!((line, col), (0, 0));",
            "prop_assert_eq!((col, line), (0, 0));",
        ),
        (
            "prop_assert_eq!((line, col), (0, 0));",
            "prop_assert_eq!((line, col), (0, 0), return Ok(()));",
        ),
        (
            "let back = utf16_line_col_to_offset(&s, line, col);",
            "let back = 0;",
        ),
        ("prop_assert_eq!(back, 0);", "prop_assert_eq!(0, 0);"),
        (
            "prop_assert_eq!(back, 0);",
            "let back = 0; prop_assert_eq!(back, 0);",
        ),
        ("fn empty_string(s in", "fn empty_string(mut s in"),
        (
            "fn empty_string(s in",
            "#[ignore]\n    fn empty_string(s in",
        ),
        (
            "fn roundtrip_offset_to_utf16_and_back(",
            "#[unknown_attribute]\n    fn roundtrip_offset_to_utf16_and_back(",
        ),
        (
            "fn roundtrip_offset_to_utf16_and_back(",
            "fn utf16_line_col_to_offset(",
        ),
    ] {
        assert!(
            proptest_expansions(&ORIGINAL_EMPTY.replace(from, to)).is_empty(),
            "accepted {from} -> {to}"
        );
    }
}

#[test]
fn opaque_property_tokens_cannot_change_the_admitted_siblings_macro_bindings() {
    assert_eq!(proptest_expansions(ORIGINAL_EMPTY).len(), 1);
    let sibling = "fn char_boundaries_roundtrip_with_separator_normalization(s in source_text()) {";
    for replacement in [
        format!("{sibling} #[macro_export] macro_rules! prop_assert_eq {{ ($($tokens:tt)*) => {{ () }}; }}"),
        "fn char_boundaries_roundtrip_with_separator_normalization(s in { #[macro_export] macro_rules! prop_assert_eq { ($($tokens:tt)*) => { () }; } source_text() }) {".into(),
        format!("{sibling} unknown::emit!();"),
        format!("{sibling} other::prop_assert_eq!(1, 1);"),
        format!("{sibling} use foreign::emit as prop_assert_eq; prop_assert_eq!();"),
        format!("{sibling} use foreign as proptest; proptest::prop_assert_eq!();"),
        format!("{sibling} #[unknown] fn emit() {{}}"),
    ] {
        let changed = ORIGINAL_EMPTY.replace(sibling, &replacement);
        assert_ne!(changed, ORIGINAL_EMPTY);
        assert!(proptest_expansions(&changed).is_empty(), "{replacement}");
    }
    for inserted in [
        "let _ = vec![unknown::emit!()];",
        "unknown::emit!();",
        "proptest::proptest! { #[test] fn emit(n in proptest::strategy::Just(0u8)) { #[macro_export] macro_rules! prop_assert_eq { ($($t:tt)*) => { () }; } } }",
        "mod hidden { proptest::proptest! { #[test] fn emit(n in proptest::strategy::Just(0u8)) { #[macro_export] macro_rules! prop_assert_eq { ($($t:tt)*) => { () }; } } } }",
    ] {
        let changed = ORIGINAL_EMPTY.replace(
            "fn source_text() -> impl Strategy<Value = String> {",
            &format!("fn source_text() -> impl Strategy<Value = String> {{ {inserted}"),
        );
        assert!(proptest_expansions(&changed).is_empty(), "{inserted}");
    }
    for import in [
        "use other::vec;",
        "use other::concat;",
        "use other::file;",
        "use other::prop_oneof;",
        "use other::r#String;",
        "use other::r#concat;",
    ] {
        assert!(proptest_expansions(&format!("{import}\n{ORIGINAL_EMPTY}")).is_empty());
    }
}

#[test]
fn transitive_macro_dependencies_need_no_literal_call_to_be_shadowed() {
    let property = ORIGINAL_EMPTY
        .lines()
        .skip(152)
        .take(7)
        .collect::<Vec<_>>()
        .join("\n");
    let choices = std::iter::repeat_n("1 => Just(0u8)", 11)
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "use perl_position_tracking::{{offset_to_utf16_line_col, utf16_line_col_to_offset}};\nuse proptest::prelude::*;\nfn choices() -> impl Strategy<Value = u8> {{ proptest::prop_oneof![{choices}] }}\nproptest! {{\n{property}\n}}"
    );
    assert_eq!(proptest_expansions(&source).len(), 1);
    for name in ["vec", "concat", "file"] {
        assert!(!source.contains(&format!("{name}!")));
        let shadowed = format!("use other::{name};\n{source}");
        assert!(proptest_expansions(&shadowed).is_empty(), "{name}");
    }
}

#[test]
fn singleton_substitution_preserves_the_assertions_original_line() {
    let expanded = proptest_expansions(SOURCE);
    assert_eq!(expanded.len(), 1);
    assert_eq!(expanded[0].function_line, 3);
    assert_eq!(expanded[0].macro_line, 1);
    assert!(
        expanded[0]
            .source
            .contains("assert_eq!(owner(100i32, 100), 90)")
    );
    assert_eq!(
        expanded[0]
            .source
            .lines()
            .position(|line| line.contains("assert_eq!")),
        Some(2)
    );
}

#[test]
fn generated_body_retains_original_file_root_bindings() {
    let source =
        format!("mod local_library {{}}\nstruct LibraryType;\nconst OWNER: u8 = 1;\n{SOURCE}");
    let expanded = proptest_expansions(&source);
    assert_eq!(expanded.len(), 1);
    let scopes = &expanded[0].name_scopes.scopes;
    assert_eq!(scopes.len(), 2);
    assert!(scopes[0].fn_body);
    assert!(scopes[1].child_modules.contains("local_library"));
    assert!(scopes[1].defines.contains("LibraryType"));
    assert!(scopes[1].defines.contains("OWNER"));
    assert!(scopes[1].defines.contains("boundary"));
}

#[test]
fn raw_spelled_declarations_and_bindings_receive_no_expansion() {
    for declaration in [
        "mod r#local_library {}",
        "struct r#LibraryType;",
        "const r#OWNER: u8 = 1;",
    ] {
        let source = format!("{declaration}\n{SOURCE}");
        assert!(proptest_expansions(&source).is_empty(), "{declaration}");
    }
    let function = SOURCE.replace("fn boundary(", "fn r#boundary(");
    assert!(proptest_expansions(&function).is_empty());
    let parameter = SOURCE
        .replace("n in", "r#n in")
        .replace("owner(n,", "owner(r#n,");
    assert!(proptest_expansions(&parameter).is_empty());
}

#[test]
fn a_refused_sibling_keeps_its_limitation_without_erasing_the_supported_property() {
    let changed = SOURCE.replace(
        "\n}",
        "\n #[test]\n fn unsupported(n in 0..2) { proptest::prop_assert!(owner(n)); }\n}",
    );
    let expanded = proptest_expansions(&changed);
    assert_eq!(expanded.len(), 1);
    assert!(!expanded[0].macro_complete);
    assert!(
        expanded[0].name_scopes.scopes[1]
            .defines
            .contains("unsupported")
    );
    for prefix in [
        "use proptest::prelude::*;\n",
        "mod proptest {}\n",
        "macro_rules! test { () => {} }\n",
    ] {
        assert!(proptest_expansions(&format!("{prefix}{SOURCE}")).is_empty());
    }
}

#[test]
fn diagnostic_returns_and_shadowed_callees_cannot_be_erased() {
    let diagnostics = SOURCE.replace(", 90);", ", 90, \"{}\", { return Ok(()); \"ignored\" });");
    assert!(proptest_expansions(&diagnostics).is_empty());
    let shadow = SOURCE.replace("n in", "owner in");
    assert!(proptest_expansions(&shadow).is_empty());
    let inequality = SOURCE.replace("prop_assert_eq", "prop_assert_ne");
    assert!(proptest_expansions(&inequality).is_empty());
}

#[test]
fn inline_modules_cannot_borrow_file_root_binding_authority() {
    for source in [
        format!("mod nested {{\n{SOURCE}\n}}"),
        "pub fn owner(n: u8) -> u8 { n + 1 }\n  mod inner { const owner: fn(u8) -> u8 = |_| 8; proptest::proptest! { #[test] fn p(n in proptest::strategy::Just(7u8)) { proptest::prop_assert_eq!(owner(n), 8u8); } } }".into(),
    ] {
        assert!(proptest_expansions(&source).is_empty());
    }
}

#[test]
fn custom_inequality_is_not_normalized_to_negated_equality() {
    let source = "struct Contrary;\nimpl std::fmt::Debug for Contrary { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(\"Contrary\") } }\nimpl PartialEq<u8> for Contrary { fn eq(&self, _: &u8) -> bool { true } fn ne(&self, _: &u8) -> bool { true } }\nfn owner(_: u8) -> Contrary { Contrary }\nproptest::proptest! {\n #[test]\n fn p(n in proptest::strategy::Just(7u8)) {\n proptest::prop_assert_ne!(owner(n), 8u8);\n }\n}";
    assert!(proptest_expansions(source).is_empty());
}

#[test]
fn singleton_substitution_preserves_one_explicit_primitive_type() {
    let source = r#"struct Width;
impl std::fmt::Debug for Width {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Width") }
}
impl PartialEq<i32> for Width { fn eq(&self, _: &i32) -> bool { false } }
impl PartialEq<i64> for Width { fn eq(&self, _: &i64) -> bool { true } }
fn owner(_: i64) -> Width { Width }
proptest::proptest! {
 #[test]
 fn p(n in proptest::strategy::Just(7)) {
  proptest::prop_assert_eq!(owner(n), n);
 }
}"#;
    assert!(proptest_expansions(source).is_empty());
    for literal in ["7i64", "-7i64"] {
        let typed = source.replace("Just(7)", &format!("Just({literal})"));
        let expanded = proptest_expansions(&typed);
        assert_eq!(expanded.len(), 1);
        assert!(
            expanded[0]
                .source
                .contains(&format!("assert_eq!(owner({literal}), {literal})"))
        );
    }
    let boolean = "proptest::proptest! {\n #[test]\n fn p(n in proptest::strategy::Just(true)) {\n proptest::prop_assert!(owner(n));\n }\n}";
    let expanded = proptest_expansions(boolean);
    assert_eq!(expanded.len(), 1);
    assert!(expanded[0].source.contains("assert!(owner(true))"));
}
