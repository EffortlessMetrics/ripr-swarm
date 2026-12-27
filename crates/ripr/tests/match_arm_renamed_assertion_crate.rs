//! #5429: a dependency renamed onto another package (`pretty_assertions = {
//! package = "fake-assertions", .. }`) may export an `assert_eq!` that checks
//! nothing. A changed match arm pinned through that macro used to read
//! `exposed`, because the match-arm reading never asked whether `assert_eq!`
//! was the standard macro or a verified drop-in.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(dependency: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-match-arm-renamed-assertion-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(repo.root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            format!(
                "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dev-dependencies]\n{dependency}\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), LIB).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("tests/arm.rs"), test).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), PATCH).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LIB: &str =
    "pub fn m(x: i32) -> i32 {\n    match x {\n        1 => 10,\n        _ => 0,\n    }\n}\n";

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,6 +1,6 @@
 pub fn m(x: i32) -> i32 {
     match x {
-        1 => 11,
+        1 => 10,
         _ => 0,
     }
 }
";

const RENAMED: &str = "pretty_assertions = { package = \"fake-assertions\", path = \"../fake\" }";
const RENAMED_SIMILAR: &str =
    "similar_asserts = { package = \"fake-assertions\", path = \"../fake\" }";
const REGISTRY: &str = "pretty_assertions = \"1\"";

/// The class of the changed match arm (every finding on its line) under the given dependency and test file.
fn arm_class(dependency: &str, test: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(dependency, test)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let arms: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family == ProbeFamily::MatchArm && finding.probe.location.line == 3
        })
        .collect();
    // The arm's pattern and its value are separate findings on the line; the
    // reading under test must agree for both.
    match arms.split_first() {
        Some((first, rest)) if rest.iter().all(|arm| arm.class == first.class) => {
            Ok(first.class.clone())
        }
        _ => Err(format!(
            "{test}: changed match arms {:?}",
            arms.iter().map(|arm| &arm.class).collect::<Vec<_>>()
        )),
    }
}

const IMPORTED: &str =
    "use pretty_assertions::assert_eq;\n\n#[test]\nfn one() {\n    assert_eq!(app::m(1), 10);\n}\n";
const PATH_FORM: &str =
    "#[test]\nfn one() {\n    pretty_assertions::assert_eq!(app::m(1), 10);\n}\n";

#[test]
fn a_renamed_assertion_crate_does_not_expose_the_changed_arm() -> Result<(), String> {
    for (dependency, test) in [
        (RENAMED, IMPORTED),
        (RENAMED, PATH_FORM),
        (
            RENAMED_SIMILAR,
            "use similar_asserts::assert_eq;\n\n#[test]\nfn one() {\n    assert_eq!(app::m(1), 10);\n}\n",
        ),
        (
            RENAMED_SIMILAR,
            "#[test]\nfn one() {\n    similar_asserts::assert_eq!(app::m(1), 10);\n}\n",
        ),
    ] {
        let class = arm_class(dependency, test)?;
        assert_ne!(class, ExposureClass::Exposed, "{dependency} / {test}");
        assert_ne!(class, ExposureClass::WeaklyExposed, "{dependency} / {test}");
    }
    // The import form names the unsettled binding as the reason.
    assert_eq!(arm_class(RENAMED, IMPORTED)?, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn the_standard_macro_and_the_verified_drop_in_keep_exposing_the_arm() -> Result<(), String> {
    for (dependency, test) in [
        (
            "",
            "#[test]\nfn one() {\n    assert_eq!(app::m(1), 10);\n}\n",
        ),
        (
            "",
            "#[test]\nfn one() {\n    std::assert_eq!(app::m(1), 10);\n}\n",
        ),
        (REGISTRY, IMPORTED),
        (REGISTRY, PATH_FORM),
        // A rooted standard macro under the renamed crate stays standard.
        (
            RENAMED,
            "#[test]\nfn one() {\n    std::assert_eq!(app::m(1), 10);\n}\n",
        ),
    ] {
        assert_eq!(
            arm_class(dependency, test)?,
            ExposureClass::Exposed,
            "{dependency} / {test}"
        );
    }
    Ok(())
}
