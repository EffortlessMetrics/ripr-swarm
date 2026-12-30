//! The direct-collection reading credits an assertion on the collection the
//! owner pushed into. A test local that only shares the owner parameter's
//! name is not that collection: the test must lend the asserted local with
//! `&mut` (#18861; RIPR-SPEC-0094).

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
        "ripr-direct-collection-binding-{}-{}",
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

const LIBRARY: &str = "pub fn add(v: &mut Vec<u32>, x: u32) {\n    v.push(x * 3);\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn add(v: &mut Vec<u32>, x: u32) {\n-    v.push(x * 2);\n+    v.push(x * 3);\n }\n";

fn classes_with(body: &str) -> Result<[ExposureClass; 2], String> {
    let test = format!("use chan::add;\n\n#[test]\nfn records() {{\n{body}\n}}\n");
    Ok([
        class_of(LIBRARY, DIFF, &test, ProbeFamily::SideEffect)?,
        class_of(LIBRARY, DIFF, &test, ProbeFamily::CallDeletion)?,
    ])
}

// The loan through an alias (`let r = &mut v; add(r, 2);`) is left out on
// purpose: #18524 reads a borrow that is not an argument of the owner call
// as one that may discard the owner's write and withholds the credit.
#[test]
fn an_assertion_on_the_lent_collection_is_credited() -> Result<(), String> {
    for body in [
        "    let mut v = Vec::new();\n    add(&mut v, 2);\n    assert_eq!(v, vec![6]);",
        "    let mut v = Vec::new();\n    add(& mut v, 2);\n    assert_eq!(v[0], 6);",
    ] {
        assert_eq!(
            classes_with(body)?,
            [ExposureClass::Exposed, ExposureClass::Exposed],
            "the test lends the asserted collection: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_same_named_local_the_test_never_lends_is_not_credited() -> Result<(), String> {
    for body in [
        // The #18861 shape: the owner writes `w`; `v` is a fresh literal.
        "    let mut w = Vec::new();\n    add(&mut w, 2);\n    let v = vec![4];\n    assert_eq!(v, vec![4]);",
        // The same with the count read a deleted push would change.
        "    let mut w = Vec::new();\n    add(&mut w, 2);\n    let v = vec![4];\n    assert_eq!(v.len(), 1);",
        // Lending appears only in a comment.
        "    let mut w = Vec::new();\n    add(&mut w, 2);\n    // add(&mut v, 2);\n    let v = vec![4];\n    assert_eq!(v, vec![4]);",
    ] {
        for class in classes_with(body)? {
            assert_ne!(
                class,
                ExposureClass::Exposed,
                "the asserted local is not the owner's collection: {body}"
            );
        }
    }
    Ok(())
}
