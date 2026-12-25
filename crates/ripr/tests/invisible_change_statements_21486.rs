//! #21486: an owner with a `let`, an early `return` or a loop was never
//! compared with its old version, so a test on which both versions agree kept
//! its credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(std::path::PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `family` line of `new`, whose one line `old`
/// replaced, under one test that asserts `assertion`.
fn class(
    owner: &str,
    (old, new): (&str, &str),
    assertion: &str,
    family: &str,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("ripr-statements-{}-{sequence}", std::process::id());
    let repo = TempRepo(std::env::temp_dir().join(name));
    let write = |path: &str, text: &str| {
        let path = repo.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    let lib = owner.replace("CHANGED", new);
    let index = owner
        .lines()
        .position(|line| line.contains("CHANGED"))
        .ok_or("no changed line")?;
    let count = lib.lines().count();
    let mut hunk = format!("@@ -1,{count} +1,{count} @@\n");
    for (at, line) in owner.lines().enumerate() {
        if at == index {
            hunk += &format!(
                "-{}\n+{}\n",
                line.replace("CHANGED", old),
                line.replace("CHANGED", new)
            );
        } else {
            hunk += &format!(" {line}\n");
        }
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &lib)?;
    write(
        "tests/it.rs",
        &format!("use app::f;\n\n#[test]\nfn checks() {{\n    {assertion}\n}}\n"),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk}"
        ),
    )?;
    check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings
    .into_iter()
    .find(|finding| {
        finding.probe.location.line == index + 1 && finding.probe.family.as_str() == family
    })
    .map(|finding| finding.class)
    .ok_or_else(|| format!("no {family} finding on the changed line"))
}

const EARLY: &str = "pub fn f(a: i32, n: i32) -> i32 {
    if CHANGED {
        return 0;
    }
    a * n
}
";
const TOTAL: &str = "pub fn f(a: i32, n: i32) -> i32 {
    let total = a + n;
    if CHANGED { 5 } else { total }
}
";
const SUM: &str = "pub fn f(n: u32) -> u32 {
    let mut sum = 0;
    for i in 0..n {
        if CHANGED {
            sum += i;
        }
    }
    sum
}
";

#[test]
fn a_test_on_which_both_versions_agree_is_not_credited() -> Result<(), String> {
    for (owner, change, assertion) in [
        (EARLY, ("n >= 5", "n > 5"), "assert_eq!(f(0, 5), 0);"),
        (
            TOTAL,
            ("total > 6", "total > 5"),
            "assert_eq!(f(1, 0), 1);\n    assert_eq!(f(1, 4), 5);",
        ),
        (SUM, ("i > 3", "i >= 3"), "assert_eq!(f(3), 0);"),
        // Limits above the fixed inputs that the comparison tries.
        (EARLY, ("n >= 50", "n > 50"), "assert_eq!(f(0, 50), 0);"),
        (
            TOTAL,
            ("total > 51", "total > 50"),
            "assert_eq!(f(1, 0), 1);\n    assert_eq!(f(1, 4), 5);",
        ),
    ] {
        assert_ne!(
            class(owner, change, assertion, "predicate")?,
            ExposureClass::Exposed,
            "{change:?} under {assertion}"
        );
    }
    Ok(())
}

#[test]
fn a_test_on_which_they_differ_keeps_its_credit() -> Result<(), String> {
    for (owner, change, assertion) in [
        (EARLY, ("n >= 5", "n > 5"), "assert_eq!(f(1, 5), 5);"),
        (
            EARLY,
            ("n >= 5", "n > 5"),
            "assert_eq!(f(0, 5), 0);\n    assert_eq!(f(2, 5), 10);",
        ),
        // A call the run refuses leaves the reading as it was.
        (
            "pub fn f(a: i32, n: i32) -> i32 {
    let base = a.abs();
    if CHANGED {
        return 0;
    }
    base * n
}
",
            ("n >= 5", "n > 5"),
            "assert_eq!(f(1, 5), 5);",
        ),
    ] {
        assert_eq!(
            class(owner, change, assertion, "predicate")?,
            ExposureClass::Exposed,
            "{change:?} under {assertion}"
        );
    }
    Ok(())
}
