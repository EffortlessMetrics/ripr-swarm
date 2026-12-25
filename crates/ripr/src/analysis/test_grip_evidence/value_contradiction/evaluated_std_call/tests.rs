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
    ] {
        assert!(separates(signature, changed, unchanged), "{changed}");
    }
    for (signature, changed, unchanged) in [
        ("(n: i32)", "format!(\"{:>4}\", n)", "format!(\"{:4}\", n)"),
        ("(v: &[i32])", "v.len()", "v.iter().count()"),
        ("(s: &str)", "s.trim()", "s.trim_start().trim_end()"),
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
