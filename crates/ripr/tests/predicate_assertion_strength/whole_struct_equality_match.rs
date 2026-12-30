//! A whole-struct `assert_eq!` observes a changed condition as an exact value
//! does, however many assertions the test holds (#21376, RIPR-SPEC-0231). The
//! changed boundary is `n >= 50`, now `n > 50`: only the input 50 separates
//! the two versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const POINT: &str =
    "#[derive(Debug, PartialEq)]\npub struct Point {\n    pub a: i32,\n    pub n: i32,\n}\n";

/// The owner returns the struct.
const RETURNS_STRUCT: &str = "pub fn step(n: i32) -> Point {
    if CONDITION {
        Point { a: 1, n }
    } else {
        Point { a: 2, n }
    }
}
pub fn other(n: i32) -> Point {
    Point { a: 7, n }
}
";

/// The owner takes the struct and returns a number.
const TAKES_STRUCT: &str = "pub fn step(point: &Point) -> i32 {
    if CONDITION {
        1
    } else {
        3
    }
}
";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate of `owner`, whose condition compares
/// `value` with 50, when its one test holds `statements`.
fn class_with(owner: &str, value: &str, statements: &[&str]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-whole-struct-equality-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // `create_dir` refuses a path that already exists, a symlink included,
    // so the fixture never writes through a directory it did not create.
    std::fs::create_dir(&root)
        .map_err(|error| format!("create fixture root {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let lib = format!(
        "{POINT}{}",
        owner.replace("CONDITION", &format!("{value} > 50"))
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-    if {value} >= 50 {{\n+    if {value} > 50 {{\n"
    );
    let test = format!(
        "use demo::*;\n#[test]\nfn step_boundary() {{\n    {}\n}}\n",
        statements.join("\n    ")
    );
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", lib.as_str()),
        ("tests/pin.rs", test.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create directory {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, text)
            .map_err(|error| format!("write file {}: {error}", path.display()))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or("missing changed predicate probe")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "step_boundary"),
        "the boundary test must be the related test: {finding:?}"
    );
    Ok(finding.class)
}

#[test]
fn a_second_assertion_keeps_the_credit_of_a_whole_struct_boundary_test() -> Result<(), String> {
    // Control: alone, the boundary assertion was already credited.
    for statements in [
        &["assert_eq!(step(50), Point { a: 2, n: 50 });"][..],
        &[
            "assert_eq!(step(50), Point { a: 2, n: 50 });",
            "assert_eq!(step(51), Point { a: 1, n: 51 });",
        ],
        &[
            "let got = step(50);",
            "assert_eq!(got, Point { a: 2, n: 50 });",
            "assert_eq!(step(51), Point { a: 1, n: 51 });",
        ],
    ] {
        assert_eq!(
            class_with(RETURNS_STRUCT, "n", statements)?,
            ExposureClass::Exposed,
            "{statements:?}"
        );
    }
    assert_eq!(
        class_with(
            TAKES_STRUCT,
            "point.n",
            &[
                "assert_eq!(step(&Point { a: 0, n: 50 }), 3);",
                "assert_eq!(step(&Point { a: 0, n: 51 }), 1);",
            ],
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn whole_struct_assertions_that_pass_on_both_versions_are_not_credited() -> Result<(), String> {
    for statements in [
        // Neither input separates the versions.
        [
            "assert_eq!(step(49), Point { a: 2, n: 49 });",
            "assert_eq!(step(52), Point { a: 1, n: 52 });",
            "",
        ],
        // The boundary call's result is dropped and another function is
        // compared.
        [
            "let _ = step(50);",
            "assert_eq!(other(50), Point { a: 7, n: 50 });",
            "assert_eq!(other(51), Point { a: 7, n: 51 });",
        ],
        // An inequality that holds on both versions.
        [
            "assert_ne!(step(50), Point { a: 9, n: 50 });",
            "assert_ne!(step(51), Point { a: 9, n: 51 });",
            "",
        ],
    ] {
        assert_ne!(
            class_with(RETURNS_STRUCT, "n", &statements)?,
            ExposureClass::Exposed,
            "{statements:?}"
        );
    }
    // The boundary value sits in a field that the condition does not read.
    assert_ne!(
        class_with(
            TAKES_STRUCT,
            "point.n",
            &[
                "assert_eq!(step(&Point { a: 50, n: 49 }), 3);",
                "assert_eq!(step(&Point { a: 50, n: 52 }), 1);",
            ],
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
