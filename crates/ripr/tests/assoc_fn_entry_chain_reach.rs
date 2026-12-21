//! A changed private helper that tests reach through an inherent associated
//! function entry (`Version::parse`), the one standard `FromStr` impl it calls,
//! and an integration-test helper in a sibling module file (#5334).
//!
//! The shape is the semver crate: `tests/util/mod.rs` holds `fn version(text)
//! -> Version { Version::parse(text).unwrap() }`, a test file says `mod util;
//! use crate::util::*;` and calls `version("1.2")`, `Version::parse` is
//! `Version::from_str(text)`, five types implement `FromStr` and three have an
//! inherent `parse`, and `from_str` calls the changed private `dot`. The
//! reach never establishes `exposed`: the chain is reach only.
//!
//! Every refusal differs from the accepted form by one stated thing, and each
//! asserts the accepted form relates first, so it cannot pass for another
//! reason.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    if let Some(rest) = input.strip_prefix('.') {\n";
const NEW_LINE: &str = "    if let Some(rest) = input.strip_prefix(',') {\n";

const LIB: &str = "mod parse;
pub use crate::parse::Error;
use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
}

#[derive(Debug, PartialEq)]
pub struct VersionReq {
    pub major: u64,
}

#[derive(Debug, PartialEq)]
pub struct Comparator {
    pub major: u64,
}

#[derive(Debug, PartialEq)]
pub struct Prerelease {
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub struct BuildMetadata {
    pub text: String,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, Error> {
        Version::from_str(text)
    }
}

impl VersionReq {
    pub fn parse(text: &str) -> Result<Self, Error> {
        VersionReq::from_str(text)
    }
}

impl Comparator {
    pub fn parse(text: &str) -> Result<Self, Error> {
        Comparator::from_str(text)
    }
}

impl Prerelease {
    pub fn new(text: &str) -> Result<Self, Error> {
        Prerelease::from_str(text)
    }
}

impl BuildMetadata {
    pub fn new(text: &str) -> Result<Self, Error> {
        BuildMetadata::from_str(text)
    }
}
";

fn parse_source() -> String {
    format!(
        "use crate::{{BuildMetadata, Comparator, Prerelease, Version, VersionReq}};
use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Error;

impl FromStr for Version {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        let (major, text) = number(text)?;
        let text = dot(text)?;
        let (minor, text) = number(text)?;
        let _ = dot(text);
        Ok(Version {{ major, minor }})
    }}
}}

impl FromStr for VersionReq {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        let (major, _text) = comparator(text)?;
        Ok(VersionReq {{ major }})
    }}
}}

impl FromStr for Comparator {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        let (major, _text) = comparator(text)?;
        Ok(Comparator {{ major }})
    }}
}}

impl FromStr for Prerelease {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        Ok(Prerelease {{ text: text.to_string() }})
    }}
}}

impl FromStr for BuildMetadata {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        Ok(BuildMetadata {{ text: text.to_string() }})
    }}
}}

fn comparator(input: &str) -> Result<(u64, &str), Error> {{
    let (major, text) = number(input)?;
    let text = dot(text).unwrap_or(text);
    Ok((major, text))
}}

fn number(input: &str) -> Result<(u64, &str), Error> {{
    let end = input.find(|c: char| !c.is_ascii_digit()).unwrap_or(input.len());
    let value = input[..end].parse::<u64>().map_err(|_| Error)?;
    Ok((value, &input[end..]))
}}

fn dot(input: &str) -> Result<&str, Error> {{
{NEW_LINE}        Ok(rest)
    }} else {{
        Err(Error)
    }}
}}
"
    )
}

const UTIL: &str = "#![warn(dead_code)]

use semver_mirror::{BuildMetadata, Comparator, Error, Prerelease, Version, VersionReq};

pub(super) fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

pub(super) fn version_err(text: &str) -> Error {
    Version::parse(text).unwrap_err()
}

pub(super) fn req(text: &str) -> VersionReq {
    VersionReq::parse(text).unwrap()
}

pub(super) fn comparator(text: &str) -> Comparator {
    Comparator::parse(text).unwrap()
}
";

/// The semver shape: a helper in `tests/util/mod.rs` reached by a glob.
const HELPER_TEST: &str = "mod util;

use crate::util::*;
use semver_mirror::Version;

#[test]
fn test_parse() {
    let parsed = version(\"1.2\");
    assert_eq!(parsed, Version { major: 1, minor: 2 });
}
";

/// A test that spells the associated function itself.
const DIRECT_TEST: &str = "use semver_mirror::Version;

#[test]
fn test_parse() {
    let parsed = Version::parse(\"1.2\").unwrap();
    assert_eq!(parsed, Version { major: 1, minor: 2 });
}
";

const TEST_NAME: &str = "test_parse";

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
}

impl TempRepo {
    fn create(files: &[(String, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-assoc-entry-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| format!("create root failed: {error}"))?;
        let mut parse_text = None;
        for (relative, text) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
            if relative == "src/parse.rs" {
                parse_text = Some(text.clone());
            }
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nalt = []\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let changed_line = parse_text
            .ok_or("premise: the crate holds src/parse.rs")?
            .lines()
            .position(|line| line == NEW_LINE.trim_end_matches('\n'))
            .map(|index| index + 1)
            .ok_or("premise: the changed line is in src/parse.rs")?;
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/parse.rs b/src/parse.rs
index 1111111..2222222 100644
--- a/src/parse.rs
+++ b/src/parse.rs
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
        for finding in &findings {
            let owner = finding.probe.owner.as_ref().map(|owner| owner.0.as_str());
            if !owner.is_some_and(|owner| owner.ends_with("::dot")) {
                return Err(format!("premise: the finding is owned by dot: {finding:?}"));
            }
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
    fn with(lib: &str, test: &str, util: Option<&str>) -> Self {
        let mut files = vec![
            ("src/lib.rs".to_string(), lib.to_string()),
            ("src/parse.rs".to_string(), parse_source()),
            ("tests/test_version.rs".to_string(), test.to_string()),
        ];
        if let Some(util) = util {
            files.push(("tests/util/mod.rs".to_string(), util.to_string()));
        }
        Self(files)
    }

    /// The semver shape: helper in a sibling module file.
    fn helper() -> Self {
        Self::with(LIB, HELPER_TEST, Some(UTIL))
    }

    /// The test calls `Version::parse` itself.
    fn direct() -> Self {
        Self::with(LIB, DIRECT_TEST, None)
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

    fn findings(&self) -> Result<Vec<Finding>, String> {
        TempRepo::create(&self.0)?.findings()
    }

    /// Whether the helper-owner relation names `test_parse`.
    fn relates(&self) -> Result<bool, String> {
        let findings = self.findings()?;
        assert_no_exposed(&findings);
        Ok(call_related(&findings).iter().any(|name| name == TEST_NAME))
    }
}

/// Every test name any finding relates to the owner by a call-shaped reason.
fn call_related(findings: &[Finding]) -> Vec<String> {
    let mut names: Vec<String> = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .filter(|test| {
            matches!(
                test.relation_reason,
                Some(RelationReason::HelperOwnerCall | RelationReason::DirectOwnerCall)
            )
        })
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn assert_no_exposed(findings: &[Finding]) {
    for finding in findings {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "reaching the owner through an associated-function chain never raises a class by itself: {finding:?}"
        );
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

/// `extra` is appended to the accepted direct form's test file; `test_parse`
/// stays related while the added test `name` is not (the chain is admitted by
/// the first test, so only the added test's own spelling can decide).
fn assert_sibling_refused(extra: &str, name: &str) -> Result<(), String> {
    let files = Files::direct().edit(
        "tests/test_version.rs",
        "#[test]\nfn test_parse",
        &format!("{extra}\n#[test]\nfn test_parse"),
    )?;
    let findings = files.findings()?;
    assert_no_exposed(&findings);
    let related = call_related(&findings);
    assert!(
        related.iter().any(|test| test == TEST_NAME),
        "premise: the accepted spelling relates: {related:?}"
    );
    assert!(
        !related.iter().any(|test| test == name),
        "{name} must not relate: {related:?}"
    );
    Ok(())
}

/// A second integration-test file `tests/test_other.rs` holding `test_other`.
fn assert_other_file_refused(source: &str) -> Result<(), String> {
    let mut files = Files::direct();
    files
        .0
        .push(("tests/test_other.rs".to_string(), source.to_string()));
    let related = call_related(&files.findings()?);
    assert!(
        related.iter().any(|test| test == TEST_NAME),
        "premise: the accepted spelling relates: {related:?}"
    );
    assert!(
        !related.iter().any(|test| test == "test_other"),
        "test_other must not relate: {related:?}"
    );
    Ok(())
}

#[test]
fn a_helper_in_a_sibling_module_reaches_dot_through_parse_and_from_str() -> Result<(), String> {
    let findings = Files::helper().findings()?;
    assert_no_exposed(&findings);
    assert_eq!(call_related(&findings), vec![TEST_NAME.to_string()]);
    Ok(())
}

/// `comparator` is also the name of a helper in `tests/util/mod.rs`; an
/// integration test cannot call the private production function of that name
/// (#15932), so the helper's callers never make that second caller of `dot`
/// "reached" and the one genuine chain stands.
#[test]
fn a_test_helper_sharing_a_private_function_name_does_not_make_it_an_entry() -> Result<(), String> {
    let with_helper_call = Files::helper().edit(
        "tests/test_version.rs",
        "#[test]\nfn test_parse",
        "#[test]\nfn test_comparator() {\n    let parsed = comparator(\"1.2\");\n    assert_eq!(parsed.major, 1);\n}\n\n#[test]\nfn test_parse",
    )?;
    assert!(with_helper_call.relates()?);
    Ok(())
}

#[test]
fn a_spelled_associated_function_call_reaches_dot_through_from_str() -> Result<(), String> {
    let findings = Files::direct().findings()?;
    assert_no_exposed(&findings);
    assert_eq!(call_related(&findings), vec![TEST_NAME.to_string()]);
    Ok(())
}

#[test]
fn a_method_call_of_the_same_name_is_not_the_associated_function() -> Result<(), String> {
    assert_sibling_refused(
        "#[test]\nfn test_method() {\n    let parsed = \"1.2\".parse::<Version>().unwrap();\n    assert_eq!(parsed, Version { major: 1, minor: 2 });\n}\n",
        "test_method",
    )
}

#[test]
fn a_test_that_does_not_import_the_type_does_not_name_it() -> Result<(), String> {
    assert_other_file_refused(
        "#[test]\nfn test_other() {\n    let parsed = Version::parse(\"1.2\").unwrap();\n    assert_eq!(parsed.minor, 2);\n}\n",
    )
}

#[test]
fn a_same_named_type_of_the_test_file_is_not_the_library_type() -> Result<(), String> {
    assert_refused(
        Files::direct(),
        Files::direct().edit(
            "tests/test_version.rs",
            "use semver_mirror::Version;\n",
            "#[derive(Debug, PartialEq)]\nstruct Version {\n    major: u64,\n    minor: u64,\n}\n\nimpl Version {\n    fn parse(_text: &str) -> Result<Self, ()> {\n        Ok(Version { major: 1, minor: 2 })\n    }\n}\n",
        ),
    )
}

#[test]
fn a_type_alias_spelling_is_not_the_entry_type() -> Result<(), String> {
    assert_sibling_refused(
        "type Alias = Version;\n\n#[test]\nfn test_alias() {\n    let parsed = Alias::parse(\"1.2\").unwrap();\n    assert_eq!(parsed, Version { major: 1, minor: 2 });\n}\n",
        "test_alias",
    )
}

#[test]
fn a_trait_function_of_the_same_name_makes_the_entry_ambiguous() -> Result<(), String> {
    let with_trait = format!(
        "{LIB}
pub trait Parser: Sized {{
    fn parse(text: &str) -> Result<Self, Error>;
}}

impl Parser for Prerelease {{
    fn parse(text: &str) -> Result<Self, Error> {{
        Prerelease::new(text)
    }}
}}
"
    );
    assert_refused(
        Files::direct(),
        Files::direct().edit("src/lib.rs", LIB, &with_trait),
    )
}

#[test]
fn a_second_inherent_function_behind_a_cfg_makes_the_entry_ambiguous() -> Result<(), String> {
    let with_alternate = format!(
        "{LIB}
#[cfg(feature = \"alt\")]
impl Version {{
    pub fn parse(_text: &str) -> Result<Self, Error> {{
        Err(Error)
    }}
}}
"
    );
    assert_refused(
        Files::direct(),
        Files::direct().edit("src/lib.rs", LIB, &with_alternate),
    )
}

#[test]
fn a_private_entry_is_not_called_from_an_integration_test() -> Result<(), String> {
    assert_refused(
        Files::direct(),
        Files::direct().edit(
            "src/lib.rs",
            "impl Version {\n    pub fn parse",
            "impl Version {\n    fn parse",
        ),
    )
}

#[test]
fn an_inherent_from_str_beside_the_standard_impl_stops_the_chain() -> Result<(), String> {
    let with_inherent = format!(
        "{LIB}
impl Version {{
    pub fn from_str(_text: &str) -> Result<Self, Error> {{
        Err(Error)
    }}
}}
"
    );
    assert_refused(
        Files::direct(),
        Files::direct().edit("src/lib.rs", LIB, &with_inherent),
    )
}

#[test]
fn a_second_standard_impl_for_the_type_stops_the_chain() -> Result<(), String> {
    let with_second = format!(
        "{LIB}
#[cfg(feature = \"alt\")]
impl FromStr for Version {{
    type Err = Error;

    fn from_str(_text: &str) -> Result<Self, Self::Err> {{
        Err(Error)
    }}
}}
"
    );
    assert_refused(
        Files::direct(),
        Files::direct().edit("src/lib.rs", LIB, &with_second),
    )
}

#[test]
fn a_workspace_trait_named_from_str_is_not_the_standard_one() -> Result<(), String> {
    assert_refused(
        Files::direct(),
        Files::direct()
            .edit(
                "src/parse.rs",
                "use std::str::FromStr;\n",
                "pub trait FromStr: Sized {\n    type Err;\n    fn from_str(text: &str) -> Result<Self, Self::Err>;\n}\n",
            )?
            .edit(
                "src/lib.rs",
                "use std::str::FromStr;\n",
                "use crate::parse::FromStr;\n",
            ),
    )
}

#[test]
fn a_call_spelled_through_another_type_does_not_enter_the_chain() -> Result<(), String> {
    assert_refused(
        Files::direct(),
        Files::direct().edit(
            "src/lib.rs",
            "        Version::from_str(text)\n",
            "        VersionReq::from_str(text).map(|_| Version { major: 0, minor: 0 })\n",
        ),
    )
}

#[test]
fn a_helper_that_is_not_visible_to_the_glob_is_not_the_helper() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit("tests/util/mod.rs", "pub(super) fn version(", "fn version("),
    )
}

#[test]
fn a_second_glob_import_may_bring_the_helper_name_from_elsewhere() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "use semver_mirror::Version;\n",
            "use semver_mirror::Version;\n\nmod unrelated {\n    use std::collections::*;\n}\n",
        ),
    )
}

#[test]
fn a_helper_of_the_same_name_in_the_test_file_wins_over_the_glob() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "#[test]",
            "fn version(text: &str) -> Version {\n    Version { major: text.len() as u64, minor: 2 }\n}\n\n#[test]",
        ),
    )
}

#[test]
fn a_module_with_an_attribute_may_not_be_compiled() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "mod util;",
            "#[cfg(feature = \"alt\")]\nmod util;",
        ),
    )
}

#[test]
fn an_inline_module_is_not_the_helper_file() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "mod util;",
            "mod util {\n    pub fn version(_text: &str) -> usize {\n        0\n    }\n}",
        ),
    )
}

#[test]
fn a_helper_importing_another_type_named_version_is_not_the_library_type() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/util/mod.rs",
            "use semver_mirror::{BuildMetadata, Comparator, Error, Prerelease, Version, VersionReq};",
            "use semver_mirror::{BuildMetadata, Comparator, Error, Prerelease, VersionReq};\n\n#[derive(Debug, PartialEq)]\npub struct Version;\n\nimpl Version {\n    pub fn parse(_text: &str) -> Result<Self, Error> {\n        Ok(Version)\n    }\n}",
        ),
    )
}

#[test]
fn a_helper_that_calls_a_different_type_does_not_enter_the_chain() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/util/mod.rs",
            "pub(super) fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}",
            "pub(super) fn version(text: &str) -> Version {\n    let _ = VersionReq::parse(text).unwrap();\n    Version { major: 1, minor: 2 }\n}",
        ),
    )
}
