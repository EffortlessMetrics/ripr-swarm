//! #21601: two member crates that each change a function of the same name
//! lost the credit each change gets alone. A test names one crate, so the
//! other crate's function is not what it calls.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RATES: &str = "pub fn scale(n: u32) -> u32 {\n    n * 5\n}\n";
const HUNK: &str = "@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
/// A test of `bb` that does not notice its change.
const LOOSE: &str =
    "use bb::rates::scale;\n\n#[test]\nfn loose() {\n    assert!(scale(2) > 1);\n}\n";

/// Whether the change to `scale` in `aa` reads `exposed`, in a diff that
/// changes `scale` in each of `changed`. `aa` depends on `bb`.
fn exposed(changed: &[&str], library: &str, test: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-same-name-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest = |name: &str, more: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{more}")
    };
    let diff: String = changed
        .iter()
        .map(|name| {
            let path = format!("{name}/src/rates.rs");
            format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{HUNK}")
        })
        .collect();
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"aa\", \"bb\"]\nresolver = \"2\"\n",
        ),
        (
            "aa/Cargo.toml",
            &manifest("aa", "\n[dependencies]\nbb = { path = \"../bb\" }\n"),
        ),
        ("aa/src/lib.rs", library),
        ("aa/src/rates.rs", RATES),
        ("aa/tests/it.rs", test),
        ("bb/Cargo.toml", &manifest("bb", "")),
        ("bb/src/lib.rs", "pub mod rates;\n"),
        ("bb/src/rates.rs", RATES),
        ("bb/tests/it.rs", LOOSE),
        ("diff.patch", &diff),
    ] {
        let path = scratch.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    let classes: Vec<ExposureClass> = findings
        .into_iter()
        .filter(|finding| {
            let file = finding.probe.location.file.to_string_lossy();
            file.replace('\\', "/").contains("aa/src/rates.rs")
        })
        .map(|finding| finding.class)
        .collect();
    if classes.is_empty() {
        return Err("no finding in aa".to_string());
    }
    Ok(classes.contains(&ExposureClass::Exposed))
}

/// The class does not depend on what else the diff changes.
#[test]
fn a_change_beside_a_namesake_of_another_package_keeps_its_credit() -> Result<(), String> {
    let plain = "pub mod rates;\n";
    let both = "pub mod rates;\npub use bb::rates::scale;\n";
    for (library, import, call, credited) in [
        (plain, "use aa::rates::scale;", "scale(2)", true),
        // Each of these runs the function of `bb`.
        (plain, "use bb::rates::scale;", "scale(2)", false),
        (plain, "", "bb::rates::scale(2)", false),
        (both, "use aa::scale;", "scale(2)", false),
        (both, "use aa::*;", "scale(2)", false),
    ] {
        let test = format!("{import}\n\n#[test]\nfn pins() {{\n    assert_eq!({call}, 10);\n}}\n");
        for changed in [&["aa"][..], &["aa", "bb"]] {
            assert_eq!(
                exposed(changed, library, &test)?,
                credited,
                "{changed:?} {library}{test}"
            );
        }
    }
    Ok(())
}
