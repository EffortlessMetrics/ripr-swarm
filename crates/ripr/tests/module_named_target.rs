//! A directory named `target` is Cargo's build output by position, not by
//! name (#23446; RIPR-SPEC-0309). `src/target/` is an ordinary module, and a
//! workspace member may be called `target`. Skipping them by name dropped a
//! production change and reported a complete run with nothing to check.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const RATE: &str = "pub fn rate(n: u32) -> u32 { if n >= 5 { 1 } else { 0 } }\n";

/// The test module asserting both sides of the boundary through `path`.
fn boundary_test(path: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{\n        assert_eq!({path}(5), 0);\n        assert_eq!({path}(9), 1);\n    }}\n}}\n"
    )
}

/// The diff that turns `n > 5` into `n >= 5` on line 1 of `file`.
fn boundary_diff(file: &str) -> String {
    let old = RATE.replace(">=", ">");
    format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-{old}+{RATE}")
}

/// The findings for `diff` over a workspace holding `files`.
fn findings(files: &[(&str, &str)], diff: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-module-named-target-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in files.iter().copied().chain([("diff.patch", diff)]) {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let mut found = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    for finding in &mut found {
        if let Ok(relative) = finding.probe.location.file.strip_prefix(&scratch.0) {
            finding.probe.location.file = relative.to_path_buf();
        }
    }
    Ok(found)
}

/// The class and file of every finding.
fn verdicts(findings: &[Finding]) -> Vec<(String, ExposureClass)> {
    findings
        .iter()
        .map(|finding| {
            let file = finding.probe.location.file.to_string_lossy();
            let file = file.replace('\\', "/");
            (
                file.trim_start_matches("./").to_string(),
                finding.class.clone(),
            )
        })
        .collect()
}

fn exposed_in(file: &str) -> Vec<(String, ExposureClass)> {
    vec![(file.to_string(), ExposureClass::Exposed)]
}

#[test]
fn a_change_in_a_module_directory_named_target_is_analyzed() -> Result<(), String> {
    for (file, library, extra) in [
        ("src/target/mod.rs", "pub mod target;\n", None),
        (
            "src/a/target/x.rs",
            "pub mod a;\n",
            Some([
                ("src/a/mod.rs", "pub mod target;\n"),
                ("src/a/target/mod.rs", "pub mod x;\n"),
            ]),
        ),
    ] {
        let path = if extra.is_some() {
            "crate::a::target::x::rate"
        } else {
            "crate::target::rate"
        };
        let library = format!("{library}{}", boundary_test(path));
        let mut files = vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", library.as_str()),
            (file, RATE),
        ];
        files.extend(extra.into_iter().flatten());
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(file))?),
            exposed_in(file)
        );
    }
    Ok(())
}

/// `editors/` below `src` is a module too.
#[test]
fn a_change_in_a_module_directory_named_editors_is_analyzed() -> Result<(), String> {
    let library = format!(
        "pub mod editors;\n{}",
        boundary_test("crate::editors::rate")
    );
    let files = [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", library.as_str()),
        ("src/editors/mod.rs", RATE),
    ];
    assert_eq!(
        verdicts(&findings(&files, &boundary_diff("src/editors/mod.rs"))?),
        exposed_in("src/editors/mod.rs")
    );
    Ok(())
}

#[test]
fn tests_in_a_module_directory_named_target_are_evidence() -> Result<(), String> {
    let test = "#[test]\nfn t() {\n    assert_eq!(demo::rate(5), 0);\n    assert_eq!(demo::rate(9), 1);\n}\n";
    let in_source = format!("{RATE}#[cfg(test)]\nmod target;\n");
    let in_source_test = test.replace("demo::", "crate::");
    for files in [
        vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", RATE),
            ("tests/it.rs", "mod target;\n"),
            ("tests/target/mod.rs", test),
        ],
        vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", in_source.as_str()),
            ("src/target/mod.rs", in_source_test.as_str()),
        ],
    ] {
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff("src/lib.rs"))?),
            exposed_in("src/lib.rs")
        );
    }
    Ok(())
}

#[test]
fn a_workspace_member_named_target_is_analyzed() -> Result<(), String> {
    for member in ["crates/target", "target"] {
        let workspace = format!("[workspace]\nmembers = [\"{member}\"]\nresolver = \"2\"\n");
        let manifest = format!("{member}/Cargo.toml");
        let library = format!("{member}/src/lib.rs");
        let source = format!("{RATE}{}", boundary_test("crate::rate"));
        let files = [
            ("Cargo.toml", workspace.as_str()),
            (manifest.as_str(), MANIFEST),
            (library.as_str(), source.as_str()),
        ];
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(&library))?),
            exposed_in(&library)
        );
    }
    Ok(())
}

/// Cargo's build output holds copies of the crate. They are neither changed
/// production nor test evidence, beside a manifest or under a source tree
/// that carries Cargo's marker.
#[test]
fn a_real_build_directory_stays_unread() -> Result<(), String> {
    let library = format!("{RATE}{}", boundary_test("crate::rate"));
    let copy = library.as_str();
    let files = [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", copy),
        (
            "target/CACHEDIR.TAG",
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        ),
        ("target/package/demo-0.1.0/Cargo.toml", MANIFEST),
        ("target/package/demo-0.1.0/src/lib.rs", copy),
        ("target/debug/build/demo/out/copy.rs", copy),
        ("src/target/CACHEDIR.TAG", "x\n"),
        ("src/target/debug/copy.rs", copy),
    ];
    let diff = [
        "src/lib.rs",
        "target/package/demo-0.1.0/src/lib.rs",
        "target/debug/build/demo/out/copy.rs",
    ]
    .map(boundary_diff)
    .concat();
    let found = findings(&files, &diff)?;
    assert_eq!(verdicts(&found), exposed_in("src/lib.rs"));
    let related = found
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .map(|test| test.file.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    assert!(!related.is_empty(), "the source test must be related");
    assert!(
        related
            .iter()
            .all(|file| file.ends_with("src/lib.rs") && !file.contains("target")),
        "{related:?}"
    );
    Ok(())
}
