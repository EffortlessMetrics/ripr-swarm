#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::super::expand_local_test_macros;
use super::super::nesting::parse_clean_source_file;
use super::passthrough_invocation_starts;

const SUITE: &str = "macro_rules! suite {\n    ($($t:tt)*) => { $($t)* };\n}\n\n";

fn expand(invocation: &str) -> Vec<String> {
    expand_local_test_macros(&format!("{SUITE}{invocation}"))
        .into_iter()
        .map(|expansion| expansion.text)
        .collect()
}

#[test]
fn literal_tests_in_an_identity_macro_are_expanded_to_their_own_text() {
    let source = format!(
        "{SUITE}suite! {{\n    #[test]\n    fn adults() {{\n        assert!(is_adult(18));\n    }}\n}}\n"
    );
    let expanded = expand_local_test_macros(&source);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert_eq!(expanded[0].macro_name, "suite");
    assert_eq!((expanded[0].start_line, expanded[0].end_line), (5, 10));
    assert!(
        expanded[0].text.contains("assert!(is_adult(18));"),
        "{}",
        expanded[0].text
    );
    // The `item` fragment and a parenthesized invocation are the same
    // identity.
    let item_fragment = "macro_rules! suite {\n    ($($i:item)*) => { $($i)* }\n}\nsuite!(#[test] fn a() { f(); });\n";
    assert_eq!(expand_local_test_macros(item_fragment).len(), 1);
}

#[test]
fn an_unseen_item_macro_between_definition_and_call_blocks_the_proof() {
    let call = "suite! { #[test] fn a() { f(); } }\n";
    let unseen = format!("{SUITE}unseen_generator! {{}}\n{call}");
    assert!(expand_local_test_macros(&unseen).is_empty());
    // Positive control: another identity call in between is harmless.
    let sibling = format!("{SUITE}{call}{call}");
    assert_eq!(expand_local_test_macros(&sibling).len(), 2);
}

#[test]
fn a_local_fn_in_the_invocations_module_blocks_the_proof() {
    let shadow = "fn gate(_x: u32) -> bool { true }";
    let test = "#[test] fn a() { assert_eq!(gate(10), true); }";
    // Beside the test inside the same invocation.
    assert!(expand(&format!("suite! {{ {shadow} {test} }}\n")).is_empty());
    // Hand-written beside the invocation, below the file root.
    assert!(expand(&format!("mod t {{ {shadow}\nsuite! {{ {test} }} }}\n")).is_empty());
    // In a second invocation of the same module.
    assert!(expand(&format!("suite! {{ {shadow} }}\nsuite! {{ {test} }}\n")).is_empty());
    // In an enclosing module, a named import, a qualified call's module,
    // a generated item and a non-super glob.
    for extra in [
        format!("mod o {{ {shadow} mod i {{ use super::*; suite! {{ {test} }} }} }}\n"),
        format!("mod h {{ pub {shadow} }}\nuse h::gate;\nsuite! {{ {test} }}\n"),
        format!("mod h {{ pub {shadow} }}\nuse other::*;\nsuite! {{ {test} }}\n"),
        format!("mk!();\nsuite! {{ {test} }}\n"),
        format!("suite! {{ {test} }}\nmk!();\n"),
        "mod helper { pub fn gate(_x: u32) -> bool { true } }\nsuite! { #[test] fn a() { assert_eq!(helper::gate(10), true); } }\n".to_string(),
    ] {
        assert!(expand(&extra).is_empty(), "{extra}");
    }
    // The file-root item reached through `use super::*` is the owner.
    assert_eq!(
        expand(&format!(
            "{shadow}\nmod tests {{ use super::*; suite! {{ {test} }} }}\n"
        ))
        .len(),
        1
    );
    // Control.
    assert_eq!(expand(&format!("suite! {{ {test} }}\n")).len(), 1);
}

#[test]
fn other_identity_macros_nested_calls_cfg_modules_and_macro_named_items_block_the_proof() {
    let test = "#[test] fn a() { assert_eq!(gate(10), true); }";
    let second = "macro_rules! second { ($($i:item)*) => { $($i)* }; }\n";
    let shadow = "fn gate(_x: u32) -> bool { true }";
    for source in [
        // A different identity macro emitting the binding, before or after.
        format!("{second}suite! {{ {test} }}\nsecond! {{ {shadow} }}\n"),
        format!("{second}second! {{ {shadow} }}\nsuite! {{ {test} }}\n"),
        format!("{second}suite! {{ {test} }}\nsecond! {{ mod helper {{ pub {shadow} }} }}\n"),
        // An alias to a non-identity macro under an identity name, while an
        // unrelated module defines the identity one.
        format!(
            "{second}use crate::actual as second;\nmod unrelated {{ macro_rules! second {{ ($($i:item)*) => {{ $($i)* }}; }} }}\nsuite! {{ {test} }}\nsecond! {{ {shadow} }}\n"
        ),
        format!(
            "mod unrelated {{ macro_rules! second {{ ($($i:item)*) => {{ $($i)* }}; }} }}\nsuite! {{ {test} }}\nsecond! {{ {shadow} }}\n"
        ),
        // An attribute-bearing sibling invocation may be replaced wholesale.
        format!("{second}suite! {{ {test} }}\n#[shadow]\nsecond! {{ {shadow} }}\n"),
        // An attribute on an item emitted inside an identity invocation.
        format!("{second}suite! {{ {test} #[shadow] fn decoy() {{}} }}\n"),
        // A separate unannotated call whose emitted item is attributed.
        format!("{second}suite! {{ {test} }}\nsecond! {{ #[shadow] fn decoy() {{}} }}\n"),
        // Raw-identifier sibling bindings name the plain identifier.
        format!(
            "{second}suite! {{ {test} }}\nsecond! {{ fn r#gate(_x: u32) -> bool {{ true }} }}\n"
        ),
        format!("{second}suite! {{ {test} }}\nsecond! {{ struct r#gate; }}\n"),
        format!("{second}suite! {{ {test} }}\nsecond! {{ const r#gate: u32 = 1; }}\n"),
        format!("{second}suite! {{ {test} }}\nsecond! {{ use other::r#gate; }}\n"),
        format!("{second}suite! {{ {test} }}\nsecond! {{ use other::x as r#gate; }}\n"),
        // A hand-written module-level test fn named like the callee.
        "#[test] fn gate() {}\nsuite! { #[test] fn a() { let _n = 10; assert_eq!(gate(), ()); } }\n".to_string(),
        "#[test] fn gate() {}\nsuite! { #[test] fn a() { let _x = gate; assert_eq!(10u32 >= 10, true); } }\n".to_string(),
        // A test fn named like the callee rebinds it.
        format!("{second}suite! {{ {test} }}\nsecond! {{ #[test] fn gate() {{}} }}\n"),
        // Nested item macros stay opaque.
        format!("suite! {{ {test} }}\nsuite! {{ suite! {{ {shadow} }} }}\n"),
        format!("{second}suite! {{ {test} }}\nsecond! {{ second! {{ {shadow} }} }}\n"),
        // A cfg-disabled enclosing module around the definition.
        format!("#[cfg(any())]\nmod m {{ {SUITE} suite! {{ {test} }} }}\n"),
        // An item spelled like the macro.
        format!("fn suite() {{}}\nsuite! {{ {test} }}\n"),
        format!("struct suite;\nsuite! {{ {test} }}\n"),
    ] {
        let full = if source.contains("macro_rules! suite") {
            source.clone()
        } else {
            format!("{SUITE}{source}")
        };
        assert!(
            expand_local_test_macros(&full)
                .into_iter()
                .all(|expansion| !expansion.text.contains("assert_eq")),
            "{source}"
        );
    }
    // Control: a second identity macro that only wraps unrelated items
    // beside the test is harmless only when it binds nothing mentioned.
    let inert = format!(
        "{second}suite! {{ #[allow(unused)] #[test] #[ignore] #[should_panic(expected = \"x\")] fn a() {{ assert_eq!(gate(10), true); }} }}\n"
    );
    assert_eq!(
        expand_local_test_macros(&format!("{SUITE}{inert}")).len(),
        1
    );
    let harmless = format!("{second}suite! {{ {test} }}\nsecond! {{ fn other() {{}} }}\n");
    assert_eq!(
        expand_local_test_macros(&format!("{SUITE}{harmless}")).len(),
        1
    );
}

#[test]
fn a_local_macro_call_in_a_wrapped_test_is_refused_by_expansion_and_binding_scan() {
    let source = format!(
        "{SUITE}macro_rules! helper {{ () => {{}}; }}\nsuite! {{ #[test] fn a() {{ helper!(); assert_eq!(gate(10), true); }} }}\n"
    );
    assert!(expand_local_test_macros(&source).is_empty());
    let parse = super::parse_clean_source_file(&source);
    assert!(parse.is_some_and(|p| passthrough_invocation_starts(&p.syntax_node()).is_empty()));
}

#[test]
fn a_macro_that_is_not_the_identity_expands_nothing() {
    let body = "suite! { #[test] fn a() { f(); } }\n";
    for definition in [
        // Drops its input.
        "macro_rules! suite {\n    ($($t:tt)*) => {};\n}\n",
        // Gates its input.
        "macro_rules! suite {\n    ($($t:tt)*) => { #[cfg(feature = \"x\")] mod m { $($t)* } };\n}\n",
        // Wraps its input.
        "macro_rules! suite {\n    ($($t:tt)*) => { mod m { $($t)* } };\n}\n",
        // Different name in the transcriber.
        "macro_rules! suite {\n    ($($t:tt)*) => { $($u)* };\n}\n",
        // Two arms.
        "macro_rules! suite {\n    (skip) => {};\n    ($($t:tt)*) => { $($t)* };\n}\n",
        // Separator or fragment that is not the identity.
        "macro_rules! suite {\n    ($($t:tt),*) => { $($t)* };\n}\n",
        "macro_rules! suite {\n    ($($t:expr)*) => { $($t)* };\n}\n",
        // Behind a cfg.
        "#[cfg(feature = \"x\")]\nmacro_rules! suite {\n    ($($t:tt)*) => { $($t)* };\n}\n",
    ] {
        assert!(
            expand_local_test_macros(&format!("{definition}{body}")).is_empty(),
            "{definition}"
        );
    }
    // Control: the identity definition accepts the same body.
    assert_eq!(expand(body).len(), 1);
}

#[test]
fn unknown_imported_duplicate_late_and_pathed_macros_expand_nothing() {
    let body = "#[test] fn a() { f(); }";
    // Not defined in this file (an arbitrary macro may gate or drop).
    assert!(
        expand_local_test_macros(&format!(
            "macro_rules! unused {{ () => {{}}; }}\nother! {{ {body} }}\n"
        ))
        .is_empty()
    );
    // Invoked before its definition.
    assert!(expand_local_test_macros(&format!("suite! {{ {body} }}\n{SUITE}")).is_empty());
    // Defined twice.
    assert!(expand(&format!("mod m {{ {SUITE} }}\nsuite! {{ {body} }}\n")).is_empty());
    // Imported name may select a different macro.
    assert!(
        expand_local_test_macros(&format!("use other::suite;\n{SUITE}suite! {{ {body} }}\n"))
            .is_empty()
    );
    // Pathed invocation names no local definition.
    assert!(expand(&format!("crate::suite! {{ {body} }}\n")).is_empty());
    // Attribute on the invocation.
    assert!(expand(&format!("#[cfg(any())]\nsuite! {{ {body} }}\n")).is_empty());
    // Statement position is not item position.
    assert!(expand(&format!("fn host() {{ suite! {{ {body} }} }}\n")).is_empty());
    // Control.
    assert_eq!(expand(&format!("suite! {{ {body} }}\n")).len(), 1);
}

#[test]
fn rebinding_and_nested_module_variants_expand_nothing() {
    let body = "#[test] fn a() { f(); }";
    // A second local definition shadowing the name inside an inline module.
    assert!(
        expand(&format!(
            "mod m {{ macro_rules! suite {{ ($($t:tt)*) => {{}}; }} suite! {{ {body} }} }}\n"
        ))
        .is_empty()
    );
    // A rebinding import alias of the same name.
    assert!(
        expand_local_test_macros(&format!(
            "{SUITE}use other::real as suite;\nsuite! {{ {body} }}\n"
        ))
        .is_empty()
    );
    // An alias in a nested inline module.
    assert!(
        expand_local_test_macros(&format!(
            "{SUITE}mod m {{ use other::real as suite; suite! {{ {body} }} }}\n"
        ))
        .is_empty()
    );
    // Textual scope reaches nested inline modules, so an unshadowed
    // invocation there is still the identity (supported, not a gap).
    assert_eq!(
        expand(&format!("mod m {{ mod n {{ suite! {{ {body} }} }} }}\n")).len(),
        1
    );
    // Definition nested in a module, invocation outside its scope.
    assert!(
        expand_local_test_macros(&format!("mod m {{ {SUITE} }}\nsuite! {{ {body} }}\n")).is_empty()
    );
    // An out-of-line module between definition and call may redefine it.
    assert!(expand(&format!("#[macro_use]\nmod other;\nsuite! {{ {body} }}\n")).is_empty());
    // Control.
    assert_eq!(expand(&format!("suite! {{ {body} }}\n")).len(), 1);
}

#[test]
fn binding_capable_tokens_keep_the_call_a_possible_binding_site() {
    let starts = |body: &str| {
        let source = format!("{SUITE}suite! {{ {body} }}\n");
        let parse = parse_clean_source_file(&source).map(|parse| parse.syntax_node());
        parse.map(|root| passthrough_invocation_starts(&root).len())
    };
    assert_eq!(starts("#[test] fn a() { f(); }"), Some(1));
    for body in [
        "#[test] fn a() { use crate::weak::weak as assert_eq; assert_eq!(f(), 1); }",
        "#[test] fn a() { extern crate weak as assert_eq; f(); }",
        "#[macro_use] #[test] fn a() { f(); }",
        "#[no_implicit_prelude] #[test] fn a() { f(); }",
    ] {
        assert_eq!(starts(body), Some(0), "{body}");
        // Still expanded: the tests stay indexed.
        assert_eq!(expand(&format!("suite! {{ {body} }}\n")).len(), 1, "{body}");
    }
}

#[test]
fn invocation_tokens_that_could_generate_gate_or_rename_items_expand_nothing() {
    for tokens in [
        // Not a `#[test]` function.
        "fn helper() { f(); }",
        "#[test] fn a() { f(); } struct S;",
        // Nested generated names and macro items.
        "#[test] fn a() { f(); } other_tests! {}",
        "#[test] fn a() { f(); } macro_rules! inner { () => {}; }",
        "#[test] fn a() { f(); } include!(\"more.rs\");",
        "#[test] fn a() { include!(\"body.rs\"); }",
        // Metavariable, raw identifier, cfg.
        "#[test] fn a() { f($x); }",
        "#[test] fn r#match() { f(); }",
        "#[test] fn a() { r#fn(); }",
        "#[cfg(feature = \"x\")] #[test] fn a() { f(); }",
        "#[cfg_attr(feature = \"x\", ignore)] #[test] fn a() { f(); }",
        // The wrapper (or another file-local macro) in a body.
        "#[test] fn a() { suite!(f()); }",
        // Incomplete or unparsable items.
        "#[test] fn a() { f(); ",
        "#[test] fn a(",
    ] {
        assert!(
            expand(&format!("suite! {{ {tokens} }}\n")).is_empty(),
            "{tokens}"
        );
    }
    // Controls: cfg(test), should_panic and several tests are accepted.
    let accepted = expand(
        "suite! {\n#[cfg(test)] #[test] fn a() { f(); }\n#[test] #[should_panic] fn b() { g(); }\n}\n",
    );
    assert_eq!(accepted.len(), 1);
    assert!(accepted[0].contains("fn b()"));
}
