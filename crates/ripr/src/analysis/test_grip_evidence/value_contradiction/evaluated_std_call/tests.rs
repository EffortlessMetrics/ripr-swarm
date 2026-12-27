#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::*;

/// The value `body` returns as `fn f(signature) { body }` at `arguments`,
/// spelled as Rust's `Debug` would.
fn value(signature: &str, body: &str, arguments: &[&str]) -> Option<StdValue> {
    let version = Version::read(&format!("fn f{signature} {{ {body} }}"))?;
    let arguments = arguments
        .iter()
        .zip(&version.parameters)
        .map(|(argument, (_, shape))| {
            let names = Names::Bound(BTreeMap::new());
            shape.hold(evaluate(&parse_expression(argument)?, &names, 0)?)
        })
        .collect::<Option<Vec<_>>>()?;
    version.at(&arguments)
}

fn text(value: &str) -> Option<StdValue> {
    Some(StdValue::Text(value.to_string()))
}

fn int(value: i128) -> StdValue {
    StdValue::Int(Integer { value, ty: None })
}

#[test]
fn format_specs_build_the_text_std_builds() {
    for (spec, number, expected) in [
        ("{:4}", -12, format!("{:4}", -12)),
        ("{:<4}|", 1, format!("{:<4}|", 1)),
        ("{:^4}", 1, format!("{:^4}", 1)),
        ("{:*^6}", -1, format!("{:*^6}", -1)),
        ("{:+}", 7, format!("{:+}", 7)),
        ("{:+05}", 7, format!("{:+05}", 7)),
        ("{:05}", -7, format!("{:05}", -7)),
        ("{:<05}", 7, format!("{:<05}", 7)),
        ("{:0>5}", -7, format!("{:0>5}", -7)),
        ("{:04x}", 255, format!("{:04x}", 255)),
        ("{{{}}}", 3, format!("{{{}}}", 3)),
    ] {
        assert_eq!(
            value(
                "(n: i32) -> String",
                &format!("format!(\"{spec}\", n)"),
                &[&number.to_string()],
            ),
            text(&expected),
            "{spec}"
        );
    }
    assert_eq!(
        value(
            "(s: &str) -> String",
            "format!(\"{0:é^5.2}{s:>3}\", s)",
            &["\"abc\""]
        ),
        text(&format!("{0:é^5.2}{0:>3}", "abc"))
    );
}

#[test]
fn an_unread_format_spec_has_no_value() {
    for body in [
        "format!(\"{:?}\", n)",
        "format!(\"{:#x}\", n)",
        "format!(\"{:1$}\", n, 4)",
        "format!(\"{:.2}\", n)",
        "format!(\"{n:>w$}\", w = 4)",
        "format!(\"{:x}\", -n)",
    ] {
        assert_eq!(value("(n: i32) -> String", body, &["7"]), None, "{body}");
    }
}

#[test]
fn integer_methods_follow_the_declared_width() {
    for (body, input, expected) in [
        ("n.checked_mul(3)", "100", Some(maybe(None))),
        ("n.checked_mul(3)", "10", Some(maybe(Some(int(30))))),
        ("n.checked_div(0)", "10", Some(maybe(None))),
        ("n.checked_pow(2)", "20", Some(maybe(None))),
        ("n.wrapping_mul(3)", "100", Some(int(44))),
        ("n.wrapping_sub(3)", "1", Some(int(254))),
        ("n.saturating_mul(3)", "100", Some(int(255))),
        ("n.saturating_sub(3)", "1", Some(int(0))),
        ("n.pow(2)", "20", None),
        ("n.wrapping_div(0)", "20", None),
    ] {
        assert_eq!(value("(n: u8)", body, &[input]), expected, "{body}");
    }
    // `MIN` and -1, where the exact quotient or remainder is not the answer.
    let min = "-2147483648";
    assert_eq!(value("(n: i32)", "n.checked_div(-1)", &[min]), None);
    assert_eq!(value("(n: i32)", "n.checked_rem(-1)", &[min]), None);
    // A pointer-sized result past 32 bits depends on the target.
    let large = "4294967295";
    assert_eq!(value("(n: usize)", "n.checked_mul(2)", &[large]), None);
    assert_eq!(value("(n: usize)", "n.wrapping_sub(1)", &["0"]), None);
    assert_eq!(
        value("(n: usize)", "n.checked_sub(1)", &["0"]),
        Some(maybe(None))
    );
}

#[test]
fn a_call_that_may_panic_or_is_not_listed_has_no_value() {
    for body in [
        "v.iter().copied().step_by(0).collect()",
        "v.chunks(0).count()",
        "v.get(5).copied().unwrap()",
        "v.iter().sum::<u8>()",
        "v.iter().scan(0, |a, b| Some(*b)).collect()",
        "{ log(v); v.len() }",
        "{ let mut n = 1; n }",
    ] {
        assert_eq!(value("(v: &[u8])", body, &["&[200, 100]"]), None, "{body}");
    }
    // What an unspelled `collect` built decides what its methods do.
    assert_eq!(
        value("(s: &str)", "s.chars().collect().len()", &["\"é\""]),
        None
    );
    assert_eq!(
        value(
            "(s: &str)",
            "s.chars().collect::<String>().len()",
            &["\"é\""]
        ),
        Some(int(2))
    );
}

#[test]
fn a_method_is_read_only_on_a_receiver_std_gives_it_to() {
    let one = |body: &str| {
        value(
            "(v: &[i32], s: &str, n: u32)",
            body,
            &["&[1]", "\"a\"", "1"],
        )
    };
    // Std has none of these, so each call reaches some trait.
    for body in [
        "v.skip(1)",
        "v.take(1)",
        "v.nth(0)",
        "v.step_by(1)",
        "v.count()",
        "v.next()",
        "v.rev()",
        "v.max()",
        "v.sum::<i32>()",
        "v.copied()",
        "v.filter(|x| *x > 0)",
        "v.enumerate()",
        "v.chain(v)",
        "v.iter().is_empty()",
        "v.iter().get(0)",
        "v.iter().first()",
        "v.iter().contains(&1)",
        "v.iter().chunks(1)",
        "v.iter().repeat(2)",
        "s.chars().len()",
        "s.split(',').join(\"-\")",
        "s.split(',').concat()",
        "n.abs()",
        "n.saturating_rem(2)",
        "n.saturating_div_euclid(2)",
    ] {
        assert_eq!(one(body), None, "{body}");
    }
    for body in [
        "v.iter().copied().skip(1).count()",
        "v.iter().max()",
        "v.iter().sum::<i32>()",
        "v.first()",
        "v.to_vec().len()",
        "v.chunks(1).count()",
        "v.iter().zip(v).count()",
        "s.split(',').next()",
        "n.saturating_div(2)",
        "n.wrapping_rem_euclid(2)",
    ] {
        assert!(one(body).is_some(), "{body}");
    }
}

#[test]
fn an_owner_this_module_cannot_run_is_not_read() {
    for signature in [
        "(&self)",
        "<T: Clone>(v: &[T])",
        "(v: &mut Vec<i32>)",
        "(mut n: i32)",
        "(x: f64)",
        "(v: &HashSet<i32>)",
        "(n: u128)",
    ] {
        assert!(
            Version::read(&format!("fn f{signature} {{ 1 }}")).is_none(),
            "{signature}"
        );
    }
    assert!(Version::read("async fn f(n: i32) { n }").is_none());
    assert!(Version::read("fn f<'a>(s: &'a str) -> &'a str { s }").is_some());
}

#[test]
fn only_a_change_some_input_shows_is_read() {
    let separates = |signature: &str, changed: &str, unchanged: &str| {
        let texts = [changed, unchanged].map(|body| format!("fn f{signature} {{ {body} }}"));
        Version::read(&texts[0])
            .zip(Version::read(&texts[1]))
            .is_some_and(|(changed, unchanged)| {
                some_input_separates(&changed, &unchanged, &[&texts[0], &texts[1]])
            })
    };
    for (signature, changed, unchanged) in [
        (
            "(v: &[i32])",
            "v.iter().take(300).count()",
            "v.iter().take(200).count()",
        ),
        (
            "(v: &[i32]) -> BTreeSet<i32>",
            "v.iter().copied().take(3).collect()",
            "v.iter().copied().take(2).collect()",
        ),
        ("(s: &str)", "s.trim_matches('#')", "s.trim_matches('%')"),
        (
            "(s: &str)",
            "s.splitn(3, \"::\").count()",
            "s.splitn(2, \"::\").count()",
        ),
        (
            "(s: &str, n: usize)",
            "s.replacen(\"--\", \"\", n)",
            "s.replacen(\"--\", \"+\", n)",
        ),
        ("(o: Option<u8>)", "o.unwrap_or(3)", "o.unwrap_or(4)"),
        // Samples read a literal's value, not its digits.
        (
            "(n: u64)",
            "n.checked_div(100_000)",
            "n.checked_div(200_000)",
        ),
        (
            "(n: u64)",
            "n.checked_div(0x186A0)",
            "n.checked_div(0x30D40)",
        ),
        // The largest integer has no upper neighbour.
        (
            "(o: Option<&str>)",
            "o.unwrap_or(\"170141183460469231731687303715884105727\")",
            "o.unwrap_or(\"170141183460469231731687303715884105726\")",
        ),
    ] {
        assert!(separates(signature, changed, unchanged), "{changed}");
    }
    for (signature, changed, unchanged) in [
        ("(n: i32)", "format!(\"{:>4}\", n)", "format!(\"{:4}\", n)"),
        ("(v: &[i32])", "v.len()", "v.iter().count()"),
        ("(s: &str)", "s.trim()", "s.trim_start().trim_end()"),
        // A set, which this target may be, keeps no order.
        (
            "(v: &[i32]) -> BTreeSet<i32>",
            "v.iter().copied().rev().collect()",
            "v.iter().copied().collect()",
        ),
        // One item is all this array ever holds.
        (
            "(v: &[i32; 1])",
            "v.iter().take(2).count()",
            "v.iter().take(3).count()",
        ),
    ] {
        assert!(!separates(signature, changed, unchanged), "{changed}");
    }
}

#[test]
fn a_file_that_redefines_a_std_name_is_not_read() {
    let body = "fn f(s: &str) -> String { s.repeat(3) }";
    for source in [
        "macro_rules! format { () => {}; }",
        "use heapless::Vec;",
        "use other::{Text as String};",
        "struct String;",
        "trait Rep { fn repeat(self, n: usize) -> String; }",
        "#![no_implicit_prelude]",
        "#[macro_use] extern crate other;",
        "macro_rules! vec { () => {}; }",
        "use other::pack as vec;",
        "fn broken( {",
    ] {
        assert!(rebinds_a_read_name(source, body), "{source}");
    }
    for source in [
        body,
        "use std::{string::String, vec::Vec};",
        "use crate::Other;",
        "trait Rep { fn other(self); }",
        "struct S { format: u8 }",
        "struct S; impl S { fn repeat(&self) {} }",
    ] {
        assert!(!rebinds_a_read_name(source, body), "{source}");
    }
}

#[test]
fn the_return_type_decides_what_a_bare_collect_builds() {
    let words = "[\"ab\", \"\", \"c\"]";
    let body = "v.iter().copied().take(2).collect()";
    assert_eq!(value("(v: &[&str]) -> String", body, &[words]), text("ab"));
    // Another target compares by its items, whatever it builds of them.
    let set = |body: &str| value("(v: &[&str]) -> BTreeSet<&str>", body, &["[\"ab\"]"]);
    assert!(set(body).is_some());
    assert_eq!(set(body), set("v.iter().copied().take(3).collect()"));
    assert_ne!(set(body), set("v.iter().copied().take(0).collect()"));
}

#[test]
fn a_reduction_that_overflows_on_the_way_has_no_value() {
    let sum = |tail: &str| {
        value(
            "(n: usize) -> i8",
            &format!("[127, 1, -1, 2].iter().skip(n).take(3).{tail}"),
            &["0"],
        )
    };
    // The end is 127, one step before it is 128.
    assert_eq!(sum("sum::<i8>()"), None);
    // Without a written type the step's bound is unknown.
    assert_eq!(sum("sum()"), None);
    assert_eq!(
        value("(v: &[i8]) -> i8", "v.iter().sum()", &["[127, -1, 1]"]),
        Some(int(127))
    );
    assert_eq!(
        value("(v: &[i8]) -> i8", "v.iter().sum()", &["[127, 1, -1]"]),
        None
    );
}

#[test]
fn an_array_parameter_keeps_its_length() {
    let read = |argument: &str| value("(v: &[i32; 2]) -> usize", "v.len()", &[argument]);
    assert_eq!(read("[7, 8]"), Some(int(2)));
    assert_eq!(read("[7]"), None);
    assert!(Version::read("fn f(v: [i32; N]) -> usize { v.len() }").is_none());
}

#[test]
fn an_expression_with_an_attribute_is_not_read() {
    assert!(parse_expression("&[0, 7, 8]").is_some());
    assert!(parse_expression("&[0, #[cfg(any())] 7, 8]").is_none());
    assert!(Version::read("fn f(n: i32) -> i32 { #[cfg(any())] { 1 } }").is_none());
}
