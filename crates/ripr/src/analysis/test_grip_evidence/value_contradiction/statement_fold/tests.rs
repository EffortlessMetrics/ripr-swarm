#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::super::{Value, fold_function_value};
use super::StatementBody;

fn run(body: &str, arguments: &[i128]) -> Option<Value> {
    StatementBody::read(body)?.run(arguments)
}

/// Each function beside the same code compiled here, over the same inputs.
macro_rules! agrees {
    ($ty:ty, $(fn $name:ident($($arg:ident: $aty:ty),+) -> $ret:ty $body:block)+) => {
        $({
            fn $name($($arg: $aty),+) -> $ret $body
            let text = format!(
                "fn f({}) -> {} {}",
                [$(concat!(stringify!($arg), ": ", stringify!($aty))),+].join(", "),
                stringify!($ret),
                stringify!($body)
            );
            for a in 0..12 {
                for b in 0..12 {
                    let inputs: Vec<$ty> = vec![a, b];
                    let mut next = inputs.iter().copied();
                    let expected = (|| Some($name($({ let $arg: $aty = next.next()?; $arg }),+)))();
                    let arguments: Vec<i128> = inputs
                        .iter()
                        .take([$(stringify!($arg)),+].len())
                        .map(|input| i128::from(*input))
                        .collect();
                    assert_eq!(
                        run(&text, &arguments),
                        expected.map(|value| value.into_folded()),
                        "{text} at {arguments:?}"
                    );
                }
            }
        })+
    };
}

trait IntoFolded {
    fn into_folded(self) -> Value;
}

impl IntoFolded for i32 {
    fn into_folded(self) -> Value {
        Value::Int(i128::from(self))
    }
}

impl IntoFolded for bool {
    fn into_folded(self) -> Value {
        Value::Bool(self)
    }
}

#[test]
fn a_run_returns_what_the_compiled_function_returns() {
    agrees! { i32,
        fn early(a: i32, n: i32) -> i32 { if n > 5 { return 0; } a * n }
        fn local(a: i32, n: i32) -> i32 { let total = a + n; if total > 9 { 9 } else { total } }
        fn summed(n: i32) -> i32 { let mut sum = 0; for i in 0..n { sum += i; } sum }
        fn closed(n: i32) -> i32 { let mut sum = 0; for i in 1..=n { sum += i * i; } sum }
        fn halved(n: i32) -> i32 {
            let mut left = n;
            let mut steps = 0;
            while left > 1 { left /= 2; steps += 1; }
            steps
        }
        fn broken(a: i32, n: i32) -> i32 {
            let mut i = a;
            loop { if i >= n { break; } i += 3; if i == 7 { continue; } }
            i
        }
        fn leaves_a_loop(n: i32) -> bool {
            if n < 2 { return false; }
            for d in 2..n { if n % d == 0 { return false; } }
            true
        }
        fn shadowed(n: i32) -> i32 { let n = n + 1; { let n = n * 2; let _ = n; } n }
        fn matched(n: i32, k: i32) -> i32 {
            let step = match n { 0 => 1, 1..=3 | 7 => 2, 8.. if k > 4 => 5, _ => 3 };
            step * k
        }
        fn flagged(a: i32, n: i32) -> bool { let big = a > 3; let odd = n % 2 != 0; big ^ odd && !big || a == n }
        fn negative(a: i32, n: i32) -> i32 { let d = a - n; if d < 0 { return -d; } d }
        fn bits(a: i32, n: i32) -> i32 { let x = a << 2; (x | n) >> 1 & 13 }
        fn returned_early_in_an_operand(a: i32, n: i32) -> i32 { a + if n > 3 { return 1 } else { n } }
        fn powered(n: i32) -> i32 { let m = n.pow(2); m }
        fn narrowed(a: i32, n: i32) -> i32 { let m = (a * 30 - n * 40) as u8; m as i32 }
        fn from_the_limit(n: i32) -> i32 { let m = i32::MAX; m - n }
        fn taken_apart(a: i32, n: i32) -> i32 { let (x, y) = (n, a); x * 2 + y }
        fn borrowed(n: i32) -> i32 { let m = &n; *m + 1 }
        fn flipped(n: i32) -> i32 { let m = !n; m }
        fn another_type(n: i32) -> i32 { let m: i64 = 3; if m > 2 { n } else { 0 } }
        fn suffixed(n: i32) -> i32 { let m = 3u8; if m > 2 { n } else { 0 } }
        fn ends_in_a_return(a: i32) -> i32 { let b = a * 2; return b; }
    }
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
