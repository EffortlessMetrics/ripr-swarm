//! #19534 (third slice): a changed early `return <float literal>;` of an owner
//! the `&str` or integer-guard reading established is credited through a
//! same-file tolerance macro (`assert_delta!(1.0, owner("", ""))`, strsim's
//! shape) exactly when the macro's check `(x - y).abs() > d`, computed in `f64`
//! over each version's returned literal, fails on one version and passes on the
//! other. Every other shape keeps the reading it had before the rule: the
//! `expected` table below is the class each control read on the unchanged tree.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// strsim's macro (src/lib.rs, inside `mod tests`).
const MACRO: &str = r#"macro_rules! assert_delta {
        ($x:expr, $y:expr) => {
            assert_delta!($x, $y, 1e-5);
        };
        ($x:expr, $y:expr, $d:expr) => {
            if ($x - $y).abs() > $d {
                panic!(
                    "assertion failed: actual: `{}`, expected: `{}`: \
                    actual not within < {} of expected",
                    $x, $y, $d
                );
            }
        };
    }"#;

const DIST: &str = "pub fn dist(a: &str, b: &str) -> usize {
    a.len().max(b.len())
}
fn helper(n: u32) -> f64 {
    n as f64
}
";

const TAIL: &str = "1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)";
const BOTH: &str = "a.is_empty() && b.is_empty()";

/// One file: the owner (after side), file-level items, the items inside
/// `mod tests` before the test, the test's attributes and body.
fn lib(row: &Row) -> String {
    format!(
        "{}
{}
#[cfg(test)]
mod tests {{
    use super::*;
    {}

    #[test]{}
    fn it_works() {{
        {}
    }}
{}}}
",
        row.after, row.extra, row.prelude, row.test_attrs, row.asserts, row.postlude
    )
}

/// A unified diff covering the whole function, with correct hunk line counts.
fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "fixture functions must align line for line"
    );
    assert!(
        before_lines.iter().zip(&after_lines).any(|(b, a)| b != a),
        "fixture functions must differ somewhere"
    );
    let count = before_lines.len();
    let mut hunk = String::new();
    for (before, after) in before_lines.iter().zip(&after_lines) {
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{count} +1,{count} @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-early-return-tolerance-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"tolerance\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[derive(Clone)]
struct Row {
    name: &'static str,
    before: String,
    after: String,
    /// File-level items between the owner and `mod tests`.
    extra: String,
    /// Items inside `mod tests`, before the test.
    prelude: String,
    /// Items inside `mod tests`, after the test.
    postlude: String,
    asserts: String,
    /// Extra attribute lines under `#[test]`.
    test_attrs: &'static str,
}

fn str_owner(early: &str, tail: &str) -> String {
    format!(
        "pub fn normalized(a: &str, b: &str) -> f64 {{
    if {BOTH} {{
        return {early};
    }}
    {tail}
}}"
    )
}

fn int_owner(early: &str) -> String {
    format!(
        "pub fn ratio(n: u32, d: u32) -> f64 {{
    if d == 0 {{
        return {early};
    }}
    helper(n) / helper(d)
}}"
    )
}

/// The `&str` owner `normalized` whose early return changes `early.0 ->
/// early.1`, tested by `asserts` beside strsim's macro.
fn s(name: &'static str, early: (&str, &str), asserts: &str) -> Row {
    Row {
        name,
        before: str_owner(early.0, TAIL),
        after: str_owner(early.1, TAIL),
        extra: DIST.to_string(),
        prelude: MACRO.to_string(),
        postlude: String::new(),
        asserts: asserts.to_string(),
        test_attrs: "",
    }
}

/// The integer-guard owner `ratio` (float return).
fn n(name: &'static str, early: (&str, &str), asserts: &str) -> Row {
    Row {
        before: int_owner(early.0),
        after: int_owner(early.1),
        ..s(name, early, asserts)
    }
}

const CALL: &str = "normalized(\"\", \"\")";

/// `assert_delta!(1.0, normalized("", ""))` with the pin and delta given.
fn delta(pin: &str, delta: Option<&str>) -> String {
    match delta {
        Some(d) => format!("assert_delta!({pin}, {CALL}, {d});"),
        None => format!("assert_delta!({pin}, {CALL});"),
    }
}

fn with_macro(mut row: Row, definition: &str) -> Row {
    row.prelude = definition.to_string();
    row
}

fn edited(row: Row, from: &str, to: &str) -> Row {
    assert!(MACRO.contains(from), "{from}");
    let definition = row.prelude.replacen(from, to, 1);
    with_macro(row, &definition)
}

fn class_of(row: &Row) -> Result<Option<ExposureClass>, String> {
    let repo = TempRepo::create(&lib(row), &fn_diff(&row.before, &row.after))?;
    let findings = repo.findings()?;
    let line = row
        .after
        .lines()
        .zip(row.before.lines())
        .position(|(after, before)| after != before)
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no changed line", row.name))?;
    let mut on = findings
        .iter()
        .filter(|f| f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == line);
    match (on.next(), on.next()) {
        (Some(f), None) => Ok(Some(f.class.clone())),
        (None, None) if findings.is_empty() => Ok(None),
        other => Err(format!(
            "{}: premise: one return_value finding on line {line}: {other:?} in {findings:?}",
            row.name
        )),
    }
}

/// The same row with its test body written by `asserts`.
fn rewritten(row: &Row, asserts: &str) -> Row {
    Row {
        asserts: asserts.to_string(),
        ..row.clone()
    }
}

/// Positive rows, each with the `assert_eq!` statement that reads the same
/// exact pin (the parity twin).
fn positives() -> Vec<(Row, String)> {
    let eq = |pin: &str| format!("assert_eq!({CALL}, {pin});");
    vec![
        (
            s("strsim_old_pin", ("1.0", "0.0"), &delta("1.0", None)),
            eq("1.0"),
        ),
        (
            s("strsim_new_pin", ("1.0", "0.0"), &delta("0.0", None)),
            eq("0.0"),
        ),
        (
            s("pin_near_old", ("1.0", "0.0"), &delta("1.000001", None)),
            eq("1.0"),
        ),
        (
            s("pin_near_new", ("1.0", "0.0"), &delta("0.000001", None)),
            eq("0.0"),
        ),
        (
            s(
                "three_arguments",
                ("1.0", "0.0"),
                &delta("1.0", Some("0.5")),
            ),
            eq("1.0"),
        ),
        (
            s(
                "exponent_delta",
                ("1.0", "0.0"),
                &delta("1.0", Some("1e-3")),
            ),
            eq("1.0"),
        ),
        (
            s(
                "owner_call_first",
                ("1.0", "0.0"),
                &format!("assert_delta!({CALL}, 1.0);"),
            ),
            eq("1.0"),
        ),
        (
            s(
                "negative_pin",
                ("-1.0", "0.0"),
                &format!("assert_delta!(-1.0, {CALL});"),
            ),
            eq("-1.0"),
        ),
        (
            s("rising_value", ("0.0", "1.0"), &delta("1.0", None)),
            eq("1.0"),
        ),
        (
            s(
                "wide_delta_between_versions",
                ("1.0", "0.0"),
                &delta("1.0", Some("0.999")),
            ),
            eq("1.0"),
        ),
        (
            edited(
                s("reversed_subtraction", ("1.0", "0.0"), &delta("1.0", None)),
                "($x - $y)",
                "($y - $x)",
            ),
            eq("1.0"),
        ),
        (
            {
                let mut row = s(
                    "macro_before_the_test_module",
                    ("1.0", "0.0"),
                    &delta("1.0", None),
                );
                row.extra = format!("{DIST}{MACRO}\n");
                row.prelude = String::new();
                row
            },
            eq("1.0"),
        ),
        (
            {
                let mut row = s("test_beside_a_plain_assert_eq", ("1.0", "0.0"), "");
                row.asserts = format!("{}\n        assert_eq!(1 + 1, 2);", delta("1.0", None));
                row
            },
            eq("1.0"),
        ),
        (
            n(
                "integer_guard_owner",
                ("1.0", "0.0"),
                "assert_delta!(1.0, ratio(3, 0));",
            ),
            "assert_eq!(ratio(3, 0), 1.0);".to_string(),
        ),
        (
            n(
                "integer_guard_new_pin",
                ("1.0", "0.0"),
                "assert_delta!(0.0, ratio(3, 0));",
            ),
            "assert_eq!(ratio(3, 0), 0.0);".to_string(),
        ),
    ]
}

#[test]
fn a_tolerance_check_that_tells_the_versions_apart_is_exposed() -> Result<(), String> {
    let mut missed = Vec::new();
    for (row, _) in positives() {
        let class = class_of(&row)?;
        if class != Some(ExposureClass::Exposed) {
            missed.push(format!("{}: {class:?}", row.name));
        }
    }
    assert!(missed.is_empty(), "not exposed: {missed:#?}");
    Ok(())
}

/// Each positive's exact `assert_eq!` twin reads the same class: the macro
/// adds no credit the plain pin would not have.
#[test]
fn every_positive_reads_as_its_assert_eq_twin() -> Result<(), String> {
    let mut apart = Vec::new();
    for (row, twin) in positives() {
        let eq_row = rewritten(&row, &twin);
        let (macro_class, eq_class) = (class_of(&row)?, class_of(&eq_row)?);
        if macro_class != eq_class {
            apart.push(format!("{}: {macro_class:?} vs {eq_class:?}", row.name));
        }
    }
    assert!(
        apart.is_empty(),
        "differs from its assert_eq twin: {apart:#?}"
    );
    Ok(())
}
