#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
//! Each function beside the same code compiled here, over the same inputs.

use super::context::Context;
use super::decimals::{self, FloatType};
use super::instances;
use super::machine::Machine;
use super::reader::Program;
use super::values::{Data, IntType, optional};

fn run(text: &str, arguments: &[i128]) -> Option<Data> {
    let program = Program::read(text, &Context::alone(), &[])?;
    let arguments = arguments.iter().map(|value| Data::Int(*value, None));
    Machine::owner_at(&program, arguments.collect())
}

trait Held {
    fn held(self) -> Data;
}

macro_rules! held {
    ($($ty:ty)+) => {
        $(impl Held for $ty {
            fn held(self) -> Data {
                Data::Int(i128::from(self), None)
            }
        })+
    };
}

held! { u8 i8 u16 i32 u32 i64 u64 }

impl Held for bool {
    fn held(self) -> Data {
        Data::Bool(self)
    }
}

impl<T: Held> Held for Option<T> {
    fn held(self) -> Data {
        match self {
            Some(value) => Data::Variant("Some", Some(Box::new(value.held()))),
            None => Data::Variant("None", None),
        }
    }
}

impl<T: Held, U: Held> Held for (T, U) {
    fn held(self) -> Data {
        Data::Tuple(vec![self.0.held(), self.1.held()])
    }
}

/// Compares the run of `$name` with the compiled function at every pair of the
/// inputs, and asserts that at least one of them was answered.
macro_rules! agrees {
    ($(fn $name:ident($a:ident: $aty:ty, $b:ident: $bty:ty) -> $ret:ty $body:block)+) => {
        $({
            fn $name($a: $aty, $b: $bty) -> $ret $body
            let text = format!(
                "fn f({}: {}, {}: {}) -> {} {}",
                stringify!($a), stringify!($aty), stringify!($b), stringify!($bty),
                stringify!($ret), stringify!($body)
            );
            let mut answered = 0;
            for first in [0i128, 1, 2, 5, 7, 11, 100, 127, 200, 255, -1, -3, -128] {
                for second in [0i128, 1, 2, 3, 7, 22, 100] {
                    let (Ok(a), Ok(b)) = (<$aty>::try_from(first), <$bty>::try_from(second)) else {
                        continue;
                    };
                    let Some(found) = run(&text, &[first, second]) else {
                        continue;
                    };
                    answered += 1;
                    let expected = $name(a, b).held();
                    assert!(found.same(&expected), "{text} at {first}, {second}: {found:?}");
                }
            }
            assert!(answered > 20, "{text}: {answered}");
        })+
    };
}

#[test]
fn a_run_gives_integers_the_types_rust_gives_them() {
    agrees! {
        fn cast_down(a: u32, b: u32) -> u32 { (a * 3 + b) as u8 as u32 }
        fn cast_signed(a: i32, b: i32) -> i32 { (a * b) as i8 as i32 }
        fn mixed(a: u8, b: i32) -> i32 { i32::from(a) + b }
        fn widened(a: u8, b: u32) -> u64 { u64::from(a) * u64::from(b) }
        fn wrapped(a: u8, b: u8) -> u8 { a.wrapping_add(b).wrapping_mul(3) }
        fn saturated(a: u8, b: u8) -> u8 { a.saturating_sub(b).saturating_mul(9) }
        fn saturated_signed(a: i8, b: i8) -> i8 { a.saturating_sub(b).saturating_mul(5) }
        fn checked(a: u8, b: u8) -> Option<u8> { a.checked_sub(b) }
        fn divided(a: i32, b: i32) -> Option<i32> { a.checked_div(b) }
        fn bounded(a: i32, b: i32) -> i32 { a.max(b).min(100).clamp(2, 50) }
        fn absolute(a: i32, b: i32) -> i32 { (a - b).abs() }
        fn shifted(a: u8, b: u32) -> u8 { a << b }
        fn shifted_back(a: i8, b: u32) -> i8 { a >> b }
        fn flipped(a: i8, b: u8) -> (i8, u8) { (!a, !b) }
        fn low_bits(a: i32, b: i32) -> i32 { a & b | a ^ 0xc }
        fn remainder(a: i32, b: i32) -> i32 { a % (b + 1) - a / (b + 1) }
        fn limits(a: i32, b: i32) -> bool { a > i32::MIN + b && b < i32::MAX }
        fn counted(a: u8, b: i32) -> i32 { (a > 3) as i32 + b }
    }
    let signed = "fn f(a: i32) -> i64 { a as u32 as i64 }";
    assert!(run(signed, &[-1]).is_some_and(|found| found.same(&u32::MAX.held())));
    let kept = "fn f(a: i32) -> i32 { let kept = Some(a); kept.unwrap() + 1 }";
    assert!(run(kept, &[5]).is_some_and(|found| found.same(&6u8.held())));
}

#[test]
fn a_run_takes_values_apart() {
    agrees! {
        fn swapped(a: i32, b: i32) -> (i32, i32) { let (x, y) = (b, a); (x, y) }
        fn indexed(a: i32, b: i32) -> i32 { let row = [a, b, a + b]; row[2] - row[0] }
        fn written(a: i32, b: i32) -> i32 { let mut row = [a, b]; row[1] += 1; row[1] }
        fn chosen(a: i32, b: i32) -> i32 { if let Some(x) = a.checked_div(b) { x + 1 } else { -1 } }
        fn chained(a: i32, b: i32) -> i32 {
            if let Some(x) = a.checked_div(b) && x > 1 { x } else { 0 }
        }
        fn matched(a: i32, b: i32) -> i32 {
            match (a.checked_rem(b), b) { (Some(0), _) => 1, (Some(r), 3 | 7) if r > 1 => r, _ => 9 }
        }
        fn passed_on(a: i32, b: i32) -> Option<i32> { let q = a.checked_div(b)?; Some(q + 1) }
        fn summed(a: i32, b: i32) -> i32 { let mut s = 0; for x in [a, b, 4] { s += x; } s }
        fn emptied(a: u8, b: u8) -> u8 { let mut n = b; while let Some(m) = n.checked_sub(1) { n = m; } n + a }
        fn repeated(a: i32, b: i32) -> i32 { let mut n = 0; while n < b && n < 9 { n += 2; } n + a }
        fn defaulted(a: u8, b: u8) -> u8 { a.checked_add(b).unwrap_or(7) }
        fn limited(a: i32, b: i32) -> i32 { let c = if a > b { 4 } else { 5 }; c.min(3) + c.max(a) }
    }
}

#[test]
fn a_run_follows_statements() {
    agrees! {
        fn early(a: i32, n: i32) -> i32 { if n > 5 { return 0; } a * n }
        fn local(a: i32, n: i32) -> i32 { let total = a + n; if total > 9 { 9 } else { total } }
        fn summed(n: i32, _b: i32) -> i32 { let mut sum = 0; for i in 0..n { sum += i; } sum }
        fn closed(n: i32, _b: i32) -> i32 { let mut sum = 0; for i in 1..=n { sum += i * i; } sum }
        fn halved(n: i32, _b: i32) -> i32 {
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
        fn leaves_a_loop(n: i32, _b: i32) -> bool {
            if n < 2 { return false; }
            for d in 2..n { if n % d == 0 { return false; } }
            true
        }
        fn shadowed(n: i32, _b: i32) -> i32 { let n = n + 1; { let n = n * 2; let _ = n; } n }
        fn matched(n: i32, k: i32) -> i32 {
            let step = match n { 0 => 1, 1..=3 | 7 => 2, 8.. if k > 4 => 5, _ => 3 };
            step * k
        }
        fn flagged(a: i32, n: i32) -> bool { let big = a > 3; let odd = n % 2 != 0; big ^ odd && !big || a == n }
        fn negative(a: i32, n: i32) -> i32 { let d = a - n; if d < 0 { return -d; } d }
        fn bits(a: i32, n: i32) -> i32 { let x = a << 2; (x | n) >> 1 & 0xd }
        fn returned_early_in_an_operand(a: i32, n: i32) -> i32 { a + if n > 3 { return 1 } else { n } }
        fn powered(n: i32, _b: i32) -> i32 { let m = n.pow(2); m + 1 }
        fn narrowed(a: i32, n: i32) -> i32 { let m = (a * 30 - n * 40) as i8; m as i32 }
        fn from_the_limit(n: i32, _b: i32) -> i32 { let m = i32::MAX; m - n }
        fn taken_apart(a: i32, n: i32) -> i32 { let (x, y) = (n, a); x * 2 + y }
        fn borrowed(n: i32, _b: i32) -> i32 { let m = &n; *m + 1 }
        fn flipped(n: i32, _b: i32) -> i32 { let m = !n; m - 1 }
        fn another_type(n: i32, _b: i32) -> i32 { let m: i64 = 3; if m > 2 { n } else { 0 } }
        fn suffixed(n: i32, _b: i32) -> i32 { let m = 3u8; if m > 2 { n } else { 0 } }
        fn ends_in_a_return(a: i32, _b: i32) -> i32 { let b = a * 2; return b; }
    }
}

#[test]
fn what_the_text_does_not_decide_gives_no_answer() {
    for text in [
        "fn f(a: i32) -> i32 { other(a) }",
        "fn f(a: i32) -> i32 { a.unusual() }",
        "fn f(a: i32) -> i32 { LIMIT + a }",
        "fn f(a: i32) -> i32 { let mut n = 1; let mut g = |x: i32| { n += x; n }; g(a) }",
        "fn f(a: i32) -> i32 { let mut b = a; let c = &mut b; *c += 1; b }",
        "fn f<T>(a: T) -> T { a }",
        "fn f(a: u128) -> u128 { a }",
        "fn f(a: i32) -> i32 { if a > 0 { panic!() } a }",
        "fn f(a: usize) -> usize { usize::MAX - a }",
        "fn f(a: usize) -> usize { (0 - a as i64) as usize }",
        "fn f(a: i32) -> i32 { unsafe { a } }",
        "fn f(a: i32) -> Row { Row { a } }",
        "fn f(a: i32) -> i32 { None.unwrap() }",
        "fn f(a: i32) -> i32 { let b = Err(a)?; b }",
        "fn f(a: i32) -> i32 { f(a) }",
    ] {
        assert_eq!(run(text, &[5]), None, "{text}");
    }
}

#[test]
fn the_deepest_read_and_run_fit_a_small_stack() -> Result<(), String> {
    let deepest = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let nested = |depth: usize| {
                let (open, close) = ("{ (".repeat(depth), ") }".repeat(depth));
                run(&format!("fn f(a: i32) -> i32 {{ {open}a{close} }}"), &[5])
            };
            let endless = "fn f(a: i32) -> i32 { if a > 0 { match a { _ => f(a) } } else { 0 } }";
            (
                nested(12).is_some(),
                nested(200).is_some(),
                run(endless, &[5]).is_some(),
            )
        })
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|panic| format!("the run overflowed: {panic:?}"))?;
    assert_eq!(deepest, (true, false, false));
    Ok(())
}

/// `use m::x;` in a block hides the `x` of the block around it.
#[test]
fn an_imported_name_is_not_read_as_a_local() -> Result<(), String> {
    let context = Context::alone();
    let program = Program::read("fn f() -> i32 { 1 }", &context, &[]).ok_or("the owner is read")?;
    for (import, read) in [
        ("use m::Row;", true),
        ("use m::{Row, Other as Kept};", true),
        ("use m::x;", false),
        ("use m::{Row, x};", false),
        ("use m::Row as x;", false),
        ("use m::*;", false),
        ("use m::{self};", true),
        ("#[cfg(any())] use m::Row;", false),
    ] {
        let test = format!("fn t() {{ let x = 1; {{ {import} assert_eq!(x, 1); }} }}");
        let found = program.read_test(("t", &test), None, &context).is_some();
        assert_eq!(found, read, "{import}");
    }
    Ok(())
}

#[test]
fn the_values_that_the_versions_spell_are_tried_too() {
    let owner = |limit: &str| format!("fn f(a: i32) -> i32 {{ let b = a; b.min({limit}) }}");
    let (new, old) = (owner("50"), owner("-20"));
    let tried = super::grid::separation_grid(2, &new, &old);
    assert_eq!(tried[8..], [50, -20, 20, 51, -19, 21, 49, -21]);
    assert_eq!(super::grid::separation_grid(4, &new, &old).len(), 8);
}

/// Both panic in the least value by -1, where a wider reading finds 0, and a
/// literal past its type wraps under `allow(overflowing_literals)`.
#[test]
fn a_value_past_its_type_gives_no_answer() {
    let least = i128::from(i32::MIN);
    for text in [
        "fn f(a: i32, b: i32) -> i32 { a % b }",
        "fn f(a: i32, b: i32) -> i32 { a / b }",
        "fn f(a: i32, b: i32) -> i32 { let mut c = a; c %= b; c }",
        "fn f(a: i32, b: i32) -> i32 { match a { 4_000_000_000 => 1, _ => b } }",
        "fn f(a: i32, b: i32) -> i32 { match a { 1..=4_000_000_000 => 1, _ => b } }",
        "fn f(a: i32, b: i32) -> bool { a + b < 4_000_000_000 || a == 4_000_000_000 }",
    ] {
        assert_eq!(run(text, &[least, -1]), None, "{text}");
        assert!(
            run(text, &[7, -1]).is_some() || text.contains("4_000"),
            "{text}"
        );
    }
    let checked = "fn f(a: i32, b: i32) -> Option<i32> { a.checked_rem(b) }";
    let none = i32::MIN.checked_rem(-1).held();
    assert!(run(checked, &[least, -1]).is_some_and(|found| found.same(&none)));
}

/// Each text method beside the standard library's, with the pattern as a text
/// and as a character.
#[test]
fn a_text_method_gives_what_the_standard_library_gives() {
    let text = |text: &str| Data::Text(text.to_string());
    let some = |data: Data| Data::Variant("Some", Some(Box::new(data)));
    let source = "--a-B--";
    for (body, expected) in [
        (
            "s.trim_matches('-').to_string()",
            text(source.trim_matches('-')),
        ),
        (
            "s.trim_start_matches('-').to_string()",
            text(source.trim_start_matches('-')),
        ),
        (
            "s.trim_end_matches(\"-\").to_string()",
            text(source.trim_end_matches("-")),
        ),
        ("s.replace('-', \"+\")", text(&source.replace('-', "+"))),
        ("s.to_ascii_uppercase() + \"!\"", text("--A-B--!")),
        ("s.strip_prefix(\"--\")", some(text("a-B--"))),
        ("s.strip_suffix('x')", Data::Variant("None", None)),
        ("s.split('-').nth(2)", some(text("a"))),
        ("s.rsplit(\"-\").nth(2)", some(text("B"))),
        ("s.chars().rev().last()", some(Data::Char('-'))),
        (
            "s.split_once(\"-B\")",
            some(Data::Tuple(vec![text("--a"), text("--")])),
        ),
        ("s.repeat(400)", Data::Unit),
        ("{ let mut parts = s.split('-'); parts.next() }", Data::Unit),
        ("s.split(['-', 'a']).next()", Data::Unit),
    ] {
        let owner = format!("fn f(s: &str) -> T {{ {body} }}");
        let found = Program::read(&owner, &Context::alone(), &[])
            .and_then(|program| Machine::owner_at(&program, vec![text(source)]));
        // `Unit` stands for no answer.
        assert_eq!(found.unwrap_or(Data::Unit), expected, "{body}");
    }
}

/// Each style of `format!` beside the text the macro gives here.
#[test]
fn a_format_gives_what_the_macro_gives() {
    macro_rules! formats {
        ($($format:literal, $n:ident, $s:ident, $c:ident;)+) => {[$((
            concat!("format!(\"", $format, "\", n = n)"),
            format!($format, $n, $s, $c),
        )),+]};
    }
    let (n, s, c) = (-7i32, "aé\"b", 'x');
    let rows = formats! {
        "{}|{}|{}", n, s, c;
        "{0}{0}|{1}|{2}", n, s, c;
        "{{{}}}{}{}", n, s, c;
        "{:?}|{:?}|{:?}", n, s, c;
        "{:4}|{:6}|{:3}", n, s, c;
        "{:<4}|{:>6}|{:^3}", n, s, c;
        "{:04}|{:.2}|{}", n, s, c;
        "{:^5}|{:>5.3}|{:>2}", n, s, c;
        "{:>05}|{:<5.1}|{:<2}", n, s, c;
        "{:+}|{:*^7}|{:<<3}", n, s, c;
        "{:+05}|{:é>7}|{:->3}", n, s, c;
    };
    let run = |call: &str| {
        let owner = format!("fn f(n: i32, s: &str, c: char) -> String {{ {call} }}");
        let program = Program::read(&owner, &Context::alone(), &[])?;
        let operands = vec![
            Data::Int(n.into(), None),
            Data::Text(s.to_string()),
            Data::Char(c),
        ];
        Machine::owner_at(&program, operands)
    };
    for (call, expected) in rows {
        let call = call.replace("n = n", "n, s, c");
        assert_eq!(run(&call), Some(Data::Text(expected)), "{call}");
    }
    let named = Some(Data::Text(format!("{n}{s}{c}{n:>3}")));
    assert_eq!(run("format!(\"{n}{s}{c}{n:>3}\")"), named);
    let (w, p, a, k) = (5usize, 2usize, 2.0f64 / 3.0, 200u8);
    let body =
        |call: &str| format!("fn f(a: f64, w: usize, p: usize, k: u8) -> String {{ {call} }}");
    let shown = |call: &str| {
        let owner = body(call);
        let program = Program::read(&owner, &Context::alone(), &[])?;
        let double = Data::Float(a, FloatType::named("f64"));
        let number = |value: i128, ty| Data::Int(value, IntType::named(ty));
        let operands = vec![
            double,
            number(5, "usize"),
            number(2, "usize"),
            number(200, "u8"),
        ];
        Machine::owner_at(&program, operands)
    };
    for (call, expected) in [
        ("{a}", format!("{a}")),
        ("{a:?}|{:.1?}|{w:?}", format!("{a:?}|{a:.1?}|{w:?}")),
        (
            "{a:w$.p$}|{a:<8.1}|{a:08.3}",
            format!("{a:w$.p$}|{a:<8.1}|{a:08.3}"),
        ),
        ("{a:+.3}|{k:0w$}|{k:w$}", format!("{a:+.3}|{k:0w$}|{k:w$}")),
        (
            "{k:x}|{k:#X}|{k:#06x}|{k:06x}",
            format!("{k:x}|{k:#X}|{k:#06x}|{k:06x}"),
        ),
        (
            "{k:o}|{k:#o}|{k:010b}|{k:#b}|{k:>9b}",
            format!("{k:o}|{k:#o}|{k:010b}|{k:#b}|{k:>9b}"),
        ),
    ] {
        let operand = if call.contains("{:") { ", a" } else { "" };
        let call = format!("format!(\"{call}\"{operand})");
        assert_eq!(shown(&call), Some(Data::Text(expected)), "{call}");
    }
    for (call, expected) in [
        (
            "format!(\"{:1$}|{v}\", k, w, v = w + 1)",
            format!("{:1$}|{v}", k, w, v = w + 1),
        ),
        ("format!(\"{:x}\", -1i8)", format!("{:x}", -1i8)),
        (
            "format!(\"{:?}\", (Some(k), \"a\", 'b'))",
            format!("{:?}", (Some(k), "a", 'b')),
        ),
        (
            "format!(\"{:?}\", vec![Some(a), None])",
            format!("{:?}", vec![Some(a), None]),
        ),
        ("format!(\"{:.1?}\", (a,))", format!("{:.1?}", (a,))),
    ] {
        assert_eq!(shown(call), Some(Data::Text(expected)), "{call}");
    }
    // Styles, operands and spellings that are not read.
    for call in [
        "format!(\"{:#?}\", n)",
        "format!(\"{:5?}\", n)",
        "format!(\"{:e}\", n)",
        "format!(\"{:04}\", s)",
        "format!(\"{:.2}\", n)",
        "format!(\"{:99}\", n)",
        "format!(\"{:.*}\", 1, s)",
    ] {
        assert_eq!(run(call), None, "{call}");
    }
}

/// Each list method beside the standard library's.
#[test]
fn a_list_method_gives_what_the_standard_library_gives() {
    let source = [3, 1, 2, 2];
    let list = |parts: Vec<i32>| {
        let parts = parts.into_iter();
        Data::Array(
            parts
                .map(|part| Data::Int(i128::from(part), None))
                .collect(),
        )
    };
    let some = |data: Data| Data::Variant("Some", Some(Box::new(data)));
    let mut sorted = source.to_vec();
    sorted.sort();
    sorted.dedup();
    let all = source.iter();
    for (returns, body, expected) in [
        (
            "Vec<i32>",
            "v.iter().map(|x| x * 2).collect()",
            list(all.clone().map(|x| x * 2).collect()),
        ),
        (
            "Vec<i32>",
            "v.iter().filter(|x| **x > 1).copied().collect()",
            list(all.clone().filter(|x| **x > 1).copied().collect()),
        ),
        (
            "Vec<i32>",
            "v.iter().skip(1).step_by(2).copied().collect()",
            list(all.clone().skip(1).step_by(2).copied().collect()),
        ),
        (
            "Vec<i32>",
            "v.iter().take_while(|x| **x != 1).copied().collect()",
            list(all.clone().take_while(|x| **x != 1).copied().collect()),
        ),
        (
            "Vec<i32>",
            "v.iter().skip_while(|x| **x != 1).copied().collect()",
            list(all.clone().skip_while(|x| **x != 1).copied().collect()),
        ),
        (
            "Vec<i32>",
            "{ let mut w = v.to_vec(); w.sort(); w.dedup(); w }",
            list(sorted),
        ),
        (
            "Vec<i32>",
            "{ let mut w = Vec::new(); w.push(7); w.insert(0, 8); w }",
            list(vec![8, 7]),
        ),
        ("i32", "v.iter().sum()", all.clone().sum::<i32>().held()),
        (
            "i32",
            "v.iter().product::<i32>()",
            all.clone().product::<i32>().held(),
        ),
        (
            "i32",
            "v.iter().fold(9, |a, x| a - x)",
            all.clone().fold(9, |a, x| a - x).held(),
        ),
        ("Option<&i32>", "v.iter().max()", some(3i32.held())),
        (
            "Option<&i32>",
            "v.iter().find(|x| **x < 3)",
            some(1i32.held()),
        ),
        (
            "Option<usize>",
            "v.iter().position(|x| *x == 2)",
            some(2i32.held()),
        ),
        (
            "bool",
            "v.contains(&2) && v.iter().any(|x| *x > 2)",
            Data::Bool(true),
        ),
        ("bool", "v.iter().all(|x| *x > 2)", Data::Bool(false)),
        ("i32", "(1..=4).sum()", 10i32.held()),
        // No answer: a set, a closure that assigns, a local iterator.
        ("BTreeSet<i32>", "v.iter().copied().collect()", Data::Unit),
        (
            "i32",
            "{ let mut n = 0; v.iter().for_each(|x| n += x); n }",
            Data::Unit,
        ),
        (
            "Option<&i32>",
            "{ let mut all = v.iter(); all.next() }",
            Data::Unit,
        ),
    ] {
        let owner = format!("fn f(v: &[i32]) -> {returns} {{ {body} }}");
        let found = Program::read(&owner, &Context::alone(), &[])
            .and_then(|program| Machine::owner_at(&program, vec![list(source.to_vec())]))
            .unwrap_or(Data::Unit);
        // `Unit` stands for no answer.
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

/// What a function leaves in a `&mut` parameter, and the shapes in which a
/// name could stand for something the run does not write.
#[test]
fn a_mutable_parameter_keeps_what_was_written() {
    let number = |value: i128| Data::Int(value, None);
    for (body, left) in [
        ("*a += 1; *a *= 2;", Some(8)),
        ("if *a > 2 { *a = 0; return; } *a = 9;", Some(0)),
        ("let a = 5; *a = a;", None),
        ("let b = &mut *a; *b = 1;", None),
        ("let b = a; *b = 1;", None),
        ("a = a;", None),
    ] {
        let owner = format!("fn f(a: &mut i32) {{ {body} }}");
        let found = Program::read(&owner, &Context::alone(), &[])
            .and_then(|program| Machine::owner_at(&program, vec![number(3)]));
        let same = match (&found, left) {
            (Some(found), Some(left)) => found.same(&Data::Tuple(vec![Data::Unit, number(left)])),
            (found, left) => found.is_none() && left.is_none(),
        };
        assert!(same, "{body}: {found:?}");
    }
}

/// `Unit` stands for no answer.
fn answer(owner: &str, argument: Data) -> Data {
    Program::read(owner, &Context::alone(), &[])
        .and_then(|program| Machine::owner_at(&program, vec![argument]))
        .unwrap_or(Data::Unit)
}

/// The expected values are computed by Rust itself.
#[test]
fn a_decimal_number_is_computed_as_rust_computes_it() {
    let (a, b) = (2.5f64, 2.5f32);
    let double = |value| decimals::literal(value, Some(FloatType::Double));
    let single = |value: f32| decimals::literal(f64::from(value), Some(FloatType::Single));
    let int = |value: i32| Data::Int(i128::from(value), None);
    let text = |value: String| Data::Text(value);
    for (returns, body, expected) in [
        ("f64", "a * 1.1 + 0.1", double(a * 1.1 + 0.1)),
        (
            "f64",
            "{ let k = 0.1 + 0.2; a - k }",
            double(a - (0.1 + 0.2)),
        ),
        ("f64", "-a % 2.0", double(-a % 2.0)),
        ("f64", "a.round()", double(a.round())),
        ("f64", "(-a).round()", double((-a).round())),
        ("f64", "a.sqrt()", double(a.sqrt())),
        ("f64", "a.max(3.0).min(f64::MAX)", double(3.0)),
        ("f64", "f64::from(7u8) / a", double(7.0 / a)),
        ("f64", "7i64 as f64 / 1_0.0", double(0.7)),
        ("i32", "(a * 1e3) as i32", int(2_500)),
        ("u8", "(a * 1e3) as u8", int(255)),
        ("i32", "-a as i32", int(-2)),
        ("i32", "(a / 0.0) as i32", int(i32::MAX)),
        ("i32", "((a - a) / 0.0) as i32", int(0)),
        ("bool", "(a - a) / 0.0 == (a - a) / 0.0", Data::Bool(false)),
        ("bool", "f64::NAN > a", Data::Bool(false)),
        ("bool", "a >= 2.5", Data::Bool(true)),
        ("String", "a.to_string()", text(a.to_string())),
        // The size of the type, the platform, and another type decide.
        ("usize", "(a * 1e12) as usize", Data::Unit),
        ("f64", "a.powi(3)", double(a.powi(3))),
        ("f64", "a.powf(0.5)", double(a.powf(0.5))),
        (
            "f64",
            "a.sin() + a.cos().atan2(a)",
            double(a.sin() + a.cos().atan2(a)),
        ),
        ("f64", "a.exp().ln_1p()", double(a.exp().ln_1p())),
        ("f64", "a.log(3.0)", double(a.log(3.0))),
        (
            "f64",
            "a.hypot(1.0).mul_add(2.0, a)",
            double(a.hypot(1.0).mul_add(2.0, a)),
        ),
        (
            "f64",
            "a.to_radians().rem_euclid(1.0)",
            double(a.to_radians().rem_euclid(1.0)),
        ),
        ("f64", "a.gamma()", Data::Unit),
        ("f64", "a.powi(a)", Data::Unit),
        ("f64", "a.clamp(3.0, 1.0)", Data::Unit),
        ("f64", "a as f32", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(a: f64) -> {returns} {{ {body} }}"),
            double(a),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
    for (returns, body, expected) in [
        ("f32", "a * 1.1 + 0.1", single(b * 1.1 + 0.1)),
        ("f32", "a / 3.0", single(b / 3.0)),
        (
            "String",
            "(a / 3.0).to_string()",
            text((b / 3.0).to_string()),
        ),
        ("f64", "a as f64", double(2.5)),
        ("f64", "f64::from(a / 3.0)", double(f64::from(b / 3.0))),
        // Two literals round as `f32` here, which is not known where they meet.
        ("f32", "{ let k = 0.1 + 0.2; a - k }", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(a: f32) -> {returns} {{ {body} }}"),
            single(b),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
    // Another order of the same sum differs in the last digit alone.
    assert!(double((0.1 + 0.2) + 0.3).same(&double(0.1 + (0.2 + 0.3))));
    assert!(double((0.1 + 0.2) + 0.3).equals(&double(0.1 + (0.2 + 0.3))) == Some(false));
    assert!(!double(f64::INFINITY).same(&double(1.0)));
}

#[test]
fn a_character_method_and_a_parse_give_what_the_standard_library_gives() {
    let int = |value: i32| Data::Int(i128::from(value), None);
    let some = |value| optional(Some(value));
    for (returns, body, expected) in [
        ("char", "c.to_ascii_uppercase()", Data::Char('F')),
        ("Option<u32>", "c.to_digit(16)", some(int(15))),
        ("Option<u32>", "c.to_digit(10)", optional(None)),
        ("u32", "c as u32", int(102)),
        ("u8", "c as u8 - b'a'", int(5)),
        ("u8", "(c as u8).to_ascii_uppercase()", int(70)),
        ("char", "(c as u8 + 1) as char", Data::Char('g')),
        ("bool", "c.is_ascii_digit()", Data::Bool(false)),
        (
            "bool",
            "c.is_alphabetic() && !(c as u8).is_ascii_uppercase()",
            Data::Bool(true),
        ),
        ("bool", "matches(c)", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(c: char) -> {returns} {{ {body} }}"),
            Data::Char('f'),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
    let double = |value| decimals::literal(value, Some(FloatType::Double));
    for (text, returns, body, expected) in [
        (" 7", "Option<i32>", "s.trim().parse().ok()", some(int(7))),
        (" 7", "Option<i32>", "s.parse().ok()", optional(None)),
        ("300", "u8", "s.parse().unwrap_or(9)", int(9)),
        ("x", "i64", "s.parse::<i64>().unwrap_or_default()", int(0)),
        (
            "1.5",
            "f64",
            "{ let n: f64 = s.parse().unwrap(); n * 2.0 }",
            double(3.0),
        ),
        (
            "true",
            "bool",
            "s.parse().unwrap_or(false)",
            Data::Bool(true),
        ),
        (
            "7",
            "bool",
            "s.parse::<u8>().is_ok_and(|n| n > 6)",
            Data::Bool(true),
        ),
        (
            "7",
            "Result<i32, String>",
            "{ let n: i32 = s.parse().map_err(|_| \"no\".to_string())?; Ok(n + 1) }",
            Data::Variant("Ok", Some(Box::new(int(8)))),
        ),
        // Nothing says the type, the target decides, or it panics.
        ("7", "bool", "{ let n = s.parse(); n == Ok(7) }", Data::Unit),
        ("5000000000", "Option<usize>", "s.parse().ok()", Data::Unit),
        ("x", "i32", "s.parse().unwrap()", Data::Unit),
    ] {
        let owner = format!("fn f(s: &str) -> {returns} {{ {body} }}");
        let found = answer(&owner, Data::Text(text.to_string()));
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

/// A file may give a known name another meaning.
#[test]
fn a_file_with_its_own_option_or_f64_is_not_read() {
    use crate::analysis::syntax::parse_clean_source_file;
    for (source, own) in [
        ("type f64 = f32;", true),
        ("enum Option<T> { None, Some(T) }", true),
        ("use crate::small::Vec;", true),
        ("use half::f16 as f32;", true),
        (
            "use std::option::Option; use std::fmt; struct Options;",
            false,
        ),
    ] {
        let tree = parse_clean_source_file(source).map(|parse| parse.tree());
        let found = tree.map(|file| super::context::redefines_a_known_name(&file));
        assert_eq!(found, Some(own), "{source}");
    }
}

#[test]
fn a_conversion_takes_the_type_that_its_value_goes_to() {
    let int = |value: i32| Data::Int(i128::from(value), None);
    let argument = Data::Int(3, IntType::named("i32"));
    for (owner, expected) in [
        ("fn f(a: i32) -> i64 { (a + 1).into() }", int(4)),
        (
            "fn f(a: i32) -> f64 { let b: f64 = a.into(); b / 2.0 }",
            decimals::literal(1.5, Some(FloatType::Double)),
        ),
        ("fn f(a: Box<i32>) -> i32 { *Box::new(*a) }", int(3)),
        (
            "fn f(a: std::rc::Rc<i32>) -> i32 { *std::rc::Rc::new(*a) }",
            int(3),
        ),
        (
            "fn f(a: i32) -> Vec<i32> { vec![a; 2] }",
            Data::Array(vec![int(3), int(3)]),
        ),
        (
            "fn f(a: i32) -> bool { matches!(a, 1..=5 if a > 2) }",
            Data::Bool(true),
        ),
        (
            "fn f(a: i32) -> bool { matches!(a, 1 | 2) }",
            Data::Bool(false),
        ),
        // Nothing says the type, or the type is not one that a run holds.
        (
            "fn f(a: i32) -> bool { let b = a.into(); b == 3i64 }",
            Data::Unit,
        ),
        ("fn f(a: i32) -> Cents { a.into() }", Data::Unit),
        ("fn f(a: i32) -> i32 { *mine::Box::new(a) }", Data::Unit),
    ] {
        let found = answer(owner, argument.clone());
        assert!(found.same(&expected), "{owner}: {found:?}");
    }
}

/// The expected values are computed by the standard library.
#[test]
fn an_integer_a_cut_or_a_duration_gives_what_rust_gives() {
    let int = |value: i64| Data::Int(i128::from(value), None);
    for value in [-128i8, -7, -1, 0, 1, 5, 127] {
        for (body, expected) in [
            ("a.count_ones()", int(value.count_ones().into())),
            ("a.count_zeros()", int(value.count_zeros().into())),
            ("a.leading_zeros()", int(value.leading_zeros().into())),
            ("a.trailing_zeros()", int(value.trailing_zeros().into())),
            ("a.unsigned_abs() as u32", int(value.unsigned_abs().into())),
            (
                "a.signum() as u32",
                int(i64::from(i32::from(value.signum()).cast_unsigned())),
            ),
            ("a.rem_euclid(3) as u32", int(value.rem_euclid(3).into())),
            (
                "a.div_euclid(-1) as u32",
                match value.checked_div_euclid(-1) {
                    Some(found) => int(i64::from(i32::from(found).cast_unsigned())),
                    None => Data::Unit,
                },
            ),
        ] {
            let owner = format!("fn f(a: i8) -> u32 {{ {body} }}");
            let found = answer(&owner, Data::Int(value.into(), IntType::named("i8")));
            assert!(found.same(&expected), "{body} at {value}: {found:?}");
        }
    }
    let number = Data::Int(1_500, IntType::named("u64"));
    for (returns, body, expected) in [
        ("u64", "Duration::from_millis(a).as_secs()", int(1)),
        (
            "u64",
            "Duration::from_millis(a).as_millis() as u64",
            int(1_500),
        ),
        (
            "bool",
            "std::time::Duration::from_secs(a) > Duration::ZERO",
            Data::Bool(true),
        ),
        (
            "Duration",
            "Duration::from_secs(1) - Duration::from_secs(a)",
            Data::Unit,
        ),
        ("u64", "a.div_ceil(1_000)", int(2)),
        ("u64", "a.abs_diff(2_000)", int(500)),
        ("u64", "std::cmp::min(a, 7)", int(7)),
        ("u64", "{ assert!(a > 5, \"{a}\"); a }", int(1_500)),
        ("u64", "{ assert!(a < 5); a }", Data::Unit),
        (
            "u64",
            "if a > 5 { a } else { panic!(\"small {a}\") }",
            int(1_500),
        ),
        ("u64", "if a < 5 { a } else { unreachable!() }", Data::Unit),
        (
            "u64",
            "{ println!(\"{a} {}\", a + 1); log::debug!(\"x\"); a }",
            int(1_500),
        ),
        ("u64", "{ println!(\"{}\", other(a)); a }", Data::Unit),
        ("u64", "{ mine::info!(\"{a}\"); a }", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(a: u64) -> {returns} {{ {body} }}"),
            number.clone(),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
    for (character, expected) in [('b', true), ('g', false), ('Z', false)] {
        let body = "matches!(c, 'a'..='f')";
        let found = answer(
            &format!("fn f(c: char) -> bool {{ {body} }}"),
            Data::Char(character),
        );
        assert!(found.same(&Data::Bool(expected)), "{character}: {found:?}");
    }
    let text = |text: &str| Data::Text(text.to_string());
    for (body, expected) in [
        ("&s[1..]", text("b\u{e9}")),
        ("&s[..=1]", text("ab")),
        ("&s[..]", text("ab\u{e9}")),
        // Inside a character, past the end, and a start behind the end.
        ("&s[3..]", Data::Unit),
        ("&s[..9]", Data::Unit),
        ("&s[2..1]", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(s: &str) -> &str {{ {body} }}"),
            text("ab\u{e9}"),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

#[test]
fn a_constant_of_the_body_and_a_let_else_run_as_written() {
    let int = |value: i128| Data::Int(value, None);
    for (body, at, expected) in [
        ("const STEP: i32 = 2; a * STEP", 3, int(6)),
        ("let b = a * STEP; const STEP: i32 = -1 + 3; b", 3, int(6)),
        (
            "const TWO: i32 = 2; const FOUR: i32 = TWO * TWO; a + FOUR",
            3,
            int(7),
        ),
        // Which `STEP` is meant, and what a local's name says, is not read.
        (
            "const STEP: i32 = 2; { const STEP: i32 = 3; a * STEP }",
            3,
            Data::Unit,
        ),
        ("const STEP: i32 = STEP; a * STEP", 3, Data::Unit),
        ("{ const STEP: i32 = 2; } a", 3, Data::Unit),
        ("let Some(b) = Some(a) else { return 0 }; b", 3, int(3)),
        (
            "let (a, Some(_)) = (9, None::<i32>) else { return a }; a",
            3,
            int(3),
        ),
        ("let (a, 1) = (9, a) else { return a }; a", 3, int(3)),
        ("let (a, 1) = (9, a) else { return a }; a", 1, int(9)),
        ("let 1..=5 = a else { panic!() }; a", 3, int(3)),
        ("let 1..=5 = a else { panic!() }; a", 7, Data::Unit),
        (
            "let mut n = a; loop { let 1.. = n else { break }; n -= 2; } n",
            3,
            int(-1),
        ),
    ] {
        let found = answer(
            &format!("fn f(a: i32) -> i32 {{ {body} }}"),
            Data::Int(at, IntType::named("i32")),
        );
        assert!(found.same(&expected), "{body} at {at}: {found:?}");
    }
}

#[test]
fn only_a_list_of_lifetimes_leaves_the_name_of_a_type() {
    use super::context::without_lifetimes;
    for (spelled, name) in [
        ("Row<'a>", "Row"),
        ("Row<'a, '_>", "Row"),
        ("Row<'a, i32>", "Row<'a, i32>"),
        ("Row<i32>", "Row<i32>"),
        ("Row", "Row"),
        ("&Row<'a>", "&Row"),
    ] {
        assert_eq!(without_lifetimes(spelled), name);
    }
}

#[test]
fn a_conversion_that_may_fail_and_a_flat_list_give_what_rust_gives() {
    for value in [-1i64, 0, 127, 255, 256, i64::MAX] {
        let at = || Data::Int(value.into(), IntType::named("i64"));
        for (body, expected) in [
            ("u8::try_from(a).is_ok()", Some(u8::try_from(value).is_ok())),
            (
                "i8::try_from(a) == Ok(127)",
                Some(i8::try_from(value) == Ok(127)),
            ),
            (
                "u8::try_from(a).ok() == None",
                Some(u8::try_from(value).is_err()),
            ),
            // Past 32 bits it depends on the target.
            (
                "usize::try_from(a).is_err()",
                (value != i64::MAX).then_some(value < 0),
            ),
        ] {
            let found = answer(&format!("fn f(a: i64) -> bool {{ {body} }}"), at());
            let expected = expected.map_or(Data::Unit, Data::Bool);
            assert!(found.same(&expected), "{body} at {value}: {found:?}");
        }
    }
    for (body, expected) in [
        ("[Some(a), None, Some(3)].iter().flatten().sum()", 5),
        ("vec![vec![a, 1], vec![4]].into_iter().flatten().sum()", 7),
    ] {
        let at = Data::Int(2, IntType::named("i32"));
        let found = answer(&format!("fn f(a: i32) -> i32 {{ {body} }}"), at);
        assert!(found.same(&Data::Int(expected, None)), "{body}: {found:?}");
    }
}

/// The expected values are computed by the standard library.
#[test]
fn an_order_and_the_parts_of_a_text_or_a_list_are_those_rust_gives() {
    use std::cmp::Ordering;
    let ordering = |found: Ordering| match found {
        Ordering::Less => Data::Variant("Less", None),
        Ordering::Equal => Data::Variant("Equal", None),
        Ordering::Greater => Data::Variant("Greater", None),
    };
    for value in [-1i32, 2, 5] {
        for (body, expected) in [
            ("a.cmp(&2)", ordering(value.cmp(&2))),
            ("2.cmp(&a)", ordering(2.cmp(&value))),
            ("a.cmp(&2).reverse()", ordering(value.cmp(&2).reverse())),
            (
                "a.cmp(&2).then(std::cmp::Ordering::Less)",
                ordering(value.cmp(&2).then(Ordering::Less)),
            ),
            ("a.partial_cmp(&2).unwrap()", ordering(value.cmp(&2))),
            (
                "match a.cmp(&2) { Ordering::Less => Ordering::Equal, other => other }",
                ordering(value.max(2).cmp(&2)),
            ),
            ("(1, a).cmp(&(1, 2))", ordering(value.cmp(&2))),
            (
                "[a, 9].cmp(&[2])",
                ordering([value, 9].as_slice().cmp(&[2])),
            ),
            // Some other `Ordering`, and one of a type that may have its own.
            ("mine::Ordering::Less", Data::Unit),
            ("Some(a).cmp(&None)", Data::Unit),
        ] {
            let found = answer(
                &format!("fn f(a: i32) -> Ordering {{ {body} }}"),
                Data::Int(value.into(), IntType::named("i32")),
            );
            assert!(found.same(&expected), "{body} at {value}: {found:?}");
        }
        let order = value.cmp(&2);
        for (name, expected) in [
            ("is_lt", order.is_lt()),
            ("is_le", order.is_le()),
            ("is_gt", order.is_gt()),
            ("is_ge", order.is_ge()),
            ("is_eq", order.is_eq()),
            ("is_ne", order.is_ne()),
        ] {
            let found = answer(
                &format!("fn f(a: i32) -> bool {{ a.cmp(&2).{name}() }}"),
                Data::Int(value.into(), IntType::named("i32")),
            );
            assert!(
                found.same(&Data::Bool(expected)),
                "{name} at {value}: {found:?}"
            );
        }
    }
    let text = |text: &str| Data::Text(text.to_string());
    for (body, expected) in [
        (
            "s.splitn(2, ',').collect()",
            "a,b\u{e9},c".splitn(2, ',').collect::<Vec<_>>(),
        ),
        ("s.splitn(0, ',').collect()", Vec::new()),
        (
            "s.rsplitn(2, \",\").collect()",
            "a,b\u{e9},c".rsplitn(2, ',').collect(),
        ),
        (
            "{ let (a, b) = s.split_at(2); vec![b, a] }",
            vec!["b\u{e9},c", "a,"],
        ),
        (
            "s.char_indices().filter(|(at, _)| *at == 5).map(|(_, c)| c.to_string()).collect()",
            vec![","],
        ),
    ] {
        let found = answer(
            &format!("fn f(s: &str) -> Vec<String> {{ {body} }}"),
            text("a,b\u{e9},c"),
        );
        let expected = Data::Array(expected.into_iter().map(text).collect());
        assert!(found.same(&expected), "{body}: {found:?}");
    }
    // Inside a character it panics.
    let found = answer(
        "fn f(s: &str) -> usize { s.split_at(4).0.len() }",
        text("a,b\u{e9},c"),
    );
    assert!(found.same(&Data::Unit), "{found:?}");
}

#[test]
fn a_function_named_for_a_closure_is_called_with_each_part() {
    let int = |value: i128| Data::Int(value, None);
    for (body, expected) in [
        (
            "[\"ab\", \"c\"].iter().map(str::len).sum::<usize>() as i32 + a",
            int(6),
        ),
        ("[a, 5].iter().copied().fold(0, i32::max)", int(5)),
        ("[a, 5].iter().copied().fold(1, i32::wrapping_mul)", int(15)),
        (
            "[a, 5, 2].iter().copied().reduce(|x, y| x * y).unwrap()",
            int(30),
        ),
        (
            "Vec::<i32>::new().into_iter().reduce(i32::max).map_or(a, |b| b)",
            Data::Unit,
        ),
        (
            "[a, 5].iter().take(0).copied().reduce(i32::max).unwrap_or(9)",
            int(9),
        ),
        (
            "[a].iter().map(ToString::to_string).collect::<Vec<String>>().len() as i32",
            int(1),
        ),
        (
            "[-a].iter().copied().map(i32::abs).map(Some).flatten().sum()",
            int(3),
        ),
        (
            "[a, 5, 9].windows(2).map(|w| w[1] - w[0]).product()",
            int(8),
        ),
        ("[a, 5, 9].chunks(2).map(|c| c[0]).sum()", int(12)),
        (
            "{ let v = [a, 5, 9]; let (x, y) = v.split_at(1); x[0] * y[1] }",
            int(27),
        ),
        ("[a, 5].split_first().map_or(0, |(h, t)| h * t[0])", int(15)),
        // No such function, one that panics, and one with other arguments.
        ("[a].iter().map(other).sum()", Data::Unit),
        ("[a, 5].chunks(0).map(|c| c[0]).sum()", Data::Unit),
        ("{ let v = [a]; v.split_at(2).0[0] }", Data::Unit),
        ("[a].iter().copied().map(i32::max).sum()", Data::Unit),
    ] {
        let found = answer(
            &format!("fn f(a: i32) -> i32 {{ {body} }}"),
            Data::Int(3, IntType::named("i32")),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

#[test]
fn a_list_collects_into_a_result_or_an_option() {
    let text = |text: &str| Data::Text(text.to_string());
    let holds = |variant, value| Data::Variant(variant, Some(Box::new(value)));
    let numbers = |numbers: &[i128]| {
        Data::Array(
            numbers
                .iter()
                .map(|number| Data::Int(*number, None))
                .collect(),
        )
    };
    for (at, returns, body, expected) in [
        (
            "ab",
            "Result<String, E>",
            "Ok(s.chars().rev().collect())",
            holds("Ok", text("ba")),
        ),
        (
            "1,2",
            "Result<Vec<i32>, E>",
            "s.split(',').map(|s| s.parse::<i32>().map_err(|_| 0)).collect()",
            holds("Ok", numbers(&[1, 2])),
        ),
        (
            "1,x,y",
            "Result<Vec<i32>, String>",
            "s.split(',').map(|s| s.parse::<i32>().map_err(|_| s.to_string())).collect()",
            holds("Err", text("x")),
        ),
        (
            "1,2",
            "Option<i32>",
            "Some(s.split(',').map(|s| s.parse::<i32>().ok()).collect::<Option<Vec<_>>>()?.iter().sum())",
            holds("Some", Data::Int(3, None)),
        ),
        (
            "1,2",
            "Vec<i32>",
            "s.split(',').map(|s| s.parse::<i32>().ok()).collect::<Option<Vec<i32>>>().unwrap_or_default()",
            numbers(&[1, 2]),
        ),
        (
            "1,x",
            "Vec<i32>",
            "s.split(',').map(|s| s.parse::<i32>().ok()).collect::<Option<Vec<i32>>>().unwrap_or_default()",
            numbers(&[]),
        ),
        ("", "Vec<i32>", "Vec::<i32>::new()", numbers(&[])),
        ("", "Vec<i32>", "Vec::from([1, 2])", numbers(&[1, 2])),
        // What makes the empty value of an unknown type is not known.
        (
            "x",
            "usize",
            "{ let n = s.parse::<i32>().ok().unwrap_or_default(); 1 }",
            Data::Unit,
        ),
        (
            "1,x",
            "Option<Vec<i32>>",
            "s.split(',').map(|s| s.parse::<i32>().ok()).collect()",
            Data::Variant("None", None),
        ),
        (
            "",
            "Result<Vec<i32>, E>",
            "s.lines().map(|s| s.parse::<i32>()).collect()",
            holds("Ok", numbers(&[])),
        ),
        (
            "a",
            "Result<i32, Box<dyn std::error::Error>>",
            "Err(s.into())",
            holds("Err", text("a")),
        ),
        (
            "a",
            "Result<i32, Box<dyn Error + Send>>",
            "Err(s.into())",
            holds("Err", text("a")),
        ),
        // Another type, an error that is no text, and parts of another kind.
        (
            "a",
            "Result<i32, Box<dyn ErrorKind>>",
            "Err(s.into())",
            Data::Unit,
        ),
        ("a", "Result<i32, Failure>", "Err(s.into())", Data::Unit),
        ("a", "Result<String, E>", "s.chars().collect()", Data::Unit),
        (
            "a",
            "Outcome<String, E>",
            "Ok(s.chars().collect())",
            Data::Unit,
        ),
    ] {
        let found = answer(
            &format!("fn f(s: &str) -> {returns} {{ {body} }}"),
            text(at),
        );
        assert!(found.same(&expected), "{returns} {body}: {found:?}");
    }
}

#[test]
fn a_closure_in_a_local_and_a_function_in_the_body_run_as_written() {
    let int = |value: i128| Data::Int(value, None);
    for (body, expected) in [
        ("let g = |x: i32| x * 2; g(a) + g(1)", int(8)),
        ("let n = 5; let g = |x| x + n; g(a)", int(8)),
        (
            "let g = |x| x + a; [1, 2].iter().copied().map(g).sum()",
            int(9),
        ),
        (
            "let g = |x: i32| { if x > 2 { return 0; } x }; g(a) + g(2)",
            int(2),
        ),
        ("fn g(x: i32) -> i32 { x * 2 } g(a) + 1", int(7)),
        (
            "fn g(x: i32) -> i32 { x * 2 } [a].iter().copied().map(g).sum()",
            int(6),
        ),
        // What the closure read may have another value or meaning by then.
        (
            "let mut n = 5; let g = move |x: i32| x + n; n = 1; g(a) + n",
            Data::Unit,
        ),
        (
            "let n = 5; let g = |x: i32| x + n; let n = 1; g(a) + n",
            Data::Unit,
        ),
        (
            "let g = |x: i32| x + 1; let g = |x: i32| x + 2; g(a)",
            Data::Unit,
        ),
        // Out of its block it is some other function.
        ("{ let g = |x: i32| x + 1; g(1); } g(a)", Data::Unit),
        // One that calls itself, and one beside another item.
        (
            "fn g(x: i32) -> i32 { if x < 1 { 0 } else { g(x - 1) } } g(a)",
            Data::Unit,
        ),
        (
            "const N: i32 = 2; fn g(x: i32) -> i32 { x * N } g(a)",
            Data::Unit,
        ),
        (
            "let mut n = 0; let mut g = |x: i32| { n += x; n }; g(a)",
            Data::Unit,
        ),
    ] {
        let found = answer(
            &format!("fn f(a: i32) -> i32 {{ {body} }}"),
            Data::Int(3, IntType::named("i32")),
        );
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

/// The expected values are computed by the standard library.
#[test]
fn an_integer_turned_rounded_or_read_from_digits_gives_what_rust_gives() {
    let pair = |(value, past): (i8, bool)| {
        Data::Tuple(vec![Data::Int(value.into(), None), Data::Bool(past)])
    };
    let maybe = |value: Option<i8>| match value {
        Some(value) => Data::Variant("Some", Some(Box::new(Data::Int(value.into(), None)))),
        None => Data::Variant("None", None),
    };
    for value in [-128i8, -7, -1, 0, 1, 5, 127] {
        let int = |value: i8| Data::Int(value.into(), None);
        for (returns, body, expected) in [
            ("i8", "a.rotate_left(1)", int(value.rotate_left(1))),
            ("i8", "a.rotate_right(3)", int(value.rotate_right(3))),
            ("i8", "a.rotate_left(8)", int(value)),
            ("i8", "a.swap_bytes()", int(value)),
            ("i8", "a.reverse_bits()", int(value.reverse_bits())),
            (
                "(i8, bool)",
                "a.overflowing_add(1)",
                pair(value.overflowing_add(1)),
            ),
            (
                "(i8, bool)",
                "a.overflowing_sub(9)",
                pair(value.overflowing_sub(9)),
            ),
            (
                "(i8, bool)",
                "a.overflowing_mul(-3)",
                pair(value.overflowing_mul(-3)),
            ),
            ("Option<i8>", "a.checked_abs()", maybe(value.checked_abs())),
            ("Option<i8>", "a.checked_neg()", maybe(value.checked_neg())),
        ] {
            let owner = format!("fn f(a: i8) -> {returns} {{ {body} }}");
            let found = answer(&owner, Data::Int(value.into(), IntType::named("i8")));
            assert!(found.same(&expected), "{body} at {value}: {found:?}");
        }
    }
    for value in [0u32, 1, 3, 4, 1_000, 0x8000_0001, u32::MAX] {
        let int = |value: Option<u32>| match value {
            Some(value) => Data::Int(value.into(), None),
            None => Data::Unit,
        };
        for (body, expected) in [
            ("a.swap_bytes()", Some(value.swap_bytes())),
            ("a.ilog2()", value.checked_ilog2()),
            ("a.ilog10()", value.checked_ilog10()),
            ("a.next_power_of_two()", value.checked_next_power_of_two()),
            ("a.next_multiple_of(4)", value.checked_next_multiple_of(4)),
        ] {
            let owner = format!("fn f(a: u32) -> u32 {{ {body} }}");
            let found = answer(&owner, Data::Int(value.into(), IntType::named("u32")));
            assert!(found.same(&int(expected)), "{body} at {value}: {found:?}");
        }
    }
    for text in ["", "7", "+7", "-7", "-0", "ff", "100", "+-1", "g"] {
        for radix in [10u32, 16] {
            let owner =
                format!("fn f(s: &str) -> Option<u8> {{ u8::from_str_radix(s, {radix}).ok() }}");
            let found = answer(&owner, Data::Text(text.to_string()));
            let expected = u8::from_str_radix(text, radix).ok();
            let expected = expected.map(|value| Data::Int(value.into(), None));
            let expected = super::values::optional(expected);
            assert!(found.same(&expected), "{text} at {radix}: {found:?}");
        }
    }
}

/// The expected values are computed by the standard library.
#[test]
fn a_text_cut_by_a_closure_or_once_gives_what_rust_gives() {
    let list = |parts: Vec<&str>| {
        let parts = parts.into_iter();
        Data::Array(parts.map(|part| Data::Text(part.to_string())).collect())
    };
    let digit = |c: char| c.is_numeric();
    for text in ["", "a1b2", "11", "1,2,", ",a"] {
        for (body, expected) in [
            (
                "s.split(char::is_numeric).collect()",
                text.split(digit).collect(),
            ),
            (
                "s.split(|c: char| c.is_numeric()).collect()",
                text.split(digit).collect(),
            ),
            (
                "s.matches(char::is_numeric).collect()",
                text.matches(digit).collect(),
            ),
            ("s.matches(\"1\").collect()", text.matches('1').collect()),
            (
                "s.split_inclusive(',').collect()",
                text.split_inclusive(',').collect(),
            ),
            (
                "s.split_terminator(',').collect()",
                text.split_terminator(',').collect(),
            ),
            (
                "vec![s.trim_matches(char::is_numeric)]",
                vec![text.trim_matches(digit)],
            ),
            (
                "vec![s.trim_start_matches(char::is_numeric)]",
                vec![text.trim_start_matches(digit)],
            ),
            (
                "vec![s.trim_end_matches(char::is_numeric)]",
                vec![text.trim_end_matches(digit)],
            ),
            (
                "vec![s.replacen('1', \"x\", 1)]",
                vec![text.replacen('1', "x", 1).as_str()],
            ),
            (
                "vec![s.contains(char::is_numeric).to_string()]",
                vec![text.contains(digit).to_string().as_str()],
            ),
        ] {
            let owner = format!("fn f(s: &str) -> Vec<String> {{ {body} }}");
            let found = answer(&owner, Data::Text(text.to_string()));
            assert!(found.same(&list(expected)), "{body} at {text}: {found:?}");
        }
    }
}

#[test]
fn a_list_is_sorted_or_cut_by_a_closure_as_rust_does() {
    let pairs = |pairs: &[(i32, i32)]| {
        let int = |value: i32| Data::Int(value.into(), IntType::named("i32"));
        let pairs = pairs.iter();
        Data::Array(
            pairs
                .map(|(a, b)| Data::Tuple(vec![int(*a), int(*b)]))
                .collect(),
        )
    };
    let given = [(2, 1), (1, 2), (3, 1), (1, 1)];
    let mut by_first = given;
    by_first.sort_by_key(|pair| pair.0);
    let mut by_last = given;
    by_last.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut kept = given.to_vec();
    kept.retain(|pair| pair.0 > 1);
    let mut swapped = given;
    swapped.swap(0, 3);
    let greatest = given.iter().copied().max_by_key(|pair| pair.1);
    let least = given.iter().copied().min_by(|a, b| a.0.cmp(&b.0));
    for (body, expected) in [
        ("let mut a = a; a.sort_by_key(|p| p.0); a", pairs(&by_first)),
        (
            "let mut a = a; a.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0))); a",
            pairs(&by_last),
        ),
        ("let mut a = a; a.retain(|p| p.0 > 1); a", pairs(&kept)),
        ("let mut a = a; a.swap(0, 3); a", pairs(&swapped)),
        (
            "a.iter().copied().max_by_key(|p| p.1).into_list(); a",
            Data::Unit,
        ),
        (
            "vec![a.iter().copied().max_by_key(|p| p.1).unwrap()]",
            pairs(&[greatest.unwrap_or_default()]),
        ),
        (
            "vec![a.iter().copied().min_by(|a, b| a.0.cmp(&b.0)).unwrap()]",
            pairs(&[least.unwrap_or_default()]),
        ),
        // Two that compare as equal may come out either way.
        (
            "let mut a = a; a.sort_unstable_by_key(|p| p.0); a",
            Data::Unit,
        ),
        ("let mut a = a; a.swap(0, 4); a", Data::Unit),
    ] {
        let owner = format!("fn f(a: Vec<(i32, i32)>) -> Vec<(i32, i32)> {{ {body} }}");
        let found = answer(&owner, pairs(&given));
        assert!(found.same(&expected), "{body}: {found:?}");
    }
}

#[test]
fn a_value_is_taken_out_of_its_place() {
    for (ty, body, expected) in [
        ("Option<i32>", "let b = a.take(); (a, b)", "(None, Some(3))"),
        (
            "Option<i32>",
            "a.take(); let b = a.take(); (a, b)",
            "(None, None)",
        ),
        ("i32", "let b = std::mem::take(&mut a); (a, b)", "(0, 3)"),
        (
            "i32",
            "let b = std::mem::replace(&mut a, 7); (a, b)",
            "(7, 3)",
        ),
        (
            "Option<i32>",
            "let b = std::mem::replace(&mut a, Some(7)); (a, b)",
            "(Some(7), Some(3))",
        ),
    ] {
        let given = if ty == "i32" { "3" } else { "Some(3)" };
        let made = |body: &str| {
            answer(
                &format!("fn f(n: i32) -> ({ty}, {ty}) {{ {body} }}"),
                Data::Int(0, None),
            )
        };
        let found = made(&format!("let mut a: {ty} = {given}; {body}"));
        assert!(!matches!(found, Data::Unit), "{body} is evaluated");
        assert!(found.same(&made(expected)), "{body}: {found:?}");
    }
}

/// Each spelling that stands for the parameters of a function.
#[test]
fn a_generic_function_is_spelled_with_types() {
    let spelled = |text: &str| {
        let found = instances::of_versions([text, text]).into_iter();
        found.map(|[current, _]| current).collect::<Vec<_>>()
    };
    let one = |text: &str| spelled(text).into_iter().next().unwrap_or_default();
    for (text, expected) in [
        ("fn f(a: u8) -> u8 { a }", "fn f(a: u8) -> u8 { a }"),
        (
            "fn f<T: Copy>(a: T, b: &[T]) -> Option<T> { b.first().map(|b| T::max(a, *b)) }",
            "fn f(a: i32, b: &[i32]) -> Option<i32> { b.first().map(|b| i32::max(a, *b)) }",
        ),
        (
            "fn f<S>(s: S) -> usize where S: AsRef<str> { s.as_ref().len() }",
            "fn f(s: String) -> usize  { s.as_ref().len() }",
        ),
        (
            "fn f<T, const N: usize>(v: &[T; N]) -> [T; N] { g(N) }",
            "fn f(v: &Vec<i32>) -> Vec<i32> { g((v.len())) }",
        ),
    ] {
        assert_eq!(one(text), expected);
    }
    assert_eq!(spelled("fn f<T>(a: T) {}").len(), 8);
    assert_eq!(spelled("fn f<const N: usize>(v: [u8; N]) {}").len(), 1);
    for text in [
        "fn f<F: Fn(u8) -> u8>(g: F) -> u8 { g(1) }",
        "fn f<const N: usize>() -> usize { N }",
        "fn f<const N: usize>(v: [u8; N]) -> usize { let v = [1]; N }",
    ] {
        // Read as they stand, which gives no answer.
        assert_eq!(spelled(text), [text.to_string()], "{text}");
    }
}
