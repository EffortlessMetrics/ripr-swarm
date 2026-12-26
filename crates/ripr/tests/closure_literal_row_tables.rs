//! Public-API controls for RIPR-SPEC-0197 rule 8 and acceptance example 10 (#14215): a
//! closure applied to literal rows reads like the `for` table and the
//! helper `fn`.
//!
//! `[rows].iter().for_each(|row| ..)` and `.into_iter().for_each(..)` over a
//! non-empty literal array hand the owner every row. So does a closure bound
//! once with `let check = |q, e| ..;` and called only as top-level statements
//! with scalar literal arguments (`check(10, true); check(9, false);`):
//! each call is a row. Shapes that leave a row unrun or a cell unknown stay
//! uncredited, and every credited shape is checked against a compiled test
//! run of the correct and the wrong owner.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over(qty: u32) -> bool {
-    qty > 10
+    qty >= 10
 }
";

/// `over` on lines 1-3, `items` and the one test `checks` below it.
fn source(items: &str, body: &str) -> String {
    format!(
        "pub fn over(qty: u32) -> bool {{
    qty >= 10
}}

#[cfg(test)]
mod tests {{
    use super::*;
{items}    #[test]
    fn checks() {{
{body}
    }}
}}
"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str) -> Result<Self, String> {
        Self::create_with_diff(lib, DIFF)
    }

    fn create_with_diff(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-closure-literal-rows-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"closure-rows\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    /// The predicate and return-value classes of the changed line 2.
    fn classes(&self) -> Result<(ExposureClass, ExposureClass), String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let class_of = |family: ProbeFamily| {
            let mut found = output.findings.iter().filter(|finding| {
                finding.probe.location.line == 2 && finding.probe.family == family
            });
            match (found.next(), found.next()) {
                (Some(finding), None) => Ok(finding.class.clone()),
                other => Err(format!("premise: one {family:?} finding, got {other:?}")),
            }
        };
        Ok((
            class_of(ProbeFamily::Predicate)?,
            class_of(ProbeFamily::ReturnValue)?,
        ))
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Whether the compiled tests of `lib` pass; the source must compile.
fn tests_pass(lib: &str, label: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-closure-literal-rows-run-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("subject.rs");
    let executable = dir.join("subject-test");
    std::fs::write(&path, lib).map_err(|error| error.to_string())?;
    let compiled = Command::new("rustc")
        .args(["--edition=2024", "--test"])
        .arg(&path)
        .arg("-o")
        .arg(&executable)
        .output()
        .map_err(|error| error.to_string())?;
    if !compiled.status.success() {
        return Err(format!(
            "{label} does not compile: {}",
            String::from_utf8_lossy(&compiled.stderr)
        ));
    }
    let ran = Command::new(&executable)
        .output()
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(ran.status.success())
}

const BOUND: &str = "        let check = |q: u32, e: bool| assert_eq!(over(q), e);\n";

/// `(case, module items, test body, exposed)`.
fn cases() -> Vec<(&'static str, String, String, bool)> {
    let bound = |calls: &str| format!("{BOUND}{calls}");
    let table = |chain: &str, rows: &str| {
        format!("        {rows}{chain}.for_each(|(q, e)| assert_eq!(over(*q), *e));")
    };
    vec![
        (
            "for table control",
            String::new(),
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!(over(q), e);\n        }".to_string(),
            true,
        ),
        (
            "helper fn control",
            "    fn check(q: u32, e: bool) {\n        assert_eq!(over(q), e);\n    }\n".to_string(),
            "        check(10, true);\n        check(9, false);".to_string(),
            true,
        ),
        (
            "bound closure called with literal rows",
            String::new(),
            bound("        check(10, true);\n        check(9, false);"),
            true,
        ),
        (
            "bound closure called with literal rows, parameters in another order",
            String::new(),
            "        let check = |e: bool, q: u32| assert_eq!(over(q), e);\n        check(false, 9);\n        check(true, 10);".to_string(),
            true,
        ),
        (
            "bound closure without the boundary row",
            String::new(),
            bound("        check(11, true);\n        check(9, false);"),
            false,
        ),
        (
            "bound closure never called",
            String::new(),
            bound("        assert_eq!(over(9), false);"),
            false,
        ),
        (
            "bound closure called conditionally",
            String::new(),
            bound("        check(9, false);\n        if std::env::args().count() > 100 {\n            check(10, true);\n        }"),
            false,
        ),
        (
            "bound closure called with a non-literal argument",
            String::new(),
            bound("        check(9, false);\n        check(std::env::args().count() as u32 + 9, true);"),
            false,
        ),
        (
            "bound closure passed away",
            String::new(),
            bound("        check(10, true);\n        check(9, false);\n        let again = check;\n        again(11, true);"),
            false,
        ),
        (
            "bound closure capturing a test local",
            String::new(),
            "        let limit = 9;\n        let check = |q: u32, e: bool| assert_eq!(over(q + limit - 9), e);\n        check(10, true);\n        check(9, false);".to_string(),
            false,
        ),
        (
            "bound closure rebound with let mut",
            String::new(),
            "        let mut check = |q: u32, e: bool| assert_eq!(over(q), e);\n        check(10, true);\n        check(9, false);".to_string(),
            false,
        ),
        (
            "bound closure shadowed by a second binding",
            String::new(),
            bound("        check(10, true);\n        let check = |q: u32, e: bool| assert_eq!(over(q), e);\n        check(9, false);"),
            false,
        ),
        (
            "bound closure returned from a block",
            String::new(),
            bound("        check(10, true);\n        check(9, false);\n        let kept = { check };\n        kept(11, true);"),
            false,
        ),
        (
            "bound closure holding a nested closure",
            String::new(),
            "        let check = |q: u32, e: bool| {\n            let again = || assert_eq!(over(q), e);\n            again();\n        };\n        check(10, true);\n        check(9, false);".to_string(),
            false,
        ),
        (
            "bound closure that can return early",
            String::new(),
            "        let check = |q: u32, e: bool| {\n            if q == 10 {\n                return;\n            }\n            assert_eq!(over(q), e);\n        };\n        check(10, true);\n        check(9, false);".to_string(),
            false,
        ),
        (
            "bound closure with an early exit inside the assertion macro",
            String::new(),
            "        let check = |q: u32, e: bool| assert_eq!(over(q), if e { return } else { false });\n        check(10, true);\n        check(9, false);".to_string(),
            false,
        ),
        (
            "bound closure called inside a match arm",
            String::new(),
            bound("        check(9, false);\n        match std::env::args().count() {\n            100 => check(10, true),\n            _ => {}\n        }"),
            false,
        ),
        (
            "bound closure called inside a loop",
            String::new(),
            bound("        check(9, false);\n        for _ in 0..0 {\n            check(10, true);\n        }"),
            false,
        ),
        (
            "bound closure called after an early return",
            String::new(),
            bound("        check(9, false);\n        if std::env::args().count() > 100 {\n            return;\n        }\n        check(10, true);"),
            false,
        ),
        (
            "bound closure never called with the boundary row",
            String::new(),
            bound("        check(9, false);\n        check(8, false);"),
            false,
        ),
        (
            "for_each over iter",
            String::new(),
            "        [(10, true), (9, false)].iter().for_each(|(q, e)| assert_eq!(over(*q), *e));".to_string(),
            true,
        ),
        (
            "for_each over into_iter",
            String::new(),
            "        [(10, true), (9, false)].into_iter().for_each(|(q, e)| {\n            assert_eq!(over(q), e);\n        });".to_string(),
            true,
        ),
        (
            "for_each table without the boundary row",
            String::new(),
            table(".iter()", "[(11, true), (9, false)]"),
            false,
        ),
        (
            "for_each empty table",
            String::new(),
            table(".iter()", "[(10, true); 0]") + "\n        assert_eq!(over(9), false);",
            false,
        ),
        (
            "for_each non-literal iterable",
            String::new(),
            "        let rows = vec![(10, true), (9, false)];\n        rows.iter().for_each(|(q, e)| assert_eq!(over(*q), *e));".to_string(),
            false,
        ),
        (
            "for_each after filter",
            String::new(),
            table(".iter().filter(|row| row.0 > 1000)", "[(10, true), (9, false)]"),
            false,
        ),
        (
            "for_each after take",
            String::new(),
            table(".iter().take(1)", "[(9, false), (10, true)]"),
            false,
        ),
        (
            "for_each after skip",
            String::new(),
            table(".iter().skip(1)", "[(10, true), (9, false)]"),
            false,
        ),
        (
            "for_each with a row computed by the owner",
            String::new(),
            table(".iter()", "[(10, over(10)), (9, false)]"),
            false,
        ),
        (
            "for_each with an early return inside the assertion macro",
            String::new(),
            "        [(10, true), (9, false)].iter().for_each(|(q, e)| assert_eq!(over(*q), if *e { return } else { false }));".to_string(),
            false,
        ),
        (
            "for_each with a nested closure",
            String::new(),
            "        [(10, true), (9, false)].iter().for_each(|(q, e)| {\n            let again = || assert_eq!(over(*q), *e);\n            again();\n        });".to_string(),
            false,
        ),
    ]
}

#[test]
fn closures_over_literal_rows_read_like_the_for_table_and_the_helper_fn() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for (case, items, body, exposed) in cases() {
        let lib = source(&items, &body);
        let repo = TempRepo::create(&lib)?;
        let (predicate, return_value) = repo.classes()?;
        // The correct owner passes every shape, so each case compares like
        // with like.
        assert!(tests_pass(&lib, case)?, "{case}: correct owner passes");
        if !exposed {
            // Only the changed `>=` boundary is claimed: a table of two
            // `bool` rows may still pin the returned value.
            if predicate == ExposureClass::Exposed {
                mismatches.push(format!("{case}: predicate must not be exposed"));
            }
            continue;
        }
        for (family, class) in [("predicate", predicate), ("return_value", return_value)] {
            if class != ExposureClass::Exposed {
                mismatches.push(format!("{case}: {family} is {class:?}, want exposed"));
            }
        }
        // A credited shape must really catch the wrong `>`.
        let wrong = lib.replace("qty >= 10", "qty > 10");
        assert_ne!(wrong, lib, "{case}: mutation applies");
        assert!(!tests_pass(&wrong, case)?, "{case}: wrong owner is caught");
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

/// A closure table reads exactly like the `for` table over the same rows,
/// including the rows that never reach the boundary.
#[test]
fn a_for_each_table_without_the_boundary_row_reads_like_the_for_table() -> Result<(), String> {
    let rows = "[(11, true), (9, false)]";
    let for_loop =
        format!("        for (q, e) in {rows} {{\n            assert_eq!(over(q), e);\n        }}");
    let for_each = format!("        {rows}.iter().for_each(|(q, e)| assert_eq!(over(*q), *e));");
    let classes = |body: &str| TempRepo::create(&source("", body))?.classes();
    assert_eq!(classes(&for_each)?, classes(&for_loop)?);
    assert_ne!(classes(&for_each)?.0, ExposureClass::Exposed);
    Ok(())
}

/// A bound closure reads exactly like the `for` table and the helper `fn`
/// over the same rows, including one-sided rows that do reach the boundary.
#[test]
fn a_bound_closure_reads_like_the_for_table_and_the_helper_fn_on_any_rows() -> Result<(), String> {
    let helper = "    fn check(q: u32, e: bool) {\n        assert_eq!(over(q), e);\n    }\n";
    for rows in [
        [(10, true), (11, true)],
        [(11, true), (9, false)],
        [(9, false), (8, false)],
        [(10, true), (9, false)],
    ] {
        let calls: String = rows
            .iter()
            .map(|(q, e)| format!("        check({q}, {e});\n"))
            .collect();
        let table: Vec<String> = rows.iter().map(|(q, e)| format!("({q}, {e})")).collect();
        let for_loop = format!(
            "        for (q, e) in [{}] {{\n            assert_eq!(over(q), e);\n        }}",
            table.join(", ")
        );
        let helper_fn = TempRepo::create(&source(helper, calls.trim_end()))?.classes()?;
        let bound =
            TempRepo::create(&source("", &format!("{BOUND}{}", calls.trim_end())))?.classes()?;
        let table = TempRepo::create(&source("", &for_loop))?.classes()?;
        assert_eq!(bound, helper_fn, "{rows:?}: bound closure vs helper fn");
        assert_eq!(bound, table, "{rows:?}: bound closure vs for table");
    }
    Ok(())
}

/// A binding in the closure body that shadows a parameter means the passed
/// cells never reach the owner: `{ let q = 3; assert_eq!(over(q), e) }`
/// calls only `over(3)`, which both `>` and `>=` answer the same way, so
/// neither family is credited.
#[test]
fn a_bound_closure_that_rebinds_a_parameter_is_not_exposed() -> Result<(), String> {
    for closure in [
        "|q: u32, e: bool| { let q = 3; assert_eq!(over(q), e) }",
        "|q: u32, e: bool| { let q = q + 100; assert_eq!(over(q), e) }",
        "|q: u32, e: bool| assert_eq!({ let q = 3; over(q) }, e)",
    ] {
        let body = format!(
            "        let check = {closure};\n        check(10, true);\n        check(9, false);"
        );
        let (predicate, return_value) = TempRepo::create(&source("", &body))?.classes()?;
        assert_ne!(predicate, ExposureClass::Exposed, "{closure}: predicate");
        assert_ne!(
            return_value,
            ExposureClass::Exposed,
            "{closure}: return_value"
        );
    }
    Ok(())
}

/// An import in the closure body may shadow the owner: with
/// `{ use other::over; .. }` the rows reach `other::over`, never the changed
/// `over`, so neither family is credited.
#[test]
fn a_bound_closure_that_imports_a_shadowing_owner_is_not_exposed() -> Result<(), String> {
    let items = "    mod other {\n        pub fn over(q: u32) -> bool {\n            q > 10\n        }\n    }\n";
    let body = "        let check = |q: u32, e: bool| {\n            use other::over;\n            assert_eq!(over(q), e)\n        };\n        check(10, false);\n        check(11, true);";
    let (predicate, return_value) = TempRepo::create(&source(items, body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A cast on a parameter hides the value the owner receives: rows `1` and
/// `2` never reach the boundary, so the returned value is not credited.
#[test]
fn a_bound_closure_that_casts_a_parameter_is_not_exposed() -> Result<(), String> {
    let body = "        let check = |q: i64, e: bool| assert_eq!(over(q as u32), e);\n        check(1, false);\n        check(2, false);";
    let (predicate, return_value) = TempRepo::create(&source("", body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// An operator around a parameter hides the value the owner receives:
/// `over(!q)` with rows `10` and `9` calls `over(!10)` and `over(!9)`, which
/// both versions answer `true`, so the returned value is not credited.
#[test]
fn a_bound_closure_that_negates_a_parameter_is_not_exposed() -> Result<(), String> {
    let body = "        let check = |q: u32, e: bool| assert_eq!(over(!q), e);\n        check(10, true);\n        check(9, true);";
    let (predicate, return_value) = TempRepo::create(&source("", body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A `#[cfg]` that drops a parameter and an argument shifts the cells: the
/// compiled test calls `over(11)` and `over(9)`, which both versions answer
/// the same way.
#[test]
fn a_bound_closure_with_a_cfg_parameter_is_not_exposed() -> Result<(), String> {
    let body = "        let check = |#[cfg(any())] _skip: u32, q: u32, _extra: u32, e: bool| assert_eq!(over(q), e);\n        check(11, 10, #[cfg(any())] 0, false);\n        check(9, 9, #[cfg(any())] 0, false);";
    let (predicate, return_value) = TempRepo::create(&source("", body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A renamed `std::process::exit` in the body ends the test after the first
/// row, so the boundary row second never runs.
#[test]
fn a_bound_closure_that_calls_a_renamed_exit_is_not_exposed() -> Result<(), String> {
    let items = "    use std::process::exit as finish;\n";
    let body = "        let check = |q: u32, e: bool| {\n            assert_eq!(over(q), e);\n            finish(0)\n        };\n        check(9, false);\n        check(10, true);";
    let (predicate, return_value) = TempRepo::create(&source(items, body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A test named like its closure reads the same as any other name.
#[test]
fn a_test_named_like_its_closure_reads_the_same() -> Result<(), String> {
    let calls = "        check(10, true);\n        check(9, false);";
    let lib = source("", &format!("{BOUND}{calls}"));
    let renamed = lib.replace("fn checks()", "fn check()");
    assert_ne!(renamed, lib, "premise: the test is renamed");
    let original = TempRepo::create(&lib)?.classes()?;
    assert_eq!(original, (ExposureClass::Exposed, ExposureClass::Exposed));
    assert_eq!(TempRepo::create(&renamed)?.classes()?, original);
    Ok(())
}

/// A callee written as an expression, `(finish)(q)`, may end the test on the
/// first row just like a named one.
#[test]
fn a_bound_closure_that_calls_a_parenthesized_exit_is_not_exposed() -> Result<(), String> {
    let items = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n";
    let body = "        let check = |q: u32, e: bool| assert_eq!({ (finish)(q); over(q) }, e);\n        check(10, true);\n        check(9, false);";
    let (predicate, return_value) = TempRepo::create(&source(items, body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A `loop` in the body never ends (a `break` refuses), so the boundary row
/// after the first never runs.
#[test]
fn a_bound_closure_whose_body_loops_is_not_exposed() -> Result<(), String> {
    let body = "        let check = |q: u32, e: bool| {\n            loop {\n                assert_eq!(over(q), e);\n            }\n        };\n        check(9, false);\n        check(10, true);";
    let (predicate, return_value) = TempRepo::create(&source("", body))?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}

/// A `char` row is not placed against the boundary: `'b'` and `'c'` both
/// sit above `'a'`, so neither version of `c > 'a'` / `c >= 'a'` differs.
#[test]
fn a_bound_closure_over_char_rows_is_not_exposed() -> Result<(), String> {
    let lib = source(
        "",
        "        let check = |q: char, e: bool| assert_eq!(over(q), e);\n        check('b', true);\n        check('c', true);",
    )
    .replace(
        "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}",
        "pub fn over(qty: char) -> bool {\n    qty >= 'a'\n}",
    );
    assert!(
        lib.contains("qty >= 'a'"),
        "premise: the owner takes a char"
    );
    let diff = DIFF
        .replace(
            "pub fn over(qty: u32) -> bool {",
            "pub fn over(qty: char) -> bool {",
        )
        .replace("-    qty > 10", "-    qty > 'a'")
        .replace("+    qty >= 10", "+    qty >= 'a'");
    let (predicate, return_value) = TempRepo::create_with_diff(&lib, &diff)?.classes()?;
    assert_ne!(predicate, ExposureClass::Exposed, "predicate");
    assert_ne!(return_value, ExposureClass::Exposed, "return_value");
    Ok(())
}
