//! `assert!(price(50) == 3)` fails exactly when `assert_eq!(price(50), 3)`
//! does, so a changed condition is judged alike under both (#21408,
//! RIPR-SPEC-0197 "Lone-equality pins"). The changed boundary is `n >= 50`,
//! now `n > 50`: only the input 50 separates the two versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate of `price` when its one test holds
/// `body`, after the items `before`.
fn class_with(before: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-lone-equality-twin-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // `create_dir` refuses a path that already exists, a symlink included,
    // so the fixture never writes through a directory it did not create.
    std::fs::create_dir(&root)
        .map_err(|error| format!("create fixture root {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let test =
        format!("use demo::price;\n{before}\n#[test]\nfn price_boundary() {{\n    {body}\n}}\n");
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        (
            "src/lib.rs",
            "pub fn price(n: i32) -> i32 {\n    if n > 50 {\n        2\n    } else {\n        3\n    }\n}\n",
        ),
        ("tests/pin.rs", test.as_str()),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if n >= 50 {\n+    if n > 50 {\n",
        ),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, text)
            .map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check fixture: {error}"))?;
    let mut classes = output
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::Predicate)
        .map(|finding| finding.class.clone());
    match (classes.next(), classes.next()) {
        (Some(class), None) => Ok(class),
        other => Err(format!("one predicate finding: {other:?}")),
    }
}

#[test]
fn a_lone_equality_is_credited_like_its_assert_eq_twin() -> Result<(), String> {
    for (asserted, twin) in [
        ("assert!(price(50) == 3);", "assert_eq!(price(50), 3);"),
        ("assert!(3 == price(50));", "assert_eq!(3, price(50));"),
        (
            "assert!(price(50) == 3, \"at the limit\");",
            "assert_eq!(price(50), 3, \"at the limit\");",
        ),
        (
            "let got = price(50);\n    assert!(got == 3);",
            "let got = price(50);\n    assert_eq!(got, 3);",
        ),
        (
            "for (n, want) in [(49, 3), (50, 3), (51, 2)] {\n        assert!(price(n) == want);\n    }",
            "for (n, want) in [(49, 3), (50, 3), (51, 2)] {\n        assert_eq!(price(n), want);\n    }",
        ),
    ] {
        assert_eq!(class_with("", twin)?, ExposureClass::Exposed, "{twin}");
        assert_eq!(
            class_with("", asserted)?,
            ExposureClass::Exposed,
            "{asserted}"
        );
    }
    Ok(())
}

/// `if got != 3 { return Err(..) }` in a test that returns a `Result`.
#[test]
fn a_terminal_error_guard_is_credited_like_its_twin() -> Result<(), String> {
    let guarded = |before: &str| {
        format!(
            "}}\n{before}\n#[test]\nfn price_guarded() -> Result<(), String> {{\n    let got = price(50);\n    if got != 3 {{\n        return Err(format!(\"got {{got}}\"));\n    }}\n    Ok(())\n}}\nfn end() {{"
        )
    };
    assert_eq!(class_with("", &guarded(""))?, ExposureClass::Exposed);
    // `Err` of the file is another function, so the guard may pass.
    let shadow = "fn Err(_: String) -> Result<(), String> {\n    Ok(())\n}";
    assert_ne!(class_with("", &guarded(shadow))?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_comparison_that_passes_on_both_versions_is_not_credited() -> Result<(), String> {
    for (before, body) in [
        // The input does not separate the versions.
        ("", "assert!(price(49) == 3);"),
        ("", "assert!(price(49) == 3);\n    assert!(price(51) == 2);"),
        // The boundary call is compared with itself, or its value dropped.
        ("", "assert!(price(50) == price(50));"),
        ("", "assert!(price(50) * 0 == 0);"),
        ("", "assert!(price(50) == 3 || price(49) == 3);"),
        // Another call holds the boundary value.
        ("", "let _ = price(50);\n    assert!(price(49) == 3);"),
        // A comparison that leaves nothing to fail.
        ("", "let _ = price(50) == 3;"),
        // The macro of that name checks nothing.
        (
            "macro_rules! assert {\n    ($($any:tt)*) => {};\n}",
            "assert!(price(50) == 3);",
        ),
    ] {
        assert_ne!(
            class_with(before, body)?,
            ExposureClass::Exposed,
            "{before} {body}"
        );
    }
    Ok(())
}
