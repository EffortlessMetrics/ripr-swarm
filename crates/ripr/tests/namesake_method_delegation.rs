//! A public method that delegates to a crate-private free function of its own
//! name (#5330).
//!
//! `VersionReq::min_version(&self)` is `eval::min_version(self)`. Two
//! functions share the name, so the name-keyed helper chain stopped and
//! integration tests calling `req.min_version()` related to nothing. The
//! method spells the free function's module path, and a method call can never
//! run a free function, so the hop is read by identity. It establishes reach
//! only: no row here may read `exposed`.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const WAS: &str = "    Some(req.n + 1)";
const CHANGED: &str = "    Some(req.n + 2)";

const EVAL: &str = "use crate::Req;

pub(crate) fn lowest(req: &Req) -> Option<u64> {
    if req.n > 10 {
        return None;
    }
    Some(req.n + 2)
}
";

/// `lib.rs` with `body` as the public method and `extra` after the types.
fn lib(body: &str, extra: &str) -> String {
    format!(
        "mod eval;

pub struct Req {{
    pub(crate) n: u64,
}}

impl Req {{
    pub fn new(n: u64) -> Req {{
        Req {{ n }}
    }}

    pub fn lowest(&self) -> Option<u64> {{
        {body}
    }}
}}

pub struct Other {{
    pub n: u64,
}}
{extra}"
    )
}

fn delegating_lib(extra: &str) -> String {
    lib("eval::lowest(self)", extra)
}

fn api(imports: &str, items: &str, body: &str) -> String {
    format!("{imports}\n{items}\n#[test]\nfn pins() {{\n{body}\n}}\n")
}

const REQ: &str = "use verreq::Req;";
const FACTORY: &str = "fn req(n: u64) -> Req {\n    Req::new(n)\n}\n";
const EXACT: &str = "    let r = req(3);\n    assert_eq!(r.lowest(), Some(5));";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    /// The crate with `lib` and `eval`, `tests` as `tests/api.rs`, the
    /// `files` beside them, and a diff of the `eval` line `changed`, which
    /// read `was` before.
    fn create(
        lib: &str,
        eval: &str,
        (was, changed): (&str, &str),
        tests: &str,
        files: &[(&str, &str)],
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-namesake-delegation-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        let line = eval
            .lines()
            .position(|line| line == changed)
            .map(|index| index + 1)
            .ok_or("premise: the changed line is in eval.rs")?;
        let diff = format!(
            "diff --git a/src/eval.rs b/src/eval.rs
index 1111111..2222222 100644
--- a/src/eval.rs
+++ b/src/eval.rs
@@ -{line},1 +{line},1 @@
-{was}
+{changed}
"
        );
        let manifest = "[package]\nname = \"verreq\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";
        let base = [
            ("Cargo.toml", manifest),
            ("src/lib.rs", lib),
            ("src/eval.rs", eval),
            ("tests/api.rs", tests),
            ("diff.patch", diff.as_str()),
        ];
        for (relative, text) in base.iter().chain(files) {
            let path = repo.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
        }
        Ok(repo)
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
        if output.findings.is_empty() {
            return Err("premise: the changed line yields a finding".to_string());
        }
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn findings_for(lib: &str, tests: &str, files: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    TempRepo::create(lib, EVAL, (WAS, CHANGED), tests, files)?.findings()
}

fn called_by(findings: &[Finding]) -> Vec<String> {
    let mut names: Vec<String> = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .filter(|test| test.relation_reason == Some(RelationReason::HelperOwnerCall))
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn assert_reached(findings: &[Finding], class: ExposureClass) {
    assert_eq!(called_by(findings), ["pins"], "{findings:?}");
    for finding in findings {
        assert_eq!(finding.class, class, "{finding:?}");
    }
}

fn assert_unrelated(findings: &[Finding], control: &str) {
    assert!(called_by(findings).is_empty(), "{control}: {findings:?}");
    for finding in findings {
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{control}: {finding:?}"
        );
    }
}

#[test]
fn a_typed_receiver_reaches_the_free_function_behind_its_namesake_method() -> Result<(), String> {
    for (receiver, items) in [("let r = Req::new(3);", ""), ("let r = req(3);", FACTORY)] {
        let body = format!("    {receiver}\n    assert_eq!(r.lowest(), Some(5));");
        let findings = findings_for(&delegating_lib(""), &api(REQ, items, &body), &[])?;
        assert_reached(&findings, ExposureClass::PropagationUnknown);
    }
    Ok(())
}

#[test]
fn a_factory_typed_receiver_in_an_assertion_helper_reaches_it() -> Result<(), String> {
    let items = format!(
        "{FACTORY}\nfn check(n: u64, want: Option<u64>) {{\n    let r = req(n);\n    assert_eq!(r.lowest(), want);\n}}\n"
    );
    let findings = findings_for(
        &delegating_lib(""),
        &api(REQ, &items, "    check(3, Some(5));"),
        &[],
    )?;
    assert_reached(&findings, ExposureClass::PropagationUnknown);
    Ok(())
}

/// semver's layout: the factory lives in `tests/util/mod.rs`, whose own trait
/// imports say nothing about which method the test's receiver runs.
#[test]
fn a_factory_of_a_mounted_test_module_types_the_receiver() -> Result<(), String> {
    let util = "use std::fmt::Display;\nuse verreq::Req;\n\npub(super) fn req(n: u64) -> Req {\n    Req::new(n)\n}\n\npub(super) fn show(v: impl Display) -> String {\n    v.to_string()\n}\n";
    let findings = findings_for(
        &delegating_lib(""),
        &api(
            "mod util;\nuse crate::util::*;\nuse verreq::Req;",
            "",
            EXACT,
        ),
        &[("tests/util/mod.rs", util)],
    )?;
    assert_reached(&findings, ExposureClass::PropagationUnknown);
    Ok(())
}

/// A helper below the delegating function is reached through the same hop. Its
/// result is not shown to be forwarded, so it stays unknown.
#[test]
fn a_private_helper_below_the_delegation_is_reached() -> Result<(), String> {
    let eval = "use crate::Req;

pub(crate) fn lowest(req: &Req) -> Option<u64> {
    for _ in 0..1 {
        return step(req);
    }
    None
}

fn step(req: &Req) -> Option<u64> {
    Some(req.n + 2)
}
";
    let findings = TempRepo::create(
        &delegating_lib(""),
        eval,
        (WAS, CHANGED),
        &api(REQ, FACTORY, EXACT),
        &[],
    )?
    .findings()?;
    assert_eq!(called_by(&findings), ["pins"], "{findings:?}");
    for finding in &findings {
        assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    Ok(())
}

/// The public method masks the free function's result, so an exact assertion
/// on the method cannot see the change.
#[test]
fn a_method_that_reshapes_the_result_stays_propagation_unknown() -> Result<(), String> {
    let findings = findings_for(
        &lib("eval::lowest(self).map(|v| v.min(1))", ""),
        &api(
            REQ,
            "",
            "    let r = Req::new(3);\n    assert_eq!(r.lowest(), Some(1));",
        ),
        &[],
    )?;
    assert_reached(&findings, ExposureClass::PropagationUnknown);
    Ok(())
}

/// The assertion names the changed variant, but from the other arm: the test
/// passes before and after the change. A forwarded result would let the
/// variant match credit it, so the hop forwards nothing.
#[test]
fn the_delegation_never_makes_the_finding_exposed() -> Result<(), String> {
    let lib = "mod eval;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Big,
    Huge,
}

pub struct Req {
    pub(crate) n: u64,
}

impl Req {
    pub fn new(n: u64) -> Req {
        Req { n }
    }

    pub fn lowest(&self, limit: u64) -> Result<u64, Outcome> {
        eval::lowest(self, limit)
    }
}
";
    let eval = "use crate::{Outcome, Req};

pub(crate) fn lowest(req: &Req, limit: u64) -> Result<u64, Outcome> {
    if req.n == 0 {
        return Err(Outcome::Big);
    }
    if limit > 10 {
        return Err(Outcome::Big); // limit
    }
    Ok(req.n)
}
";
    let tests = api(
        "use verreq::{Outcome, Req};",
        "",
        "    let r = Req::new(0);\n    assert_eq!(r.lowest(5), Err(Outcome::Big));",
    );
    let findings = TempRepo::create(
        lib,
        eval,
        (
            "        return Err(Outcome::Huge); // limit",
            "        return Err(Outcome::Big); // limit",
        ),
        &tests,
        &[],
    )?
    .findings()?;
    assert_eq!(called_by(&findings), ["pins"], "{findings:?}");
    for finding in &findings {
        assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    Ok(())
}

#[test]
fn another_types_method_of_the_name_is_not_the_delegation() -> Result<(), String> {
    let inherent = "\nimpl Other {\n    pub fn lowest(&self) -> Option<u64> {\n        Some(self.n)\n    }\n}\n";
    let through_trait = "\npub trait Low {\n    fn lowest(&self) -> Option<u64>;\n}\nimpl Low for Other {\n    fn lowest(&self) -> Option<u64> {\n        Some(self.n)\n    }\n}\n";
    let body = "    let r = Other { n: 3 };\n    assert_eq!(r.lowest(), Some(3));";
    for (control, extra, imports) in [
        ("inherent", inherent, "use verreq::Other;"),
        ("trait", through_trait, "use verreq::{Low, Other};"),
    ] {
        let findings = findings_for(&delegating_lib(extra), &api(imports, "", body), &[])?;
        assert_unrelated(&findings, control);
    }
    Ok(())
}

#[test]
fn a_factory_that_does_not_establish_the_type_relates_nothing() -> Result<(), String> {
    let body = "    let r = req(3);\n    assert_eq!(r.lowest(), Some(5));";
    let other = "fn req(n: u64) -> Other {\n    Other { n }\n}\n";
    let aliased = "type Req = Other;\nfn req(n: u64) -> Req {\n    Other { n }\n}\n";
    let generic = "fn req<T>(t: T) -> T {\n    t\n}\n";
    let shadowed = format!(
        "{FACTORY}\nfn check(req: fn(u64) -> Other) {{\n    let r = req(3);\n    assert_eq!(r.lowest(), Some(3));\n}}\nfn other(n: u64) -> Other {{\n    Other {{ n }}\n}}\n"
    );
    for (control, imports, items, body) in [
        ("another type", "use verreq::Other;", other, body),
        ("aliased name", "use verreq::Other;", aliased, body),
        ("generic", REQ, generic, body),
        (
            "parameter",
            "use verreq::{Other, Req};",
            shadowed.as_str(),
            "    check(other);",
        ),
    ] {
        let findings = findings_for(&delegating_lib(""), &api(imports, items, body), &[])?;
        assert_unrelated(&findings, control);
    }
    Ok(())
}

#[test]
fn an_ambiguous_delegation_relates_nothing() -> Result<(), String> {
    let second_caller = "\nimpl Other {\n    pub fn lowest(&self) -> Option<u64> {\n        eval::lowest(&Req::new(self.n))\n    }\n}\n";
    let free_rival = "\npub mod other {\n    pub fn lowest() -> u64 {\n        7\n    }\n}\n";
    for (control, extra) in [("two callers", second_caller), ("free rival", free_rival)] {
        let findings = findings_for(&delegating_lib(extra), &api(REQ, FACTORY, EXACT), &[])?;
        assert_unrelated(&findings, control);
    }
    Ok(())
}
