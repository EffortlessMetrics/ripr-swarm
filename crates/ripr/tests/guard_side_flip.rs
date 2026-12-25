//! End-to-end witness for RIPR-SPEC-0227 rule 3 (guard side flips).
//!
//! A guard that returns `Err` reads `exposed` when one test asserts the
//! owner returns `Err` on the guard's edge input and `Ok` on the adjacent
//! input: moving the edge either way flips a side that test observes. An
//! oracle on one side only, far inputs, sides split across tests, a changed
//! error and a guard the rule cannot read all keep the weak reading.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `src/lib.rs` with `guard` on line 8 inside `check`, then `tests`.
fn source(guard: &str, tests: &str) -> String {
    format!(
        "#[derive(Debug, PartialEq)]
pub enum E {{
    TooLong,
    Bad,
}}

pub fn check(len: usize) -> Result<usize, E> {{
    {guard}
    Ok(len)
}}

#[cfg(test)]
mod tests {{
    use super::check;

{tests}
}}
"
    )
}

const GUARD: &str = "if len >= 256 { return Err(E::TooLong); }";

/// Line 8 changed from `old` to the current guard.
fn diff(old: &str, new: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,3 +7,3 @@
 pub fn check(len: usize) -> Result<usize, E> {{
-    {old}
+    {new}
     Ok(len)
"
    )
}

const BOTH_SIDES: &str = "    #[test]
    fn edge() {
        assert!(check(256).is_err());
        assert!(check(255).is_ok());
    }";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-guard-side-flip-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"guard-flip\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The rule 3 evidence line.
const GUARD_SIDE_FLIP: &str = "observe the guard's side flip";

/// The findings on line 8, which must hold a finding of every family in
/// `families`.
fn guard_findings(lib: &str, diff: &str, families: &[ProbeFamily]) -> Result<Vec<Finding>, String> {
    let findings: Vec<Finding> = TempRepo::create(lib, diff)?
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == 8)
        .collect();
    for family in families {
        if !findings
            .iter()
            .any(|finding| finding.probe.family == *family)
        {
            return Err(format!(
                "premise: a {family:?} finding on the guard line, got {findings:?}"
            ));
        }
    }
    Ok(findings)
}

/// Every finding on line 8 reads `exposed` through rule 3, and both the
/// predicate and the guard's `error_path` probe are there.
fn exposes_guard(lib: &str, diff: &str, label: &str) -> Result<(), String> {
    for finding in guard_findings(lib, diff, &[ProbeFamily::Predicate, ProbeFamily::ErrorPath])? {
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label} {:?}: {:?}",
            finding.probe.family,
            finding.evidence
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains(GUARD_SIDE_FLIP)),
            "{label} {:?}: {:?}",
            finding.probe.family,
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn err_and_ok_on_both_sides_of_the_edge_expose_the_guard() -> Result<(), String> {
    // A respelling (RIPR-SPEC-0227 example 1 in the verdict corpus) and a
    // moved edge.
    for old in [
        "if 256 <= len { return Err(E::TooLong); }",
        "if len > 256 { return Err(E::TooLong); }",
    ] {
        exposes_guard(&source(GUARD, BOTH_SIDES), &diff(old, GUARD), old)?;
    }
    // The current guard written literal-first.
    let flipped = "if 256 <= len { return Err(E::TooLong); }";
    exposes_guard(
        &source(flipped, BOTH_SIDES),
        &diff("if len > 256 { return Err(E::TooLong); }", flipped),
        "literal-first guard",
    )?;
    // `unwrap()` panics on `Err`, so it observes the `Ok` side.
    exposes_guard(
        &source(
            GUARD,
            "    #[test]\n    fn edge() {\n        check(256).unwrap_err();\n        check(255).unwrap();\n    }",
        ),
        &diff("if len > 256 { return Err(E::TooLong); }", GUARD),
        "unwrap sides",
    )?;
    Ok(())
}

#[test]
fn an_oracle_short_of_both_sides_keeps_the_gap() -> Result<(), String> {
    let respelled = diff("if 256 <= len { return Err(E::TooLong); }", GUARD);
    for (tests, label) in [
        (
            "    #[test]\n    fn edge() {\n        assert!(check(256).is_err());\n    }",
            "Err side only (example 2)",
        ),
        (
            "    #[test]\n    fn far() {\n        assert!(check(300).is_err());\n        assert!(check(3).is_ok());\n    }",
            "far inputs (example 3)",
        ),
        (
            "    #[test]\n    fn edge() {\n        assert!(check(256).is_err());\n    }\n\n    #[test]\n    fn below() {\n        assert!(check(255).is_ok());\n    }",
            "sides split across tests (example 4)",
        ),
        (
            "    #[test]\n    fn edge() {\n        let n = 256;\n        assert!(check(n).is_err());\n        assert!(check(255).is_ok());\n    }",
            "non-literal input",
        ),
        (
            "    #[test]\n    fn edge() {\n        assert!(check(256).is_err());\n        assert!(check(255).is_ok());\n        assert!(check(9).is_err());\n    }",
            "an assertion that disagrees with the guard",
        ),
    ] {
        keeps_gap(
            &source(GUARD, tests),
            &respelled,
            &[ProbeFamily::Predicate, ProbeFamily::ErrorPath],
            label,
        )?;
    }
    Ok(())
}

#[test]
fn a_changed_error_or_an_unreadable_guard_keeps_the_gap() -> Result<(), String> {
    // Rule 1: the old guard returned another error. Only the payload
    // changed, so only the `error_path` probe is on the line.
    keeps_gap(
        &source(GUARD, BOTH_SIDES),
        &diff("if len >= 256 { return Err(E::Bad); }", GUARD),
        &[ProbeFamily::ErrorPath],
        "changed error",
    )?;
    // An old equality guard agrees with the new one at 255 and 256 and
    // differs only above the edge, which no oracle reads.
    keeps_gap(
        &source(GUARD, BOTH_SIDES),
        &diff("if len == 256 { return Err(E::TooLong); }", GUARD),
        &[ProbeFamily::Predicate],
        "old equality guard",
    )?;
    // An assertion message runs only when the condition fails and may
    // leave the test.
    keeps_gap(
        &source(
            GUARD,
            "    #[test]\n    fn edge() {\n        assert!(check(256).is_err(), \"{}\", { if true { return; } 0 });\n        assert!(check(255).is_ok());\n    }",
        ),
        &diff("if len > 256 { return Err(E::TooLong); }", GUARD),
        &[ProbeFamily::Predicate, ProbeFamily::ErrorPath],
        "leaving message",
    )?;
    // The edge and the error both changed: the predicate probe's old text
    // is the whole guard, whose payload differs.
    keeps_gap(
        &source(GUARD, BOTH_SIDES),
        &diff("if len > 256 { return Err(E::Bad); }", GUARD),
        &[ProbeFamily::Predicate, ProbeFamily::ErrorPath],
        "changed edge and error",
    )?;
    // Another `Err` after the guard: the untaken guard may not return `Ok`.
    let later_err = source(GUARD, BOTH_SIDES).replace(
        "    Ok(len)\n}",
        "    if len == 255 { return Err(E::Bad); }\n    Ok(len)\n}",
    );
    keeps_gap(
        &later_err,
        &diff("if 256 <= len { return Err(E::TooLong); }", GUARD),
        &[ProbeFamily::Predicate, ProbeFamily::ErrorPath],
        "later Err",
    )?;
    Ok(())
}

/// No finding on the guard line reads `exposed`, and the line holds a
/// finding of every family in `families`.
fn keeps_gap(lib: &str, diff: &str, families: &[ProbeFamily], label: &str) -> Result<(), String> {
    for finding in guard_findings(lib, diff, families)? {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label} {:?}: {:?}",
            finding.probe.family,
            finding.evidence
        );
    }
    Ok(())
}

/// The class of the one predicate finding on `if <guard> {`, line 7, where
/// `check(n: i64)` returns `Err` when the guard holds and `Ok(n)` otherwise.
fn edge_class(old: &str, new: &str, assertions: &[String]) -> Result<ExposureClass, String> {
    let lib = format!(
        "#[derive(Debug, PartialEq)]
pub enum E {{
    TooLong,
}}

pub fn check(n: i64) -> Result<i64, E> {{
    if {new} {{
        return Err(E::TooLong);
    }}
    Ok(n)
}}

pub fn other(n: i64) -> Result<i64, E> {{
    if n == 0 {{ Err(E::TooLong) }} else {{ Ok(n) }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn edge() {{
        {}
    }}
}}
",
        assertions.join("\n        ")
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,1 +7,1 @@
-    if {old} {{
+    if {new} {{
"
    );
    let findings = TempRepo::create(&lib, &diff)?.findings()?;
    match findings.as_slice() {
        [finding]
            if finding.probe.family == ProbeFamily::Predicate
                && finding.probe.location.line == 7 =>
        {
            Ok(finding.class.clone())
        }
        _ => Err(format!(
            "premise: one predicate finding on `{new}`: {findings:?}"
        )),
    }
}

fn err(input: i64) -> String {
    format!("assert!(check({input}).is_err());")
}

fn ok(input: i64) -> String {
    format!("assert!(check({input}).is_ok());")
}

#[test]
fn both_sides_expose_every_operator_whatever_the_size_of_the_literal() -> Result<(), String> {
    for limit in [5, -5, 10, 256] {
        for (operator, moved, taken, untaken) in [
            (">", ">=", limit + 1, limit),
            (">=", ">", limit, limit - 1),
            ("<", "<=", limit - 1, limit),
            ("<=", "<", limit, limit + 1),
        ] {
            let new = format!("n {operator} {limit}");
            let old = format!("n {moved} {limit}");
            assert_eq!(
                edge_class(&old, &new, &[err(taken), ok(untaken)])?,
                ExposureClass::Exposed,
                "{new}: Err at {taken}, Ok at {untaken}"
            );
            // One input further out agrees with the guard and misses the edge.
            let past = taken + (taken - untaken);
            assert_eq!(
                edge_class(&old, &new, &[err(past), ok(untaken)])?,
                ExposureClass::WeaklyExposed,
                "{new}: Err at {past}, Ok at {untaken}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_second_side_assertion_keeps_the_weak_reading_of_the_first() -> Result<(), String> {
    for limit in [10, 256] {
        let class = |assertions: &[String]| {
            edge_class(
                &format!("n > {limit}"),
                &format!("n >= {limit}"),
                assertions,
            )
        };
        for (label, assertions) in [
            ("one Err", vec![err(limit)]),
            ("two Err", vec![err(limit), err(limit + 5)]),
            ("one Ok", vec![ok(limit - 1)]),
            ("two Ok", vec![ok(limit - 1), ok(limit - 5)]),
        ] {
            assert_eq!(
                class(&assertions)?,
                ExposureClass::WeaklyExposed,
                "{label} at {limit}"
            );
        }
        // Neither assertion reads what `check` returned.
        assert_eq!(
            class(&[
                format!("let _ = check({limit});"),
                "assert!(other(0).is_err());".to_string(),
                "assert!(other(1).is_ok());".to_string(),
            ])?,
            ExposureClass::ReachableUnrevealed,
            "another function's result at {limit}"
        );
    }
    // `is_ok` reads whether the closure panicked, not what `check` returned.
    // At 256 the shared literal still relates the two.
    assert_eq!(
        edge_class(
            "n > 10",
            "n >= 10",
            &[
                "assert!(std::panic::catch_unwind(|| check(10)).is_ok());".to_string(),
                "assert!(other(1).is_ok());".to_string(),
            ]
        )?,
        ExposureClass::ReachableUnrevealed
    );
    Ok(())
}

#[test]
fn an_exact_assertion_away_from_the_edge_keeps_the_side_flip() -> Result<(), String> {
    let both = [err(256), ok(255)];
    for (label, sides, extra, class) in [
        (
            "Ok value below the edge",
            &both[..],
            "assert_eq!(check(3), Ok(3));",
            ExposureClass::Exposed,
        ),
        (
            "Err value past the edge",
            &both[..],
            "assert_eq!(check(300), Err(E::TooLong));",
            ExposureClass::Exposed,
        ),
        (
            "one side only",
            &both[1..],
            "assert_eq!(check(3), Ok(3));",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let mut assertions = sides.to_vec();
        assertions.push(extra.to_string());
        assert_eq!(
            edge_class("n > 256", "n >= 256", &assertions)?,
            class,
            "{label}"
        );
    }
    Ok(())
}
