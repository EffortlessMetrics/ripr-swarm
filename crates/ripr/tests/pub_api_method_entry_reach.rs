//! Public-API controls for a changed private helper that tests reach only
//! through a public inherent method (#8999).
//!
//! The shape is a version-requirement crate: `VersionReq::matches` calls
//! `eval::matches_req(..)` (a module-qualified call), which calls
//! `matches_impl`, which calls the changed `matches_caret`. A test says
//! `req.matches(&version)` and never names any helper. The test reaches the
//! helper as `helper_owner_call` only when its receiver is syntactically
//! bound to `VersionReq`; anything less stays unrelated. The reach never
//! establishes `exposed`: the helper's result is not shown to be forwarded.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    ver.major >= cmp.major\n";
const NEW_LINE: &str = "    ver.major >= cmp.major + 1\n";

const LIB: &str = "mod eval;

pub struct Version {
    pub major: u64,
}

pub struct Comparator {
    pub major: u64,
}

pub struct VersionReq {
    pub comparators: Vec<Comparator>,
}

impl VersionReq {
    pub fn matches(&self, version: &Version) -> bool {
        eval::matches_req(&self.comparators, version)
    }
}
";

fn eval_source(line: &str) -> String {
    format!(
        "use crate::{{Comparator, Version}};

pub(crate) fn matches_req(comparators: &[Comparator], ver: &Version) -> bool {{
    for cmp in comparators {{
        if !matches_impl(cmp, ver) {{
            return false;
        }}
    }}
    true
}}

fn matches_impl(cmp: &Comparator, ver: &Version) -> bool {{
    matches_caret(cmp, ver)
}}

fn matches_caret(cmp: &Comparator, ver: &Version) -> bool {{
{line}}}
"
    )
}

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
    /// The directory that holds `root` when [`TempRepo::below_work_tree`]
    /// nested it, removed with it.
    outer: Option<PathBuf>,
}

impl TempRepo {
    /// A crate whose `src/lib.rs` is `lib` and whose `tests/api.rs` is
    /// `tests`, with `matches_caret` changed in `src/eval.rs`.
    fn create(lib: &str, tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-pubapi-method-entry-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"verreq\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write lib.rs failed: {error}"))?;
        let eval = eval_source(NEW_LINE);
        let changed_line = eval
            .lines()
            .position(|line| line == NEW_LINE.trim_end_matches('\n'))
            .map(|index| index + 1)
            .ok_or("premise: the changed line is in eval.rs")?;
        std::fs::write(root.join("src/eval.rs"), &eval)
            .map_err(|error| format!("write eval.rs failed: {error}"))?;
        std::fs::write(root.join("tests/api.rs"), tests)
            .map_err(|error| format!("write api.rs failed: {error}"))?;
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/eval.rs b/src/eval.rs
index 1111111..2222222 100644
--- a/src/eval.rs
+++ b/src/eval.rs
@@ -{changed_line},1 +{changed_line},1 @@
-{OLD_LINE}+{NEW_LINE}"
            ),
        )
        .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self {
            root,
            changed_line,
            outer: None,
        })
    }

    /// Add one more file below the crate root (#19134 controls).
    fn with_file(self, relative: &str, text: &str) -> Result<Self, String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {relative} directory failed: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {relative} failed: {error}"))?;
        Ok(self)
    }

    /// The same package moved to the member directory `m/` of a workspace
    /// whose root manifest is at the analysis root (#19992). Every file this
    /// repo holds moves; the diff names the member's path.
    fn into_workspace_member(self) -> Result<Self, String> {
        let member = self.root.join("m");
        std::fs::create_dir_all(&member)
            .map_err(|error| format!("create member directory failed: {error}"))?;
        let entries = std::fs::read_dir(&self.root)
            .map_err(|error| format!("read repo root failed: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("read repo entry failed: {error}"))?;
            let name = entry.file_name();
            if name == "m" || name == "diff.patch" {
                continue;
            }
            std::fs::rename(entry.path(), member.join(&name))
                .map_err(|error| format!("move {name:?} into the member failed: {error}"))?;
        }
        let manifest = member.join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest)
            .map_err(|error| format!("read member manifest failed: {error}"))?;
        let own = text.replace("\n[workspace]\n", "");
        if own == text {
            return Err("premise: the member manifest had its own [workspace] table".to_string());
        }
        std::fs::write(&manifest, own)
            .map_err(|error| format!("write member manifest failed: {error}"))?;
        std::fs::write(
            self.root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"m\"]\nresolver = \"2\"\n",
        )
        .map_err(|error| format!("write workspace manifest failed: {error}"))?;
        let diff_path = self.root.join("diff.patch");
        let diff = std::fs::read_to_string(&diff_path)
            .map_err(|error| format!("read diff failed: {error}"))?;
        std::fs::write(&diff_path, diff.replace("src/eval.rs", "m/src/eval.rs"))
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(self)
    }

    /// Move `m/src/eval.rs` into a second workspace member `n/` (#20001
    /// control): the changed helper then lives in another package than the
    /// `VersionReq::matches` caller and the test.
    fn with_eval_moved_to_other_member(self) -> Result<Self, String> {
        let member_eval = self.root.join("m/src/eval.rs");
        let other = self.root.join("n/src");
        std::fs::create_dir_all(&other)
            .map_err(|error| format!("create other member directory failed: {error}"))?;
        std::fs::rename(&member_eval, other.join("eval.rs"))
            .map_err(|error| format!("move eval.rs into the other member failed: {error}"))?;
        std::fs::write(
            self.root.join("n/Cargo.toml"),
            "[package]\nname = \"otherreq\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| format!("write other member manifest failed: {error}"))?;
        std::fs::write(
            other.join("lib.rs"),
            "mod eval;\n\npub struct Version {\n    pub major: u64,\n}\n\npub struct Comparator {\n    pub major: u64,\n}\n",
        )
        .map_err(|error| format!("write other member lib.rs failed: {error}"))?;
        std::fs::write(
            self.root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"m\", \"n\"]\nresolver = \"2\"\n",
        )
        .map_err(|error| format!("write workspace manifest failed: {error}"))?;
        let diff_path = self.root.join("diff.patch");
        let diff = std::fs::read_to_string(&diff_path)
            .map_err(|error| format!("read diff failed: {error}"))?;
        std::fs::write(&diff_path, diff.replace("m/src/eval.rs", "n/src/eval.rs"))
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(self)
    }

    /// Every finding the changed line produced.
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
            if !owner.is_some_and(|owner| owner.ends_with("::matches_caret")) {
                return Err(format!(
                    "premise: the finding is owned by matches_caret: {finding:?}"
                ));
            }
        }
        Ok(findings)
    }

    /// The same package moved to `top/pkg`, where `top/` is a git work tree
    /// (a `.git` entry) that also holds each `(path, text)` of `outer`; the
    /// analysis root stays the package (#19993).
    fn below_work_tree(mut self, outer: &[(&str, &str)]) -> Result<Self, String> {
        let top = self.root.with_extension("top");
        // Set first, so `Drop` also removes the work tree when setup fails.
        self.outer = Some(top.clone());
        let package = top.join("pkg");
        std::fs::create_dir_all(top.join(".git"))
            .map_err(|error| format!("create work tree failed: {error}"))?;
        std::fs::rename(&self.root, &package)
            .map_err(|error| format!("move package below the work tree failed: {error}"))?;
        self.root = package;
        for (relative, text) in outer {
            let path = top.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
        }
        Ok(self)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        if let Some(outer) = &self.outer {
            let _ = std::fs::remove_dir_all(outer);
        }
    }
}

/// Names of the tests some finding relates to the helper, by reason.
fn tests_by(findings: &[Finding], reason: RelationReason) -> Vec<String> {
    let mut names: Vec<String> = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .filter(|test| test.relation_reason == Some(reason))
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every test name any finding relates to the helper by a call-shaped reason.
fn call_related(findings: &[Finding]) -> Vec<String> {
    let mut names: Vec<String> = [
        RelationReason::HelperOwnerCall,
        RelationReason::DirectOwnerCall,
    ]
    .into_iter()
    .flat_map(|reason| tests_by(findings, reason))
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
            "reaching the helper through a public method never raises a class by itself: {finding:?}"
        );
    }
}

fn api_tests(body: &str) -> String {
    format!("use verreq::{{Comparator, Version, VersionReq}};\n\n{body}")
}

const LITERAL_RECEIVER: &str = "#[test]
fn caret_matches_a_newer_version() {
    let req = VersionReq {
        comparators: vec![Comparator { major: 1 }],
    };
    assert!(req.matches(&Version { major: 5 }));
    assert!(!req.matches(&Version { major: 0 }));
}
";

#[test]
fn a_typed_receiver_reaches_a_private_helper_through_the_public_method() -> Result<(), String> {
    let repo = TempRepo::create(LIB, &api_tests(LITERAL_RECEIVER))?;
    let findings = repo.findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["caret_matches_a_newer_version"],
        "{findings:?}"
    );
    // The reach is real but the helper's result is not shown to reach the
    // assertion, so the class stays below exposed: it was no_static_path.
    for finding in &findings {
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn an_annotated_receiver_reaches_the_helper_too() -> Result<(), String> {
    let repo = TempRepo::create(
        LIB,
        &api_tests(
            "fn make() -> VersionReq {
    VersionReq { comparators: Vec::new() }
}

#[test]
fn annotated_receiver() {
    let req: VersionReq = make();
    assert!(!req.matches(&Version { major: 0 }));
}
",
        ),
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["annotated_receiver"],
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_factory_receiver_without_a_type_annotation_stays_unrelated() -> Result<(), String> {
    let repo = TempRepo::create(
        LIB,
        &api_tests(
            "fn make() -> VersionReq {
    VersionReq { comparators: Vec::new() }
}

#[test]
fn factory_receiver() {
    let req = make();
    assert!(!req.matches(&Version { major: 0 }));
}
",
        ),
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_same_named_method_on_a_str_is_not_the_public_method() -> Result<(), String> {
    let repo = TempRepo::create(
        LIB,
        &api_tests(
            "#[test]
fn counts_substrings() {
    let text = \"caret caret\";
    assert_eq!(text.matches(\"caret\").count(), 2);
}
",
        ),
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_second_method_with_the_entry_name_still_relates_a_receiver_typed_as_the_entry_type()
-> Result<(), String> {
    // #19010: uniqueness is per resolved impl type, so a struct-literal receiver
    // declared as `VersionReq` is not confused with `Other::matches`.
    let repo = TempRepo::create(&second_matches_lib(), &api_tests(LITERAL_RECEIVER))?;
    let findings = repo.findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["caret_matches_a_newer_version"],
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_second_method_with_the_entry_name_fails_closed_for_an_unresolved_receiver()
-> Result<(), String> {
    let repo = TempRepo::create(
        &second_matches_lib(),
        &api_tests(
            "#[test]
fn caret_matches_a_newer_version() {
    let req = build_req();
    assert!(req.matches(&Version { major: 5 }));
}
",
        ),
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

fn second_matches_lib() -> String {
    format!(
        "{LIB}
pub struct Other;

impl Other {{
    pub fn matches(&self) -> bool {{
        true
    }}
}}
"
    )
}

#[test]
fn a_receiver_type_renamed_from_a_foreign_import_stays_unrelated() -> Result<(), String> {
    let repo = TempRepo::create(
        LIB,
        "use other_crate::Req as VersionReq;
use verreq::{Comparator, Version};

#[test]
fn foreign_receiver() {
    let req = VersionReq {
        comparators: vec![Comparator { major: 1 }],
    };
    assert!(req.matches(&Version { major: 5 }));
}
",
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_call_spelled_through_an_imported_module_name_fails_closed() -> Result<(), String> {
    // `eval` here may be another module: the import rebinds the first path
    // segment, so the hop below `matches` does not bind.
    let lib = LIB.replace(
        "mod eval;\n",
        "mod eval;\nuse elsewhere::eval as imported;\n",
    );
    let lib = lib.replace("eval::matches_req", "imported::matches_req");
    let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

fn assert_unrelated(repo: &TempRepo) -> Result<(), String> {
    let findings = repo.findings()?;
    assert!(call_related(&findings).is_empty(), "{findings:?}");
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn an_unrenamed_foreign_receiver_import_never_borrows_the_owner() -> Result<(), String> {
    let tests = format!(
        "use other_crate::VersionReq;\nuse verreq::{{Comparator, Version}};\n{LITERAL_RECEIVER}"
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_foreign_ufcs_call_does_not_borrow_a_genuine_unused_import() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn foreign_call() {\n    assert!(other_crate::VersionReq::matches(&other_crate::VersionReq::default(), &Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_factory_named_new_does_not_establish_the_returned_receiver() -> Result<(), String> {
    let lib = format!(
        "{LIB}\nimpl VersionReq {{\n    pub fn new() -> other_crate::VersionReq {{ other_crate::VersionReq::default() }}\n}}\n"
    );
    let tests = api_tests(
        "#[test]\nfn foreign_factory() {\n    let req = VersionReq::new();\n    assert!(req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn a_qualified_constructor_return_must_name_the_impl_type() -> Result<(), String> {
    let lib =
        include_str!("../../../fixtures/rust_constructor_returns_sibling_type/input/src/lib.rs");
    let tests =
        include_str!("../../../fixtures/rust_constructor_returns_sibling_type/input/tests/api.rs");
    for (signature, call, fallible) in [
        ("create()", "create()", false),
        ("default()", "default()", false),
        ("from(_: u8)", "from(0)", false),
        ("try_from(_: u8)", "try_from(0).unwrap()", true),
    ] {
        let tests = tests.replace("String::create()", &format!("String::{call}"));
        for (ty, value, reaches) in [
            (
                "crate::sibling::String",
                "std::string::String::from(\"match\")",
                false,
            ),
            (
                "crate::String",
                "Self { comparators: vec![Comparator { major: 1 }] }",
                true,
            ),
        ] {
            let (ty, value) = if fallible {
                (format!("Result<{ty}, u8>"), format!("Ok({value})"))
            } else {
                (ty.to_owned(), value.to_owned())
            };
            let lib = lib
                .replace(
                    "create() -> crate::sibling::String",
                    &format!("{signature} -> {ty}"),
                )
                .replace("std::string::String::from(\"match\")", &value);
            let findings = TempRepo::create(&lib, &tests)?.findings()?;
            if reaches {
                assert_eq!(
                    tests_by(&findings, RelationReason::HelperOwnerCall),
                    ["from_factory"],
                    "{call}: {findings:?}"
                );
            } else {
                assert!(call_related(&findings).is_empty(), "{call}: {findings:?}");
            }
            assert_no_exposed(&findings);
        }
    }
    Ok(())
}

#[test]
fn trait_constructor_fallback_requires_distinct_competing_impls() -> Result<(), String> {
    let fixture =
        include_str!("../../../fixtures/rust_constructor_returns_sibling_type/input/src/lib.rs");
    let tests =
        include_str!("../../../fixtures/rust_constructor_returns_sibling_type/input/tests/api.rs")
            .replace("String::create()", "String::default()");
    let (types, _) = fixture
        .split_once("impl String {\n    pub fn create()")
        .ok_or_else(|| "the fixture library lost its `impl String` constructor".to_owned())?;
    let factory =
        "pub fn default() -> crate::sibling::String { std::string::String::from(\"match\") }";
    for header in [
        "impl r#String",
        "type Alias = String;\nimpl Alias",
        "use self::String as Alias;\nimpl Alias",
    ] {
        let lib = format!("{types}{header} {{ {factory} }}\n");
        assert_unrelated(&TempRepo::create(&lib, &tests)?)?;
    }

    // A member of a different type never competes with the standard trait,
    // whether or not it takes `self`, and whether or not that type is generic.
    let own_default = "impl Default for String {\n    fn default() -> Self { Self { comparators: vec![Comparator { major: 1 }] } }\n}\n";
    for other in [
        format!("pub struct Other;\nimpl Other {{ {factory} }}\n"),
        "pub struct Other;\nimpl Other { pub fn default(&self) -> u8 { 0 } }\n".to_owned(),
        "pub struct Other<T>(pub T);\nimpl<T: Copy> Other<T> { pub fn default(value: T) -> Other<T> { Other(value) } }\n"
            .to_owned(),
        "pub struct Other<'a>(pub &'a str);\nimpl<'a> Other<'a> { pub fn default(value: &'a str) -> Other<'a> { Other(value) } }\n"
            .to_owned(),
    ] {
        let lib = format!("{types}{other}{own_default}");
        let findings = TempRepo::create(&lib, &tests)?.findings()?;
        assert_eq!(
            tests_by(&findings, RelationReason::HelperOwnerCall),
            ["from_factory"],
            "{other}"
        );
        assert_no_exposed(&findings);
    }

    // The other type may carry a custom derive or sit in a gated module.
    let lib = format!("{types}mod extra;\n{own_default}");
    let findings = TempRepo::create(&lib, &tests)?
        .with_file(
            "src/extra.rs",
            "#[derive(serde::Serialize)]\npub struct Other<T>(pub T);\nimpl<T> Other<T> { pub fn default(value: T) -> Other<T> { Other(value) } }\n#[cfg(test)]\nmod tests {\n    struct Fake;\n    impl Fake { fn default() -> u8 { 0 } }\n}\n",
        )?
        .findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["from_factory"]
    );
    assert_no_exposed(&findings);

    // Neither a namesake in another module nor a gated declaration says what
    // the impl's own name means.
    let gated = format!(
        "{types}#[cfg(feature = \"wide\")]\npub struct Other;\n#[cfg(not(feature = \"wide\"))]\npub type Other = String;\nimpl Other {{ {factory} }}\n"
    );
    assert_unrelated(&TempRepo::create(&gated, &tests)?)?;
    let lib = format!(
        "{types}pub struct Other<T>(pub T);\npub mod nested {{\n    pub type Other = super::String;\n    impl Other {{ {factory} }}\n}}\n"
    );
    assert_unrelated(&TempRepo::create(&lib, &tests)?)?;
    Ok(())
}

#[test]
fn a_block_local_crate_alias_does_not_borrow_the_library_module() -> Result<(), String> {
    let lib = LIB.replace(
        "        eval::matches_req",
        "        extern crate other_crate as eval;\n        eval::matches_req",
    );
    assert_unrelated(&TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?)
}

#[test]
fn a_block_local_type_alias_does_not_borrow_the_library_module() -> Result<(), String> {
    let lib = LIB.replace(
        "        eval::matches_req",
        "        type eval = other_crate::Eval;\n        eval::matches_req",
    );
    assert_unrelated(&TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?)
}

#[test]
fn a_unicode_qualifier_neither_panics_nor_borrows_an_ascii_namesake() -> Result<(), String> {
    let lib = LIB.replace("eval::matches_req", "óeval::matches_req");
    assert_unrelated(&TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?)
}

#[test]
fn a_sibling_type_namesake_does_not_borrow_the_owner_method() -> Result<(), String> {
    let lib = format!(
        "{LIB}\npub mod sibling {{\n    pub struct VersionReq {{ pub comparators: Vec<super::Comparator> }}\n}}\n"
    );
    let tests = format!(
        "use verreq::sibling::VersionReq;\nuse verreq::{{Comparator, Version}};\n{LITERAL_RECEIVER}"
    );
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn a_nested_test_module_keeps_its_explicit_owner_import() -> Result<(), String> {
    let tests = format!("mod nested {{\n{}\n}}\n", api_tests(LITERAL_RECEIVER));
    let findings = TempRepo::create(LIB, &tests)?.findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["caret_matches_a_newer_version"]
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn an_inner_receiver_binding_does_not_type_an_outer_namesake() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn outer_receiver() {\n    let req = make_foreign();\n    { let req: VersionReq = make_own(); let _ = req; }\n    assert!(req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_closure_receiver_does_not_borrow_an_outer_type() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn closure_receiver() {\n    let req: VersionReq = make_own();\n    let checks = foreign_values().map(|req| req.matches(&Version { major: 5 })).collect::<Vec<_>>();\n    assert!(checks[0]);\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_statement_macro_cannot_inject_a_qualified_hop_binding() -> Result<(), String> {
    let lib = LIB.replace(
        "        eval::matches_req",
        "        other_crate::bind_eval!();\n        eval::matches_req",
    );
    assert_unrelated(&TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?)
}

#[test]
fn a_statement_macro_cannot_inject_the_receiver_type() -> Result<(), String> {
    let tests = api_tests(
        &LITERAL_RECEIVER.replace("    let req", "    other_crate::bind_type!();\n    let req"),
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_later_binding_does_not_type_an_earlier_receiver_call() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn earlier_receiver() {\n    let req = make_foreign();\n    assert!(req.matches(&Version { major: 5 }));\n    let req: VersionReq = make_own();\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_macro_argument_closure_does_not_borrow_an_outer_receiver_type() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn hidden_closure() {\n    let req: VersionReq = make_own();\n    assert!((|req| req.matches(&Version { major: 5 }))(make_foreign()));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_matches_pattern_does_not_borrow_an_outer_receiver_type() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn pattern_receiver() {\n    let req: VersionReq = make_own();\n    assert!(matches!(make_foreign(), req if req.matches(&Version { major: 5 })));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn stringified_method_tokens_do_not_establish_reach() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn inert_method() {\n    let req: VersionReq = make_own();\n    assert_eq!(stringify!(req.matches(&Version { major: 5 })), \"text\");\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_raw_receiver_binding_is_the_same_shadowing_name() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn raw_shadow() {\n    let req: VersionReq = make_own();\n    let r#req = make_foreign();\n    assert!(req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn stringified_qualified_helper_tokens_do_not_establish_reach() -> Result<(), String> {
    let lib = LIB.replace("        eval::matches_req(&self.comparators, version)", "        let _text = stringify!(eval::matches_req(&self.comparators, version));\n        false");
    assert_unrelated(&TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?)
}

#[test]
fn a_unicode_receiver_does_not_borrow_an_ascii_suffix_binding() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn unicode_receiver() {\n    let req: VersionReq = make_own();\n    let óreq = make_foreign();\n    assert!(óreq.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_field_receiver_does_not_borrow_a_local_namesake() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn field_receiver() {\n    let req: VersionReq = make_own();\n    let holder = make_holder();\n    assert!(holder.req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_qualified_value_receiver_does_not_borrow_a_local_namesake() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn qualified_receiver() {\n    let req: VersionReq = make_own();\n    assert!(foreign::req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_nested_import_cannot_replace_the_annotated_receiver() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn imported_receiver() {\n    let req: VersionReq = make_own();\n    { use foreign::req; assert!(req.matches(&Version { major: 5 })); }\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_nested_const_cannot_replace_the_annotated_receiver() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn constant_receiver() {\n    let req: VersionReq = make_own();\n    { const req: Foreign = FOREIGN; assert!(req.matches(&Version { major: 5 })); }\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn an_assertion_block_static_cannot_replace_the_annotated_receiver() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn static_receiver() {\n    let req: VersionReq = make_own();\n    assert!({ static req: Foreign = FOREIGN; req.matches(&Version { major: 5 }) });\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn generic_specializations_do_not_share_a_plain_impl_owner() -> Result<(), String> {
    let lib = LIB.replace(
        "pub struct VersionReq {",
        "pub struct VersionReq<const N: usize = 0> {",
    );
    let tests = api_tests(
        "use external::Matches;\n#[test]\nfn specialized_receiver() {\n    let req: VersionReq<1> = make_other_specialization();\n    assert!(req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn an_imported_trait_may_precede_the_inherent_receiver_candidate() -> Result<(), String> {
    let tests = format!("use external::Matches;\n{}", api_tests(LITERAL_RECEIVER));
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn an_underscore_trait_import_still_participates_in_dispatch() -> Result<(), String> {
    let tests = format!(
        "use external::Matches as _;\n{}",
        api_tests(LITERAL_RECEIVER)
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_prelude_consuming_method_may_precede_an_inherent_shared_receiver() -> Result<(), String> {
    let lib = LIB.replace("fn matches(", "fn into_future(");
    let tests = api_tests(&LITERAL_RECEIVER.replace(".matches(", ".into_future("));
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn a_mutable_owner_receiver_is_outside_the_bounded_entry_shape() -> Result<(), String> {
    let lib = LIB.replace("matches(&self", "matches(&mut self");
    let tests = api_tests(&LITERAL_RECEIVER.replace("let req", "let mut req"));
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn a_ref_pattern_does_not_bind_a_by_value_receiver() -> Result<(), String> {
    let tests = api_tests(&LITERAL_RECEIVER.replace("let req", "let ref req"));
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_reference_annotation_is_outside_the_bounded_entry_shape() -> Result<(), String> {
    let tests = api_tests(
        "#[test]\nfn borrowed_receiver() {\n    let req: &VersionReq = borrow_own();\n    assert!(req.matches(&Version { major: 5 }));\n}\n",
    );
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn an_inactive_data_declaration_does_not_hide_a_trait_reexport() -> Result<(), String> {
    let lib =
        format!("{LIB}\n#[cfg(any())]\npub struct Extra;\npub use external::Matches as Extra;\n");
    let tests = format!("use verreq::Extra;\n{}", api_tests(LITERAL_RECEIVER));
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn an_attribute_cannot_change_an_imported_data_declaration_into_a_trait() -> Result<(), String> {
    let lib = format!("{LIB}\n#[external::rewrite]\npub struct Extra;\n");
    let tests = format!("use verreq::Extra;\n{}", api_tests(LITERAL_RECEIVER));
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

#[test]
fn an_attribute_cannot_replace_the_test_receiver_bindings() -> Result<(), String> {
    let tests = api_tests(&LITERAL_RECEIVER.replace("#[test]", "#[test]\n#[external::rewrite]"));
    assert_unrelated(&TempRepo::create(LIB, &tests)?)
}

#[test]
fn a_grouped_self_import_does_not_borrow_a_test_only_data_declaration() -> Result<(), String> {
    let lib =
        format!("{LIB}\n#[cfg(test)]\npub struct Extra;\npub use external::Extra::{{self}};\n");
    let tests = format!("use verreq::Extra;\n{}", api_tests(LITERAL_RECEIVER));
    assert_unrelated(&TempRepo::create(&lib, &tests)?)
}

/// #16976: the receiver is built by another associated fn of the entry's own
/// impl. `VersionReq::parse(..)` returning `Self`, and `..unwrap()` on one
/// returning `Result<Self, _>`, type the receiver through the shared
/// owner-pin receiver reader, so the test reaches the helper. Was
/// no_static_path on dtolnay/semver.
#[test]
fn an_associated_constructor_receiver_reaches_the_helper() -> Result<(), String> {
    for (label, constructor, initializer) in [
        (
            "self",
            "pub fn parse(major: u64) -> Self { VersionReq { comparators: vec![Comparator { major }] } }",
            "VersionReq::parse(1)",
        ),
        (
            "unwrapped result",
            "pub fn parse(major: u64) -> Result<VersionReq, String> { Ok(VersionReq { comparators: vec![Comparator { major }] }) }",
            "VersionReq::parse(1).unwrap()",
        ),
    ] {
        let lib = format!("{LIB}\nimpl VersionReq {{\n    {constructor}\n}}\n");
        let tests = api_tests(&format!(
            "#[test]\nfn parsed_receiver() {{\n    let req = {initializer};\n    assert!(req.matches(&Version {{ major: 5 }}));\n    assert!(!req.matches(&Version {{ major: 0 }}));\n}}\n"
        ));
        let findings = TempRepo::create(&lib, &tests)?.findings()?;
        assert_eq!(
            tests_by(&findings, RelationReason::HelperOwnerCall),
            ["parsed_receiver"],
            "{label}: {findings:?}"
        );
        assert_no_exposed(&findings);
    }
    Ok(())
}

/// #16976 controls: an associated fn of the impl that returns another type
/// (including a foreign type with the same base name inside a `Result`), or an
/// `Option<Self>` that is never unwrapped, does not type the receiver.
#[test]
fn an_associated_fn_that_does_not_return_the_type_stays_unrelated() -> Result<(), String> {
    for (label, constructor, initializer) in [
        (
            "other type",
            "pub fn first(major: u64) -> Comparator { Comparator { major } }",
            "VersionReq::first(1)",
        ),
        (
            "foreign result",
            "pub fn parse(major: u64) -> Result<other_crate::VersionReq, String> { let _ = major; Err(String::new()) }",
            "VersionReq::parse(1).unwrap()",
        ),
        (
            "option kept",
            "pub fn maybe(major: u64) -> Option<Self> { Some(VersionReq { comparators: vec![Comparator { major }] }) }",
            "VersionReq::maybe(1)",
        ),
    ] {
        let lib = format!("{LIB}\nimpl VersionReq {{\n    {constructor}\n}}\n");
        let tests = api_tests(&format!(
            "#[test]\nfn other_receiver() {{\n    let req = {initializer};\n    assert!(req.matches(&Version {{ major: 5 }}));\n}}\n"
        ));
        let findings = TempRepo::create(&lib, &tests)?.findings()?;
        assert!(call_related(&findings).is_empty(), "{label}: {findings:?}");
        assert_no_exposed(&findings);
    }
    Ok(())
}

fn assert_related(repo: &TempRepo, label: &str) -> Result<(), String> {
    let findings = repo.findings()?;
    assert_eq!(
        tests_by(&findings, RelationReason::HelperOwnerCall),
        ["caret_matches_a_newer_version"],
        "{label}: {findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

/// #19134 row 1: attributes that cannot add, remove, rename or replace items
/// no longer refuse the entry route, wherever they sit.
#[test]
fn item_preserving_attributes_keep_the_entry_route() -> Result<(), String> {
    let tests = api_tests(LITERAL_RECEIVER);
    for (label, lib, tests) in [
        (
            "derive on the type",
            LIB.replace(
                "pub struct VersionReq",
                "#[derive(Clone, Debug, PartialEq, Hash)]\npub struct VersionReq",
            ),
            tests.clone(),
        ),
        (
            "qualified std derive",
            LIB.replace(
                "pub struct VersionReq",
                "#[derive(std::clone::Clone, core::fmt::Debug)]\npub struct VersionReq",
            ),
            tests.clone(),
        ),
        (
            "derive on a sibling item",
            LIB.replace(
                "pub struct Version ",
                "#[derive(Clone, Copy)]\npub struct Version ",
            ),
            tests.clone(),
        ),
        (
            "non_exhaustive",
            LIB.replace(
                "pub struct VersionReq",
                "#[non_exhaustive]\npub struct VersionReq",
            ),
            tests.clone(),
        ),
        (
            "repr, inline and must_use",
            LIB.replace("pub struct VersionReq", "#[repr(C)]\npub struct VersionReq")
                .replace(
                    "    pub fn matches",
                    "    #[inline]\n    #[must_use]\n    pub fn matches",
                ),
            tests.clone(),
        ),
        (
            "track_caller on a test-file helper",
            LIB.to_string(),
            format!("{tests}\n#[track_caller]\nfn helper() {{}}\n"),
        ),
    ] {
        assert_related(&TempRepo::create(&lib, &tests)?, label)?;
    }
    Ok(())
}

/// #19134 row 1 controls: a custom derive, a proc-macro attribute or a cfg on
/// the type, the impl or the method can replace or drop the entry, so it stays
/// unrelated.
#[test]
fn item_rewriting_attributes_keep_the_entry_unrelated() -> Result<(), String> {
    for (label, lib) in [
        (
            "custom derive",
            LIB.replace(
                "pub struct VersionReq",
                "#[derive(Serialize)]\npub struct VersionReq",
            ),
        ),
        (
            "builtin beside custom derive",
            LIB.replace(
                "pub struct VersionReq",
                "#[derive(Clone, Serialize)]\npub struct VersionReq",
            ),
        ),
        (
            "unknown attribute on the type",
            LIB.replace("pub struct VersionReq", "#[my_attr]\npub struct VersionReq"),
        ),
        (
            "unknown attribute on the impl",
            LIB.replace("impl VersionReq", "#[my_attr]\nimpl VersionReq"),
        ),
        (
            "unknown attribute on the method",
            LIB.replace("    pub fn matches", "    #[my_attr]\n    pub fn matches"),
        ),
        (
            "cfg feature on the type",
            LIB.replace(
                "pub struct VersionReq",
                "#[cfg(feature = \"x\")]\npub struct VersionReq",
            ),
        ),
        (
            "cfg feature on the impl",
            LIB.replace(
                "impl VersionReq",
                "#[cfg(feature = \"x\")]\nimpl VersionReq",
            ),
        ),
        (
            "cfg_attr custom derive",
            LIB.replace(
                "pub struct VersionReq",
                "#[cfg_attr(feature = \"x\", derive(Custom))]\npub struct VersionReq",
            ),
        ),
        (
            "cfg_attr path on a module",
            format!("{LIB}\n#[cfg_attr(feature = \"x\", path = \"other.rs\")]\nmod other;\n"),
        ),
        (
            "macro_rules item emitting the type",
            format!("{LIB}\nmacro_rules! make {{ () => {{ pub struct VersionReq; }} }}\n"),
        ),
        (
            "macro_rules item emitting the method",
            format!("{LIB}\nmacro_rules! make {{ () => {{ pub fn matches() {{}} }} }}\n"),
        ),
    ] {
        let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?;
        let findings = repo.findings()?;
        assert!(call_related(&findings).is_empty(), "{label}: {findings:?}");
        assert_no_exposed(&findings);
    }
    Ok(())
}

/// #19134 row 2: a `cfg_attr` that only introduces inert attributes cannot gate
/// the item away, and `extern crate` only competes for the name it binds.
#[test]
fn inert_crate_level_attributes_and_extern_crates_keep_the_entry_route() -> Result<(), String> {
    for (label, lib) in [
        (
            "docsrs feature(doc_cfg)",
            format!("#![cfg_attr(docsrs, feature(doc_cfg))]\n{LIB}"),
        ),
        (
            "no_std unless std",
            format!("#![cfg_attr(not(feature = \"std\"), no_std)]\n{LIB}"),
        ),
        ("extern crate alloc", format!("extern crate alloc;\n{LIB}")),
        (
            "extern crate with an alias",
            format!("extern crate alloc as heap;\n{LIB}"),
        ),
    ] {
        assert_related(
            &TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?,
            label,
        )?;
    }
    Ok(())
}

/// #19134 row 2 controls.
#[test]
fn gating_crate_attributes_and_name_binding_extern_crates_stay_unrelated() -> Result<(), String> {
    for (label, lib) in [
        (
            "plain crate cfg",
            format!("#![cfg(feature = \"x\")]\n{LIB}"),
        ),
        (
            "cfg_attr introducing a path remap",
            format!("#![cfg_attr(feature = \"x\", path = \"o.rs\")]\n{LIB}"),
        ),
        (
            "macro_use extern crate",
            format!("#[macro_use]\nextern crate alloc;\n{LIB}"),
        ),
        (
            "extern crate aliased to the type name",
            format!("extern crate alloc as VersionReq;\n{LIB}"),
        ),
    ] {
        let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?;
        let findings = repo.findings()?;
        assert!(call_related(&findings).is_empty(), "{label}: {findings:?}");
        assert_no_exposed(&findings);
    }
    Ok(())
}

/// #19134 row 3: a test-file import that cannot bind the type's name or bring
/// a trait carrying the entry method into scope leaves the route open.
#[test]
fn an_unrelated_std_import_keeps_the_entry_route() -> Result<(), String> {
    for (label, extra) in [
        ("collection", "use std::collections::HashMap;\n"),
        (
            "renamed collection",
            "use std::collections::HashMap as Map;\n",
        ),
        ("module", "use std::fmt;\n"),
        ("function", "use std::mem::swap;\n"),
        (
            "hash traits without the method",
            "use std::hash::{Hash, Hasher};\n",
        ),
    ] {
        let tests = format!("{extra}{}", api_tests(LITERAL_RECEIVER));
        assert_related(&TempRepo::create(LIB, &tests)?, label)?;
    }
    // Twin of the `std::hash::Hash` control below: the same method name is
    // related when nothing imports a trait that carries it.
    let lib = LIB.replace("fn matches", "fn hash");
    let tests = format!(
        "use std::fmt;\n{}",
        api_tests(&LITERAL_RECEIVER.replace(".matches(", ".hash("))
    );
    assert_related(
        &TempRepo::create(&lib, &tests)?,
        "hash method, no trait import",
    )
}

/// #19134 row 3 controls: an import that rebinds the type's name, may bring a
/// trait with the method, hides its binding, or is a glob stays unrelated. A
/// glob is refused even beside an explicit import of the type: the receiver is
/// typed by value, so an imported trait method taking `self` would be probed
/// before the inherent `&self` method.
#[test]
fn imports_that_can_rebind_or_redirect_stay_unrelated() -> Result<(), String> {
    let body = LITERAL_RECEIVER;
    let lib_with_other = format!("{LIB}\npub struct Other;\n");
    for (label, lib, tests) in [
        (
            "foreign import of the type name",
            LIB.to_string(),
            format!("use other_crate::VersionReq;\n{}", api_tests(body)),
        ),
        (
            "renamed to the type name",
            lib_with_other.clone(),
            format!("use verreq::{{Comparator, Version, Other as VersionReq}};\n\n{body}"),
        ),
        (
            "foreign trait",
            LIB.to_string(),
            format!("use other_crate::Matches;\n{}", api_tests(body)),
        ),
        (
            "std trait that carries the method",
            LIB.replace("fn matches", "fn hash"),
            format!(
                "use std::hash::Hash;\n{}",
                api_tests(&body.replace(".matches(", ".hash("))
            ),
        ),
        (
            "unlisted std trait",
            LIB.to_string(),
            format!("use std::ops::Add;\n{}", api_tests(body)),
        ),
        (
            "underscore import",
            LIB.to_string(),
            format!("use std::fmt::Debug as _;\n{}", api_tests(body)),
        ),
        (
            "block-scoped import",
            LIB.to_string(),
            api_tests(&body.replace("let req", "use std::mem::swap;\n    let req")),
        ),
        (
            "glob with no explicit import of the type",
            LIB.to_string(),
            format!("use verreq::*;\n\n{body}"),
        ),
        (
            "glob beside an explicit import of the type",
            LIB.to_string(),
            format!("use verreq::*;\n{}", api_tests(body)),
        ),
        (
            "glob plus a local type of the same name",
            LIB.to_string(),
            format!(
                "use verreq::*;\nstruct VersionReq {{ comparators: Vec<Comparator> }}\n\n{body}"
            ),
        ),
    ] {
        let repo = TempRepo::create(&lib, &tests)?;
        let findings = repo.findings()?;
        assert!(call_related(&findings).is_empty(), "{label}: {findings:?}");
        assert_no_exposed(&findings);
    }
    Ok(())
}

fn assert_still_unrelated(repo: &TempRepo, label: &str) -> Result<(), String> {
    let findings = repo.findings()?;
    assert!(call_related(&findings).is_empty(), "{label}: {findings:?}");
    assert_no_exposed(&findings);
    Ok(())
}

const DERIVED_LIB_MARKER: &str = "pub struct VersionReq";

fn lib_with_derive(prefix: &str, derive: &str) -> String {
    format!(
        "{prefix}{}",
        LIB.replace(
            DERIVED_LIB_MARKER,
            &format!("#[derive({derive})]\n{DERIVED_LIB_MARKER}")
        )
    )
}

/// #19134 review blocker: `derive` and the derivable trait names are prelude
/// macros, so an import, a `#[macro_use] extern crate`, a foreign glob or a
/// local `mod std` can bind them to a procedural macro that emits a trait
/// carrying the entry method. Each shape keeps the entry unrelated, wherever
/// in the workspace the rebinding sits.
#[test]
fn a_rebound_derive_name_keeps_the_entry_unrelated() -> Result<(), String> {
    for (label, lib) in [
        (
            "imported derive macro",
            lib_with_derive("use my_macros::Clone;\n", "Clone"),
        ),
        (
            "derive macro imported under another builtin name",
            lib_with_derive("use my_macros::Shape as Debug;\n", "Debug"),
        ),
        (
            "re-exported derive macro",
            lib_with_derive("pub use my_macros::Hash;\n", "Hash"),
        ),
        (
            "imported `derive` attribute",
            lib_with_derive("use my_macros::derive;\n", "Clone"),
        ),
        (
            "macro_use extern crate",
            lib_with_derive("#[macro_use]\nextern crate my_macros;\n", "Clone"),
        ),
        (
            "extern crate renamed to a std root",
            lib_with_derive("extern crate my_macros as core;\n", "core::clone::Clone"),
        ),
        (
            "local mod std behind a qualified derive",
            lib_with_derive(
                "mod std { pub mod clone { pub use my_macros::Clone; } }\n",
                "std::clone::Clone",
            ),
        ),
        (
            "foreign glob in the deriving file",
            lib_with_derive("use my_macros::*;\n", "Clone"),
        ),
        (
            "derive name imported from a crate path",
            lib_with_derive("use crate::shapes::Debug;\n", "Debug"),
        ),
        (
            "comment inside the import path",
            lib_with_derive("use my_macros::/**/Clone;\n", "Clone"),
        ),
        (
            "non-ASCII segment in the import path",
            lib_with_derive("use my_macros::\u{fc}n\u{ef}::Clone;\n", "Clone"),
        ),
        (
            "cfg_attr macro_use extern crate beside the type",
            format!("#[cfg_attr(all(), macro_use)]\nextern crate my_macros;\n{LIB}"),
        ),
        (
            "derive name imported through alloc",
            lib_with_derive("extern crate alloc;\nuse alloc::fmt::Debug;\n", "Debug"),
        ),
    ] {
        let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?;
        assert_still_unrelated(&repo, label)?;
    }
    // The rebinding sits in another library file.
    let repo = TempRepo::create(
        &lib_with_derive("mod shapes;\n", "Clone"),
        &api_tests(LITERAL_RECEIVER),
    )?
    .with_file(
        "src/shapes.rs",
        "use my_macros::Clone;\n#[derive(Clone)]\npub struct Shape;\n",
    )?;
    assert_still_unrelated(&repo, "rebinding in another library file")?;
    // Cargo binds `core` to another package; no source file shows it.
    for (label, lib) in [
        (
            "qualified derive through a dependency renamed to core",
            lib_with_derive("", "core::clone::Clone"),
        ),
        (
            "derive name imported from a dependency renamed to core",
            lib_with_derive("use core::Clone;\n", "Clone"),
        ),
    ] {
        let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?.with_file(
            "Cargo.toml",
            "[package]\nname = \"verreq\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ncore = { package = \"my_macros\", path = \"../my_macros\" }\n\n[workspace]\n",
        )?;
        assert_still_unrelated(&repo, label)?;
    }
    // The rebinding and a derive sit in the test file.
    let tests = format!(
        "use my_macros::Clone;\n#[derive(Clone)]\nstruct Local;\n{}",
        api_tests(LITERAL_RECEIVER)
    );
    assert_still_unrelated(
        &TempRepo::create(LIB, &tests)?,
        "rebinding in the test file",
    )?;
    // A `crate::` glob in the deriving file can relay a foreign glob.
    let repo = TempRepo::create(
        &lib_with_derive("mod shapes;\nuse crate::shapes::*;\n", "Clone"),
        &api_tests(LITERAL_RECEIVER),
    )?
    .with_file("src/shapes.rs", "pub use my_macros::*;\n")?;
    assert_still_unrelated(&repo, "crate glob relaying a foreign glob")
}

/// The positive twins of the rebinding controls: std's own items under their
/// own names leave a builtin derive as std's.
#[test]
fn std_imports_of_derive_names_keep_the_entry_route() -> Result<(), String> {
    for (label, lib) in [
        (
            "std::fmt::Debug imported beside derive(Debug)",
            lib_with_derive("use std::fmt::Debug;\n", "Debug"),
        ),
        (
            "core::hash::{Hash, Hasher} beside derive(Hash)",
            lib_with_derive("use core::hash::{Hash, Hasher};\n", "Hash"),
        ),
        (
            "extern crate alloc and a function named alloc",
            lib_with_derive(
                "extern crate alloc;\nuse crate::alloc::alloc::alloc;\n",
                "Clone",
            ),
        ),
    ] {
        assert_related(
            &TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?,
            label,
        )?;
    }
    Ok(())
}

/// #19134 row 1 (semver's `#[cfg(feature = "serde")] mod serde;`): a gate on an
/// out-of-line module declaration cannot redefine the entry. A gate on an
/// inline module or on another item still refuses.
#[test]
fn a_gated_out_of_line_module_keeps_the_entry_route() -> Result<(), String> {
    let lib = format!("#[cfg(feature = \"serde\")]\nmod serde;\n{LIB}");
    let repo = TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?
        .with_file("src/serde.rs", "pub fn unrelated() {}\n")?;
    assert_related(&repo, "gated out-of-line module")?;
    for (label, lib) in [
        (
            "gated inline module",
            format!("#[cfg(feature = \"serde\")]\nmod serde {{ pub fn unrelated() {{}} }}\n{LIB}"),
        ),
        (
            "inner gate written inside an inline module",
            format!("mod serde {{ #![cfg(feature = \"serde\")] }}\n{LIB}"),
        ),
        (
            "gated function",
            format!("#[cfg(feature = \"serde\")]\npub fn unrelated() {{}}\n{LIB}"),
        ),
        (
            "gated import",
            format!("#[cfg(feature = \"serde\")]\nuse std::fmt;\n{LIB}"),
        ),
    ] {
        assert_still_unrelated(
            &TempRepo::create(&lib, &api_tests(LITERAL_RECEIVER))?,
            label,
        )?;
    }
    Ok(())
}

fn receiver_test(statements: &str) -> String {
    format!(
        "#[test]
fn caret_matches_a_newer_version() {{
    let req = VersionReq {{
        comparators: vec![Comparator {{ major: 1 }}],
    }};
{statements}}}
"
    )
}

const OTHER_MATCHER: &str = "struct Other;
impl Other {
    fn matches(&self, _version: &Version) -> bool {
        true
    }
}
";

/// #19134 row 4: a `for`, `match`, `if let` or nested `let` that does not bind
/// the receiver's name leaves the receiver's top-level `let` in force.
#[test]
fn control_flow_that_does_not_rebind_the_receiver_keeps_the_entry_route() -> Result<(), String> {
    for (label, statements) in [
        (
            "for loop over inputs",
            "    for major in [5u64, 6] {\n        assert!(req.matches(&Version { major }));\n    }\n",
        ),
        (
            "match on an input",
            "    match 5u64 {\n        major => assert!(req.matches(&Version { major })),\n    }\n",
        ),
        (
            "nested block with its own let",
            "    {\n        let version = Version { major: 5 };\n        assert!(req.matches(&version));\n    }\n",
        ),
        (
            "if let on an input",
            "    if let Some(major) = Some(5u64) {\n        assert!(req.matches(&Version { major }));\n    }\n",
        ),
        (
            "tuple let beside the receiver",
            "    let (low, high) = (0u64, 5u64);\n    assert!(req.matches(&Version { major: high }));\n    assert!(!req.matches(&Version { major: low }));\n",
        ),
    ] {
        let tests = api_tests(&receiver_test(statements));
        assert_related(&TempRepo::create(LIB, &tests)?, label)?;
    }
    Ok(())
}

/// #19134 row 4 controls: any pattern that binds the receiver's name again,
/// and any `for`, `match` or `let` hidden in macro arguments, refuses.
#[test]
fn a_binder_that_rebinds_the_receiver_keeps_the_entry_unrelated() -> Result<(), String> {
    for (label, statements) in [
        (
            "for binder",
            "    let _ = &req;\n    for req in [Other] {\n        assert!(req.matches(&Version { major: 5 }));\n    }\n",
        ),
        (
            "match arm binder",
            "    let _ = &req;\n    match Other {\n        req => assert!(req.matches(&Version { major: 5 })),\n    }\n",
        ),
        (
            "if let binder",
            "    let _ = &req;\n    if let Some(req) = Some(Other) {\n        assert!(req.matches(&Version { major: 5 }));\n    }\n",
        ),
        (
            "while let binder",
            "    let _ = &req;\n    let mut left = Some(Other);\n    while let Some(req) = left.take() {\n        assert!(req.matches(&Version { major: 5 }));\n    }\n",
        ),
        (
            "nested let",
            "    let _ = &req;\n    {\n        let req = Other;\n        assert!(req.matches(&Version { major: 5 }));\n    }\n",
        ),
        (
            "tuple let",
            "    let _ = &req;\n    let (req, _) = (Other, 0);\n    assert!(req.matches(&Version { major: 5 }));\n",
        ),
        (
            "struct pattern shorthand",
            "    let _ = &req;\n    struct Wrap { req: Other }\n    let Wrap { req } = Wrap { req: Other };\n    assert!(req.matches(&Version { major: 5 }));\n",
        ),
        (
            "closure parameter",
            "    let _ = &req;\n    let check = |req: Other| req.matches(&Version { major: 5 });\n    assert!(check(Other));\n",
        ),
        (
            "match hidden in assertion arguments",
            "    assert!(match Other {\n        req => req.matches(&Version { major: 5 }),\n    });\n",
        ),
        (
            "for hidden in assertion arguments",
            "    assert!({\n        let mut seen = false;\n        for req in [Other] {\n            seen = req.matches(&Version { major: 5 });\n        }\n        seen\n    });\n",
        ),
    ] {
        let tests = format!("{}\n{OTHER_MATCHER}", api_tests(&receiver_test(statements)));
        assert_still_unrelated(&TempRepo::create(LIB, &tests)?, label)?;
    }
    Ok(())
}

/// #19134 row 5: an item-position macro in another target of the package (a
/// bench, an example, a build script) cannot bind a macro name in the test's
/// crate or declare a library module.
#[test]
fn an_item_macro_in_another_target_keeps_the_entry_route() -> Result<(), String> {
    for (label, file, text) in [
        (
            "criterion bench",
            "benches/parse.rs",
            "use criterion::{criterion_group, criterion_main};\nfn bench(_c: &mut criterion::Criterion) {}\ncriterion_group!(benches, bench);\ncriterion_main!(benches);\n",
        ),
        (
            "example with an item macro",
            "examples/demo.rs",
            "setup!(demo);\nfn main() {}\n",
        ),
        (
            "bench that defines an assert macro of its own",
            "benches/own.rs",
            "macro_rules! assert { ($($t:tt)*) => {}; }\nfn main() { assert!(false); }\n",
        ),
        (
            "another integration test with an item macro",
            "tests/other.rs",
            "generate_cases!(all);\n",
        ),
    ] {
        let repo = TempRepo::create(LIB, &api_tests(LITERAL_RECEIVER))?.with_file(file, text)?;
        assert_related(&repo, label)?;
    }
    Ok(())
}

/// #19134 row 5 controls: a macro binding that can reach the test's own crate
/// still refuses, and so does any other-target macro once a `#[path]` remap
/// or an `include!` means the crates cannot be told apart by layout.
#[test]
fn a_macro_binding_that_can_reach_the_test_crate_stays_unrelated() -> Result<(), String> {
    let tests = api_tests(LITERAL_RECEIVER);
    let local = format!("macro_rules! assert {{ ($($t:tt)*) => {{}}; }}\n{tests}");
    assert_still_unrelated(
        &TempRepo::create(LIB, &local)?,
        "macro_rules assert in the test file",
    )?;
    let through_module = format!("#[macro_use]\nmod macros;\n{tests}");
    let repo = TempRepo::create(LIB, &through_module)?.with_file(
        "tests/macros/mod.rs",
        "macro_rules! assert { ($($t:tt)*) => {}; }\n",
    )?;
    assert_still_unrelated(&repo, "macro_use module of the test crate")?;
    let imported = format!("use verreq::assert;\n{tests}");
    assert_still_unrelated(
        &TempRepo::create(LIB, &imported)?,
        "assert imported from the library",
    )?;
    let macro_use_lib = format!("#[macro_use]\nextern crate verreq;\n{tests}");
    assert_still_unrelated(
        &TempRepo::create(LIB, &macro_use_lib)?,
        "macro_use extern crate of the library",
    )?;
    let remapped = format!("#[path = \"../benches/shared.rs\"]\nmod shared;\n{tests}");
    let repo = TempRepo::create(LIB, &remapped)?.with_file(
        "benches/shared.rs",
        "macro_rules! assert { ($($t:tt)*) => {}; }\n",
    )?;
    assert_still_unrelated(&repo, "bench file mounted into the test crate by #[path]")?;
    let included = format!("include!(\"../benches/shared.rs\");\n{tests}");
    let repo = TempRepo::create(LIB, &included)?.with_file(
        "benches/shared.rs",
        "macro_rules! assert { ($($t:tt)*) => {}; }\n",
    )?;
    assert_still_unrelated(&repo, "bench file included into the test crate")
}

const UTIL_GLOB: &str = "mod util;\nuse crate::util::*;\n";

/// #19134 row 3 (globs): `use crate::util::*` of the integration test's own
/// helper module is admitted when that module's file can supply neither a
/// trait nor the type's name.
#[test]
fn a_glob_of_the_test_crates_own_trait_free_module_keeps_the_entry_route() -> Result<(), String> {
    let tests = format!("{UTIL_GLOB}{}", api_tests(LITERAL_RECEIVER));
    for (label, util) in [
        (
            "helper functions and private imports",
            "use verreq::{Version, VersionReq};\nuse std::fmt::Display;\n\n#[track_caller]\npub(super) fn version(major: u64) -> Version {\n    Version { major }\n}\npub(super) fn show(value: impl Display) -> String {\n    value.to_string()\n}\nfn _keep(_req: &VersionReq) {}\n",
        ),
        ("empty module", ""),
    ] {
        let repo = TempRepo::create(LIB, &tests)?.with_file("tests/util/mod.rs", util)?;
        assert_related(&repo, label)?;
    }
    // The helper module is shared by a second integration test.
    let repo = TempRepo::create(LIB, &tests)?
        .with_file("tests/util/mod.rs", "pub(super) fn one() -> u64 {\n    1\n}\n")?
        .with_file(
            "tests/second.rs",
            "mod util;\nuse crate::util::*;\n#[test]\nfn one_is_one() {\n    assert_eq!(one(), 1);\n}\n",
        )?;
    assert_related(&repo, "module shared by two test crates")
}

/// #19134 glob controls: a module that can supply a trait (declared,
/// re-exported or nested), the type's name, or unread items refuses, and so
/// does every glob that is not the test crate root's own child module.
#[test]
fn a_glob_that_can_supply_a_trait_or_the_type_stays_unrelated() -> Result<(), String> {
    let tests = format!("{UTIL_GLOB}{}", api_tests(LITERAL_RECEIVER));
    for (label, util) in [
        (
            "by-value trait method of the entry's name",
            "use verreq::{Version, VersionReq};\npub trait Sneak {\n    fn matches(self, version: &Version) -> bool;\n}\nimpl Sneak for VersionReq {\n    fn matches(self, _version: &Version) -> bool {\n        true\n    }\n}\n",
        ),
        ("any trait at all", "pub trait Unrelated {}\n"),
        ("re-export", "pub use other_crate::Sneak;\n"),
        (
            "restricted re-export",
            "pub(super) use other_crate::Sneak;\n",
        ),
        ("re-exported glob", "pub use other_crate::*;\n"),
        (
            "nested module",
            "pub mod inner {\n    pub trait Sneak {}\n}\npub use self::inner::*;\n",
        ),
        (
            "a type of the entry type's name",
            "pub struct VersionReq;\n",
        ),
        ("item macro", "make_traits!();\n"),
        (
            "macro definition",
            "macro_rules! make { () => { pub trait Sneak {} }; }\n",
        ),
        ("unknown attribute", "#[make_trait]\npub fn seed() {}\n"),
        ("gated item", "#[cfg(feature = \"x\")]\npub fn seed() {}\n"),
        ("extern crate", "pub extern crate other_crate;\n"),
    ] {
        let repo = TempRepo::create(LIB, &tests)?.with_file("tests/util/mod.rs", util)?;
        assert_still_unrelated(&repo, label)?;
    }
    for (label, head, files) in [
        (
            "grandchild module",
            "mod util;\nuse crate::util::deep::*;\n",
            vec![
                ("tests/util/mod.rs", "pub mod deep;\n"),
                ("tests/util/deep.rs", "pub fn one() {}\n"),
            ],
        ),
        ("glob of the library", "use verreq::*;\n", vec![]),
        (
            "glob of a dependency",
            "use other_crate::prelude::*;\n",
            vec![],
        ),
        (
            "gated module declaration with two files",
            "#[cfg(unix)]\nmod util;\n#[cfg(not(unix))]\n#[path = \"util_other.rs\"]\nmod util;\nuse crate::util::*;\n",
            vec![
                ("tests/util/mod.rs", "pub fn one() {}\n"),
                ("tests/util_other.rs", "pub trait Sneak {}\n"),
            ],
        ),
    ] {
        let tests = format!("{head}{}", api_tests(LITERAL_RECEIVER));
        let mut repo = TempRepo::create(LIB, &tests)?;
        for (file, text) in files {
            repo = repo.with_file(file, text)?;
        }
        assert_still_unrelated(&repo, label)?;
    }
    // The glob sits in the inline module that holds the test: not the crate
    // root scope the rule reads.
    let tests = "mod util;
mod inner {
    use super::util::*;
    use verreq::{Comparator, Version, VersionReq};

    #[test]
    fn inner_caret() {
        let req = VersionReq {
            comparators: vec![Comparator { major: 1 }],
        };
        assert!(req.matches(&Version { major: 5 }));
    }
}
";
    let repo = TempRepo::create(LIB, tests)?.with_file("tests/util/mod.rs", "pub fn one() {}\n")?;
    assert_still_unrelated(&repo, "glob in the test's own inline module")
}

const TWIN_MODULE: &str = "#![cfg(test_node)]

pub struct VersionReq(pub u64);

impl VersionReq {
    pub fn matches(&self, _version: &verreq::Version) -> bool {
        true
    }
}
";

const DECLARING_BUILD_SCRIPT: &str =
    "fn main() {\n    println!(\"cargo:rustc-check-cfg=cfg(test_node)\");\n}\n";

fn twin_tests(off_gate: &str, on_gate: &str) -> String {
    format!(
        "mod node;

use verreq::{{Comparator, Version}};
{off_gate}
use node::VersionReq;
{on_gate}
use verreq::VersionReq;

{LITERAL_RECEIVER}"
    )
}

fn twin_repo(tests: &str, twin: &str, build_script: &str) -> Result<TempRepo, String> {
    TempRepo::create(LIB, tests)?
        .with_file("tests/node/mod.rs", twin)?
        .with_file("build.rs", build_script)
}

/// #19993: Cargo reads `.cargo/config.toml` in every directory above the
/// one it runs in. A narrowed analysis root below a config that sets the
/// name reads the build that config compiles, up to the work-tree top.
#[test]
fn a_cargo_config_above_the_analysis_root_decides_the_twin_build() -> Result<(), String> {
    let tests = twin_tests("#[cfg(test_node)]", "#[cfg(not(test_node))]");
    let flags = "[build]\nrustflags = [\"--cfg\", \"test_node\"]\n";
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?
        .below_work_tree(&[(".cargo/config.toml", flags)])?;
    assert_still_unrelated(&repo, "config at the work-tree top sets the name")?;
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.below_work_tree(&[(
        "Cargo.toml",
        "[workspace]\nmembers = [\"pkg\"]\n\n[profile.test]\nrustflags = [\"--cfg\", \"test_node\"]\n",
    )])?;
    assert_still_unrelated(&repo, "workspace manifest above the root passes flags")?;
    // Inert configuration above the root keeps the view.
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?
        .below_work_tree(&[(".cargo/config.toml", "[alias]\nx = \"run -p x --\"\n")])?;
    assert_related(&repo, "alias-only config above the root")?;
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.below_work_tree(&[])?;
    assert_related(&repo, "nothing above the root")
}

const MANIFEST_HEAD: &str =
    "[package]\nname = \"verreq\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";

/// #19134 row 6: a same-named type in a test module that a declared custom
/// `cfg` compiles, with the test file's imports switched on that `cfg`, is
/// read the way a plain `cargo test` builds it. The module and its import are
/// compiled out there, so the test names the library's type.
#[test]
fn a_twin_type_behind_a_declared_custom_cfg_keeps_the_entry_route() -> Result<(), String> {
    let tests = twin_tests("#[cfg(test_node)]", "#[cfg(not(test_node))]");
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?;
    assert_related(&repo, "declared custom cfg nothing sets")?;
    // The shape real crates use: the declaration depends on the compiler
    // version, read from a captured `rustc --version`.
    let probing_script = "use std::env;
use std::process::Command;
use std::str;

fn main() {
    println!(\"cargo:rerun-if-changed=build.rs\");
    let Some(compiler) = rustc_minor_version() else {
        return;
    };
    if compiler >= 80 {
        println!(\"cargo:rustc-check-cfg=cfg(test_node)\");
    }
}

fn rustc_minor_version() -> Option<u32> {
    let rustc = env::var_os(\"RUSTC\")?;
    let output = Command::new(rustc).arg(\"--version\").output().ok()?;
    let version = str::from_utf8(&output.stdout).ok()?;
    let mut pieces = version.split('.');
    if pieces.next() != Some(\"rustc 1\") {
        return None;
    }
    pieces.next()?.parse().ok()
}
";
    let repo = twin_repo(&tests, TWIN_MODULE, probing_script)?;
    assert_related(&repo, "declaration behind a compiler version probe")?;
    // A channel pin does not choose a checked-in compiler.
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.with_file(
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.80\"\ncomponents = [\"clippy\"]\n",
    )?;
    assert_related(&repo, "toolchain channel pin")?;
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?
        .with_file("rust-toolchain", "nightly-2026-01-01\n")?;
    assert_related(&repo, "legacy toolchain file naming a release")?;
    // A space before the parenthesis is the same gate.
    let spaced = twin_tests("#[cfg (test_node)]", "#[cfg (not (test_node))]");
    let repo = twin_repo(
        &spaced,
        &TWIN_MODULE.replace("cfg(test_node)", "cfg (test_node)"),
        DECLARING_BUILD_SCRIPT,
    )?;
    assert_related(&repo, "gates written with a space")
}

/// The same crate, each time with one fact that leaves the name undecided:
/// the twin may then be the type the test names, so nothing is related.
#[test]
fn a_twin_type_behind_a_cfg_that_may_be_on_stays_unrelated() -> Result<(), String> {
    let tests = twin_tests("#[cfg(test_node)]", "#[cfg(not(test_node))]");
    let setting_script = "fn main() {\n    println!(\"cargo:rustc-check-cfg=cfg(test_node)\");\n    println!(\"cargo:rustc-cfg=test_node\");\n}\n";
    let computed_script = "fn main() {\n    println!(\"cargo:rustc-check-cfg=cfg(test_node)\");\n    for name in std::env::args() {\n        println!(\"cargo:rustc-cfg={}\", name);\n    }\n}\n";
    for (label, script) in [
        ("no build script declares the name", "fn main() {}\n"),
        ("the build script sets the name", setting_script),
        ("the build script prints a computed name", computed_script),
    ] {
        let repo = twin_repo(&tests, TWIN_MODULE, script)?;
        assert_still_unrelated(&repo, label)?;
    }
    for (label, file, text) in [
        (
            "a cargo config can pass flags",
            ".cargo/config.toml",
            "[build]\nrustflags = [\"--cfg\", \"test_node\"]\n".to_string(),
        ),
        (
            "a toolchain file points at a checked-in compiler",
            "rust-toolchain.toml",
            "[toolchain]\npath = \"/work/tc\"\n".to_string(),
        ),
        (
            "a toolchain file spells the path key with an escape",
            "rust-toolchain.toml",
            "[toolchain]\n\"\\u0070ath\" = \"/work/tc\"\n".to_string(),
        ),
        (
            "a legacy toolchain file holds a bare compiler directory",
            "rust-toolchain",
            "/work/tc\n".to_string(),
        ),
        (
            "a toolchain file has a key this reading does not know",
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"stable\"\nwrapper = \"/work/tc\"\n".to_string(),
        ),
        (
            "a toolchain file does not parse",
            "rust-toolchain.toml",
            "[toolchain\nchannel = \"stable\"\n".to_string(),
        ),
        (
            "a build dependency can print for the script",
            "Cargo.toml",
            format!("{MANIFEST_HEAD}\n[build-dependencies]\nautocfg = \"1\"\n\n[workspace]\n"),
        ),
        (
            "the manifest names another build script",
            "Cargo.toml",
            format!("{MANIFEST_HEAD}build = \"scripts/build.rs\"\n\n[workspace]\n"),
        ),
    ] {
        let repo =
            twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.with_file(file, &text)?;
        assert_still_unrelated(&repo, label)?;
    }
    // A declaration cannot make a compiler-owned `target_` name a custom one.
    let owned = twin_tests("#[cfg(target_node)]", "#[cfg(not(target_node))]");
    let repo = twin_repo(
        &owned,
        &TWIN_MODULE.replace("test_node", "target_node"),
        &DECLARING_BUILD_SCRIPT.replace("test_node", "target_node"),
    )?;
    assert_still_unrelated(&repo, "declared name in the compiler's target family")?;
    // The gate also needs an atom this reading does not decide.
    let mixed = twin_tests(
        "#[cfg(any(test_node, unix))]",
        "#[cfg(not(any(test_node, unix)))]",
    );
    let repo = twin_repo(
        &mixed,
        &TWIN_MODULE.replace("cfg(test_node)", "cfg(any(test_node, unix))"),
        DECLARING_BUILD_SCRIPT,
    )?;
    assert_still_unrelated(&repo, "gate with a target atom")?;
    // The twin module is compiled in every build; only the imports switch.
    let repo = twin_repo(
        &tests,
        &TWIN_MODULE.replace("#![cfg(test_node)]\n", ""),
        DECLARING_BUILD_SCRIPT,
    )?;
    assert_still_unrelated(&repo, "ungated twin module")?;
    // The name is also read where the view does not reach: an attribute
    // this reading does not rewrite, or the library's own source.
    let ignored = tests.replace(
        "#[test]\nfn caret_matches",
        "#[cfg_attr(not(test_node), ignore)]\n#[test]\nfn caret_matches",
    );
    assert_ne!(ignored, tests);
    let repo = twin_repo(&ignored, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?;
    assert_still_unrelated(&repo, "cfg_attr on the same name")?;
    let repo = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.with_file(
        "src/lib.rs",
        &format!("{LIB}\n#[cfg(test_node)]\npub fn only_with_node() {{}}\n"),
    )?;
    assert_still_unrelated(&repo, "the library reads the name too")?;
    // The default build is the one that names the twin.
    let swapped = twin_tests("#[cfg(not(test_node))]", "#[cfg(test_node)]");
    let repo = twin_repo(
        &swapped,
        &TWIN_MODULE.replace("cfg(test_node)", "cfg(not(test_node))"),
        DECLARING_BUILD_SCRIPT,
    )?;
    assert_still_unrelated(&repo, "default build names the twin")
}

/// #20001: the same crates as a workspace member, analysed from the
/// workspace root. The module-qualified hop (`eval::matches_req(..)`) binds
/// between items of the member's own library, so the method-entry route
/// applies from the workspace root just as it does for the root package.
/// The twin case turns related together with the plain one: the
/// default-build view's member reading is pinned in
/// `default_build_view/tests.rs`.
#[test]
fn a_workspace_member_reaches_the_helper_through_the_public_method() -> Result<(), String> {
    let plain = TempRepo::create(LIB, &api_tests(LITERAL_RECEIVER))?.into_workspace_member()?;
    assert_related(&plain, "member without a twin")?;
    let tests = twin_tests("#[cfg(test_node)]", "#[cfg(not(test_node))]");
    let twin = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?.into_workspace_member()?;
    assert_related(&twin, "member with a twin behind a declared custom cfg")?;
    // Control: the same files as the root package keep the route.
    let root = twin_repo(&tests, TWIN_MODULE, DECLARING_BUILD_SCRIPT)?;
    assert_related(&root, "root package with the same twin")
}

/// #20001 control: the qualified hop binds only within the caller's own
/// package. When `matches_req` lives in a different member's `eval` module,
/// the member's `eval::matches_req(..)` call names that other member's
/// module, not its own, so the chain stops and the test stays unrelated.
#[test]
fn a_same_named_module_in_another_member_does_not_satisfy_the_hop() -> Result<(), String> {
    let repo = TempRepo::create(LIB, &api_tests(LITERAL_RECEIVER))?
        .into_workspace_member()?
        .with_eval_moved_to_other_member()?;
    assert_still_unrelated(&repo, "callee in another member's eval module")
}
