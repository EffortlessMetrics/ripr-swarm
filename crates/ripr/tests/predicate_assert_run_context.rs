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

#[test]
fn a_bare_assert_in_a_branch_on_the_owner_result_keeps_its_reading() -> Result<(), String> {
    // #19988 review: an `assert!` inside a branch the owner's own result
    // chooses is the test's check of that result (`over(10)` flips with the
    // edit, so `cargo test` sees it); the run-context gate must not take
    // its credit away.
    for body in [
        "if over(10) { assert!(false, \"10 is not over\"); }",
        "match over(10) { true => assert!(false), false => {} }",
    ] {
        let repo = TempRepo::create(&lib(&test_fn("branch", body)))?;
        let finding = repo.predicate()?;
        if finding.class == ExposureClass::ReachableUnrevealed {
            return Err(format!(
                "{body}: the branch-held `assert!` checks the owner's result; got {:?} ({})",
                finding.class,
                next_step(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn a_branch_held_bare_assert_after_an_earlier_return_is_not_credited() -> Result<(), String> {
    // Control: the branch admission does not reopen the guarded-return gap.
    let repo = TempRepo::create(&lib(&test_fn(
        "guarded_branch",
        "if over(5) { return; }\n        if over(10) { assert!(false); }",
    )))?;
    let finding = repo.predicate()?;
    if finding.class != ExposureClass::ReachableUnrevealed {
        return Err(format!(
            "an earlier `return` can skip the branch; got {:?} ({})",
            finding.class,
            next_step(&finding)
        ));
    }
    Ok(())
}

const CHECK: &str = "if !over(10) { assert!(false); }";

/// A test returning `Result`, so a `?` in `body` is well formed.
fn result_test_fn(body: &str) -> String {
    format!(
        "\n    #[test]\n    fn fallible() -> Result<(), std::num::ParseIntError> {{\n        {body}\n        Ok(())\n    }}\n"
    )
}

fn expect_class(tests: &str, expected: ExposureClass) -> Result<(), String> {
    let finding = TempRepo::create(&lib(tests))?.predicate()?;
    if finding.class != expected {
        return Err(format!(
            "{tests}: expected {expected:?}, got {:?} ({})",
            finding.class,
            next_step(&finding)
        ));
    }
    Ok(())
}

#[test]
fn an_exit_that_cannot_skip_the_branch_keeps_its_bare_assert() -> Result<(), String> {
    // #20164: `cargo test` catches the edit in each body; the exit is written
    // after the assertion, or sits in a closure or `async` block that does
    // not hold it.
    for body in [
        format!("{CHECK}\n        if std::env::var(\"X\").is_ok() {{ return; }}"),
        format!("{CHECK}\n        return;"),
        format!("{CHECK}\n        let f = || {{ return; }};\n        f();"),
        format!("let f = || {{ return; }};\n        f();\n        {CHECK}"),
        format!("{CHECK}\n        for i in 0..2 {{ if i == 1 {{ break; }} }}"),
        format!("let _later = async {{ return; }};\n        {CHECK}"),
        "match over(10) { true => {} false => assert!(false), }\n        return;".to_string(),
        "if over(10) {} else { assert!(false); }\n        return;".to_string(),
    ] {
        expect_class(&test_fn("branch", &body), ExposureClass::WeaklyExposed)?;
    }
    expect_class(
        &result_test_fn(&format!("{CHECK}\n        let _n: u32 = \"1\".parse()?;")),
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn an_exit_that_can_skip_the_branch_withholds_its_bare_assert() -> Result<(), String> {
    for body in [
        // Written before the assertion.
        format!("if over(11) {{ return; }}\n        {CHECK}\n        return;"),
        format!("match over(11) {{ true => return, false => {CHECK} }}"),
        format!("if over(11) {{ return; }} else {{ {CHECK} }}"),
        format!("if over(11) {{ std::process::exit(0); }}\n        {CHECK}\n        return;"),
        format!("let Some(_) = None::<u32> else {{ return; }};\n        {CHECK}"),
        format!("for _ in 0..1 {{ break; }}\n        {CHECK}"),
        "if !over(10) { if over(11) { return; } assert!(false); }".to_string(),
        "if { if over(11) { return; } !over(10) } { assert!(false); }".to_string(),
        "match over(10) { false if { if over(11) { return; } true } => assert!(false), _ => {} }"
            .to_string(),
        // An enclosing loop: a later exit skips a later iteration.
        format!("for i in [0, 1] {{ if i == 1 {{ {CHECK} }} break; }}"),
        format!("for i in [0, 1] {{ if i == 1 {{ {CHECK} }} return; }}"),
        format!("for i in [0, 1] {{ if i == 0 {{ break; }} {CHECK} }}"),
        format!("'outer: loop {{ loop {{ break 'outer; }} {CHECK} }}"),
        format!("'block: {{ if over(11) {{ break 'block; }}\n        {CHECK} }}"),
        // A closure or `async` block that holds the assertion.
        format!("let _f = || {{ {CHECK} }};\n        return;"),
        format!("let f = || {{ if over(11) {{ return; }} {CHECK} }};\n        f();"),
        format!("let _a = async {{ {CHECK} }};\n        return;"),
        // Reading past a closure's exit keeps every other refusal.
        format!("let f = || {{ return; }};\n        f();\n        bail!();\n        {CHECK}"),
    ] {
        expect_class(
            &test_fn("branch", &body),
            ExposureClass::ReachableUnrevealed,
        )?;
    }
    // An exit that leaves only its closure skips nothing outside it (#23518).
    expect_class(
        &test_fn(
            "branch",
            "assert!(!over(10));\n        let f = || { return; };\n        f();",
        ),
        ExposureClass::Exposed,
    )?;
    expect_class(
        &result_test_fn(&format!("let _n: u32 = \"x\".parse()?;\n        {CHECK}")),
        ExposureClass::ReachableUnrevealed,
    )?;
    expect_class(
        &result_test_fn("if !over(10) && \"x\".parse::<u32>()? > 0 { assert!(false); }"),
        ExposureClass::ReachableUnrevealed,
    )
}
