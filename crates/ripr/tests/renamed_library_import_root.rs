//! An integration test's `use NAME::Type;` names the analysed package's
//! library only when `NAME` is that library's crate name (#20017). Cargo
//! resolves an import root by extern crate name: with `[lib] name = "svlib"`
//! the package name `sv` is no crate name of the package, and a dev-dependency
//! keyed `sv` (`package = "other"`) binds it to another crate. In the issue's
//! repro, `other` lies outside the analysed root and has its own `Version`, so
//! the test calls `other::Version::check`, never the owner's private `dot`, and
//! `cargo test` passes on both versions of the edit.
//!
//! This fixture is analysed statically and never compiled. Its `other` crate
//! sits inside the root and stays empty, because a second `Version` in the
//! analysed root would refuse the relation for another reason, on main as
//! well. The test would then no longer separate the fix from main.
//!
//! The twin drops the rename (`[lib] name` and the dev-dependency) so `sv` is
//! the library again, and the receiver-method entry relates the test.

use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    if input.starts_with('.') {";
const NEW_LINE: &str = "    if input.starts_with(',') {";

const LIB: &str = "pub struct Version {
    pub major: u64,
}

impl Version {
    pub fn check(&self, text: &str) -> bool {
        dot(text)
    }
}

fn dot(input: &str) -> bool {
    if input.starts_with('.') {
        panic!(\"OWNER\");
    }
    false
}
";

const TEST: &str = "use sv::Version;

#[test]
fn test_check() {
    let v = Version { major: 1 };
    assert!(v.check(\".x\"));
}
";

const RENAMED: &str = "[package]
name = \"sv\"
version = \"0.0.0\"
edition = \"2021\"

[lib]
name = \"svlib\"

[dev-dependencies]
sv = { path = \"other\", package = \"other\" }

[workspace]
";

const PLAIN: &str = "[package]
name = \"sv\"
version = \"0.0.0\"
edition = \"2021\"

[workspace]
";

const OTHER_MANIFEST: &str = "[package]
name = \"other\"
version = \"0.0.0\"
edition = \"2021\"
";

struct TempRepo(PathBuf);

impl TempRepo {
    fn create(manifest: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-renamed-lib-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let lib = LIB.replace(OLD_LINE, NEW_LINE);
        let changed_line = lib
            .lines()
            .position(|line| line == NEW_LINE)
            .map(|index| index + 1)
            .ok_or("premise: the edited line is in src/lib.rs")?;
        for (relative, text) in [
            ("Cargo.toml", manifest),
            ("src/lib.rs", lib.as_str()),
            ("tests/t.rs", TEST),
            ("other/Cargo.toml", OTHER_MANIFEST),
            ("other/src/lib.rs", ""),
        ] {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
        }
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{changed_line},1 +{changed_line},1 @@
-{OLD_LINE}
+{NEW_LINE}
"
            ),
        )
        .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self(root))
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            base: None,
            diff_file: Some(self.0.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let findings: Vec<Finding> = output
            .findings
            .into_iter()
            .filter(|finding| {
                finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.ends_with("::dot"))
            })
            .collect();
        if findings.is_empty() {
            return Err("premise: the edited line yields a finding owned by dot".to_string());
        }
        Ok(findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn related(manifest: &str) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = TempRepo::create(manifest)?
        .findings()?
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

#[test]
fn the_package_name_of_a_renamed_library_names_another_crate() -> Result<(), String> {
    assert_eq!(
        related(PLAIN)?,
        ["test_check"],
        "premise: with the library named `sv`, the receiver-method entry relates the test"
    );
    assert_eq!(
        related(RENAMED)?,
        Vec::<String>::new(),
        "`use sv::Version` names the dev-dependency keyed `sv`, not the renamed library"
    );
    Ok(())
}
