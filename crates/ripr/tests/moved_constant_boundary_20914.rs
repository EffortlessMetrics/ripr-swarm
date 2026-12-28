//! When a diff moves a constant and changes the comparison with it, and the
//! two comparisons differ somewhere (#20914). Each version is read with its
//! own constant at every related test row: a row that passes on both versions
//! withholds credit; a row between the old and new bound keeps `exposed`.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn class_with(old: u64, new: u64, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-moved-constant-20914-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let hunks = format!(
        "@@ -1,4 +1,4 @@\n-pub const CAP: u64 = {old};\n+pub const CAP: u64 = {new};\n pub fn over(n: u64) -> bool {{\n-    n > CAP\n+    n >= CAP\n }}\n"
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunks}"
    );
    let lib =
        format!("pub const CAP: u64 = {new};\npub fn over(n: u64) -> bool {{\n    n >= CAP\n}}\n");
    let test = format!("use app::*;\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib.as_str()),
        ("tests/over.rs", test.as_str()),
        ("src/limits.rs", "pub const CAP: u64 = 20;\n"),
        ("diff.patch", diff.as_str()),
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
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or("missing changed comparison probe")?;
    Ok(finding.class.clone())
}

fn finding_with_rstest(old: u64, new: u64, test: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-moved-constant-20914-rstest-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let hunks = format!(
        "@@ -1,4 +1,4 @@\n-pub const CAP: u64 = {old};\n+pub const CAP: u64 = {new};\n pub fn over(n: u64) -> bool {{\n-    n > CAP\n+    n >= CAP\n }}\n"
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunks}"
    );
    let lib =
        format!("pub const CAP: u64 = {new};\npub fn over(n: u64) -> bool {{\n    n >= CAP\n}}\n");
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib.as_str()),
        ("tests/over.rs", test),
        ("src/limits.rs", "pub const CAP: u64 = 20;\n"),
        ("diff.patch", diff.as_str()),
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
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or("missing changed comparison probe")?;
    Ok(finding.clone())
}

fn class_with_rstest(old: u64, new: u64, test: &str) -> Result<ExposureClass, String> {
    finding_with_rstest(old, new, test).map(|finding| finding.class)
}

#[test]
fn only_the_new_bound_value_passes_on_both_versions() -> Result<(), String> {
    for body in [
        "assert!(over(12));",
        "assert!(!over(10));\n    assert!(over(12));",
    ] {
        assert_ne!(class_with(10, 12, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn an_unreadable_owner_argument_is_not_a_separating_row() -> Result<(), String> {
    for body in ["assert!(!over(7 + 8));", "assert!(over(1 + 2));"] {
        assert_ne!(class_with(10, 20, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_folded_owner_result_in_the_assertion_does_not_pair() -> Result<(), String> {
    assert_ne!(
        class_with(
            10,
            12,
            "assert_eq!(over(11) as u8 * 0, 0);\n    assert_eq!(over(9), false);",
        )?,
        ExposureClass::Exposed,
    );
    Ok(())
}

#[test]
fn rstest_case_rows_pair_on_a_separating_input() -> Result<(), String> {
    let test = "use app::over;\nuse rstest::rstest;\n\
#[rstest]\n\
#[case(9, false)]\n\
#[case(11, false)]\n\
fn pins(#[case] n: u64, #[case] want: bool) {\n\
    assert_eq!(over(n), want);\n\
}\n";
    assert_eq!(
        finding_with_rstest(10, 12, test)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_input_between_the_old_and_new_bound_keeps_exposed() -> Result<(), String> {
    for (old, new, body) in [
        (10, 12, "assert!(!over(11));"),
        (10, 20, "assert!(!over(11));"),
        (10, 12, "assert!(!over(11));\n    assert!(over(12));"),
    ] {
        assert_eq!(
            class_with(old, new, body)?,
            ExposureClass::Exposed,
            "CAP {old} to {new}: {body}"
        );
    }
    Ok(())
}
