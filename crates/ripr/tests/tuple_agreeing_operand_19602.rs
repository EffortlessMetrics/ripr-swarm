//! #19602: tuple-struct constructor shared with the assertion must not read
//! `exposed` when literal operands agree on both versions (operator syntax,
//! `matches!`, bound results, one-step literal bindings).

use ripr::domain::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, test_crate: Option<&str>, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-tuple-agreeing-19602-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"tuple-agreeing\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        if let Some(tests) = test_crate {
            std::fs::write(root.join("tests/agreeing.rs"), tests)
                .map_err(|error| format!("write integration test failed: {error}"))?;
        }
        std::fs::write(root.join("diff.patch"), diff)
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
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const PLUS_LIB: &str = r#"#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

pub fn plus(a: Money, b: Money) -> Money {
    Money(a.0 * b.0)
}
"#;

const MONEY_LIB: &str = r#"#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

impl std::ops::Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 * other.0)
    }
}
"#;

fn test_crate(tests: &str) -> String {
    format!("use tuple_agreeing::*;\n\n{tests}\n")
}

fn lib_with_unit_tests(lib: &str, test_body: &str) -> String {
    format!("{lib}\n\n#[cfg(test)]\nmod agreeing_tests {{\n    use super::*;\n{test_body}\n}}\n")
}

fn whole_file_diff(old: &str, new: &str) -> Result<String, String> {
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (old.lines().collect(), new.lines().collect());
    if old_lines.len() != new_lines.len() {
        return Err("both versions must have the same line count".to_string());
    }
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{0} +1,{0} @@\n",
        old_lines.len()
    );
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            diff.push_str(&format!(" {old_line}\n"));
        } else {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    Ok(diff)
}

fn apply_mul_to_plus(lib: &str) -> String {
    lib.replace("self.0 * other.0", "self.0 + other.0")
        .replace("a.0 * b.0", "a.0 + b.0")
}

fn class_for_probe(
    lib: &str,
    test_crate: Option<&str>,
    owner_probe: fn(&ripr::domain::Probe) -> bool,
) -> Result<ExposureClass, String> {
    let new = apply_mul_to_plus(lib);
    let findings = TempRepo::create(lib, test_crate, &whole_file_diff(lib, &new)?)?.findings()?;
    let finding = findings
        .iter()
        .find(|finding| owner_probe(&finding.probe))
        .ok_or_else(|| format!("expected a finding on the changed tail, got {findings:?}"))?;
    Ok(finding.class.clone())
}

fn class_on_changed_mul_line(
    lib: &str,
    test_body: &str,
    owner_probe: fn(&ripr::domain::Probe) -> bool,
) -> Result<ExposureClass, String> {
    class_for_probe(lib, Some(&test_crate(test_body)), owner_probe)
}

fn class_on_changed_mul_line_unit_test(
    test_body: &str,
    owner_probe: fn(&ripr::domain::Probe) -> bool,
) -> Result<ExposureClass, String> {
    let lib = lib_with_unit_tests(MONEY_LIB, test_body);
    class_for_probe(&lib, None, owner_probe)
}

fn add_probe(probe: &ripr::domain::Probe) -> bool {
    probe.expression.contains("self.0") && probe.expression.contains("other.0")
}

fn plus_probe(probe: &ripr::domain::Probe) -> bool {
    probe.expression.contains("a.0") && probe.expression.contains("b.0")
}

#[test]
fn operator_whole_value_agreeing_operands_are_not_exposed() -> Result<(), String> {
    let tests = r#"
    #[test]
    fn agreeing() {
        use std::ops::Add;
        assert_eq!(Money(2) + Money(2), Money(4));
    }
"#;
    let class = class_on_changed_mul_line_unit_test(tests, add_probe)?;
    assert_ne!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn operator_projection_agreeing_operands_are_not_exposed() -> Result<(), String> {
    let tests = r#"
    #[test]
    fn agreeing() {
        use std::ops::Add;
        assert_eq!((Money(2) + Money(2)).0, 4);
    }
"#;
    let class = class_on_changed_mul_line_unit_test(tests, add_probe)?;
    assert_ne!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn matches_agreeing_operands_are_not_exposed() -> Result<(), String> {
    let tests = r#"
#[test]
fn agreeing() {
    assert!(matches!(plus(Money(2), Money(2)), Money(4)));
}
"#;
    let class = class_on_changed_mul_line(PLUS_LIB, tests, plus_probe)?;
    assert_ne!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn bound_result_second_assertion_agreeing_operands_are_not_exposed() -> Result<(), String> {
    let tests = r#"
#[test]
fn agreeing() {
    let r = plus(Money(2), Money(2));
    assert_eq!(r, Money(4));
    assert_eq!(r.0, 4);
}
"#;
    let class = class_on_changed_mul_line(PLUS_LIB, tests, plus_probe)?;
    assert_ne!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn one_step_literal_bindings_agreeing_operands_are_not_exposed() -> Result<(), String> {
    let tests = r#"
#[test]
fn agreeing() {
    let a = Money(2);
    assert_eq!(plus(a, a), Money(4));
}
"#;
    let class = class_on_changed_mul_line(PLUS_LIB, tests, plus_probe)?;
    assert_ne!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn separating_free_function_with_unrelated_operator_stays_exposed() -> Result<(), String> {
    let lib = r#"#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

impl std::ops::Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 * other.0)
    }
}

pub fn add(a: Money, b: Money) -> Money {
    Money(a.0 * b.0)
}
"#;
    let tests = r#"
#[test]
fn separating() {
    use std::ops::Add;
    assert_eq!(add(Money(2), Money(3)), Money(2) + Money(2));
}
"#;
    let class = class_on_changed_mul_line(lib, tests, plus_probe)?;
    assert_eq!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn separating_mut_binding_stays_exposed() -> Result<(), String> {
    let tests = r#"
#[test]
fn separating() {
    let mut a = Money(2);
    assert_eq!(plus(a, a), Money(4));
}
"#;
    let class = class_on_changed_mul_line(PLUS_LIB, tests, plus_probe)?;
    assert_eq!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn separating_field_assignment_stays_exposed() -> Result<(), String> {
    let tests = r#"
#[test]
fn separating() {
    let a = Money(2);
    a.0 = 3;
    assert_eq!(plus(a, a), Money(6));
}
"#;
    let class = class_on_changed_mul_line(PLUS_LIB, tests, plus_probe)?;
    assert_eq!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn separating_guard_and_tail_change_stays_exposed() -> Result<(), String> {
    const OLD_LIB: &str = r#"#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

pub fn plus(a: Money, b: Money) -> Money {
    if a.0 > 0 {
        Money(a.0 * b.0)
    } else {
        Money(99)
    }
}
"#;
    let new = OLD_LIB
        .replace("if a.0 > 0", "if a.0 > 10")
        .replace("a.0 * b.0", "a.0 + b.0");
    let tests = r#"
#[test]
fn separating() {
    assert_eq!(plus(Money(2), Money(2)), Money(4));
}
"#;
    let findings = TempRepo::create(
        OLD_LIB,
        Some(&test_crate(tests)),
        &whole_file_diff(OLD_LIB, &new)?,
    )?
    .findings()?;
    let class = findings
        .iter()
        .find(|finding| plus_probe(&finding.probe))
        .map(|finding| finding.class.clone())
        .ok_or_else(|| format!("expected a finding on the changed tail, got {findings:?}"))?;
    assert_eq!(class, ExposureClass::Exposed, "{class:?}");
    Ok(())
}

#[test]
fn separating_operator_input_stays_exposed() -> Result<(), String> {
    let tests = r#"
    #[test]
    fn separating() {
        use std::ops::Add;
        assert_eq!(Money(2) + Money(3), Money(5));
    }
"#;
    let class = class_on_changed_mul_line_unit_test(tests, add_probe)?;
    // History-sync join (#17712): the import reads a changed operator owner
    // through its own stricter rule (RIPR-SPEC-0240). Main reads `Exposed`.
    assert_eq!(class, ExposureClass::StaticUnknown, "{class:?}");
    Ok(())
}

/// #19599: an owner written on one line keeps its signature and braces around
/// the changed tail, so it reads as its multi-line spelling does.
#[test]
fn an_owner_written_on_one_line_reads_its_operands() -> Result<(), String> {
    let old = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\npub fn plus(a: Money, b: Money) -> Money { Money(a.0 * b.0) }\n";
    let new = apply_mul_to_plus(old);
    for (assertion, exposed) in [
        ("assert_eq!(plus(Money(2), Money(2)), Money(4));", false),
        ("assert_eq!(plus(Money(2), Money(2)).0, 4);", false),
        // Neither version returns 99.
        ("assert_eq!(plus(Money(2), Money(3)), Money(99));", false),
        ("assert_eq!(plus(Money(2), Money(3)), Money(5));", true),
        ("assert_eq!(plus(Money(2), Money(3)), Money(6));", true),
    ] {
        let tests = test_crate(&format!("#[test]\nfn pinned() {{\n    {assertion}\n}}"));
        let findings =
            TempRepo::create(&new, Some(&tests), &whole_file_diff(old, &new)?)?.findings()?;
        let finding = findings
            .iter()
            .find(|finding| plus_probe(&finding.probe))
            .ok_or_else(|| format!("expected a finding on the changed tail, got {findings:?}"))?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{assertion}: {:?}",
            finding.class
        );
    }
    Ok(())
}
