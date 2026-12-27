//! #19534 residual (let-guard shape): a changed early `return <float
//! literal>;` behind `if a.len() < 2 || b.len() < 2` in a sorensen_dice-shaped
//! owner, where both `&str` parameters are first rebuilt by the identical
//! whitespace-stripping `let`, is credited only when the pinned call's
//! string-literal arguments provably make a rebuilt length take the guard
//! (so the guard is taken in both versions) and the pin tells the two
//! returned literals apart. Every other shape keeps the reading it had
//! before the rule. Distinct from the rebuilt-parameter equality guard
//! (`if a == b`), which this file pins with a call that does not take it.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MACRO: &str = r#"macro_rules! assert_delta {
        ($x:expr, $y:expr) => {
            assert_delta!($x, $y, 1e-5);
        };
        ($x:expr, $y:expr, $d:expr) => {
            if ($x - $y).abs() > $d {
                panic!("assertion failed");
            }
        };
    }"#;

fn lib(owner: &str, prelude: &str, assertions: &str) -> String {
    format!(
        "{owner}
#[cfg(test)]
mod tests {{
    use super::*;
    {prelude}

    #[test]
    fn it_works() {{
        {assertions}
    }}
}}
"
    )
}

fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(before_lines.len(), after_lines.len());
    let count = before_lines.len();
    let mut hunk = String::new();
    for (before, after) in before_lines.iter().zip(&after_lines) {
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-early-return-len-guard-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns the root from the start, so a failed setup write
        // still removes the partially created directory on drop.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"len-guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

/// The sorensen-shaped owner: both parameters rebuilt by the exact
/// whitespace-strip `let`, then the length guard whose return changed.
fn sorensen(early: &str) -> String {
    format!(
        "pub fn sorensen_dice(a: &str, b: &str) -> f64 {{
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a.len() < 2 || b.len() < 2 {{
        return {early};
    }}
    0.5
}}
"
    )
}

fn class_of(
    before: &str,
    after: &str,
    prelude: &str,
    assertions: &str,
) -> Result<ExposureClass, String> {
    let source = lib(after, prelude, assertions);
    let repo = TempRepo::create(&source, &fn_diff(before, after))?;
    let findings = repo.findings()?;
    let line = after
        .lines()
        .zip(before.lines())
        .position(|(a, b)| a != b && a.trim_start().starts_with("return "))
        .map(|at| at + 1)
        .ok_or("no changed return line")?;
    let mut on = findings.iter().filter(|f| {
        f.probe.family == ProbeFamily::ReturnValue
            && f.probe.location.line == line
            && f.probe.expression.contains("return")
    });
    match (on.next(), on.next()) {
        (Some(f), None) => Ok(f.class.clone()),
        other => Err(format!(
            "premise: one return_value finding: {other:?} in {findings:?}"
        )),
    }
}

#[test]
fn exact_pin_credits_the_len_guard_behind_the_rebuild_lets() {
    let class = class_of(
        &sorensen("0.0"),
        &sorensen("0.99"),
        "",
        "assert_eq!(sorensen_dice(\"a\", \"abc\"), 0.0);",
    );
    assert_eq!(class, Ok(ExposureClass::Exposed));
}

#[test]
fn tolerance_macro_credits_the_len_guard_behind_the_rebuild_lets() {
    let class = class_of(
        &sorensen("0.0"),
        &sorensen("0.99"),
        MACRO,
        "assert_delta!(sorensen_dice(\"a\", \"abc\"), 0.0);",
    );
    assert_eq!(class, Ok(ExposureClass::Exposed));
}

#[test]
fn rebuilt_length_decides_not_raw_length() {
    // "a " rebuilds to "a" (length 1): the guard is taken, though the raw
    // literal already has length 2.
    let class = class_of(
        &sorensen("0.0"),
        &sorensen("0.99"),
        "",
        "assert_eq!(sorensen_dice(\"a \", \"abc\"), 0.0);",
    );
    assert_eq!(class, Ok(ExposureClass::Exposed));
}

#[test]
fn shapes_outside_the_rule_stay_below_exposed() {
    // Both rebuilt lengths reach the guard's bound: the call reaches the
    // opaque tail, so the pin earns no credit here.
    let tail = class_of(
        &sorensen("0.0"),
        &sorensen("0.99"),
        "",
        "assert_eq!(sorensen_dice(\"ab\", \"abc\"), 0.0);",
    );
    assert!(
        matches!(&tail, Ok(class) if *class != ExposureClass::Exposed),
        "tail call: {tail:?}"
    );
    // A wide delta accepts both versions.
    let wide = class_of(
        &sorensen("0.0"),
        &sorensen("0.99"),
        MACRO,
        "assert_delta!(sorensen_dice(\"a\", \"abc\"), 0.0, 1.0);",
    );
    assert!(
        matches!(&wide, Ok(class) if *class != ExposureClass::Exposed),
        "wide delta: {wide:?}"
    );
    // The equality guard is a different lane (credited there for equal
    // rebuilt contents): a call that does not take it earns no credit here.
    let eq_owner = |early: &str| {
        format!(
            "pub fn sorensen_dice(a: &str, b: &str) -> f64 {{
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a == b {{
        return {early};
    }}
    0.5
}}
"
        )
    };
    let eq = class_of(
        &eq_owner("1.0"),
        &eq_owner("0.99"),
        "",
        "assert_eq!(sorensen_dice(\"a\", \"abc\"), 1.0);",
    );
    assert!(
        matches!(&eq, Ok(class) if *class != ExposureClass::Exposed),
        "param-eq guard: {eq:?}"
    );
}
