//! `use super::*;` written inside a `#[test]` body (#20503), the shape
//! `ripr agent stub` writes. It hid the test's method call, so ripr reported
//! "No test is seen calling" while naming that test. The glob is read like the
//! module-level one only where it cannot respell the owner's type; every other
//! body import keeps the receiver unestablished.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub struct Set {
    len: usize,
}

impl Set {
    pub fn empty() -> Set {
        Set { len: 0 }
    }
    pub fn is_empty(&self) -> bool {
        self.len != 0
    }
}
";

/// A second type with the owner's method, never the changed one.
const RIVAL: &str = "pub mod other {
    pub struct Set;
    impl Set {
        pub fn empty() -> Set {
            Set
        }
        pub fn is_empty(&self) -> bool {
            true
        }
    }
}
";

const GLOB: &str = "        use super::*;\n";
const CALL: &str = "        assert_eq!(subject.is_empty(), true);\n";
const TYPED: &str = "        let subject: Set = Set::empty();\n";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The findings of the changed `is_empty` line for one library file.
fn findings(lib: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-body-parent-glob-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let io = |error: std::io::Error| format!("write the repo: {error}");
    std::fs::create_dir_all(repo.0.join("src")).map_err(io)?;
    std::fs::write(
        repo.0.join("Cargo.toml"),
        "[package]\nname = \"c\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(io)?;
    std::fs::write(repo.0.join("src/lib.rs"), lib).map_err(io)?;
    let line = lib
        .lines()
        .position(|line| line == "        self.len != 0")
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in lib.rs")?;
    std::fs::write(
        repo.0.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        self.len == 0\n+        self.len != 0\n"
        ),
    )
    .map_err(io)?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    Ok(findings)
}

/// `before` sits at the file root, `module` in `mod tests`, `body` in the test.
fn lib(before: &str, module: &str, body: &str) -> String {
    format!(
        "{OWNER}{before}\n#[cfg(test)]\nmod tests {{\n{module}    #[test]\n    fn t() {{\n{body}    }}\n}}\n"
    )
}

fn calls_owner(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        !finding
            .ripr
            .reach
            .summary
            .starts_with("No test is seen calling")
    })
}

#[test]
fn a_body_parent_glob_keeps_an_exact_assertion_credited() -> Result<(), String> {
    for body in [
        format!("{GLOB}{TYPED}{CALL}"),
        format!("{GLOB}        let subject = Set::empty();\n{CALL}"),
        // The text `ripr agent stub` writes, filled in.
        format!(
            "{GLOB}{TYPED}        let expected: bool = true;\n        assert_eq!(subject.is_empty(), expected);\n"
        ),
        format!(
            "{GLOB}{TYPED}        let actual = subject.is_empty();\n        assert_eq!(actual, true);\n"
        ),
    ] {
        let found = findings(&lib("", "", &body))?;
        assert!(
            found
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            "{body}{found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_body_import_that_may_respell_the_owner_stays_unestablished() -> Result<(), String> {
    let renamed = "        use crate::other::Set as Rival;\n        use crate::other::Set;\n";
    for (before, module, body) in [
        // An explicit import shadows the parent glob.
        (
            RIVAL,
            "",
            format!("{GLOB}        use crate::other::Set;\n{TYPED}{CALL}"),
        ),
        (RIVAL, "", format!("{GLOB}{renamed}{TYPED}{CALL}")),
        // Another glob may supply the name.
        (
            RIVAL,
            "",
            format!("        use crate::other::*;\n{TYPED}{CALL}"),
        ),
        (
            RIVAL,
            "",
            format!("{GLOB}        use crate::other::*;\n{TYPED}{CALL}"),
        ),
        // The test module's own binding is what the body glob would shadow.
        (
            RIVAL,
            "    use crate::other::Set;\n",
            format!("{GLOB}{TYPED}{CALL}"),
        ),
        (
            RIVAL,
            "    use crate::other::*;\n",
            format!("{GLOB}{TYPED}{CALL}"),
        ),
        // A gated glob may not be there.
        (
            "",
            "",
            format!("        #[cfg(feature = \"x\")]\n{GLOB}{TYPED}{CALL}"),
        ),
        // A glob in an inner block shadows the outer binding.
        (
            "",
            "",
            format!("{TYPED}        {{\n{GLOB}{CALL}        }}\n"),
        ),
    ] {
        let found = findings(&lib(before, module, &body))?;
        assert!(!calls_owner(&found), "{module}{body}{found:?}");
    }
    Ok(())
}

#[test]
fn a_body_parent_glob_over_a_parent_that_imports_another_type_stays_unestablished()
-> Result<(), String> {
    let parent = "pub mod rival {
    pub struct Set;
    impl Set {
        pub fn empty() -> Set {
            Set
        }
        pub fn is_empty(&self) -> bool {
            true
        }
    }
}
pub mod a {
    use crate::rival::*;
    #[cfg(test)]
    mod tests {
        #[test]
        fn t() {
            use super::*;
            let subject: Set = Set::empty();
            assert_eq!(subject.is_empty(), true);
        }
    }
}
";
    let found = findings(&format!("{OWNER}{parent}"))?;
    assert!(!calls_owner(&found), "{found:?}");
    Ok(())
}
