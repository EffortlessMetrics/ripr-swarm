//! #21724: `assert_eq!(label(1), format!("item-{}", 1))` checks the changed
//! function as the same text in a local or as a literal does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `"item-"` to `"item_"` in `label` under the test `body`.
fn exposed(body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-built-text-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n".to_string(),
        ),
        (
            "src/lib.rs",
            format!("pub const ONE: u32 = 1;\npub fn label(n: u32) -> String {{\n    String::from(\"item_\") + &n.to_string()\n}}\n\n#[cfg(test)]\nmod t {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n"),
        ),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,1 +3,1 @@\n-    String::from(\"item-\") + &n.to_string()\n+    String::from(\"item_\") + &n.to_string()\n".to_string(),
        ),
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
    output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .map(|finding| finding.class == ExposureClass::Exposed)
        .ok_or_else(|| format!("no return value finding for {body}"))
}

#[test]
fn a_text_built_in_the_assertion_is_an_exact_check() -> Result<(), String> {
    for body in [
        "assert_eq!(label(1), format!(\"item-{}\", 1));",
        "assert_eq!(format!(\"item-{}\", 1), label(1));",
        "assert_eq!(label(1), format!(\"item-1\"));",
        "assert_eq!(label(1), format!(\"item-{}\", 1), \"label {}\", 1);",
        "let k = 1;\n        assert_eq!(label(k), format!(\"item-{k}\"));",
        "let k = 1;\n        assert_eq!(label(k), format!(\"item-{}\", k));",
        "assert_eq!(label(1), format!(\"item-{ONE}\"));",
    ] {
        assert!(exposed(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_text_that_may_repeat_the_result_earns_nothing() -> Result<(), String> {
    for body in [
        "assert_eq!(label(1), format!(\"{}\", label(1)));",
        "let got = label(1);\n        assert_eq!(label(1), format!(\"{got}\"));",
        "let got = label(1);\n        assert_eq!(label(1), format!(\"{}\", got));",
        "let got = label(1);\n        assert_eq!(got, format!(\"{got}\"));",
        "assert_ne!(label(1), format!(\"item-{}\", 2));",
        "for k in 0..0 { assert_eq!(label(k), format!(\"item-{k}\")); }",
    ] {
        assert!(!exposed(body)?, "{body}");
    }
    Ok(())
}
