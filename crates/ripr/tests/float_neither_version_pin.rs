//! #20124: a changed float literal that is the owner's returned value (the
//! owner's only exit, or a result of the match that is the owner's tail) is
//! returned as the old literal before the diff and the new one after it. An
//! exact pin of a float equal to neither fails on both versions, so it cannot
//! notice the change and must not read `exposed`. A pin of the old or the new
//! value, in any spelling, keeps its credit.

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
            "ripr-float-neither-pin-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"float-neither-pin\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

/// Which changed shape a case uses. The changed literal sits on line 3.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// `let _ = level; <lit>` as the whole tail.
    Tail,
    /// `0 => <lit>,` in the match that is the whole body.
    Arm,
}

fn lines(shape: Shape, width: &str, value: &str, pin: &str) -> Vec<String> {
    let body = match shape {
        Shape::Tail => vec!["    let _ = level;".to_string(), format!("    {value}")],
        Shape::Arm => vec![
            "    match level {".to_string(),
            format!("        0 => {value},"),
            "        _ => 1.0,".to_string(),
            "    }".to_string(),
        ],
    };
    let mut lines = vec![format!("pub fn rate(level: u32) -> {width} {{")];
    lines.extend(body);
    lines.extend(
        [
            "}",
            "#[cfg(test)]",
            "mod tests {",
            "    use super::*;",
            "    #[test]",
            "    fn it_works() {",
            &format!("        {pin}"),
            "    }",
            "}",
        ]
        .iter()
        .map(|line| line.to_string()),
    );
    lines
}

/// The class of the one finding on the changed line 3.
fn class_of(
    shape: Shape,
    width: &str,
    old: &str,
    new: &str,
    pin: &str,
) -> Result<ExposureClass, String> {
    let before = lines(shape, width, old, pin);
    let after = lines(shape, width, new, pin);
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
    let family = match shape {
        Shape::Tail => ProbeFamily::ReturnValue,
        Shape::Arm => ProbeFamily::MatchArm,
    };
    let mut on = findings
        .iter()
        .filter(|f| f.probe.family == family && f.probe.location.line == 3);
    match (on.next(), on.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "{shape:?} {old} to {new}, `{pin}`: premise: one {family:?} finding on line 3: {other:?} in {findings:?}"
        )),
    }
}

/// Each pin equals neither returned literal, so the test fails on both
/// versions.
#[test]
fn a_pin_of_a_float_neither_version_returns_is_not_exposed() -> Result<(), String> {
    for shape in [Shape::Tail, Shape::Arm] {
        for (width, old, new, pin) in [
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 7.25);"),
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 100.25);"),
            ("f64", "100.0", "100.5", "assert_eq!(7.25, rate(0));"),
            (
                "f64",
                "100.0",
                "100.5",
                "assert_eq!(super::rate(0), 1.005e3);",
            ),
            (
                "f64",
                "100.0",
                "100.5",
                "assert_eq!(rate(0), 7.25, \"rate\");",
            ),
            (
                "f64",
                "1_000.0",
                "1_000.5",
                "assert_eq!(rate(0), 1_000.25_f64);",
            ),
            ("f32", "100.1", "100.2", "assert_eq!(rate(0), 100.15);"),
        ] {
            let class = class_of(shape, width, old, new, pin)?;
            if class == ExposureClass::Exposed {
                return Err(format!(
                    "{shape:?} -> {width}, {old} to {new}, `{pin}`: reads exposed"
                ));
            }
        }
    }
    Ok(())
}

/// Controls: a pin of the new returned literal discriminates, whatever its
/// spelling, so it keeps the reading main gives it.
#[test]
fn a_pin_of_the_new_returned_float_stays_exposed() -> Result<(), String> {
    for shape in [Shape::Tail, Shape::Arm] {
        for (width, old, new, pin) in [
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 100.5);"),
            ("f64", "100.0", "100.5", "assert_eq!(100.5, rate(0));"),
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 100.50);"),
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 100.5f64);"),
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 1.005e2);"),
            ("f32", "100.1", "100.2", "assert_eq!(rate(0), 100.2);"),
            ("f32", "100.1", "100.2", "assert_eq!(rate(0), 100.2f32);"),
            // Equal to the new value only at `f32` precision.
            ("f32", "100.1", "100.2", "assert_eq!(rate(0), 100.2000001);"),
        ] {
            let class = class_of(shape, width, old, new, pin)?;
            if class != ExposureClass::Exposed {
                return Err(format!(
                    "{shape:?} -> {width}, {old} to {new}, `{pin}`: reads {class:?}"
                ));
            }
        }
    }
    Ok(())
}
