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

/// The class of the one `family` finding on new-side `line` of `lib`, with
/// `patch` as the diff.
fn class_on(
    lib: &str,
    patch: &str,
    family: ProbeFamily,
    line: usize,
) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(lib, patch)?;
    let findings = repo.findings()?;
    let mut on = findings
        .iter()
        // A removed line's finding sits on the new-side line beside it.
        .filter(|f| f.base_line.is_none())
        .filter(|f| f.probe.family == family && f.probe.location.line == line);
    match (on.next(), on.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one {family:?} finding on line {line}: {other:?} in {findings:?}"
        )),
    }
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
    let family = match shape {
        Shape::Tail => ProbeFamily::ReturnValue,
        Shape::Arm => ProbeFamily::MatchArm,
    };
    class_on(&(after.join("\n") + "\n"), &patch, family, 3)
        .map_err(|error| format!("{shape:?} {old} to {new}, `{pin}`: {error}"))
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
            ("f64", "100.0", "100.5", "assert_eq!(rate(0), 1.005e3);"),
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

const TESTS: &str = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_works() {\n        PIN\n    }\n}\n";

/// #20124 review: the diff also removes an earlier exit that returned the
/// pinned value, so the test passes before the change and fails after it.
/// The changed tail was not the old owner's only exit.
#[test]
fn a_removed_earlier_exit_keeps_the_tail_pin() -> Result<(), String> {
    let tests = TESTS.replace("PIN", "assert_eq!(rate(1), 7.25);");
    let lib =
        format!("pub fn rate(level: u32) -> f64 {{\n    let _ = level;\n    100.5\n}}\n{tests}");
    let patch = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,6 +1,4 @@\n pub fn rate(level: u32) -> f64 {\n     let _ = level;\n-    if level > 0 {\n-        return 7.25;\n-    }\n-    100.0\n+    100.5\n }\n";
    let class = class_on(&lib, patch, ProbeFamily::ReturnValue, 3)?;
    if class != ExposureClass::Exposed {
        return Err(format!("removed early exit: reads {class:?}"));
    }
    Ok(())
}

/// #20124 review: another arm calls the owner again and reaches the changed
/// arm, so a pin of neither literal (`101.0`) still tells the versions apart.
#[test]
fn a_recursive_arm_keeps_its_pin() -> Result<(), String> {
    let tests = TESTS.replace("PIN", "assert_eq!(rate(T::Next, T::Base), 101.0);");
    let body = |value: &str| {
        format!(
            "#[derive(Clone, Copy)]\npub enum T {{\n    Base,\n    Next,\n}}\npub fn rate(t: T, _o: T) -> f64 {{\n    match t {{\n        T::Base => {value},\n        T::Next => rate(T::Base, t) + 1.0,\n    }}\n}}\n"
        )
    };
    let lib = format!("{}{tests}", body("100.5"));
    let patch = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,7 +5,7 @@\n }\n pub fn rate(t: T, _o: T) -> f64 {\n     match t {\n-        T::Base => 100.0,\n+        T::Base => 100.5,\n         T::Next => rate(T::Base, t) + 1.0,\n     }\n }\n";
    let class = class_on(&lib, patch, ProbeFamily::MatchArm, 8)?;
    if class != ExposureClass::Exposed {
        return Err(format!("recursive arm: reads {class:?}"));
    }
    Ok(())
}

/// #20124 review: the pinned call names another function of the owner's
/// name (a module wrapper, or a test-local `fn` shadowing the owner) that
/// doubles the owner's result, so `200.0` passes before the change and fails
/// after it.
#[test]
fn a_same_named_wrapper_keeps_the_arm_pin() -> Result<(), String> {
    let owner = |value: &str| {
        format!(
            "#[derive(Clone, Copy)]\npub enum T {{\n    Base,\n    Next,\n}}\npub fn rate(t: T) -> f64 {{\n    match t {{\n        T::Base => {value},\n        T::Next => 1.0,\n    }}\n}}\n"
        )
    };
    let patch = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,7 +5,7 @@\n }\n pub fn rate(t: T) -> f64 {\n     match t {\n-        T::Base => 100.0,\n+        T::Base => 100.5,\n         T::Next => 1.0,\n     }\n }\n";
    for (name, extra, pin, want) in [
        (
            "module wrapper",
            "pub mod dbl {\n    pub fn rate(t: super::T) -> f64 {\n        super::rate(t) * 2.0\n    }\n}\n",
            "assert_eq!(rate(T::Next), 1.0);\n        assert_eq!(dbl::rate(T::Base), 200.0);",
            ExposureClass::Exposed,
        ),
        (
            "test-local shadow",
            "",
            "fn rate(t: T) -> f64 {\n            super::rate(t) * 2.0\n        }\n        assert_eq!(rate(T::Base), 200.0);",
            // #17712: under-credit from the joined sink-identity gate; main
            // reads `exposed`. The bare name is the test's own function, so
            // no route ties the compared call to the owner.
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let lib = format!("{}{extra}{}", owner("100.5"), TESTS.replace("PIN", pin));
        let class = class_on(&lib, patch, ProbeFamily::MatchArm, 8)?;
        if class != want {
            return Err(format!("{name}: reads {class:?}"));
        }
    }
    Ok(())
}
