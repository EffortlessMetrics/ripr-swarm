//! A changed push whose old and new payloads give one value at the tested
//! call is not observed by a contents assertion, wherever the test's vector
//! lives: a local with the owner parameter's name, or a field of a local
//! (#18863; RIPR-SPEC-0351). `x * 2` and `x + 2` both push 4 at `x = 2`.
//! Deleting the push still changes the contents, so that finding keeps its
//! credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// The class of the one changed-line finding of `family` when the workspace
/// holds `library`, the integration test file `test` and the change `diff`.
fn class_of(
    library: &str,
    diff: &str,
    test: &str,
    family: ProbeFamily,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-agreeing-pushed-payload-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", library),
        ("tests/records.rs", test),
        ("diff.patch", diff),
    ] {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == family);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err(format!("expected one {family:?} finding for:\n{test}"));
    };
    Ok(finding.class)
}

const LIBRARY: &str = "pub struct Bag(pub Vec<u32>);\npub fn add(v: &mut Vec<u32>, x: u32) {\n    v.push(x + 2);\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n pub struct Bag(pub Vec<u32>);\n pub fn add(v: &mut Vec<u32>, x: u32) {\n-    v.push(x * 2);\n+    v.push(x + 2);\n }\n";

/// The test sits in the library's own test module, the layout the
/// field-projection reading follows.
fn class_with(body: &str, family: ProbeFamily) -> Result<ExposureClass, String> {
    let library = format!(
        "{LIBRARY}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn records() {{\n{body}\n    }}\n}}\n"
    );
    class_of(&library, DIFF, "", family)
}

const SAME_NAME_AGREES: &str =
    "    let mut v = Vec::new();\n    add(&mut v, 2);\n    assert_eq!(v, vec![4]);";
const FIELD_AGREES: &str =
    "    let mut b = Bag(Vec::new());\n    add(&mut b.0, 2);\n    assert_eq!(b.0, vec![4]);";

#[test]
fn a_push_that_gives_one_value_at_the_tested_call_is_not_credited() -> Result<(), String> {
    for body in [SAME_NAME_AGREES, FIELD_AGREES] {
        assert_ne!(
            class_with(body, ProbeFamily::SideEffect)?,
            ExposureClass::Exposed,
            "both pushes give 4 at x = 2: {body}"
        );
        // Without the push the vector is empty, which the assertion sees.
        assert_eq!(
            class_with(body, ProbeFamily::CallDeletion)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_call_that_separates_the_pushes_is_credited() -> Result<(), String> {
    for body in [
        "    let mut v = Vec::new();\n    add(&mut v, 3);\n    assert_eq!(v, vec![5]);",
        "    let mut b = Bag(Vec::new());\n    add(&mut b.0, 3);\n    assert_eq!(b.0, vec![5]);",
    ] {
        assert_eq!(
            class_with(body, ProbeFamily::SideEffect)?,
            ExposureClass::Exposed,
            "x * 2 and x + 2 differ at x = 3: {body}"
        );
    }
    Ok(())
}
