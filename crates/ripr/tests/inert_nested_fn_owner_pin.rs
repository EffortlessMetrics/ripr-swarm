//! #19467, step 1: a nested `fn` item in a test body used to refuse the
//! owner-return pin outright, so `assert_eq!(weight(4), 12)` lost its credit
//! beside an unrelated `fn unrelated() { return; }`. An inert nested `fn`
//! (no parameters, never named again, binds nothing, runs no macro) is now
//! read past; every other nested `fn` still refuses.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-inert-nested-fn-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"inert-nested-fn\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn lines(body: &str, test: &[&str]) -> Vec<String> {
    let mut lines = vec![
        "pub fn weight(input: u32) -> u32 {".to_string(),
        format!("    {body}"),
        "}".to_string(),
        "#[cfg(test)]".to_string(),
        "mod tests {".to_string(),
        "    use super::*;".to_string(),
        "    #[test]".to_string(),
        "    fn it_works() {".to_string(),
    ];
    lines.extend(test.iter().map(|line| format!("        {line}")));
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines
}

/// The class of the `return_value` finding on `input * 2` changed to
/// `input * 3`, under a test with the given body lines.
fn class_of(test: &[&str]) -> Result<ExposureClass, String> {
    let before = lines("input * 2", test);
    let after = lines("input * 3", test);
    let count = after.len();
    let mut hunk = String::new();
    for (b, a) in before.iter().zip(&after) {
        if b == a {
            hunk.push_str(&format!(" {a}\n"));
        } else {
            hunk.push_str(&format!("-{b}\n+{a}\n"));
        }
    }
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
    );
    let repo = TempRepo::create(&(after.join("\n") + "\n"), &patch)?;
    let findings = repo.findings()?;
    let mut on = findings
        .iter()
        .filter(|f| f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == 2);
    match (on.next(), on.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "{test:?}: premise: one return_value finding on line 2: {other:?} in {findings:?}"
        )),
    }
}

/// `weight(4)` is 8 before and 12 after, so each pin of 12 discriminates.
/// The nested `fn` is inert: the reading equals the one without it.
#[test]
fn an_inert_nested_fn_does_not_cost_a_discriminating_pin_its_credit() -> Result<(), String> {
    let control = class_of(&["assert_eq!(weight(4), 12);"])?;
    if control != ExposureClass::Exposed {
        return Err(format!(
            "premise: the pin without a nested fn reads {control:?}"
        ));
    }
    for test in [
        &["fn unrelated() { return; }", "assert_eq!(weight(4), 12);"][..],
        &[
            "fn unrelated() { return; }",
            "let n = 4;",
            "assert_eq!(weight(n), 12);",
        ],
        &[
            "#[cfg(any())]",
            "fn unrelated() { return; }",
            "let n = 4;",
            "assert_eq!(weight(n), 12);",
        ],
        &["fn four() -> u32 { 4 }", "assert_eq!(weight(4), 12);"],
        &[
            "fn a() {}",
            "fn b() { return; }",
            "assert_eq!(weight(4), 12);",
        ],
        &["assert_eq!(weight(4), 12);", "fn unrelated() { return; }"],
    ] {
        let class = class_of(test)?;
        if class != ExposureClass::Exposed {
            return Err(format!("{test:?}: reads {class:?}"));
        }
    }
    Ok(())
}

/// Every test here has the same result on both versions, and its nested
/// `fn` is the only thing that could lend it a discriminating reading: a
/// binding or an assertion inside the nested body, or a nested `fn` that
/// the test runs.
#[test]
fn a_nested_fn_that_binds_runs_or_asserts_lends_no_credit() -> Result<(), String> {
    for test in [
        // A binding in the nested body shares a spelling, not a value.
        &[
            "fn unrelated() { let n = 4; let _ = n; }",
            "let n = 0;",
            "assert_eq!(weight(n), 12);",
        ][..],
        &[
            "let n = 0;",
            "fn unrelated() { let n = 4; let _ = n; }",
            "assert_eq!(weight(n), 12);",
        ],
        &[
            "fn unrelated() -> u32 { const N: u32 = 4; N }",
            "const N: u32 = 0;",
            "assert_eq!(weight(N), 12);",
        ],
        &[
            "fn unrelated() { let want = 12; let _ = want; }",
            "let want = 99;",
            "assert_eq!(weight(4), want);",
        ],
        &[
            "fn unrelated() { if let Some(n) = Some(4u32) { drop(n) } }",
            "let n = 0;",
            "assert_eq!(weight(n), 12);",
        ],
        // An assertion in a nested body the test never runs.
        &[
            "fn unrelated() { assert_eq!(weight(4), 12); }",
            "assert_eq!(weight(0), 0);",
        ],
        // A nested fn the test runs.
        &[
            "fn boom() { panic!() }",
            "boom();",
            "assert_eq!(weight(4), 12);",
        ],
        &[
            "fn bump(x: &mut u32) { *x = 0; }",
            "let mut n = 4;",
            "bump(&mut n);",
            "assert_eq!(weight(n), 0);",
        ],
        &[
            "let n = 4;",
            "fn zero() -> u32 { 0 }",
            "let n = zero();",
            "assert_eq!(weight(n), 0);",
        ],
        // A nested fn that stands for the owner.
        &[
            "fn weight(_x: u32) -> u32 { 12 }",
            "assert_eq!(weight(4), 12);",
        ],
    ] {
        let class = class_of(test)?;
        if class == ExposureClass::Exposed {
            return Err(format!("{test:?}: reads exposed"));
        }
    }
    Ok(())
}

/// A discriminating pin beside a nested `fn` outside the closed form keeps
/// the conservative refusal it had.
#[test]
fn a_nested_fn_outside_the_closed_form_still_refuses() -> Result<(), String> {
    for test in [
        &[
            "fn id(n: u32) -> u32 { n }",
            "let n = 4;",
            "assert_eq!(weight(id(n)), 12);",
        ][..],
        &["fn a() { fn b() {} b() }", "assert_eq!(weight(4), 12);"],
        &["fn unrelated(_x: u32) {}", "assert_eq!(weight(4), 12);"],
        &["fn unrelated<T>() {}", "assert_eq!(weight(4), 12);"],
        &["fn r#unrelated() {}", "assert_eq!(weight(4), 12);"],
        &[
            "fn unrelated() {}",
            "let \u{e5} = 4;",
            "assert_eq!(weight(\u{e5}), 12);",
        ],
        &[
            "#[inline]",
            "fn unrelated() {}",
            "assert_eq!(weight(4), 12);",
        ],
        &["const fn unrelated() {}", "assert_eq!(weight(4), 12);"],
    ] {
        let class = class_of(test)?;
        if class != ExposureClass::WeaklyExposed {
            return Err(format!("{test:?}: reads {class:?}"));
        }
    }
    Ok(())
}
