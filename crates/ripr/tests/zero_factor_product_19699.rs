//! An exact pin whose every owner call passes a literal zero for one factor
//! of a changed two-factor product does not show how the factors combine
//! (#19699, RIPR-SPEC-0197). `cargo test` passes on `qty / unit` under such a
//! test, so the changed product is not read as `exposed`; a call with both
//! factors nonzero keeps the credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"shop\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    qty * unit\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn order_cost(unit: u64, qty: u64) -> u64 {\n-    unit * qty\n+    qty * unit\n }\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed product when the related test's body is `body`.
fn class_with(body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-zero-factor-product-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("#[test]\nfn order_cost_is_pinned() {{\n    {body}\n}}\n");
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("tests/cost.rs", test.as_str()),
        ("diff.patch", DIFF),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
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
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or("missing changed return-value probe")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "order_cost_is_pinned"),
        "the pinning test must be the related test: {finding:?}"
    );
    Ok(finding.class)
}

#[test]
fn a_pin_at_a_zero_factor_does_not_expose_the_product() -> Result<(), String> {
    for body in [
        "assert_eq!(shop::order_cost(7, 0), 0);",
        "let unit = 7; assert_eq!(shop::order_cost(unit, 0), 0);",
        "for unit in [1, 2, 3] { assert_eq!(shop::order_cost(unit, 0), 0); }",
        "assert_eq!(shop::order_cost(7, 0), 0); assert_eq!(shop::order_cost(0, 9), 0);",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::WeaklyExposed,
            "every call passes a zero factor: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_pin_with_both_factors_nonzero_keeps_its_credit() -> Result<(), String> {
    for body in [
        "assert_eq!(shop::order_cost(7, 3), 21);",
        "assert_eq!(shop::order_cost(7, 0), 0); assert_eq!(shop::order_cost(7, 3), 21);",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::Exposed,
            "a call with both factors nonzero: {body}"
        );
    }
    Ok(())
}
