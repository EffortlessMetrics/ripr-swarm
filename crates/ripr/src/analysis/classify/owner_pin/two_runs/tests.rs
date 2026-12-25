//! What the machine answers, and what it leaves open.

use super::function;
use super::machine::{Function, run_test, versions_differ};
use super::scope::Scope;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::HasModuleItem;

/// Whether the test holding `statements` passes on `owner`, when the machine
/// reads both.
fn passes(owner: &str, statements: &str) -> Option<bool> {
    let owner = Function::read(&function(owner)?, None, &Scope::default())?;
    let test = function(&format!("fn t() {{ {statements} }}"))?;
    let outcome = run_test(&test.body()?, &owner, &Scope::default(), &Scope::default())?;
    Some(outcome.failed.is_none())
}

/// The same for the function `name` of `this` in a whole file.
fn passes_in(file: &str, this: &str, name: &str, statements: &str) -> Option<bool> {
    let scope = Scope::new(parse_clean_source_file(file)?.tree().items());
    let owner = scope.function(this, name)?;
    let test = function(&format!("fn t() {{ {statements} }}"))?;
    let outcome = run_test(&test.body()?, &owner, &scope, &Scope::default())?;
    Some(outcome.failed.is_none())
}

#[test]
fn a_closed_function_runs_on_the_values_of_the_test() {
    for (owner, statements) in [
        (
            "fn f(xs: &[i64]) -> i64 { let mut n = 0; for x in xs { if *x > 2 { n += x; } } n }",
            "let xs = [1, 3, 4]; assert_eq!(f(&xs), 7);",
        ),
        (
            "fn f(s: &str) -> Vec<String> { s.split(',').map(|p| p.trim().to_string()).collect() }",
            "assert_eq!(f(\"a, b\"), vec![\"a\", \"b\"]);",
        ),
        (
            "fn f(x: i32) -> Option<i32> { if x < 0 { return None; } Some(x / 2) }",
            "assert_eq!(f(-500), None); assert_eq!(f(9), Some(4)); assert_ne!(f(9), None);",
        ),
        (
            "fn f(p: (i32, bool)) -> i32 { let (n, on) = p; match (n, on) { (0, _) => 0, (n, true) if n > 5 => 5, (n, _) => n } }",
            "assert_eq!(f((9, true)), 5); assert_eq!(f((9, false)), 9); assert_eq!(f((0, true)), 0);",
        ),
        (
            "fn f(x: Option<u8>) -> Result<u8, String> { let x = x.ok_or(\"none\".to_string())?; Ok(x) }",
            "assert_eq!(f(Some(3)).unwrap(), 3);",
        ),
        (
            "fn f(x: i32) -> bool { (1..=10).contains(&x) && !matches!(x, 4 | 6) }",
            "assert!(f(10)); assert!(!f(11)); assert!(!f(6), \"six {}\", 6);",
        ),
        (
            "fn f(n: u32) -> String { format!(\"{{{n:04}}} {0:3}|\", n) }",
            "assert_eq!(f(12), \"{0012}  12|\");",
        ),
    ] {
        assert_eq!(passes(owner, statements), Some(true), "{owner}");
    }
}

#[test]
fn lists_are_sorted_searched_and_folded() {
    for (owner, statements) in [
        (
            "fn f(xs: &[i64]) -> Vec<i64> { let mut v = xs.to_vec(); v.sort_by(|a, b| b.cmp(a)); v }",
            "assert_eq!(f(&[1, 3, 2]), vec![3, 2, 1]);",
        ),
        (
            "fn f(xs: &[(i64, char)]) -> Vec<char> { let mut v = xs.to_vec(); v.sort_by_key(|p| p.0); v.iter().map(|p| p.1).collect() }",
            "assert_eq!(f(&[(2, 'a'), (1, 'b'), (2, 'c')]), ['b', 'a', 'c']);",
        ),
        (
            "fn f(xs: &[&str]) -> Option<String> { xs.iter().max_by_key(|w| w.len()).map(|w| w.to_string()) }",
            "assert_eq!(f(&[\"ab\", \"cd\"]), Some(\"cd\".to_string())); assert_eq!(f(&[]), None);",
        ),
        (
            "fn f(xs: &[&str]) -> &str { xs.iter().min_by_key(|w| w.len()).unwrap_or(&\"\") }",
            "assert_eq!(f(&[\"ab\", \"cd\"]), \"ab\");",
        ),
        (
            "fn f(xs: &[i32]) -> i32 { xs.iter().zip(xs.iter().skip(1)).fold(0, |n, (a, b)| n + (b - a).abs()) }",
            "assert_eq!(f(&[1, 4, 2]), 5);",
        ),
        (
            "fn f(xs: &[i32]) -> Vec<i32> { let mut v = xs.to_vec(); v.sort(); v.dedup(); v.truncate(2); v }",
            "assert_eq!(f(&[3, 1, 3, 2]), [1, 2]);",
        ),
    ] {
        assert_eq!(passes(owner, statements), Some(true), "{owner}");
    }
}

/// `check(3, 4)` holds the assertion in a function beside the test.
#[test]
fn a_function_beside_the_test_may_hold_the_assertion() -> Result<(), String> {
    let beside = "const ROWS: &[(u8, u8)] = &[(1, 2), (2, 3)];
fn check(x: u8, want: u8) { if x == 9 { return; } assert_eq!(f(x), want); }";
    let beside = Scope::new(
        parse_clean_source_file(beside)
            .ok_or("does not parse")?
            .tree()
            .items(),
    );
    let owner = function("fn f(x: u8) -> u8 { x + 1 }").ok_or("no owner")?;
    let owner = Function::read(&owner, None, &Scope::default()).ok_or("not read")?;
    let failed = |statements: &str| {
        let test = function(&format!("fn t() {{ {statements} }}"))?;
        let outcome = run_test(&test.body()?, &owner, &Scope::default(), &beside)?;
        Some(outcome.failed.map(|failed| (failed.text, failed.at)))
    };
    assert_eq!(
        failed("for (x, want) in ROWS { check(*x, *want); } check(9, 0);"),
        Some(None)
    );
    assert_eq!(
        failed("check(1, 2); check(3, 3); check(255, 0);"),
        Some(Some(("assert_eq!(f(x), want)".to_string(), None)))
    );
    assert_eq!(failed("check(255, 0);"), None);
    assert_eq!(failed("let check = 1; check(1, 2);"), None);
    Ok(())
}

#[test]
fn a_failed_assertion_ends_the_test() {
    let owner = "fn f(x: u8) -> u8 { x + 1 }";
    assert_eq!(passes(owner, "assert_eq!(f(1), 3);"), Some(false));
    assert_eq!(
        passes(owner, "assert_eq!(f(1), 3); assert_eq!(f(255), 0);"),
        Some(false)
    );
}

#[test]
fn what_the_machine_cannot_run_has_no_answer() {
    for (owner, statements) in [
        // A panic, an overflow and a wrapping cast.
        ("fn f(x: u8) -> u8 { x + 1 }", "assert_eq!(f(255), 0);"),
        ("fn f(x: i32) -> i32 { 1 / x }", "assert_eq!(f(0), 0);"),
        ("fn f(x: i32) -> i32 { x % -1 }", "assert_eq!(f(3), 0);"),
        ("fn f(x: i32) -> u8 { x as u8 }", "assert_eq!(f(300), 44);"),
        (
            "fn f(xs: &[i32]) -> i32 { xs[3] }",
            "assert_eq!(f(&[1]), 1);",
        ),
        (
            "fn f(x: Option<i32>) -> i32 { x.unwrap() }",
            "assert_eq!(f(None), 1);",
        ),
        // The width of an unstated type.
        (
            "fn f(x: i32) -> i32 { x }",
            "let n = 100 + 100; assert_eq!(f(n), 200);",
        ),
        (
            "fn f(n: usize) -> usize { n }",
            "assert_eq!(f(70000), 70000);",
        ),
        // Letters whose case the standard library's tables decide.
        (
            "fn f(s: &str) -> String { s.to_uppercase() }",
            "assert_eq!(f(\"\u{e9}\"), \"\u{c9}\");",
        ),
        // A name, a call, a write from a closure and an endless loop.
        ("fn f(x: i32) -> i32 { x + STEP }", "assert_eq!(f(1), 2);"),
        ("fn f(x: i32) -> i32 { g(x) }", "assert_eq!(f(1), 2);"),
        (
            "fn f(xs: &[i32]) -> i32 { let mut n = 0; let _ = xs.iter().map(|x| { n += x; n }).count(); n }",
            "assert_eq!(f(&[1]), 1);",
        ),
        (
            "fn f(x: i32) -> i32 { while true { } x }",
            "assert_eq!(f(1), 1);",
        ),
        // The caller's value would change.
        (
            "fn f(x: &mut i32) -> i32 { *x }",
            "let mut n = 1; assert_eq!(f(&mut n), 1);",
        ),
        // The order of a map.
        (
            "fn f(k: &str) -> usize { let m: std::collections::HashMap<&str, i32> = [(\"a\", 1)].into_iter().collect(); m.iter().count() }",
            "assert_eq!(f(\"a\"), 1);",
        ),
        // Part of the text may not be compiled.
        (
            "fn f(x: i32) -> i32 { #[cfg(unix)] let x = 2; x }",
            "assert_eq!(f(1), 2);",
        ),
        (
            "fn f<T: Into<i32>>(x: T) -> i32 { 1 }",
            "assert_eq!(f(1), 1);",
        ),
        ("fn f(x: f64) -> f64 { x }", "assert_eq!(f(1.0), 1.0);"),
    ] {
        assert_eq!(passes(owner, statements), None, "{owner} {statements}");
    }
}

const COUNTER: &str = "const STEP: i64 = 2;
#[derive(Clone, Default, PartialEq)]
pub struct Counter { pub count: i64, seen: Vec<String> }
fn clamped(k: i64) -> i64 { if k > 0 { k * STEP } else { 0 } }
impl Counter {
    pub fn new(count: i64) -> Self { Self { count, ..Default::default() } }
    #[inline]
    pub fn add(&mut self, k: i64) { if k == 7 { return; } self.count += clamped(k); self.seen.push(k.to_string()); }
    pub fn seen(&self) -> usize { self.seen.len() }
    pub fn reset(&mut self) -> i64 { let was = self.count; self.count = 0; was }
}
";

#[test]
fn a_struct_is_built_changed_and_read() {
    for statements in [
        "let mut c = Counter::default(); c.add(1); c.add(-4); assert_eq!(c.count, 2); assert_eq!(c.seen(), 2);",
        "let mut c = Counter::new(5); c.add(7); assert!(c.count == 5 && c.seen() == 0);",
        "let mut c = Counter::new(5); c.add(1); let was = c.reset(); assert_eq!((was, c.count), (7, 0));",
        "let mut c = Counter::new(1); let d = c.clone(); c.add(0); assert!(c != d); assert_eq!(d.count, 1);",
        "let mut c = Counter::new(1); { let c = &c; assert_eq!(c.count, 1); } c.add(1); assert_eq!(c.count, 3);",
    ] {
        assert_eq!(
            passes_in(COUNTER, "Counter", "add", statements),
            Some(true),
            "{statements}"
        );
    }
}

#[test]
fn a_tuple_struct_is_built_and_read_through_a_method() {
    let file = "pub struct Id(u32); impl Id { pub fn new(n: u32) -> Self { Id(n + 1) }
pub fn raw(n: u32) -> Self { Self(n) } pub fn get(&self) -> u32 { self.0 } }";
    for (statements, passing) in [
        ("let a = Id::new(16); assert_eq!(a.get(), 17);", true),
        ("assert_eq!(Id::new(16).get(), 16);", false),
        (
            "let a = Id::new(1); let b = Id::raw(2); assert_eq!(a.get(), b.get());",
            true,
        ),
    ] {
        assert_eq!(
            passes_in(file, "Id", "new", statements),
            Some(passing),
            "{statements}"
        );
    }
}

#[test]
fn a_struct_the_build_or_a_type_parameter_decides_is_not_read() {
    let statements = "let mut c = C::default(); c.set(1); assert_eq!(c.n, 1);";
    let method = "impl C { pub fn set(&mut self, n: u8) { self.n = n; } }";
    let plain = format!("#[derive(Default)] pub struct C {{ n: u8 }} {method}");
    assert_eq!(passes_in(&plain, "C", "set", statements), Some(true));
    for file in [
        // No `Default`, one ripr cannot see, and a field that may be gone.
        format!("pub struct C {{ n: u8 }} {method}"),
        format!("#[derive(Default)] #[repr_by(x)] pub struct C {{ n: u8 }} {method}"),
        format!("#[derive(Default)] pub struct C {{ #[cfg(unix)] n: u8 }} {method}"),
        // A second struct or method for another build.
        format!("{plain} #[cfg(unix)] pub struct C {{ n: u16 }}"),
        format!("{plain} #[cfg(unix)] impl C {{ pub fn set(&mut self, n: u8) {{}} }}"),
        // A type parameter, and a method that does not take `&mut self`.
        "#[derive(Default)] pub struct C<T> { n: T } impl C<u8> { pub fn set(&mut self, n: u8) { self.n = n; } }".to_string(),
        "#[derive(Default)] pub struct C { n: u8 } impl C { pub fn set(&self, n: u8) { self.n = n; } }".to_string(),
    ] {
        assert_eq!(passes_in(&file, "C", "set", statements), None, "{file}");
    }
    // Without `PartialEq` nothing is known of `==`.
    let compared = "let mut c = C::default(); c.set(1); assert!(c != C::default());";
    assert_eq!(passes_in(&plain, "C", "set", compared), None);
}

/// `v + 5` and `5 + v` agree on every input, and so do tests of them; `>` and
/// `>=` agree on the tests of 5 and 20 and differ at 10.
#[test]
fn a_rewrite_is_told_from_a_change_the_input_misses() {
    let differ = |new: &str, old: &str, statements: &str| {
        let (new, old) = (function(new)?, function(old)?);
        let scope = Scope::default();
        let new = Function::read(&new, None, &scope)?;
        let old = Function::read(&old, None, &scope)?;
        let test = function(&format!("fn t() {{ {statements} }}"))?;
        let outcome = run_test(&test.body()?, &new, &scope, &scope)?;
        Some(versions_differ(
            &new,
            &old,
            &scope,
            &outcome.used.owner_calls,
        ))
    };
    for (new, old, call, expected) in [
        (
            "fn f(v: u32) -> u32 { (5 + v) / 10 * 10 }",
            "fn f(v: u32) -> u32 { (v + 5) / 10 * 10 }",
            "f(17)",
            false,
        ),
        (
            "fn f(v: u32) -> bool { v >= 10 }",
            "fn f(v: u32) -> bool { v > 10 }",
            "f(20)",
            true,
        ),
        (
            "fn f(v: u32) -> bool { !(v <= 10) }",
            "fn f(v: u32) -> bool { v > 10 }",
            "f(20)",
            false,
        ),
        (
            "fn f(s: &str) -> String { s.to_uppercase() }",
            "fn f(s: &str) -> String { s.to_lowercase() }",
            "f(\"12\")",
            true,
        ),
        (
            "fn f(s: &str) -> String { s.replace('-', \" \") }",
            "fn f(s: &str) -> String { s.replace('-', \"\") }",
            "f(\"ab\")",
            true,
        ),
        (
            "fn f(xs: &[i32]) -> i32 { xs.iter().sum() }",
            "fn f(xs: &[i32]) -> i32 { xs.iter().copied().max().unwrap_or(0) }",
            "f(&[4])",
            true,
        ),
    ] {
        assert_eq!(
            differ(new, old, &format!("let _ = {call};")),
            Some(expected),
            "{new}"
        );
    }
}

#[test]
fn arithmetic_with_a_stated_overflow_keeps_to_the_type() {
    for (owner, statements) in [
        (
            "fn f(a: u8, b: u8) -> Option<u8> { a.checked_add(b) }",
            "assert_eq!(f(250, 5), Some(255)); assert_eq!(f(250, 6), None);",
        ),
        (
            "fn f(a: usize, b: usize) -> usize { a.saturating_sub(b) }",
            "assert_eq!(f(3, 5), 0); assert_eq!(f(5, 3), 2);",
        ),
        (
            "fn f(a: i8, b: i8) -> i8 { a.wrapping_add(b).wrapping_mul(2) }",
            "assert_eq!(f(127, 1), 0); assert_eq!(f(60, 5), -126);",
        ),
        (
            "fn f(a: u32, b: u32) -> Option<u32> { a.checked_div(b) }",
            "assert_eq!(f(7, 2), Some(3)); assert_eq!(f(7, 0), None);",
        ),
        (
            "fn f(a: u32, b: u32) -> u32 { a.abs_diff(b) }",
            "assert_eq!(f(3, 5), 2);",
        ),
    ] {
        assert_eq!(passes(owner, statements), Some(true), "{owner}");
    }
    // The target decides where `usize` and `isize` end.
    for (owner, statements) in [
        (
            "fn f(a: usize) -> usize { a.saturating_add(65_000) }",
            "assert_eq!(f(65_000), 65_535);",
        ),
        (
            "fn f(a: usize) -> usize { a.wrapping_sub(1) }",
            "assert_eq!(f(0), 65_535);",
        ),
        (
            "fn f(a: isize) -> Option<isize> { a.checked_sub(1) }",
            "assert_eq!(f(-32_768), None);",
        ),
    ] {
        assert_eq!(passes(owner, statements), None, "{owner}");
    }
}
