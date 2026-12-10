//! #17463: a changed arm of a one-line tail `if` whose new value is a name
//! that repeats on the line (`if v > top { top } else { v }` ->
//! `if v > top { v } else { v }`) read `propagation_unknown`, though the same
//! edit with each arm on a line of its own is `exposed` when a test pins the
//! changed arm. The probe now carries the changed arm's column, so the
//! returned-name sink and the owner pin's old-line rebuild read that arm.
//! A test that only reaches the other arm stays below `exposed`.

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
            "ripr-inline-arm-repeated-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"pkg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        repo.write("src/lib.rs", lib)?;
        repo.write("diff.patch", patch)?;
        Ok(repo)
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
        }
        std::fs::write(&path, content)
            .map_err(|error| format!("write {} failed: {error}", path.display()))
    }

    fn arm_findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output
            .findings
            .into_iter()
            .filter(|finding| {
                finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
            })
            .collect())
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn lib(line: &str, call: &str, want: u32) -> String {
    format!(
        "pub fn clamp(v: u32, top: u32) -> u32 {{\n{line}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        assert_eq!({call}, {want});\n    }}\n}}\n"
    )
}

fn patch(old: &str, new: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn clamp(v: u32, top: u32) -> u32 {{\n-{old}\n+{new}\n }}\n"
    )
}

const BASE: &str = "    if v > top { top } else { v }";
const THEN_EDIT: &str = "    if v > top { v } else { v }";
const ELSE_EDIT: &str = "    if v > top { top } else { top }";

/// The one arm finding, after checking the probe sits at `column`.
fn arm(new_line: &str, call: &str, want: u32, column: usize) -> Result<Finding, String> {
    let repo = TempRepo::create(&lib(new_line, call, want), &patch(BASE, new_line))?;
    let found = repo.arm_findings()?;
    let [finding] = found.as_slice() else {
        return Err(format!(
            "premise: one return-value arm finding, got {found:?}"
        ));
    };
    if finding.probe.location.column != column {
        return Err(format!(
            "premise: the arm probe sits at column {column}: {:?}",
            finding.probe.location
        ));
    }
    Ok(finding.clone())
}

#[test]
fn a_pin_on_the_changed_arm_is_exposed() -> Result<(), String> {
    for (new_line, call, want, column) in [
        (THEN_EDIT, "clamp(10, 5)", 5, 18),
        (ELSE_EDIT, "clamp(3, 5)", 3, 31),
    ] {
        let finding = arm(new_line, call, want, column)?;
        if finding.class != ExposureClass::Exposed {
            return Err(format!("{new_line} / {call}: must be exposed: {finding:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_pin_on_the_other_arm_is_not_credited() -> Result<(), String> {
    for (new_line, call, want, column) in [
        (THEN_EDIT, "clamp(3, 5)", 3, 18),
        (ELSE_EDIT, "clamp(10, 5)", 5, 31),
    ] {
        let finding = arm(new_line, call, want, column)?;
        if finding.class == ExposureClass::Exposed {
            return Err(format!(
                "{new_line} / {call}: must not be credited: {finding:?}"
            ));
        }
    }
    Ok(())
}
