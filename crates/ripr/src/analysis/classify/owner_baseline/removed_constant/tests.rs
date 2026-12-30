#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_baseline"))]
use super::*;
use crate::analysis::rust_index::summarize_file;
use std::path::PathBuf;

fn removed(signature: &str, before: &str, old: &str) -> Option<Constant> {
    let baseline = format!("fn {signature} {{\n    {before}\n    {old}\n}}");
    removed_constant(&SoleReplacedLine {
        offset: 2,
        current: "    out".to_string(),
        old: format!("    {old}"),
        baseline,
    })
}

#[test]
fn a_removed_tail_or_return_of_a_constant_is_read() {
    let empty = Constant::Text(String::new());
    for (signature, old, value) in [
        ("f() -> u8", "0", Constant::Integer(0)),
        ("f() -> i8", "return -1;", Constant::Integer(-1)),
        ("f() -> bool", "false", Constant::Bool(false)),
        ("f() -> String", "String::new()", empty.clone()),
        (
            "f() -> String",
            "\"a\".to_string()",
            Constant::Text("a".to_string()),
        ),
        ("f() -> String", "Default::default()", empty),
        ("f() -> Vec<u8>", "vec![]", Constant::EmptyList),
        ("f() -> Vec<u8>", "Vec::<u8>::new()", Constant::EmptyList),
        ("f() -> Vec<u8>", "Default::default()", Constant::EmptyList),
        ("f() -> Option<u8>", "None", Constant::None),
        (
            "f() -> Option<u8>",
            "Some(3)",
            Constant::Wrapped("Some", Box::new(Constant::Integer(3))),
        ),
    ] {
        assert_eq!(removed(signature, "work();", old), Some(value), "{old}");
    }
}

#[test]
fn a_removed_line_that_is_no_returned_constant_is_not_read() {
    for (signature, before, old) in [
        ("f() -> u8", "work();", "count"),
        ("f() -> u8", "work();", "0 + count"),
        ("f() -> u8", "work();", "let out = 0; 0"),
        ("f() -> Vec<u8>", "work();", "vec![1]"),
        ("f() -> Custom", "work();", "Default::default()"),
        // The new line may write through a parameter.
        ("f(&mut self) -> u8", "work();", "0"),
        ("f(v: &mut Vec<u8>) -> u8", "work();", "0"),
        // The constant is another value's part, or leaves a closure.
        ("f() -> u8", "1 +", "0"),
        ("f() -> u8", "let g = || {", "return 0; }; g()"),
    ] {
        assert_eq!(removed(signature, before, old), None, "{before} {old}");
    }
}

#[test]
fn a_constant_in_the_removed_ones_place_is_not_read() {
    for (current, read) in [
        ("0usize", false),
        ("return 1;", false),
        ("40 + 2", false),
        ("-(1 << 3)", false),
        ("concat!(\"ri\", \"pr\")", false),
        ("Some(1)", false),
        ("out", true),
        ("1 + out", true),
        ("helper()", true),
        ("format!(\"{out}\")", true),
        ("return out;", true),
    ] {
        assert_eq!(spells_a_constant(current), !read, "{current}");
    }
}

fn example(tests: &str, expected: &Constant, owner_has_other_callers: bool) -> Option<String> {
    let facts = summarize_file(PathBuf::from("tests/t.rs"), tests.to_string());
    let tests: Vec<_> = facts.tests.iter().collect();
    every_use_pins("total", expected, &tests, owner_has_other_callers)
}

#[test]
fn only_tests_that_all_expect_the_constant_agree_with_it() {
    let zero = Constant::Integer(0);
    let pin = "assert_eq!(total(&[]), 0)";
    for (body, expected, agrees) in [
        (format!("{pin};"), &zero, true),
        (
            "assert_eq!(0, crate::total(&[]), \"why\");".to_string(),
            &zero,
            true,
        ),
        (
            "assert!(!total(&[]));".to_string(),
            &Constant::Bool(false),
            true,
        ),
        (
            "assert!(total(&[]).is_empty());".to_string(),
            &Constant::EmptyList,
            true,
        ),
        (
            "assert_eq!(total(\"a\"), Vec::<char>::new());".to_string(),
            &Constant::EmptyList,
            true,
        ),
        // Another value, or a use the reader does not see through.
        ("assert_eq!(total(&[]), 1);".to_string(), &zero, false),
        (
            "assert!(total(&[]));".to_string(),
            &Constant::Bool(false),
            false,
        ),
        (format!("{pin}; assert_eq!(total(&[7]), 7);"), &zero, false),
        (
            format!("{pin}; let r = total(&[7]); assert_eq!(r, 7);"),
            &zero,
            false,
        ),
        (
            "assert_eq!(total(&[]), EXPECTED);".to_string(),
            &zero,
            false,
        ),
        ("assert_ne!(total(&[]), 0);".to_string(), &zero, false),
        // Setup and a loop around the pin run nothing else.
        (
            format!("let c = Counter::new(vec![1]); let n = \"a\".to_string(); {pin};"),
            &zero,
            true,
        ),
        (
            "for x in [1, 2] { assert_eq!(total(x), 0); }".to_string(),
            &zero,
            true,
        ),
        // Something beside the pin can notice the new line.
        (format!("{pin}; assert_eq!(c.hits, 1);"), &zero, false),
        (format!("{pin}; assert!(v.is_empty());"), &zero, false),
        (format!("{pin}; check(&[4], 4);"), &zero, false),
        (format!("{pin}; assert_eq!(top(&[4]), 5);"), &zero, false),
        (
            format!("{pin}; let h = alias; let r = h(&[4]);"),
            &zero,
            false,
        ),
        (format!("{pin}; let r = c.top();"), &zero, false),
        (format!("{pin}; let r = vec![top(4)];"), &zero, false),
    ] {
        let source = format!("#[test]\nfn t() {{ {body} }}\n");
        assert_eq!(
            example(&source, expected, false).is_some(),
            agrees,
            "{body}"
        );
    }
}

#[test]
fn a_check_of_the_value_inside_the_removed_ok_or_some_agrees_with_it() {
    let inside = |variant| Constant::Wrapped(variant, Box::new(Constant::Integer(0)));
    let (ok, some, err) = (inside("Ok"), inside("Some"), inside("Err"));
    for (body, expected, agrees) in [
        ("assert_eq!(total(&[]).unwrap(), 0);", &ok, true),
        ("assert_eq!(total(&[]).expect(\"ok\"), 0);", &ok, true),
        ("assert_eq!(0, crate::total(&[]).unwrap());", &some, true),
        ("assert_eq!(total(&[]), Ok(0));", &ok, true),
        // Another value, or a second call that expects one.
        ("assert_eq!(total(&[4]).unwrap(), 4);", &ok, false),
        (
            "assert_eq!(total(&[]).unwrap(), 0); assert_eq!(total(&[4]).unwrap(), 4);",
            &ok,
            false,
        ),
        // The value is compared whole, or opened another way.
        ("assert_eq!(total(&[]), 0);", &ok, false),
        ("assert_eq!(total(&[]).unwrap(), Ok(0));", &ok, false),
        ("assert_eq!(total(&[]).unwrap_or(0), 0);", &ok, false),
        ("assert_eq!(total(&[]).unwrap(), 0);", &err, false),
        (
            "assert_eq!(total(&[]).unwrap(), 0);",
            &Constant::Integer(0),
            false,
        ),
        // The message runs code of its own.
        ("assert_eq!(total(&[]).expect(note()), 0);", &ok, false),
    ] {
        let source = format!("#[test]\nfn t() {{ {body} }}\n");
        assert_eq!(
            example(&source, expected, false).is_some(),
            agrees,
            "{body}"
        );
    }
}

#[test]
fn a_test_that_may_run_the_owner_unseen_keeps_the_credit() {
    let zero = Constant::Integer(0);
    let tests = "#[test]\nfn t() { assert_eq!(total(&[]), 0); }\n#[test]\nfn u() { assert_eq!(caller(), 7); }\n";
    assert!(example(tests, &zero, false).is_some());
    assert!(example(tests, &zero, true).is_none());
    let panics = "#[test]\n#[should_panic]\nfn t() { assert_eq!(total(&[]), 0); }\n";
    assert!(example(panics, &zero, false).is_none());
}

#[test]
fn a_constructor_beside_the_pin_may_be_the_other_caller() {
    let zero = Constant::Integer(0);
    let pin = "assert_eq!(total(&[]), 0);";
    for (body, agrees) in [
        (format!("let c = Counter::new(&[7]); {pin}"), false),
        (format!("let c = Counter::default(); {pin}"), false),
        (format!("let c: Counter = v.into(); {pin}"), false),
        (format!("let c: Counter = 7u32.into(); {pin}"), false),
        (
            "assert_eq!(total(&Counter::new(&[7]).0), 0);".to_string(),
            false,
        ),
        ("assert_eq!(total(&caller(7)), 0);".to_string(), false),
        // These run no function of the workspace.
        (pin.to_string(), true),
        (format!("let v: Vec<u8> = Vec::new(); {pin}"), true),
        (format!("let n = \"a\".to_string(); {pin}"), true),
        (format!("let n = String::from(\"a\"); {pin}"), true),
        (format!("let c = Counter(1); {pin}"), true),
        ("assert_eq!(total(&vec![1]), 0);".to_string(), true),
    ] {
        let source = format!("#[test]\nfn t() {{ {body} }}\n");
        assert_eq!(example(&source, &zero, true).is_some(), agrees, "{body}");
        assert!(example(&source, &zero, false).is_some(), "{body}");
    }
}
