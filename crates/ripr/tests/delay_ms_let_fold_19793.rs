//! #19793: the both-versions fold evaluates immutable `let` bindings before
//! the returned expression and uses the reconstructed old owner when another
//! owner line changed.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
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

fn check_with_patch(
    lib: &str,
    patch: &str,
    test: &str,
    probe_line: usize,
) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-delay-ms-let-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"delay_let\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| format!("Cargo.toml: {error}"))?;
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| format!("lib.rs: {error}"))?;
    std::fs::write(root.join("tests/it.rs"), test)
        .map_err(|error| format!("tests/it.rs: {error}"))?;
    std::fs::write(root.join("diff.patch"), patch).map_err(|error| format!("patch: {error}"))?;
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
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == probe_line)
        .collect())
}

fn return_tail(findings: &[Finding]) -> Result<&Finding, String> {
    findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or_else(|| format!("no return_value finding in {findings:?}"))
}

fn reads_same_value(finding: &Finding) -> bool {
    finding
        .ripr
        .infect
        .summary
        .contains("evaluate to the same value")
}

const AFTER_TWO_LINE: &str = "pub fn delay_ms(n: u64) -> u64 {
    let offset = 6400;
    (100 + offset + n).min(5100)
}
";

const PATCH_TWO_LINE: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,4 @@
 pub fn delay_ms(n: u64) -> u64 {
-    let offset = 5000;
-    100 + offset + n
+    let offset = 6400;
+    (100 + offset + n).min(5100)
 }
";

const AFTER_TAIL_ONLY: &str = "pub fn delay_ms(n: u64) -> u64 {
    let offset = 5000;
    (100 + offset + n).min(5100)
}
";

const PATCH_TAIL_ONLY: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,4 @@
 pub fn delay_ms(n: u64) -> u64 {
     let offset = 5000;
-    100 + offset + n
+    (100 + offset + n).min(5100)
 }
";

const TEST_AT_ZERO: &str = "use delay_let::delay_ms;

#[test]
fn pins_zero() {
    assert_eq!(delay_ms(0), 5100);
}
";

const TEST_AT_FIFTY: &str = "use delay_let::delay_ms;

#[test]
fn pins_fifty() {
    assert_eq!(delay_ms(50), 5100);
}
";

#[test]
fn two_line_offset_and_clamp_agree_at_zero_are_not_exposed() -> Result<(), String> {
    let findings = check_with_patch(AFTER_TWO_LINE, PATCH_TWO_LINE, TEST_AT_ZERO, 3)?;
    let finding = return_tail(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn single_line_clamp_with_unchanged_let_agree_at_zero_are_not_exposed() -> Result<(), String> {
    let findings = check_with_patch(AFTER_TAIL_ONLY, PATCH_TAIL_ONLY, TEST_AT_ZERO, 3)?;
    let finding = return_tail(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn tail_only_change_at_fifty_stays_exposed() -> Result<(), String> {
    let findings = check_with_patch(AFTER_TAIL_ONLY, PATCH_TAIL_ONLY, TEST_AT_FIFTY, 3)?;
    let finding = return_tail(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn two_line_change_at_fifty_stays_exposed() -> Result<(), String> {
    let findings = check_with_patch(AFTER_TWO_LINE, PATCH_TWO_LINE, TEST_AT_FIFTY, 3)?;
    let finding = return_tail(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const AFTER_MUT: &str = "pub fn delay_ms(n: u64) -> u64 {
    let mut offset = 5000;
    offset = 6400;
    (100 + offset + n).min(5100)
}
";

const PATCH_MUT: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,5 +1,5 @@
 pub fn delay_ms(n: u64) -> u64 {
-    let mut offset = 5000;
-    offset = 5000;
-    100 + offset + n
+    let mut offset = 5000;
+    offset = 6400;
+    (100 + offset + n).min(5100)
 }
";

#[test]
fn mutable_reassigned_local_does_not_read_same_value_at_zero() -> Result<(), String> {
    let findings = check_with_patch(AFTER_MUT, PATCH_MUT, TEST_AT_ZERO, 4)?;
    let finding = return_tail(&findings)?;
    assert!(!reads_same_value(finding), "{finding:?}");
    Ok(())
}

const AFTER_CONST: &str = "const BASE_MS: u64 = 100;

pub fn delay_ms(n: u64) -> u64 {
    let offset = 6400;
    (BASE_MS + offset + n).min(5100)
}
";

const PATCH_CONST: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,6 +1,6 @@
 const BASE_MS: u64 = 100;
\x20
 pub fn delay_ms(n: u64) -> u64 {
-    let offset = 5000;
-    BASE_MS + offset + n
+    let offset = 6400;
+    (BASE_MS + offset + n).min(5100)
 }
";

#[test]
fn the_const_spelling_of_the_two_line_change_is_not_exposed_at_zero() -> Result<(), String> {
    let findings = check_with_patch(AFTER_CONST, PATCH_CONST, TEST_AT_ZERO, 5)?;
    let finding = return_tail(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const AFTER_LET_AND_TAIL: &str = "pub fn delay_ms(n: u64) -> u64 {
    let a = n * 3;
    1 + a * 1
}
";

const PATCH_LET_AND_TAIL: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,4 @@
 pub fn delay_ms(n: u64) -> u64 {
-    let a = n * 2;
-    a + 1
+    let a = n * 3;
+    1 + a * 1
 }
";

fn test_pinning_two_as(value: u64) -> String {
    format!(
        "use delay_let::delay_ms;\n\n#[test]\nfn pins_two() {{\n    assert_eq!(delay_ms(2), {value});\n}}\n"
    )
}

#[test]
fn a_test_that_passes_before_a_two_line_change_keeps_its_credit() -> Result<(), String> {
    // The old owner gives 5 and the new one 7. Swapping one line back gives
    // 7 too, which no version ever returned for this change.
    let findings = check_with_patch(
        AFTER_LET_AND_TAIL,
        PATCH_LET_AND_TAIL,
        &test_pinning_two_as(5),
        3,
    )?;
    let finding = return_tail(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_test_that_fails_before_and_after_a_two_line_change_has_no_credit() -> Result<(), String> {
    let findings = check_with_patch(
        AFTER_LET_AND_TAIL,
        PATCH_LET_AND_TAIL,
        &test_pinning_two_as(9),
        3,
    )?;
    let finding = return_tail(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Each test pins the old value, so it fails on the new version alone. The old
/// tail beside the new `let` returns neither value.
#[test]
fn a_test_of_the_old_value_keeps_its_credit_when_the_tail_starts_with_the_binding()
-> Result<(), String> {
    for (old, new, argument, value) in [
        ("let a = n * 2;|a + 1", "let a = n * 3;|a + 2", 2, 5),
        ("let a = n * 2;|a + 1", "let a = n * 3;|a * 2", 2, 5),
        ("let h = n / 2;|h + 1", "let h = n / 3;|h + 2", 10, 6),
        (
            "let a = n + 2;|let b = a * 2;|b + a",
            "let a = n + 3;|let b = a * 2;|b + a + 1",
            10,
            36,
        ),
        // The diff only adds a line, so it does not show the old owner.
        (
            "let a = n * 2;|a + 1",
            "let k = 3;|let a = n * k;|a + 2",
            2,
            5,
        ),
    ] {
        let lines = |text: &str| -> Vec<String> {
            text.split('|')
                .map(|line| format!("    {line}\n"))
                .collect()
        };
        let (old, new) = (lines(old), lines(new));
        let (first, last) = ("pub fn delay_ms(n: u64) -> u64 {\n", "}\n");
        let mut hunk = format!("@@ -1,{} +1,{} @@\n {first}", old.len() + 2, new.len() + 2);
        if old.len() == new.len() {
            for (before, after) in old.iter().zip(&new) {
                if before == after {
                    hunk.push_str(&format!(" {before}"));
                } else {
                    hunk.push_str(&format!("-{before}+{after}"));
                }
            }
        } else {
            hunk.extend(old.iter().map(|line| format!("-{line}")));
            hunk.extend(new.iter().map(|line| format!("+{line}")));
        }
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk} {last}"
        );
        let after = format!("{first}{}{last}", new.concat());
        let test = format!(
            "use delay_let::delay_ms;\n\n#[test]\nfn pins() {{\n    assert_eq!(delay_ms({argument}), {value});\n}}\n"
        );
        let findings = check_with_patch(&after, &patch, &test, new.len() + 1)?;
        let finding = return_tail(&findings)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{new:?}: {finding:?}"
        );
    }
    Ok(())
}
