//! End-to-end witness that a sibling-variant pin reads the same whatever the
//! error enum is named (#18691).
//!
//! A test that pins a sibling variant (`Err(PayError::Other)`) of the changed
//! construction (`Err(PayError::Code(8))`) shares only the enum qualifier
//! with the changed line. Before the fix the `return_value` row counted that
//! shared qualifier as an observation, so a long enum name read
//! `weakly_exposed` while a short one (`E`, which the token extractor drops)
//! read `reachable_unrevealed`. Neither test goes red on the edit.

use ripr::{CheckInput, CheckOutput, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NAMES: [&str; 3] = ["PayError", "E", "Oops"];
/// 1-based line of the changed `return Err(..Code(..))` in `source`.
const CHANGED_LINE: usize = 9;

fn source(name: &str, code: u32) -> String {
    format!(
        "#[derive(Debug, PartialEq)]\npub enum {name} {{ Other, Declined, Code(u32) }}\n\npub fn pay(amount: u32) -> Result<u32, {name}> {{\n    if amount == 0 {{\n        return Err({name}::Other);\n    }}\n    if amount > 1000 {{\n        return Err({name}::Code({code}));\n    }}\n    Ok(amount)\n}}\n"
    )
}

fn test_source(name: &str, assertion: &str) -> String {
    format!(
        "use error_sibling_pin_type_name::{{{name}, pay}};\n\n#[test]\nfn pay_error_is_pinned() {{\n    {assertion}\n}}\n"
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
            "ripr-error-sibling-pin-type-name-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"error-sibling-pin-type-name\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

/// `(family, class)` per finding on the changed line, after asserting the
/// fixture produced a `return_value` row on the changed `Code(8)` return.
fn changed_line_readings(name: &str, assertion: &str) -> Result<Vec<(String, String)>, String> {
    let repo = TempRepo::create(name, assertion)?;
    let output = repo.check()?;
    let findings: Vec<&Finding> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == CHANGED_LINE)
        .collect();
    let changed = format!("{name}::Code(8)");
    let has_return_value = findings.iter().any(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.expression.contains(&changed)
    });
    if !has_return_value {
        return Err(format!(
            "{name}: expected a return_value finding on `{changed}` at line {CHANGED_LINE}; observed {}",
            describe(&findings)
        ));
    }
    let mut readings: Vec<(String, String)> = findings
        .iter()
        .map(|finding| {
            (
                finding.probe.family.as_str().to_string(),
                finding.class.as_str().to_string(),
            )
        })
        .collect();
    readings.sort();
    Ok(readings)
}

#[test]
fn source_layout_puts_the_changed_return_on_the_changed_line() {
    for name in NAMES {
        let old = source(name, 7);
        let new = source(name, 8);
        assert_eq!(
            old.lines().nth(CHANGED_LINE - 1).map(str::trim),
            Some(format!("return Err({name}::Code(7));").as_str())
        );
        assert_eq!(
            new.lines().nth(CHANGED_LINE - 1).map(str::trim),
            Some(format!("return Err({name}::Code(8));").as_str())
        );
    }
}

/// Both sibling-pin spellings: a `matches!` pattern and an exact
/// `assert_eq!` against the sibling variant.
fn sibling_pins(name: &str) -> [String; 2] {
    [
        format!("assert!(matches!(pay(0), Err({name}::Other)));"),
        format!("assert_eq!(pay(0), Err({name}::Other));"),
    ]
}

#[test]
fn a_sibling_variant_pin_reads_the_same_for_every_type_name() -> Result<(), String> {
    for pin in 0..2 {
        let mut readings = Vec::new();
        for name in NAMES {
            let assertion = sibling_pins(name)[pin].clone();
            let found = changed_line_readings(name, &assertion)?;
            assert!(
                found.iter().all(|(_, class)| class != "exposed"),
                "{name}: `{assertion}` cannot see Code(7) -> Code(8): {found:?}"
            );
            readings.push((name, found));
        }
        assert!(
            readings.windows(2).all(|pair| pair[0].1 == pair[1].1),
            "pin form {pin}: the enum name must not change the reading: {readings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_long_enum_name_no_longer_lets_a_sibling_pin_observe_the_return_value() -> Result<(), String> {
    for assertion in sibling_pins("PayError") {
        let found = changed_line_readings("PayError", &assertion)?;
        let return_value: Vec<&(String, String)> = found
            .iter()
            .filter(|(family, _)| family == "return_value")
            .collect();
        assert!(
            return_value
                .iter()
                .all(|(_, class)| class == "reachable_unrevealed"),
            "`{assertion}` shares only the enum name with the changed return: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn readings_without_a_sibling_pin_also_match_across_type_names() -> Result<(), String> {
    // Controls: an exact pin of the changed variant and a broad is_err()
    // check are not sibling pins; their readings stay name-independent.
    for template in [
        "assert_eq!(pay(2000), Err(NAME::Code(7)));",
        "assert!(pay(2000).is_err());",
    ] {
        let mut readings = Vec::new();
        for name in NAMES {
            let assertion = template.replace("NAME", name);
            readings.push(changed_line_readings(name, &assertion)?);
        }
        assert!(
            readings.windows(2).all(|pair| pair[0] == pair[1]),
            "`{template}`: {readings:?}"
        );
    }
    Ok(())
}

#[test]
fn an_exact_pin_at_the_changed_exit_keeps_its_return_value_credit() -> Result<(), String> {
    // Positive control: an exact pin of the changed `Code(..)` exit names the
    // changed variant, so the qualifier rule must not withhold its credit.
    let mut readings = Vec::new();
    for name in NAMES {
        let assertion = format!("assert_eq!(pay(2000), Err({name}::Code(7)));");
        let found = changed_line_readings(name, &assertion)?;
        assert!(
            found
                .iter()
                .filter(|(family, _)| family == "return_value")
                .all(|(_, class)| class == "exposed" || class == "weakly_exposed"),
            "{name}: `{assertion}` pins the changed exit: {found:?}"
        );
        readings.push(found);
    }
    assert!(
        readings.windows(2).all(|pair| pair[0] == pair[1]),
        "the enum name must not change an exact pin's reading: {readings:?}"
    );
    Ok(())
}
