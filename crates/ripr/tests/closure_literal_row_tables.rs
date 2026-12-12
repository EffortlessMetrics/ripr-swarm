//! Public-API controls for RIPR-SPEC-0197 rule 8 and acceptance example 10 (#14215): a
//! closure applied to literal rows reads like the `for` table and the
//! helper `fn`.
//!
//! `[rows].iter().for_each(|row| ..)` and `.into_iter().for_each(..)` over a
//! non-empty literal array hand the owner every row. The bound-closure form
//! (`let check = |q, e| ..; check(10, true); ..`) is not credited yet
//! (#14215 remainder); its uncredited controls are pinned here so the
//! credit cannot arrive without them. Shapes that leave a
//! row unrun or a cell unknown stay uncredited, and every credited shape
//! is checked against a compiled test run of the correct and the wrong owner.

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
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|error| error.to_string())?;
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
            "bound closure, one side only",
            String::new(),
            bound("        check(10, true);\n        check(11, true);"),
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
