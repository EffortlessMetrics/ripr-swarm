//! #19785: a literal-spelling owner fold must not credit an exact pin whose
//! expected integer neither version returns.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn findings(lib: &str, old: &str, test: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-literal-clamp-neither-version-{sequence}-{}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"literal_clamp\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write("tests/it.rs", test)?;
    let lines = lib.lines().collect::<Vec<_>>();
    let new = lines
        .get(1)
        .ok_or_else(|| "lib needs a changed line 2".to_string())?;
    let context = |range: std::ops::Range<usize>| {
        range
            .filter_map(|index| lines.get(index))
            .map(|line| format!(" {line}\n"))
            .collect::<String>()
    };
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{}-{old}\n+{new}\n{}",
        context(0..1),
        context(2..lines.len()),
        count = lines.len()
    );
    write("diff.patch", &diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    Ok(output.findings)
}

fn return_value(findings: &[Finding]) -> Result<&Finding, String> {
    findings
        .iter()
        .find(|finding| finding.probe.family.as_str() == "return_value")
        .ok_or_else(|| format!("no return_value finding in {findings:?}"))
}

const DELAY: &str =
    "pub fn delay_ms(attempt: u32) -> u64 {\n    (100 * 2u64.pow(attempt)).min(5_000)\n}\n";
const DELAY_OLD: &str = "    100 * 2u64.pow(attempt)";
const OVERFLOWING_LITERAL: &str = "18_446_744_073_709_556_616u64";
const OVERFLOWING_TEST_PREFIX: &str = "#![allow(overflowing_literals)]\n";

#[test]
fn an_assert_macro_pin_on_a_value_neither_version_returns_is_not_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    assert!(delay_ms(6) == 999);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_crate_qualified_pin_on_a_value_neither_version_returns_is_not_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "#[test]\nfn t() {\n    assert_eq!(literal_clamp::delay_ms(6), 999);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_direct_pin_on_a_value_neither_version_returns_is_not_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(delay_ms(6), 999);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_let_bound_pin_on_a_value_neither_version_returns_is_not_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    let got = delay_ms(6);\n    assert_eq!(got, 999);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_reversed_operand_pin_on_a_value_neither_version_returns_is_not_exposed() -> Result<(), String>
{
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(999, delay_ms(6));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_overflowing_literal_let_pin_stays_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        &format!(
            "{OVERFLOWING_TEST_PREFIX}use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    let got = delay_ms(6);\n    assert_eq!(got, {OVERFLOWING_LITERAL});\n}}\n",
        ),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_pin_on_the_new_version_value_stays_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        &format!(
            "{OVERFLOWING_TEST_PREFIX}use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    assert_eq!(delay_ms(6), 5_000);\n}}\n",
        ),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_pin_on_the_old_version_value_stays_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(delay_ms(6), 6_400);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_named_expected_integer_still_has_a_return_value_finding() -> Result<(), String> {
    // The literal-fold gate reads only literal expected operands (#19785). A
    // module-level name can still read `exposed` even when neither version
    // returns the pinned value; do not assert that credit here.
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\nconst WANT: u64 = 999;\n\n#[test]\nfn t() {\n    assert_eq!(delay_ms(6), WANT);\n}\n",
    )?;
    return_value(&findings)?;
    Ok(())
}

#[test]
fn a_nonliteral_argument_pin_still_has_a_return_value_finding() -> Result<(), String> {
    // Same out-of-scope gap as a named expected: `delay_ms(n)` can false-credit
    // `exposed` when neither version returns 999; only check the finding exists.
    let findings = findings(
        DELAY,
        DELAY_OLD,
        "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {\n    let n = 6;\n    assert_eq!(delay_ms(n), 999);\n}\n",
    )?;
    return_value(&findings)?;
    Ok(())
}

const MIXED_QUAL_LIB: &str = "pub mod other { pub fn delay_ms(_: u32) -> u32 { 3 } }\npub fn delay_ms(x: u32) -> u32 { (x * 2).min(5) }\n";
const MIXED_QUAL_OLD: &str = "pub fn delay_ms(x: u32) -> u32 { x * 2 }";

#[test]
fn a_mixed_qualification_nested_pin_on_the_new_value_stays_exposed() -> Result<(), String> {
    let findings = findings(
        MIXED_QUAL_LIB,
        MIXED_QUAL_OLD,
        "use literal_clamp::other::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(literal_clamp::delay_ms(delay_ms(1)), 5);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_unsuffixed_expected_above_i32_max_matches_suffixed_neither_version_refusal()
-> Result<(), String> {
    for expected in ["3_000_000_000", "3_000_000_000u64"] {
        let findings = findings(
            DELAY,
            DELAY_OLD,
            &format!(
                "use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    assert_eq!(delay_ms(6), {expected});\n}}\n",
            ),
        )?;
        let finding = return_value(&findings)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "expected {expected}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn an_overflowing_literal_with_a_trailing_comment_stays_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        &format!(
            "{OVERFLOWING_TEST_PREFIX}use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    let got = delay_ms(6);\n    assert_eq!(got, {OVERFLOWING_LITERAL} /* wraps to 5_000 */);\n}}\n",
        ),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_spaced_overflowing_literal_pin_stays_exposed() -> Result<(), String> {
    let findings = findings(
        DELAY,
        DELAY_OLD,
        &format!(
            "{OVERFLOWING_TEST_PREFIX}use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    let got = delay_ms(6);\n    assert_eq!(got, ( 18_446_744_073_709_556_616u64 ));\n}}\n",
        ),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_compound_expected_that_may_wrap_stays_exposed() -> Result<(), String> {
    // `overflowing_literals` wraps the second operand to 5_000, so the pin
    // passes on the new version only.
    let findings = findings(
        DELAY,
        DELAY_OLD,
        &format!(
            "{OVERFLOWING_TEST_PREFIX}use literal_clamp::delay_ms;\n\n#[test]\nfn t() {{\n    let got = delay_ms(6);\n    assert_eq!(got, 5_001u64.min(18_446_744_073_709_556_616u64));\n}}\n",
        ),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}
