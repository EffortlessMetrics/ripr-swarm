//! #21719: a glob import cannot replace `format!` or `vec!` in a crate that
//! links `std`, so a nested call beside one refuses no test elsewhere.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NESTED: &str = "use colored::*;\n\npub fn header(n: u32) -> String {\n    format!(\"{}: {}\", format!(\"B {}\", n).bold(), n)\n}\n";

/// The class of a changed text in `label`, whose test uses `format!`, when
/// `other` is another module and `attribute` starts the crate root.
fn class(attribute: &str, other: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-glob-std-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = "#[cfg(test)]\nmod t {\n    use super::*;\n    #[test]\n    fn label_is_exact() {\n        let s = format!(\"{}\", 1);\n        assert_eq!(s, \"1\");\n        assert_eq!(label(1), \"item-1\");\n    }\n}\n";
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ncolored = \"2\"\n\n[workspace]\n".to_string(),
        ),
        (
            "src/lib.rs",
            format!("{attribute}\npub mod other;\npub fn label(n: u32) -> String {{\n    String::from(\"item_\") + &n.to_string()\n}}\n\n{test}"),
        ),
        ("src/other.rs", other.to_string()),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,1 +4,1 @@\n-    String::from(\"item-\") + &n.to_string()\n+    String::from(\"item_\") + &n.to_string()\n".to_string(),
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
        .map(|finding| finding.class.clone())
        .ok_or_else(|| format!("no return value finding for {other}"))
}

#[test]
fn a_nested_format_beside_a_glob_keeps_the_credit_of_other_files() -> Result<(), String> {
    let single = NESTED.replace("format!(\"B {}\", n)", "\"B\"");
    assert_ne!(single, NESTED);
    let print = NESTED
        .replace("    format!(", "    println!(")
        .replace("-> String ", "");
    let vector = NESTED.replace("format!(\"B {}\", n).bold()", "vec![format!(\"B\")].len()");
    for other in [&single, NESTED, &print, &vector] {
        assert_eq!(class("", other)?, ExposureClass::Exposed, "{other}");
    }
    Ok(())
}

#[test]
fn a_macro_that_may_be_another_one_still_refuses() -> Result<(), String> {
    for attribute in ["#![no_std]", "#![cfg_attr(not(test), no_std)]"] {
        assert_ne!(
            class(attribute, NESTED)?,
            ExposureClass::Exposed,
            "{attribute}"
        );
    }
    let import = NESTED.replace("colored::*", "colored::format");
    let own = NESTED.replace(
        "use colored::*;",
        "#[macro_export]\nmacro_rules! format {\n    ($($t:tt)*) => { String::new() };\n}",
    );
    let public = NESTED.replace("use colored", "pub use colored");
    for other in [&import, &own, &public] {
        assert_ne!(class("", other)?, ExposureClass::Exposed, "{other}");
    }
    Ok(())
}
