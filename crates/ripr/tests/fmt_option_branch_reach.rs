//! #20090: a line of a `Display::fmt` body that runs only when the caller
//! asked for a formatter option (the `else` of `if f.width().is_none()`) is
//! not run by a test whose format strings set none. Formatting the value with
//! a width (`{:20}`) runs it and keeps the reach.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `src/lib.rs` after the change: `+ self.pre.len()` became `- self.pre.len()`
/// in the width-only branch of `fmt`.
const LIB: &str = "use std::fmt;

pub struct Version {
    pub major: u64,
    pub pre: String,
}

impl Version {
    pub fn new(major: u64) -> Self {
        Version { major, pre: String::new() }
    }
}

fn digits(n: u64) -> usize {
    n.to_string().len()
}

fn pad(f: &mut fmt::Formatter, len: usize, major: u64) -> fmt::Result {
    let fill = f.width().unwrap_or(0).saturating_sub(len);
    write!(f, \"{}{}\", major, \" \".repeat(fill))
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        if formatter.width().is_none() {
            write!(formatter, \"{}{}\", self.major, self.pre)
        } else {
            let len = digits(self.major)
                - self.pre.len();
            pad(formatter, len, self.major)
        }
    }
}
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -26,7 +26,7 @@ impl fmt::Display for Version {
             write!(formatter, \"{}{}\", self.major, self.pre)
         } else {
             let len = digits(self.major)
-                + self.pre.len();
+                - self.pre.len();
             pad(formatter, len, self.major)
         }
     }
";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn repo(test: &str) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-fmt-option-branch-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // The guard owns the directory before anything is written, so a failed
    // setup still removes it.
    let repo = TempRepo { root };
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = repo.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", LIB)?;
    write(
        "tests/t.rs",
        &format!("use pkg::Version;\n\n#[test]\nfn test_align() {{\n{test}}}\n"),
    )?;
    write("diff.patch", DIFF)?;
    Ok(repo)
}

fn changed_line_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("self.pre.len()"))
        .ok_or_else(|| "premise: the changed line yields a finding".to_string())
        .and_then(|finding| {
            // The hunk must place the probe on the changed source line.
            let changed_line = LIB
                .lines()
                .position(|line| line.trim() == "- self.pre.len();")
                .map(|index| index + 1);
            if Some(finding.probe.location.line) == changed_line {
                Ok(finding)
            } else {
                Err(format!(
                    "premise: probe on line {} but the change is on line {changed_line:?}",
                    finding.probe.location.line
                ))
            }
        })
}

#[test]
fn formatting_without_a_width_does_not_reach_the_width_branch() -> Result<(), String> {
    // `cargo test` passes on both versions: no width, so the line never runs.
    let finding = changed_line_finding(&repo(
        "    let version = Version::new(123);\n    assert_eq!(\"123\", format!(\"{}\", version));\n",
    )?)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.related_tests
    );
    assert!(
        finding
            .related_tests
            .iter()
            .all(|test| test.name != "test_align" || test.oracle.is_none()),
        "{:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn formatting_with_a_width_still_reaches_the_width_branch() -> Result<(), String> {
    // Control: `{:6}` runs the branch, and the padded output changes.
    let finding = changed_line_finding(&repo(
        "    let version = Version::new(123);\n    assert_eq!(\"123   \", format!(\"{:6}\", version));\n",
    )?)?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "test_align"),
        "{:?}",
        finding.related_tests
    );
    Ok(())
}
