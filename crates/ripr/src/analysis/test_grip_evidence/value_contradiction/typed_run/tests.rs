#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
//! Each function beside the same code compiled here, over the same inputs.

use super::context::Context;
use super::machine::Machine;
use super::reader::Program;
use super::values::Data;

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
        "fn f(a: i32) -> i32 { let g = |x: i32| x; g(a) }",
        "fn f(a: i32) -> i32 { let mut b = a; let c = &mut b; *c += 1; b }",
        "fn f<T>(a: T) -> T { a }",
        "fn f(a: u128) -> u128 { a }",
        "fn f(a: i32) -> i32 { println!(); a }",
        "fn f(a: i32) -> i32 { assert!(a > 0); a }",
        "fn f(a: i32) -> i32 { if a > 0 { panic!() } a }",
        "fn f(a: i32) -> i32 { (a as f64) as i32 }",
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
    let tried = super::separation_grid(2, &new, &old);
    assert_eq!(tried[8..], [50, -20, 20, 51, -19, 21, 49, -21]);
    assert_eq!(super::separation_grid(4, &new, &old).len(), 8);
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
