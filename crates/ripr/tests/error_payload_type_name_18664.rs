//! End-to-end witness that an `Err(..)` payload edit is judged the same way
//! whatever the error type is named (#18664).
//!
//! Before the fix, a call inside `Err(..)` got its own error-path probe shape
//! only when its text contained `Error::`. A multi-line
//! `return Err(\n    PayError::Code(8),\n);` payload edit was judged on the
//! payload call and read `exposed` under an exact pin, while the identical
//! source with the enum named `E`, `Oops` or `Failure` was judged on the raw
//! line text (`E::Code(8),`) and read `weakly_exposed`, with an extra
//! `return_value` row. The exact pin goes red on the edit in both spellings.

use ripr::{
    CheckInput, CheckOutput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily,
    check_workspace,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Error type names that must classify alike. `PayError` is the spelling
/// that already matched the old `Error::` text heuristic.
const NAMES: [&str; 4] = ["PayError", "E", "Oops", "Failure"];
/// 1-based line of the changed `Code(..)` payload in `source`.
const CHANGED_LINE: usize = 10;

fn source(name: &str, code: u32) -> String {
    format!(
        "#[derive(Debug, PartialEq)]\npub enum {name} {{ Other, Declined, Code(u32) }}\n\npub fn pay(amount: u32) -> Result<u32, {name}> {{\n    if amount == 0 {{\n        return Err({name}::Other);\n    }}\n    if amount > 1000 {{\n        return Err(\n            {name}::Code({code}),\n        );\n    }}\n    Ok(amount)\n}}\n"
    )
}

fn test_source(name: &str, assertion: &str) -> String {
    format!(
        "use error_payload_type_name::{{{name}, pay}};\n\n#[test]\nfn pay_error_is_pinned() {{\n    {assertion}\n}}\n"
    )
}

fn whole_file_diff(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut body = String::new();
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            body.push_str(&format!(" {new_line}\n"));
        } else {
            body.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{old_count} +1,{new_count} @@\n{body}",
        old_count = old_lines.len(),
        new_count = new_lines.len()
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(name: &str, assertion: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-error-payload-type-name-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"error-payload-type-name\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let old = source(name, 7);
        let new = source(name, 8);
        std::fs::write(root.join("src/lib.rs"), &new)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("tests/pin.rs"), test_source(name, assertion))
            .map_err(|error| format!("write test failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), whole_file_diff(&old, &new))
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn on_changed_line(output: &CheckOutput) -> Vec<&Finding> {
    output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == CHANGED_LINE)
        .collect()
}

fn describe(findings: &[&Finding]) -> String {
    findings
        .iter()
        .map(|finding| {
            format!(
                "{}:{}:{}",
                finding.probe.family.as_str(),
                finding.class.as_str(),
                finding.probe.expression
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The changed line's findings, after asserting the fixture produced exactly
/// one error-path probe on the parsed payload call `{name}::Code(8)`.
fn payload_findings(name: &str, assertion: &str) -> Result<Vec<(String, String)>, String> {
    let repo = TempRepo::create(name, assertion)?;
    let output = repo.check()?;
    let findings = on_changed_line(&output);
    let expected_payload = format!("{name}::Code(8)");
    let error_paths: Vec<&&Finding> = findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::ErrorPath)
        .collect();
    let [error_path] = error_paths.as_slice() else {
        return Err(format!(
            "{name}: expected one error_path finding on line {CHANGED_LINE}; observed {}",
            describe(&findings)
        ));
    };
    if error_path.probe.expression.trim() != expected_payload {
        return Err(format!(
            "{name}: the error_path probe must sit on the parsed payload `{expected_payload}`, not `{}`",
            error_path.probe.expression
        ));
    }
    Ok(findings
        .iter()
        .map(|finding| {
            (
                finding.probe.family.as_str().to_string(),
                finding.class.as_str().to_string(),
            )
        })
        .collect())
}

#[test]
fn source_layout_puts_the_payload_on_the_changed_line() {
    for name in NAMES {
        let old = source(name, 7);
        let new = source(name, 8);
        let old_line = old.lines().nth(CHANGED_LINE - 1);
        let new_line = new.lines().nth(CHANGED_LINE - 1);
        assert_eq!(
            old_line.map(str::trim),
            Some(format!("{name}::Code(7),").as_str())
        );
        assert_eq!(
            new_line.map(str::trim),
            Some(format!("{name}::Code(8),").as_str())
        );
        let diff = whole_file_diff(&old, &new);
        assert_eq!(
            diff.lines()
                .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
                .count(),
            1
        );
    }
}

#[test]
fn exact_pin_exposes_a_multi_line_err_payload_edit_for_every_type_name() -> Result<(), String> {
    for name in NAMES {
        let assertion = format!("assert_eq!(pay(2000), Err({name}::Code(7)));");
        let findings = payload_findings(name, &assertion)?;
        assert_eq!(
            findings,
            vec![("error_path".to_string(), "exposed".to_string())],
            "{name}: the exact pin goes red on Code(7) -> Code(8)"
        );
    }
    Ok(())
}

#[test]
fn a_broad_is_err_check_stays_below_exposed_for_every_type_name() -> Result<(), String> {
    let mut readings = Vec::new();
    for name in NAMES {
        let findings = payload_findings(name, "assert!(pay(2000).is_err());")?;
        assert!(
            findings.iter().all(|(_, class)| class != "exposed"),
            "{name}: is_err() cannot see the payload change: {findings:?}"
        );
        readings.push(findings);
    }
    assert!(
        readings.windows(2).all(|pair| pair[0] == pair[1]),
        "the type name must not change the reading: {readings:?}"
    );
    Ok(())
}

#[test]
fn a_sibling_variant_pin_stays_below_exposed_for_every_type_name() -> Result<(), String> {
    // Every spelling now reads the payload call, so this row also needs the
    // #18602 sibling gate for multi-line payloads (#18662).
    for name in NAMES {
        let assertion = format!("assert!(matches!(pay(0), Err({name}::Other)));");
        let findings = payload_findings(name, &assertion)?;
        assert!(
            findings.iter().all(|(_, class)| class != "exposed"),
            "{name}: a pin on Other cannot see Code(7) -> Code(8): {findings:?}"
        );
    }
    Ok(())
}
