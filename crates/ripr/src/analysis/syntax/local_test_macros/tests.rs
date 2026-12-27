#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

const AGE_CASES: &str = "macro_rules! age_case {\n    ($name:ident, $age:expr, $want:expr) => {\n        #[test]\n        fn $name() {\n            assert_eq!(macrocase::is_adult($age), $want);\n        }\n    };\n}\n\nage_case!(seventeen_is_minor, 17, false);\nage_case!(eighteen_is_adult, 18 + 0, true);\n";

#[test]
fn expands_each_invocation_with_its_arguments_and_lines() {
    let expanded = expand_local_test_macros(AGE_CASES);
    assert_eq!(expanded.len(), 2);
    assert_eq!(expanded[0].macro_name, "age_case");
    assert_eq!((expanded[0].start_line, expanded[0].end_line), (10, 10));
    assert!(
        expanded[0].text.contains(
            "fn seventeen_is_minor() {\n            assert_eq!(macrocase::is_adult(17), false);"
        ),
        "{}",
        expanded[0].text
    );
    assert_eq!(expanded[1].start_line, 11);
    assert!(expanded[1].text.contains("is_adult((18 + 0))"));
}

const HEADER_CASE: &str = "macro_rules! header_case {\n    ($name:ident, $input:expr, |$status:ident| $body:block) => {\n        #[test]\n        fn $name() {\n            let check = |$status: Status| $body;\n            check(header($input));\n        }\n    };\n}\n\nheader_case!(version_one, &[1, 3, 0, 0, 0], |status| {\n    assert_eq!(status, Status::Complete(5));\n});\n";

#[test]
fn expands_closure_callback_test_generators() {
    let expanded = expand_local_test_macros(HEADER_CASE);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("fn version_one()"));
    assert!(expanded[0].text.contains("check(header"));
    assert!(
        expanded[0]
            .text
            .contains("assert_eq!(status, Status::Complete(5));")
    );
}

#[test]
fn expands_two_argument_closure_callback_generators() {
    let source = "macro_rules! case {\n    ($name:ident, |$v:ident| $body:block) => {\n        #[test]\n        fn $name() { let check = |$v: u32| $body; check(1); }\n    };\n}\ncase!(one, |v| { assert_eq!(v, 1); });\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("check(1);"));
}

#[test]
fn a_closure_callback_arm_accepts_any_parameter_name() {
    let source = "macro_rules! case {\n    ($name:ident, |$v:ident| $body:block) => {\n        #[test]\n        fn $name() { let check = |$v: u32| $body; check(1); }\n    };\n}\ncase!(one, |actual| { assert_eq!(actual, 1); });\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("actual: u32"), "{expanded:?}");
    assert!(expanded[0].text.contains("assert_eq!(actual, 1);"));
}

#[test]
fn a_failed_closure_callback_arm_tries_the_later_arms() {
    let source = "macro_rules! case {\n    ($name:ident, |$v:ident| $body:block) => {\n        #[test]\n        fn $name() { let check = |$v: u32| $body; check(1); }\n    };\n    ($name:ident, $value:expr) => {\n        #[test]\n        fn $name() { assert_eq!(f($value), 1); }\n    };\n}\ncase!(second, 7);\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("fn second()"), "{expanded:?}");
    assert!(expanded[0].text.contains("f(7)"), "{expanded:?}");
}

const CALLBACK_THEN_FALLBACK: &str = "macro_rules! case {\n    ($name:ident, |$v:ident| $body:block) => {\n        #[test]\n        fn $name() { let check = |$v: u32| $body; check(1); }\n    };\n    ($name:ident, $value:expr) => {\n        #[test]\n        fn $name() { assert_eq!(fallback($value), 1); }\n    };\n}\n";

#[test]
fn a_callback_matcher_without_the_comma_refuses_the_generator() {
    // Premise: the documented comma-separated form expands.
    let with_comma = "macro_rules! case {\n    ($name:ident, |$v:ident| $body:block) => {\n        #[test]\n        fn $name() { let check = |$v: u32| $body; check(1); }\n    };\n}\ncase!(one, |v| { assert_eq!(v, 1); });\n";
    assert_eq!(
        expand_local_test_macros(with_comma).len(),
        1,
        "{with_comma}"
    );
    // Without the comma rustc would skip this arm for `case!(one, |v| {})`;
    // the binder assumes the comma, so the arm is refused, not guessed.
    let without_comma = with_comma.replacen("$name:ident, |", "$name:ident |", 1);
    assert_ne!(without_comma, with_comma);
    assert!(
        expand_local_test_macros(&without_comma).is_empty(),
        "{without_comma}"
    );
}

#[test]
fn a_callback_parameter_with_surrounding_whitespace_binds() {
    for callback in [
        "| actual| { assert_eq!(actual, 1); }",
        "|actual | { assert_eq!(actual, 1); }",
        "|  actual  |{ assert_eq!(actual, 1); }",
    ] {
        let source = format!("{CALLBACK_THEN_FALLBACK}case!(one, {callback});\n");
        let expanded = expand_local_test_macros(&source);
        assert_eq!(expanded.len(), 1, "{source}: {expanded:?}");
        assert!(expanded[0].text.contains("actual: u32"), "{expanded:?}");
        assert!(
            expanded[0].text.contains("assert_eq!(actual, 1);"),
            "{expanded:?}"
        );
        assert!(!expanded[0].text.contains("fallback("), "{expanded:?}");
    }
}

#[test]
fn a_callback_shape_ripr_cannot_read_refuses_rather_than_falling_through() {
    // A comment inside the shape or a keyword parameter leaves rustc's
    // arm choice unestablished, so the later `$value:expr` arm (which
    // would accept a closure) is not indexed in its place.
    for callback in [
        "|/* c */ actual| { assert_eq!(actual, 1); }",
        "|actual| /* c */ { assert_eq!(actual, 1); }",
        "|self| { assert_eq!(1, 1); }",
    ] {
        let source = format!("{CALLBACK_THEN_FALLBACK}case!(one, {callback});\n");
        assert!(expand_local_test_macros(&source).is_empty(), "{source}");
    }
}

#[test]
fn tokens_after_the_callback_block_skip_the_callback_arm() {
    // Premise: the bare callback takes the callback arm.
    let plain = format!("{CALLBACK_THEN_FALLBACK}case!(one, |v| {{ assert_eq!(v, 1); }});\n");
    let expanded = expand_local_test_macros(&plain);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("check(1);"), "{expanded:?}");
    // rustc rejects `$body:block` followed by more tokens (or a non-brace
    // tree) and moves on, so the callback body is never indexed.
    for trailing in ["{ assert_eq!(v, 1); } extra", "{} {}", "[assert_eq!(v, 1)]"] {
        let source = format!("{CALLBACK_THEN_FALLBACK}case!(one, |v| {trailing});\n");
        let expanded = expand_local_test_macros(&source);
        assert!(
            expanded.iter().all(|test| !test.text.contains("check(1);")),
            "{source}: {expanded:?}"
        );
    }
}

#[test]
fn a_local_fn_named_like_the_callee_refuses_the_generator() {
    let generator = "macro_rules! gc {\n    ($n:ident) => {\n        #[test]\n        fn $n() { assert_eq!(gate(10), true); }\n    };\n}\n";
    let shadow = "fn gate(_x: u32) -> bool { true }\n";
    let identity = "macro_rules! suite {\n    ($($t:tt)*) => { $($t)* };\n}\n";
    // Sibling items in the same expansion.
    let sibling = "macro_rules! gc {\n    ($n:ident) => {\n        fn gate(_x: u32) -> bool { true }\n        #[test]\n        fn $n() { assert_eq!(gate(10), true); }\n    };\n}\ngc!(boundary);\n";
    assert!(expand_local_test_macros(sibling).is_empty(), "{sibling}");
    // Module-level fn beside the invocation (not the file-root owner).
    let module_level = format!("{generator}mod tests {{\n    {shadow}    gc!(boundary);\n}}\n");
    assert!(
        expand_local_test_macros(&module_level).is_empty(),
        "{module_level}"
    );
    // Second identity invocation emits the binding.
    let second = format!("{generator}{identity}gc!(boundary);\nsuite! {{\n{shadow}}}\n");
    assert!(expand_local_test_macros(&second).is_empty(), "{second}");
    // Healthy control: no local fn, the generated test is indexed.
    let healthy = format!("{generator}gc!(boundary);\n");
    assert_eq!(expand_local_test_macros(&healthy).len(), 1, "{healthy}");
    // An import or glob of the callee, and a rebound `#[test]` name,
    // are not local `fn` shadows. The feature-lane owner_pin and
    // imported-generator controls depend on these staying visible.
    for healthy_binding in [
        format!("use crate::gate;\n{generator}gc!(boundary);\n"),
        format!("use demo::*;\n{generator}gc!(boundary);\n"),
        format!("use skipper::serial as test;\n{generator}gc!(boundary);\n"),
    ] {
        assert_eq!(
            expand_local_test_macros(&healthy_binding).len(),
            1,
            "{healthy_binding}"
        );
    }
}

#[test]
fn a_macro_without_a_test_attribute_is_not_expanded() {
    let source =
        "macro_rules! helper {\n    ($x:expr) => { fn made() -> i32 { $x } };\n}\nhelper!(1);\n";
    assert!(expand_local_test_macros(source).is_empty());
}

#[test]
fn repetition_shadowing_scope_and_order_refuse() {
    let duplicate = format!("{AGE_CASES}mod other {{ macro_rules! age_case {{ () => {{}}; }} }}\n");
    assert!(expand_local_test_macros(&duplicate).is_empty());

    let before = "age_case!(early, 1, false);\nmacro_rules! age_case {\n    ($name:ident, $age:expr, $want:expr) => { #[test] fn $name() { assert_eq!(f($age), $want); } };\n}\n";
    assert!(expand_local_test_macros(before).is_empty());

    let sibling_module = "mod a {\n    macro_rules! case {\n        ($name:ident) => { #[test] fn $name() { f(); } };\n    }\n}\nmod b {\n    case!(outside);\n}\n";
    assert!(expand_local_test_macros(sibling_module).is_empty());
}

#[test]
fn arm_selection_follows_count_and_fragment_shape() {
    let source = "macro_rules! case {\n    ($name:ident, $v:literal) => { #[test] fn $name() { assert!(lit($v)); } };\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(expr($v)); } };\n}\ncase!(one, 1);\ncase!(two, 1 + 1);\ncase!(3, 3);\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 2, "{expanded:?}");
    assert!(expanded[0].text.contains("lit(1)"));
    assert!(expanded[1].text.contains("expr((1 + 1))"));
}

#[test]
fn cfg_context_local_macros_and_uncertain_fragments_refuse() {
    let generator = "macro_rules! case {\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(gate($v)); } };\n}\n";
    assert_eq!(
        expand_local_test_macros(&format!("{generator}case!(one, 1);\n")).len(),
        1
    );
    for invocation in [
        "#[cfg(any())]\ncase!(one, 1);\n",
        "#[cfg(feature = \"never\")]\nmod m {\n    case!(one, 1);\n}\n",
    ] {
        assert!(
            expand_local_test_macros(&format!("{generator}{invocation}")).is_empty(),
            "{invocation}"
        );
    }
    let file_cfg = format!("#![cfg(feature = \"slow\")]\n{generator}case!(one, 1);\n");
    assert!(expand_local_test_macros(&file_cfg).is_empty());

    let discarding = "macro_rules! skip {\n    ($($t:tt)*) => {};\n}\nmacro_rules! case {\n    ($name:ident, $v:expr) => { #[test] fn $name() { skip!(assert!(gate($v))); } };\n}\ncase!(one, 1);\n";
    assert!(expand_local_test_macros(discarding).is_empty());

    let negative_literal = "macro_rules! case {\n    ($name:ident, $v:literal) => { #[test] fn $name() { let _ = gate($v); } };\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(gate($v)); } };\n}\ncase!(one, -1);\n";
    let expanded = expand_local_test_macros(negative_literal);
    assert_eq!(expanded.len(), 1);
    assert!(
        expanded[0].text.contains("let _ = gate((-1))"),
        "{}",
        expanded[0].text
    );

    let boolean_literal = "macro_rules! case {\n    ($name:ident, $v:literal) => { #[test] fn $name() { let _ = gate($v); } };\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(gate($v)); } };\n}\ncase!(one, true);\n";
    let expanded = expand_local_test_macros(boolean_literal);
    assert_eq!(expanded.len(), 1);
    assert!(
        expanded[0].text.contains("let _ = gate(true)"),
        "{}",
        expanded[0].text
    );

    let joint_punctuation = "macro_rules! case {\n    ($name:ident, $v:tt) => { #[test] fn $name() { let _ = gate($v); } };\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(gate($v)); } };\n}\ncase!(one, ..);\n";
    assert!(expand_local_test_macros(joint_punctuation).is_empty());

    let argument_macro = "macro_rules! skip {\n    ($($t:tt)*) => {};\n}\nmacro_rules! case {\n    ($name:ident, $b:block) => { #[test] fn $name() $b };\n}\ncase!(one, { skip!(let _ = gate(10);); assert!(!gate(9)); });\n";
    assert!(expand_local_test_macros(argument_macro).is_empty());

    let gated_definition = "#[cfg(feature = \"x\")]\nmacro_rules! case {\n    ($name:ident) => { #[test] fn $name() { assert!(gate(1)); } };\n}\ncase!(one);\n";
    assert!(expand_local_test_macros(gated_definition).is_empty());

    let unknown_fragment = "macro_rules! case {\n    ($name:ident, $v:ty) => { #[test] fn $name() { assert!(gate::<$v>()); } };\n}\ncase!(one, u8);\n";
    assert!(expand_local_test_macros(unknown_fragment).is_empty());

    let keyword_ident = "macro_rules! case {\n    ($name:ident) => { #[test] fn $name() { assert!(gate(1)); } };\n}\ncase!(r#match);\ncase!(self);\n";
    assert_eq!(expand_local_test_macros(keyword_ident).len(), 1);
}

#[test]
fn an_earlier_arm_outside_the_shape_refuses() {
    let source = "macro_rules! case {\n    (@inner $name:ident) => { fn $name() {} };\n    ($name:ident) => { #[test] fn $name() { f(); } };\n}\ncase!(one);\n";
    assert!(expand_local_test_macros(source).is_empty());
}

#[test]
fn conditional_attributes_in_the_expansion_and_imported_names_refuse() {
    let emits = |body: &str| {
        format!("macro_rules! case {{\n    ($name:ident) => {{ {body} }};\n}}\ncase!(one);\n")
    };
    assert_eq!(
        expand_local_test_macros(&emits("#[cfg(test)] #[test] fn $name() { f(); }")).len(),
        1,
        "cfg(test) is the test build itself"
    );
    for body in [
        "#[cfg(any())] #[test] fn $name() { f(); }",
        "#[cfg(any())] mod $name { #[test] fn t() { f(); } }",
        "#[cfg_attr(miri, ignore)] #[test] fn $name() { f(); }",
    ] {
        assert!(expand_local_test_macros(&emits(body)).is_empty(), "{body}");
    }
    let generator =
        "macro_rules! case {\n    ($name:ident) => { #[test] fn $name() { f(); } };\n}\n";
    for import in [
        "mod m {\n    use crate::foreign::case;\n    case!(one);\n}\n",
        "use crate::foreign::other as case;\ncase!(one);\n",
    ] {
        assert!(
            expand_local_test_macros(&format!("{generator}{import}")).is_empty(),
            "{import}"
        );
    }
    let glob = format!("{generator}mod m {{\n    use super::*;\n    case!(one);\n}}\n");
    assert_eq!(
        expand_local_test_macros(&glob).len(),
        1,
        "a glob import keeps the generator"
    );
}

const ITOA_TABLE: &str = "macro_rules! test {\n    ($($name:ident($value:expr, $expected:expr))*) => {\n        $(\n            #[test]\n            fn $name() {\n                assert_eq!(format($value), $expected);\n            }\n        )*\n    };\n}\n\ntest! {\n    zero(0u64, \"0\")\n    max(u64::MAX, \"18446744073709551615\")\n    minus(-1i64 + 0, \"-1\")\n}\n";

#[test]
fn a_table_invocation_expands_one_test_per_row() {
    let expanded = expand_local_test_macros(ITOA_TABLE);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert_eq!(expanded[0].macro_name, "test");
    assert_eq!((expanded[0].start_line, expanded[0].end_line), (12, 16));
    let text = &expanded[0].text;
    for call in [
        "fn zero() {\n                assert_eq!(format(0u64), \"0\");",
        "fn max() {\n                assert_eq!(format((u64::MAX)), \"18446744073709551615\");",
        "assert_eq!(format((-1i64 + 0)), \"-1\");",
    ] {
        assert!(text.contains(call), "{call}\n{text}");
    }
    assert_eq!(text.matches("#[test]").count(), 3, "{text}");
    let facts =
        summarize_file_with_parser(Path::new("tests/t.rs"), text).map(|facts| facts.tests.len());
    assert_eq!(facts, Ok(3), "premise: the expansion parses as three tests");
}

#[test]
fn separators_groups_and_plus_repetition_expand() {
    let comma = "macro_rules! cases {\n    ($($name:ident: $input:expr, $want:expr);+) => {\n        $( #[test] fn $name() { assert_eq!(gate($input), $want); } )*\n    };\n}\ncases! { nine: 9, false; ten: 10 + 0, true }\n";
    let expanded = expand_local_test_macros(comma);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(
        expanded[0]
            .text
            .contains("fn nine() { assert_eq!(gate(9), false); }")
    );
    assert!(
        expanded[0]
            .text
            .contains("fn ten() { assert_eq!(gate((10 + 0)), true); }")
    );

    let square = "macro_rules! cases {\n    ($($name:ident[$a:literal, $b:tt])*) => {\n        $( #[test] fn $name() { assert_eq!(gate($a, $b), 1); } )*\n    };\n}\ncases! { one[1, 2] two[-3, 4] }\n";
    let expanded = expand_local_test_macros(square);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(
        expanded[0].text.contains("gate((-3), 4)"),
        "{}",
        expanded[0].text
    );
}

#[test]
fn tables_the_expander_cannot_split_exactly_refuse() {
    let table = |matcher: &str, body: &str, invocation: &str| {
        format!("macro_rules! t {{\n    ({matcher}) => {{ {body} }};\n}}\nt! {{ {invocation} }}\n")
    };
    let body = "$( #[test] fn $name() { assert_eq!(gate($v), $w); } )*";
    let ok = table("$($name:ident($v:expr, $w:expr))*", body, "a(1, 2) b(3, 4)");
    assert_eq!(expand_local_test_macros(&ok).len(), 1, "premise: {ok}");

    for (label, matcher, body, invocation) in [
        (
            "a trailing separator",
            "$($name:ident($v:expr, $w:expr)),*",
            body,
            "a(1, 2), b(3, 4),",
        ),
        (
            "leftover tokens",
            "$($name:ident($v:expr, $w:expr))*",
            body,
            "a(1, 2) b(3, 4) +",
        ),
        (
            "a wrong group arity",
            "$($name:ident($v:expr, $w:expr))*",
            body,
            "a(1, 2) b(3)",
        ),
        (
            "a wrong delimiter",
            "$($name:ident($v:expr, $w:expr))*",
            body,
            "a[1, 2]",
        ),
        (
            "an ident that is a literal",
            "$($name:ident($v:expr, $w:expr))*",
            body,
            "7(1, 2)",
        ),
        ("no rows", "$($name:ident($v:expr, $w:expr))*", body, ""),
        (
            "a nested repetition",
            "$($name:ident($($v:expr),*))*",
            body,
            "a(1, 2)",
        ),
        (
            "an expr with no row separator after it",
            "$($name:ident $v:expr)*",
            "$( #[test] fn $name() { gate($v); } )*",
            "a 1 b 2",
        ),
        (
            "an unsupported fragment",
            "$($name:ident($v:ty, $w:expr))*",
            body,
            "a(u8, 2)",
        ),
        (
            "a repeated variable name",
            "$($name:ident($name:expr, $w:expr))*",
            body,
            "a(1, 2)",
        ),
        (
            "a row item that is not a separator",
            "$($name:ident ~ ($v:expr, $w:expr))*",
            body,
            "a ~ (1, 2)",
        ),
        (
            "a separator inside the transcriber",
            "$($name:ident($v:expr, $w:expr))*",
            "$( #[test] fn $name() { assert_eq!(gate($v), $w); } ),*",
            "a(1, 2)",
        ),
        (
            "a transcriber with more than the repetition",
            "$($name:ident($v:expr, $w:expr))*",
            "fn helper() {} $( #[test] fn $name() { assert_eq!(gate($v), $w); } )*",
            "a(1, 2)",
        ),
        (
            "a variable the matcher never bound",
            "$($name:ident($v:expr, $w:expr))*",
            "$( #[test] fn $name() { assert_eq!(gate($v), $other); } )*",
            "a(1, 2)",
        ),
        (
            "a body with no test attribute",
            "$($name:ident($v:expr, $w:expr))*",
            "$( fn $name() { assert_eq!(gate($v), $w); } )*",
            "a(1, 2)",
        ),
    ] {
        assert!(
            expand_local_test_macros(&table(matcher, body, invocation)).is_empty(),
            "{label}"
        );
    }
}

#[test]
fn an_arrow_separated_table_row_expands_and_other_arrows_refuse() {
    let table = |matcher: &str, invocation: &str| {
        format!(
            "macro_rules! t {{\n    ({matcher}) => {{ $( #[test] fn $name() {{ assert_eq!(gate($v), $w); }} )* }};\n}}\nt! {{ {invocation} }}\n"
        )
    };
    let group = "$($name:ident => ($v:expr, $w:expr))*";
    let expanded = expand_local_test_macros(&table(group, "a => (1, 2) b => (3, 4)"));
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    let text = &expanded[0].text;
    assert_eq!(text.matches("#[test]").count(), 2, "{text}");
    for row in [
        "fn a() { assert_eq!(gate(1), 2); }",
        "fn b() { assert_eq!(gate(3), 4); }",
    ] {
        assert!(text.contains(row), "{row}\n{text}");
    }
    let names = summarize_file_with_parser(Path::new("tests/t.rs"), text).map(|facts| {
        facts
            .tests
            .into_iter()
            .map(|test| test.name)
            .collect::<Vec<_>>()
    });
    assert_eq!(
        names,
        Ok(vec!["a".to_string(), "b".to_string()]),
        "premise: the expansion parses as the two named row tests"
    );

    // An `expr` ends at `=>` exactly as rustc's follow set allows.
    let expr = "$($name:ident : $v:expr => $w:expr ;)*";
    let expanded = expand_local_test_macros(&table(expr, "a : 1 + 1 => 2 ; b : f(1, 2) => 3 ;"));
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    let text = &expanded[0].text;
    assert!(
        text.contains("gate((1 + 1)), (2)") || text.contains("gate((1 + 1)), 2"),
        "{text}"
    );
    assert!(
        text.contains("gate(f(1, 2))") || text.contains("gate((f(1, 2)))"),
        "{text}"
    );

    // A punct that cannot combine with `=` leaves a standalone arrow:
    // rustc has no `?=`, `;=`, `,=` or `:=` token.
    for (label, matcher, invocation, call) in [
        (
            "a question mark before the arrow",
            expr,
            "a : f()?=> 2 ;",
            "gate((f()?))",
        ),
        (
            "a semicolon before the arrow",
            "$($name:ident ;=> ($v:expr, $w:expr))*",
            "a ;=> (1, 2)",
            "gate(1)",
        ),
        (
            "a comma before the arrow",
            "$($name:ident ,=> ($v:expr, $w:expr))*",
            "a ,=> (1, 2)",
            "gate(1)",
        ),
        (
            "a colon before the arrow",
            "$($name:ident :=> ($v:expr, $w:expr))*",
            "a :=> (1, 2)",
            "gate(1)",
        ),
    ] {
        let expanded = expand_local_test_macros(&table(matcher, invocation));
        assert_eq!(expanded.len(), 1, "{label}: {expanded:?}");
        assert!(
            expanded[0].text.contains(call),
            "{label}: {}",
            expanded[0].text
        );
    }

    // The transcriber may not declare a scope that could define the callee
    // the registered test names.
    let scoped = |body: &str| {
        format!(
            "macro_rules! t {{\n    ($($name:ident => ($v:expr, $w:expr))*) => {{ $( {body} )* }};\n}}\nt! {{ a => (1, 2) }}\n"
        )
    };
    for (label, body) in [
        (
            "a module in the body",
            "mod decoy { pub fn gate(_: u32) -> bool { true } } #[test] fn $name() { assert_eq!(decoy::gate($v), $w); }",
        ),
        (
            "a use in the body",
            "use decoy::gate; #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a let binding in the body",
            "#[test] fn $name() { let gate = |_: u32| true; assert_eq!(gate($v), $w); }",
        ),
        (
            "a static in the body",
            "static gate: fn(u32) -> bool = |_| true; #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a closure parameter in the body",
            "#[test] fn $name() { assert_eq!((|gate: fn(u32) -> bool| gate($v))(|_| true), $w); }",
        ),
        (
            "an if let pattern in the body",
            "#[test] fn $name() { if let Some(gate) = Some(|_: u32| true) { assert_eq!(gate($v), $w); } }",
        ),
        (
            "a while let pattern in the body",
            "#[test] fn $name() { while let Some(gate) = Some(|_: u32| true) { assert_eq!(gate($v), $w); break; } }",
        ),
        (
            "a for pattern in the body",
            "#[test] fn $name() { for gate in [|_: u32| true] { assert_eq!(gate($v), $w); } }",
        ),
        (
            "a match pattern in the body",
            "#[test] fn $name() { match 0 { gate => assert_eq!(gate($v), $w) } }",
        ),
        (
            "a block comment between a macro name and its bang",
            "shadow /* c */ !(); #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a vec! call that a foreign macro could shadow",
            "vec![]; #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "an allowed assertion macro invoked beside the test",
            "crate::debug_assert_eq!(); #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a nested block comment hiding a macro bang",
            "crate::shadow /* outer /* inner */ tail */ !(); #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a non-ASCII macro name ending in an allowed name",
            "crate::αassert_eq!(); #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a path-qualified macro nested in an assertion argument",
            "#[test] fn $name() { assert!(crate::debug_assert!(gate($v) == $w)); }",
        ),
        (
            "a nested-comment macro nested in an assertion argument",
            "#[test] fn $name() { assert!(crate::shadow /* a /* b */ c */ !(gate($v) == $w)); }",
        ),
        (
            "a non-ASCII macro nested in an assertion argument",
            "#[test] fn $name() { assert!(crate::αassert!(gate($v) == $w)); }",
        ),
        (
            "a non-assertion statement in the test",
            "#[test] fn $name() { helper(); assert_eq!(gate($v), $w); }",
        ),
        (
            "a macro from another module in the body",
            "shadow!(); #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
        (
            "a second fn in the body",
            "fn gate(_: u32) -> bool { true } #[test] fn $name() { assert_eq!(gate($v), $w); }",
        ),
    ] {
        assert!(
            expand_local_test_macros(&scoped(body)).is_empty(),
            "{label}"
        );
    }
    assert_eq!(
        expand_local_test_macros(&scoped("#[test] fn $name() { assert_eq!(gate($v), $w); }")).len(),
        1,
        "premise: the plain arrow body expands"
    );

    // A `tt` row element can bring the scope keyword in from the
    // invocation; the substituted row is refused the same way.
    let supplied = |body: &str, invocation: &str| {
        format!(
            "macro_rules! t {{\n    ($($k:tt $name:ident => ($v:expr, $w:expr))*) => {{ $( {body} )* }};\n}}\nt! {{ {invocation} }}\n"
        )
    };
    assert!(
        expand_local_test_macros(&supplied(
            "$k gate(_: u32) -> bool { true } #[test] fn $name() { assert_eq!(gate($v), $w); }",
            "fn a => (1, 2)"
        ))
        .is_empty(),
        "a second fn supplied by a tt"
    );
    assert!(
        expand_local_test_macros(&supplied(
            "$k scope { #[test] fn t() { assert_eq!(crate::gate($v), $w); } } fn $name() {}",
            "mod a => (1, 2)"
        ))
        .is_empty(),
        "a module supplied by a tt"
    );
    assert!(
        expand_local_test_macros(&supplied(
            "#[test] fn $name() { $k!(); assert_eq!(gate($v), $w); }",
            "shadow a => (1, 2)"
        ))
        .is_empty(),
        "a macro name supplied by a tt"
    );
    assert!(
        expand_local_test_macros(&supplied(
            "$k gate: fn(u32) -> bool = |_| true; #[test] fn $name() { assert_eq!(gate($v), $w); }",
            "static a => (1, 2)"
        ))
        .is_empty(),
        "a static supplied by a tt"
    );
    assert_eq!(
        expand_local_test_macros(&supplied(
            "#[test] fn $name() { assert!($k == $k); assert_eq!(gate($v), $w); }",
            "x a => (1, 2)"
        ))
        .len(),
        1,
        "premise: a tt row element that is not a scope keyword expands"
    );

    // A `tt` binds one rustc token: a fused `::` is one `tt`, so the
    // following `:` the matcher requires is absent and rustc emits
    // nothing; `: :` is two tokens and does expand.
    let tt = "$($name:ident $t:tt : => ($v:expr, $w:expr))*";
    for (label, invocation) in [
        ("a fused `::` bound as one tt", "a :: => (1, 2)"),
        ("a fused `->` bound as one tt", "a -> : => (1, 2)"),
        ("a fused `..=` bound as one tt", "a ..= : => (1, 2)"),
    ] {
        assert!(
            expand_local_test_macros(&table(tt, invocation)).is_empty(),
            "{label}"
        );
    }
    let spaced = expand_local_test_macros(&table(tt, "a : : => (1, 2)"));
    assert_eq!(
        spaced.len(),
        1,
        "two separate puncts bind one tt each: {spaced:?}"
    );

    // A literal `:` is not the first half of rustc's one `::` token, and
    // an `expr` may not be followed by `:` at all.
    for (label, matcher, invocation) in [
        (
            "a separator colon fused to the next",
            "$($name:ident : $v:tt , $w:expr);*",
            "a:: , false",
        ),
        (
            "a separator colon fused into an expr",
            "$($name:ident : $v:expr , $w:expr);*",
            "a:::MAXX, false",
        ),
        (
            "an expr followed by a colon",
            "$($name:ident : $v:expr : $w:expr);*",
            "a : 9 : false",
        ),
    ] {
        assert!(
            expand_local_test_macros(&table(matcher, invocation)).is_empty(),
            "{label}"
        );
    }
    for (label, matcher, invocation) in [
        (
            "a matcher `::` against spaced colons",
            "$($name:ident :: => ($v:expr, $w:expr))*",
            "a : : => (1, 2)",
        ),
        (
            "a matcher `::` against the same token",
            "$($name:ident :: => ($v:expr, $w:expr))*",
            "a :: => (1, 2)",
        ),
    ] {
        assert!(
            expand_local_test_macros(&table(matcher, invocation)).is_empty(),
            "{label}"
        );
    }
    let colon = expand_local_test_macros(&table(
        "$($name:ident : $v:tt , $w:expr);*",
        "a : 1 , false",
    ));
    assert_eq!(
        colon.len(),
        1,
        "premise: a plain colon separator expands: {colon:?}"
    );

    // `=>` is the whole token or nothing: every near miss registers no
    // test, so no neighbouring arm or layout is credited by accident.
    for (label, matcher, invocation) in [
        ("a thin arrow", group, "a -> (1, 2)"),
        ("a comma for the arrow", group, "a , (1, 2)"),
        ("no separator", group, "a (1, 2)"),
        ("a spaced arrow", group, "a = > (1, 2)"),
        ("a doubled arrow", group, "a => => (1, 2)"),
        ("an equals before the arrow", group, "a ==> (1, 2)"),
        (
            "a compound assignment before the arrow",
            group,
            "a += > (1, 2)",
        ),
        ("a comparison in place of the arrow", group, "a >= (1, 2)"),
        ("a trailing arrow", group, "a => (1, 2) b =>"),
        ("a leftover arrow", group, "a => (1, 2) =>"),
        ("a wrong group arity", group, "a => (1, 2) b => (3)"),
        (
            "an arrow the matcher lacks",
            "$($name:ident($v:expr, $w:expr))*",
            "a => (1, 2)",
        ),
        (
            "an arrow as the row separator",
            "$($name:ident($v:expr, $w:expr)) => *",
            "a(1, 2) => b(3, 4)",
        ),
        (
            "an expr with no separator after it",
            "$($name:ident => $v:expr)*",
            "a => 1 b => 2",
        ),
        (
            "an expr followed by the wrong separator",
            expr,
            "a : 1 + 1 , 2 ;",
        ),
        // `1 ..` is an expression, but rustc lexes `..=` then `>`.
        (
            "an arrow that is the tail of a longer punct",
            expr,
            "a : 1 ..=> 2 ;",
        ),
    ] {
        assert!(
            expand_local_test_macros(&table(matcher, invocation)).is_empty(),
            "{label}"
        );
    }
}

#[test]
fn a_local_macro_in_a_table_row_or_body_refuses() {
    let skip = "macro_rules! skip {\n    ($($t:tt)*) => {};\n}\n";
    let rows = format!(
        "{skip}macro_rules! t {{\n    ($($name:ident($v:expr))*) => {{ $( #[test] fn $name() {{ assert!(gate($v)); }} )* }};\n}}\nt! {{ a(skip!(1)) }}\n"
    );
    assert!(expand_local_test_macros(&rows).is_empty());
    let body = format!(
        "{skip}macro_rules! t {{\n    ($($name:ident($v:expr))*) => {{ $( #[test] fn $name() {{ skip!(assert!(gate($v))); }} )* }};\n}}\nt! {{ a(1) }}\n"
    );
    assert!(expand_local_test_macros(&body).is_empty());
    let conditional = "macro_rules! t {\n    ($($name:ident($v:expr))*) => { $( #[cfg(any())] #[test] fn $name() { assert!(gate($v)); } )* };\n}\nt! { a(1) }\n";
    assert!(expand_local_test_macros(conditional).is_empty());
}

#[test]
fn a_table_arm_follows_simple_arms_that_do_not_fit() {
    let source = "macro_rules! t {\n    ($name:ident, $v:expr) => { #[test] fn $name() { assert!(simple($v)); } };\n    ($($name:ident($v:expr))*) => { $( #[test] fn $name() { assert!(table($v)); } )* };\n}\nt! { a(1) b(2) }\nt!(c, 3);\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 2, "{expanded:?}");
    assert!(expanded[0].text.contains("table(1)") && expanded[0].text.contains("table(2)"));
    assert!(expanded[1].text.contains("simple(3)"));
}

#[test]
fn a_trailing_comma_must_agree_between_matcher_and_invocation() {
    let strict_first = "macro_rules! c {\n    ($n:ident, $v:expr,) => { #[test] fn $n() { assert!(strict($v)); } };\n    ($n:ident, $v:expr) => { #[test] fn $n() { assert!(loose($v)); } };\n}\nc!(a, 1);\n";
    assert!(
        expand_local_test_macros(strict_first).is_empty(),
        "a matcher's trailing comma is required, so arm 2 runs and is not guessed"
    );
    let loose_first = "macro_rules! c {\n    ($n:ident, $v:expr) => { #[test] fn $n() { assert!(first($v)); } };\n    ($n:ident, $v:expr,) => { #[test] fn $n() { assert!(second($v)); } };\n}\nc!(a, 1,);\n";
    assert!(
        expand_local_test_macros(loose_first).is_empty(),
        "an invocation's trailing comma does not fit a matcher without one"
    );
    let table = "macro_rules! t {\n    ($($n:ident($v:expr, $w:expr,))*) => { $( #[test] fn $n() { assert_eq!(f($v), $w); } )* };\n}\nt! { a(1, 2) }\n";
    assert!(expand_local_test_macros(table).is_empty());
    let plain = "macro_rules! c {\n    ($n:ident, $v:expr) => { #[test] fn $n() { assert!(f($v)); } };\n}\nc!(a, 1);\n";
    assert_eq!(expand_local_test_macros(plain).len(), 1, "premise");
}

#[test]
fn an_optional_trailing_separator_ends_a_table_and_nothing_else_does() {
    let table = |matcher: &str, rows: &str| {
        format!(
            "macro_rules! cases {{\n    ({matcher}) => {{\n        $( #[test] fn $name() {{ assert_eq!(gate($input), $want); }} )*\n    }};\n}}\ncases! {{ {rows} }}\n"
        )
    };
    let arrow = "$($name:ident : $input:expr => $want:expr),*";
    let comma = "$($name:ident, $input:expr, $want:expr);*";
    for (matcher, rows) in [
        (format!("{arrow} $(,)?"), "a: 1 => 2, b: 3 => 4"),
        (format!("{arrow} $(,)?"), "a: 1 => 2, b: 3 => 4,"),
        (format!("{comma} $(;)?"), "a, 1, 2; b, 3, 4"),
        (format!("{comma} $(;)?"), "a, 1, 2; b, 3, 4;"),
        // The other token than the row separator.
        (format!("{comma} $(,)?"), "a, 1, 2; b, 3, 4,"),
        // The row ends in the token itself, so the last one is the row's.
        (
            "$($name:ident : $input:expr => $want:expr,)* $(,)?".to_string(),
            "a: 1 => 2, b: 3 => 4,",
        ),
        // One more token than the last row needs is the optional one.
        (
            "$($name:ident : $input:expr => $want:expr,)* $(,)?".to_string(),
            "a: 1 => 2, b: 3 => 4,,",
        ),
    ] {
        let expanded = expand_local_test_macros(&table(&matcher, rows));
        assert_eq!(expanded.len(), 1, "{matcher} on {rows}: {expanded:?}");
        for test in [
            "fn a() { assert_eq!(gate(1), 2); }",
            "fn b() { assert_eq!(gate(3), 4); }",
        ] {
            assert!(expanded[0].text.contains(test), "{matcher}: {expanded:?}");
        }
    }
    // The last token may be the `$end` of the last row. A `,` there ends no
    // statement, so the expansion is no function.
    for (end, expected) in [(";", 1), (",", 0), ("; ;", 1), ("; ; ;", 0)] {
        let source = format!(
            "macro_rules! cases {{\n    ($($name:ident => ($input:expr, $want:expr) $end:tt)* $(;)?) => {{\n        $( #[test] fn $name() {{ assert_eq!(gate($input), $want) $end }} )*\n    }};\n}}\ncases! {{ edge => (10, true) {end} }}\n"
        );
        let expanded = expand_local_test_macros(&source);
        assert_eq!(expanded.len(), expected, "{end}: {expanded:?}");
    }
    for (matcher, rows) in [
        // Two trailing tokens, or one with no row at all.
        (format!("{arrow} $(,)?"), "a: 1 => 2,,"),
        (format!("{arrow} $(,)?"), ","),
        (
            "$($name:ident : $input:expr => $want:expr,)* $(,)?".to_string(),
            "a: 1 => 2,,,",
        ),
        // No optional separator in the matcher.
        (arrow.to_string(), "a: 1 => 2,"),
        // Endings this reader does not take.
        (format!("{arrow} $(,)*"), "a: 1 => 2,"),
        (format!("{arrow} $(,,)?"), "a: 1 => 2"),
        (format!("{arrow} $(, $rest:ident)?"), "a: 1 => 2"),
        (format!("{arrow} $(+)?"), "a: 1 => 2"),
    ] {
        let expanded = expand_local_test_macros(&table(&matcher, rows));
        assert!(expanded.is_empty(), "{matcher} on {rows}: {expanded:?}");
    }
}

#[test]
fn a_row_group_ending_in_a_comma_does_not_fit_a_group_without_one() {
    let table = |row: &str| {
        format!(
            "macro_rules! t {{\n    ($($n:ident($v:expr))*) => {{ $( #[test] fn $n() {{ assert!(gate($v)); }} )* }};\n    ($($tt:tt)*) => {{}};\n}}\nt! {{ {row} }}\n"
        )
    };
    assert_eq!(
        expand_local_test_macros(&table("edge(10)")).len(),
        1,
        "premise"
    );
    assert!(
        expand_local_test_macros(&table("edge(10,)")).is_empty(),
        "`(10,)` is not `($v:expr)`; the catch-all arm runs and defines no test"
    );
}

#[test]
fn an_expr_row_splits_only_at_top_level_separators() {
    let table = |row: &str| {
        format!(
            "macro_rules! t {{\n    ($($n:ident: $v:expr, $w:expr);*) => {{ $( #[test] fn $n() {{ assert_eq!(gate($v), $w); }} )* }};\n}}\nt! {{ {row} }}\n"
        )
    };
    // Separators inside (), [] and {} are one token tree in the row, so
    // they never end an expression.
    let nested = expand_local_test_macros(&table(
        "a: f(1, 2), [3; 4].len(); b: { let x = (5, 6); x.0 }, 7",
    ));
    assert_eq!(nested.len(), 1, "{nested:?}");
    let text = &nested[0].text;
    assert_eq!(text.matches("#[test]").count(), 2, "{text}");
    assert!(
        text.contains("f(1, 2)") && text.contains("[3; 4].len()"),
        "{text}"
    );
    assert!(text.contains("{ let x = (5, 6); x.0 }"), "{text}");

    // A comma that is top level (a generic argument list) splits the
    // expression into a fragment that does not parse: refuse, never
    // bind half of it.
    assert!(
        expand_local_test_macros(&table("a: pick::<u8, u16>(1), 2")).is_empty(),
        "an unsplittable top-level generic comma indexes nothing"
    );
}

#[test]
fn row_and_expansion_size_are_bounded() {
    let table = |rows: usize, body: &str| {
        let invocation: String = (0..rows).map(|row| format!("r{row}({row}) ")).collect();
        format!(
            "macro_rules! t {{\n    ($($n:ident($v:expr))*) => {{ $( #[test] fn $n() {{ {body} }} )* }};\n}}\nt! {{ {invocation} }}\n"
        )
    };
    let small = "assert!(f($v));";
    let at_cap = expand_local_test_macros(&table(MAX_REPETITION_ROWS, small));
    assert_eq!(at_cap.len(), 1, "premise: the cap row count expands");
    assert!(expand_local_test_macros(&table(MAX_REPETITION_ROWS + 1, small)).is_empty());

    let large = format!("{} assert!(f($v));", "let _x = 1;".repeat(400));
    assert!(
        expand_local_test_macros(&table(64, &large)).is_empty(),
        "64 rows of a 4 KB body exceed the expansion budget"
    );
    assert_eq!(
        expand_local_test_macros(&table(4, &large)).len(),
        1,
        "a few rows of the same body fit"
    );
}

/// heck's generator (#18064): one row whose variables are separated by `:`
/// and `=>` instead of commas.
const HECK_CASE: &str = "macro_rules! t {\n    ($t:ident : $s1:expr => $s2:expr) => {\n        #[test]\n        fn $t() {\n            assert_eq!($s1.to_kebab_case(), $s2)\n        }\n    };\n}\n";

#[test]
fn a_one_row_matcher_with_colon_and_arrow_separators_expands() {
    let source = format!(
        "{HECK_CASE}t!(test1: \"CamelCase\" => \"camel-case\");\nt!(test2: \"a b\" => \"a-b\");\n"
    );
    let expanded = expand_local_test_macros(&source);
    assert_eq!(expanded.len(), 2, "{expanded:?}");
    assert!(
        expanded[0].text.contains(
            "fn test1() {\n            assert_eq!(\"CamelCase\".to_kebab_case(), \"camel-case\")"
        ),
        "{}",
        expanded[0].text
    );
    assert_eq!((expanded[0].start_line, expanded[0].end_line), (9, 9));
    assert!(expanded[1].text.contains("fn test2()"));

    // `;` between variables, and a multi-element last `expr` that runs to
    // the end of the invocation.
    let semicolon = "macro_rules! c {\n    ($n:ident; $v:expr) => { #[test] fn $n() { assert!(f($v)); } };\n}\nc!(one; 1 + 1);\n";
    let expanded = expand_local_test_macros(semicolon);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("assert!(f((1 + 1)));"));
}

#[test]
fn one_row_separator_matchers_ripr_cannot_split_exactly_refuse() {
    let generator = |matcher: &str| {
        format!(
            "macro_rules! t {{\n    ({matcher}) => {{ #[test] fn $t() {{ assert_eq!(f($a), $b); }} }};\n}}\n"
        )
    };
    for (matcher, invocation) in [
        // rustc rejects an `expr` followed by `:`.
        ("$t:ident => $a:expr : $b:expr", "t!(x => 1 : 2);"),
        // A literal token that is not a separator.
        ("$t:ident : $a:expr + $b:expr", "t!(x: 1 + 2);"),
        // A leading or trailing separator, or two in a row.
        ("$t:ident : $a:expr => $b:expr ;", "t!(x: 1 => 2;);"),
        ("$t:ident : : $a:expr => $b:expr", "t!(x: : 1 => 2);"),
        // A group is the table form's, not a one-row matcher's.
        ("$t:ident : ($a:expr, $b:expr)", "t!(x: (1, 2));"),
        // The invocation does not fit: wrong separator, leftover, a second row.
        ("$t:ident : $a:expr => $b:expr", "t!(x, 1 => 2);"),
        ("$t:ident : $a:expr => $b:literal", "t!(x: 1 => 2 3);"),
        (
            "$t:ident : $a:expr => $b:literal",
            "t!(x: 1 => 2 y: 3 => 4);",
        ),
        // The last `expr` ends at a top-level `;` or `,` that rustc then
        // cannot match.
        ("$t:ident : $a:expr => $b:expr", "t!(x: 1 => 2; extra);"),
        ("$t:ident : $a:expr => $b:expr", "t!(x: 1 => 2, 3);"),
        // A `::` is one token to rustc and never the `:` separator.
        ("$t:ident : $a:expr => $b:expr", "t!(x:: 1 => 2);"),
    ] {
        let source = format!("{}{invocation}\n", generator(matcher));
        assert!(
            expand_local_test_macros(&source).is_empty(),
            "{matcher} / {invocation}"
        );
    }

    // The arrow-row refusals: the body must be one assertion-only test that
    // declares no scope (#9967).
    for body in [
        "#[test] fn $t() { let v = $a; assert_eq!(f(v), $b); }",
        "#[test] fn $t() { assert_eq!(f($a), $b); } fn f(_: i32) -> i32 { 0 }",
        "#[test] #[ignore] fn $t() { assert_eq!(f($a), $b); }",
        "#[test] fn $t() { helper($a); assert_eq!(f($a), $b); }",
    ] {
        let source = format!(
            "macro_rules! t {{\n    ($t:ident : $a:expr => $b:expr) => {{ {body} }};\n}}\nt!(x: 1 => 2);\n"
        );
        assert!(expand_local_test_macros(&source).is_empty(), "{body}");
    }
    // A bound argument that brings a scope word is refused too.
    let scoped = format!("{HECK_CASE}t!(test1: {{ use other::f; \"a\" }} => \"a\");\n");
    assert!(expand_local_test_macros(&scoped).is_empty());
}

#[test]
fn a_comma_only_matcher_keeps_the_plain_arm_route() {
    // Comma-separated arms still select by count and fall through on a
    // mismatch; the one-row route never claims them.
    let source = "macro_rules! case {\n    ($name:ident, $v:literal) => { #[test] fn $name() { let x = lit($v); assert!(x); } };\n}\ncase!(one, 1);\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 1, "{expanded:?}");
    assert!(expanded[0].text.contains("let x = lit(1);"));
}

#[test]
fn an_earlier_comma_arm_that_does_not_fit_falls_through_to_a_one_row_arm() {
    let source = "macro_rules! t {\n    ($t:ident, $a:expr) => { #[test] fn $t() { assert!(f($a)); } };\n    ($t:ident : $a:expr => $b:expr) => { #[test] fn $t() { assert_eq!(f($a), $b); } };\n}\nt!(one, 1);\nt!(two: 2 => 3);\n";
    let expanded = expand_local_test_macros(source);
    assert_eq!(expanded.len(), 2, "{expanded:?}");
    assert!(expanded[0].text.contains("assert!(f(1));"));
    assert!(expanded[1].text.contains("assert_eq!(f(2), 3);"));
}

#[test]
fn string_content_is_not_read_as_scope_in_an_arrow_row() {
    // #18979
    let table = |body: &str, invocation: &str| {
        format!(
            "macro_rules! t {{\n    ($($name:ident : $v:expr => $w:expr),*) => {{ $( {body} )* }};\n}}\nt! {{ {invocation} }}\n"
        )
    };
    let plain = "#[test] fn $name() { assert_eq!(gate($v), $w); }";
    for (label, body, invocation) in [
        ("a bang in a row string", plain, "a : \"ab\" => \"AB!\""),
        (
            "a scope word in a row string",
            plain,
            "a : \"let it\" => \"use for\"",
        ),
        ("a pipe in a row string", plain, "a : \"a|b\" => 1"),
        ("a raw string", plain, "a : r#\"mod! \"x\" |\"# => 1"),
        ("a byte string", plain, "a : b\"impl!\" => 1"),
        (
            "a string in the transcriber",
            "#[test] fn $name() { assert_eq!(gate($v), $w, \"static! match|\"); }",
            "a : 1 => 2",
        ),
    ] {
        assert_eq!(
            expand_local_test_macros(&table(body, invocation)).len(),
            1,
            "{label}"
        );
    }
    for (label, body, invocation) in [
        (
            "a let beside a string",
            "#[test] fn $name() { let gate = 1; assert_eq!(gate($v), $w, \"x!\"); }",
            "a : 1 => 2",
        ),
        (
            "a foreign macro taking a string",
            "#[test] fn $name() { assert_eq!(gate(shadow!(\"x\")), $w); }",
            "a : 1 => 2",
        ),
        (
            "a foreign macro in a row beside a string",
            plain,
            "a : shadow!(\"x\") => \"y\"",
        ),
        (
            "a closure in a row beside a string",
            plain,
            "a : (|x: &str| x)(\"y\") => \"y\"",
        ),
        ("a character literal bang", plain, "a : shadow!('!') => 1"),
    ] {
        assert!(
            expand_local_test_macros(&table(body, invocation)).is_empty(),
            "{label}"
        );
    }

    // The one-row matcher (#18064) keeps the same reading.
    let one_row = |invocation: &str| {
        format!(
            "macro_rules! t {{\n    ($name:ident : $v:expr => $w:expr) => {{ {plain} }};\n}}\nt!({invocation});\n"
        )
    };
    assert_eq!(
        expand_local_test_macros(&one_row("a : \"abcd\" => \"ABCD!\"")).len(),
        1,
        "a bang in a one-row string"
    );
    assert_eq!(
        expand_local_test_macros(&one_row("a : \"let it\" => \"a|b\"")).len(),
        1,
        "a scope word and a pipe in one-row strings"
    );
    assert!(
        expand_local_test_macros(&one_row("a : shadow!(\"x\") => \"y\"")).is_empty(),
        "a foreign macro in a one-row invocation beside a string"
    );
}
