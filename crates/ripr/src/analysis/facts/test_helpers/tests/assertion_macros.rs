// #9122: same-file `macro_rules!` assertion wrappers.
use super::{assertion_texts, index_for, index_for_files, test_named};
use crate::analysis::facts::{RustIndex, TestFact};
use crate::domain::OracleStrength;
use std::error::Error;

const GATE: &str = "pub fn gate(x: u32) -> bool {\n    x > 10\n}\n\n";

fn strengths(index: &RustIndex, name: &str) -> Result<Vec<OracleStrength>, Box<dyn Error>> {
    let test: &TestFact = test_named(index, name)?;
    Ok(test
        .assertions
        .iter()
        .map(|assertion| assertion.strength.clone())
        .collect())
}

fn module_with(definition: &str, test_body: &str) -> String {
    format!(
        "{GATE}#[cfg(test)]\nmod tests {{\n    use super::*;\n    {definition}\n\n    #[test]\n    fn probe() {{\n        {test_body}\n    }}\n}}\n"
    )
}

#[test]
fn exactly_expandable_local_assertion_macro_earns_the_expanded_assertions_grade()
-> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "macro_rules! assert_gate {\n        ($x:expr, $want:expr) => {{\n            assert_eq!(gate($x), $want);\n        }};\n    }",
        "assert_gate!(11, true);",
    ))?;

    let test = test_named(&index, "probe")?;

    assert_eq!(test.assertions.len(), 1, "{:?}", assertion_texts(test));
    assert_eq!(test.assertions[0].text, "assert_eq!(gate(11), true);");
    assert_eq!(strengths(&index, "probe")?, vec![OracleStrength::Strong]);
    assert!(
        test.body.contains("assert_eq!(gate(11), true);"),
        "the body now reads the expansion: {}",
        test.body
    );
    Ok(())
}

#[test]
fn local_assertion_macro_that_does_not_expand_exactly_stays_capped_at_unknown()
-> Result<(), Box<dyn Error>> {
    for (shape, definition, call) in [
        (
            "several arms",
            "($x:expr) => {{ assert_eq!(gate($x), true); }};\n        ($x:expr, $want:expr) => {{ assert_eq!(gate($x), $want); }};",
            "assert_gate!(11);",
        ),
        (
            "a non-expr fragment",
            "($x:literal) => {{ assert_eq!(gate($x), true); }};",
            "assert_gate!(11);",
        ),
        (
            "more than the assertion in the transcriber",
            "($x:expr) => {{ let y = 1; assert_eq!(gate($x), y); }};",
            "assert_gate!(11);",
        ),
        (
            "a transcriber that spans lines",
            "($x:expr) => {{ assert_eq!(\n            gate($x),\n            true\n        ); }};",
            "assert_gate!(11);",
        ),
        (
            "a call that spans lines",
            "($x:expr) => {{ assert_eq!(gate($x), true); }};",
            "assert_gate!(\n            11\n        );",
        ),
        (
            "a tautology after substitution",
            "($x:expr, $y:expr) => {{ assert_eq!($x, $y); }};",
            "assert_gate!(gate(11), gate(11));",
        ),
        (
            "a call the transcriber makes with its own input",
            "($want:expr) => { assert_eq!(gate(5), $want); };",
            "assert_gate!(true);",
        ),
        (
            "a call under a capitalised name",
            "($want:expr) => { assert_eq!(Gate(5), $want); };",
            "assert_gate!(true);",
        ),
        (
            "a call whose input is only partly the call site's",
            "($x:expr) => { assert_eq!(gate(5, $x), true); };",
            "assert_gate!(11);",
        ),
        (
            "a call on a value the call site does not supply",
            "($want:expr) => { assert_eq!(vec![gate(5)].len(), $want); };",
            "assert_gate!(1);",
        ),
    ] {
        let index = index_for(&module_with(
            &format!("macro_rules! assert_gate {{\n        {definition}\n    }}"),
            call,
        ))?;
        assert_eq!(
            strengths(&index, "probe")?,
            vec![OracleStrength::Unknown],
            "{shape}"
        );
    }
    Ok(())
}

/// The call site's own inputs stay read: a call whose every argument holds a
/// fragment, a method on a fragment and the std constructors expand.
#[test]
fn a_transcriber_call_fed_by_the_call_site_expands() -> Result<(), Box<dyn Error>> {
    for (shape, definition, call) in [
        (
            "a call on a fragment",
            "($x:expr, $want:expr) => { assert_eq!(gate($x + 1), $want); };",
            "assert_gate!(10, true);",
        ),
        (
            "a constructor around a fragment call",
            "($x:expr, $want:expr) => { assert_eq!(Some(gate($x)), $want); };",
            "assert_gate!(11, Some(true));",
        ),
        (
            "a method on a fragment",
            "($x:expr, $want:expr) => { assert_eq!($x.len(), $want); };",
            "assert_gate!(items, 3);",
        ),
    ] {
        let index = index_for(&module_with(
            &format!("macro_rules! assert_gate {{\n        {definition}\n    }}"),
            call,
        ))?;
        assert_ne!(
            strengths(&index, "probe")?,
            vec![OracleStrength::Unknown],
            "{shape}"
        );
    }
    Ok(())
}

#[test]
fn expansion_wraps_compound_arguments() -> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "macro_rules! assert_gate {\n        ($x:expr, $want:expr) => { assert_eq!(gate($x), $want); };\n    }",
        "assert_gate!(a + b, true);",
    ))?;
    assert_eq!(
        assertion_texts(test_named(&index, "probe")?),
        vec!["assert_eq!(gate((a + b)), true);"]
    );
    Ok(())
}

#[test]
fn local_macros_without_assertion_evidence_grant_nothing() -> Result<(), Box<dyn Error>> {
    for (shape, definition, call) in [
        (
            "only logs",
            "($x:expr) => {{ println!(\"{}\", gate($x)); }};",
            "assert_gate!(3);",
        ),
        (
            "assertion only in a string and a comment",
            "($x:expr) => {{ // assert_eq!(gate($x), true);\n let _ = \"assert_eq!(1, 1)\"; }};",
            "assert_gate!(3);",
        ),
        (
            "one arm without evidence",
            "(1) => {{ assert_eq!(gate(1), true); }};\n        ($x:expr) => {{ let _ = gate($x); }};",
            "assert_gate!(3);",
        ),
        (
            "panic with no condition",
            "($x:expr) => {{ let _ = gate($x); panic!(\"always\"); }};",
            "assert_gate!(3);",
        ),
        (
            "hand-rolled panic check stays the opaque macro limit",
            "($x:expr) => {{ if gate($x) { panic!(\"open\"); } }};",
            "assert_gate!(3);",
        ),
        (
            "call inside a closure",
            "($x:expr) => {{ assert_eq!(gate($x), true); }};",
            "let run = || assert_gate!(11); run();",
        ),
        (
            "call under a branch",
            "($x:expr) => {{ assert_eq!(gate($x), true); }};",
            "if gate(1) { assert_gate!(11); }",
        ),
    ] {
        let index = index_for(&module_with(
            &format!("macro_rules! assert_gate {{\n        {definition}\n    }}"),
            call,
        ))?;
        let test = test_named(&index, "probe")?;
        assert!(
            test.assertions.is_empty(),
            "{shape}: {:?}",
            assertion_texts(test)
        );
    }
    Ok(())
}

#[test]
fn local_assertion_macro_outside_the_tests_file_or_shadowed_grants_nothing()
-> Result<(), Box<dyn Error>> {
    let definition = "macro_rules! assert_gate {\n    ($x:expr, $want:expr) => { assert_eq!(gate($x), $want); };\n}\n";
    // Defined in another file: the call cannot be attributed.
    let index = index_for_files(&[
        ("src/lib.rs", &module_with("", "assert_gate!(11, true);")),
        ("src/macros.rs", definition),
    ])?;
    assert!(test_named(&index, "probe")?.assertions.is_empty());
    // A `use` in the test may import a different macro of that name.
    let index = index_for(&module_with(
        definition,
        "use other::*;\n        assert_gate!(11, true);",
    ))?;
    assert!(test_named(&index, "probe")?.assertions.is_empty());
    Ok(())
}

#[test]
fn local_macro_reusing_a_recognized_assertion_name_keeps_the_recognized_grade()
-> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "macro_rules! assert_matches {\n        ($e:expr, $p:pat) => { assert!(matches!($e, $p)); };\n    }",
        "assert_matches!(gate(11), true);",
    ))?;

    let test = test_named(&index, "probe")?;

    assert_eq!(test.assertions.len(), 1, "{:?}", assertion_texts(test));
    assert_eq!(
        test.assertions[0].text, "assert_matches!(gate(11), true);",
        "the ordinary extractor's fact stands; no wrapper fact is added"
    );
    Ok(())
}

#[test]
fn unattributable_local_macros_grant_nothing() -> Result<(), Box<dyn Error>> {
    for (shape, definition, call) in [
        (
            "assert!(true) tautology",
            "($x:expr) => {{ assert!(true); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "assert_eq!(1, 1) tautology",
            "($x:expr) => {{ assert_eq!(1, 1); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment compared with itself",
            "($x:expr) => {{ assert_eq!($x, $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "assertion over no fragment of the arm",
            "($x:expr) => {{ assert_eq!(gate(11), true); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "one arm attributes, another asserts a constant",
            "(1) => {{ assert!(true); }};\n        ($x:expr) => {{ assert_eq!(gate($x), true); }};",
            "assert_gate!(3);",
        ),
        (
            "message argument carries the fragment, condition is constant",
            "($x:expr) => {{ assert!(true, \"{}\", $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "constant disjunction with a message fragment",
            "($x:expr) => {{ assert!(false || true, \"{}\", $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment or true",
            "($x:expr) => {{ assert!($x || true); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "true or fragment",
            "($x:expr) => {{ assert!(true || $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment equals itself",
            "($x:expr) => {{ assert!($x == $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment equals its own clone",
            "($x:expr) => {{ assert_eq!($x.clone(), $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "equal literals with a message fragment",
            "($x:expr) => {{ assert_eq!(1, 1, \"{}\", $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment only in the diagnostic message",
            "($x:expr) => {{ assert_eq!(gate(11), true, \"{}\", $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "fragment only in the assert! message",
            "($x:expr) => {{ assert!(gate(11), \"{}\", $x); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "parenthesized constant disjunction",
            "($x:expr) => {{ assert!((true) || ($x)); }};",
            "assert_gate!(gate(3));",
        ),
        (
            "parenthesized self-comparisons",
            "($x:expr, $y:expr) => {{ assert!(($x == $x) && ($y == $y)); }};",
            "assert_gate!(1, 2);",
        ),
        (
            "turbofish commas are not split",
            "($x:expr) => {{ assert_eq!(gate($x), parse::<A, B>()); }};",
            "assert_gate!(3);",
        ),
        (
            "assertion under a never-true branch",
            "($x:expr) => {{ if false {{ assert_eq!(gate($x), true); }} }};",
            "assert_gate!(3);",
        ),
        (
            "assertion under a loop",
            "($x:expr) => {{ for _ in 0..0 {{ assert_eq!(gate($x), true); }} }};",
            "assert_gate!(3);",
        ),
        (
            "assertion under a match",
            "($x:expr) => {{ match 0 {{ 1 => assert_eq!(gate($x), true), _ => {{}} }} }};",
            "assert_gate!(3);",
        ),
        (
            "assertion inside a closure",
            "($x:expr) => {{ let _f = || assert_eq!(gate($x), true); }};",
            "assert_gate!(3);",
        ),
        (
            "recursive macro",
            "($x:expr) => {{ assert_eq!(gate($x), true); assert_gate!($x); }};",
            "assert_gate!(3);",
        ),
        (
            "no arm takes the call's argument count",
            "($x:expr, $y:expr) => {{ assert_eq!(gate($x), $y); }};",
            "assert_gate!(3);",
        ),
        (
            "matcher binds no fragment",
            "() => {{ assert_eq!(gate(3), true); }};",
            "assert_gate!();",
        ),
    ] {
        let index = index_for(&module_with(
            &format!("macro_rules! assert_gate {{\n        {definition}\n    }}"),
            call,
        ))?;
        let test = test_named(&index, "probe")?;
        assert!(
            test.assertions.is_empty(),
            "{shape}: {:?}",
            assertion_texts(test)
        );
    }
    Ok(())
}

#[test]
fn macro_exported_twice_grants_nothing() -> Result<(), Box<dyn Error>> {
    let definition =
        "macro_rules! assert_gate {\n        ($x:expr) => { assert_eq!(gate($x), true); };\n    }";
    // A second `#[macro_export]` definition of the name makes it ambiguous.
    let index = index_for(&module_with(
        &format!(
            "#[macro_export]\n    {definition}\n    mod other {{\n        #[macro_export]\n        macro_rules! assert_gate {{ ($x:expr) => {{}}; }}\n    }}"
        ),
        "assert_gate!(11);",
    ))?;
    assert!(test_named(&index, "probe")?.assertions.is_empty());
    Ok(())
}

#[test]
fn non_ascii_identifiers_in_an_attributed_macro_are_credited_once() -> Result<(), Box<dyn Error>> {
    for (shape, definition) in [
        (
            "non-ascii identifier in the condition",
            "($x:expr) => {{ assert!($x == résultat); }};",
        ),
        (
            "non-ascii identifier beside a constant disjunction operand",
            "($x:expr) => {{ assert!(gate($x) && résultat == résultat2); }};",
        ),
    ] {
        let index = index_for(&module_with(
            &format!("macro_rules! assert_gate {{\n        {definition}\n    }}"),
            "assert_gate!(11);",
        ))?;
        let test = test_named(&index, "probe")?;
        assert_eq!(test.assertions.len(), 1, "{shape}");
    }
    Ok(())
}

#[test]
fn macro_credit_survives_an_unrelated_assertion_on_the_same_line() -> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "macro_rules! assert_gate {\n        ($x:expr) => { assert_eq!(gate($x), true); };\n    }",
        "assert_gate!(11); assert!(true);",
    ))?;
    let test = test_named(&index, "probe")?;
    assert!(
        test.assertions
            .iter()
            .any(|assertion| assertion.text.starts_with("assert_eq!(gate(11)")),
        "{:?}",
        assertion_texts(test)
    );
    Ok(())
}

#[test]
fn multi_attribute_cfg_gated_macro_grants_nothing() -> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "#[allow(unused_macros)]\n    #[cfg(feature = \"never\")]\n    macro_rules! assert_gate {\n        ($x:expr) => { assert_eq!(gate($x), true); };\n    }",
        "assert_gate!(11);",
    ))?;
    assert!(test_named(&index, "probe")?.assertions.is_empty());
    Ok(())
}

#[test]
fn macro_call_nested_in_a_multiline_helper_call_is_not_credited() -> Result<(), Box<dyn Error>> {
    let index = index_for(&module_with(
        "macro_rules! assert_gate {\n        ($x:expr) => { assert_eq!(gate($x), true); };\n    }",
        "assert_x(\n            assert_gate!(11),\n        );",
    ))?;
    let test = test_named(&index, "probe")?;
    assert!(
        test.assertions
            .iter()
            .all(|assertion| !assertion.text.starts_with("assert_gate!")),
        "{:?}",
        assertion_texts(test)
    );
    Ok(())
}

#[test]
fn view_expands_several_calls_on_one_line_beside_non_ascii_text() -> Result<(), Box<dyn Error>> {
    use super::super::expanded_assertion_view;
    let source = module_with(
        "macro_rules! assert_gate {\n        ($x:expr, $want:expr) => {{ assert_eq!(gate($x), $want); }};\n    }",
        "assert_gate!(11, true); assert_gate!(2, false); // héllo ✓",
    );
    let index = index_for(&source)?;
    let view = expanded_assertion_view(&source, index.tests().iter());
    assert!(
        view.contains("assert_eq!(gate(11), true); assert_eq!(gate(2), false); // héllo ✓"),
        "{view}"
    );
    assert_eq!(view.matches('\n').count(), source.matches('\n').count());
    Ok(())
}

#[test]
fn view_leaves_a_call_the_credit_path_declined_unexpanded() -> Result<(), Box<dyn Error>> {
    use super::super::expanded_assertion_view;
    let definition = "macro_rules! assert_gate {\n        ($x:expr) => {{ assert_eq!(gate($x), true); }};\n    }";
    for (shape, body) in [
        (
            "the same call twice in one body",
            "assert_gate!(11);\n        assert_gate!(11);",
        ),
        (
            "the call text echoed in a comment",
            "assert_gate!(11);\n        // assert_gate!(11);",
        ),
        (
            "a use item in the test body",
            "use std::cmp::max;\n        assert_gate!(11);",
        ),
    ] {
        let source = module_with(definition, body);
        let index = index_for(&source)?;
        let test = test_named(&index, "probe")?;
        assert!(
            test.body.contains("assert_gate!(11)"),
            "{shape}: the credit path rewrote the body"
        );
        let view = expanded_assertion_view(&source, index.tests().iter());
        assert_eq!(
            view.as_ref(),
            source,
            "{shape}: the view expanded a declined call"
        );
    }
    Ok(())
}

#[test]
fn prefixed_argument_is_parenthesized_so_a_receiver_keeps_its_meaning() -> Result<(), Box<dyn Error>>
{
    let index = index_for(&module_with(
        "macro_rules! assert_len {\n        ($x:expr, $want:expr) => { assert_eq!($x.len(), $want); };\n    }",
        "assert_len!(&gate_items, 3);",
    ))?;
    assert_eq!(
        assertion_texts(test_named(&index, "probe")?),
        vec!["assert_eq!((&gate_items).len(), 3);".to_string()]
    );
    Ok(())
}

// #17763: a `macro_rules!` defined inside a test function is read like a
// module-level one, but reaches only its own function's body.
fn local_macro_source(first_body: &str, second_body: &str, module_macro: &str) -> String {
    format!(
        "{GATE}#[cfg(test)]\nmod tests {{\n    use super::*;\n{module_macro}\n    #[test]\n    fn first() {{\n{first_body}\n    }}\n\n    #[test]\n    fn second() {{\n{second_body}\n    }}\n}}\n"
    )
}

const LOCAL_CHECK: &str = "        macro_rules! check {\n            ($x:expr, $want:expr) => {\n                assert_eq!(gate($x), $want);\n            };\n        }";

#[test]
fn function_local_assertion_macro_earns_the_expanded_grade_in_its_own_body()
-> Result<(), Box<dyn Error>> {
    let index = index_for(&local_macro_source(
        &format!("{LOCAL_CHECK}\n        check!(11, true);"),
        "        let _ = gate(1);",
        "",
    ))?;
    assert_eq!(
        strengths(&index, "first")?,
        vec![OracleStrength::Strong],
        "the local macro reads as the module-level one does"
    );
    assert!(test_named(&index, "second")?.assertions.is_empty());
    Ok(())
}

#[test]
fn function_local_macro_does_not_leak_into_a_sibling_test() -> Result<(), Box<dyn Error>> {
    // `second` calls `check!` with none in scope: nothing is read.
    let index = index_for(&local_macro_source(
        &format!("{LOCAL_CHECK}\n        check!(11, true);"),
        "        check!(11, true);",
        "",
    ))?;
    assert_eq!(strengths(&index, "first")?.len(), 1);
    assert!(test_named(&index, "second")?.assertions.is_empty());
    // A quiet module-level macro of the same name beside a local one is
    // ambiguous: neither test is credited.
    let quiet =
        "    macro_rules! check {\n        ($x:expr, $want:expr) => { let _ = gate($x); };\n    }";
    let index = index_for(&local_macro_source(
        &format!("{LOCAL_CHECK}\n        check!(11, true);"),
        "        check!(11, true);",
        quiet,
    ))?;
    assert!(test_named(&index, "first")?.assertions.is_empty());
    assert!(test_named(&index, "second")?.assertions.is_empty());
    Ok(())
}

#[test]
fn same_named_function_local_macros_resolve_per_body() -> Result<(), Box<dyn Error>> {
    let quiet_local = "        macro_rules! check {\n            ($x:expr, $want:expr) => { let _ = gate($x); };\n        }";
    let index = index_for(&local_macro_source(
        &format!("{LOCAL_CHECK}\n        check!(11, true);"),
        &format!("{quiet_local}\n        check!(11, true);"),
        "",
    ))?;
    assert_eq!(strengths(&index, "first")?.len(), 1);
    assert!(test_named(&index, "second")?.assertions.is_empty());
    // A second definition in scope at once shadows the first: not read.
    let index = index_for(&local_macro_source(
        &format!("{LOCAL_CHECK}\n{quiet_local}\n        check!(11, true);"),
        "        let _ = gate(1);",
        "",
    ))?;
    assert!(test_named(&index, "first")?.assertions.is_empty());
    Ok(())
}

#[test]
fn function_local_macro_without_an_assertion_grants_nothing() -> Result<(), Box<dyn Error>> {
    let quiet_local = "        macro_rules! check {\n            ($x:expr, $want:expr) => { let _ = gate($x); };\n        }";
    let index = index_for(&local_macro_source(
        &format!("{quiet_local}\n        check!(11, true);"),
        "        let _ = gate(1);",
        "",
    ))?;
    assert!(test_named(&index, "first")?.assertions.is_empty());
    Ok(())
}

#[test]
fn a_later_unread_function_local_definition_shadows_the_read_one() -> Result<(), Box<dyn Error>> {
    // #17763: a later local definition this reader refuses (an attribute
    // that may gate it, or keeps it) still shadows the earlier asserting one
    // in rustc, so the call reads nothing.
    for attribute in ["#[allow(unused_macros)]", "#[cfg(feature = \"x\")]"] {
        let quiet_local = format!(
            "        {attribute}\n        macro_rules! check {{\n            ($x:expr, $want:expr) => {{ let _ = gate($x); }};\n        }}"
        );
        let index = index_for(&local_macro_source(
            &format!("{LOCAL_CHECK}\n{quiet_local}\n        check!(11, true);"),
            "        let _ = gate(1);",
            "",
        ))?;
        assert!(
            test_named(&index, "first")?.assertions.is_empty(),
            "{attribute}: the shadowing definition is not read"
        );
    }
    Ok(())
}

#[test]
fn function_local_macro_in_a_nested_block_or_before_its_definition_grants_nothing()
-> Result<(), Box<dyn Error>> {
    // #17763: only a definition that is a direct statement of the fn body is
    // read; one inside a nested block is refused.
    let index = index_for(&local_macro_source(
        &format!("        {{\n{LOCAL_CHECK}\n        check!(11, true);\n        }}"),
        "        let _ = gate(1);",
        "",
    ))?;
    assert!(test_named(&index, "first")?.assertions.is_empty());
    // A call before the local definition has no macro in textual scope.
    let index = index_for(&local_macro_source(
        &format!("        check!(11, true);\n{LOCAL_CHECK}"),
        "        let _ = gate(1);",
        "",
    ))?;
    assert!(test_named(&index, "first")?.assertions.is_empty());
    Ok(())
}
