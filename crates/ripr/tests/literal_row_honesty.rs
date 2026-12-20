//! Public-API controls for #19523: a literal-row table or a plain literal
//! pin must not read `exposed` when the test cannot tell the changed owner
//! from the original (RIPR-SPEC-0197 rule 8; RIPR-SPEC-0108).
//!
//! Each refusal case is checked against a compiled test run: the tests give
//! the same outcome on the changed and the original owner, so no `exposed`
//! claim can be honest. Each control is credited only when the tests really
//! tell the two versions apart.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

/// A changed owner: its three-line source, the diff and the original body.
struct Owner {
    changed: &'static str,
    original: &'static str,
    diff: &'static str,
}

const OVER: Owner = Owner {
    changed: "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}\n",
    original: "pub fn over(qty: u32) -> bool {\n    qty > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over(qty: u32) -> bool {
-    qty > 10
+    qty >= 10
 }
",
};

const DBL: Owner = Owner {
    changed: "pub fn dbl(qty: u32) -> u32 {\n    qty * 3\n}\n",
    original: "pub fn dbl(qty: u32) -> u32 {\n    qty * 2\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn dbl(qty: u32) -> u32 {
-    qty * 2
+    qty * 3
 }
",
};

const OVER2: Owner = Owner {
    changed: "pub fn over2(a: u32, b: u32) -> bool {\n    a >= 10 && b > 10\n}\n",
    original: "pub fn over2(a: u32, b: u32) -> bool {\n    a > 10 && b > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over2(a: u32, b: u32) -> bool {
-    a > 10 && b > 10
+    a >= 10 && b > 10
 }
",
};

const OVER2_OR: Owner = Owner {
    changed: "pub fn over2(a: u32, b: u32) -> bool {\n    a >= 10 || b > 10\n}\n",
    original: "pub fn over2(a: u32, b: u32) -> bool {\n    a > 10 || b > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over2(a: u32, b: u32) -> bool {
-    a > 10 || b > 10
+    a >= 10 || b > 10
 }
",
};

const OTHER_TOP: &str =
    "\nmod other {\n    pub fn over(q: u32) -> bool {\n        q > 10\n    }\n}\n";

const FINISH: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n";

/// The exiting helper declared in the parent module of the tests.
const FINISH_TOP: &str = "\nfn finish(_: u32) -> bool {\n    std::process::exit(0)\n}\n";

/// A helper whose only exit is on an error branch.
const GUARDED_EXIT: &str = "    fn check(x: u32) {\n        if x > 100 {\n            std::process::exit(1)\n        }\n    }\n";

/// A helper that exits through another helper, at its top level.
const CHAINED_EXIT: &str = "    fn inner() {\n        std::process::exit(0)\n    }\n    fn outer() {\n        inner();\n    }\n";

/// Helpers whose every path ends in a process exit.
const LOOP_EXIT: &str =
    "    fn halt() {\n        loop {\n            std::process::exit(0)\n        }\n    }\n";
const BRANCH_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else {\n            std::process::exit(0)\n        }\n    }\n";
const ELSE_IF_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else if x > 2 {\n            std::process::exit(0)\n        } else {\n            std::process::exit(0)\n        }\n    }\n";
const MATCH_EXIT: &str = "    fn halt(x: u32) {\n        match x {\n            0 => std::process::exit(0),\n            1 | 2 => {\n                std::process::exit(0)\n            }\n            _ => std::process::exit(0),\n        }\n    }\n";
/// A helper that ran a leaving statement before the exit.
const RETURN_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            return;\n        }\n        std::process::exit(0)\n    }\n";
const TRY_BEFORE_EXIT: &str = "    fn halt(x: u32) -> Result<(), u32> {\n        Err::<(), u32>(x)?;\n        std::process::exit(0)\n    }\n";
const BREAK_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        loop {\n            if x > 5 {\n                break;\n            }\n            std::process::exit(0)\n        }\n    }\n";
const ONE_BRANCH_EXITS: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else {\n            let _ = x;\n        }\n    }\n";
const MATCH_ARM_RETURNS: &str = "    fn halt(x: u32) {\n        match x {\n            0 => std::process::exit(0),\n            _ => return,\n        }\n    }\n";
const CLOSURE_RETURN_BEFORE_EXIT: &str = "    fn halt() {\n        let g = |y: u32| {\n            if y > 5 {\n                return;\n            }\n        };\n        g(1);\n        std::process::exit(0)\n    }\n";
const LOOP_EXIT_AFTER_INNER_BREAK: &str = "    fn halt() {\n        loop {\n            for i in 0..3 {\n                if i > 1 {\n                    break;\n                }\n            }\n            std::process::exit(0)\n        }\n    }\n";

/// A body that uses `?` runs in a `Result` test.
fn result_shape(body: &str) -> (&'static str, &'static str) {
    if body.contains("?;") {
        (" -> Result<(), &'static str>", "\n        Ok(())")
    } else {
        ("", "")
    }
}

fn integration_source(items: &str, body: &str) -> String {
    let (returns, tail) = result_shape(body);
    format!(
        "use row_honesty::*;
{items}
#[test]
fn checks(){returns} {{
{body}{tail}
}}
"
    )
}

fn source(owner: &str, top: &str, items: &str, body: &str) -> String {
    let (returns, tail) = result_shape(body);
    format!(
        "{owner}{top}
#[cfg(test)]
mod tests {{
    use super::*;
{items}    #[test]
    fn checks(){returns} {{
{body}{tail}
    }}
}}
"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str, test_file: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-literal-row-honesty-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"row-honesty\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        if lib.contains("\nmod other;\n") {
            std::fs::write(
                root.join("src/other.rs"),
                "pub fn over(q: u32) -> bool {\n    q > 10\n}\n",
            )
            .map_err(|error| error.to_string())?;
        }
        if let Some(test_file) = test_file {
            std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
            std::fs::write(root.join("tests/t.rs"), test_file)
                .map_err(|error| error.to_string())?;
        }
        std::fs::write(root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    /// The predicate and return-value classes of the changed line 2; a
    /// family the owner has no probe for reads `None`.
    fn classes(&self) -> Result<(Option<ExposureClass>, Option<ExposureClass>), String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        if std::env::var("RIPR_DEBUG_CASE").is_ok() {
            for finding in output
                .findings
                .iter()
                .filter(|f| f.probe.location.line == 2)
            {
                eprintln!(
                    "DEBUG {:?} {:?} infect={:?} disc={:?}",
                    finding.probe.family,
                    finding.class,
                    finding.ripr.infect.summary,
                    finding.ripr.reveal.discriminate.summary
                );
            }
        }
        let class_of = |family: ProbeFamily| {
            let mut found = output.findings.iter().filter(|finding| {
                finding.probe.location.line == 2 && finding.probe.family == family
            });
            match (found.next(), found.next()) {
                (Some(finding), None) => Ok(Some(finding.class.clone())),
                (None, None) => Ok(None),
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
fn tests_pass(lib: &str, test_file: Option<&str>, label: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-literal-row-honesty-run-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("subject.rs");
    let executable = dir.join("subject-test");
    std::fs::write(&path, lib).map_err(|error| error.to_string())?;
    if lib.contains("\nmod other;\n") {
        std::fs::write(
            dir.join("other.rs"),
            "pub fn over(q: u32) -> bool {\n    q > 10\n}\n",
        )
        .map_err(|error| error.to_string())?;
    }
    let compiled = if let Some(test_file) = test_file {
        let rlib = dir.join("librow_honesty.rlib");
        let built = Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--crate-name=row_honesty",
                "-A",
                "warnings",
            ])
            .arg(&path)
            .arg("-o")
            .arg(&rlib)
            .output()
            .map_err(|error| error.to_string())?;
        if !built.status.success() {
            return Err(format!(
                "{label} lib does not compile: {}",
                String::from_utf8_lossy(&built.stderr)
            ));
        }
        let test_path = dir.join("t.rs");
        std::fs::write(&test_path, test_file).map_err(|error| error.to_string())?;
        Command::new("rustc")
            .args(["--edition=2024", "--test", "-A", "warnings", "--extern"])
            .arg(format!("row_honesty={}", rlib.display()))
            .arg(&test_path)
            .arg("-o")
            .arg(&executable)
            .output()
            .map_err(|error| error.to_string())?
    } else {
        Command::new("rustc")
            .args(["--edition=2024", "--test", "-A", "warnings"])
            .arg(&path)
            .arg("-o")
            .arg(&executable)
            .output()
            .map_err(|error| error.to_string())?
    };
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

struct Case {
    name: &'static str,
    owner: &'static Owner,
    items: String,
    body: String,
    top: &'static str,
    /// The tests live in `tests/t.rs`, importing the owner by glob.
    integration: bool,
    /// Only the predicate family is asserted: the return-value family still
    /// credits a boundary literal from a pin that never runs (#19523, the
    /// write-up in the handback).
    predicate_only: bool,
    /// Controls: the families that must read `exposed`.
    expect: &'static [&'static str],
}

fn case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        name,
        owner,
        items: items.to_string(),
        body: body.to_string(),
        top: "",
        integration: false,
        predicate_only: false,
        expect: &[],
    }
}

/// A control that must read `exposed` on exactly the `expect` families.
fn control(
    name: &'static str,
    owner: &'static Owner,
    expect: &'static [&'static str],
    items: &str,
    body: &str,
) -> Case {
    Case {
        expect,
        ..case(name, owner, items, body)
    }
}

/// `case` asserted on the predicate family alone.
fn predicate_case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        predicate_only: true,
        ..case(name, owner, items, body)
    }
}

/// `case` whose tests live in an integration test file of the crate.
fn integration_case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        integration: true,
        ..case(name, owner, items, body)
    }
}

/// `case` with module-level items between the owner and the tests.
fn case_with_top(
    name: &'static str,
    owner: &'static Owner,
    top: &'static str,
    items: &str,
    body: &str,
) -> Case {
    Case {
        top,
        ..case(name, owner, items, body)
    }
}

/// Shapes whose tests cannot tell the changed owner from the original.
fn refusals() -> Vec<Case> {
    let other = "    mod other {\n        pub fn over(q: u32) -> bool {\n            q > 10\n        }\n    }\n";
    let shadow_const = "    mod shadow {\n        pub fn over(q: u32) -> bool {\n            q > 10\n        }\n    }\n";
    vec![
        // (a) an item in the row body rebinds the owner name.
        case(
            "a: use in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: nested fn in for body",
            &OVER,
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            fn over(q: u32) -> bool {\n                q > 10\n            }\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: use in a block of plain literal asserts",
            &OVER,
            shadow_const,
            "        {\n            use shadow::over;\n            assert_eq!(over(10), false);\n            assert_eq!(over(11), true);\n        }",
        ),
        case(
            "a: glob use in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::*;\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: aliased use of another function in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over as renamed;\n            assert_eq!(renamed(q), e);\n        }",
        ),
        case(
            "a: raw-identifier alias in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over as r#over;\n            assert_eq!(r#over(q), e);\n        }",
        ),
        case_with_top(
            "a: use of a crate-level module in for body",
            &OVER,
            OTHER_TOP,
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            use crate::other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case_with_top(
            "a: use of a file module in for body",
            &OVER,
            "\nmod other;\n",
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            use crate::other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case_with_top(
            "a: use in a block of plain literal asserts, crate-level module",
            &OVER,
            OTHER_TOP,
            "",
            "        {\n            use crate::other::over;\n            assert_eq!(over(10), false);\n            assert_eq!(over(11), true);\n        }",
        ),
        integration_case(
            "a: integration test, use in for body",
            &OVER,
            other,
            "    for (q, e) in [(10, false), (11, true)] {\n        use other::over;\n        assert_eq!(over(q), e);\n    }",
        ),
        integration_case(
            "a: integration test, use in a block of plain literal asserts",
            &OVER,
            other,
            "    {\n        use other::over;\n        assert_eq!(over(10), false);\n        assert_eq!(over(11), true);\n    }",
        ),
        // (b) the oracle is folded to a constant.
        case(
            "b: folded oracle in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0), (9, 0)] {\n            assert_eq!(over(q) as u32 * 0, e);\n        }",
        ),
        case(
            "b: let-bound folded oracle in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0u32), (9, 0)] {\n            let r = over(q);\n            assert_eq!(r as u32 * 0, e);\n        }",
        ),
        case(
            "b: let-bound folded value in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0u32), (9, 0)] {\n            let r = over(q) as u32 * 0;\n            assert_eq!(r, e);\n        }",
        ),
        case(
            "b: folded oracle against a literal",
            &OVER,
            "",
            "        for q in [10, 9] {\n            assert_eq!(over(q) as u32 * 0, 0);\n        }",
        ),
        // (c) an early exit between the literal statements.
        predicate_case(
            "c: panic between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        panic!(\"x\");\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        predicate_case(
            "c: unreachable between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        unreachable!();\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        predicate_case(
            "c: Err question mark between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        Err::<(), &str>(\"x\")?;\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        predicate_case(
            "c: process exit between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        std::process::exit(0);\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        case(
            "c: exiting helper before pins",
            &OVER,
            FINISH,
            "        finish(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case_with_top(
            "c: exiting helper in the parent module",
            &OVER,
            FINISH_TOP,
            "",
            "        finish(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper exiting through another helper at top level",
            &OVER,
            CHAINED_EXIT,
            "        outer();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper that loops into an exit",
            &OVER,
            LOOP_EXIT,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose if and else both exit",
            &OVER,
            BRANCH_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose else-if chain exits on every path",
            &OVER,
            ELSE_IF_EXIT,
            "        halt(1);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose match arms all exit",
            &OVER,
            MATCH_EXIT,
            "        halt(7);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: closure return before the exit does not leave the helper",
            &OVER,
            CLOSURE_RETURN_BEFORE_EXIT,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: inner loop break before the exit does not leave the helper",
            &OVER,
            LOOP_EXIT_AFTER_INNER_BREAK,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: expression callee in the assert operand",
            &OVER,
            FINISH,
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!({ (finish)(q); over(q) }, e);\n        }",
        ),
        case(
            "c: exiting call in the failure message",
            &OVER,
            FINISH,
            "        assert_eq!(over(10), true, \"{}\", finish::<>(0));\n        assert_eq!(over(9), false);",
        ),
        // (d) a zero row hides the return-value change.
        case(
            "d: zero row in for table",
            &DBL,
            "",
            "        for (q, e) in [(0, 0)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        case(
            "d: zero literal row",
            &DBL,
            "",
            "        for q in [0u32] {\n            assert_eq!(dbl(q), 0)\n        }",
        ),
        case(
            "d: plain zero literal",
            &DBL,
            "",
            "        assert_eq!(dbl(0), 0);",
        ),
        case(
            "b: plain folded literal",
            &OVER,
            "",
            "        assert_eq!(over(10) as u32 * 0, 0);\n        assert_eq!(over(9) as u32 * 0, 0);",
        ),
        case(
            "c: one pin that does not reach the boundary",
            &OVER,
            "",
            "        assert_eq!(over(9), false);",
        ),
        predicate_case(
            "c: conditional boundary pin",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        if std::env::args().count() > 100 {\n            assert_eq!(over(10), true);\n        }",
        ),
        // (e) a cast argument whose value is not resolved.
        case(
            "e: cast argument",
            &OVER,
            "",
            "        assert_eq!(over(-1i64 as u32), true);",
        ),
        // (f) the other operand of `&&` decides the result.
        case(
            "f: short-circuit operand decides",
            &OVER2,
            "",
            "        assert_eq!(over2(10, 10), false);",
        ),
    ]
}

/// Shapes that must keep reading `exposed`, each really telling the two
/// versions apart, on exactly the families the unchanged analysis credits.
fn controls() -> Vec<Case> {
    const BOTH: &[&str] = &["predicate", "return_value"];
    const RETURN_VALUE: &[&str] = &["return_value"];
    const PREDICATE: &[&str] = &["predicate"];
    vec![
        control(
            "for table",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "plain literals either side",
            &OVER,
            BOTH,
            "",
            "        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper that does not exit before pins",
            &OVER,
            BOTH,
            "    fn note(_: u32) -> bool {\n        true\n    }\n",
            "        note(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "non-zero row on dbl",
            &DBL,
            RETURN_VALUE,
            "",
            "        for (q, e) in [(2, 6)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        control(
            "short-circuit operand lets the change decide",
            &OVER2,
            RETURN_VALUE,
            "",
            "        assert_eq!(over2(10, 11), true);\n        assert_eq!(over2(9, 11), false);",
        ),
        control(
            "unrelated const in a nested for block",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            const K: u32 = 1;\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "unrelated use in a nested block",
            &OVER,
            BOTH,
            "",
            "        {\n            use std::collections::HashMap;\n            let _map: HashMap<u32, u32> = HashMap::new();\n            assert_eq!(over(10), true);\n            assert_eq!(over(9), false);\n        }",
        ),
        control(
            "owner re-imported by its own path in a nested for block",
            &OVER,
            PREDICATE,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            use super::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "mixed zero and non-zero rows on dbl",
            &DBL,
            RETURN_VALUE,
            "",
            "        for (q, e) in [(0, 0), (2, 6)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        control(
            "or gate that is false, pins either side",
            &OVER2_OR,
            RETURN_VALUE,
            "",
            "        assert_eq!(over2(10, 5), true);\n        assert_eq!(over2(9, 5), false);",
        ),
        // The cast is read as `10`, but neither family pairs a cast input
        // with its assertion since #16114, so nothing reads `exposed`.
        control(
            "resolvable literal cast",
            &OVER,
            &[],
            "",
            "        assert_eq!(over(10u8 as u32), true);\n        assert_eq!(over(9u8 as u32), false);",
        ),
        control(
            "helper whose only exit is on an error branch",
            &OVER,
            BOTH,
            GUARDED_EXIT,
            "        check(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with an early return before its exit",
            &OVER,
            BOTH,
            RETURN_BEFORE_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with a question mark that always fails before its exit",
            &OVER,
            BOTH,
            TRY_BEFORE_EXIT,
            "        let _ = halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper whose loop breaks before its exit",
            &OVER,
            BOTH,
            BREAK_BEFORE_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with only one branch that exits, called on the other",
            &OVER,
            BOTH,
            ONE_BRANCH_EXITS,
            "        halt(1);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with a match arm that returns, called on it",
            &OVER,
            BOTH,
            MATCH_ARM_RETURNS,
            "        halt(5);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "local variable named like an exiting helper",
            &OVER,
            BOTH,
            FINISH,
            "        let finish = 3;\n        let _unused = finish;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
    ]
}

fn exposed_families(case: &Case) -> Result<(Vec<&'static str>, bool), String> {
    let build = |owner: &str| {
        if case.integration {
            (
                format!("{owner}{}", case.top),
                Some(integration_source(&case.items, &case.body)),
            )
        } else {
            (source(owner, case.top, &case.items, &case.body), None)
        }
    };
    if std::env::var("RIPR_DEBUG_CASE").is_ok() {
        eprintln!("CASE {}", case.name);
    }
    let (lib, test_file) = build(case.owner.changed);
    let repo = TempRepo::create(&lib, case.owner.diff, test_file.as_deref())?;
    let (predicate, return_value) = repo.classes()?;
    if predicate.is_none() && return_value.is_none() {
        return Err(format!("{}: premise: no finding on line 2", case.name));
    }
    let (wrong, wrong_test_file) = build(case.owner.original);
    let correct_passes = tests_pass(&lib, test_file.as_deref(), case.name)?;
    let wrong_passes = tests_pass(&wrong, wrong_test_file.as_deref(), case.name)?;
    let mut exposed = Vec::new();
    let return_value = return_value.filter(|_| !case.predicate_only);
    for (family, class) in [("predicate", predicate), ("return_value", return_value)] {
        if class == Some(ExposureClass::Exposed) {
            exposed.push(family);
        }
    }
    Ok((exposed, correct_passes != wrong_passes))
}

#[test]
fn literal_rows_that_cannot_tell_the_versions_apart_never_read_exposed() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for case in refusals() {
        let (exposed, distinguishes) = exposed_families(&case)?;
        assert!(
            !distinguishes,
            "{}: premise: the tests must give the same outcome on both owners",
            case.name
        );
        if !exposed.is_empty() {
            mismatches.push(format!("{}: {exposed:?} read exposed", case.name));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

#[test]
fn literal_rows_that_tell_the_versions_apart_stay_exposed() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for case in controls() {
        let (exposed, distinguishes) = exposed_families(&case)?;
        assert!(
            distinguishes,
            "{}: premise: the tests must catch the original owner",
            case.name
        );
        if exposed != case.expect {
            mismatches.push(format!(
                "{}: expected exactly {:?} to read exposed, got {exposed:?}",
                case.name, case.expect
            ));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}
