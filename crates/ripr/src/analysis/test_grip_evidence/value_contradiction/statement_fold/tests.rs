#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::super::{Value, fold_function_value};
use super::StatementBody;

fn run(body: &str, arguments: &[i128]) -> Option<Value> {
    StatementBody::read(body)?.run(arguments)
}

#[test]
fn a_shape_the_text_does_not_decide_gives_no_answer() {
    for body in [
        // The token fold reads this one.
        "fn f(n: i32) -> i32 { n + 1 }",
        "fn f(n: i32) -> i32 { let m = other(n); m }",
        "fn f(n: i32) -> i32 { if n > 90 { panic!() } let m = n; m }",
        "fn f(n: i32) -> i32 { let m = LIMIT; m + n }",
        "fn f(n: i32) -> i32 { #[cfg(unix)] return 1; n }",
        "fn f(n: i32) -> i32 { let mut m = n; { #[cfg(unix)] { m += 1; } } m }",
        "fn f(n: i32) -> i32 { const M: i32 = 1; let m = M; m + n }",
        "fn f(n: i32) -> i32 { let Some(m) = n else { return 0 }; m }",
        "fn f(n: i32) -> i32 { let m = loop { break 4; }; m + n }",
        "fn f(n: i32) -> i32 { 'a: loop { loop { break 'a; } } n }",
        "fn f(n: i32) -> i32 { match n { LIMIT => return 1, _ => 2 } }",
        "fn f(n: i32) -> i64 { let m = n; m }",
        "fn f(n: i32, k: u8) -> i32 { let m = n; m }",
        "fn f(n: f64) -> f64 { let m = n; m }",
        "async fn f(n: i32) -> i32 { let m = n; m }",
        "impl S { fn f(n: i32) -> i32 { let m = n; m } }",
        "impl S { fn f(&self, n: i32) -> i32 { let m = n; m } }",
        "fn f(n: i32) { let m = n; }",
        "fn f() -> i32 { let m = 1; m }",
    ] {
        assert_eq!(run(body, &[3]), None, "{body}");
    }
}

#[test]
fn an_input_that_may_overflow_or_runs_long_gives_no_answer() {
    let doubled = "fn f(n: u8) -> u8 { let m = n * 2; m }";
    assert_eq!(run(doubled, &[127]), Some(Value::Int(254)));
    assert_eq!(run(doubled, &[128]), None);
    assert_eq!(run(doubled, &[256]), None);
    assert_eq!(run(doubled, &[]), None);

    let below = "fn f(n: u32) -> u32 { let m = n - 3; m + 3 }";
    assert_eq!(run(below, &[3]), Some(Value::Int(3)));
    assert_eq!(run(below, &[2]), None);

    // `wide` is an `i32`, whatever the parameter is.
    let unlinked = "fn f(n: u64) -> bool { let wide = 2_000_000_000; wide + wide > 0 && n > 0 }";
    assert_eq!(run(unlinked, &[1]), None);

    let divided = "fn f(n: i32) -> i32 { let m = 12 / n; m }";
    assert_eq!(run(divided, &[0]), None);
    assert_eq!(run(divided, &[-5]), Some(Value::Int(-2)));

    let shifted = "fn f(n: u32) -> u32 { let m = 1 << n; m }";
    assert_eq!(run(shifted, &[7]), Some(Value::Int(128)));
    assert_eq!(run(shifted, &[8]), None);

    let counted = "fn f(n: u64) -> u64 { let mut c = 0; for _ in 0..n { c += 1; } c }";
    assert_eq!(run(counted, &[100]), Some(Value::Int(100)));
    assert_eq!(run(counted, &[1_000_000]), None);
    assert_eq!(run("fn f(n: i32) -> i32 { loop {} }", &[1]), None);
}

#[test]
fn deep_nesting_is_refused_before_it_is_run() {
    let nested = |depth: usize| {
        format!(
            "fn f(n: i32) -> i32 {{ let m = {}n{}; m }}",
            "(".repeat(depth),
            ")".repeat(depth)
        )
    };
    assert_eq!(run(&nested(20), &[3]), Some(Value::Int(3)));
    assert_eq!(run(&nested(60), &[3]), None);
}

#[test]
fn the_fold_answers_for_a_body_with_statements() {
    assert_eq!(
        fold_function_value("fn f(x: i32) -> i32 { if x < 0 { return 0; } x * 2 }", &[4]),
        Some(Value::Int(8))
    );
    assert_eq!(
        fold_function_value("fn f(x: u16) -> bool { let y = x + 4; y > 9 }", &[5]),
        Some(Value::Bool(false))
    );
}
