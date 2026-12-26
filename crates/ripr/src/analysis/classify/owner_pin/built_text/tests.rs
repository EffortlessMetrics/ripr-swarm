#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::written;

#[test]
fn a_built_text_is_written_out_or_refused() {
    for (operand, expected) in [
        (r#"format!("item-1")"#, Some(r#""item-1""#)),
        (r#"format!("item-{}", 1)"#, Some(r#""item-1""#)),
        (
            r#"format!("{}: {} {}", "a", -3, true)"#,
            Some(r#""a: -3 true""#),
        ),
        (r#"format!("{{{}}}", "q\"")"#, Some(r#""{q\"}""#)),
        (r#"format!("{k}-{}", n)"#, Some(r#"format!("{}-{}", k, n)"#)),
        (
            r#"format!("{:?} {k:>3}", &NAME)"#,
            Some(r#"format!("{:?} {:>3}", NAME, k)"#),
        ),
        // `{}` prints these another way than they are written.
        (r#"format!("{}", 1u8)"#, Some(r#"format!("{}", 1u8)"#)),
        (r#"format!("{}", 1.0)"#, Some(r#"format!("{}", 1.0)"#)),
        (r#"format!("{}", 'x')"#, Some(r#"format!("{}", 'x')"#)),
        (r#"format!("{:?}", "a")"#, Some(r#"format!("{:?}", "a")"#)),
        (r#"format!("{}", other(1))"#, None),
        (r#"format!("{0}", 1)"#, None),
        (r#"format!("{a}", a = 1)"#, None),
        (r#"format!("{:>1$}", 1, 2)"#, None),
        (r#"format!("{}", 1, 2)"#, None),
        (r#"format!("{} {}", 1)"#, None),
        (r#"format!("a").len()"#, None),
        (r#"format!("a") + &format!("b")"#, None),
        (r#"format!(r"a")"#, None),
        (r#""a""#, None),
    ] {
        assert_eq!(written(operand).as_deref(), expected, "{operand}");
    }
}
