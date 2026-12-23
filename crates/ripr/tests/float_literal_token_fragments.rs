//! #20083: a float literal is one value. A digit run of the changed
//! expression found inside a float literal of the assertion (`100` in
//! `100.25`, against `100.0` changed to `100.5`) is part of that literal's
//! value and confirms only when the literal equals a number the changed
//! expression spells. Pins of the new value keep their credit however they
//! are spelled.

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
            "ripr-float-token-fragments-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"float-fragments\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(Self { root })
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

fn lines(early: &str, pin: &str) -> Vec<String> {
    [
        "pub fn dist(a: &str, b: &str) -> usize {",
        "    a.len().max(b.len())",
        "}",
        "pub fn normalized(a: &str, b: &str) -> f64 {",
        "    if a.is_empty() && b.is_empty() {",
        &format!("        return {early};"),
        "    }",
        "    1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)",
        "}",
        "#[cfg(test)]",
        "mod tests {",
        "    use super::*;",
        "    #[test]",
        "    fn it_works() {",
        &format!("        assert_eq!(normalized(\"\", \"\"), {pin});"),
        "    }",
        "}",
    ]
    .iter()
    .map(|line| line.to_string())
    .collect()
}

/// The class of the `return_value` finding on the changed early return.
fn class_of(old: &str, new: &str, pin: &str) -> Result<ExposureClass, String> {
    let before = lines(old, pin);
    let after = lines(new, pin);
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
        .filter(|f| f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == 6);
    match (on.next(), on.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "{old} to {new}, pin {pin}: premise: one return_value finding on line 6: {other:?} in {findings:?}"
        )),
    }
}

/// Each pin equals neither returned literal, so the test fails on both
/// versions; it only shares a digit run with the changed literal.
#[test]
fn a_pin_that_shares_only_a_digit_run_with_a_float_literal_is_not_exposed() -> Result<(), String> {
    for (old, new, pin) in [
        ("100.0", "100.5", "100.25"),
        ("1.125", "1.375", "9.375"),
        ("1.0", "1.00000001", "7.00000001"),
        ("2.125", "3.125", "9.125"),
        ("100.0", "100.5", "100.75f64"),
        ("1_000.0", "1_000.5", "1_000.25"),
        // A float after a range operator is a literal of its own.
        ("100.0", "100.5", "(0.0..100.25).end"),
        ("100.0", "100.5", "(..100.25).end"),
        ("1.0", "16777216.0", "16777216.5f64"),
    ] {
        let class = class_of(old, new, pin)?;
        if class == ExposureClass::Exposed {
            return Err(format!("{old} to {new}, pin {pin}: reads exposed"));
        }
    }
    Ok(())
}

/// Controls: a pin of the new or the old returned literal discriminates.
#[test]
fn a_pin_of_a_returned_float_literal_stays_exposed() -> Result<(), String> {
    for (old, new, pin) in [
        ("100.0", "100.5", "100.5"),
        ("100.0", "100.5", "100.0"),
        ("1.125", "1.375", "1.375"),
        ("1.125", "1.375", "1.125"),
        ("2.125", "3.125", "3.125"),
        ("1.0", "1.5", "1.5"),
        // The pin is compared by value, not by spelling.
        ("200.0", "100.5", "100.5f64"),
        ("200.0", "100.5", "100.5_f64"),
        ("200.0", "100.5", "100.50"),
        ("200.0", "100.5f64", "100.5"),
        // An `f32` literal read as `f64` is pinned at its widened value.
        ("200.0f32 as f64", "100.1f32 as f64", "100.0999984741211"),
        // An `f32` pin holds its value at `f32` precision.
        ("1.0", "16777216.0", "16777216.5f32 as f64"),
        // An integer literal pinned as a float of the same value.
        ("100 as f64", "105 as f64", "105.0"),
    ] {
        let class = class_of(old, new, pin)?;
        if class != ExposureClass::Exposed {
            return Err(format!("{old} to {new}, pin {pin}: reads {class:?}"));
        }
    }
    Ok(())
}

/// #17712 under-credit: these pins discriminate too, but the identity gate
/// (#12010) does not read a computed expected operand as the owner's value.
#[test]
fn a_computed_pin_of_a_returned_float_literal_reads_weakly_exposed() -> Result<(), String> {
    for pin in ["100.5 + 0.0", "(0.0..100.5).end"] {
        let class = class_of("100.0", "100.5", pin)?;
        if class != ExposureClass::WeaklyExposed {
            return Err(format!("100.0 to 100.5, pin {pin}: reads {class:?}"));
        }
    }
    Ok(())
}

/// An integer literal is still a token: its digits spell the value, also
/// as a component of a dotted run (`"1.105.0"`), which is not a float.
#[test]
fn an_integer_return_keeps_its_token_reading() -> Result<(), String> {
    integer_return_reads("105", ExposureClass::Exposed)?;
    // #17712 under-credit: the rendered owner call is not identified as the
    // compared value (#12010), though the pin discriminates.
    integer_return_reads(
        "format!(\"1.{}.0\", limit(true)).as_str(), \"1.105.0\"",
        ExposureClass::WeaklyExposed,
    )
}

fn integer_return_reads(pin: &str, class: ExposureClass) -> Result<(), String> {
    let assertion = if pin.contains(',') {
        format!("assert_eq!({pin});")
    } else {
        format!("assert_eq!(limit(true), {pin});")
    };
    let lib = |value: &str| {
        format!(
            "pub fn limit(flag: bool) -> u32 {{\n    if flag {{\n        return {value};\n    }}\n    7\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn it_works() {{\n        {assertion}\n    }}\n}}\n"
        )
    };
    let before = lib("100");
    let after = lib("105");
    let count = after.lines().count();
    let mut hunk = String::new();
    for (b, a) in before.lines().zip(after.lines()) {
        if b == a {
            hunk.push_str(&format!(" {a}\n"));
        } else {
            hunk.push_str(&format!("-{b}\n+{a}\n"));
        }
    }
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
    );
    let repo = TempRepo::create(&after, &patch)?;
    let findings = repo.findings()?;
    let read = findings.iter().any(|f| {
        f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == 3 && f.class == class
    });
    if read {
        Ok(())
    } else {
        Err(format!(
            "integer pin {pin} does not read {class:?}: {findings:?}"
        ))
    }
}

/// An `f32` owner pinned by an unsuffixed literal is compared at `f32`, so
/// `100.1` pins a returned `100.1f32` although the two differ as `f64`.
#[test]
fn an_f32_owner_pinned_unsuffixed_stays_exposed() -> Result<(), String> {
    let lib = |value: &str| {
        format!(
            "pub fn ratio(flag: bool) -> f32 {{\n    if flag {{\n        return {value};\n    }}\n    7.0\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn it_works() {{\n        assert_eq!(ratio(true), 100.1);\n    }}\n}}\n"
        )
    };
    for (old, new) in [("200.0f32", "100.1f32"), ("200.0f32", "100.1_f32")] {
        let before = lib(old);
        let after = lib(new);
        let count = after.lines().count();
        let mut hunk = String::new();
        for (b, a) in before.lines().zip(after.lines()) {
            if b == a {
                hunk.push_str(&format!(" {a}\n"));
            } else {
                hunk.push_str(&format!("-{b}\n+{a}\n"));
            }
        }
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
        );
        let repo = TempRepo::create(&after, &patch)?;
        let findings = repo.findings()?;
        let exposed = findings.iter().any(|f| {
            f.probe.family == ProbeFamily::ReturnValue
                && f.probe.location.line == 3
                && f.class == ExposureClass::Exposed
        });
        if !exposed {
            return Err(format!(
                "{old} to {new}, pin 100.1: lost exposed: {findings:?}"
            ));
        }
    }
    Ok(())
}
