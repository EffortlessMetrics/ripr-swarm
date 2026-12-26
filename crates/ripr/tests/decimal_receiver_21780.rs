//! #21780: `assert_eq!(Square(3.0).area(), 9.0)` checks the changed method as
//! the same call on a bound object does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `side + side` to `side * side` in `Square::area` reads exposed under
/// a test with this `body`. The fields have names unless `tuple`.
fn exposed(tuple: bool, body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fields = if tuple {
        "(pub f64, pub u32)"
    } else {
        " { pub side: f64, pub count: u32 }"
    };
    let (end, side, count) = if tuple {
        (";", "0", "1")
    } else {
        ("", "side", "count")
    };
    let source = format!(
        "pub struct Square{fields}{end}\nimpl Square {{\n    pub fn area(&self) -> f64 {{\n        self.{side} * self.{side}\n    }}\n    pub fn count(&self) -> u32 {{\n        self.{count}\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n"
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,1 +4,1 @@\n-        self.{side} + self.{side}\n+        self.{side} * self.{side}\n"
    );
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-decimal-receiver-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source),
        ("diff.patch", diff),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err("no finding".to_string());
    }
    Ok(output
        .findings
        .iter()
        .all(|finding| finding.class == ExposureClass::Exposed))
}

#[test]
fn a_decimal_in_the_receiver_leaves_the_call_readable() -> Result<(), String> {
    for (tuple, body) in [
        (
            true,
            "let s = Square(3.0, 1);\n        assert_eq!(s.area(), 9.0);",
        ),
        (true, "assert_eq!(Square(3.0, 1).area(), 9.0);"),
        (true, "assert_eq!(9.0, Square(3.0, 1).area());"),
        (true, "assert_eq!(Square(-1.5, 1).area(), 2.25);"),
        (true, "assert_eq!(Square(0.3e1_f64, 1).area(), 9.0);"),
        (
            false,
            "assert_eq!(Square { side: 3.0, count: 1 }.area(), 9.0);",
        ),
    ] {
        assert!(exposed(tuple, body)?, "{body}");
    }
    Ok(())
}

#[test]
fn another_call_or_an_agreeing_input_earns_nothing() -> Result<(), String> {
    for (tuple, body) in [
        // 2 + 2 and 2 * 2.
        (true, "assert_eq!(Square(2.0, 1).area(), 4.0);"),
        (
            false,
            "assert_eq!(Square { side: 2.0, count: 1 }.area(), 4.0);",
        ),
        (true, "assert_eq!(Square(3.0, 1).count(), 1);"),
        (true, "assert!(Square(3.0, 1).area() > 0.0);"),
        (
            true,
            "assert_eq!(Square(3.0, 1).area(), Square(3.0, 1).area());",
        ),
        (
            true,
            "assert_eq!(Square(Square(3.0, 1).area(), 4).count(), 4);",
        ),
    ] {
        assert!(!exposed(tuple, body)?, "{body}");
    }
    Ok(())
}
