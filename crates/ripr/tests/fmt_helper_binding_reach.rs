//! A test that formats a value built by a test-side helper is an entry into
//! the type's `Display::fmt` (RIPR-SPEC-0297, #5334).
//!
//! The shape is the semver crate: `tests/util/mod.rs` holds `fn version(text)
//! -> Version`, a test says `let version = version("1.2.3"); format!("{}",
//! version)`, and `fmt` calls the changed private `digits`. The typing adds
//! reach: a change below `fmt` never reads `exposed` through it.
//!
//! Every refusal differs from an accepted form by one stated thing, and each
//! asserts the accepted form relates first, so it cannot pass for another
//! reason.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    if val < 10 {\n";
const NEW_LINE: &str = "    if val <= 10 {\n";

const LIB: &str = "use core::fmt;

pub struct Version {
    pub major: u64,
}

impl Version {
    pub fn parse(text: &str) -> Result<Version, ()> {
        text.parse().map(|major| Version { major }).map_err(|_| ())
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let len = digits(self.major);
        write!(formatter, \"{}:{}\", len, self.major)
    }
}

fn digits(val: u64) -> usize {
    if val <= 10 {
        1
    } else {
        1 + digits(val / 10)
    }
}
";

const UTIL: &str = "#![allow(dead_code)]

use semver_mirror::Version;

#[track_caller]
pub(super) fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}
";

const HEADER: &str = "mod util;

use crate::util::*;

";

/// The semver shape: the binding shares the helper's name.
const BOUND: &str = "#[test]
fn test_format() {
    let version = version(\"123\");
    assert_eq!(\"3:123\", format!(\"{:>5}\", version));
}
";

const TEST_NAME: &str = "test_format";

const MANIFEST: &str =
    "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
}

impl TempRepo {
    fn create(files: &[(String, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-fmt-helper-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| format!("create root failed: {error}"))?;
        let mut changed = None;
        for (relative, text) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
            if relative == "src/lib.rs" {
                changed = text
                    .lines()
                    .position(|line| line == NEW_LINE.trim_end_matches('\n'))
                    .map(|index| index + 1);
            }
        }
        let changed_line = changed.ok_or("premise: the changed line is in src/lib.rs")?;
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{changed_line},1 +{changed_line},1 @@
-{OLD_LINE}+{NEW_LINE}"
            ),
        )
        .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root, changed_line })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let findings: Vec<Finding> = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.location.line == self.changed_line)
            .collect();
        if findings.is_empty() {
            return Err("premise: the changed line yields a finding".to_string());
        }
        Ok(findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A crate file set: the accepted base with `edits` applied by content match.
#[derive(Clone)]
struct Files(Vec<(String, String)>);

impl Files {
    fn with_test(body: &str) -> Self {
        Self(vec![
            ("Cargo.toml".to_string(), MANIFEST.to_string()),
            ("src/lib.rs".to_string(), LIB.to_string()),
            ("tests/util/mod.rs".to_string(), UTIL.to_string()),
            (
                "tests/test_version.rs".to_string(),
                format!("{HEADER}{body}"),
            ),
        ])
    }

    fn bound() -> Self {
        Self::with_test(BOUND)
    }

    /// Replace `old` with `new` in `file`; the premise is that `old` is there.
    fn edit(mut self, file: &str, old: &str, new: &str) -> Result<Self, String> {
        let entry = self
            .0
            .iter_mut()
            .find(|(name, _)| name == file)
            .ok_or_else(|| format!("premise: {file} exists"))?;
        if !entry.1.contains(old) {
            return Err(format!("premise: {file} holds {old:?}"));
        }
        entry.1 = entry.1.replacen(old, new, 1);
        Ok(self)
    }

    fn util(self, old: &str, new: &str) -> Result<Self, String> {
        self.edit("tests/util/mod.rs", old, new)
    }

    fn test(self, old: &str, new: &str) -> Result<Self, String> {
        self.edit("tests/test_version.rs", old, new)
    }

    /// Whether `test_format` is related to the changed line under any
    /// relation; never `exposed` either way.
    fn relates(&self) -> Result<bool, String> {
        let findings = TempRepo::create(&self.0)?.findings()?;
        for finding in &findings {
            assert_ne!(
                finding.class,
                ExposureClass::Exposed,
                "a helper-built value never raises a class: {finding:?}"
            );
        }
        Ok(findings
            .iter()
            .flat_map(|finding| &finding.related_tests)
            .any(|test| test.name == TEST_NAME))
    }
}

/// `variant` is refused while `accepted` relates: the one difference decides.
fn assert_refused(accepted: Files, variant: Result<Files, String>) -> Result<(), String> {
    assert!(accepted.relates()?, "premise: the accepted form relates");
    assert!(
        !variant?.relates()?,
        "the refused variant must not relate the test"
    );
    Ok(())
}

fn util_refused(old: &str, new: &str) -> Result<(), String> {
    assert_refused(Files::bound(), Files::bound().util(old, new))
}

#[test]
fn a_let_bound_helper_value_in_a_format_macro_reaches_fmt() -> Result<(), String> {
    assert!(Files::bound().relates()?);
    Ok(())
}

#[test]
fn a_to_string_of_a_helper_value_reaches_fmt() -> Result<(), String> {
    let body = "#[test]
fn test_format() {
    let value = version(\"123\");
    assert_eq!(value.to_string(), \"3:123\");
}
";
    assert!(Files::with_test(body).relates()?);
    let direct = "#[test]
fn test_format() {
    assert_eq!(version(\"123\").to_string(), \"3:123\");
}
";
    assert!(Files::with_test(direct).relates()?);
    Ok(())
}

#[test]
fn a_helper_call_as_the_format_argument_reaches_fmt() -> Result<(), String> {
    let body = "#[test]
fn test_format() {
    assert_eq!(\"3:123\", format!(\"{}\", version(\"123\")));
}
";
    assert!(Files::with_test(body).relates()?);
    Ok(())
}

#[test]
fn a_fill_star_is_not_a_width_argument() -> Result<(), String> {
    let fill = Files::bound().test("{:>5}", "{:*^9}")?;
    assert!(fill.relates()?);
    // A precision `*` takes an argument and still refuses.
    assert_refused(Files::bound(), Files::bound().test("{:>5}", "{:.*}"))
}

#[test]
fn a_crate_qualified_return_type_is_the_owner_type() -> Result<(), String> {
    let qualified = Files::bound().util("-> Version {", "-> semver_mirror::Version {")?;
    assert!(qualified.relates()?);
    Ok(())
}

#[test]
fn a_wrapped_return_type_is_not_the_type() -> Result<(), String> {
    util_refused(
        "-> Version {\n    Version::parse(text).unwrap()",
        "-> Result<Version, ()> {\n    Version::parse(text)",
    )
}

#[test]
fn a_type_of_another_crate_is_not_the_owner_type() -> Result<(), String> {
    util_refused("use semver_mirror::Version;", "use other::Version;")?;
    util_refused(
        "use semver_mirror::Version;",
        "use other::Thing as Version;",
    )?;
    util_refused(
        "use semver_mirror::Version;",
        "use semver_mirror::Other as Version;",
    )?;
    util_refused("-> Version {", "-> other::Version {")
}

#[test]
fn a_glob_import_in_the_helper_file_is_refused() -> Result<(), String> {
    util_refused(
        "use semver_mirror::Version;",
        "use semver_mirror::Version;\nuse std::collections::*;",
    )
}

#[test]
fn a_generic_parameter_named_like_the_type_is_refused() -> Result<(), String> {
    util_refused(
        "fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()",
        "fn version<Version: Default>(text: &str) -> Version {\n    let _ = text;\n    Version::default()",
    )
}

#[test]
fn a_cfg_or_unknown_attribute_on_the_helper_is_refused() -> Result<(), String> {
    util_refused("#[track_caller]", "#[cfg(unix)]")?;
    util_refused("#[track_caller]", "#[rewrite::returns_other]")
}

#[test]
fn a_macro_in_the_helper_file_is_refused() -> Result<(), String> {
    util_refused(
        "#[track_caller]",
        "macro_rules! noop { () => {} }\n#[track_caller]",
    )
}

#[test]
fn a_local_item_named_like_the_type_or_crate_is_refused() -> Result<(), String> {
    util_refused(
        "#[track_caller]",
        "mod shadow {\n    pub struct Version;\n}\n#[track_caller]",
    )?;
    util_refused("#[track_caller]", "mod semver_mirror {}\n#[track_caller]")
}

#[test]
fn a_second_helper_of_the_name_in_the_test_file_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().test(
            "#[test]",
            "fn version(text: &str) -> String {\n    text.to_string()\n}\n\n#[test]",
        ),
    )
}

#[test]
fn a_rebound_or_otherwise_used_binding_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().test(
            "    assert_eq!",
            "    let version = other(version);\n    assert_eq!",
        ),
    )?;
    assert_refused(
        Files::bound(),
        Files::bound().test("    assert_eq!", "    consume(&version);\n    assert_eq!"),
    )?;
    // A chain after the call builds another value.
    assert_refused(
        Files::bound(),
        Files::bound().test("version(\"123\");", "version(\"123\").major;"),
    )
}

#[test]
fn a_local_closure_of_the_helper_name_is_refused() -> Result<(), String> {
    let accepted = "#[test]
fn test_format() {
    assert_eq!(\"3:123\", format!(\"{}\", version(\"123\")));
    let _ = version(\"1\");
}
";
    let shadowed = "#[test]
fn test_format() {
    let version = |text: &str| text.len();
    assert_eq!(\"3\", format!(\"{}\", version(\"123\")));
}
";
    assert!(Files::with_test(accepted).relates()?);
    assert_refused(Files::with_test(accepted), Ok(Files::with_test(shadowed)))
}

#[test]
fn a_helper_returning_another_display_type_is_refused() -> Result<(), String> {
    let other = "
pub struct Other;

impl fmt::Display for Other {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(\"o\")
    }
}
";
    let with_other =
        || Files::bound().edit("src/lib.rs", "\nfn digits", &format!("{other}\nfn digits"));
    assert_refused(
        with_other()?,
        with_other()?
            .util("use semver_mirror::Version;", "use semver_mirror::Other;")?
            .util(
                "-> Version {\n    Version::parse(text).unwrap()",
                "-> Other {\n    let _ = text;\n    Other",
            ),
    )
}

#[test]
fn a_type_declared_twice_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().edit(
            "src/lib.rs",
            "\nfn digits",
            "\nmod legacy {\n    pub struct Version;\n}\n\nfn digits",
        ),
    )
}

#[test]
fn a_debug_placeholder_does_not_run_display() -> Result<(), String> {
    assert_refused(Files::bound(), Files::bound().test("{:>5}", "{:?}"))
}

/// `krate::Version` is a dependency's type that the root re-exports, while the
/// only `Version` the workspace declares sits in a private module.
#[test]
fn a_root_that_exports_a_foreign_type_of_the_name_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound()
            .edit(
                "src/lib.rs",
                "pub struct Version {\n    pub major: u64,\n}\n",
                "pub use other::Version;\nmod local {\n    pub struct Version {\n        pub major: u64,\n    }\n}\n",
            ),
    )
}

/// The pinned-output route never reads a helper-built receiver: the same
/// assertion over a struct literal confirms the changed literal, over a helper
/// value it only relates the test.
#[test]
fn a_helper_built_receiver_pins_no_display_string() -> Result<(), String> {
    let classes = |body: &str| -> Result<(Vec<ExposureClass>, bool), String> {
        let files = Files::with_test(body).edit(
            "src/lib.rs",
            "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
            "        write!(formatter, \"v{}\", self.major)\n",
        )?;
        let repo = TempRepo::create(&files.0)?;
        let line = files.0[1]
            .1
            .lines()
            .position(|line| line.contains("write!(formatter"))
            .map(|index| index + 1)
            .ok_or("premise: the write line")?;
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-        write!(formatter, \"{{}}\", self.major)
+        write!(formatter, \"v{{}}\", self.major)
"
        );
        std::fs::write(repo.root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        let findings = TempRepo {
            root: repo.root.clone(),
            changed_line: line,
        }
        .findings()?;
        let related = findings
            .iter()
            .flat_map(|finding| &finding.related_tests)
            .any(|test| test.name == TEST_NAME);
        Ok((
            findings
                .iter()
                .map(|finding| finding.class.clone())
                .collect(),
            related,
        ))
    };
    let (literal, related) = classes(
        "use semver_mirror::Version;

#[test]
fn test_format() {
    assert_eq!(Version { major: 1 }.to_string(), \"v1\");
}
",
    )?;
    assert!(related);
    assert!(
        literal.contains(&ExposureClass::Exposed),
        "premise: a struct literal receiver pins the output: {literal:?}"
    );
    let (helper, related) = classes(
        "#[test]
fn test_format() {
    assert_eq!(version(\"1\").to_string(), \"v1\");
}
",
    )?;
    assert!(related);
    assert!(
        !helper.contains(&ExposureClass::Exposed),
        "a helper-built receiver pins nothing: {helper:?}"
    );
    Ok(())
}

#[test]
fn a_cfg_gated_type_declaration_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().edit(
            "src/lib.rs",
            "pub struct Version {",
            "#[cfg(unix)]\npub struct Version {",
        ),
    )
}

/// The type lives in a library module the root re-exports.
#[test]
fn a_reexported_module_type_is_the_owner_type() -> Result<(), String> {
    let mut files = Files::bound().edit(
        "src/lib.rs",
        "pub struct Version {\n    pub major: u64,\n}\n",
        "mod kind;\npub use crate::kind::Version;\n",
    )?;
    files.0.push((
        "src/kind.rs".to_string(),
        "pub struct Version {\n    pub major: u64,\n}\n".to_string(),
    ));
    assert!(files.relates()?);
    Ok(())
}
