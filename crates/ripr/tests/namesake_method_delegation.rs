//! A public method that delegates to a crate-private free function of its own
//! name (#5330).
//!
//! `VersionReq::min_version(&self)` is `eval::min_version(self)`. Two
//! functions share the name, so the name-keyed helper chain stopped and
//! integration tests calling `req.min_version()` related to nothing. The
//! method spells the free function's module path, and a method call can never
//! run a free function, so the hop is read by identity. It establishes reach
//! only: no row here may read `exposed`. Where the method may leave before the
//! call, not even reach is established (#23461).

use ripr::domain::{RelationReason, StageState};
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::collections::BTreeSet;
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
const SILENT: &str = "    let r = req(3);\n    let _ = r.lowest();";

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

/// A crate unit test of the free function, appended to `eval.rs`.
fn unit_test(body: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn unit() {{\n        {body}\n    }}\n}}\n"
    )
}

/// Where a unit test already reaches the free function, the finding is the one
/// that unit test earns: the integration test behind the method is not read,
/// so its assertion on an input that never takes the changed line cannot fill
/// in for the unit test's missing one.
#[test]
fn another_reaching_test_keeps_its_own_class() -> Result<(), String> {
    let lib = "mod eval;

#[derive(Debug, PartialEq)]
pub enum Error {
    Big,
    Small,
}

pub struct Req {
    pub(crate) n: u64,
}

impl Req {
    pub fn new(n: u64) -> Req {
        Req { n }
    }

    pub fn lowest(&self) -> Result<u64, Error> {
        eval::lowest(self)
    }
}
";
    let eval = "use crate::{Error, Req};

pub(crate) fn lowest(req: &Req) -> Result<u64, Error> {
    if req.n > 10 {
        return Err(Error::Small);
    }
    Ok(req.n)
}
";
    let change = (
        "        return Err(Error::Big);",
        "        return Err(Error::Small);",
    );
    for (unit, class) in [
        (
            "let _ = lowest(&Req::new(30));",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "assert_eq!(lowest(&Req::new(3)), Ok(3));",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert!(lowest(&Req::new(30)).is_err());",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        for expected in [
            "Ok::<u64, Error>(3)",
            "Ok(3)",
            "Result::<u64, Error>::Ok(3)",
            "[Ok(3), Err(Error::Small)][0]",
        ] {
            let tests = api(
                "use verreq::{Error, Req};",
                FACTORY,
                &format!("    let r = req(3);\n    assert_eq!(r.lowest(), {expected});"),
            );
            let eval = format!("{eval}{}", unit_test(unit));
            let findings = TempRepo::create(lib, &eval, change, &tests, &[])?.findings()?;
            assert!(called_by(&findings).is_empty(), "{unit}: {findings:?}");
            for finding in &findings {
                assert_eq!(finding.class, class, "{unit} / {expected}: {finding:?}");
            }
        }
    }
    // The integration test alone: reached, and nothing more.
    let tests = api(
        "use verreq::{Error, Req};",
        FACTORY,
        "    let r = req(3);\n    assert_eq!(r.lowest(), Ok::<u64, Error>(3));",
    );
    let findings = TempRepo::create(lib, eval, change, &tests, &[])?.findings()?;
    assert_reached(&findings, ExposureClass::PropagationUnknown);
    Ok(())
}

/// Neither layout of the method changes what it delegates to.
#[test]
fn the_delegation_is_read_in_any_layout() -> Result<(), String> {
    let one_line = delegating_lib("").replace(
        "{\n        eval::lowest(self)\n    }",
        "{ eval::lowest(self) }",
    );
    assert!(one_line.contains("-> Option<u64> { eval::lowest(self) }"));
    for lib in [
        one_line,
        lib("return eval::lowest(self);", ""),
        lib("let n = 1;\n        eval::lowest(self).map(|v| v + n)", ""),
    ] {
        let findings = findings_for(&lib, &api(REQ, FACTORY, EXACT), &[])?;
        assert_reached(&findings, ExposureClass::PropagationUnknown);
    }
    Ok(())
}

/// A call the method does not make on every run is not a delegation.
#[test]
fn a_call_the_method_may_never_make_relates_nothing() -> Result<(), String> {
    for body in [
        "if false { eval::lowest(self) } else { Some(0) }",
        "let _f = || eval::lowest(self);\n        Some(0)",
        "for _ in 0..0 {\n            return eval::lowest(self);\n        }\n        Some(0)",
        "match self.n {\n            0 => eval::lowest(self),\n            _ => None,\n        }",
        "todo!();\n        eval::lowest(self)",
        "Some(0).or_else(|| eval::lowest(self))",
        "let out = eval::lowest(self);\n        None",
        // A call after an unconditional `return`, or one whose argument is a
        // `return`, never runs.
        "return Some(4);\n        eval::lowest(self)",
        "eval::lowest(return None)",
        // An exit that leaves only a closure before the call is not read.
        "let _f = || -> Option<u64> { Some(self.n.checked_add(1)?) };\n        eval::lowest(self)",
    ] {
        let findings = findings_for(&lib(body, ""), &api(REQ, FACTORY, EXACT), &[])?;
        assert_unrelated(&findings, body);
    }
    Ok(())
}

const GUARD: &str = "
impl Req {
    fn guard(&self) -> Option<&Req> {
        if self.n > 100 { None } else { Some(self) }
    }
}
";

/// The delegations whose method can leave before the free function is called:
/// by a `?` or `return` in an earlier statement, or in the call's arguments.
const MAY_NOT_RUN: [&str; 6] = [
    "if self.n > 100 {\n            return None;\n        }\n        eval::lowest(self)",
    "let _n = self.n.checked_add(1)?;\n        eval::lowest(self)",
    "for n in 0..self.n {\n            if n > 100 {\n                return None;\n            }\n        }\n        eval::lowest(self)",
    "eval::lowest(self.guard()?)",
    "eval::lowest(if self.n > 100 { return None } else { self })",
    "eval::lowest(match self.guard() {\n            Some(req) => req,\n            None => return None,\n        })",
];

const MAY_NOT_RUN_REASON: &str = "the delegating call in the method `lowest` may not run (an early `?` or `return` can leave the method before it)";

/// Every finding lists `pins`, reads `propagation_unknown` with unknown reach,
/// and names why.
fn assert_may_not_run(findings: &[Finding], control: &str) {
    assert_eq!(called_by(findings), ["pins"], "{control}: {findings:?}");
    for finding in findings {
        assert_eq!(
            finding.class,
            ExposureClass::PropagationUnknown,
            "{control}: {finding:?}"
        );
        assert_eq!(
            finding.ripr.reach.state,
            StageState::Unknown,
            "{control}: {finding:?}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains(MAY_NOT_RUN_REASON)),
            "{control}: {finding:?}"
        );
        // No line states activation without the condition.
        assert!(
            finding.ripr.infect.state != StageState::Yes
                || finding
                    .ripr
                    .infect
                    .summary
                    .ends_with("(only if the delegating call runs)"),
            "{control}: {finding:?}"
        );
    }
}

/// The early exit may not happen for the tested input, so the test stays
/// related, but reach is not established (#23461).
#[test]
fn a_delegation_that_may_not_run_is_related_and_unknown() -> Result<(), String> {
    for body in MAY_NOT_RUN {
        let findings = findings_for(&lib(body, GUARD), &api(REQ, FACTORY, EXACT), &[])?;
        assert_may_not_run(&findings, body);
    }
    // A plain delegation says nothing of the kind.
    let findings = findings_for(&delegating_lib(""), &api(REQ, FACTORY, EXACT), &[])?;
    assert!(
        findings
            .iter()
            .flat_map(|finding| &finding.evidence)
            .all(|line| !line.contains("may not run")),
        "{findings:?}"
    );
    Ok(())
}

/// Without an assertion the class would state that the test reaches the code
/// and reveals nothing; reach is what is not known.
#[test]
fn a_may_not_run_delegation_without_an_assertion_is_not_reachable_unrevealed() -> Result<(), String>
{
    let tests = api(REQ, FACTORY, SILENT);
    // Premise: through a plain delegation the same test reads that way.
    let findings = findings_for(&delegating_lib(""), &tests, &[])?;
    assert_reached(&findings, ExposureClass::ReachableUnrevealed);
    for body in MAY_NOT_RUN {
        let findings = findings_for(&lib(body, GUARD), &tests, &[])?;
        assert_may_not_run(&findings, body);
    }
    Ok(())
}

/// The other changed lines a delegation can carry: a predicate, a match arm,
/// a call and a private helper below the free function.
#[test]
fn every_probe_family_behind_a_may_not_run_delegation_is_unknown() -> Result<(), String> {
    let cases = [
        (
            "predicate",
            "    if req.n > 10 {",
            "    if req.n >= 10 {",
            "use crate::Req;\n\npub(crate) fn lowest(req: &Req) -> Option<u64> {\n    if req.n >= 10 {\n        return None;\n    }\n    Some(req.n)\n}\n",
        ),
        (
            "match arm",
            "        3 => Some(7),",
            "        3 => Some(5),",
            "use crate::Req;\n\npub(crate) fn lowest(req: &Req) -> Option<u64> {\n    match req.n {\n        3 => Some(5),\n        _ => None,\n    }\n}\n",
        ),
        (
            "call",
            "    record(req.n);",
            "    record(0);",
            "use crate::Req;\n\nfn record(_n: u64) {}\n\npub(crate) fn lowest(req: &Req) -> Option<u64> {\n    record(0);\n    Some(req.n)\n}\n",
        ),
        (
            "helper below",
            WAS,
            CHANGED,
            "use crate::Req;\n\npub(crate) fn lowest(req: &Req) -> Option<u64> {\n    step(req)\n}\n\nfn step(req: &Req) -> Option<u64> {\n    Some(req.n + 2)\n}\n",
        ),
    ];
    let mut families = BTreeSet::new();
    for (control, was, changed, eval) in cases {
        for tests in [EXACT, SILENT] {
            let findings = TempRepo::create(
                &lib("eval::lowest(self.guard()?)", GUARD),
                eval,
                (was, changed),
                &api(REQ, FACTORY, tests),
                &[],
            )?
            .findings()?;
            assert_may_not_run(&findings, control);
            families.extend(findings.iter().map(|finding| finding.probe.family.as_str()));
        }
    }
    for family in ["predicate", "match_arm", "call_deletion", "return_value"] {
        assert!(families.contains(family), "{family}: {families:?}");
    }
    Ok(())
}

/// A test that reaches the free function without the method is read alone, as
/// if the may-not-run edge were not there.
#[test]
fn another_reaching_test_reads_as_without_a_may_not_run_delegation() -> Result<(), String> {
    let eval = format!(
        "{EVAL}{}",
        unit_test("assert_eq!(lowest(&Req::new(3)), Some(5));")
    );
    let mut readings = Vec::new();
    // The second method does not call the free function, so there is no edge.
    for body in ["eval::lowest(self.guard()?)", "Some(self.guard()?.n)"] {
        let findings = TempRepo::create(
            &lib(body, GUARD),
            &eval,
            (WAS, CHANGED),
            &api(REQ, FACTORY, EXACT),
            &[],
        )?
        .findings()?;
        assert!(called_by(&findings).is_empty(), "{body}: {findings:?}");
        readings.push(
            findings
                .iter()
                .map(|finding| {
                    (
                        finding.class.clone(),
                        finding.evidence.clone(),
                        finding
                            .related_tests
                            .iter()
                            .map(|test| test.name.clone())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(readings[0], readings[1]);
    Ok(())
}

/// An argument that cannot leave the method keeps the plain delegation: one
/// that only computes, a `?` or `return` that leaves a closure or nested `fn`,
/// and a `break` of a loop inside the argument.
#[test]
fn an_argument_that_cannot_leave_the_method_is_a_plain_delegation() -> Result<(), String> {
    for body in [
        "eval::lowest(&*self)",
        "eval::lowest((|| -> Option<&Req> { Some(self.guard()?) })().unwrap_or(self))",
        "eval::lowest({\n            fn same(req: &Req) -> &Req {\n                return req;\n            }\n            same(self)\n        })",
        "eval::lowest(loop {\n            break self;\n        })",
    ] {
        let findings = findings_for(&lib(body, GUARD), &api(REQ, FACTORY, EXACT), &[])?;
        assert_reached(&findings, ExposureClass::PropagationUnknown);
        assert!(
            findings
                .iter()
                .flat_map(|finding| &finding.evidence)
                .all(|line| !line.contains("may not run")),
            "{body}: {findings:?}"
        );
    }
    Ok(())
}

/// Another type declaring the name, and never calling the free function, is
/// not a second caller; its own receivers still reach nothing.
#[test]
fn another_types_declaration_of_the_name_is_not_a_second_caller() -> Result<(), String> {
    for method in [
        "pub fn lowest(&self) -> Option<u64> {\n        Some(self.n)\n    }",
        "pub fn lowest(&self) -> Option<u64> { Some(self.n) }",
    ] {
        let lib = delegating_lib(&format!("\nimpl Other {{\n    {method}\n}}\n"));
        let findings = findings_for(&lib, &api(REQ, FACTORY, EXACT), &[])?;
        assert_reached(&findings, ExposureClass::PropagationUnknown);
        let body = "    let r = Other { n: 3 };\n    assert_eq!(r.lowest(), Some(3));";
        let findings = findings_for(&lib, &api("use verreq::Other;", "", body), &[])?;
        assert_unrelated(&findings, method);
    }
    Ok(())
}

/// The factory's file names its return type, so the test file need not import
/// it. An import that could bring in another method of the name still refuses.
#[test]
fn a_mounted_factory_types_a_receiver_the_test_file_never_names() -> Result<(), String> {
    let util = "use verreq::Req;\n\npub(super) fn req(n: u64) -> Req {\n    Req::new(n)\n}\n";
    let files = [("tests/util/mod.rs", util)];
    let findings = findings_for(
        &delegating_lib(""),
        &api("mod util;\nuse crate::util::*;", "", EXACT),
        &files,
    )?;
    assert_reached(&findings, ExposureClass::PropagationUnknown);
    for imports in [
        "mod util;\nuse crate::util::*;\nuse other::LowestExt as _;",
        "mod util;\nuse crate::util::*;\nuse other::LowestExt;",
    ] {
        let findings = findings_for(&delegating_lib(""), &api(imports, "", EXACT), &files)?;
        assert_unrelated(&findings, imports);
    }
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
    // Nor through a method that may leave before the call.
    let guarded = lib.replace(
        "        eval::lowest(self, limit)",
        "        if self.n > 100 {\n            return Err(Outcome::Big);\n        }\n        eval::lowest(self, limit)",
    );
    assert_ne!(guarded, lib);
    for lib in [lib, guarded.as_str()] {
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
