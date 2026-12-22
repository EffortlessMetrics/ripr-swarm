//! #19988: a bare `assert!` on a changed condition takes the same run-context
//! check as `assert_eq!`. An earlier `if .. { return; }` (or another shape
//! that can keep the assertion from running) withholds its credit, so the
//! condition finding names the guard instead of asking for an `assert_eq!`
//! that the same guard would refuse too.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BEFORE: &str = "pub fn over(q: u32) -> bool {\n    q > 10\n}";
const AFTER: &str = "pub fn over(q: u32) -> bool {\n    q >= 10\n}";

fn lib(tests: &str) -> String {
    format!(
        "{AFTER}

#[cfg(test)]
mod tests {{
    use super::*;
{tests}
}}
"
    )
}

fn diff() -> String {
    let mut hunk = String::new();
    for (before, after) in BEFORE.lines().zip(AFTER.lines()) {
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-predicate-assert-run-context-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        std::fs::create_dir_all(repo.root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"run-context\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(repo.root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(repo.root.join("diff.patch"), diff())
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(repo)
    }

    fn predicate(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.family == ProbeFamily::Predicate);
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) if finding.probe.location.line == 2 => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding on the changed line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn test_fn(name: &str, body: &str) -> String {
    format!("\n    #[test]\n    fn {name}() {{\n        {body}\n    }}\n")
}

fn next_step(finding: &Finding) -> &str {
    finding.recommended_next_step.as_deref().unwrap_or("")
}

#[test]
fn a_bare_assert_behind_an_earlier_conditional_return_is_not_credited() -> Result<(), String> {
    for guard in [
        "if over(5) { return; }",
        "if std::env::var(\"RIPR_NOT_SET\").is_ok() { return; }",
        "if let Some(_) = std::env::var_os(\"RIPR_NOT_SET\") { return; }",
    ] {
        let repo = TempRepo::create(&lib(&test_fn(
            "guarded",
            &format!("{guard}\n        assert!(!over(10));"),
        )))?;
        let finding = repo.predicate()?;
        if finding.class != ExposureClass::ReachableUnrevealed {
            return Err(format!(
                "{guard}: the guarded `assert!` may not run, so it must not be credited; got {:?} ({})",
                finding.class,
                next_step(&finding)
            ));
        }
        if !next_step(&finding).contains("move the check before the conditional return") {
            return Err(format!(
                "{guard}: the step must name the guard, not ask for another assertion the guard also skips; got {}",
                next_step(&finding)
            ));
        }
        if next_step(&finding).contains("assert_eq!(result, expected)") {
            return Err(format!(
                "{guard}: the step must not ask for an `assert_eq!` rewrite; got {}",
                next_step(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn a_bare_assert_reads_like_assert_eq_behind_the_same_guard() -> Result<(), String> {
    let mut classes = Vec::new();
    for assertion in ["assert!(!over(10));", "assert_eq!(over(10), false);"] {
        let repo = TempRepo::create(&lib(&test_fn(
            "guarded",
            &format!("if over(5) {{ return; }}\n        {assertion}"),
        )))?;
        classes.push(repo.predicate()?.class);
    }
    if classes[0] != classes[1] {
        return Err(format!(
            "both assertions sit behind the same guard and must read alike: {classes:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_unguarded_bare_assert_keeps_its_credit() -> Result<(), String> {
    // Control: no guard, and a guarded sibling test does not take the
    // plain test's credit away.
    for tests in [
        test_fn("plain", "assert!(!over(10));"),
        format!(
            "{}{}",
            test_fn("plain", "assert!(!over(10));"),
            test_fn(
                "guarded",
                "if over(5) { return; }\n        assert!(over(11));"
            )
        ),
    ] {
        let repo = TempRepo::create(&lib(&tests))?;
        let finding = repo.predicate()?;
        if finding.class != ExposureClass::Exposed {
            return Err(format!(
                "an unguarded `assert!(!over(10))` pins the boundary exactly; got {:?} ({})",
                finding.class,
                next_step(&finding)
            ));
        }
    }
    Ok(())
}
