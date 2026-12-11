//! A flat bin target's sibling modules keep their own identity (#19001).
//!
//! With `[[bin]] path = "src/bin/cli.rs"` the bin's `mod pricing;` resolves to
//! `src/bin/pricing.rs`, so module paths are relative to `src/bin/`. A test
//! that calls `crate::other::owner(100)` reaches `other::owner`, not the
//! changed `pricing::owner`; it must not relate as a direct owner call nor
//! bind its input to the changed owner, exactly as in the library crate.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";

fn diff(file: &str) -> String {
    format!(
        "diff --git a/{file} b/{file}\nindex 1111111..2222222 100644\n--- a/{file}\n+++ b/{file}\n@@ -1,4 +1,4 @@\n pub fn owner(amount: i32) -> i32 {{\n-    if amount > 100 {{\n+    if amount >= 100 {{\n         amount - 10\n     }} else {{\n"
    )
}

struct Scratch {
    root: PathBuf,
    /// The changed file, which the one predicate finding must name.
    changed: String,
}

impl Scratch {
    fn create(manifest_extra: &str, files: &[(&str, &str)], changed: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-flat-bin-identity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let this = Self {
            root,
            changed: changed.to_string(),
        };
        let write = |relative: &str, text: &str| -> Result<(), String> {
            let path = this.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} parent failed: {error}"))?;
            }
            std::fs::write(&path, text).map_err(|error| format!("write {relative} failed: {error}"))
        };
        write(
            "Cargo.toml",
            &format!(
                "[package]\nname = \"flatbin\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{manifest_extra}\n[workspace]\n"
            ),
        )?;
        for (relative, text) in files {
            write(relative, text)?;
        }
        write("diff.patch", &diff(changed))?;
        Ok(this)
    }

    fn finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let changed = self.changed.clone();
        let mut found = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.location.line == 2
                && finding.probe.location.file.ends_with(&changed)
        });
        match (found.next(), found.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding, got {other:?}"
            )),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn test_source(path: &str) -> String {
    format!(
        "mod pricing;\nmod other;\n#[test]\nfn t() {{\n    assert_eq!({path}(100), 90);\n}}\nfn main() {{}}\n"
    )
}

fn direct_related(finding: &Finding) -> bool {
    finding
        .related_tests
        .iter()
        .any(|related| related.relation_reason == Some(RelationReason::DirectOwnerCall))
}

fn binds_input_100(finding: &Finding) -> bool {
    finding
        .activation
        .observed_values
        .iter()
        .any(|fact| fact.value.contains("100"))
}

const FLAT_BIN: &str = "\n[[bin]]\nname = \"cli\"\npath = \"src/bin/cli.rs\"\n";
const NO_AUTO: &str = "autobins = false\n";

fn flat_bin(path: &str) -> Result<Scratch, String> {
    Scratch::create(
        &format!("{NO_AUTO}{FLAT_BIN}"),
        &[
            ("src/bin/cli.rs", &test_source(path)),
            ("src/bin/pricing.rs", OWNER),
            ("src/bin/other.rs", OWNER),
        ],
        "src/bin/pricing.rs",
    )
}

#[test]
fn flat_bin_sibling_module_call_is_not_a_direct_owner_call() -> Result<(), String> {
    let finding = flat_bin("crate::other::owner")?.finding()?;
    assert!(!direct_related(&finding), "{finding:#?}");
    assert!(!binds_input_100(&finding), "{finding:#?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:#?}");
    Ok(())
}

#[test]
fn flat_bin_own_module_call_stays_a_direct_owner_call() -> Result<(), String> {
    let finding = flat_bin("crate::pricing::owner")?.finding()?;
    assert!(direct_related(&finding), "{finding:#?}");
    assert!(binds_input_100(&finding), "{finding:#?}");
    Ok(())
}

#[test]
fn library_sibling_module_call_is_refused() -> Result<(), String> {
    let finding = Scratch::create(
        "",
        &[
            ("src/lib.rs", &test_source("crate::other::owner")),
            ("src/pricing.rs", OWNER),
            ("src/other.rs", OWNER),
        ],
        "src/pricing.rs",
    )?
    .finding()?;
    assert!(!direct_related(&finding), "{finding:#?}");
    assert!(!binds_input_100(&finding), "{finding:#?}");
    Ok(())
}

#[test]
fn default_main_sibling_module_call_is_refused_and_own_is_kept() -> Result<(), String> {
    let make = |path: &str| {
        Scratch::create(
            "",
            &[
                ("src/main.rs", &test_source(path)),
                ("src/pricing.rs", OWNER),
                ("src/other.rs", OWNER),
            ],
            "src/pricing.rs",
        )
    };
    let refused = make("crate::other::owner")?.finding()?;
    assert!(!direct_related(&refused), "{refused:#?}");
    assert!(!binds_input_100(&refused), "{refused:#?}");
    let kept = make("crate::pricing::owner")?.finding()?;
    assert!(direct_related(&kept), "{kept:#?}");
    Ok(())
}

#[test]
fn multi_file_bin_directory_sibling_module_call_is_refused() -> Result<(), String> {
    let make = |path: &str| {
        Scratch::create(
            &format!("{NO_AUTO}\n[[bin]]\nname = \"cli\"\npath = \"src/bin/cli/main.rs\"\n"),
            &[
                ("src/bin/cli/main.rs", &test_source(path)),
                ("src/bin/cli/pricing.rs", OWNER),
                ("src/bin/cli/other.rs", OWNER),
            ],
            "src/bin/cli/pricing.rs",
        )
    };
    let refused = make("crate::other::owner")?.finding()?;
    assert!(!direct_related(&refused), "{refused:#?}");
    assert!(!binds_input_100(&refused), "{refused:#?}");
    let kept = make("crate::pricing::owner")?.finding()?;
    assert!(direct_related(&kept), "{kept:#?}");
    Ok(())
}

/// Scratch files as (root-relative path, text).
type Files = Vec<(&'static str, String)>;

/// Each guard keeps the earlier reading (the sibling call stays related as a
/// direct owner call, as on main) instead of placing the file under `cli`:
/// Cargo's own bin discovery on, a second root mounting the file with a plain
/// `mod`, a second root remapping it with `#[path]`, and a `[[bin]]` named for
/// the file with an inferred path. Each differs from the placed `flat_bin`
/// fixture by that one condition.
#[test]
fn ambiguous_flat_bin_layouts_keep_the_earlier_reading() -> Result<(), String> {
    let files = |cli: &str| -> Files {
        vec![
            ("src/bin/cli.rs", cli.to_string()),
            ("src/bin/pricing.rs", OWNER.to_string()),
            ("src/bin/other.rs", OWNER.to_string()),
        ]
    };
    let sibling = test_source("crate::other::owner");
    let second_root = "mod pricing;\nfn main() {}\n";
    let remapped_root = "#[path = \"pricing.rs\"]\nmod pricing;\nfn main() {}\n";
    let cases: Vec<(&str, String, Files)> = vec![
        ("autobins on", FLAT_BIN.to_string(), files(&sibling)),
        (
            "second root mounting the file",
            format!("{NO_AUTO}{FLAT_BIN}\n[[bin]]\nname = \"two\"\npath = \"src/bin/two.rs\"\n"),
            {
                let mut all = files(&sibling);
                all.push(("src/bin/two.rs", second_root.to_string()));
                all
            },
        ),
        (
            "second root remapping the file with #[path]",
            format!("{NO_AUTO}{FLAT_BIN}\n[[bin]]\nname = \"two\"\npath = \"src/bin/two.rs\"\n"),
            {
                let mut all = files(&sibling);
                all.push(("src/bin/two.rs", remapped_root.to_string()));
                all
            },
        ),
        (
            "bin named for the file with an inferred path",
            format!("{NO_AUTO}{FLAT_BIN}\n[[bin]]\nname = \"pricing\"\n"),
            files(&sibling),
        ),
    ];
    for (case, manifest, files) in cases {
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        let finding = Scratch::create(&manifest, &borrowed, "src/bin/pricing.rs")?.finding()?;
        assert!(
            direct_related(&finding),
            "{case}: earlier reading kept: {finding:#?}"
        );
    }
    Ok(())
}
