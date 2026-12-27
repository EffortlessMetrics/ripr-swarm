//! #21721: `assert_eq!(format!("{}", W(1)), "w=1")` checks a changed
//! `Display::fmt` as `W(1).to_string()` does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `"w={}"` to `"W={}"` in `W`'s `fmt` reads exposed under `body`.
fn exposed(body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-format-side-{}-{}",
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
            format!("pub struct W(pub u32);\n\nimpl std::fmt::Display for W {{\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{\n        write!(f, \"W={{}}\", self.0)\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n"),
        ),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,1 +5,1 @@\n-        write!(f, \"w={}\", self.0)\n+        write!(f, \"W={}\", self.0)\n".to_string(),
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
    if output.findings.is_empty() {
        return Err(format!("no finding for {body}"));
    }
    Ok(output
        .findings
        .iter()
        .all(|finding| finding.class == ExposureClass::Exposed))
}

#[test]
fn a_formatted_value_is_an_exact_check() -> Result<(), String> {
    for body in [
        "assert_eq!(W(1).to_string(), \"w=1\");",
        "assert_eq!(format!(\"{}\", W(1)), \"w=1\");",
        "assert_eq!(\"w=1\", format!(\"{}\", W(1)));",
        "assert_eq!(format!(\"<{}>\", W(1)), \"<w=1>\");",
        "assert_eq!(format!(\"{{{}}}\", W(1)), \"{w=1}\");",
        "let w = W(1);\n        assert_eq!(format!(\"{w}\"), \"w=1\");",
        "let text = format!(\"{}\", W(1));\n        assert_eq!(text, \"w=1\");",
        "let text = W(1).to_string();\n        assert_eq!(text, \"w=1\");",
    ] {
        assert!(exposed(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_side_that_may_lose_the_changed_text_earns_nothing() -> Result<(), String> {
    for body in [
        "assert_eq!(format!(\"{}\", W(1)).len(), 3);",
        "assert_eq!(format!(\"{}\", W(1)), W(1).to_string());",
        "assert!(format!(\"{}\", W(1)).contains(\"1\"));",
        "assert_eq!(format!(\"{:.0}\", W(1)), \"\");",
        "assert_eq!(format!(\"{}\", W(1)).to_lowercase(), \"w=1\");",
        "assert_eq!(format!(\"{}\", format!(\"{}\", W(1)).len()), \"3\");",
        "assert_eq!(format!(\"{}\", W(1).to_string().len()), \"3\");",
        "let text = W(1).to_string();\n        let text = text.to_lowercase();\n        assert_eq!(text, \"w=1\");",
        "let mut text = W(1).to_string();\n        text.clear();\n        assert_eq!(text, \"\");",
        "macro_rules! format { ($($t:tt)*) => { String::from(\"w=1\") } }\n        assert_eq!(format!(\"{}\", W(1)), \"w=1\");",
    ] {
        assert!(!exposed(body)?, "{body}");
    }
    Ok(())
}
