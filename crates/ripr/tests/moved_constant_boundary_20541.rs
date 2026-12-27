//! A diff that moves a constant and changes the comparison with it (#20541):
//! `n > CAP` to `n >= CAP` while `CAP` goes from 10 to 20. The old
//! comparison is read with the old value, so a test that passes on both
//! versions earns no `exposed`, and one that separates them keeps it.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed comparison when `CAP` goes from `old` to `new`
/// and the one test's body is `body`.
fn class_with(old: u64, new: u64, body: &str) -> Result<ExposureClass, String> {
    let constant = if old == new {
        format!(" pub const CAP: u64 = {new};\n")
    } else {
        format!("-pub const CAP: u64 = {old};\n+pub const CAP: u64 = {new};\n")
    };
    let diff = format!(
        "@@ -1,4 +1,4 @@\n{constant} pub fn over(n: u64) -> bool {{\n-    n > CAP\n+    n >= CAP\n }}\n"
    );
    let lib =
        format!("pub const CAP: u64 = {new};\npub fn over(n: u64) -> bool {{\n    n >= CAP\n}}\n");
    let test = format!("use app::*;\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    class_of(&diff, &lib, &test)
}

/// The class of the changed comparison in `lib` after the hunks `hunks`,
/// under the test file `test`.
fn class_of(hunks: &str, lib: &str, test: &str) -> Result<ExposureClass, String> {
    finding_of(hunks, lib, test).map(|finding| finding.class)
}

/// The finding of the changed comparison, as [`class_of`] reads it.
fn finding_of(hunks: &str, lib: &str, test: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-moved-constant-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunks}"
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib),
        ("tests/over.rs", test),
        // A module of its own whose `CAP` the diff does not move.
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
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "pins"),
        "the test must be related: {finding:?}"
    );
    Ok(finding.clone())
}

#[test]
fn a_boundary_input_that_passes_on_both_versions_is_not_exposed() -> Result<(), String> {
    for (old, new, body) in [
        (10, 20, "assert!(over(20));"),
        (10, 20, "assert!(!over(10));\n    assert!(over(20));"),
        (10, 20, "assert!(!over(10)); assert!(over(20));"),
    ] {
        assert_ne!(
            class_with(old, new, body)?,
            ExposureClass::Exposed,
            "CAP {old} to {new}: {body}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_separates_the_versions_keeps_its_credit() -> Result<(), String> {
    for (old, new, body) in [
        // Only the operator changes.
        (11, 11, "assert!(over(11));"),
        // 15 is over 10 and under 20.
        (10, 20, "assert!(!over(15));\n    assert!(over(20));"),
        // The limit goes down past the tested value.
        (20, 10, "assert!(over(10));"),
        // One call is not read.
        (10, 20, "assert!(!over(7 + 8));\n    assert!(over(20));"),
        // The owner is also run without a call that shows its input.
        (
            10,
            20,
            "assert!(!vec![15].into_iter().any(over));\n    assert!(over(20));",
        ),
        (
            10,
            20,
            "let f = over;\n    assert!(!f(15));\n    assert!(over(20));",
        ),
        // The test feeds the moved value itself, which the old code refuses.
        (10, 20, "assert!(over(CAP));"),
        // `n > 10` and `n >= 11` agree for every integer: an equivalent
        // rewrite keeps its reading (#17309), as the literal form does.
        (10, 11, "assert!(over(11));"),
        (10, 11, "assert!(!over(10));\n    assert!(over(11));"),
    ] {
        assert_eq!(
            class_with(old, new, body)?,
            ExposureClass::Exposed,
            "CAP {old} to {new}: {body}"
        );
    }
    Ok(())
}

/// 15 is over 10 and under 20. As `15 + 0` its row is not read, so the rows
/// that are read do not settle the comparison.
#[test]
fn a_case_row_that_is_not_read_leaves_the_reading_alone() -> Result<(), String> {
    let hunks = "@@ -1,4 +1,4 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n pub fn over(n: u64) -> bool {\n-    n > CAP\n+    n >= CAP\n }\n";
    let lib = "pub const CAP: u64 = 20;\npub fn over(n: u64) -> bool {\n    n >= CAP\n}\n";
    for (row, expected) in [
        ("15, false", ExposureClass::Exposed),
        ("15 + 0, false", ExposureClass::StaticUnknown),
        ("10, false", ExposureClass::InfectionUnknown),
    ] {
        let test = format!(
            "use app::over;\nuse rstest::rstest;\n#[rstest]\n#[case(20, true)]\n#[case({row})]\nfn pins(#[case] n: u64, #[case] want: bool) {{\n    assert_eq!(over(n), want);\n}}\n"
        );
        assert_eq!(class_of(hunks, lib, &test)?, expected, "{row}");
    }
    Ok(())
}

/// The call facts of one line share its text: the unread `7 + 8` counts too.
#[test]
fn an_unread_call_beside_a_read_one_leaves_the_reading_alone() -> Result<(), String> {
    let hunks = "@@ -1,4 +1,4 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n pub fn over(n: u64) -> bool {\n-    n > CAP\n+    n >= CAP\n }\n";
    let lib = "pub const CAP: u64 = 20;\npub fn over(n: u64) -> bool {\n    n >= CAP\n}\n";
    for (first, moved) in [("7 + 8", false), ("10", true)] {
        let test = format!(
            "use app::over;\n#[test]\nfn pins() {{\n    assert!(!over({first})); assert!(over(20));\n}}\n"
        );
        let finding = finding_of(hunks, lib, &test)?;
        let summary = &finding.ripr.infect.summary;
        assert_eq!(
            summary.contains("also moves the constant"),
            moved,
            "{first}: {summary}"
        );
    }
    Ok(())
}

/// A loop repeats the one case that is read, so the number of rows does not
/// show that the other case is not.
#[test]
fn a_case_row_that_is_not_read_beside_a_loop_leaves_the_reading_alone() -> Result<(), String> {
    let hunks = "@@ -1,4 +1,4 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n pub fn over(n: u64, _pad: u64) -> bool {\n-    n > CAP\n+    n >= CAP\n }\n";
    let lib =
        "pub const CAP: u64 = 20;\npub fn over(n: u64, _pad: u64) -> bool {\n    n >= CAP\n}\n";
    for (row, moved) in [("15 + 0, false", false), ("10, false", true)] {
        let test = format!(
            "use app::over;\nuse rstest::rstest;\n#[test]\nfn plain() {{\n    assert!(over(20, 0));\n}}\n#[rstest]\n#[case(20, true)]\n#[case({row})]\nfn pins(#[case] n: u64, #[case] want: bool) {{\n    for pad in [0, 1] {{\n        assert_eq!(over(n, pad), want);\n    }}\n}}\n"
        );
        let finding = finding_of(hunks, lib, &test)?;
        let summary = &finding.ripr.infect.summary;
        assert_eq!(
            summary.contains("also moves the constant"),
            moved,
            "{row}: {summary}"
        );
    }
    Ok(())
}

/// `inner` compares with the `CAP` it imports, which stays 20.
#[test]
fn an_imported_constant_is_not_the_moved_one() -> Result<(), String> {
    for (import, moved) in [
        ("use crate::limits::CAP;", false),
        ("use crate::limits::*;", false),
    ] {
        let hunks = "@@ -2,1 +2,1 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n@@ -6,1 +6,1 @@\n-        n > CAP\n+        n >= CAP\n";
        let lib = format!(
            "pub mod limits;\npub const CAP: u64 = 20;\npub mod inner {{\n    {import}\n    pub fn over(n: u64) -> bool {{\n        n >= CAP\n    }}\n}}\n"
        );
        let test = "use app::inner::over;\n#[test]\nfn pins() {\n    assert!(over(20));\n}\n";
        let finding = finding_of(hunks, &lib, test)?;
        let summary = &finding.ripr.infect.summary;
        assert_eq!(
            summary.contains("also moves the constant"),
            moved,
            "{import}: {summary}"
        );
    }
    Ok(())
}

/// `Self::CAP` is the constant of the function's own type.
#[test]
fn a_constant_of_the_same_type_is_the_moved_one() -> Result<(), String> {
    for (holder, moved) in [("Gate", true), ("Other", false)] {
        let hunks = "@@ -4,1 +4,1 @@\n-    pub const CAP: u64 = 10;\n+    pub const CAP: u64 = 20;\n@@ -8,1 +8,1 @@\n-        n > Self::CAP\n+        n >= Self::CAP\n";
        let lib = format!(
            "pub struct Gate;\npub struct Other;\nimpl {holder} {{\n    pub const CAP: u64 = 20;\n}}\nimpl Gate {{\n    pub fn over(n: u64) -> bool {{\n        n >= Self::CAP\n    }}\n}}\n"
        );
        let test = "use app::*;\n#[test]\nfn pins() {\n    assert!(Gate::over(20));\n}\n";
        let finding = finding_of(hunks, &lib, test)?;
        let summary = &finding.ripr.infect.summary;
        assert_eq!(
            summary.contains("also moves the constant"),
            moved,
            "{holder}: {summary}"
        );
    }
    Ok(())
}

/// The compared `CAP` is the module's own, which stays 20.
#[test]
fn a_constant_of_another_module_is_not_the_moved_one() -> Result<(), String> {
    let hunks = "@@ -1,1 +1,1 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n@@ -5,1 +5,1 @@\n-        n > CAP\n+        n >= CAP\n";
    let lib = "pub const CAP: u64 = 20;\npub mod inner {\n    const CAP: u64 = 20;\n    pub fn over(n: u64) -> bool {\n        n >= CAP\n    }\n}\n";
    let test = "use app::inner::over;\n#[test]\nfn pins() {\n    assert!(over(20));\n}\n";
    let finding = finding_of(hunks, lib, test)?;
    let summary = &finding.ripr.infect.summary;
    assert!(
        !summary.contains("also moves the constant"),
        "the moved value must not be used: {summary}"
    );
    Ok(())
}

/// The branch value uses the moved constant too, so 20 tells the versions
/// apart there.
#[test]
fn a_constant_the_branch_value_also_uses_leaves_the_reading_alone() -> Result<(), String> {
    for (value, moved) in [("n - CAP", false), ("1", true)] {
        let hunks = "@@ -1,3 +1,3 @@\n-pub const CAP: u64 = 10;\n+pub const CAP: u64 = 20;\n pub fn over(n: u64) -> u64 {\n-    if n > CAP {\n+    if n >= CAP {\n";
        let lib = format!(
            "pub const CAP: u64 = 20;\npub fn over(n: u64) -> u64 {{\n    if n >= CAP {{\n        {value}\n    }} else {{\n        0\n    }}\n}}\n"
        );
        let test = "use app::*;\n#[test]\nfn pins() {\n    assert_eq!(over(20), 0);\n}\n";
        let finding = finding_of(hunks, &lib, test)?;
        let summary = &finding.ripr.infect.summary;
        assert_eq!(
            summary.contains("also moves the constant"),
            moved,
            "{value}: {summary}"
        );
    }
    Ok(())
}
