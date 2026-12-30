#![cfg(not(ripr_lib_test_skip = "analysis::classify::macro_item_names"))]
use super::{
    MacroSites, file_has_non_local_defining_macro_invocation, macro_may_define_item_named,
};

const SHADOW: &str =
    "macro_rules! fake {\n    () => {\n        fn suit_color(_s: char) -> u8 { 1 }\n    };\n}\n";

#[test]
fn an_invoked_local_macro_declaring_the_name_may_define_it() {
    assert!(macro_may_define_item_named(
        &format!("{SHADOW}fake!();\n"),
        "suit_color"
    ));
    // Statement position inside a test body.
    assert!(macro_may_define_item_named(
        &format!("{SHADOW}#[test]\nfn t() {{\n    fake!();\n}}\n"),
        "suit_color"
    ));
}

#[test]
fn a_defined_but_uninvoked_or_unrelated_macro_defines_nothing() {
    assert!(!macro_may_define_item_named(SHADOW, "suit_color"));
    assert!(!macro_may_define_item_named(
        &format!("{SHADOW}fake!();\n"),
        "other_name"
    ));
    // A macro that only calls the name defines nothing.
    let calls = "macro_rules! check {\n    ($x:expr) => { assert_eq!(suit_color($x), 1) };\n}\n#[test]\nfn t() {\n    check!('S');\n}\n";
    assert!(!macro_may_define_item_named(calls, "suit_color"));
}

#[test]
fn a_fragment_binder_defines_the_name_the_invocation_passes() {
    let source =
        "macro_rules! make {\n    ($n:ident) => { fn $n() -> u8 { 1 } };\n}\nmake!(suit_color);\n";
    assert!(macro_may_define_item_named(source, "suit_color"));
    assert!(!macro_may_define_item_named(source, "other_name"));
}

#[test]
fn a_std_expression_macro_mentioning_the_name_defines_nothing() {
    // A body fragment parses its statement macros at item position.
    assert!(!macro_may_define_item_named(
        "assert!(entry(9));\n",
        "entry"
    ));
    assert!(macro_may_define_item_named("emit!(entry);\n", "entry"));
    assert!(macro_may_define_item_named("emit!(entry, u8);\n", "entry"));
    // #8467: `fn name(..)` in the arguments declares the name even
    // though `(` follows it; a call to it or a longer name does not.
    for source in [
        "emit!(fn entry() {});\n",
        "emit!(fn entry(x: u8) -> u8 { x });\n",
        "emit!(#[inline] fn entry() {});\n",
        "emit!(pub static mut entry: u8 = 0);\n",
    ] {
        assert!(macro_may_define_item_named(source, "entry"), "{source}");
    }
    for source in [
        "emit!(fn entry_other() {});\n",
        "emit!(prefn entry(1));\n",
        "emit!(entry(fn));\n",
    ] {
        assert!(!macro_may_define_item_named(source, "entry"), "{source}");
    }
    // Item-position property macros that call the owner inside their
    // body bind nothing.
    for source in [
        "proptest! {\n    #[test]\n    fn t(x in 0..9u32) { assert_eq!(entry(x), 1); }\n}\n",
        "quickcheck! { fn t(x: u32) -> bool { entry(x) == 1 } }\n",
        "thread_local! { static CACHE: u32 = entry(1); }\n",
        "emit!(entry(1));\n",
    ] {
        assert!(!macro_may_define_item_named(source, "entry"), "{source}");
    }
}

#[test]
fn an_external_item_macro_defines_the_name_only_through_its_arguments() {
    assert!(macro_may_define_item_named(
        "other::emit!(suit_color);\n",
        "suit_color"
    ));
    assert!(!macro_may_define_item_named(
        "proptest::proptest! { fn cases(x in 0..1) {} }\n",
        "suit_color"
    ));
    // Expression-position assertions mention the name without defining it.
    assert!(!macro_may_define_item_named(
        "#[test]\nfn t() {\n    assert_eq!(suit_color('S'), 1);\n}\n",
        "suit_color"
    ));
}

#[test]
fn a_non_local_item_macro_without_the_name_in_its_arguments_refuses_anyway() {
    assert!(file_has_non_local_defining_macro_invocation(
        "other::make_unit!();\n"
    ));
    assert!(!file_has_non_local_defining_macro_invocation(
        "macro_rules! make_unit { () => {}; }\nmake_unit!();\n"
    ));
    assert!(!file_has_non_local_defining_macro_invocation(
        "#[test]\nfn t() { assert_eq!(1, 1); }\n"
    ));
    assert!(!file_has_non_local_defining_macro_invocation(
        "#[test]\nfn t() { log::info!(\"x\"); }\n"
    ));
}

#[test]
fn a_qualified_external_item_macro_refuses_with_a_same_named_local_definition() {
    assert!(file_has_non_local_defining_macro_invocation(
        "macro_rules! reexport_max { () => {}; }\ndependency::reexport_max!();\n"
    ));
}

#[test]
fn authored_spec_confirm_fixture_has_no_non_local_item_macro_refusal_input() {
    let src = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/rust-verdict-corpus/subjects/authored-spec-confirm/src/lib.rs.txt"
    ));
    assert!(
        !file_has_non_local_defining_macro_invocation(src),
        "unexpected #7160 refusal trigger in authored-spec-confirm"
    );
}

#[test]
fn an_item_spelled_in_external_macro_arguments_defines_the_name() {
    for source in [
        "emit!(fn name() {});\n",
        "emit!(fn name(x: u8) -> u8 { x });\n",
        "emit!(#[inline] fn name() {});\n",
        "emit!(pub const fn name() {});\n",
    ] {
        assert!(macro_may_define_item_named(source, "name"), "{source}");
    }
    // Controls: a call, a method call and another item's name bind nothing.
    for source in [
        "emit!(name());\n",
        "emit!(other.name());\n",
        "emit!(fn other() { name() });\n",
        "emit!(x::name());\n",
        "emit!(inner::name);\n",
        "emit!((name, x));\n",
    ] {
        assert!(!macro_may_define_item_named(source, "name"), "{source}");
    }
}

#[test]
fn a_passthrough_local_macro_defines_the_item_its_caller_spells() {
    let tt = "macro_rules! emit {\n    ($($t:tt)*) => { $($t)* };\n}\n";
    assert!(macro_may_define_item_named(
        &format!("{tt}emit!(fn name() {{}});\n"),
        "name"
    ));
    let item = "macro_rules! emit {\n    ($i:item) => { $i };\n}\n";
    assert!(macro_may_define_item_named(
        &format!("{item}emit!(fn name() {{}});\n"),
        "name"
    ));
}

#[test]
fn a_passthrough_macro_needs_a_spelled_item_and_a_forwarding_transcriber() {
    let tt = "macro_rules! emit {\n    ($($t:tt)*) => { $($t)* };\n}\n";
    assert!(!macro_may_define_item_named(
        &format!("{tt}emit!(fn other() {{}});\n"),
        "name"
    ));
    assert!(!macro_may_define_item_named(
        &format!("{tt}emit!(fn other() {{ name() }});\n"),
        "name"
    ));
    // A `:tt` matcher whose transcriber drops the tokens forwards nothing.
    let dropped = "macro_rules! emit {\n    ($($t:tt)*) => { const _: () = (); };\n}\n";
    assert!(!macro_may_define_item_named(
        &format!("{dropped}emit!(fn name() {{}});\n"),
        "name"
    ));
    let fixed = "macro_rules! emit {\n    ($e:expr) => { let _ = $e; };\n}\n";
    assert!(!macro_may_define_item_named(
        &format!("{fixed}emit!(fn name() {{}});\n"),
        "name"
    ));
}

#[test]
fn a_plain_import_inside_an_invoked_macro_defines_the_name() {
    let body =
        |import: &str| format!("macro_rules! fake {{\n    () => {{ {import} }};\n}}\nfake!();\n");
    for import in ["use other::name;", "use other::{a, name};", "use name;"] {
        assert!(
            macro_may_define_item_named(&body(import), "name"),
            "{import}"
        );
    }
    // Controls: a rename binds the new name; a mid-path segment binds the
    // leaf; a differently named import binds nothing.
    for import in [
        "use other::name as x;",
        "use name::leaf;",
        "use other::thing;",
    ] {
        assert!(
            !macro_may_define_item_named(&body(import), "name"),
            "{import}"
        );
    }
}

#[test]
fn a_name_nested_in_an_inner_macro_call_is_still_a_bare_argument() {
    for source in [
        "outer!(inner!(name));\n",
        "outer!(a, inner![name, u8]);\n",
        "outer!(inner!(deeper!(name)));\n",
        "outer!(inner!{ name });\n",
        "outer!(path::inner!(name));\n",
    ] {
        assert!(macro_may_define_item_named(source, "name"), "{source}");
    }
    // Controls: a call or a plain braced body nested in the inner macro
    // still binds nothing.
    for source in [
        "outer!(inner!(name()));\n",
        "outer!(inner!({ name(1) }));\n",
        "outer!((name));\n",
    ] {
        assert!(!macro_may_define_item_named(source, "name"), "{source}");
    }
}

// #8467 finding 3.
#[test]
fn a_statement_position_external_macro_spelling_the_item_may_define_it() {
    let body = |statement: &str| format!("#[test]\nfn t() {{\n    {statement}\n}}\n");
    for statement in [
        "emit!(fn name() {});",
        "other::emit!(fn name(x: u8) -> u8 { x });",
        "emit!(static mut name: u8 = 0);",
    ] {
        assert!(
            macro_may_define_item_named(&body(statement), "name"),
            "{statement}"
        );
    }
    // Controls: a call, a bare mention, another item's name and a std
    // expression macro spelling the item declare nothing.
    for statement in [
        "emit!(name(1));",
        "emit!(name);",
        "emit!(fn other() { name() });",
        "emit!(fn name_total() {});",
        "assert!(name(1));",
        "stringify!(fn name() {});",
        "let _ = emit!(fn name() {});",
    ] {
        assert!(
            !macro_may_define_item_named(&body(statement), "name"),
            "{statement}"
        );
    }
}

// #8467 finding 7.
#[test]
fn a_std_literal_macro_defines_nothing_and_include_stays_unread() {
    // A body fragment parses its statement macros at item position.
    for source in [
        "stringify!(entry);\n",
        "concat!(entry);\n",
        "cfg!(entry);\n",
        "env!(entry);\n",
        "option_env!(entry);\n",
        "include_str!(entry);\n",
        "include_bytes!(entry);\n",
        "line!(entry);\n",
        "file!(entry);\n",
        "column!(entry);\n",
        "module_path!(entry);\n",
    ] {
        assert!(!macro_may_define_item_named(source, "entry"), "{source}");
        assert!(
            !file_has_non_local_defining_macro_invocation(source),
            "{source}"
        );
    }
    // Controls: a non-std macro in the same position may define it, and
    // `include!` expands to the included file's items.
    assert!(macro_may_define_item_named("emit!(entry);\n", "entry"));
    assert!(macro_may_define_item_named("include!(entry);\n", "entry"));
    assert!(file_has_non_local_defining_macro_invocation(
        "include!(\"generated.rs\");\n"
    ));
}

fn take_scans() -> usize {
    super::SCAN_COUNT.with(|count| count.replace(0))
}

// #9217: skip the parse when the exact answer is already known.
#[test]
fn a_source_without_bang_never_scans() {
    take_scans();
    // Name is present so a name-only prefilter would still scan.
    assert!(!macro_may_define_item_named(
        "fn entry(x: u8) -> u8 { x }\nfn t() { entry(1); }\n",
        "entry"
    ));
    assert_eq!(take_scans(), 0);
}

#[test]
fn an_absent_name_without_macro_rules_never_scans() {
    take_scans();
    // The source has `!`, so a bang-only prefilter would still scan.
    assert!(!macro_may_define_item_named("emit!(other);\n", "entry"));
    assert!(!macro_may_define_item_named("emit!(other);\n", "r#entry"));
    assert_eq!(take_scans(), 0);
}

#[test]
fn a_present_name_still_scans_and_may_define() {
    take_scans();
    assert!(macro_may_define_item_named("emit!(entry);\n", "entry"));
    assert_eq!(take_scans(), 1);
    assert!(macro_may_define_item_named("emit!(entry);\n", "r#entry"));
    assert_eq!(take_scans(), 1);
}

#[test]
fn an_unparsed_macro_rules_file_still_scans_when_the_name_is_absent() {
    take_scans();
    // Parse errors keep the undecided `macro_rules!` answer even when the
    // queried name never appears.
    let source = "fn { macro_rules! fake { () => {} }\n";
    assert!(macro_may_define_item_named(source, "entry"));
    assert!(take_scans() >= 1);
}

/// #9478: the generated owner's own invocation is skipped, and only it.
#[test]
fn may_define_beside_skips_only_the_named_invocation() {
    let definition = "macro_rules! def_add {\n    ($name:ident, $n:expr) => {\n        pub fn $name(x: u32) -> u32 {\n            x + $n\n        }\n    };\n}\n";
    let source = format!("{definition}def_add!(add_five, 5);\n");
    let own = u32::try_from(definition.len()).ok();
    let sites = MacroSites::scan(&source);
    assert!(sites.may_define("add_five"));
    assert!(!sites.may_define_beside("add_five", own));
    // A second invocation of the name still defines it beside the owner's.
    let twin = format!("{source}mod tests {{\n    def_add!(add_five, 6);\n}}\n");
    assert!(MacroSites::scan(&twin).may_define_beside("add_five", own));
    // Another offset skips nothing.
    assert!(sites.may_define_beside("add_five", own.map(|at| at + 1)));
}
