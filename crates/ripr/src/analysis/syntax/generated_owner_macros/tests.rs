use super::{expand_owner_macro_at, expand_owner_macro_with_invocation};

const DEF_ADD: &str = "macro_rules! def_add {\n    ($name:ident, $n:expr) => {\n        pub fn $name(x: u32) -> u32 {\n            x + $n\n        }\n    };\n}\n";

fn with_invocation(definition: &str, invocation: &str) -> (String, usize) {
    let source = format!("{definition}\n{invocation}\n");
    let line = source.lines().count();
    (source, line)
}

#[test]
fn expands_the_corpus_generator_on_one_line() {
    let (source, line) = with_invocation(DEF_ADD, "def_add!(add_five, 2 + 3);");
    let expanded = expand_owner_macro_at(&source, line);
    assert_eq!(
        expanded
            .as_ref()
            .map(|e| (e.macro_name.as_str(), e.owner_name.as_str(), e.line)),
        Some(("def_add", "add_five", line))
    );
    assert_eq!(
        expanded.map(|e| e.text),
        Some("pub fn add_five(x: u32) -> u32 { x + (2 + 3) }".to_string())
    );
}

#[test]
fn a_single_token_argument_is_not_grouped() {
    let (source, line) = with_invocation(DEF_ADD, "def_add!(add_five, 5);");
    assert_eq!(
        expand_owner_macro_at(&source, line).map(|e| e.text),
        Some("pub fn add_five(x: u32) -> u32 { x + 5 }".to_string())
    );
}

#[test]
fn the_old_invocation_expands_against_the_same_definition() {
    let (source, line) = with_invocation(DEF_ADD, "def_add!(add_five, 2 + 3);");
    assert_eq!(
        expand_owner_macro_with_invocation(&source, line, "def_add!(add_five, 5);").map(|e| e.text),
        Some("pub fn add_five(x: u32) -> u32 { x + 5 }".to_string())
    );
    // The old text replaces only the invocation's line.
    assert_eq!(
        expand_owner_macro_with_invocation(&source, 1, "def_add!(add_five, 5);"),
        None
    );
    assert_eq!(
        expand_owner_macro_with_invocation(&source, line, "def_add!(add_five,\n 5);"),
        None
    );
}

#[test]
fn an_invocation_in_an_inline_module_after_its_definition_expands() {
    let source = format!("mod m {{\n{DEF_ADD}\ndef_add!(add_five, 5);\n}}\n");
    let line = source
        .lines()
        .position(|l| l.starts_with("def_add!"))
        .map(|i| i + 1);
    assert!(
        line.and_then(|line| expand_owner_macro_at(&source, line))
            .is_some()
    );
}

/// Each refusal of the bounded shape, against the accepted corpus spelling.
#[test]
fn shapes_outside_the_bounded_expansion_refuse() {
    let second_arm = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) -> u32 { x + $n } };\n    ($name:ident) => { pub fn $name(x: u32) -> u32 { x } };\n}\n";
    let repetition = "macro_rules! def_add {\n    ($name:ident, $($n:expr),*) => { pub fn $name(x: u32) -> u32 { x $(+ $n)* } };\n}\n";
    let exported = format!("#[macro_export]\n{DEF_ADD}");
    let crate_path = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) -> u32 { $crate::id(x) + $n } };\n}\n";
    let nested_call = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) -> u32 { std::convert::identity!(x) + $n } };\n}\n";
    let two_items = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) -> u32 { x + $n } pub fn other() -> u32 { 0 } };\n}\n";
    let no_return = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) { let _ = x + $n; } };\n}\n";
    let attributed_fn = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { #[inline] pub fn $name(x: u32) -> u32 { x + $n } };\n}\n";
    let commented = "macro_rules! def_add {\n    ($name:ident, $n:expr) => { pub fn $name(x: u32) -> u32 { x // keep\n + $n } };\n}\n";
    let gated = format!("#[cfg(feature = \"x\")]\n{DEF_ADD}");
    let duplicated = format!("{DEF_ADD}mod other {{\n{DEF_ADD}}}\n");
    let imported = format!("use crate::def_add;\n{DEF_ADD}");
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "second arm",
            second_arm.to_string(),
            "def_add!(add_five, 5);",
        ),
        (
            "repetition",
            repetition.to_string(),
            "def_add!(add_five, 2, 3);",
        ),
        ("macro_export", exported, "def_add!(add_five, 5);"),
        ("$crate", crate_path.to_string(), "def_add!(add_five, 5);"),
        (
            "nested macro call",
            nested_call.to_string(),
            "def_add!(add_five, 5);",
        ),
        ("two items", two_items.to_string(), "def_add!(add_five, 5);"),
        (
            "no return type",
            no_return.to_string(),
            "def_add!(add_five, 5);",
        ),
        (
            "attribute on the fn",
            attributed_fn.to_string(),
            "def_add!(add_five, 5);",
        ),
        (
            "comment in transcriber",
            commented.to_string(),
            "def_add!(add_five, 5);",
        ),
        ("cfg on definition", gated, "def_add!(add_five, 5);"),
        ("two definitions", duplicated, "def_add!(add_five, 5);"),
        ("named import", imported, "def_add!(add_five, 5);"),
        (
            "trailing comma",
            DEF_ADD.to_string(),
            "def_add!(add_five, 5,);",
        ),
        ("argument count", DEF_ADD.to_string(), "def_add!(add_five);"),
        ("ident fragment", DEF_ADD.to_string(), "def_add!(1, 5);"),
        (
            "macro in argument",
            DEF_ADD.to_string(),
            "def_add!(add_five, m!(5));",
        ),
        (
            "attribute on call",
            DEF_ADD.to_string(),
            "#[cfg(test)] def_add!(add_five, 5);",
        ),
        (
            "qualified path",
            DEF_ADD.to_string(),
            "crate::def_add!(add_five, 5);",
        ),
    ];
    for (label, definition, invocation) in cases {
        let (source, line) = with_invocation(&definition, invocation);
        assert_eq!(expand_owner_macro_at(&source, line), None, "{label}");
    }
}

#[test]
fn the_invocation_must_follow_its_definition_and_sit_on_one_line() {
    let before = format!("def_add!(add_five, 5);\n{DEF_ADD}");
    assert_eq!(expand_owner_macro_at(&before, 1), None);
    let (source, line) = with_invocation(DEF_ADD, "def_add!(\n    add_five,\n    5\n);");
    assert_eq!(expand_owner_macro_at(&source, line), None);
    assert_eq!(expand_owner_macro_at(&source, line - 2), None);
    // A definition in a sibling module is not in textual scope.
    let sibling = format!("mod m {{\n{DEF_ADD}}}\ndef_add!(add_five, 5);\n");
    let line = sibling.lines().count();
    assert_eq!(expand_owner_macro_at(&sibling, line), None);
}

#[test]
fn an_invocation_inside_a_function_or_another_macro_refuses() {
    let in_fn = format!("{DEF_ADD}fn host() {{\n    def_add!(add_five, 5);\n}}\n");
    let line = in_fn
        .lines()
        .position(|l| l.contains("def_add!(add"))
        .map(|i| i + 1);
    assert_eq!(
        line.and_then(|line| expand_owner_macro_at(&in_fn, line)),
        None
    );
    let in_macro = format!("{DEF_ADD}wrap! {{\n    def_add!(add_five, 5);\n}}\n");
    let line = in_macro
        .lines()
        .position(|l| l.contains("def_add!(add"))
        .map(|i| i + 1);
    assert_eq!(
        line.and_then(|line| expand_owner_macro_at(&in_macro, line)),
        None
    );
}

#[test]
fn a_multi_line_string_in_the_expansion_refuses() {
    let definition = "macro_rules! def_say {\n    ($name:ident) => { pub fn $name() -> &'static str { \"a\nb\" } };\n}\n";
    let (source, line) = with_invocation(definition, "def_say!(say);");
    assert_eq!(expand_owner_macro_at(&source, line), None);
}
