#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn read(old: &str, new: &str, params: &[&str], observed: &str) -> Option<ProjectedRead> {
    let params: Vec<String> = params.iter().map(|param| (*param).to_string()).collect();
    projected_read(
        Path::new("owner.ts"),
        &OwnerReturn {
            name: "f",
            receivers: &["ns".to_string()],
            params: &params,
            old_expression: old,
            new_expression: new,
        },
        observed,
    )
}

/// Every row was run under Node 22 on both versions: the observed
/// expression has the same value before and after the edit.
#[test]
fn a_read_that_drops_the_changed_part_hides_the_change() {
    // `name + "!"` to `name + "?"`.
    for observed in [
        r#"f("a b").split(" ")[0]"#,
        r#"f("a").slice(0, 1)"#,
        r#"f("a")[0]"#,
        r#"f("a").at(0)"#,
        r#"f("a").charAt(0)"#,
        r#"f("ab").substring(0, 2)"#,
        r#"f("a").length"#,
        r#"[...f("a")][0]"#,
        r#"f("a").charCodeAt(0)"#,
        r#"f("a").indexOf("a")"#,
        r#"parseInt(f("12"), 10)"#,
        r#"parseInt(f("12"))"#,
        r#"ns.f("a").slice(0, -1)"#,
        r#"(f("a") as string).toUpperCase().slice(0, 1)"#,
        r#"f("a b").split(" ").slice(0, 1).join("-")"#,
    ] {
        assert_eq!(
            read(r#"name + "!""#, r#"name + "?""#, &["name"], observed),
            Some(ProjectedRead::Hidden),
            "{observed}"
        );
    }
    // `amount * 0.2` to `amount * 0.21`: 2 and 2.1.
    for observed in [
        "Math.round(f(10))",
        "Math.floor(f(10))",
        "Math.trunc(f(10))",
        "f(10).toFixed(0)",
        "f(10).toFixed()",
        "f(10) | 0",
        "~~f(10)",
        "Math.min(f(10), 1)",
        "Math.max(f(10), 50)",
        "f(10) >> 4",
        "f(10) * 0",
        "f(10) - f(10)",
        "Math.round(f(10)) === 2",
        "f(10) > 1",
    ] {
        assert_eq!(
            read("amount * 0.2", "amount * 0.21", &["amount"], observed),
            Some(ProjectedRead::Hidden),
            "{observed}"
        );
    }
}

/// `parseInt` without a radix reads `0x` text in base sixteen.
#[test]
fn parse_int_without_a_radix_leaves_hex_text_unread() {
    for observed in [
        r#"parseInt(f("0x1"))"#,
        r#"parseInt(f("0X1"))"#,
        r#"parseInt(f(" -0x1"))"#,
    ] {
        assert_eq!(
            read(r#"name + "a""#, r#"name + "b""#, &["name"], observed),
            None,
            "{observed}"
        );
    }
    // Base ten stops at the `x` on both versions.
    assert_eq!(
        read(
            r#"name + "a""#,
            r#"name + "b""#,
            &["name"],
            r#"parseInt(f("0x1"), 10)"#
        ),
        Some(ProjectedRead::Hidden)
    );
}

/// The same reads on an input or an edit that the read does show.
#[test]
fn a_read_that_keeps_the_changed_part_sees_the_change() {
    for observed in [
        r#"f("a")"#,
        r#"f("a").slice(1)"#,
        r#"f("a")[1]"#,
        r#"f("a").at(-1)"#,
        r#"f("a b").split(" ")[1]"#,
        r#"f("a").charCodeAt(1)"#,
        r#"f("a").indexOf("?")"#,
        r#"f("a").toUpperCase()"#,
    ] {
        assert_eq!(
            read(r#"name + "!""#, r#"name + "?""#, &["name"], observed),
            Some(ProjectedRead::Seen),
            "{observed}"
        );
    }
    for observed in [
        "f(10)",
        "Math.round(f(250))",
        "Math.ceil(f(10))",
        "f(10).toFixed(2)",
        "Math.min(f(10), 5)",
        "f(10) * 10",
        "Math.round(f(10) * 100)",
    ] {
        assert_eq!(
            read("amount * 0.2", "amount * 0.21", &["amount"], observed),
            Some(ProjectedRead::Seen),
            "{observed}"
        );
    }
    // An edit that changes the length is seen by `.length`.
    assert_eq!(
        read(
            r#"name + "!""#,
            r#"name + "!!""#,
            &["name"],
            r#"f("a").length"#
        ),
        Some(ProjectedRead::Seen)
    );
}

#[test]
fn a_call_with_the_same_result_on_both_versions_is_same() {
    assert_eq!(
        read(
            "amount * 0.2",
            "amount * 0.21",
            &["amount"],
            "Math.round(f(0))"
        ),
        Some(ProjectedRead::Same)
    );
}

#[test]
fn anything_outside_the_subset_is_unread() {
    for observed in [
        // no owner call
        "Math.round(2.1)",
        // a free identifier, another call, another receiver
        "Math.round(f(n))",
        "round(f(10))",
        "other.f(10)",
        "Math.round(g(10))",
        // optional chains, conditionals, a regex
        "f(10)?.toFixed(0)",
        "f(10) ? 1 : 2",
        r#"String(f(10)).replace(/\./, "")"#,
        // wrong arity, spread or array argument
        "Math.round(f())",
        "Math.round(f(10, 2))",
        "Math.round(f(...xs))",
        "Math.round(f([10]))",
        // a read past the end is `undefined`
        "String(f(10))[9]",
        // a non-integer index or bound
        "[1, 2][f(10)]",
        // a `toFixed` tie
        "(f(10) + 0.4).toFixed(0)",
    ] {
        assert_eq!(
            read("amount * 0.2", "amount * 0.21", &["amount"], observed),
            None,
            "{observed}"
        );
    }
    // Text outside printable ASCII is not read.
    assert_eq!(
        read(
            r#"name + "!""#,
            r#"name + "?""#,
            &["name"],
            r#"f("é").slice(0, 1)"#
        ),
        None
    );
    // A returned expression the evaluator cannot read.
    assert_eq!(
        read(
            "lookup(amount)",
            "lookup(amount) + 1",
            &["amount"],
            "Math.round(f(10))"
        ),
        None
    );
}

#[test]
fn number_helpers_follow_javascript() {
    let round = |n: f64| math_value("round", &[Val::Num(n)]);
    assert_eq!(round(2.5), Some(Val::Num(3.0)));
    assert_eq!(round(-2.5), Some(Val::Num(-2.0)));
    assert_eq!(round(0.49999999999999994), Some(Val::Num(0.0)));
    assert!(matches!(round(-0.2), Some(Val::Num(n)) if n == 0.0 && n.is_sign_negative()));
    assert_eq!(to_int32(2.9), 2);
    assert_eq!(to_int32(-2.9), -2);
    assert_eq!(to_int32(4_294_967_298.0), 2);
    assert_eq!(to_int32(2_147_483_648.0), -2_147_483_648);
    assert_eq!(
        bitwise(BinaryOperator::ShiftRightZeroFill, -1.0, 28.0),
        Some(15.0)
    );
    assert_eq!(to_fixed(2.1, 0), Some(Val::Str("2".to_string())));
    assert_eq!(to_fixed(2.126, 2), Some(Val::Str("2.13".to_string())));
    assert_eq!(to_fixed(-0.4, 0), Some(Val::Str("-0".to_string())));
    assert_eq!(to_fixed(2.5, 0), None);
    assert_eq!(parse_int("  -12px"), Some(Val::Num(-12.0)));
    assert_eq!(parse_int("px"), None);
}
