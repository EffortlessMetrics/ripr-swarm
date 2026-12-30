#![cfg(not(ripr_lib_test_skip = "analysis::classify::early_exit_format_literal_brace_tests"))]
//! #22340: braces in a compared string literal must not read as a whole-object
//! equality, and an early exit whose `format!` template uses escaped braces
//! must not let a `call_deletion` row on a later unreachable line read
//! `exposed` for `own(true)`.

use crate::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo {
    root: PathBuf,
}

enum PinTests {
    TrueOnly,
    FalseOnly,
    Both,
}

impl Repo {
    fn with_early_exit(
        template: &str,
        expected_true: &str,
        expected_false: &str,
        pins: PinTests,
    ) -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-early-exit-format-brace-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"own\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        let base = format!(
            "pub fn own(x: bool) -> String {{\n    if x {{\n        return format!(\"{template}\", \"a\");\n    }}\n    String::new()\n}}\n"
        );
        let head = base.replace("String::new()", "format!(\"é{0}-\", x)");
        let true_test = match pins {
            PinTests::FalseOnly => String::new(),
            PinTests::TrueOnly | PinTests::Both => format!(
                "\n    #[test]\n    fn pins_true() {{ assert_eq!(own(true), {expected_true}); }}"
            ),
        };
        let false_test = match pins {
            PinTests::TrueOnly => String::new(),
            PinTests::FalseOnly | PinTests::Both => format!(
                "\n    #[test]\n    fn pins_false() {{ assert_eq!(own(false), {expected_false}); }}"
            ),
        };
        let tests =
            format!("#[cfg(test)]\nmod tests {{\n    use super::*;{true_test}{false_test}\n}}\n");
        let after = format!("{head}{tests}");
        let before = format!("{base}{tests}");
        let changed_line = head
            .lines()
            .enumerate()
            .find_map(|(index, line)| line.contains("format!(\"é").then_some(index + 1))
            .ok_or("premise: the changed tail line exists")?;
        let old_line = base
            .lines()
            .nth(changed_line - 1)
            .ok_or("premise: the baseline tail line exists")?;
        let new_line = head
            .lines()
            .nth(changed_line - 1)
            .ok_or("premise: the head tail line exists")?;
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{changed_line},1 +{changed_line},1 @@\n-{old_line}\n+{new_line}\n"
        );
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), after).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        let _before = before;
        Ok(Self { root })
    }

    fn findings_on_changed_line(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let changed_line = std::fs::read_to_string(self.root.join("src/lib.rs"))
            .map_err(|error| error.to_string())?
            .lines()
            .enumerate()
            .find_map(|(index, line)| line.contains("format!(\"é").then_some(index + 1))
            .ok_or("premise: changed line")?;
        Ok(output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.location.line == changed_line)
            .collect())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn class(rows: &[Finding], family: ProbeFamily) -> Result<ExposureClass, String> {
    let mut matched = rows.iter().filter(|finding| finding.probe.family == family);
    match (matched.next(), matched.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one {family:?} row on the changed line, got {other:?}"
        )),
    }
}

#[test]
fn exact_issue_repro_call_deletion_stays_weak_on_own_true() -> Result<(), String> {
    let repo = Repo::with_early_exit("_{}{{}}", "\"_a{}\"", "\"éfalse-\"", PinTests::TrueOnly)?;
    assert_eq!(
        class(&repo.findings_on_changed_line()?, ProbeFamily::CallDeletion)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class(&repo.findings_on_changed_line()?, ProbeFamily::ReturnValue)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn positive_control_own_false_still_reaches_and_relates_the_changed_tail() -> Result<(), String> {
    // `own(false)` separates the versions on the changed tail; fixing #22340
    // must not demote that reached row to `no_static_path` or drop `pins_false`
    // from the deletion finding.
    let repo = Repo::with_early_exit("_{}{{}}", "\"_a{}\"", "\"éfalse-\"", PinTests::FalseOnly)?;
    let rows = repo.findings_on_changed_line()?;
    for family in [ProbeFamily::CallDeletion, ProbeFamily::ReturnValue] {
        let finding = rows
            .iter()
            .find(|finding| finding.probe.family == family)
            .ok_or(format!("premise: {family:?} on the changed tail"))?;
        if finding.class == ExposureClass::NoStaticPath {
            return Err(format!(
                "pins_false must relate to the changed {family:?} row"
            ));
        }
        if !finding
            .related_tests
            .iter()
            .any(|related| related.name == "pins_false")
        {
            return Err(format!("expected pins_false related to {family:?}"));
        }
    }
    Ok(())
}

#[test]
fn escaped_brace_format_templates_keep_early_exit_call_deletion_weak() -> Result<(), String> {
    let cases = [
        ("_{}{{}}", "\"_a{}\""),
        ("pre{{}}post", "\"pre{}post\""),
        ("_{} {{}} tail", "\"_a {} tail\""),
        ("l{{r}}", "\"l{}r\""),
        ("{0}-{{}}", "\"a-{}\""),
    ];
    for (template, expected_true) in cases {
        let repo =
            Repo::with_early_exit(template, expected_true, "\"éfalse-\"", PinTests::TrueOnly)?;
        let deletion = class(&repo.findings_on_changed_line()?, ProbeFamily::CallDeletion)?;
        if deletion != ExposureClass::WeaklyExposed {
            return Err(format!(
                "template {template:?}: call_deletion on the unreachable line must stay weakly_exposed for pins_true, got {deletion:?}"
            ));
        }
    }
    Ok(())
}
