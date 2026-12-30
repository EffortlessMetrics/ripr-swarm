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

const MANIFEST: &str = "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nalt = []\n\n[workspace]\n";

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
        if !files.iter().any(|(relative, _)| relative == "Cargo.toml") {
            std::fs::write(root.join("Cargo.toml"), MANIFEST)
                .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        }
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

    /// Whether a call-shaped relation names `test_parse`.
    fn relates(&self) -> Result<bool, String> {
        let findings = self.findings()?;
        assert_no_exposed(&findings);
        Ok(call_related(&findings).iter().any(|name| name == TEST_NAME))
    }

    /// Whether `test_parse` is related to the owner under ANY relation. A
    /// refusal asserts this is false, so a test another route relates for a
    /// different reason cannot pass as refused. The baseline relates none of
    /// these shapes by any route (`dot` reads `no_static_path` without the
    /// associated-function chain), so every relation here is the new one.
    fn relates_any(&self) -> Result<bool, String> {
        let findings = self.findings()?;
        assert_no_exposed(&findings);
        Ok(any_related(&findings).iter().any(|name| name == TEST_NAME))
    }

    /// Add a file (or replace one) of the crate.
    fn with_file(mut self, name: &str, text: &str) -> Self {
        match self.0.iter_mut().find(|(file, _)| file == name) {
            Some(entry) => entry.1 = text.to_string(),
            None => self.0.push((name.to_string(), text.to_string())),
        }
        self
    }
}

/// Every test name any finding relates to the owner, under any relation.
fn any_related(findings: &[Finding]) -> Vec<String> {
    let mut names: Vec<String> = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The accepted forms read `infection_unknown`: the changed `,` for `.` may
/// make the parse fail, which no assertion of the mirror observes. Never a
/// higher class, whatever the spelling that related the test.
fn assert_reach_only_class(findings: &[Finding]) {
    for finding in findings {
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "the chain is reach only: {finding:?}"
        );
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
        !variant?.relates_any()?,
        "the refused variant must not relate the test under any relation"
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
    let any = any_related(&findings);
    assert!(
        !any.iter().any(|test| test == name),
        "{name} must not relate under any relation: {any:?}"
    );
    Ok(())
}

/// A second integration-test file `tests/test_other.rs` holding `test_other`.
fn assert_other_file_refused(source: &str) -> Result<(), String> {
    let mut files = Files::direct();
    files
        .0
        .push(("tests/test_other.rs".to_string(), source.to_string()));
    let findings = files.findings()?;
    let related = call_related(&findings);
    assert!(
        related.iter().any(|test| test == TEST_NAME),
        "premise: the accepted spelling relates: {related:?}"
    );
    let any = any_related(&findings);
    assert!(
        !any.iter().any(|test| test == "test_other"),
        "test_other must not relate under any relation: {any:?}"
    );
    Ok(())
}

#[test]
fn a_helper_in_a_sibling_module_reaches_dot_through_parse_and_from_str() -> Result<(), String> {
    let findings = Files::helper().findings()?;
    assert_no_exposed(&findings);
    assert_reach_only_class(&findings);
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
    // The sibling test calls only the helper of that name, which is no entry.
    let findings = with_helper_call.findings()?;
    let any = any_related(&findings);
    assert!(
        !any.iter().any(|name| name == "test_comparator"),
        "the sibling test reaches no entry: {any:?}"
    );
    Ok(())
}

#[test]
fn a_spelled_associated_function_call_reaches_dot_through_from_str() -> Result<(), String> {
    let findings = Files::direct().findings()?;
    assert_no_exposed(&findings);
    assert_reach_only_class(&findings);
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

/// The helper spells a type that no workspace item declares (`Ipv4Addr`), so
/// the caller filter cannot tell it is another entity; only the helper hop's
/// own `only == ty` reading refuses it (the same body, spelling `Version`, is
/// the accepted form).
#[test]
fn a_helper_that_calls_a_different_type_does_not_enter_the_chain() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper()
            .edit(
                "tests/util/mod.rs",
                "pub(super) fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}",
                "pub(super) fn version(text: &str) -> Version {\n    let _ = Ipv4Addr::parse(text).unwrap();\n    Version { major: 1, minor: 2 }\n}",
            )?
            .edit(
                "tests/util/mod.rs",
                "use semver_mirror::{",
                "use std::net::Ipv4Addr;\nuse semver_mirror::{",
            ),
    )
}

/// A renamed import spells the type under another name; the helper hop reads
/// only the type's own name (a named limit), so the rename is refused.
#[test]
fn a_helper_that_renames_the_type_does_not_enter_the_chain() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper()
            .edit(
                "tests/util/mod.rs",
                "pub(super) fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}",
                "pub(super) fn version(text: &str) -> Version {\n    Renamed::parse(text).unwrap()\n}",
            )?
            .edit(
                "tests/util/mod.rs",
                "use semver_mirror::{",
                "use semver_mirror::Version as Renamed;\nuse semver_mirror::{",
            ),
    )
}

/// The one-type-per-caller filter of the climb: a helper calling another
/// once-declared type's `parse` is not a caller of `Version::parse`.
#[test]
fn a_helper_that_calls_another_declared_type_is_not_a_caller() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/util/mod.rs",
            "pub(super) fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}",
            "pub(super) fn version(text: &str) -> Version {\n    let _ = VersionReq::parse(text).unwrap();\n    Version { major: 1, minor: 2 }\n}",
        ),
    )
}

// ---- #5334 repairs: another spelling of the type hides an inherent `from_str`

const INHERENT_FROM_STR: &str = "    pub(crate) fn from_str(_text: &str) -> Result<Self, Error> {\n        Ok(Version { major: 1, minor: 2 })\n    }\n";

fn lib_with(suffix: &str) -> String {
    format!("{LIB}\n{suffix}")
}

/// `Version::from_str` then runs the inherent function, not the standard impl.
fn assert_hidden_inherent_refused(lib_suffix: &str, parse_suffix: &str) -> Result<(), String> {
    let mut variant = Files::direct().edit("src/lib.rs", LIB, &lib_with(lib_suffix))?;
    if !parse_suffix.is_empty() {
        let parse = format!("{}\n{parse_suffix}", parse_source());
        variant = variant.edit("src/parse.rs", &parse_source(), &parse)?;
    }
    assert_refused(Files::direct(), Ok(variant))?;
    assert_refused(Files::helper(), {
        let mut helper = Files::helper().edit("src/lib.rs", LIB, &lib_with(lib_suffix))?;
        if !parse_suffix.is_empty() {
            let parse = format!("{}\n{parse_suffix}", parse_source());
            helper = helper.edit("src/parse.rs", &parse_source(), &parse)?;
        }
        Ok(helper)
    })
}

#[test]
fn an_inherent_from_str_behind_a_type_alias_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        &format!("type V = Version;\nimpl V {{\n{INHERENT_FROM_STR}}}\n"),
        "",
    )
}

#[test]
fn an_inherent_from_str_behind_an_alias_declared_in_another_file_stops_the_chain()
-> Result<(), String> {
    assert_hidden_inherent_refused(
        "",
        &format!("type VA = Version;\nimpl VA {{\n{INHERENT_FROM_STR}}}\n"),
    )
}

#[test]
fn an_inherent_from_str_behind_an_alias_chain_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        &format!("type V1 = Version;\ntype V2 = V1;\nimpl V2 {{\n{INHERENT_FROM_STR}}}\n"),
        "",
    )
}

#[test]
fn an_inherent_from_str_behind_a_public_alias_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        "pub type V = Version;\nimpl V {\n    pub fn from_str(_text: &str) -> Result<Self, Error> {\n        Ok(Version { major: 1, minor: 2 })\n    }\n}\n",
        "",
    )
}

#[test]
fn an_inherent_from_str_on_a_path_spelling_of_the_type_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        &format!("impl crate::Version {{\n{INHERENT_FROM_STR}}}\n"),
        "",
    )
}

/// A renamed import gives the type a name that an unrelated type also
/// declares, so "declared once, no alias" alone would pass it.
#[test]
fn an_inherent_from_str_behind_a_renamed_import_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        "pub struct Alias;\nmod hidden {\n    use crate::Error;\n    use crate::Version as Alias;\n    impl Alias {\n        pub(crate) fn from_str(_text: &str) -> Result<Self, Error> {\n            Ok(Alias { major: 1, minor: 2 })\n        }\n    }\n}\n",
        "",
    )
}

/// `r#from_str` is the same Rust name.
#[test]
fn an_inherent_raw_spelled_from_str_stops_the_chain() -> Result<(), String> {
    assert_hidden_inherent_refused(
        "impl Version {\n    pub(crate) fn r#from_str(_text: &str) -> Result<Self, Error> {\n        Ok(Version { major: 1, minor: 2 })\n    }\n}\n",
        "",
    )
}

/// A raw-identifier field named `r#type` is not a `type` item, so it must not
/// read as an unknown alias and refuse every chain of the workspace.
#[test]
fn a_raw_type_field_is_not_an_alias_declaration() -> Result<(), String> {
    let with_field = Files::direct().edit(
        "src/lib.rs",
        LIB,
        &lib_with(
            "pub struct Metadata {\n    pub r#type: String,\n}\npub struct Other;\nimpl Other {\n    pub fn from_str(_text: &str) -> Option<Self> {\n        None\n    }\n}\n",
        ),
    )?;
    assert!(with_field.relates()?);
    Ok(())
}

/// A longer path ending in the type's name is another function when the
/// leading segments name another crate or module.
#[test]
fn a_path_with_more_than_the_type_segment_is_not_the_spelled_entry() -> Result<(), String> {
    assert_sibling_refused(
        "#[test]\nfn test_foreign() {\n    let parsed = other::Version::parse(\"1.2\");\n    assert!(parsed.is_ok());\n}\n",
        "test_foreign",
    )
}

/// The helper's name inside a string beside a path call of the same name is
/// not a bare call of the helper.
#[test]
fn a_quoted_helper_call_is_not_a_call_of_the_helper() -> Result<(), String> {
    let files = Files::helper().edit(
        "tests/test_version.rs",
        "#[test]\nfn test_parse",
        "#[test]\nfn test_quoted() {\n    other::version(\"1.2\"); let _text = \"version(\";\n}\n\n#[test]\nfn test_parse",
    )?;
    assert!(files.relates()?, "premise: the accepted test relates");
    let any = any_related(&files.findings()?);
    assert!(
        !any.iter().any(|name| name == "test_quoted"),
        "test_quoted must not relate under any relation: {any:?}"
    );
    Ok(())
}

/// The accepted counterpart: an inherent `from_str` of another once-declared
/// data type leaves the chain of `Version` alone.
#[test]
fn an_inherent_from_str_of_another_declared_type_does_not_stop_the_chain() -> Result<(), String> {
    let other = Files::direct().edit(
        "src/lib.rs",
        LIB,
        &lib_with(
            &format!("impl Prerelease {{\n{INHERENT_FROM_STR}}}\n").replace(
                "Ok(Version { major: 1, minor: 2 })",
                "Ok(Prerelease { text: String::new() })",
            ),
        ),
    )?;
    assert!(other.relates()?);
    Ok(())
}

// ---- #5334 repairs: the import root names the package, not another crate

const RENAMED_DEPENDENCY: &str = "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nalt = []\n\n[dev-dependencies]\nsemver_mirror = { path = \"other\", package = \"other\" }\n\n[workspace]\n";

/// The same rename under a table the plain test-dependency reading never
/// consults: only the manifest rule of the associated-function routes sees it.
const RENAMED_TARGET_DEPENDENCY: &str = "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nalt = []\n\n[target.'cfg(unix)'.dev-dependencies]\nsemver_mirror = { path = \"other\", package = \"other\" }\n\n[workspace]\n";

const RENAMED_LIB: &str = "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"mirror_lib\"\n\n[features]\nalt = []\n\n[workspace]\n";

#[test]
fn a_dependency_key_equal_to_the_import_root_may_be_another_crate() -> Result<(), String> {
    for (accepted, manifest) in [
        (Files::direct(), RENAMED_DEPENDENCY),
        (Files::helper(), RENAMED_DEPENDENCY),
        (Files::direct(), RENAMED_TARGET_DEPENDENCY),
        (Files::helper(), RENAMED_TARGET_DEPENDENCY),
    ] {
        let renamed = accepted
            .clone()
            .with_file("Cargo.toml", manifest)
            .with_file(
                "other/Cargo.toml",
                "[package]\nname = \"other\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            )
            .with_file("other/src/lib.rs", "pub struct Version;\n");
        assert_refused(accepted, Ok(renamed))?;
    }
    Ok(())
}

/// `extern crate other as semver_mirror;` at the test-crate root rebinds the
/// import root for the helper's module too, while the manifest key (`other`)
/// tells the manifest rule nothing. The helper then parses another crate's
/// `Version`.
#[test]
fn an_extern_crate_alias_of_the_import_root_is_another_crate() -> Result<(), String> {
    let manifest = MANIFEST.replace(
        "[workspace]",
        "[dev-dependencies]\nother = { path = \"other\" }\n\n[workspace]",
    );
    let accepted = Files::helper()
        .with_file("Cargo.toml", &manifest)
        .with_file(
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        // The other crate stays empty here: a second `Version` inside the
        // analysed root would refuse the accepted form for another reason.
        // In the reviewed repro it lives outside the root and has one.
        .with_file("other/src/lib.rs", "");
    let aliased_at_root = accepted.clone().edit(
        "tests/test_version.rs",
        "mod util;\n",
        "extern crate other as semver_mirror;\n\nmod util;\n",
    );
    assert_refused(accepted.clone(), aliased_at_root)?;
    let aliased_in_helper = accepted.clone().edit(
        "tests/util/mod.rs",
        "use semver_mirror::{",
        "extern crate other as semver_mirror;\n\nuse semver_mirror::{",
    );
    assert_refused(accepted, aliased_in_helper)
}

#[test]
fn a_library_name_apart_from_the_package_name_is_not_the_package_root() -> Result<(), String> {
    for accepted in [Files::direct(), Files::helper()] {
        let renamed = accepted.clone().with_file("Cargo.toml", RENAMED_LIB);
        assert_refused(accepted, Ok(renamed))?;
    }
    Ok(())
}

#[test]
fn an_unrelated_dependency_key_leaves_the_package_root_alone() -> Result<(), String> {
    let unrelated = Files::direct().with_file(
        "Cargo.toml",
        &MANIFEST.replace(
            "[workspace]",
            "[dev-dependencies]\nunrelated = { path = \"other\" }\n\n[workspace]",
        ),
    );
    assert!(
        unrelated
            .with_file(
                "other/Cargo.toml",
                "[package]\nname = \"unrelated\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"
            )
            .with_file("other/src/lib.rs", "")
            .relates()?
    );
    Ok(())
}

// ---- #5334 repairs: no item inside the hop bodies

#[test]
fn a_call_inside_a_nested_fn_of_the_helper_is_not_a_call_of_the_helper() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/util/mod.rs",
            "pub(super) fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}",
            "pub(super) fn version(text: &str) -> Version {\n    fn inner(text: &str) -> Version {\n        Version::parse(text).unwrap()\n    }\n    let _ = inner;\n    Version { major: 1, minor: 2 }\n}",
        ),
    )
}

#[test]
fn a_call_inside_a_nested_fn_of_parse_is_not_a_call_of_parse() -> Result<(), String> {
    assert_refused(
        Files::direct(),
        Files::direct().edit(
            "src/lib.rs",
            "    pub fn parse(text: &str) -> Result<Self, Error> {\n        Version::from_str(text)\n    }",
            "    pub fn parse(text: &str) -> Result<Self, Error> {\n        fn inner(text: &str) -> Result<Version, Error> {\n            Version::from_str(text)\n        }\n        let _ = inner;\n        Err(Error)\n    }",
        ),
    )
}

/// #21301: a `const` beside the call leaves the call where it was, so the
/// helper still runs `Version::parse`. An item that holds the call does not.
#[test]
fn a_const_beside_the_call_in_the_helper_body_keeps_the_chain() -> Result<(), String> {
    let beside = Files::helper().edit(
        "tests/util/mod.rs",
        "    Version::parse(text).unwrap()\n}\n\npub(super) fn version_err",
        "    const UNUSED: usize = 0;\n    Version::parse(text).unwrap()\n}\n\npub(super) fn version_err",
    )?;
    let findings = beside.findings()?;
    assert_no_exposed(&findings);
    assert_reach_only_class(&findings);
    assert_eq!(call_related(&findings), vec![TEST_NAME.to_string()]);
    Ok(())
}

// ---- #5334 repairs: a dead test or dead call does not relate (the direct
// spelling's liveness readings)

#[test]
fn an_ignored_test_does_not_relate_through_the_helper() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit("tests/test_version.rs", "#[test]", "#[test]\n#[ignore]"),
    )
}

#[test]
fn a_cfg_gated_helper_call_does_not_relate_through_the_helper() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "    let parsed = version(\"1.2\");\n",
            "    #[cfg(any())]\n    let _gated = version(\"1.2\");\n    let parsed = Version { major: 1, minor: 2 };\n",
        ),
    )
}

#[test]
fn an_inner_cfg_on_the_test_root_does_not_relate_through_the_helper() -> Result<(), String> {
    assert_refused(
        Files::helper(),
        Files::helper().edit(
            "tests/test_version.rs",
            "mod util;",
            "#![cfg(any())]\nmod util;",
        ),
    )
}

// ---- #5334 repairs: only `pub`, `pub(crate)` and `pub(super)` are visible

#[test]
fn only_pub_pub_crate_and_pub_super_helpers_are_visible_to_the_glob() -> Result<(), String> {
    for visible in ["pub fn version(", "pub(crate) fn version("] {
        let accepted =
            Files::helper().edit("tests/util/mod.rs", "pub(super) fn version(", visible)?;
        assert!(accepted.relates()?, "{visible} is visible to the glob");
    }
    for hidden in ["pub(self) fn version(", "pub(in crate::util) fn version("] {
        assert_refused(
            Files::helper(),
            Files::helper().edit("tests/util/mod.rs", "pub(super) fn version(", hidden),
        )?;
    }
    Ok(())
}

// ---- #15932 / #5334: a plain integration test's call of a lone private
// production function's name is a test helper, and may only add a relation

const MID_LIB: &str = "pub fn entry(x: i64) -> i64 {
    mid_b(x) + 1
}

fn mid_a(x: i64) -> i64 {
    leaf(x)
}

fn mid_b(x: i64) -> i64 {
    leaf(x)
}

pub fn use_a(x: i64) -> i64 {
    mid_a(x)
}

fn leaf(x: i64) -> i64 {
    x * 2
}
";

const MID_TEST: &str = "fn mid_a(x: i64) -> i64 {
    x
}

#[test]
fn t() {
    assert!(mid_a(2) > 0);
    assert!(mirror::entry(2) > 0);
}
";

fn mid_findings(lib: &str, test: &str, extra: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-private-entry-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let write = |relative: &str, text: &str| -> Result<(), String> {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write("tests/t.rs", test)?;
    for (relative, text) in extra {
        write(relative, text)?;
    }
    let line = lib
        .lines()
        .position(|line| line == "    x * 3")
        .map(|at| at + 1)
        .ok_or("premise: the changed line is in src/lib.rs")?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-    x * 2\n+    x * 3\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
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

fn changed_lib(lib: &str) -> String {
    lib.replace("    x * 2\n", "    x * 3\n")
}

/// The rule's gain: the helper `mid_a` of the test target is no entry, so the
/// one genuine chain through `entry` stands and relates the test.
#[test]
fn a_test_helper_named_like_a_private_caller_lets_the_real_chain_relate() -> Result<(), String> {
    let findings = mid_findings(&changed_lib(MID_LIB), MID_TEST, &[])?;
    assert!(
        any_related(&findings).iter().any(|name| name == "t"),
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .all(|finding| finding.class != ExposureClass::NoStaticPath),
        "{findings:?}"
    );
    Ok(())
}

/// No relation results from the rule alone, so the reading is the one the
/// baseline gives (no test reaches the owner), whatever the helper does.
#[test]
fn a_test_helper_alone_relates_nothing_and_reads_as_without_the_rule() -> Result<(), String> {
    let findings = mid_findings(
        &changed_lib(MID_LIB),
        "fn mid_a(x: i64) -> i64 {\n    x\n}\n\n#[test]\nfn t() {\n    assert!(mid_a(2) > 0);\n}\n",
        &[],
    )?;
    assert!(any_related(&findings).is_empty(), "{findings:?}");
    for finding in &findings {
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    }
    Ok(())
}

/// A public same-named function is a real entry of the integration test: the
/// rule never applies to it, so the helper's call keeps the baseline reading.
#[test]
fn a_public_function_with_the_helpers_name_keeps_the_baseline_reading() -> Result<(), String> {
    let findings = mid_findings(
        &changed_lib(&MID_LIB.replace("fn mid_a", "pub fn mid_a")),
        MID_TEST,
        &[],
    )?;
    assert!(any_related(&findings).is_empty(), "{findings:?}");
    Ok(())
}

/// Two production functions of one name keep the abstention that names both:
/// the rule needs a lone production definition.
#[test]
fn two_production_functions_of_the_helpers_name_keep_the_baseline_reading() -> Result<(), String> {
    let two = format!(
        "{}\npub mod other {{\n    pub fn mid_a(x: i64) -> i64 {{\n        x\n    }}\n}}\n",
        changed_lib(MID_LIB)
    );
    let findings = mid_findings(&two, MID_TEST, &[])?;
    assert!(any_related(&findings).is_empty(), "{findings:?}");
    Ok(())
}

/// A unit test of the same file calls the private function itself and relates
/// by its own route, whatever the integration-test helper does.
#[test]
fn a_unit_test_calling_the_private_function_keeps_its_relation() -> Result<(), String> {
    let unit = format!(
        "{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn unit() {{\n        assert!(mid_a(2) > 0);\n    }}\n}}\n",
        changed_lib(MID_LIB)
    );
    let findings = mid_findings(&unit, MID_TEST, &[])?;
    let any = any_related(&findings);
    assert!(any.iter().any(|name| name == "unit"), "{any:?}");
    Ok(())
}
