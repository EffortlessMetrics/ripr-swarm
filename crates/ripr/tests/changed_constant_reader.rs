//! #22635: a changed constant names the test that reaches the function that
//! reads it. The class stays `static_unknown` and nothing is credited.
use ripr::domain::StaticLimitKind;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const LIBRARY: &str = "const MAX: usize = 9;

fn check(path: &str) -> Result<(), String> {
    if path.len() > MAX {
        return Err(\"too long\".into());
    }
    Ok(())
}

pub fn open(path: &str) -> Result<usize, String> {
    check(path)?;
    Ok(path.len())
}

pub fn close() -> usize {
    0
}
";

/// The finding on the changed constant `MAX` of `library`.
fn check(name: &str, library: &str, test: &str) -> Result<Finding, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("changed_constant_reader")
        .join(name);
    let at = library
        .lines()
        .position(|line| line.starts_with("const MAX"))
        .ok_or("no changed line")?
        + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-const MAX: usize = 8;\n+const MAX: usize = 9;\n"
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", library),
        ("tests/paths.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{name}: no finding on the changed constant"))?;
    assert_eq!(finding.class.as_str(), "static_unknown", "{name}");
    Ok(finding)
}

const THROUGH_THE_CALLER: &str =
    "#[test]\nfn long_path() {\n    assert!(subject::open(\"aaaaaaaaaa\").is_err());\n}\n";

#[test]
fn a_test_that_reaches_the_reader_through_a_caller_is_named() -> Result<(), String> {
    let finding = check("caller", LIBRARY, THROUGH_THE_CALLER)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustIntegrationPublicApiPathUnresolved)
    );
    let step = finding.recommended_next_step.unwrap_or_default();
    assert!(
        step.starts_with(
            "No test is seen calling `check` directly, but `tests/paths.rs` uses `open`"
        ),
        "{step}"
    );
    assert!(
        step.ends_with("`check` (line 3) reads the changed `MAX`."),
        "{step}"
    );
    assert!(step.contains("Read `long_path` (line 2)"), "{step}");
    Ok(())
}

#[test]
fn a_constant_that_no_reached_function_reads_names_no_test() -> Result<(), String> {
    for (name, library, test) in [
        (
            "test_elsewhere",
            LIBRARY.to_string(),
            "#[test]\nfn closes() {\n    assert_eq!(subject::close(), 0);\n}\n",
        ),
        (
            "unread",
            LIBRARY.replace("> MAX", "> 9"),
            THROUGH_THE_CALLER,
        ),
        // The walk goes by name and would follow the callers of either `check`.
        (
            "two_readers_of_the_name",
            format!("{LIBRARY}\npub mod other {{\n    pub fn check() {{}}\n}}\n"),
            THROUGH_THE_CALLER,
        ),
        // Two constants of one name: which one `check` reads is not known.
        (
            "two_of_the_name",
            format!("{LIBRARY}\npub mod other {{\n    pub const MAX: usize = 3;\n}}\n"),
            THROUGH_THE_CALLER,
        ),
    ] {
        let finding = check(name, &library, test)?;
        assert_eq!(finding.static_limit_kind, None, "{name}");
        let step = finding.recommended_next_step.unwrap_or_default();
        assert!(!step.contains("reads the changed"), "{name}: {step}");
    }
    Ok(())
}
