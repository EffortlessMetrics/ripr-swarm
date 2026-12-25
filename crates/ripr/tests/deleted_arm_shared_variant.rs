//! #20413: a removed match arm is not confirmed by an assertion that names
//! the variant it returned when another arm or return site of the owner
//! still yields that variant. The test's input runs the other site, so it
//! passes with or without the removed arm. Found on `hexyl`
//! (`"" => Unit::Byte,` in `extract_num_and_unit_from`).

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-deleted-arm-shared-variant-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"deleted-arm\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write src/lib.rs failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

const UNIT: &str =
    "#[derive(Debug, PartialEq)]\npub enum Unit {\n    Byte,\n    Kilo,\n    Mega,\n}\n";

/// The class of the one `match_arm` finding after `removed` is deleted from
/// just before line `before_line` of `production` (the new side).
fn removed_arm_class(
    production: &str,
    tests: &str,
    before_line: usize,
    removed: &str,
) -> Result<ExposureClass, String> {
    let lines: Vec<&str> = production.lines().collect();
    let total = lines.len();
    let mut patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{total} @@\n",
        total + 1
    );
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == before_line {
            patch.push_str(&format!("-{removed}\n"));
        }
        patch.push_str(&format!(" {text}\n"));
    }
    let lib = format!("{production}\n{tests}");
    let findings = TempRepo::create(&lib, &patch)?.findings()?;
    let mut arms = findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::MatchArm);
    match (arms.next(), arms.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: exactly one match_arm finding, got {other:?} in {findings:?}"
        )),
    }
}

fn tests_asserting(call: &str, expected: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pins_unit() {{\n        assert_eq!({call}, {expected});\n    }}\n}}\n"
    )
}

fn by_int(arms: &str) -> String {
    format!(
        "{UNIT}\npub fn by_int(n: u32) -> Unit {{\n    match n {{\n{arms}        _ => Unit::Mega,\n    }}\n}}"
    )
}

/// Main read this `exposed`: `by_int(2)` runs the `2` arm, which still
/// returns `Unit::Byte` once the `1` arm is gone.
#[test]
fn a_removed_arm_is_not_confirmed_through_another_arms_variant() -> Result<(), String> {
    let production = by_int("        2 => Unit::Byte,\n        3 => Unit::Kilo,\n");
    let class = removed_arm_class(
        &production,
        &tests_asserting("by_int(2)", "Unit::Byte"),
        10,
        "        1 => Unit::Byte,",
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// The hexyl shape: the other source of the variant is a different return
/// site, and the selector is computed inside the owner.
#[test]
fn a_removed_arm_is_not_confirmed_through_another_return_site() -> Result<(), String> {
    let production = format!(
        "{UNIT}\npub fn split(n: &str) -> (usize, Unit) {{\n    match n.find(|c: char| !c.is_ascii_digit()) {{\n        Some(at) => {{\n            let unit = match n[at..].to_lowercase().as_str() {{\n                \"kb\" => Unit::Kilo,\n                _ => Unit::Mega,\n            }};\n            (at, unit)\n        }}\n        None => (n.len(), Unit::Byte),\n    }}\n}}"
    );
    let class = removed_arm_class(
        &production,
        &tests_asserting("split(\"4\")", "(1, Unit::Byte)"),
        12,
        "                \"\" => Unit::Byte,",
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// No other site yields the removed arm's variant, so an assertion naming
/// it keeps the established confirmation.
#[test]
fn a_removed_arm_with_a_variant_of_its_own_keeps_credit() -> Result<(), String> {
    let production = by_int("        3 => Unit::Kilo,\n");
    let class = removed_arm_class(
        &production,
        &tests_asserting("by_int(1)", "Unit::Byte"),
        10,
        "        1 => Unit::Byte,",
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

/// A string arm the owner call's literal selects keeps its credit through
/// the pattern literal, whatever other arm shares its variant.
#[test]
fn a_removed_string_arm_selected_by_the_call_literal_keeps_credit() -> Result<(), String> {
    let production = format!(
        "{UNIT}\npub fn by_name(raw: &str) -> Unit {{\n    match raw {{\n        \"b\" => Unit::Byte,\n        \"kb\" => Unit::Kilo,\n        _ => Unit::Mega,\n    }}\n}}"
    );
    let class = removed_arm_class(
        &production,
        &tests_asserting("by_name(\"byte\")", "Unit::Byte"),
        11,
        "        \"byte\" => Unit::Byte,",
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}
