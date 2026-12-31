//! A changed comparison stored in a `bool` local that one `if` reads (#22667).
//!
//! In `let d = n >= 5; if d && ok { .. }` the boundary input `n = 5` tells the
//! versions apart only when the other operand lets `d` decide. A test at
//! `f(5, false)` passes on both versions and must not read `exposed`; a test
//! at `f(5, true)` does tell them apart and keeps the credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the finding on line 2 of an owner with `parameters` whose
/// `let d = n > 5;` became `let d = n >= 5;` and whose `if` reads
/// `condition`, under an integration test asserting `call` gives `expected`.
fn class(
    parameters: &str,
    condition: &str,
    call: &str,
    expected: &str,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-bool-local-condition-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"boollocal\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let first = format!("pub fn f({parameters}) -> &'static str {{");
    let third = format!("    if {condition} {{ \"a\" }} else {{ \"b\" }}");
    write(
        "src/lib.rs",
        &format!("{first}\n    let d = n >= 5;\n{third}\n}}\n"),
    )?;
    write(
        "tests/it.rs",
        &format!(
            "use boollocal::f;\n\n#[test]\nfn edge() {{\n    assert_eq!({call}, {expected});\n}}\n"
        ),
    )?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n {first}\n-    let d = n > 5;\n+    let d = n >= 5;\n {third}\n }}\n"
    );
    write("diff.patch", &diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    let classes = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == 2)
        .map(|finding| finding.class.clone())
        .collect::<Vec<_>>();
    match classes.as_slice() {
        [only] => Ok(only.clone()),
        other => Err(format!("one finding on the changed `let`: {other:?}")),
    }
}

const BOOL: &str = "n: i32, ok: bool";
const INT: &str = "n: i32, m: i32";

#[test]
fn a_call_the_other_operand_settles_is_not_credited() -> Result<(), String> {
    for (parameters, condition, call, expected) in [
        (BOOL, "d && ok", "f(5, false)", "\"b\""),
        (BOOL, "ok && d", "f(5, false)", "\"b\""),
        (BOOL, "d || ok", "f(5, true)", "\"a\""),
        (INT, "d && m > 0", "f(5, 0)", "\"b\""),
        (INT, "m > 0 && d", "f(5, 0)", "\"b\""),
        (INT, "d || m > 0", "f(5, 1)", "\"a\""),
        (INT, "!d && m > 0", "f(5, 0)", "\"b\""),
    ] {
        assert_ne!(
            class(parameters, condition, call, expected)?,
            ExposureClass::Exposed,
            "{condition} at {call}"
        );
    }
    Ok(())
}

#[test]
fn a_call_where_the_local_decides_keeps_the_credit() -> Result<(), String> {
    assert_eq!(
        class(INT, "d && m > 0", "f(5, 1)", "\"a\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}
