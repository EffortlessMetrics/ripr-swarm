//! #20263: an added `if s == "lit" { return V; }` guard loses its predicate
//! credit only where the two versions are the same function: the rest of the
//! owner maps the failed `str::parse` of `lit` to `V`. Every other shape
//! keeps its credit. Each case's hunk is the `git diff` of its source,
//! and each list's `cargo test` result without the guard is stated above it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Case {
    name: &'static str,
    /// A whole-file hunk.
    hunk: &'static str,
    /// `tests/t.rs`.
    test: &'static str,
}

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of each predicate finding.
fn predicate_classes(case: &Case) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-added-guard-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let head: String = case
        .hunk
        .lines()
        .skip(1)
        .filter(|line| !line.starts_with('-'))
        .map(|line| format!("{}\n", line.get(1..).unwrap_or_default()))
        .collect();
    // A blank context line is written empty here and gets its leading space
    // back, so this file holds no trailing whitespace.
    let hunk: String = case
        .hunk
        .lines()
        .map(|line| format!("{}\n", if line.is_empty() { " " } else { line }))
        .collect();
    let patch =
        format!("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk}");
    let write = |path: &str, text: &str| {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"added_guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &head)?;
    write("tests/t.rs", case.test)?;
    write("diff.patch", &patch)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let classes: Vec<ExposureClass> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::Predicate)
        .map(|finding| finding.class.clone())
        .collect();
    if classes.is_empty() {
        return Err(format!("premise: a predicate finding for {}", case.name));
    }
    Ok(classes)
}

/// A byte offset inside a multi-byte character once stopped the analysis of
/// the whole finding.
#[test]
fn a_condition_ending_in_a_multibyte_character_is_still_analyzed() -> Result<(), String> {
    for case in MULTIBYTE_CONDITION {
        let classes = predicate_classes(case)?;
        if classes.is_empty() || classes.contains(&ExposureClass::StaticUnknown) {
            return Err(format!("{}: {classes:?}", case.name));
        }
    }
    Ok(())
}

#[test]
fn a_guard_the_asserted_input_can_tell_apart_stays_exposed() -> Result<(), String> {
    for case in OTHER_VALUE {
        let classes = predicate_classes(case)?;
        assert!(
            classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{}: {classes:?}",
            case.name
        );
    }
    Ok(())
}

#[test]
fn a_guard_the_failed_parse_already_answers_is_not_exposed() -> Result<(), String> {
    for case in SAME_VALUE {
        assert_eq!(
            predicate_classes(case)?,
            [ExposureClass::WeaklyExposed],
            "{}",
            case.name
        );
    }
    Ok(())
}

/// The guard changes no result, but something the rule does not read could:
/// it stands aside and the earlier reading stays.
#[test]
fn a_guard_beside_something_unread_keeps_its_reading() -> Result<(), String> {
    for case in STANDS_ASIDE {
        let classes = predicate_classes(case)?;
        assert!(
            classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{}: {classes:?}",
            case.name
        );
    }
    Ok(())
}

/// A test on another input catches a wrong guard (its condition negated
/// fails that test), so the reading stays.
#[test]
fn a_guard_another_input_can_catch_keeps_its_reading() -> Result<(), String> {
    for case in OTHER_INPUT {
        let classes = predicate_classes(case)?;
        assert!(
            classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{}: {classes:?}",
            case.name
        );
    }
    Ok(())
}

const MULTIBYTE_CONDITION: &[Case] = &[
    Case {
        name: "unrelated_if_over_a_non_ascii_name",
        hunk: r#"@@ -1,6 +1,9 @@
 pub fn parse(é: bool) -> u32 {
     if é {
         let _ = 1;
     }
+    if !é {
+        return 3;
+    }
     2
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse(true), 2);
}
"#,
    },
    Case {
        name: "condition_on_a_non_ascii_constant",
        hunk: r#"@@ -1,5 +1,8 @@
 pub const CAFÉ: &str = "é";

 pub fn parse(s: &str) -> u32 {
+    if s == CAFÉ {
+        return 3;
+    }
     2
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), 2);
}
"#,
    },
];

/// Each test passes with and without its added guard.
const SAME_VALUE: &[Case] = &[
    Case {
        name: "issue_repro",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "or_else_tail",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().or_else(|_| Err(E::Invalid(0)))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "helper_conv",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(conv)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "assert_msg",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)), "m");
}
"#,
    },
    Case {
        name: "no_semi_return",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0))
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "au3_helper_is_unread",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     helper(s)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "au5_match_arm_builds_the_sam",
        hunk: r#"@@ -1,11 +1,14 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     match s.parse() {
         Ok(v) => Ok(v),
         Err(_) => Err(E::Invalid(0)),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "or_pattern_arm",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     match s.parse::<u32>() {
         Ok(0) | Err(_) => Err(E::Invalid(0)),
         Ok(v) => Ok(v),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "or_pattern_ok_first",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Other);
+    }
     match s.parse::<u32>() {
         Ok(0) | Err(_) => Err(E::Other),
         Ok(v) => Ok(v),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Other));
}
"#,
    },
    Case {
        name: "or_arm_both",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Other);
+    }
     match s.parse::<u32>() {
         Ok(0) | Err(_) => Err(E::Other),
         Ok(v) => Ok(v),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Other));
}
"#,
    },
    Case {
        name: "ctrl_split_arms",
        hunk: r#"@@ -1,10 +1,13 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Other);
+    }
     match s.parse::<u32>() {
         Ok(0) => Err(E::Other),
         Err(_) => Err(E::Other),
         Ok(v) => Ok(v),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Other));
}
"#,
    },
    Case {
        name: "parse_empty",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "" {
+        return Err(E::Other);
+    }
     let t = s.trim();
     t.parse::<u32>().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(""), Err(E::Other));
}
"#,
    },
    Case {
        name: "nonascii_ident",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(é: &str) -> Result<u32, E> {
+    if é == "é✓" {
+        return Err(E::Invalid(0));
+    }
     é.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("é✓"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "minus0_unsigned",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }


 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "0" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    assert_eq!(parse("-0"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "test_added_in_an_inline_module",
        hunk: r#"@@ -1,14 +1,21 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }

 #[cfg(test)]
 mod tests {
     #[test]
     fn old() {
         assert_eq!(super::parse("-1"), Err(super::E::Invalid(0)));
     }
+    #[test]
+    fn new() {
+        assert!(super::parse("-1").is_err());
+    }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
];

/// Each test's result differs with and without its added guard.
const OTHER_VALUE: &[Case] = &[
    Case {
        name: "two_str_guards",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "a" {
+        return Err(E::Other);
+    }
     if s == "b" {
         return Err(E::Other);
     }
     Ok(1)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("a"), Err(E::Other));
}
"#,
    },
    Case {
        name: "option_try_usize",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Option<usize> {
+    if s == "0" {
+        return None;
+    }
     let n: usize = s.parse().ok()?;
     Some(n + 1)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("0"), None);
}
"#,
    },
    Case {
        name: "option_try_u32",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> Option<u32> {
+    if a == 3 {
+        return None;
+    }
     let n = a.checked_sub(1)?;
     Some(n)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), None);
}
"#,
    },
    Case {
        name: "usize_parse",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<usize, E> {
+    if s == "7" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("7"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "try_then_ok",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "9" {
+        return Ok(0);
+    }
     let n: u32 = s.parse().map_err(|_| E::Other)?;
     Ok(n)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("9"), Ok(0));
}
"#,
    },
    Case {
        name: "final_return_stmt",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     return a + 1;
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "ends_return_ctor",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> Option<u32> {
+    if a == 3 {
+        return None;
+    }
     return Some(a);
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), None);
}
"#,
    },
    Case {
        name: "helper_call",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 fn h(a: u32) -> u32 { a + 1 }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     h(a)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "arith_tail",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     a * 10
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "method_tail",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     a.saturating_add(1)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "match_tail",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     match a {
         1 => 5,
         _ => a,
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "struct_tail",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq)]
 pub struct S { pub n: u32 }

 pub fn f(a: u32) -> S {
+    if a == 3 {
+        return S { n: 0 };
+    }
     S { n: a }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), S { n: 0 });
}
"#,
    },
    Case {
        name: "lit_tail_const",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return u32::MAX;
+    }
     a
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), u32::MAX);
}
"#,
    },
    Case {
        name: "and_or_int_cond",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     if a > 1 && a < 5 {
         return 7;
     }
     0
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "assert_unwrap",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Option<u32> {
+    if s == "1" {
+        return Some(0);
+    }
     s.parse().ok()
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("1").unwrap(), 0);
}
"#,
    },
    Case {
        name: "effect_counter_lost",
        hunk: r#"@@ -1,9 +1,12 @@
 pub static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

 pub fn f(a: u32) -> Option<u32> {
+    if a == 3 {
+        return None;
+    }
     let _ = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
     if a == 3 {
         return None;
     }
     Some(a)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), None);
    assert_eq!(N.load(std::sync::atomic::Ordering::SeqCst), 0);
}
"#,
    },
    Case {
        name: "guard_method_string",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> String {
+    if s == "x" {
+        return s.to_string();
+    }
     s.to_uppercase()
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("x"), "x");
}
"#,
    },
    Case {
        name: "guard_vec_new",
        hunk: r#"@@ -1,4 +1,7 @@

 pub fn f(a: u32) -> Vec<u32> {
+    if a == 0 {
+        return Vec::new();
+    }
     vec![a]
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(0), Vec::<u32>::new());
}
#[test]
fn t1() {
    assert_eq!(f(0), vec![]);
}
"#,
    },
    Case {
        name: "const_fn",
        hunk: r#"@@ -1,6 +1,9 @@
 const fn h(a: u32) -> u32 { a + 1 }
 const fn unused(){}

 pub const fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     h(a)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "int_cast",
        hunk: r#"@@ -1,4 +1,7 @@

 pub fn f(a: u8) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     a as u32
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "match_scrutinee_tuple",
        hunk: r#"@@ -1,7 +1,10 @@

 pub fn f(a: u32, b: u32) -> Option<u32> {
+    if a == 3 {
+        return None;
+    }
     match (a, b) {
         (0, _) => None,
         _ => Some(b),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3, 1), None);
}
"#,
    },
    Case {
        name: "match_int_arm_none",
        hunk: r#"@@ -1,7 +1,10 @@

 pub fn f(a: u32) -> Option<u32> {
+    if a == 3 {
+        return None;
+    }
     match a {
         0 => None,
         _ => Some(a),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), None);
}
"#,
    },
    Case {
        name: "if_tail_same_other_branch",
        hunk: r#"@@ -1,8 +1,11 @@

 pub fn f(a: u32) -> u32 {
+    if a == 3 {
+        return 0;
+    }
     if a > 100 {
         0
     } else {
         1
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "doc_edit_usize_ok",
        hunk: r#"@@ -1,4 +1,7 @@

 pub fn f(a: usize) -> usize {
+    if a == 3 {
+        return 0;
+    }
     a.pow(2)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f(3), 0);
}
"#,
    },
    Case {
        name: "unsuffixed_i64",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<i64, E> {
+    if s == "5" {
+        return Err(E::Other);
+    }
     s.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("5"), Err(E::Other));
}
"#,
    },
    Case {
        name: "u128_parse",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u128, E> {
+    if s == "5" {
+        return Err(E::Other);
+    }
     s.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("5"), Err(E::Other));
}
"#,
    },
    Case {
        name: "parse_after_strip",
        hunk: r##"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "#5" {
+        return Err(E::Other);
+    }
     s.trim_start_matches('#').parse().map_err(|_| E::Other)
 }
"##,
        test: r##"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("#5"), Err(E::Other));
}
"##,
    },
    Case {
        name: "parse_let_trim",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "5" {
+        return Err(E::Other);
+    }
     let t = s.trim();
     t.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("5"), Err(E::Other));
}
"#,
    },
    Case {
        name: "au11_input_parses_without_th",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "5" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("5"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "au12_trimmed_input_parses",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == " 5 " {
+        return Err(E::Invalid(0));
+    }
     s.trim().parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse(" 5 "), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "au13_converted_to_a_sibling_",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "au14_same_variant_other_payl",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(2));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(2)));
}
"#,
    },
    Case {
        name: "au16_match_arms_build_other_",
        hunk: r#"@@ -1,11 +1,14 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(conv) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     match s.parse() {
         Ok(v) => Ok(v),
         Err(_) => Err(E::Other),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "parse_signed_neg",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<i32, E> {
+    if s == "-1" {
+        return Err(E::Other);
+    }
     s.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("-1"), Err(E::Other));
}
"#,
    },
    Case {
        name: "parse_plus",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn f(s: &str) -> Result<u32, E> {
+    if s == "+1" {
+        return Err(E::Other);
+    }
     s.parse().map_err(|_| E::Other)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(f("+1"), Err(E::Other));
}
"#,
    },
    Case {
        name: "ws_payload",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Bad(&'static str), Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "x" {
+        return Err(E::Bad("empty input"));
+    }
     s.parse().map_err(|_| E::Bad("emptyinput"))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Bad("empty input")));
}
"#,
    },
    Case {
        name: "ws_payload_match",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Bad(&'static str), Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "x" {
+        return Err(E::Bad("a b"));
+    }
     match s.parse() {
         Ok(n) => Ok(n),
         Err(_) => Err(E::Bad("ab")),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Bad("a b")));
}
"#,
    },
    Case {
        name: "ws_payload_ch",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq)]
 pub enum E { C(char) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "x" {
+        return Err(E::C(' '));
+    }
     s.parse().map_err(|_| E::C('\t'))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::C(' ')));
}
"#,
    },
    Case {
        name: "ws_payload_from",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, String> {
+    if s == "x" {
+        return Err(String::from("not found"));
+    }
     s.parse().map_err(|_| String::from("notfound"))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(String::from("not found")));
}
"#,
    },
    Case {
        name: "ws_control_diff",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Bad(&'static str), Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "x" {
+        return Err(E::Bad("abc"));
+    }
     s.parse().map_err(|_| E::Bad("abd"))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Bad("abc")));
}
"#,
    },
    Case {
        name: "nested_helper_shadow",
        hunk: r#"@@ -1,12 +1,15 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 pub fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(|_| E::Invalid(0)) }
 pub fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 pub mod m {
     use super::E;
     fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(|_| E::Other) }
     pub fn parse(s: &str) -> Result<u32, E> {
+        if s == "x" {
+            return Err(E::Invalid(0));
+        }
         helper(s)
     }
 }
 pub use m::parse;
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "nested_conv_shadow",
        hunk: r#"@@ -1,12 +1,15 @@
 #[derive(Debug, PartialEq)]
 pub enum E { Invalid(usize), Other }
 pub fn helper(s: &str) -> Result<u32, E> { s.parse().map_err(|_| E::Invalid(0)) }
 pub fn conv(_: std::num::ParseIntError) -> E { E::Invalid(0) }
 pub mod m {
     use super::E;
     fn conv(_: std::num::ParseIntError) -> E { E::Other }
     pub fn parse(s: &str) -> Result<u32, E> {
+        if s == "x" {
+            return Err(E::Invalid(0));
+        }
         s.parse().map_err(conv)
     }
 }
 pub use m::parse;
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "ty_shadow_u32",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "0" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    assert_eq!(parse("0"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "ty_alias_u32",
        hunk: r#"@@ -1,11 +1,14 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 #[derive(Debug, PartialEq)]
 pub struct W0;
 impl std::str::FromStr for W0 { type Err = (); fn from_str(_: &str) -> Result<W0, ()> { Ok(W0) } }
 #[allow(non_camel_case_types)]
 pub type u32 = W0;

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "x" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "ok_pin_trigger",
        hunk: r#"@@ -1,7 +1,10 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }


 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "5" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("x"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    assert_eq!(parse("5"), Ok(5));
}
"#,
    },
    Case {
        name: "arm_guard_runs_code",
        hunk: r#"@@ -1,10 +1,13 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     match s.parse() {
         Ok(v) => Ok(v),
         Err(_) if s.starts_with('-') && panic!("neg") => Err(E::Invalid(0)),
         Err(_) => Err(E::Invalid(0)),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "local_fn_named_err",
        hunk: r#"@@ -1,8 +1,11 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 #[allow(non_snake_case)]
 fn Err(_e: E) -> Result<u32, E> { Ok(0) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Ok(0));
}
"#,
    },
    Case {
        name: "struct_named_u32",
        hunk: r#"@@ -1,13 +1,16 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 #[allow(non_camel_case_types)]
 #[derive(Debug, PartialEq)]
 pub struct u32(pub i64);
 impl std::str::FromStr for u32 {
     type Err = ();
     fn from_str(s: &str) -> Result<Self, ()> { s.parse::<i64>().map(u32).map_err(|_| ()) }
 }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "result_alias_widens",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 pub trait Wide { type W; }
 impl Wide for u32 { type W = i64; }
 type Result<T, Z> = std::result::Result<<T as Wide>::W, Z>;

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "literal_ok_arm_leaves_the_parse_signed",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-0" {
+        return Err(E::Invalid(0));
+    }
     match s.parse() {
         Ok(0) => Ok(0),
         _ => Err(E::Invalid(0)),
     }
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-0"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "converter_type_parameter_named_like_the_enum",
        hunk: r#"@@ -1,14 +1,17 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 pub trait Mk {
     #[allow(non_snake_case)]
     fn Invalid(n: usize) -> Self;
 }
 impl Mk for E {
     fn Invalid(_: usize) -> E { E::Other }
 }
 fn conv<E: Mk>(_e: std::num::ParseIntError) -> E { E::Invalid(0) }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(conv)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
];

/// Each test passes with and without its added guard, read on the head.
const STANDS_ASIDE: &[Case] = &[
    Case {
        name: "converter_edited_in_the_same_diff",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 fn conv(_e: std::num::ParseIntError) -> E {
-    E::Other
+    E::Invalid(0)
 }
 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(conv)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "line_removed_just_above_an_inline_module",
        hunk: r#"@@ -1,10 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
-pub const LIMIT: usize = 3;
 mod extra {
     pub fn id(x: usize) -> usize { x }
 }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
    Case {
        name: "include_in_a_module_of_the_file",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }
 mod extra {
     include!("extra.rs");
 }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
];

/// Something in the sources runs the owner other than as `parse("-1")` in a
/// related test.
const OTHER_INPUT: &[Case] = &[
    Case {
        name: "second_test_on_a_parsing_input",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    assert_eq!(parse("5"), Ok(5));
}
"#,
    },
    Case {
        name: "same_test_also_runs_a_wrapper",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
 pub fn twice(s: &str) -> Result<u32, E> {
     parse(s).map(|n| n * 2)
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
    assert_eq!(twice("5"), Ok(10));
}
"#,
    },
    Case {
        name: "test_file_helper_runs_another_input",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

fn check(s: &str) {
    assert_eq!(parse(s), Ok(5));
}
#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    check("5");
}
"#,
    },
    Case {
        name: "library_wrapper_runs_another_input",
        hunk: r#"@@ -1,9 +1,12 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
 pub fn five() -> Result<u32, E> {
     parse("5")
 }
"#,
        test: r#"use added_guard::*;

#[test]
fn t0() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
#[test]
fn t1() {
    assert_eq!(five(), Ok(5));
}
"#,
    },
    Case {
        name: "drop_runs_another_input",
        hunk: r#"@@ -1,6 +1,9 @@
 #[derive(Debug, PartialEq, Clone)]
 pub enum E { Invalid(usize), Other }

 pub fn parse(s: &str) -> Result<u32, E> {
+    if s == "-1" {
+        return Err(E::Invalid(0));
+    }
     s.parse().map_err(|_| E::Invalid(0))
 }
"#,
        test: r#"use added_guard::*;

struct G;
impl Drop for G {
    fn drop(&mut self) {
        assert_eq!(parse("5"), Ok(5));
    }
}
#[test]
fn t0() {
    let _g = G;
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}
"#,
    },
];
