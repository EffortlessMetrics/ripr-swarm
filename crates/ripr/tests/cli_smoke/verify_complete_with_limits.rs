//! #14821: when exact tests leave only analyzer limits, the agent record ends
//! `verify=complete_with_limits|...|limits=...`, so the documented loop can
//! finish in DONE with those limits disclosed. The same diff under tests that
//! only smoke-check (`is_ok()`), assert nothing, or assert something unrelated
//! (`assert!(true)`) keeps `verify=refused`, and so does a limit in a second
//! function that the exact test only calls without asserting on it.
//!
//! #20302: the tests must be ones the analyzed diff adds. The same exact
//! tests already committed on the base leave the limit as one listed
//! `unconfirmed_gaps=` row under a non-terminal `open=` line, with
//! `verify=refused`, so the loop writes a test instead of ending with none.
use super::{ignore_remove_dir_all, run_command, run_git, unique_temp_workspace};
use std::path::{Path, PathBuf};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const COMMITTER: [&str; 4] = [
    "-c",
    "user.name=RIPR test",
    "-c",
    "user.email=ripr@example.invalid",
];

const LIB_BASE: &str = r#"#[derive(Debug, PartialEq, Eq)]
pub enum TakeError {
    Insufficient { available: u64 },
}

pub const DEFAULT_RATE: u64 = 10;

pub struct Bucket {
    tokens: u64,
    capacity: u64,
    rate: u64,
}

impl Bucket {
    pub fn new(capacity: u64) -> Self {
        Bucket { tokens: capacity, capacity, rate: DEFAULT_RATE }
    }

    pub fn refill(&mut self, elapsed_ms: u64) {
        let added = elapsed_ms * self.rate / 100;
        self.tokens = (self.tokens + added).min(self.capacity);
    }

    pub fn try_take(&mut self, cost: u64) -> Result<(), TakeError> {
        if cost == 0 {
            return Ok(());
        }
        if self.tokens <= cost {
            return Err(TakeError::Insufficient { available: self.tokens });
        }
        self.tokens -= cost;
        Ok(())
    }

    pub fn available(&self) -> u64 {
        self.tokens
    }
}
"#;

const REFERENCE_TESTS: &str = r#"use ratelimit::{Bucket, TakeError};

#[test]
fn drains_exactly_to_zero() {
    let mut b = Bucket::new(5);
    assert_eq!(b.try_take(5), Ok(()));
    assert_eq!(b.try_take(1), Err(TakeError::Insufficient { available: 0 }));
}

#[test]
fn refill_precision_and_cap() {
    let mut b = Bucket::new(100);
    assert_eq!(b.try_take(100), Ok(()));
    b.refill(1500);
    assert_eq!(b.available(), 15);
}
"#;

const SMOKE_TESTS: &str = r#"use ratelimit::Bucket;

#[test]
fn smoke() {
    let mut b = Bucket::new(5);
    assert!(b.try_take(1).is_ok());
    b.refill(10);
}
"#;

const CALL_ONLY_TESTS: &str = r#"use ratelimit::Bucket;

#[test]
fn calls_only() {
    let mut b = Bucket::new(5);
    let _ = b.try_take(1);
    b.refill(10);
}
"#;

const UNRELATED_ASSERT_TESTS: &str = r#"use ratelimit::Bucket;

#[test]
fn asserts_nothing_about_the_change() {
    let mut b = Bucket::new(5);
    let _ = b.try_take(1);
    b.refill(10);
    assert!(true);
}
"#;

/// The exact drain test of `REFERENCE_TESTS`, plus an unasserted `refill`
/// call: it pins `try_take` exactly but says nothing about `refill`.
const MIXED_TESTS: &str = r#"use ratelimit::{Bucket, TakeError};

#[test]
fn drains_exactly_to_zero() {
    let mut b = Bucket::new(5);
    assert_eq!(b.try_take(5), Ok(()));
    assert_eq!(b.try_take(1), Err(TakeError::Insufficient { available: 0 }));
    b.refill(10);
}
"#;

/// Which `LIB_BASE` lines the `feature` commit fixes.
#[derive(Clone, Copy)]
enum Change {
    /// The drain boundary (`<=` -> `<`) in `try_take`: one
    /// `infection_unknown` finding.
    Boundary,
    /// The boundary plus the refill precision (`/ 100` -> `/ 1000`) in
    /// `refill`, which reads `static_unknown`.
    BoundaryAndRefill,
}

/// Which commit carries the test file.
#[derive(Clone, Copy, PartialEq)]
enum Tests {
    /// Committed on `main`, before the change.
    OnBase,
    /// Added by the `feature` commit, with the change.
    AddedWithChange,
}

/// A committed `main` with `LIB_BASE`, then a `feature` commit applying
/// `change`; `tests` lands in the commit `placed` names.
fn fixture(label: &str, tests: &str, change: Change, placed: Tests) -> TestResult<PathBuf> {
    let root = unique_temp_workspace(label);
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"ratelimit\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(root.join(".gitignore"), "/target/\n")?;
    std::fs::write(root.join("src/lib.rs"), LIB_BASE)?;
    if placed == Tests::OnBase {
        std::fs::write(root.join("tests/reference.rs"), tests)?;
    }
    run_git(&root, &["init", "-q", "-b", "main"])?;
    run_git(&root, &["config", "core.autocrlf", "false"])?;
    run_git(&root, &["add", "-A"])?;
    run_git(
        &root,
        &[&COMMITTER[..], &["commit", "-qm", "base"]].concat(),
    )?;
    run_git(&root, &["checkout", "-q", "-b", "feature"])?;
    let mut head = LIB_BASE.replace("self.tokens <= cost", "self.tokens < cost");
    if matches!(change, Change::BoundaryAndRefill) {
        head = head.replace(
            "elapsed_ms * self.rate / 100;",
            "elapsed_ms * self.rate / 1000;",
        );
    }
    std::fs::write(root.join("src/lib.rs"), head)?;
    if placed == Tests::AddedWithChange {
        std::fs::write(root.join("tests/reference.rs"), tests)?;
    }
    run_git(&root, &["add", "-A"])?;
    run_git(
        &root,
        &[&COMMITTER[..], &["commit", "-qm", "change"]].concat(),
    )?;
    Ok(root)
}

fn agent_report(root: &Path) -> TestResult<(Option<i32>, String)> {
    let output = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(root),
        &["check", "--base", "main", "--quiet", "--format", "agent"],
    )?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

fn last_line(report: &str) -> &str {
    report.lines().last().unwrap_or("")
}

#[test]
fn exact_tests_leaving_only_analyzer_limits_complete_with_limits() -> TestResult {
    let root = fixture(
        "verify-limits-reference",
        REFERENCE_TESTS,
        Change::Boundary,
        Tests::AddedWithChange,
    )?;
    let result = agent_report(&root);
    ignore_remove_dir_all(&root);
    let (code, report) = result?;
    assert_eq!(code, Some(0), "{report}");
    // Fixture premise: no test-side gap, and the changed line is a limit.
    assert!(
        report.starts_with("#ripr agent static-advisory base=main findings=1 gaps=0 "),
        "{report}"
    );
    assert!(
        report.contains("\nlimits=infection_unknown:1\n"),
        "{report}"
    );
    assert_eq!(
        last_line(&report),
        "verify=complete_with_limits|outcome=complete_with_findings|findings=1|exposed=0|limits=infection_unknown:1",
        "{report}"
    );
    // #20302: the terminal line says the route was taken; it does not name
    // a co-located test as still to write.
    assert!(
        report.contains("\nstop=a test calls the changed function and asserts exact values,")
            && !report.contains("the documented route is a co-located test")
            && !report.contains("unconfirmed_gaps=")
            && !report.contains("\nopen="),
        "{report}"
    );
    Ok(())
}

/// #20302: the reference tests pin `try_take` exactly, but they were there
/// before the change, so they say nothing about the changed line. The limit
/// is listed as work, not as a finished loop.
#[test]
fn exact_tests_that_predate_the_change_leave_the_limit_awaiting_a_test() -> TestResult {
    let root = fixture(
        "verify-limits-predating",
        REFERENCE_TESTS,
        Change::Boundary,
        Tests::OnBase,
    )?;
    let result = agent_report(&root);
    ignore_remove_dir_all(&root);
    let (code, report) = result?;
    assert_eq!(code, Some(0), "{report}");
    assert!(
        report.starts_with(
            "#ripr agent static-advisory base=main findings=1 gaps=0 unconfirmed_gaps=1 infection_unknown=1\n"
        ),
        "{report}"
    );
    assert!(
        report.contains("\nopen=ripr cannot tell from reading the code whether a test notices this change, and it sees no test added by this diff that calls the changed function directly;")
            && !report.contains("\nstop="),
        "{report}"
    );
    // The class and its count are unchanged; only the loop state differs.
    assert!(
        report.contains("\ninfection_unknown|src/lib.rs:")
            && report.contains("\nlimits=infection_unknown:1\n"),
        "{report}"
    );
    assert_eq!(
        last_line(&report),
        "verify=refused|outcome=complete_with_findings|findings=1|exposed=0|reason=unexposed_findings_remain",
        "{report}"
    );
    Ok(())
}

#[test]
fn smoke_unrelated_or_assertion_free_tests_over_the_same_limits_still_refuse() -> TestResult {
    for (label, tests, change, limits) in [
        (
            "verify-limits-smoke",
            SMOKE_TESTS,
            Change::Boundary,
            "infection_unknown:1",
        ),
        (
            "verify-limits-calls-only",
            CALL_ONLY_TESTS,
            Change::Boundary,
            "infection_unknown:1",
        ),
        (
            "verify-limits-unrelated-assert",
            UNRELATED_ASSERT_TESTS,
            Change::Boundary,
            "infection_unknown:1",
        ),
        (
            "verify-limits-mixed",
            MIXED_TESTS,
            Change::BoundaryAndRefill,
            "infection_unknown:1,static_unknown:1",
        ),
    ] {
        let root = fixture(label, tests, change, Tests::AddedWithChange)?;
        let result = agent_report(&root);
        ignore_remove_dir_all(&root);
        let (code, report) = result?;
        assert_eq!(code, Some(0), "{label}: {report}");
        // Same premise as the reference tree: gaps=0 and only limits.
        assert!(
            report.contains(" gaps=0 ") && report.contains(&format!("\nlimits={limits}\n")),
            "{label}: {report}"
        );
        // #20302: a test this diff added already calls the changed function,
        // so the limit is not listed as awaiting one; the refusal stands on
        // what that test asserts.
        assert!(
            !report.contains("unconfirmed_gaps=") && !report.contains("\nopen="),
            "{label}: {report}"
        );
        let findings = if limits.contains(',') { 2 } else { 1 };
        assert_eq!(
            last_line(&report),
            format!(
                "verify=refused|outcome=complete_with_findings|findings={findings}|exposed=0|reason=unexposed_findings_remain"
            ),
            "{label}: {report}"
        );
    }
    Ok(())
}

/// #20302: real crates keep many tests in the module beside the code, so the
/// bounded related-test list packs rows away (14 matched, 8 kept here). An
/// exact test the diff adds still finishes the loop: it is the strengthening
/// a packed-away weak row would have asked for.
#[test]
fn an_added_exact_test_finishes_when_older_related_rows_are_packed_away() -> TestResult {
    let mut older = String::from("\n#[cfg(test)]\nmod tests {\n    use super::*;\n");
    for capacity in 0..12 {
        older.push_str(&format!(
            "\n    #[test]\n    fn capacity_{capacity}_is_available() {{\n        assert_eq!(Bucket::new({capacity}).available(), {capacity});\n    }}\n"
        ));
    }
    let base = format!("{LIB_BASE}{older}}}\n");
    let added = "\n    #[test]\n    fn drains_exactly_to_zero() {\n        let mut b = Bucket::new(5);\n        assert_eq!(b.try_take(5), Ok(()));\n        assert_eq!(b.try_take(1), Err(TakeError::Insufficient { available: 0 }));\n    }\n";
    let head = format!(
        "{}{older}{added}}}\n",
        LIB_BASE.replace("self.tokens <= cost", "self.tokens < cost")
    );
    // Premise: the change and the added test are the whole diff.
    assert_ne!(base, head);
    assert!(head.contains("self.tokens < cost") && !base.contains("drains_exactly_to_zero"));

    let root = unique_temp_workspace("verify-limits-packed-rows");
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"ratelimit\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(root.join(".gitignore"), "/target/\n")?;
    std::fs::write(root.join("src/lib.rs"), base)?;
    run_git(&root, &["init", "-q", "-b", "main"])?;
    run_git(&root, &["config", "core.autocrlf", "false"])?;
    run_git(&root, &["add", "-A"])?;
    run_git(
        &root,
        &[&COMMITTER[..], &["commit", "-qm", "base"]].concat(),
    )?;
    run_git(&root, &["checkout", "-q", "-b", "feature"])?;
    std::fs::write(root.join("src/lib.rs"), head)?;
    run_git(&root, &["add", "-A"])?;
    run_git(
        &root,
        &[&COMMITTER[..], &["commit", "-qm", "change"]].concat(),
    )?;
    let json = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--base", "main", "--json"],
    );
    let result = agent_report(&root);
    ignore_remove_dir_all(&root);
    let (code, report) = result?;
    let json = String::from_utf8_lossy(&json?.stdout).into_owned();
    // Premise: rows really were packed away, and the class is still a limit.
    assert!(
        json.contains("\"related_tests_total\": 14") && json.contains("infection_unknown"),
        "{json}"
    );
    assert_eq!(code, Some(0), "{report}");
    assert!(
        report.contains(" drains_exactly_to_zero exact_value "),
        "{report}"
    );
    assert_eq!(
        last_line(&report),
        "verify=complete_with_limits|outcome=complete_with_findings|findings=1|exposed=0|limits=infection_unknown:1",
        "{report}"
    );
    Ok(())
}
